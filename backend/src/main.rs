use std::{env, path::Path, path::PathBuf};

use axum::{
    extract::{DefaultBodyLimit, Multipart, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

#[derive(Clone)]
struct AppState {
    upload_dir: PathBuf,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
}

#[derive(Serialize)]
struct UploadResponse {
    id: Uuid,
    filename: String,
    size_bytes: usize,
    status: &'static str,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
}

struct ApiError {
    status: StatusCode,
    message: &'static str,
}

impl ApiError {
    fn bad_request(message: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message,
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "upload could not be stored",
        }
    }

    fn payload_too_large() -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: "the PDF exceeds the 25 MiB upload limit",
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorResponse {
                error: self.message,
            }),
        )
            .into_response()
    }
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "plandelta-backend",
    })
}

async fn upload_drawing(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<UploadResponse>), ApiError> {
    let mut uploaded: Option<(String, axum::body::Bytes)> = None;

    while let Some(field) = multipart.next_field().await.map_err(|error| {
        let status = error.status();
        ApiError {
            status,
            message: if status == StatusCode::PAYLOAD_TOO_LARGE {
                "request exceeds the upload limit"
            } else {
                "invalid multipart request"
            },
        }
    })? {
        if field.name() != Some("file") {
            return Err(ApiError::bad_request("send one PDF in the 'file' field"));
        }
        if uploaded.is_some() {
            return Err(ApiError::bad_request("send exactly one PDF file"));
        }

        let filename = field
            .file_name()
            .ok_or_else(|| ApiError::bad_request("the file must have a filename"))?
            .to_owned();
        // shortcut: buffers one 25 MiB upload; stream to disk before multi-user deployment.
        let bytes = field.bytes().await.map_err(|error| {
            let status = error.status();
            ApiError {
                status,
                message: if status == StatusCode::PAYLOAD_TOO_LARGE {
                    "request exceeds the upload limit"
                } else {
                    "could not read uploaded file"
                },
            }
        })?;

        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err(ApiError::payload_too_large());
        }
        validate_pdf(&filename, &bytes).map_err(ApiError::bad_request)?;
        uploaded = Some((filename, bytes));
    }

    let (filename, bytes) =
        uploaded.ok_or_else(|| ApiError::bad_request("no PDF file was supplied"))?;

    let id = Uuid::new_v4();
    let path = state.upload_dir.join(format!("{id}.pdf"));
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await
        .map_err(|_| ApiError::internal())?;

    if file.write_all(&bytes).await.is_err() {
        drop(file);
        let _ = tokio::fs::remove_file(&path).await;
        return Err(ApiError::internal());
    }

    Ok((
        StatusCode::CREATED,
        Json(UploadResponse {
            id,
            filename,
            size_bytes: bytes.len(),
            status: "uploaded_unprocessed",
        }),
    ))
}

fn validate_pdf(filename: &str, bytes: &[u8]) -> Result<(), &'static str> {
    if !Path::new(filename)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    {
        return Err("only .pdf files are accepted");
    }
    if bytes.is_empty() {
        return Err("the PDF file is empty");
    }
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err("the PDF exceeds the 25 MiB upload limit");
    }

    if !bytes.windows(5).take(1024).any(|window| window == b"%PDF-") {
        return Err("the file does not contain a PDF header");
    }

    Ok(())
}

fn build_app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/v1/drawings", post(upload_drawing))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES + 1024 * 1024))
        .with_state(state)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let upload_dir = PathBuf::from(
        env::var("PLANDELTA_UPLOAD_DIR").unwrap_or_else(|_| "data/uploads".to_owned()),
    );
    tokio::fs::create_dir_all(&upload_dir).await?;

    let address = env::var("PLANDELTA_BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!("PlanDelta API listening on {}", listener.local_addr()?);

    axum::serve(listener, build_app(AppState { upload_dir })).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_pdf_header_at_start() {
        assert!(validate_pdf("plan.pdf", b"%PDF-1.7\nbody").is_ok());
    }

    #[test]
    fn accepts_pdf_header_within_first_1024_bytes() {
        let mut bytes = vec![b' '; 1023];
        bytes.extend_from_slice(b"%PDF-1.7");
        assert!(validate_pdf("plan.PDF", &bytes).is_ok());
    }

    #[test]
    fn rejects_pdf_header_after_first_1024_bytes() {
        let mut bytes = vec![b' '; 1024];
        bytes.extend_from_slice(b"%PDF-1.7");
        assert_eq!(
            validate_pdf("plan.pdf", &bytes),
            Err("the file does not contain a PDF header")
        );
    }

    #[test]
    fn rejects_non_pdf_extension() {
        assert_eq!(
            validate_pdf("plan.exe", b"%PDF-1.7"),
            Err("only .pdf files are accepted")
        );
    }

    #[test]
    fn rejects_empty_file() {
        assert_eq!(validate_pdf("plan.pdf", b""), Err("the PDF file is empty"));
    }

    #[test]
    fn rejects_file_over_size_limit() {
        let bytes = vec![b' '; MAX_UPLOAD_BYTES + 1];
        assert_eq!(
            validate_pdf("plan.pdf", &bytes),
            Err("the PDF exceeds the 25 MiB upload limit")
        );
    }

    fn multipart_request(
        filename: &str,
        file_bytes: &[u8],
    ) -> axum::http::Request<axum::body::Body> {
        let boundary = "plandelta-test-boundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/pdf\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        axum::http::Request::builder()
            .method("POST")
            .uri("/api/v1/drawings")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(axum::body::Body::from(body))
            .unwrap()
    }

    #[tokio::test]
    async fn upload_endpoint_stores_pdf_and_returns_identifier() {
        use tower::ServiceExt;

        let upload_dir = std::env::temp_dir().join(format!("plandelta-{}", Uuid::new_v4()));
        tokio::fs::create_dir_all(&upload_dir).await.unwrap();
        let app = build_app(AppState {
            upload_dir: upload_dir.clone(),
        });
        let content = b"%PDF-1.7\nfixture";
        let response = app
            .oneshot(multipart_request("drawing.pdf", content))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["filename"], "drawing.pdf");
        assert_eq!(payload["size_bytes"], content.len());
        assert_eq!(payload["status"], "uploaded_unprocessed");

        let id = payload["id"].as_str().unwrap();
        let stored = tokio::fs::read(upload_dir.join(format!("{id}.pdf")))
            .await
            .unwrap();
        assert_eq!(stored.as_slice(), &content[..]);
        tokio::fs::remove_dir_all(upload_dir).await.unwrap();
    }

    #[tokio::test]
    async fn upload_endpoint_rejects_non_pdf_content() {
        use tower::ServiceExt;

        let upload_dir = std::env::temp_dir().join(format!("plandelta-{}", Uuid::new_v4()));
        let app = build_app(AppState {
            upload_dir: upload_dir.clone(),
        });
        let response = app
            .oneshot(multipart_request("drawing.pdf", b"not a PDF"))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(!upload_dir.exists());
    }

    #[tokio::test]
    async fn upload_endpoint_returns_413_for_oversized_pdf() {
        use tower::ServiceExt;

        let upload_dir = std::env::temp_dir().join(format!("plandelta-{}", Uuid::new_v4()));
        tokio::fs::create_dir_all(&upload_dir).await.unwrap();
        let app = build_app(AppState {
            upload_dir: upload_dir.clone(),
        });
        let mut content = vec![b'x'; MAX_UPLOAD_BYTES + 1];
        content[..5].copy_from_slice(b"%PDF-");
        let response = app
            .oneshot(multipart_request("large.pdf", &content))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let mut entries = tokio::fs::read_dir(&upload_dir).await.unwrap();
        assert!(entries.next_entry().await.unwrap().is_none());
        tokio::fs::remove_dir_all(upload_dir).await.unwrap();
    }

    #[tokio::test]
    async fn health_endpoint_reports_ready() {
        use tower::ServiceExt;

        let upload_dir = std::env::temp_dir().join(format!("plandelta-{}", Uuid::new_v4()));
        let app = build_app(AppState { upload_dir });
        let request = axum::http::Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["status"], "ok");
        assert_eq!(payload["service"], "plandelta-backend");
    }
}
