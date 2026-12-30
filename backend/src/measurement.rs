use serde::Serialize;

use crate::geometry::{GeometryDocument, GeometryPage, PathSegment, VectorPath};

#[derive(Debug, Serialize)]
pub struct MeasurementReport {
    pub page_count: usize,
    pub calibration: Calibration,
    pub pages: Vec<PageMeasurements>,
    pub caveat: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Calibration {
    pub units_per_pdf_point: f64,
    pub unit: String,
    pub scale_uncertainty_percent: f64,
}

#[derive(Debug, Serialize)]
pub struct PageMeasurements {
    pub page_number: u32,
    pub measurements: Vec<PathMeasurement>,
    pub measured_path_count: usize,
    pub unsupported_curve_path_count: usize,
    pub unsupported_area_path_count: usize,
}

#[derive(Debug, Serialize)]
pub struct PathMeasurement {
    pub path_index: usize,
    pub paint_operator: String,
    pub length: Option<f64>,
    pub length_uncertainty: Option<f64>,
    pub area: Option<f64>,
    pub area_uncertainty: Option<f64>,
}

pub fn measure(
    document: &GeometryDocument,
    units_per_pdf_point: f64,
    unit: &str,
    scale_uncertainty_percent: f64,
) -> Result<MeasurementReport, String> {
    validate_calibration(units_per_pdf_point, unit, scale_uncertainty_percent)?;

    let pages = document
        .pages
        .iter()
        .map(|page| measure_page(page, units_per_pdf_point, scale_uncertainty_percent))
        .collect::<Vec<_>>();

    if pages
        .iter()
        .flat_map(|page| &page.measurements)
        .any(|measurement| {
            [
                measurement.length,
                measurement.length_uncertainty,
                measurement.area,
                measurement.area_uncertainty,
            ]
            .into_iter()
            .flatten()
            .any(|value| !value.is_finite())
        })
    {
        return Err("measurement overflowed the supported numeric range".to_owned());
    }

    if document
        .pages
        .iter()
        .flat_map(|page| &page.paths)
        .flat_map(|path| &path.segments)
        .any(|segment| match segment {
            PathSegment::MoveTo { x, y } | PathSegment::LineTo { x, y } => {
                !x.is_finite() || !y.is_finite()
            }
            PathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x3,
                y3,
            } => {
                !x1.is_finite()
                    || !y1.is_finite()
                    || !x2.is_finite()
                    || !y2.is_finite()
                    || !x3.is_finite()
                    || !y3.is_finite()
            }
            PathSegment::Close => false,
        })
    {
        return Err("geometry contains non-finite coordinates".to_owned());
    }

    Ok(MeasurementReport {
        page_count: pages.len(),
        calibration: Calibration {
            units_per_pdf_point,
            unit: unit.to_owned(),
            scale_uncertainty_percent,
        },
        pages,
        caveat: "Measurements use extracted PDF path centerlines and explicit user calibration. Curved paths are not measured. Areas are reported only for a single closed, straight-segment subpath; compound paths are excluded because hole and fill-rule semantics are not resolved. Stroke width, fill rules, clipping, symbols, text, Form XObjects, and drawing semantics are not interpreted. Verify calibration and geometry against the original drawing; these are not certified quantities or BOQ values.",
    })
}

fn validate_calibration(
    units_per_pdf_point: f64,
    unit: &str,
    scale_uncertainty_percent: f64,
) -> Result<(), String> {
    let area_scale = units_per_pdf_point * units_per_pdf_point;
    if !units_per_pdf_point.is_finite()
        || units_per_pdf_point <= 0.0
        || !area_scale.is_finite()
        || area_scale == 0.0
    {
        return Err("units_per_pdf_point must be a finite positive number".to_owned());
    }
    if !matches!(unit, "mm" | "cm" | "m" | "in" | "ft") {
        return Err("unit must be one of mm, cm, m, in, or ft".to_owned());
    }
    if !scale_uncertainty_percent.is_finite() || !(0.0..=100.0).contains(&scale_uncertainty_percent)
    {
        return Err("scale_uncertainty_percent must be between 0 and 100".to_owned());
    }
    Ok(())
}

fn measure_page(
    page: &GeometryPage,
    units_per_pdf_point: f64,
    scale_uncertainty_percent: f64,
) -> PageMeasurements {
    let measurements: Vec<_> = page
        .paths
        .iter()
        .enumerate()
        .map(|(path_index, path)| {
            measure_path(
                path_index,
                path,
                units_per_pdf_point,
                scale_uncertainty_percent,
            )
        })
        .collect();

    PageMeasurements {
        page_number: page.page_number,
        measured_path_count: measurements.iter().filter(|m| m.length.is_some()).count(),
        unsupported_curve_path_count: measurements.iter().filter(|m| m.length.is_none()).count(),
        unsupported_area_path_count: measurements
            .iter()
            .filter(|m| m.length.is_some() && m.area.is_none())
            .count(),
        measurements,
    }
}

fn measure_path(
    path_index: usize,
    path: &VectorPath,
    units_per_pdf_point: f64,
    scale_uncertainty_percent: f64,
) -> PathMeasurement {
    let mut length_points = 0.0;
    let mut area_points_squared = 0.0;
    let mut has_curve = false;
    let mut all_subpaths_closed = true;
    let mut saw_subpath = false;
    let mut subpath_count = 0usize;
    let mut vertices: Vec<(f64, f64)> = Vec::new();

    let finish_subpath = |vertices: &mut Vec<(f64, f64)>,
                          closed: bool,
                          area: &mut f64,
                          all_closed: &mut bool,
                          saw: &mut bool| {
        if vertices.is_empty() {
            return;
        }
        *saw = true;
        if closed && vertices.len() >= 3 {
            let mut twice_area = 0.0;
            for index in 0..vertices.len() {
                let (x1, y1) = vertices[index];
                let (x2, y2) = vertices[(index + 1) % vertices.len()];
                twice_area += x1 * y2 - x2 * y1;
            }
            *area += twice_area.abs() * 0.5;
        } else {
            *all_closed = false;
        }
        vertices.clear();
    };

    let mut subpath_closed = false;
    let mut current = None;
    let mut start = None;

    for segment in &path.segments {
        match segment {
            PathSegment::MoveTo { x, y } => {
                finish_subpath(
                    &mut vertices,
                    subpath_closed,
                    &mut area_points_squared,
                    &mut all_subpaths_closed,
                    &mut saw_subpath,
                );
                vertices.push((*x, *y));
                subpath_count += 1;
                current = Some((*x, *y));
                start = Some((*x, *y));
                subpath_closed = false;
            }
            PathSegment::LineTo { x, y } => {
                let point = (*x, *y);
                if let Some(previous) = current {
                    length_points += distance(previous, point);
                }
                vertices.push(point);
                current = Some(point);
            }
            PathSegment::CurveTo { .. } => {
                has_curve = true;
            }
            PathSegment::Close => {
                if let (Some(previous), Some(first)) = (current, start) {
                    length_points += distance(previous, first);
                    current = Some(first);
                    subpath_closed = true;
                }
            }
        }
    }

    finish_subpath(
        &mut vertices,
        subpath_closed,
        &mut area_points_squared,
        &mut all_subpaths_closed,
        &mut saw_subpath,
    );

    let length = if has_curve {
        None
    } else {
        Some(length_points * units_per_pdf_point)
    };
    let area = if has_curve || !saw_subpath || !all_subpaths_closed || subpath_count != 1 {
        None
    } else {
        Some(area_points_squared * units_per_pdf_point.powi(2))
    };
    let uncertainty_fraction = scale_uncertainty_percent / 100.0;

    PathMeasurement {
        path_index,
        paint_operator: path.paint_operator.clone(),
        length,
        length_uncertainty: length.map(|value| value * uncertainty_fraction),
        area,
        area_uncertainty: area.map(|value| value * 2.0 * uncertainty_fraction),
    }
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(paths: Vec<VectorPath>) -> GeometryPage {
        GeometryPage {
            page_number: 1,
            media_box: [0.0, 0.0, 200.0, 100.0],
            crop_box: [0.0, 0.0, 200.0, 100.0],
            rotation_degrees: 0,
            width: 200.0,
            height: 100.0,
            coordinate_system: "crop_box_top_left_points",
            paths,
            unsupported_geometry_operators: vec![],
            unsupported_geometry_operator_count: 0,
        }
    }

    fn document(paths: Vec<VectorPath>) -> GeometryDocument {
        GeometryDocument {
            page_count: 1,
            pages: vec![page(paths)],
        }
    }

    fn line_path(segments: Vec<PathSegment>) -> VectorPath {
        VectorPath {
            segments,
            paint_operator: "S".to_owned(),
        }
    }

    #[test]
    fn measures_scaled_line_length_and_uncertainty() {
        let doc = document(vec![line_path(vec![
            PathSegment::MoveTo { x: 0.0, y: 0.0 },
            PathSegment::LineTo { x: 3.0, y: 4.0 },
        ])]);
        let report = measure(&doc, 2.0, "m", 5.0).unwrap();
        let result = &report.pages[0].measurements[0];

        assert_eq!(result.length, Some(10.0));
        assert_eq!(result.length_uncertainty, Some(0.5));
        assert_eq!(result.area, None);
    }

    #[test]
    fn measures_closed_polygon_area_and_area_uncertainty() {
        let doc = document(vec![line_path(vec![
            PathSegment::MoveTo { x: 0.0, y: 0.0 },
            PathSegment::LineTo { x: 4.0, y: 0.0 },
            PathSegment::LineTo { x: 4.0, y: 3.0 },
            PathSegment::LineTo { x: 0.0, y: 3.0 },
            PathSegment::Close,
        ])]);
        let report = measure(&doc, 1.0, "m", 2.0).unwrap();
        let result = &report.pages[0].measurements[0];

        assert_eq!(result.length, Some(14.0));
        assert_eq!(result.area, Some(12.0));
        assert_eq!(result.area_uncertainty, Some(0.48));
    }

    #[test]
    fn does_not_report_area_for_open_or_curved_paths() {
        let doc = document(vec![
            line_path(vec![
                PathSegment::MoveTo { x: 0.0, y: 0.0 },
                PathSegment::LineTo { x: 2.0, y: 0.0 },
            ]),
            line_path(vec![
                PathSegment::MoveTo { x: 0.0, y: 0.0 },
                PathSegment::CurveTo {
                    x1: 1.0,
                    y1: 1.0,
                    x2: 2.0,
                    y2: 1.0,
                    x3: 3.0,
                    y3: 0.0,
                },
                PathSegment::Close,
            ]),
        ]);
        let report = measure(&doc, 1.0, "mm", 0.0).unwrap();

        assert_eq!(report.pages[0].measurements[0].area, None);
        assert_eq!(report.pages[0].measurements[1].length, None);
        assert_eq!(report.pages[0].unsupported_curve_path_count, 1);
    }

    #[test]
    fn rejects_non_finite_geometry_and_numeric_overflow() {
        let invalid = document(vec![line_path(vec![
            PathSegment::MoveTo {
                x: f64::NAN,
                y: 0.0,
            },
            PathSegment::LineTo { x: 1.0, y: 0.0 },
        ])]);
        assert!(measure(&invalid, 1.0, "m", 0.0).is_err());

        let large = document(vec![line_path(vec![
            PathSegment::MoveTo { x: 0.0, y: 0.0 },
            PathSegment::LineTo { x: 1.0e308, y: 0.0 },
        ])]);
        assert!(measure(&large, 2.0, "m", 0.0).is_err());
    }

    #[test]
    fn rejects_invalid_calibration() {
        let doc = document(vec![]);
        assert!(measure(&doc, 0.0, "m", 0.0).is_err());
        assert!(measure(&doc, f64::NAN, "m", 0.0).is_err());
        assert!(measure(&doc, 1.0, "yards", 0.0).is_err());
        assert!(measure(&doc, 1.0, "m", 101.0).is_err());
    }
}
