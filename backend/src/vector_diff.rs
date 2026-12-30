use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::geometry::{self, GeometryDocument, GeometryPage, VectorPath};

const COORDINATE_QUANTIZATION_POINTS: f64 = 0.1;
const PAGE_DIMENSION_TOLERANCE_POINTS: f64 = 0.01;

#[derive(Debug, Serialize)]
pub struct VectorComparison {
    pub page_count: usize,
    pub added_path_count: usize,
    pub removed_path_count: usize,
    pub pages: Vec<VectorPageComparison>,
    pub geometry_coverage: &'static str,
    pub coordinate_quantization_points: f64,
    pub caveat: &'static str,
}

#[derive(Debug, Serialize)]
pub struct VectorPageComparison {
    pub page_number: u32,
    pub width: f64,
    pub height: f64,
    pub added_paths: Vec<PathChange>,
    pub removed_paths: Vec<PathChange>,
    pub unchanged_path_count: usize,
    pub previous_unsupported_operators: Vec<String>,
    pub current_unsupported_operators: Vec<String>,
    pub previous_unsupported_operator_count: usize,
    pub current_unsupported_operator_count: usize,
}

#[derive(Debug, Serialize)]
pub struct PathChange {
    pub path_index: usize,
    pub paint_operator: String,
    pub segment_count: usize,
}

pub fn compare(previous_pdf: &[u8], current_pdf: &[u8]) -> Result<VectorComparison, String> {
    let previous = geometry::extract(previous_pdf)?;
    let current = geometry::extract(current_pdf)?;
    compare_documents(&previous, &current)
}

pub fn compare_documents(
    previous: &GeometryDocument,
    current: &GeometryDocument,
) -> Result<VectorComparison, String> {
    if previous.page_count != current.page_count || previous.pages.len() != current.pages.len() {
        return Err("vector comparison requires PDFs with the same page count".to_owned());
    }

    let mut pages = Vec::with_capacity(previous.pages.len());
    let mut added_path_count = 0;
    let mut removed_path_count = 0;

    for (old_page, new_page) in previous.pages.iter().zip(&current.pages) {
        validate_page_pair(old_page, new_page)?;
        let diff = compare_page(old_page, new_page)?;
        added_path_count += diff.added_paths.len();
        removed_path_count += diff.removed_paths.len();
        pages.push(diff);
    }

    Ok(VectorComparison {
        page_count: pages.len(),
        added_path_count,
        removed_path_count,
        pages,
        geometry_coverage: "partial",
        coordinate_quantization_points: COORDINATE_QUANTIZATION_POINTS,
        caveat: "Compares extracted path geometry only. Form XObjects, clipping, stroke, color, and other unsupported graphics semantics are not compared. Moved or reshaped paths are reported as removed and added. Review against the source drawings; this is not an engineering approval or measurement.",
    })
}

fn validate_page_pair(previous: &GeometryPage, current: &GeometryPage) -> Result<(), String> {
    if previous.page_number != current.page_number {
        return Err("PDF page ordering does not match".to_owned());
    }
    if previous.rotation_degrees != current.rotation_degrees {
        return Err(format!(
            "page {} has different page rotations",
            previous.page_number
        ));
    }
    if (previous.width - current.width).abs() > PAGE_DIMENSION_TOLERANCE_POINTS
        || (previous.height - current.height).abs() > PAGE_DIMENSION_TOLERANCE_POINTS
    {
        return Err(format!(
            "page {} has different normalized page dimensions",
            previous.page_number
        ));
    }
    Ok(())
}

fn compare_page(
    previous: &GeometryPage,
    current: &GeometryPage,
) -> Result<VectorPageComparison, String> {
    let mut unmatched: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, path) in previous.paths.iter().enumerate() {
        unmatched
            .entry(path_signature(path)?)
            .or_default()
            .push(index);
    }

    let mut added_paths = Vec::new();
    let mut unchanged_path_count = 0;
    for (index, path) in current.paths.iter().enumerate() {
        let signature = path_signature(path)?;
        if let Some(indices) = unmatched.get_mut(&signature) {
            if indices.pop().is_some() {
                unchanged_path_count += 1;
                continue;
            }
        }
        added_paths.push(path_change(index, path));
    }

    let mut removed_paths = Vec::new();
    for indices in unmatched.values() {
        for index in indices {
            removed_paths.push(path_change(*index, &previous.paths[*index]));
        }
    }
    removed_paths.sort_by_key(|change| change.path_index);

    Ok(VectorPageComparison {
        page_number: previous.page_number,
        width: previous.width,
        height: previous.height,
        added_paths,
        removed_paths,
        unchanged_path_count,
        previous_unsupported_operators: previous.unsupported_geometry_operators.clone(),
        current_unsupported_operators: current.unsupported_geometry_operators.clone(),
        previous_unsupported_operator_count: previous.unsupported_geometry_operator_count,
        current_unsupported_operator_count: current.unsupported_geometry_operator_count,
    })
}

fn path_change(path_index: usize, path: &VectorPath) -> PathChange {
    PathChange {
        path_index,
        paint_operator: path.paint_operator.clone(),
        segment_count: path.segments.len(),
    }
}

fn path_signature(path: &VectorPath) -> Result<String, String> {
    let mut signature = path.paint_operator.clone();
    for segment in &path.segments {
        match segment {
            crate::geometry::PathSegment::MoveTo { x, y } => {
                write!(signature, "|M{},{}", quantize(*x)?, quantize(*y)?).unwrap();
            }
            crate::geometry::PathSegment::LineTo { x, y } => {
                write!(signature, "|L{},{}", quantize(*x)?, quantize(*y)?).unwrap();
            }
            crate::geometry::PathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x3,
                y3,
            } => {
                write!(
                    signature,
                    "|C{},{},{},{},{},{}",
                    quantize(*x1)?,
                    quantize(*y1)?,
                    quantize(*x2)?,
                    quantize(*y2)?,
                    quantize(*x3)?,
                    quantize(*y3)?
                )
                .unwrap();
            }
            crate::geometry::PathSegment::Close => signature.push_str("|Z"),
        }
    }
    Ok(signature)
}

fn quantize(value: f64) -> Result<i64, String> {
    let scaled = value / COORDINATE_QUANTIZATION_POINTS;
    if !scaled.is_finite() || scaled < i64::MIN as f64 || scaled > i64::MAX as f64 {
        return Err("path contains a coordinate outside the supported comparison range".to_owned());
    }
    Ok(scaled.round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{GeometryPage, PathSegment, VectorPath};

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

    fn line(x: f64, paint_operator: &str) -> VectorPath {
        VectorPath {
            segments: vec![
                PathSegment::MoveTo { x, y: 10.0 },
                PathSegment::LineTo {
                    x: x + 20.0,
                    y: 10.0,
                },
            ],
            paint_operator: paint_operator.to_owned(),
        }
    }

    fn document(page: GeometryPage) -> GeometryDocument {
        GeometryDocument {
            page_count: 1,
            pages: vec![page],
        }
    }

    #[test]
    fn reports_added_and_removed_paths_and_keeps_unchanged_paths() {
        let previous = document(page(vec![line(10.0, "S"), line(40.0, "S")]));
        let current = document(page(vec![line(10.04, "S"), line(80.0, "S")]));

        let result = compare_documents(&previous, &current).unwrap();

        assert_eq!(result.pages[0].unchanged_path_count, 1);
        assert_eq!(result.pages[0].added_paths[0].path_index, 1);
        assert_eq!(result.pages[0].removed_paths[0].path_index, 1);
        assert_eq!(result.added_path_count, 1);
        assert_eq!(result.removed_path_count, 1);
        assert_eq!(result.geometry_coverage, "partial");
    }

    #[test]
    fn paint_operator_changes_are_not_silently_matched() {
        let previous = document(page(vec![line(10.0, "S")]));
        let current = document(page(vec![line(10.0, "f")]));

        let result = compare_documents(&previous, &current).unwrap();

        assert_eq!(result.added_path_count, 1);
        assert_eq!(result.removed_path_count, 1);
    }

    #[test]
    fn rejects_different_page_dimensions() {
        let previous = document(page(vec![]));
        let mut changed = page(vec![]);
        changed.width = 201.0;

        assert!(compare_documents(&previous, &document(changed)).is_err());
    }

    #[test]
    fn rejects_non_finite_path_coordinates() {
        let previous = document(page(vec![line(10.0, "S")]));
        let current = document(page(vec![line(f64::NAN, "S")]));

        assert!(compare_documents(&previous, &current).is_err());
    }
}
