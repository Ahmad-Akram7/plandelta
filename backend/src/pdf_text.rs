use lopdf::{
    content::{Content, Operation},
    dictionary, Document, Object, Stream,
};
use serde::Serialize;

const MAX_PAGES: usize = 500;
const MAX_OPERATIONS: usize = 100_000;
const MAX_DECOMPRESSED_BYTES_PER_PAGE: usize = 32 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct PdfTextDocument {
    pub page_count: usize,
    pub pages: Vec<PdfTextPage>,
}

#[derive(Debug, Serialize)]
pub struct PdfTextPage {
    pub page_number: u32,
    pub status: &'static str,
    pub chunks: Vec<PdfTextChunk>,
}

#[derive(Debug, Serialize)]
pub struct PdfTextChunk {
    pub status: &'static str,
    pub text: Option<String>,
}

/// Uses lopdf's resource-aware interpreter for inherited resources, font
/// encodings and text inside Form XObjects.
pub fn extract(bytes: &[u8]) -> Result<PdfTextDocument, String> {
    let document = Document::load_mem(bytes).map_err(|_| "PDF parsing failed".to_owned())?;
    let page_numbers: Vec<u32> = document.get_pages().keys().copied().collect();
    if page_numbers.is_empty() {
        return Err("PDF contains no pages".to_owned());
    }
    if page_numbers.len() > MAX_PAGES {
        return Err(format!(
            "PDF exceeds the {MAX_PAGES}-page text extraction limit"
        ));
    }

    let mut pages = Vec::with_capacity(page_numbers.len());
    let mut operation_count = 0usize;
    let page_ids = document.get_pages();
    for page_number in page_numbers {
        let page_id = page_ids[&page_number];
        let content_bytes = document
            .get_page_content_with_limit(page_id, MAX_DECOMPRESSED_BYTES_PER_PAGE)
            .map_err(|_| "PDF page content exceeds the processing limit".to_owned())?;
        let content = Content::decode(&content_bytes)
            .map_err(|_| "PDF page content could not be decoded".to_owned())?;
        operation_count = operation_count.saturating_add(content.operations.len());
        if operation_count > MAX_OPERATIONS {
            return Err(format!(
                "PDF exceeds the {MAX_OPERATIONS}-operator text extraction limit"
            ));
        }

        let chunks = document.extract_text_chunks_with_limit(
            &[page_number],
            MAX_DECOMPRESSED_BYTES_PER_PAGE,
        );
        let has_text = chunks
            .iter()
            .any(|chunk| chunk.as_ref().is_ok_and(|text| !text.is_empty()));
        let has_errors = chunks.iter().any(Result::is_err);
        let status = match (has_text, has_errors) {
            (true, false) => "decoded",
            (true, true) => "partial",
            (false, true) => "undecodable",
            (false, false) => "no_text",
        };

        pages.push(PdfTextPage {
            page_number,
            status,
            chunks: chunks
                .into_iter()
                .map(|chunk| match chunk {
                    Ok(text) => PdfTextChunk {
                        status: "decoded",
                        text: Some(text),
                    },
                    Err(_) => PdfTextChunk {
                        status: "undecodable",
                        text: None,
                    },
                })
                .collect(),
        });
    }

    Ok(PdfTextDocument {
        page_count: pages.len(),
        pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_page_pdf(operations: Vec<Operation>) -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let content_id = document.add_object(Stream::new(
            dictionary! {},
            Content { operations }.encode().unwrap(),
        ));
        let page_id = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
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

    fn text_pdf(in_form: bool) -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let font_id = document.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let font_resources = dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        };

        let (contents_id, page_resources) = if in_form {
            let form_content = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 12.into()]),
                    Operation::new("Td", vec![10.into(), 30.into()]),
                    Operation::new("Tj", vec![Object::string_literal("Form text")]),
                    Operation::new("ET", vec![]),
                ],
            };
            let form_id = document.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Form",
                    "BBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
                    "Resources" => font_resources,
                },
                form_content.encode().unwrap(),
            ));
            let page_content = Content {
                operations: vec![Operation::new("Do", vec!["Fm1".into()])],
            };
            (
                document.add_object(Stream::new(dictionary! {}, page_content.encode().unwrap())),
                dictionary! {
                    "XObject" => dictionary! { "Fm1" => form_id },
                },
            )
        } else {
            let page_content = Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 12.into()]),
                    Operation::new("Td", vec![10.into(), 30.into()]),
                    Operation::new("Tj", vec![Object::string_literal("Page text")]),
                    Operation::new("ET", vec![]),
                ],
            };
            (
                document.add_object(Stream::new(
                    dictionary! {},
                    page_content.encode().unwrap(),
                )),
                font_resources,
            )
        };

        let page_id = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
            "Contents" => contents_id,
        });
        document.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
                "Resources" => page_resources,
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
    fn extracts_text_using_inherited_page_resources() {
        let result = extract(&text_pdf(false)).unwrap();
        assert_eq!(result.pages[0].status, "decoded");
        assert!(result.pages[0].chunks.iter().any(|chunk| {
            chunk
                .text
                .as_deref()
                .is_some_and(|text| text.contains("Page text"))
        }));
    }

    #[test]
    fn extracts_text_from_form_xobjects() {
        let result = extract(&text_pdf(true)).unwrap();
        assert_eq!(result.pages[0].status, "decoded");
        assert!(result.pages[0].chunks.iter().any(|chunk| {
            chunk
                .text
                .as_deref()
                .is_some_and(|text| text.contains("Form text"))
        }));
    }

    #[test]
    fn reports_pages_without_extractable_text() {
        let result = extract(&one_page_pdf(Vec::new())).unwrap();
        assert_eq!(result.pages[0].status, "no_text");
        assert!(result.pages[0].chunks.is_empty());
    }

    #[test]
    fn rejects_documents_over_the_operator_limit() {
        let operations = (0..=MAX_OPERATIONS)
            .map(|_| Operation::new("q", vec![]))
            .collect();
        let error = extract(&one_page_pdf(operations)).unwrap_err();
        assert!(error.contains("operator text extraction limit"));
    }

    #[test]
    fn rejects_non_pdf_bytes() {
        assert!(extract(b"not a PDF").is_err());
    }
}
