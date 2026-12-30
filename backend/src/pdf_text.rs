use lopdf::Document;
use serde::Serialize;
const MAX_PAGES: usize = 500;
const MAX_OPERATIONS: usize = 100_000;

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

/// Extracts page-stream text using lopdf's inherited page-resource and font
/// encoding support. Form XObjects are not traversed by lopdf 0.38.
pub fn extract(bytes: &[u8]) -> Result<PdfTextDocument, String> {
    let document = Document::load_mem(bytes).map_err(|_| "PDF parsing failed".to_owned())?;
    let page_ids = document.get_pages();
    if page_ids.is_empty() {
        return Err("PDF contains no pages".to_owned());
    }
    if page_ids.len() > MAX_PAGES {
        return Err(format!(
            "PDF exceeds the {MAX_PAGES}-page text extraction limit"
        ));
    }

    let mut pages = Vec::with_capacity(page_ids.len());
    let mut operation_count = 0usize;

    for (page_number, page_id) in page_ids {
        let content = document
            .get_and_decode_page_content(page_id)
            .map_err(|_| format!("could not decode page {page_number} content"))?;
        operation_count = operation_count.saturating_add(content.operations.len());
        if operation_count > MAX_OPERATIONS {
            return Err(format!(
                "PDF exceeds the {MAX_OPERATIONS}-operator text extraction limit"
            ));
        }

        // Fast path: no text-showing operators means nothing to extract. This
        // avoids a second content decode and font resolution inside lopdf for
        // blank / vector-only pages.
        let has_text_ops = content
            .operations
            .iter()
            .any(|op| matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\""));
        if !has_text_ops {
            pages.push(PdfTextPage {
                page_number,
                status: "no_text",
                chunks: Vec::new(),
            });
            continue;
        }

        // Single pass: build chunks and classify together. lopdf emits stray
        // whitespace-only `Ok` chunks (e.g. the newline appended by `ET` even
        // when no glyphs were decoded); those carry no text and are dropped so
        // they neither count as text nor surface as `decoded` chunks.
        let raw_chunks = document.extract_text_chunks(&[page_number]);
        let mut chunks = Vec::with_capacity(raw_chunks.len());
        let mut has_text = false;
        let mut has_errors = false;
        for chunk in raw_chunks {
            match chunk {
                Ok(text) => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    has_text = true;
                    chunks.push(PdfTextChunk {
                        status: "decoded",
                        text: Some(text),
                    });
                }
                Err(_) => {
                    has_errors = true;
                    chunks.push(PdfTextChunk {
                        status: "undecodable",
                        text: None,
                    });
                }
            }
        }

        let status = match (has_text, has_errors) {
            (true, false) => "decoded",
            (true, true) => "partial",
            (false, true) => "undecodable",
            (false, false) => "no_text",
        };

        pages.push(PdfTextPage {
            page_number,
            status,
            chunks,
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
       use lopdf::content::{Content, Operation};
       use lopdf::{dictionary, Object, Stream};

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

    fn pdf_with_inherited_fonts(operations: Vec<Operation>, fonts: lopdf::Dictionary) -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let resources_id = document.add_object(dictionary! { "Font" => fonts });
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
                "Resources" => resources_id,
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

    fn text_operations() -> Vec<Operation> {
        vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![10.into(), 30.into()]),
            Operation::new("Tj", vec![Object::string_literal("Page text")]),
            Operation::new("ET", vec![]),
        ]
    }

    #[test]
    fn extracts_text_using_inherited_page_resources() {
        let result = extract(&pdf_with_inherited_fonts(
            text_operations(),
            dictionary! {
                "F1" => dictionary! {
                    "Type" => "Font",
                    "Subtype" => "Type1",
                    "BaseFont" => "Helvetica",
                },
            },
        ))
        .unwrap();
        assert_eq!(result.pages[0].status, "decoded");
        assert!(result.pages[0].chunks.iter().any(|chunk| {
            chunk
                .text
                .as_deref()
                .is_some_and(|text| text.contains("Page text"))
        }));
    }

    #[test]
    fn reports_undecodable_page_for_an_invalid_font_resource() {
        let operations = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["Fbad".into(), 12.into()]),
            Operation::new("Tj", vec![Object::string_literal("unavailable")]),
            Operation::new("ET", vec![]),
        ];
        let result = extract(&pdf_with_inherited_fonts(
            operations,
            dictionary! { "Fbad" => dictionary! { "Type" => "NotFont" } },
        ))
        .unwrap();

        assert_eq!(result.pages[0].status, "undecodable");
        assert!(!result.pages[0].chunks.is_empty());
        assert!(result.pages[0]
            .chunks
            .iter()
            .all(|chunk| chunk.status == "undecodable" && chunk.text.is_none()));
    }

    #[test]
    fn reports_partial_text_when_a_font_cannot_be_decoded() {
        let operations = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tj", vec![Object::string_literal("decoded")]),
            Operation::new("Tf", vec!["Fbad".into(), 12.into()]),
            Operation::new("Tj", vec![Object::string_literal("unavailable")]),
            Operation::new("ET", vec![]),
        ];
        let result = extract(&pdf_with_inherited_fonts(
            operations,
            dictionary! {
                "F1" => dictionary! {
                    "Type" => "Font",
                    "Subtype" => "Type1",
                    "BaseFont" => "Helvetica",
                },
                "Fbad" => dictionary! { "Type" => "NotFont" },
            },
        ))
        .unwrap();
        assert_eq!(result.pages[0].status, "partial");
        assert!(result.pages[0]
            .chunks
            .iter()
            .any(|chunk| chunk.status == "decoded" && chunk.text.is_some()));
        assert!(result.pages[0]
            .chunks
            .iter()
            .any(|chunk| chunk.status == "undecodable" && chunk.text.is_none()));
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

    // Regression: a page whose only "text" is whitespace must not be reported
    // as decoded/partial. lopdf appends a newline at `ET` even when no glyphs
    // were decoded; such whitespace-only chunks must be ignored.
    #[test]
    fn ignores_whitespace_only_text_chunks() {
        let operations = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tj", vec![Object::string_literal("   ")]),
            Operation::new("ET", vec![]),
        ];
        let result = extract(&pdf_with_inherited_fonts(
            operations,
            dictionary! {
                "F1" => dictionary! {
                    "Type" => "Font",
                    "Subtype" => "Type1",
                    "BaseFont" => "Helvetica",
                },
            },
        ))
        .unwrap();
        assert_eq!(result.pages[0].status, "no_text");
        assert!(result.pages[0].chunks.is_empty());
    }
}
