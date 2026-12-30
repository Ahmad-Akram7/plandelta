use std::collections::BTreeSet;

use lopdf::{content::Operation, Document, Object};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct GeometryDocument {
    pub page_count: usize,
    pub pages: Vec<GeometryPage>,
}

#[derive(Debug, Serialize)]
pub struct GeometryPage {
    pub page_number: u32,
    pub media_box: [f64; 4],
    pub crop_box: [f64; 4],
    pub rotation_degrees: i64,
    pub width: f64,
    pub height: f64,
    pub coordinate_system: &'static str,
    pub paths: Vec<VectorPath>,
    pub unsupported_geometry_operators: Vec<String>,
    pub unsupported_geometry_operator_count: usize,
}

#[derive(Debug, Serialize)]
pub struct VectorPath {
    pub segments: Vec<PathSegment>,
    pub paint_operator: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PathSegment {
    MoveTo {
        x: f64,
        y: f64,
    },
    LineTo {
        x: f64,
        y: f64,
    },
    CurveTo {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        x3: f64,
        y3: f64,
    },
    Close,
}

#[derive(Clone, Copy)]
struct Matrix([f64; 6]);

impl Matrix {
    const ID: Self = Self([1., 0., 0., 1., 0., 0.]);

    fn point(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    fn concat(self, r: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = r.0;
        Self([
            a * g + c * h,
            b * g + d * h,
            a * i + c * j,
            b * i + d * j,
            a * k + c * l + e,
            b * k + d * l + f,
        ])
    }
}

pub fn extract(bytes: &[u8]) -> Result<GeometryDocument, String> {
    let doc = Document::load_mem(bytes).map_err(|_| "PDF parsing failed".to_owned())?;
    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err("PDF contains no pages".into());
    }
    if pages.len() > 500 {
        return Err("PDF exceeds the 500-page limit".into());
    }

    let mut out = Vec::new();
    let mut count = 0usize;

    for (n, id) in pages {
        let mb = page_box(&doc, id, b"MediaBox")?;

        // Distinguish absent CropBox from malformed CropBox.
        let cb = match page_box_optional(&doc, id, b"CropBox")? {
            Some(cb) => cb,
            None => mb,
        };

        let raw_rotation = inherited(&doc, id, b"Rotate")
            .and_then(|v| num(&v))
            .unwrap_or(0.0);
        let normalized_rotation = validate_rotation(n, raw_rotation)?;

        let page_matrix = page_space_matrix(cb, normalized_rotation);
        let width = if normalized_rotation % 180 == 0 {
            cb[2] - cb[0]
        } else {
            cb[3] - cb[1]
        };
        let height = if normalized_rotation % 180 == 0 {
            cb[3] - cb[1]
        } else {
            cb[2] - cb[0]
        };
        if width <= 0.0 || height <= 0.0 {
            return Err(format!("page {n} has invalid CropBox dimensions"));
        }

        let content = doc
            .get_and_decode_page_content(id)
            .map_err(|_| format!("could not decode page {n} content"))?;
        count += content.operations.len();
        if count > 100_000 {
            return Err("PDF exceeds the 100000-operator limit".into());
        }

        let extraction = paths(&content.operations)?;
        let mut extracted = extraction.paths;
        for path in &mut extracted {
            for segment in &mut path.segments {
                transform_segment(segment, page_matrix);
                if !segment_coordinates_are_finite(segment) {
                    return Err(format!("page {n} contains non-finite path coordinates"));
                }
            }
        }

        out.push(GeometryPage {
            page_number: n,
            media_box: mb,
            crop_box: cb,
            rotation_degrees: normalized_rotation,
            width,
            height,
            coordinate_system: "crop_box_top_left_points",
            paths: extracted,
            unsupported_geometry_operators: extraction.unsupported_operators.into_iter().collect(),
            unsupported_geometry_operator_count: extraction.unsupported_geometry_operator_count,
        });
    }

    Ok(GeometryDocument {
        page_count: out.len(),
        pages: out,
    })
}

/// Validate the raw rotation value before converting to an integer.
/// Rejects non-finite values and anything that is not an exact multiple of 90.
fn validate_rotation(page_number: u32, raw: f64) -> Result<i64, String> {
    if !raw.is_finite() {
        return Err(format!("page {page_number} has non-finite rotation {raw}"));
    }
    if raw.fract() != 0.0 {
        return Err(format!(
            "page {page_number} has non-integer rotation {raw}; expected a multiple of 90 degrees"
        ));
    }
    let rounded = raw as i64;
    if rounded % 90 != 0 {
        return Err(format!(
            "page {page_number} has unsupported rotation {rounded}; expected a multiple of 90 degrees"
        ));
    }
    Ok(rounded.rem_euclid(360))
}

struct PathExtraction {
    paths: Vec<VectorPath>,
    unsupported_operators: BTreeSet<String>,
    unsupported_geometry_operator_count: usize,
}

fn paths(ops: &[Operation]) -> Result<PathExtraction, String> {
    let mut m = Matrix::ID;
    let mut stack: Vec<Matrix> = Vec::new();
    let mut cur: Vec<PathSegment> = Vec::new();
    let mut current_point: Option<(f64, f64)> = None;
    let mut subpath_start: Option<(f64, f64)> = None;
    let mut out: Vec<VectorPath> = Vec::new();
    let mut unsupported_operators = BTreeSet::new();
    let mut unsupported_geometry_operator_count = 0usize;

    for op in ops {
        let v: Vec<f64> = op
            .operands
            .iter()
            .map(num)
            .collect::<Option<_>>()
            .unwrap_or_default();
        let expected_operands = match op.operator.as_str() {
            "cm" => Some(6),
            "m" | "l" => Some(2),
            "c" => Some(6),
            "v" | "y" | "re" => Some(4),
            _ => None,
        };
        if let Some(expected) = expected_operands {
            if v.len() != expected || v.iter().any(|value| !value.is_finite()) {
                return Err(format!("invalid operands for PDF operator {}", op.operator));
            }
        }

        match op.operator.as_str() {
            "q" => stack.push(m),
            "Q" => m = stack.pop().ok_or("unbalanced graphics state")?,
            "cm" if v.len() == 6 => {
                m = m.concat(Matrix([v[0], v[1], v[2], v[3], v[4], v[5]]));
            }
            "m" if v.len() == 2 => {
                let point = m.point(v[0], v[1]);
                cur.push(PathSegment::MoveTo {
                    x: point.0,
                    y: point.1,
                });
                current_point = Some(point);
                subpath_start = Some(point);
            }
            "l" if v.len() == 2 => {
                if current_point.is_none() {
                    return Err("line operator l has no current point".to_owned());
                }
                let point = m.point(v[0], v[1]);
                cur.push(PathSegment::LineTo {
                    x: point.0,
                    y: point.1,
                });
                current_point = Some(point);
            }
            "c" if v.len() == 6 => {
                if current_point.is_none() {
                    return Err("curve operator c has no current point".to_owned());
                }
                let p1 = m.point(v[0], v[1]);
                let p2 = m.point(v[2], v[3]);
                let p3 = m.point(v[4], v[5]);
                cur.push(PathSegment::CurveTo {
                    x1: p1.0,
                    y1: p1.1,
                    x2: p2.0,
                    y2: p2.1,
                    x3: p3.0,
                    y3: p3.1,
                });
                current_point = Some(p3);
            }
            "v" if v.len() == 4 => {
                let p1 = current_point.ok_or("curve operator v has no current point")?;
                let p2 = m.point(v[0], v[1]);
                let p3 = m.point(v[2], v[3]);
                cur.push(PathSegment::CurveTo {
                    x1: p1.0,
                    y1: p1.1,
                    x2: p2.0,
                    y2: p2.1,
                    x3: p3.0,
                    y3: p3.1,
                });
                current_point = Some(p3);
            }
            "y" if v.len() == 4 => {
                if current_point.is_none() {
                    return Err("curve operator y has no current point".to_owned());
                }
                let p1 = m.point(v[0], v[1]);
                let p3 = m.point(v[2], v[3]);
                cur.push(PathSegment::CurveTo {
                    x1: p1.0,
                    y1: p1.1,
                    x2: p3.0,
                    y2: p3.1,
                    x3: p3.0,
                    y3: p3.1,
                });
                current_point = Some(p3);
            }
            "re" if v.len() == 4 => {
                let first = m.point(v[0], v[1]);
                cur.push(PathSegment::MoveTo {
                    x: first.0,
                    y: first.1,
                });
                for (x, y) in [
                    (v[0] + v[2], v[1]),
                    (v[0] + v[2], v[1] + v[3]),
                    (v[0], v[1] + v[3]),
                ] {
                    let point = m.point(x, y);
                    cur.push(PathSegment::LineTo {
                        x: point.0,
                        y: point.1,
                    });
                }
                cur.push(PathSegment::Close);
                current_point = Some(first);
                subpath_start = Some(first);
            }
            "h" => {
                cur.push(PathSegment::Close);
                current_point = subpath_start;
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                if !cur.is_empty() {
                    if matches!(op.operator.as_str(), "s" | "b" | "b*") {
                        cur.push(PathSegment::Close);
                    }
                    out.push(VectorPath {
                        segments: std::mem::take(&mut cur),
                        paint_operator: op.operator.clone(),
                    });
                }
                current_point = None;
                subpath_start = None;
            }
            "n" => {
                cur.clear();
                current_point = None;
                subpath_start = None;
            }
            // These operators affect clipping, painting, or invoked XObjects. The
            // path coordinates remain extractable, but their rendered semantics
            // are not represented by this geometry API.
            "w" | "J" | "j" | "M" | "d" | "ri" | "i" | "gs" | "Do" | "sh" | "W" | "W*" | "G"
            | "g" | "RG" | "rg" | "K" | "k" | "CS" | "cs" | "SC" | "SCN" | "sc" | "scn" => {
                unsupported_operators.insert(op.operator.clone());
                unsupported_geometry_operator_count += 1;
            }
            _ => {}
        }
    }

    if !stack.is_empty() {
        return Err("unbalanced graphics state".to_owned());
    }

    Ok(PathExtraction {
        paths: out,
        unsupported_operators,
        unsupported_geometry_operator_count,
    })
}

/// Walks the page tree looking for `key` on the page or any ancestor.
/// Returns `None` if the key is genuinely absent along the whole chain.
fn inherited(doc: &Document, id: (u32, u16), key: &[u8]) -> Option<Object> {
    let mut current = id;
    for _ in 0..32 {
        let d = doc.get_dictionary(current).ok()?;
        if let Ok(v) = d.get_deref(key, doc) {
            return Some(v.clone());
        }
        current = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// Returns `Ok(None)` if the key is genuinely absent (or inherited as absent).
/// Returns `Err` if the key is present but malformed.
fn page_box_optional(
    doc: &Document,
    id: (u32, u16),
    key: &[u8],
) -> Result<Option<[f64; 4]>, String> {
    let label = String::from_utf8_lossy(key);
    let o = match inherited(doc, id, key) {
        Some(o) => o,
        None => return Ok(None),
    };
    let a = match o {
        Object::Array(a) if a.len() == 4 => a,
        _ => return Err(format!("invalid {label}")),
    };
    let v: Vec<f64> = a
        .iter()
        .map(num)
        .collect::<Option<_>>()
        .ok_or_else(|| format!("invalid {label}"))?;
    if v.iter().any(|x| !x.is_finite()) || v[2] <= v[0] || v[3] <= v[1] {
        return Err(format!("invalid {label} bounds"));
    }
    Ok(Some([v[0], v[1], v[2], v[3]]))
}

fn page_box(doc: &Document, id: (u32, u16), key: &[u8]) -> Result<[f64; 4], String> {
    let label = String::from_utf8_lossy(key);
    page_box_optional(doc, id, key)?.ok_or_else(|| format!("missing {label}"))
}

fn page_space_matrix(b: [f64; 4], rotation: i64) -> Matrix {
    let [llx, lly, urx, ury] = b;
    match rotation {
        0 => Matrix([1.0, 0.0, 0.0, -1.0, -llx, ury]),
        90 => Matrix([0.0, 1.0, 1.0, 0.0, -lly, -llx]),
        180 => Matrix([-1.0, 0.0, 0.0, 1.0, urx, -lly]),
        270 => Matrix([0.0, -1.0, -1.0, 0.0, ury, urx]),
        _ => unreachable!("rotation is validated before use"),
    }
}

fn segment_coordinates_are_finite(segment: &PathSegment) -> bool {
    match segment {
        PathSegment::MoveTo { x, y } | PathSegment::LineTo { x, y } => {
            x.is_finite() && y.is_finite()
        }
        PathSegment::CurveTo {
            x1,
            y1,
            x2,
            y2,
            x3,
            y3,
        } => [*x1, *y1, *x2, *y2, *x3, *y3]
            .iter()
            .all(|value| value.is_finite()),
        PathSegment::Close => true,
    }
}

fn transform_segment(segment: &mut PathSegment, matrix: Matrix) {
    match segment {
        PathSegment::MoveTo { x, y } | PathSegment::LineTo { x, y } => {
            (*x, *y) = matrix.point(*x, *y)
        }
        PathSegment::CurveTo {
            x1,
            y1,
            x2,
            y2,
            x3,
            y3,
        } => {
            (*x1, *y1) = matrix.point(*x1, *y1);
            (*x2, *y2) = matrix.point(*x2, *y2);
            (*x3, *y3) = matrix.point(*x3, *y3);
        }
        PathSegment::Close => {}
    }
}

fn num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(v) => Some(*v as f64),
        Object::Real(v) => Some(f64::from(*v)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{content::Content, dictionary, Stream};

    fn sample(ops: Vec<Operation>) -> Vec<u8> {
        let mut d = Document::with_version("1.7");
        let ps = d.new_object_id();
        let c = d.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let p = d.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => ps,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
            "Contents" => c,
        });
        d.objects.insert(
            ps,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![p.into()],
                "Count" => 1,
            }),
        );
        let root = d.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => ps,
        });
        d.trailer.set("Root", root);
        let mut b = Vec::new();
        d.save_to(&mut b).unwrap();
        b
    }

    #[test]
    fn expands_curve_shorthand_operators() {
        let g = extract(&sample(vec![
            Operation::new("m", vec![10.into(), 20.into()]),
            Operation::new("v", vec![30.into(), 40.into(), 50.into(), 60.into()]),
            Operation::new("y", vec![60.into(), 30.into(), 80.into(), 20.into()]),
            Operation::new("S", vec![]),
        ]))
        .unwrap();

        let segments = &g.pages[0].paths[0].segments;
        assert!(matches!(
            segments[1],
            PathSegment::CurveTo {
                x1: 10.0,
                y1: 80.0,
                x2: 30.0,
                y2: 60.0,
                x3: 50.0,
                y3: 40.0
            }
        ));
        assert!(matches!(
            segments[2],
            PathSegment::CurveTo {
                x1: 60.0,
                y1: 70.0,
                x2: 80.0,
                y2: 80.0,
                x3: 80.0,
                y3: 80.0
            }
        ));
    }

    #[test]
    fn reports_unrepresented_paint_and_xobject_semantics() {
        let g = extract(&sample(vec![
            Operation::new("w", vec![2.into()]),
            Operation::new("Do", vec![lopdf::Object::Name(b"X1".to_vec())]),
            Operation::new("m", vec![1.into(), 2.into()]),
            Operation::new("l", vec![3.into(), 4.into()]),
            Operation::new("S", vec![]),
        ]))
        .unwrap();

        assert_eq!(g.pages[0].unsupported_geometry_operator_count, 2);
        assert_eq!(
            g.pages[0].unsupported_geometry_operators,
            vec!["Do".to_owned(), "w".to_owned()]
        );
    }

    #[test]
    fn rejects_invalid_path_operand_arity() {
        let result = extract(&sample(vec![
            Operation::new("m", vec![10.into()]),
            Operation::new("S", vec![]),
        ]));
        assert!(result
            .unwrap_err()
            .contains("invalid operands for PDF operator m"));
    }

    #[test]
    fn rejects_line_and_curve_commands_without_current_point() {
        let line = extract(&sample(vec![
            Operation::new("l", vec![10.into(), 20.into()]),
            Operation::new("S", vec![]),
        ]));
        assert!(line
            .unwrap_err()
            .contains("line operator l has no current point"));

        let curve = extract(&sample(vec![
            Operation::new(
                "c",
                vec![1.into(), 2.into(), 3.into(), 4.into(), 5.into(), 6.into()],
            ),
            Operation::new("S", vec![]),
        ]));
        assert!(curve
            .unwrap_err()
            .contains("curve operator c has no current point"));
    }

    #[test]
    fn rejects_unbalanced_graphics_state() {
        let result = extract(&sample(vec![
            Operation::new("q", vec![]),
            Operation::new("m", vec![1.into(), 2.into()]),
            Operation::new("l", vec![3.into(), 4.into()]),
            Operation::new("S", vec![]),
        ]));
        assert_eq!(result.unwrap_err(), "unbalanced graphics state");
    }

    #[test]
    fn transforms_path_points() {
        let g = extract(&sample(vec![
            Operation::new(
                "cm",
                vec![2.into(), 0.into(), 0.into(), 2.into(), 10.into(), 5.into()],
            ),
            Operation::new("m", vec![1.into(), 2.into()]),
            Operation::new("l", vec![3.into(), 4.into()]),
            Operation::new("S", vec![]),
        ]))
        .unwrap();

        // cm [2, 0, 0, 2, 10, 5] maps (1, 2) -> (12, 9) and (3, 4) -> (16, 13).
        // The page matrix for rotation 0 on MediaBox [0, 0, 200, 100] is
        // (x, y) -> (x, 100 - y), so the final page-space points are
        // (12, 91) and (16, 87).
        assert!(matches!(
            g.pages[0].paths[0].segments[0],
            PathSegment::MoveTo { x: 12., y: 91. }
        ));
        assert!(matches!(
            g.pages[0].paths[0].segments[1],
            PathSegment::LineTo { x: 16., y: 87. }
        ));
    }

    #[test]
    fn expands_rectangles() {
        let g = extract(&sample(vec![
            Operation::new("re", vec![1.into(), 2.into(), 3.into(), 4.into()]),
            Operation::new("f", vec![]),
        ]))
        .unwrap();
        assert_eq!(g.pages[0].paths[0].segments.len(), 5);
    }

    #[test]
    fn crop_box_top_left_origin_is_normalized() {
        let matrix = page_space_matrix([10.0, 20.0, 210.0, 120.0], 0);
        assert_eq!(matrix.point(10.0, 120.0), (0.0, 0.0));
        assert_eq!(matrix.point(210.0, 20.0), (200.0, 100.0));
    }

    #[test]
    fn rotations_map_crop_box_corners_to_positive_page_space() {
        let b = [10.0, 20.0, 210.0, 120.0];
        assert_eq!(page_space_matrix(b, 90).point(10.0, 20.0), (0.0, 0.0));
        assert_eq!(page_space_matrix(b, 90).point(210.0, 120.0), (100.0, 200.0));
        assert_eq!(page_space_matrix(b, 180).point(210.0, 20.0), (0.0, 0.0));
        assert_eq!(page_space_matrix(b, 270).point(210.0, 120.0), (0.0, 0.0));
    }

    #[test]
    fn rotation_validation_rejects_non_multiples_and_non_finite() {
        assert_eq!(validate_rotation(1, 0.0).unwrap(), 0);
        assert_eq!(validate_rotation(1, 90.0).unwrap(), 90);
        assert_eq!(validate_rotation(1, 180.0).unwrap(), 180);
        assert_eq!(validate_rotation(1, 270.0).unwrap(), 270);
        assert_eq!(validate_rotation(1, 360.0).unwrap(), 0);
        assert_eq!(validate_rotation(1, -90.0).unwrap(), 270);

        assert!(validate_rotation(1, 45.0).is_err());
        assert!(validate_rotation(1, 90.5).is_err());
        assert!(validate_rotation(1, f64::NAN).is_err());
        assert!(validate_rotation(1, f64::INFINITY).is_err());
        assert!(validate_rotation(1, f64::NEG_INFINITY).is_err());
    }

    #[test]
    fn negative_rect_expands_with_negative_extent() {
        let g = extract(&sample(vec![
            Operation::new("re", vec![5.into(), 6.into(), (-2).into(), (-3).into()]),
            Operation::new("f", vec![]),
        ]))
        .unwrap();

        let segments = &g.pages[0].paths[0].segments;
        assert_eq!(segments.len(), 5);

        // The rectangle corners are emitted in the same order as the positive case:
        // (x, y) -> (x + w, y) -> (x + w, y + h) -> (x, y + h).
        // After the page matrix (rotation 0, MediaBox [0,0,200,100]) they are
        // mapped to (x, 100 - y).
        assert!(matches!(
            segments[0],
            PathSegment::MoveTo { x: 5.0, y: 94.0 }
        ));
        assert!(matches!(
            segments[1],
            PathSegment::LineTo { x: 3.0, y: 94.0 }
        ));
        assert!(matches!(
            segments[2],
            PathSegment::LineTo { x: 3.0, y: 97.0 }
        ));
        assert!(matches!(
            segments[3],
            PathSegment::LineTo { x: 5.0, y: 97.0 }
        ));
        assert!(matches!(segments[4], PathSegment::Close));
    }

    #[test]
    fn rotated_rect_uses_rotated_page_matrix() {
        // 90-degree page rotation: MediaBox [0,0,200,100] becomes 100x200.
        // Rectangle at (10,20) with size (30,40) under rotation 90 should map
        // corner (10,20) to (0,0)-ish according to page_space_matrix(b, 90).
        let mut d = Document::with_version("1.7");
        let ps = d.new_object_id();
        let c = d.add_object(Stream::new(
            dictionary! {},
            Content {
                operations: vec![
                    Operation::new("re", vec![10.into(), 20.into(), 30.into(), 40.into()]),
                    Operation::new("f", vec![]),
                ],
            }
            .encode()
            .unwrap(),
        ));
        let p = d.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => ps,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
            "Rotate" => 90,
            "Contents" => c,
        });
        d.objects.insert(
            ps,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![p.into()],
                "Count" => 1,
            }),
        );
        let root = d.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => ps,
        });
        d.trailer.set("Root", root);
        let mut b = Vec::new();
        d.save_to(&mut b).unwrap();

        let g = extract(&b).unwrap();
        let page = &g.pages[0];
        assert_eq!(page.rotation_degrees, 90);
        assert_eq!(page.width, 100.0);
        assert_eq!(page.height, 200.0);

        // With rotation 90, page matrix = [0, 1, 1, 0, -lly, -llx].
        // For MediaBox [0,0,200,100]: llx=0, lly=0, so (x,y) -> (y, x).
        let segments = &page.paths[0].segments;
        assert!(matches!(
            segments[0],
            PathSegment::MoveTo { x: 20.0, y: 10.0 }
        ));
        assert!(matches!(
            segments[1],
            PathSegment::LineTo { x: 20.0, y: 40.0 }
        ));
        assert!(matches!(
            segments[2],
            PathSegment::LineTo { x: 60.0, y: 40.0 }
        ));
        assert!(matches!(
            segments[3],
            PathSegment::LineTo { x: 60.0, y: 10.0 }
        ));
        assert!(matches!(segments[4], PathSegment::Close));
    }
}
