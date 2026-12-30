use std::collections::HashSet;

use lopdf::{content::Operation, Document, Object};
use serde::Serialize;

const MAX_PAGES: usize = 500;
const MAX_OPERATIONS: usize = 100_000;

#[derive(Debug, Serialize)]
pub struct PdfDocumentInfo {
    pub page_count: usize,
    pub pages: Vec<PdfPageInfo>,
}

#[derive(Debug, Serialize)]
pub struct PdfPageInfo {
    pub page_number: u32,
    pub media_box: [f64; 4],
    pub crop_box: [f64; 4],
    pub rotation_degrees: i64,
    pub operators: Vec<PdfOperator>,
}

#[derive(Debug, Serialize)]
pub struct PdfOperator {
    pub operator: String,
    pub kind: &'static str,
    pub operands: Vec<PdfOperand>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PdfOperand {
    Null,
    Boolean(bool),
    Number(f64),
    Name(String),
    StringHex(String),
    Array(Vec<PdfOperand>),
    Reference(String),
    Other(String),
}

const PATH_OPERATORS: &[&str] = &[
    "m", "l", "c", "v", "y", "h", "re", "S", "s", "f", "F", "f*", "B", "B*", "b", "b*", "n", "w",
    "J", "j", "M", "d", "ri", "i", "gs", "q", "Q", "cm", "Do", "sh",
];
const TEXT_OPERATORS: &[&str] = &[
    "BT", "ET", "Tc", "Tw", "Tz", "TL", "Tf", "Tr", "Ts", "Td", "TD", "Tm", "T*", "Tj", "TJ", "'",
    "\"",
];

pub fn inspect(bytes: &[u8]) -> Result<PdfDocumentInfo, String> {
    let document = Document::load_mem(bytes).map_err(|_| "PDF parsing failed".to_owned())?;
    let pages = document.get_pages();
    if pages.is_empty() {
        return Err("PDF contains no pages".to_owned());
    }
    if pages.len() > MAX_PAGES {
        return Err(format!("PDF exceeds the {MAX_PAGES}-page inspection limit"));
    }

    let mut inspected = Vec::with_capacity(pages.len());
    let mut operation_count = 0usize;

    for (page_number, page_id) in pages {
        let page = document
            .get_dictionary(page_id)
            .map_err(|_| "PDF page dictionary is invalid".to_owned())?;
        let media_box = page_box(&document, page_id, b"MediaBox")?;
        let crop_box = page_box(&document, page_id, b"CropBox")
            .or_else(|_| Ok::<[f64; 4], String>(media_box))?;
        let rotation_degrees = inherited_page_value(&document, page_id, b"Rotate")
            .ok()
            .and_then(|value| object_number(&value))
            .unwrap_or(0.0) as i64;

        let content = document
            .get_and_decode_page_content(page_id)
            .map_err(|_| format!("could not decode page {page_number} content"))?;
        operation_count += content.operations.len();
        if operation_count > MAX_OPERATIONS {
            return Err(format!(
                "PDF exceeds the {MAX_OPERATIONS}-operator inspection limit"
            ));
        }

        inspected.push(PdfPageInfo {
            page_number,
            media_box,
            crop_box,
            rotation_degrees,
            operators: content.operations.iter().map(convert_operation).collect(),
        });
    }

    Ok(PdfDocumentInfo {
        page_count: inspected.len(),
        pages: inspected,
    })
}

fn inherited_page_value(
    document: &Document,
    page_id: (u32, u16),
    key: &[u8],
) -> lopdf::Result<Object> {
    let mut current = page_id;
    let mut visited = HashSet::new();
    loop {
        if !visited.insert(current) {
            return Err(lopdf::Error::ReferenceCycle(current));
        }
        let page = document.get_dictionary(current)?;
        if let Ok(value) = page.get_deref(key, document) {
            return Ok(value.clone());
        }
        let parent = page.get(b"Parent")?.as_reference()?;
        current = parent;
    }
}

fn page_box(document: &Document, page_id: (u32, u16), key: &[u8]) -> Result<[f64; 4], String> {
    let value = inherited_page_value(document, page_id, key)
        .map_err(|_| "PDF page is missing a valid page box".to_owned())?;
    let values = match value {
        Object::Array(values) if values.len() == 4 => values,
        _ => return Err("PDF page box must contain four numbers".to_owned()),
    };
    let mut result = [0.0; 4];
    for (index, value) in values.iter().enumerate() {
        result[index] = object_number(value)
            .ok_or_else(|| "PDF page box must contain four numbers".to_owned())?;
    }
    Ok(result)
}

fn object_number(object: &Object) -> Option<f64> {
    match object {
        Object::Integer(value) => Some(*value as f64),
        Object::Real(value) => Some(f64::from(*value)),
        _ => None,
    }
}

fn convert_operation(operation: &Operation) -> PdfOperator {
    let kind = if PATH_OPERATORS.contains(&operation.operator.as_str()) {
        "graphics_or_path"
    } else if TEXT_OPERATORS.contains(&operation.operator.as_str()) {
        "text"
    } else {
        "other"
    };
    PdfOperator {
        operator: operation.operator.clone(),
        kind,
        operands: operation.operands.iter().map(convert_operand).collect(),
    }
}

fn convert_operand(object: &Object) -> PdfOperand {
    match object {
        Object::Null => PdfOperand::Null,
        Object::Boolean(value) => PdfOperand::Boolean(*value),
        Object::Integer(value) => PdfOperand::Number(*value as f64),
        Object::Real(value) => PdfOperand::Number(f64::from(*value)),
        Object::Name(value) => PdfOperand::Name(String::from_utf8_lossy(value).into_owned()),
        Object::String(value, _) => {
            let hex = value.iter().map(|byte| format!("{byte:02x}")).collect();
            PdfOperand::StringHex(hex)
        }
        Object::Array(values) => PdfOperand::Array(values.iter().map(convert_operand).collect()),
        Object::Reference((object, generation)) => {
            PdfOperand::Reference(format!("{object} {generation} R"))
        }
        other => PdfOperand::Other(other.enum_variant().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{content::Content, dictionary, Object, Stream};

    fn one_page_pdf() -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let content = Content {
            operations: vec![
                Operation::new("q", vec![]),
                Operation::new("m", vec![10.into(), 20.into()]),
                Operation::new("l", vec![110.into(), 20.into()]),
                Operation::new("S", vec![]),
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 12.into()]),
                Operation::new("Td", vec![10.into(), 30.into()]),
                Operation::new("Tj", vec![Object::string_literal("PlanDelta")]),
                Operation::new("ET", vec![]),
                Operation::new("Q", vec![]),
            ],
        };
        let content_id =
            document.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content_id,
        });
        document.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn extracts_page_geometry_and_vector_and_text_operators() {
        let result = inspect(&one_page_pdf()).unwrap();
        assert_eq!(result.page_count, 1);
        assert_eq!(result.pages[0].media_box, [0.0, 0.0, 595.0, 842.0]);
        assert!(result.pages[0]
            .operators
            .iter()
            .any(|op| op.operator == "m"));
        assert!(result.pages[0]
            .operators
            .iter()
            .any(|op| op.operator == "Tj"));
    }

    #[test]
    fn rejects_non_pdf_bytes() {
        assert!(inspect(b"not a PDF").is_err());
    }
}
