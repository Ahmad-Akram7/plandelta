mod boq;
mod costs;
mod geometry;
mod measurement;
mod pdf;
mod pdf_text;
mod vector_diff;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env,
    path::Path,
    path::PathBuf,
};

use axum::{
    extract::{DefaultBodyLimit, Extension, Multipart, Path as AxumPath, Request, State},
    http::{header::AUTHORIZATION, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgPoolOptions, PgPool};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;
const DEFAULT_PROJECT_NAME: &str = "Default";

type TakeoffLineRow = (
    Uuid,
    Uuid,
    String,
    String,
    i32,
    i32,
    String,
    f64,
    f64,
    String,
);

#[derive(Clone)]
struct AppState {
    upload_dir: PathBuf,
    db: PgPool,
}

#[derive(Clone)]
struct OrganizationContext {
    id: Uuid,
    is_admin: bool,
}

#[derive(Deserialize)]
struct CreateApiKeyRequest {
    label: String,
}

#[derive(Deserialize)]
struct CreateOrganizationRequest {
    name: String,
}

#[derive(Serialize)]
struct CreatedOrganizationResponse {
    id: Uuid,
    name: String,
    api_key: String,
    warning: &'static str,
}

#[derive(Serialize)]
struct CreatedApiKeyResponse {
    id: Uuid,
    label: String,
    secret: String,
    warning: &'static str,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
}

#[derive(Serialize)]
struct ProjectResponse {
    id: Uuid,
    name: String,
}

#[derive(Deserialize)]
struct CreateProjectRequest {
    name: String,
}

#[derive(Serialize)]
struct DrawingResponse {
    id: Uuid,
    project_id: Uuid,
    name: String,
}

#[derive(Deserialize)]
struct CreateDrawingRequest {
    name: String,
}

#[derive(Serialize)]
struct RevisionResponse {
    id: Uuid,
    drawing_id: Uuid,
    revision_number: i32,
    filename: String,
    size_bytes: i64,
    status: &'static str,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "an internal error occurred".to_owned(),
        }
    }

    fn payload_too_large() -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: "the PDF exceeds the 25 MiB upload limit".to_owned(),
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

// A database error for a parent lookup (foreign key violation, code 23503) means
// the caller referenced a project/drawing id that does not exist.
fn db_error(error: sqlx::Error) -> ApiError {
    if let sqlx::Error::Database(ref db_err) = error {
        if db_err.code().as_deref() == Some("23503") {
            return ApiError::not_found(
                "the referenced project, drawing, revision, or BOQ item does not exist",
            );
        }
        if db_err.code().as_deref() == Some("23505") {
            return ApiError::conflict("a record with the same unique key already exists");
        }
    }
    eprintln!("database error: {error}");
    ApiError::internal()
}

async fn inspect_pdf(multipart: Multipart) -> Result<Json<pdf::PdfDocumentInfo>, ApiError> {
    let (_filename, bytes) = extract_single_pdf(multipart).await?;
    let result = pdf::inspect(&bytes).map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn extract_geometry(
    multipart: Multipart,
) -> Result<Json<geometry::GeometryDocument>, ApiError> {
    let (_filename, bytes) = extract_single_pdf(multipart).await?;
    let result = geometry::extract(&bytes).map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn extract_pdf_text(
    multipart: Multipart,
) -> Result<Json<pdf_text::PdfTextDocument>, ApiError> {
    let (_filename, bytes) = extract_single_pdf(multipart).await?;
    let result = pdf_text::extract(&bytes).map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn compare_vector_geometry(
    multipart: Multipart,
) -> Result<Json<vector_diff::VectorComparison>, ApiError> {
    let (previous, current) = extract_comparison_pdfs(multipart).await?;
    let result = vector_diff::compare(&previous, &current).map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn measure_pdf_geometry(
    mut multipart: Multipart,
) -> Result<Json<measurement::MeasurementReport>, ApiError> {
    let mut pdf = None;
    let mut units_per_pdf_point = None;
    let mut unit = None;
    let mut scale_uncertainty_percent = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| ApiError::bad_request("invalid multipart measurement request"))?
    {
        let name = field.name().unwrap_or("").to_owned();
        match name.as_str() {
            "file" => {
                if pdf.is_some() {
                    return Err(ApiError::bad_request("PDF field must be supplied once"));
                }
                let filename = field
                    .file_name()
                    .ok_or_else(|| ApiError::bad_request("PDF must have a filename"))?
                    .to_owned();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|_| ApiError::bad_request("could not read uploaded PDF"))?;
                validate_pdf(&filename, &bytes).map_err(ApiError::bad_request)?;
                pdf = Some(bytes);
            }
            "units_per_pdf_point" => {
                if units_per_pdf_point.is_some() {
                    return Err(ApiError::bad_request(
                        "units_per_pdf_point must be supplied once",
                    ));
                }
                let value = field
                    .text()
                    .await
                    .map_err(|_| ApiError::bad_request("invalid units_per_pdf_point"))?;
                units_per_pdf_point =
                    Some(value.parse::<f64>().map_err(|_| {
                        ApiError::bad_request("units_per_pdf_point must be numeric")
                    })?);
            }
            "unit" => {
                if unit.is_some() {
                    return Err(ApiError::bad_request("unit must be supplied once"));
                }
                unit = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| ApiError::bad_request("invalid unit"))?,
                );
            }
            "scale_uncertainty_percent" => {
                if scale_uncertainty_percent.is_some() {
                    return Err(ApiError::bad_request(
                        "scale_uncertainty_percent must be supplied once",
                    ));
                }
                let value = field
                    .text()
                    .await
                    .map_err(|_| ApiError::bad_request("invalid scale_uncertainty_percent"))?;
                scale_uncertainty_percent = Some(value.parse::<f64>().map_err(|_| {
                    ApiError::bad_request("scale_uncertainty_percent must be numeric")
                })?);
            }
            _ => return Err(ApiError::bad_request("unexpected measurement field")),
        }
    }

    let bytes = pdf.ok_or_else(|| ApiError::bad_request("PDF field 'file' is required"))?;
    let units_per_pdf_point = units_per_pdf_point
        .ok_or_else(|| ApiError::bad_request("units_per_pdf_point is required"))?;
    let unit = unit.ok_or_else(|| ApiError::bad_request("unit is required"))?;
    let scale_uncertainty_percent = scale_uncertainty_percent
        .ok_or_else(|| ApiError::bad_request("scale_uncertainty_percent is required"))?;

    let geometry = geometry::extract(&bytes).map_err(ApiError::bad_request)?;
    let result = measurement::measure(
        &geometry,
        units_per_pdf_point,
        &unit,
        scale_uncertainty_percent,
    )
    .map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn extract_comparison_pdfs(
    mut multipart: Multipart,
) -> Result<(axum::body::Bytes, axum::body::Bytes), ApiError> {
    let mut previous = None;
    let mut current = None;

    while let Some(field) = multipart.next_field().await.map_err(|error| {
        let status = error.status();
        ApiError {
            status,
            message: if status == StatusCode::PAYLOAD_TOO_LARGE {
                "request exceeds the upload limit".to_owned()
            } else {
                "invalid multipart request".to_owned()
            },
        }
    })? {
        let name = field.name().unwrap_or("").to_owned();
        if name != "previous" && name != "current" {
            return Err(ApiError::bad_request(
                "send exactly two PDF fields named 'previous' and 'current'",
            ));
        }
        if (name == "previous" && previous.is_some()) || (name == "current" && current.is_some()) {
            return Err(ApiError::bad_request(
                "each PDF field must be supplied once",
            ));
        }
        let filename = field
            .file_name()
            .ok_or_else(|| ApiError::bad_request("each PDF must have a filename"))?
            .to_owned();
        let bytes = field.bytes().await.map_err(|error| {
            let status = error.status();
            ApiError {
                status,
                message: if status == StatusCode::PAYLOAD_TOO_LARGE {
                    "request exceeds the upload limit".to_owned()
                } else {
                    "could not read uploaded PDF".to_owned()
                },
            }
        })?;
        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err(ApiError::payload_too_large());
        }
        validate_pdf(&filename, &bytes).map_err(ApiError::bad_request)?;
        if name == "previous" {
            previous = Some(bytes);
        } else {
            current = Some(bytes);
        }
    }

    match (previous, current) {
        (Some(previous), Some(current)) => Ok((previous, current)),
        _ => Err(ApiError::bad_request(
            "both 'previous' and 'current' PDF fields are required",
        )),
    }
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "plandelta-backend",
    })
}

async fn get_or_create_default_project(
    db: &PgPool,
    organization_id: Uuid,
) -> Result<Uuid, sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(organization_id.to_string())
        .execute(&mut *tx)
        .await?;
    let existing: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM projects WHERE organization_id = $1 AND name = $2 ORDER BY id LIMIT 1",
    )
    .bind(organization_id)
    .bind(DEFAULT_PROJECT_NAME)
    .fetch_optional(&mut *tx)
    .await?;
    let id = if let Some((id,)) = existing {
        id
    } else {
        let (id,): (Uuid,) = sqlx::query_as(
            "INSERT INTO projects (organization_id, name) VALUES ($1, $2) RETURNING id",
        )
        .bind(organization_id)
        .bind(DEFAULT_PROJECT_NAME)
        .fetch_one(&mut *tx)
        .await?;
        id
    };
    tx.commit().await?;
    Ok(id)
}

async fn create_project(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    Json(request): Json<CreateProjectRequest>,
) -> Result<(StatusCode, Json<ProjectResponse>), ApiError> {
    let name = request.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("project name must not be empty"));
    }
    let (id,): (Uuid,) =
        sqlx::query_as("INSERT INTO projects (organization_id, name) VALUES ($1, $2) RETURNING id")
            .bind(organization.id)
            .bind(name)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(ProjectResponse {
            id,
            name: name.to_owned(),
        }),
    ))
}

async fn list_projects(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
) -> Result<Json<Vec<ProjectResponse>>, ApiError> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM projects WHERE organization_id = $1 ORDER BY name")
            .bind(organization.id)
            .fetch_all(&state.db)
            .await
            .map_err(db_error)?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name)| ProjectResponse { id, name })
            .collect(),
    ))
}

async fn create_drawing(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(project_id): AxumPath<Uuid>,
    Json(request): Json<CreateDrawingRequest>,
) -> Result<(StatusCode, Json<DrawingResponse>), ApiError> {
    let name = request.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("drawing name must not be empty"));
    }
    let id: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO drawings (project_id, name)
         SELECT id, $2 FROM projects WHERE id = $1 AND organization_id = $3
         RETURNING id",
    )
    .bind(project_id)
    .bind(name)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (id,) = id.ok_or_else(|| ApiError::not_found("project not found"))?;
    Ok((
        StatusCode::CREATED,
        Json(DrawingResponse {
            id,
            project_id,
            name: name.to_owned(),
        }),
    ))
}

async fn list_drawings(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(project_id): AxumPath<Uuid>,
) -> Result<Json<Vec<DrawingResponse>>, ApiError> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT d.id, d.name FROM drawings d
         JOIN projects p ON p.id = d.project_id
         WHERE d.project_id = $1 AND p.organization_id = $2
         ORDER BY d.name",
    )
    .bind(project_id)
    .bind(organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name)| DrawingResponse {
                id,
                project_id,
                name,
            })
            .collect(),
    ))
}

async fn extract_single_pdf(
    mut multipart: Multipart,
) -> Result<(String, axum::body::Bytes), ApiError> {
    let mut uploaded: Option<(String, axum::body::Bytes)> = None;

    while let Some(field) = multipart.next_field().await.map_err(|error| {
        let status = error.status();
        ApiError {
            status,
            message: if status == StatusCode::PAYLOAD_TOO_LARGE {
                "request exceeds the upload limit".to_owned()
            } else {
                "invalid multipart request".to_owned()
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
                    "request exceeds the upload limit".to_owned()
                } else {
                    "could not read uploaded file".to_owned()
                },
            }
        })?;

        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err(ApiError::payload_too_large());
        }
        validate_pdf(&filename, &bytes).map_err(ApiError::bad_request)?;
        uploaded = Some((filename, bytes));
    }

    uploaded.ok_or_else(|| ApiError::bad_request("no PDF file was supplied"))
}

async fn store_pdf(upload_dir: &Path, id: Uuid, bytes: &[u8]) -> Result<String, ApiError> {
    let storage_path = format!("{id}.pdf");
    let path = upload_dir.join(&storage_path);
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await
        .map_err(|_| ApiError::internal())?;

    if file.write_all(bytes).await.is_err() {
        drop(file);
        let _ = tokio::fs::remove_file(&path).await;
        return Err(ApiError::internal());
    }
    Ok(storage_path)
}

/// Inserts a revision under a lock on the parent drawing row, so two concurrent
/// uploads to the same drawing cannot be assigned the same revision_number.
/// Takes the revision id so the caller can use the same id as the stored
/// file's name before the row exists.
async fn insert_revision(
    db: &PgPool,
    id: Uuid,
    drawing_id: Uuid,
    filename: &str,
    storage_path: &str,
    size_bytes: i64,
) -> Result<i32, sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT id FROM drawings WHERE id = $1 FOR UPDATE")
        .bind(drawing_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| sqlx::Error::RowNotFound)?;

    let (next_number,): (i32,) = sqlx::query_as(
        "SELECT COALESCE(MAX(revision_number), 0) + 1 FROM revisions WHERE drawing_id = $1",
    )
    .bind(drawing_id)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO revisions (id, drawing_id, revision_number, filename, storage_path, size_bytes)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(drawing_id)
    .bind(next_number)
    .bind(filename)
    .bind(storage_path)
    .bind(size_bytes)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(next_number)
}

fn revision_not_found(error: sqlx::Error) -> ApiError {
    if matches!(error, sqlx::Error::RowNotFound) {
        return ApiError::not_found("the drawing does not exist");
    }
    db_error(error)
}

/// POST /api/v1/drawings: upload a PDF, auto-creating a drawing (and, the first
/// time, a default project) for it. Kept for compatibility with the existing
/// single-step upload workspace; use POST /api/v1/drawings/:id/revisions to add
/// later revisions to a drawing this created.
async fn upload_new_drawing(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    multipart: Multipart,
) -> Result<(StatusCode, Json<RevisionResponse>), ApiError> {
    let (filename, bytes) = extract_single_pdf(multipart).await?;
    let drawing_name = Path::new(&filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(&filename)
        .to_owned();

    let project_id = get_or_create_default_project(&state.db, organization.id)
        .await
        .map_err(db_error)?;
    let (drawing_id,): (Uuid,) =
        sqlx::query_as("INSERT INTO drawings (project_id, name) VALUES ($1, $2) RETURNING id")
            .bind(project_id)
            .bind(&drawing_name)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;

    let revision_id = Uuid::new_v4();
    let storage_path = store_pdf(&state.upload_dir, revision_id, &bytes).await?;
    let revision_number = match insert_revision(
        &state.db,
        revision_id,
        drawing_id,
        &filename,
        &storage_path,
        bytes.len() as i64,
    )
    .await
    {
        Ok(number) => number,
        Err(error) => {
            let _ = tokio::fs::remove_file(state.upload_dir.join(&storage_path)).await;
            return Err(revision_not_found(error));
        }
    };

    Ok((
        StatusCode::CREATED,
        Json(RevisionResponse {
            id: revision_id,
            drawing_id,
            revision_number,
            filename,
            size_bytes: bytes.len() as i64,
            status: "uploaded_unprocessed",
        }),
    ))
}

async fn upload_revision(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(drawing_id): AxumPath<Uuid>,
    multipart: Multipart,
) -> Result<(StatusCode, Json<RevisionResponse>), ApiError> {
    let exists: Option<(Uuid,)> = sqlx::query_as(
        "SELECT d.id FROM drawings d JOIN projects p ON p.id = d.project_id
         WHERE d.id = $1 AND p.organization_id = $2",
    )
    .bind(drawing_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    if exists.is_none() {
        return Err(ApiError::not_found("drawing not found"));
    }
    let (filename, bytes) = extract_single_pdf(multipart).await?;
    let revision_id = Uuid::new_v4();
    let storage_path = store_pdf(&state.upload_dir, revision_id, &bytes).await?;
    let revision_number = match insert_revision(
        &state.db,
        revision_id,
        drawing_id,
        &filename,
        &storage_path,
        bytes.len() as i64,
    )
    .await
    {
        Ok(number) => number,
        Err(error) => {
            let _ = tokio::fs::remove_file(state.upload_dir.join(&storage_path)).await;
            return Err(revision_not_found(error));
        }
    };

    Ok((
        StatusCode::CREATED,
        Json(RevisionResponse {
            id: revision_id,
            drawing_id,
            revision_number,
            filename,
            size_bytes: bytes.len() as i64,
            status: "uploaded_unprocessed",
        }),
    ))
}

async fn list_revisions(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(drawing_id): AxumPath<Uuid>,
) -> Result<Json<Vec<RevisionResponse>>, ApiError> {
    let exists: Option<(Uuid,)> = sqlx::query_as(
        "SELECT d.id FROM drawings d JOIN projects p ON p.id = d.project_id
         WHERE d.id = $1 AND p.organization_id = $2",
    )
    .bind(drawing_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    if exists.is_none() {
        return Err(ApiError::not_found("drawing not found"));
    }

    let rows: Vec<(Uuid, i32, String, i64)> = sqlx::query_as(
        "SELECT id, revision_number, filename, size_bytes FROM revisions
         WHERE drawing_id = $1 ORDER BY revision_number",
    )
    .bind(drawing_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;

    Ok(Json(
        rows.into_iter()
            .map(
                |(id, revision_number, filename, size_bytes)| RevisionResponse {
                    id,
                    drawing_id,
                    revision_number,
                    filename,
                    size_bytes,
                    status: "uploaded_unprocessed",
                },
            )
            .collect(),
    ))
}

async fn create_boq_item(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(project_id): AxumPath<Uuid>,
    Json(request): Json<boq::CreateBoqItemRequest>,
) -> Result<(StatusCode, Json<boq::BoqItemResponse>), ApiError> {
    let code = request.code.trim();
    let description = request.description.trim();
    if code.is_empty() || code.len() > 64 {
        return Err(ApiError::bad_request(
            "BOQ item code must contain 1 to 64 characters",
        ));
    }
    if description.is_empty() || description.len() > 500 {
        return Err(ApiError::bad_request(
            "BOQ item description must contain 1 to 500 characters",
        ));
    }
    if !boq::valid_boq_unit(&request.unit) {
        return Err(ApiError::bad_request(
            "BOQ unit must be a supported length or area unit",
        ));
    }
    let id: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO boq_items (project_id, code, description, unit)
         SELECT id, $2, $3, $4 FROM projects WHERE id = $1 AND organization_id = $5
         RETURNING id",
    )
    .bind(project_id)
    .bind(code)
    .bind(description)
    .bind(&request.unit)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (id,) = id.ok_or_else(|| ApiError::not_found("project not found"))?;
    Ok((
        StatusCode::CREATED,
        Json(boq::BoqItemResponse {
            id,
            project_id,
            code: code.to_owned(),
            description: description.to_owned(),
            unit: request.unit,
        }),
    ))
}

async fn list_boq_items(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(project_id): AxumPath<Uuid>,
) -> Result<Json<Vec<boq::BoqItemResponse>>, ApiError> {
    let rows: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT i.id, i.code, i.description, i.unit FROM boq_items i
         JOIN projects p ON p.id = i.project_id
         WHERE i.project_id = $1 AND p.organization_id = $2 ORDER BY i.code",
    )
    .bind(project_id)
    .bind(organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, code, description, unit)| boq::BoqItemResponse {
                id,
                project_id,
                code,
                description,
                unit,
            })
            .collect(),
    ))
}

async fn create_quantity_takeoff(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath((project_id, revision_id)): AxumPath<(Uuid, Uuid)>,
    Json(request): Json<boq::CreateTakeoffRequest>,
) -> Result<(StatusCode, Json<boq::TakeoffResponse>), ApiError> {
    if request.assignments.is_empty() || request.assignments.len() > 10_000 {
        return Err(ApiError::bad_request(
            "assign between 1 and 10000 measured paths",
        ));
    }

    let storage_path: Option<(String,)> = sqlx::query_as(
        "SELECT r.storage_path FROM revisions r JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE r.id = $1 AND d.project_id = $2 AND p.organization_id = $3",
    )
    .bind(revision_id)
    .bind(project_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (storage_path,) =
        storage_path.ok_or_else(|| ApiError::not_found("revision not found in this project"))?;
    if storage_path != format!("{revision_id}.pdf") {
        eprintln!("unexpected revision storage path for {revision_id}");
        return Err(ApiError::internal());
    }
    let pdf_path = state.upload_dir.join(&storage_path);
    let pdf_bytes = tokio::fs::read(pdf_path)
        .await
        .map_err(|_| ApiError::internal())?;
    let geometry = geometry::extract(&pdf_bytes).map_err(ApiError::bad_request)?;
    let measured = measurement::measure(
        &geometry,
        request.units_per_pdf_point,
        &request.unit,
        request.scale_uncertainty_percent,
    )
    .map_err(ApiError::bad_request)?;

    let item_rows: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT i.id, i.code, i.description, i.unit FROM boq_items i
         JOIN projects p ON p.id = i.project_id
         WHERE i.project_id = $1 AND p.organization_id = $2",
    )
    .bind(project_id)
    .bind(organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let items: HashMap<Uuid, (String, String, String)> = item_rows
        .into_iter()
        .map(|(id, code, description, unit)| (id, (code, description, unit)))
        .collect();
    let measurements: HashMap<(u32, usize), &measurement::PathMeasurement> = measured
        .pages
        .iter()
        .flat_map(|page| {
            page.measurements
                .iter()
                .map(move |line| ((page.page_number, line.path_index), line))
        })
        .collect();

    let mut seen_paths = HashSet::new();
    let mut lines = Vec::with_capacity(request.assignments.len());
    for assignment in &request.assignments {
        if !seen_paths.insert((assignment.page_number, assignment.path_index)) {
            return Err(ApiError::bad_request(
                "a path can be assigned to only one BOQ item per takeoff",
            ));
        }
        let (code, description, item_unit) = items
            .get(&assignment.boq_item_id)
            .ok_or_else(|| ApiError::bad_request("BOQ item does not belong to this project"))?;
        let path = measurements
            .get(&(assignment.page_number, assignment.path_index))
            .ok_or_else(|| {
                ApiError::bad_request("assigned page/path does not exist in the source revision")
            })?;
        let (value, uncertainty, source_unit) = match assignment.measurement_kind.as_str() {
            "length" => (
                path.length,
                path.length_uncertainty,
                measured.calibration.unit.as_str().to_owned(),
            ),
            "area" => (
                path.area,
                path.area_uncertainty,
                format!("{}2", measured.calibration.unit),
            ),
            _ => {
                return Err(ApiError::bad_request(
                    "measurement_kind must be 'length' or 'area'",
                ))
            }
        };
        let value = value.ok_or_else(|| {
            ApiError::bad_request(
                "the selected path has no supported value for this measurement kind",
            )
        })?;
        let uncertainty = uncertainty.ok_or_else(|| {
            ApiError::bad_request("the selected path has no supported uncertainty value")
        })?;
        let quantity =
            boq::convert_quantity(value, &source_unit, item_unit).map_err(ApiError::bad_request)?;
        let uncertainty = boq::convert_quantity(uncertainty, &source_unit, item_unit)
            .map_err(ApiError::bad_request)?;
        lines.push(boq::TakeoffLineResponse {
            id: Uuid::new_v4(),
            boq_item_id: assignment.boq_item_id,
            code: code.clone(),
            description: description.clone(),
            page_number: assignment.page_number,
            path_index: assignment.path_index,
            measurement_kind: assignment.measurement_kind.clone(),
            quantity,
            uncertainty,
            unit: item_unit.clone(),
        });
    }

    let takeoff_id = Uuid::new_v4();
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO quantity_takeoffs (id, revision_id, units_per_pdf_point, calibration_unit, scale_uncertainty_percent)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(takeoff_id)
    .bind(revision_id)
    .bind(measured.calibration.units_per_pdf_point)
    .bind(&measured.calibration.unit)
    .bind(measured.calibration.scale_uncertainty_percent)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    for line in &lines {
        sqlx::query(
            "INSERT INTO quantity_takeoff_lines
             (id, takeoff_id, boq_item_id, page_number, path_index, measurement_kind, quantity, uncertainty, unit)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(line.id)
        .bind(takeoff_id)
        .bind(line.boq_item_id)
        .bind(line.page_number as i32)
        .bind(line.path_index as i32)
        .bind(&line.measurement_kind)
        .bind(line.quantity)
        .bind(line.uncertainty)
        .bind(&line.unit)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;

    Ok((
        StatusCode::CREATED,
        Json(boq::TakeoffResponse {
            id: takeoff_id,
            revision_id,
            units_per_pdf_point: measured.calibration.units_per_pdf_point,
            calibration_unit: measured.calibration.unit,
            scale_uncertainty_percent: measured.calibration.scale_uncertainty_percent,
            geometry_coverage: "partial".to_owned(),
            lines,
            caveat: "Only explicitly assigned extracted paths are included. Geometry coverage is partial; Form XObjects, clipping, stroke width, symbols, text, and curved path measurements are not represented. Review every mapping and calibration against the source drawing.",
        }),
    ))
}

async fn get_quantity_takeoff(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(takeoff_id): AxumPath<Uuid>,
) -> Result<Json<boq::TakeoffResponse>, ApiError> {
    let header: Option<(Uuid, f64, String, f64, String)> = sqlx::query_as(
        "SELECT t.revision_id, t.units_per_pdf_point, t.calibration_unit,
                t.scale_uncertainty_percent, t.geometry_coverage
         FROM quantity_takeoffs t
         JOIN revisions r ON r.id = t.revision_id
         JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE t.id = $1 AND p.organization_id = $2",
    )
    .bind(takeoff_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (
        revision_id,
        units_per_pdf_point,
        calibration_unit,
        scale_uncertainty_percent,
        geometry_coverage,
    ) = header.ok_or_else(|| ApiError::not_found("takeoff not found"))?;
    let rows: Vec<TakeoffLineRow> = sqlx::query_as(
        "SELECT l.id, l.boq_item_id, i.code, i.description, l.page_number, l.path_index,
                l.measurement_kind, l.quantity, l.uncertainty, l.unit
         FROM quantity_takeoff_lines l
         JOIN boq_items i ON i.id = l.boq_item_id
         WHERE l.takeoff_id = $1 ORDER BY l.page_number, l.path_index",
    )
    .bind(takeoff_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let lines = rows
        .into_iter()
        .map(
            |(
                id,
                boq_item_id,
                code,
                description,
                page_number,
                path_index,
                measurement_kind,
                quantity,
                uncertainty,
                unit,
            )| {
                boq::TakeoffLineResponse {
                    id,
                    boq_item_id,
                    code,
                    description,
                    page_number: page_number as u32,
                    path_index: path_index as usize,
                    measurement_kind,
                    quantity,
                    uncertainty,
                    unit,
                }
            },
        )
        .collect();
    Ok(Json(boq::TakeoffResponse {
        id: takeoff_id,
        revision_id,
        units_per_pdf_point,
        calibration_unit,
        scale_uncertainty_percent,
        geometry_coverage,
        lines,
        caveat: "Only explicitly assigned extracted paths are included. Geometry coverage is partial; Form XObjects, clipping, stroke width, symbols, text, and curved path measurements are not represented. Review every mapping and calibration against the source drawing.",
    }))
}

async fn load_takeoff_aggregates(
    db: &PgPool,
    takeoff_id: Uuid,
    organization_id: Uuid,
) -> Result<
    (
        BTreeMap<Uuid, boq::Aggregate>,
        HashMap<Uuid, (String, String, String)>,
    ),
    ApiError,
> {
    let rows: Vec<(Uuid, String, String, String, f64, f64)> = sqlx::query_as(
        "SELECT l.boq_item_id, i.code, i.description, i.unit,
                SUM(l.quantity)::DOUBLE PRECISION, SUM(l.uncertainty)::DOUBLE PRECISION
         FROM quantity_takeoff_lines l JOIN boq_items i ON i.id = l.boq_item_id
         JOIN quantity_takeoffs t ON t.id = l.takeoff_id
         JOIN revisions r ON r.id = t.revision_id
         JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE l.takeoff_id = $1 AND p.organization_id = $2
         GROUP BY l.boq_item_id, i.code, i.description, i.unit",
    )
    .bind(takeoff_id)
    .bind(organization_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let mut aggregates = BTreeMap::new();
    let mut metadata = HashMap::new();
    for (id, code, description, unit, quantity, uncertainty) in rows {
        if !quantity.is_finite() || quantity < 0.0 || !uncertainty.is_finite() || uncertainty < 0.0
        {
            return Err(ApiError::internal());
        }
        aggregates.insert(
            id,
            boq::Aggregate {
                quantity,
                uncertainty,
            },
        );
        metadata.insert(id, (code, description, unit));
    }
    Ok((aggregates, metadata))
}

async fn compare_quantity_takeoffs(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    Json(request): Json<boq::QuantityDeltaRequest>,
) -> Result<Json<boq::QuantityDeltaResponse>, ApiError> {
    if request.previous_takeoff_id == request.current_takeoff_id {
        return Err(ApiError::bad_request(
            "previous and current takeoffs must be different",
        ));
    }
    let previous: Option<(Uuid, i32)> = sqlx::query_as(
        "SELECT r.drawing_id, r.revision_number FROM quantity_takeoffs t
         JOIN revisions r ON r.id = t.revision_id
         JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE t.id = $1 AND p.organization_id = $2",
    )
    .bind(request.previous_takeoff_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let current: Option<(Uuid, i32)> = sqlx::query_as(
        "SELECT r.drawing_id, r.revision_number FROM quantity_takeoffs t
         JOIN revisions r ON r.id = t.revision_id
         JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE t.id = $1 AND p.organization_id = $2",
    )
    .bind(request.current_takeoff_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (previous_drawing, previous_number) =
        previous.ok_or_else(|| ApiError::not_found("previous takeoff not found"))?;
    let (current_drawing, current_number) =
        current.ok_or_else(|| ApiError::not_found("current takeoff not found"))?;
    if previous_drawing != current_drawing {
        return Err(ApiError::bad_request(
            "takeoffs must belong to revisions of the same drawing",
        ));
    }
    if previous_number >= current_number {
        return Err(ApiError::bad_request(
            "previous takeoff must reference an earlier drawing revision",
        ));
    }

    let (previous_values, mut metadata) =
        load_takeoff_aggregates(&state.db, request.previous_takeoff_id, organization.id).await?;
    let (current_values, current_metadata) =
        load_takeoff_aggregates(&state.db, request.current_takeoff_id, organization.id).await?;
    metadata.extend(current_metadata);
    let deltas =
        boq::delta_rows(previous_values, current_values).map_err(|_| ApiError::internal())?;
    let rows = deltas
        .into_iter()
        .map(
            |(id, (previous, current, quantity_delta, delta_uncertainty, status))| {
                let (code, description, unit) = metadata.get(&id).cloned().unwrap_or_default();
                boq::QuantityDeltaRow {
                    boq_item_id: id,
                    code,
                    description,
                    unit,
                    previous_quantity: previous.map(|value| value.quantity),
                    previous_uncertainty: previous.map(|value| value.uncertainty),
                    current_quantity: current.map(|value| value.quantity),
                    current_uncertainty: current.map(|value| value.uncertainty),
                    quantity_delta,
                    delta_uncertainty,
                    status,
                }
            },
        )
        .collect();

    Ok(Json(boq::QuantityDeltaResponse {
        previous_takeoff_id: request.previous_takeoff_id,
        current_takeoff_id: request.current_takeoff_id,
        rows,
        caveat: "Deltas are calculated only where the BOQ item is mapped in both takeoffs. A missing mapping is not treated as zero. Uncertainty is a conservative sum of the two takeoff uncertainties. Results cover only manually assigned supported geometry; they are not certified quantities or engineering approval.",
    }))
}

async fn create_boq_item_rate(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath((project_id, boq_item_id)): AxumPath<(Uuid, Uuid)>,
    Json(request): Json<costs::CreateRateRequest>,
) -> Result<(StatusCode, Json<costs::RateResponse>), ApiError> {
    let currency = request.currency.trim();
    let source = request.source.trim();
    if !costs::valid_currency(currency) {
        return Err(ApiError::bad_request(
            "currency must be a three-letter uppercase ISO-style code",
        ));
    }
    if request.rate_minor_units < 0 {
        return Err(ApiError::bad_request(
            "rate_minor_units must not be negative",
        ));
    }
    if !costs::valid_date_shape(&request.effective_from) {
        return Err(ApiError::bad_request("effective_from must use YYYY-MM-DD"));
    }
    if source.is_empty() || source.len() > 500 {
        return Err(ApiError::bad_request(
            "rate source must contain 1 to 500 characters",
        ));
    }
    let item: Option<(String, String)> = sqlx::query_as(
        "SELECT i.code, i.unit FROM boq_items i
         JOIN projects p ON p.id = i.project_id
         WHERE i.id = $1 AND i.project_id = $2 AND p.organization_id = $3",
    )
    .bind(boq_item_id)
    .bind(project_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (code, unit) =
        item.ok_or_else(|| ApiError::not_found("BOQ item not found in this project"))?;
    let id = Uuid::new_v4();
    let inserted: Result<(), sqlx::Error> = sqlx::query(
        "INSERT INTO boq_item_rates (id, boq_item_id, currency, rate_minor_units, effective_from, source)
         VALUES ($1, $2, $3, $4, $5::date, $6)",
    )
    .bind(id)
    .bind(boq_item_id)
    .bind(currency)
    .bind(request.rate_minor_units)
    .bind(&request.effective_from)
    .bind(source)
    .execute(&state.db)
    .await
    .map(|_| ());
    inserted.map_err(|error| {
        if let sqlx::Error::Database(ref db_error) = error {
            if db_error.code().as_deref() == Some("23505") {
                return ApiError::conflict(
                    "a rate already exists for this item, currency, and effective date",
                );
            }
            if db_error.code().as_deref() == Some("22007")
                || db_error.code().as_deref() == Some("22008")
            {
                return ApiError::bad_request("effective_from is not a valid calendar date");
            }
        }
        db_error(error)
    })?;
    Ok((
        StatusCode::CREATED,
        Json(costs::RateResponse {
            id,
            boq_item_id,
            code,
            unit,
            currency: currency.to_owned(),
            rate_minor_units: request.rate_minor_units,
            effective_from: request.effective_from,
            source: source.to_owned(),
        }),
    ))
}

async fn calculate_cost_impact(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    Json(request): Json<costs::CostImpactRequest>,
) -> Result<Json<costs::CostImpactResponse>, ApiError> {
    if request.previous_takeoff_id == request.current_takeoff_id {
        return Err(ApiError::bad_request(
            "previous and current takeoffs must be different",
        ));
    }
    if !costs::valid_currency(&request.currency) {
        return Err(ApiError::bad_request(
            "currency must be a three-letter uppercase ISO-style code",
        ));
    }
    if !costs::valid_date_shape(&request.as_of_date) {
        return Err(ApiError::bad_request("as_of_date must use YYYY-MM-DD"));
    }
    let valid_date: Result<(), sqlx::Error> = sqlx::query("SELECT $1::date")
        .bind(&request.as_of_date)
        .execute(&state.db)
        .await
        .map(|_| ());
    valid_date.map_err(|error| {
        if let sqlx::Error::Database(ref db_error) = error {
            if db_error.code().as_deref() == Some("22007")
                || db_error.code().as_deref() == Some("22008")
            {
                return ApiError::bad_request("as_of_date is not a valid calendar date");
            }
        }
        db_error(error)
    })?;
    let previous: Option<(Uuid, i32)> = sqlx::query_as(
        "SELECT r.drawing_id, r.revision_number FROM quantity_takeoffs t
         JOIN revisions r ON r.id = t.revision_id
         JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE t.id = $1 AND p.organization_id = $2",
    )
    .bind(request.previous_takeoff_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let current: Option<(Uuid, i32)> = sqlx::query_as(
        "SELECT r.drawing_id, r.revision_number FROM quantity_takeoffs t
         JOIN revisions r ON r.id = t.revision_id
         JOIN drawings d ON d.id = r.drawing_id
         JOIN projects p ON p.id = d.project_id
         WHERE t.id = $1 AND p.organization_id = $2",
    )
    .bind(request.current_takeoff_id)
    .bind(organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let (previous_drawing, previous_number) =
        previous.ok_or_else(|| ApiError::not_found("previous takeoff not found"))?;
    let (current_drawing, current_number) =
        current.ok_or_else(|| ApiError::not_found("current takeoff not found"))?;
    if previous_drawing != current_drawing {
        return Err(ApiError::bad_request(
            "takeoffs must belong to revisions of the same drawing",
        ));
    }
    if previous_number >= current_number {
        return Err(ApiError::bad_request(
            "previous takeoff must reference an earlier drawing revision",
        ));
    }

    let (previous_values, mut metadata) =
        load_takeoff_aggregates(&state.db, request.previous_takeoff_id, organization.id).await?;
    let (current_values, current_metadata) =
        load_takeoff_aggregates(&state.db, request.current_takeoff_id, organization.id).await?;
    metadata.extend(current_metadata);
    let deltas =
        boq::delta_rows(previous_values, current_values).map_err(|_| ApiError::internal())?;
    let mut rows = Vec::with_capacity(deltas.len());
    for (id, (_previous, _current, quantity_delta, quantity_uncertainty, quantity_status)) in deltas
    {
        let (code, description, unit) = metadata.get(&id).cloned().unwrap_or_default();
        if quantity_status != "comparable" {
            rows.push(costs::CostImpactRow {
                boq_item_id: id,
                code,
                description,
                unit,
                quantity_delta,
                quantity_uncertainty,
                rate_minor_units: None,
                rate_effective_from: None,
                rate_source: None,
                cost_delta_minor_units: None,
                cost_uncertainty_minor_units: None,
                status: quantity_status,
            });
            continue;
        }
        let rate: Option<(i64, String, String)> = sqlx::query_as(
            "SELECT r.rate_minor_units, r.effective_from::text, r.source
             FROM boq_item_rates r
             JOIN boq_items i ON i.id = r.boq_item_id
             JOIN projects p ON p.id = i.project_id
             WHERE r.boq_item_id = $1 AND r.currency = $2
               AND r.effective_from <= $3::date AND p.organization_id = $4
             ORDER BY r.effective_from DESC LIMIT 1",
        )
        .bind(id)
        .bind(&request.currency)
        .bind(&request.as_of_date)
        .bind(organization.id)
        .fetch_optional(&state.db)
        .await
        .map_err(|error| {
            if let sqlx::Error::Database(ref db_error) = error {
                if db_error.code().as_deref() == Some("22007")
                    || db_error.code().as_deref() == Some("22008")
                {
                    return ApiError::bad_request("as_of_date is not a valid calendar date");
                }
            }
            db_error(error)
        })?;
        let Some((rate_minor_units, rate_effective_from, rate_source)) = rate else {
            rows.push(costs::CostImpactRow {
                boq_item_id: id,
                code,
                description,
                unit,
                quantity_delta,
                quantity_uncertainty,
                rate_minor_units: None,
                rate_effective_from: None,
                rate_source: None,
                cost_delta_minor_units: None,
                cost_uncertainty_minor_units: None,
                status: "missing_rate",
            });
            continue;
        };
        let (cost, uncertainty) = costs::calculate_cost(
            quantity_delta.ok_or_else(ApiError::internal)?,
            quantity_uncertainty.ok_or_else(ApiError::internal)?,
            rate_minor_units,
        )
        .map_err(|_| ApiError::internal())?;
        rows.push(costs::CostImpactRow {
            boq_item_id: id,
            code,
            description,
            unit,
            quantity_delta,
            quantity_uncertainty,
            rate_minor_units: Some(rate_minor_units),
            rate_effective_from: Some(rate_effective_from),
            rate_source: Some(rate_source),
            cost_delta_minor_units: Some(cost),
            cost_uncertainty_minor_units: Some(uncertainty),
            status: "estimated",
        });
    }
    Ok(Json(costs::CostImpactResponse {
        previous_takeoff_id: request.previous_takeoff_id,
        current_takeoff_id: request.current_takeoff_id,
        currency: request.currency,
        as_of_date: request.as_of_date,
        rows,
        caveat: "Cost impacts use only explicit BOQ rates effective on or before the requested date. Values are estimated in minor currency units, not a certified valuation, invoice, financial loss, or payment entitlement. Quantity uncertainty is propagated linearly; rate uncertainty, taxes, escalation, waste, and commercial terms are not included.",
    }))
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

async fn authenticate(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    if request.uri().path() == "/health" {
        return next.run(request).await;
    }
    let Some(header) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    else {
        return ApiError {
            status: StatusCode::UNAUTHORIZED,
            message: "a valid bearer API key is required".to_owned(),
        }
        .into_response();
    };
    let Some(token) = header.strip_prefix("Bearer ").map(str::trim) else {
        return ApiError {
            status: StatusCode::UNAUTHORIZED,
            message: "a valid bearer API key is required".to_owned(),
        }
        .into_response();
    };
    if token.is_empty() || token.len() > 256 {
        return ApiError {
            status: StatusCode::UNAUTHORIZED,
            message: "a valid bearer API key is required".to_owned(),
        }
        .into_response();
    }
    let digest = Sha256::digest(token.as_bytes()).to_vec();
    let organization: Option<(Uuid, bool)> = match sqlx::query_as(
        "SELECT organization_id, is_admin FROM api_keys WHERE key_hash = $1 AND revoked_at IS NULL",
    )
    .bind(digest)
    .fetch_optional(&state.db)
    .await
    {
        Ok(row) => row,
        Err(error) => return db_error(error).into_response(),
    };
    let Some((organization_id, is_admin)) = organization else {
        return ApiError {
            status: StatusCode::UNAUTHORIZED,
            message: "a valid bearer API key is required".to_owned(),
        }
        .into_response();
    };
    request.extensions_mut().insert(OrganizationContext {
        id: organization_id,
        is_admin,
    });
    next.run(request).await
}

async fn create_organization(
    State(state): State<AppState>,
    Extension(context): Extension<OrganizationContext>,
    Json(request): Json<CreateOrganizationRequest>,
) -> Result<(StatusCode, Json<CreatedOrganizationResponse>), ApiError> {
    if !context.is_admin {
        return Err(ApiError {
            status: StatusCode::FORBIDDEN,
            message: "administrator API key required".to_owned(),
        });
    }
    let name = request.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(ApiError::bad_request(
            "organization name must contain 1 to 200 characters",
        ));
    }
    let organization_id = Uuid::new_v4();
    let api_key_id = Uuid::new_v4();
    let secret = format!("pd_live_{}", Uuid::new_v4().simple());
    let digest = Sha256::digest(secret.as_bytes()).to_vec();
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
        .bind(organization_id)
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO api_keys (id, organization_id, key_hash, label, is_admin)
         VALUES ($1, $2, $3, 'Initial organization key', FALSE)",
    )
    .bind(api_key_id)
    .bind(organization_id)
    .bind(digest)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedOrganizationResponse {
            id: organization_id,
            name: name.to_owned(),
            api_key: secret,
            warning: "Copy this organization API key now. It cannot be retrieved again.",
        }),
    ))
}

async fn create_api_key(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    Json(request): Json<CreateApiKeyRequest>,
) -> Result<(StatusCode, Json<CreatedApiKeyResponse>), ApiError> {
    let label = request.label.trim();
    if label.is_empty() || label.len() > 100 {
        return Err(ApiError::bad_request(
            "API key label must contain 1 to 100 characters",
        ));
    }
    let id = Uuid::new_v4();
    let secret = format!("pd_live_{}", Uuid::new_v4().simple());
    let digest = Sha256::digest(secret.as_bytes()).to_vec();
    sqlx::query(
        "INSERT INTO api_keys (id, organization_id, key_hash, label) VALUES ($1, $2, $3, $4)",
    )
    .bind(id)
    .bind(organization.id)
    .bind(digest)
    .bind(label)
    .execute(&state.db)
    .await
    .map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedApiKeyResponse {
            id,
            label: label.to_owned(),
            secret,
            warning: "Copy this key now. It cannot be retrieved again.",
        }),
    ))
}

async fn revoke_api_key(
    State(state): State<AppState>,
    Extension(organization): Extension<OrganizationContext>,
    AxumPath(key_id): AxumPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query(
        "UPDATE api_keys SET revoked_at = now()
         WHERE id = $1 AND organization_id = $2 AND revoked_at IS NULL",
    )
    .bind(key_id)
    .bind(organization.id)
    .execute(&state.db)
    .await
    .map_err(db_error)?;
    if result.rows_affected() == 0 {
        return Err(ApiError::not_found("active API key not found"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn bootstrap_api_key(db: &PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let token = env::var("PLANDELTA_BOOTSTRAP_API_KEY")
        .map_err(|_| "PLANDELTA_BOOTSTRAP_API_KEY must be configured before starting the API")?;
    if token.len() < 32 || token.len() > 256 {
        return Err("PLANDELTA_BOOTSTRAP_API_KEY must contain 32 to 256 characters".into());
    }
    let digest = Sha256::digest(token.as_bytes()).to_vec();
    sqlx::query(
        "INSERT INTO api_keys (organization_id, key_hash, label, is_admin)
         VALUES ('00000000-0000-0000-0000-000000000001', $1, 'Bootstrap administrator', TRUE)
         ON CONFLICT (key_hash) DO UPDATE SET is_admin = TRUE",
    )
    .bind(digest)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
async fn inject_test_organization(mut request: Request, next: Next) -> Response {
    let id = request
        .headers()
        .get("x-test-organization-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| Uuid::parse_str(value).ok())
        .unwrap_or_else(|| {
            Uuid::parse_str("00000000-0000-0000-0000-000000000001")
                .expect("static test organization UUID is valid")
        });
    request
        .extensions_mut()
        .insert(OrganizationContext { id, is_admin: true });
    next.run(request).await
}

fn build_app(state: AppState) -> Router {
    let app = Router::new()
        .route("/health", get(health))
        .route("/api/v1/pdf/inspect", post(inspect_pdf))
        .route("/api/v1/pdf/geometry", post(extract_geometry))
        .route("/api/v1/pdf/text", post(extract_pdf_text))
        .route("/api/v1/pdf/vector-diff", post(compare_vector_geometry))
        .route("/api/v1/pdf/measurements", post(measure_pdf_geometry))
        .route("/api/v1/projects", post(create_project).get(list_projects))
        .route(
            "/api/v1/projects/{project_id}/boq-items",
            post(create_boq_item).get(list_boq_items),
        )
        .route(
            "/api/v1/projects/{project_id}/revisions/{revision_id}/takeoffs",
            post(create_quantity_takeoff),
        )
        .route("/api/v1/takeoffs/{takeoff_id}", get(get_quantity_takeoff))
        .route("/api/v1/quantity-delta", post(compare_quantity_takeoffs))
        .route(
            "/api/v1/projects/{project_id}/boq-items/{boq_item_id}/rates",
            post(create_boq_item_rate),
        )
        .route("/api/v1/cost-impact", post(calculate_cost_impact))
        .route("/api/v1/organizations", post(create_organization))
        .route("/api/v1/api-keys", post(create_api_key))
        .route("/api/v1/api-keys/{key_id}", delete(revoke_api_key))
        .route(
            "/api/v1/projects/{project_id}/drawings",
            post(create_drawing).get(list_drawings),
        )
        .route("/api/v1/drawings", post(upload_new_drawing))
        .route(
            "/api/v1/drawings/{drawing_id}/revisions",
            post(upload_revision).get(list_revisions),
        )
        .layer(DefaultBodyLimit::max(2 * MAX_UPLOAD_BYTES + 1024 * 1024))
        .with_state(state);
    #[cfg(test)]
    let app = app.layer(middleware::from_fn(inject_test_organization));
    app
}

async fn connect_db(database_url: &str) -> Result<PgPool, sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let upload_dir = PathBuf::from(
        env::var("PLANDELTA_UPLOAD_DIR").unwrap_or_else(|_| "data/uploads".to_owned()),
    );
    tokio::fs::create_dir_all(&upload_dir).await?;

    let database_url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/plandelta".to_owned());
    let db = connect_db(&database_url).await?;
    bootstrap_api_key(&db).await?;

    let address = env::var("PLANDELTA_BIND").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!("PlanDelta API listening on {}", listener.local_addr()?);

    let state = AppState { upload_dir, db };
    let app = build_app(state.clone()).layer(middleware::from_fn_with_state(state, authenticate));
    axum::serve(listener, app).await?;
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
        uri: &str,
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
            .uri(uri)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(axum::body::Body::from(body))
            .unwrap()
    }

    fn line_pdf(length: i64) -> Vec<u8> {
        use lopdf::{
            content::{Content, Operation},
            dictionary, Document, Object, Stream,
        };

        let mut document = Document::with_version("1.7");
        let pages_id = document.new_object_id();
        let content_id = document.add_object(Stream::new(
            dictionary! {},
            Content {
                operations: vec![
                    Operation::new("m", vec![0.into(), 10.into()]),
                    Operation::new("l", vec![length.into(), 10.into()]),
                    Operation::new("S", vec![]),
                ],
            }
            .encode()
            .unwrap(),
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
        let root_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", root_id);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    }

    async fn add_test_revision(state: &AppState, drawing_id: Uuid, length: i64) -> Uuid {
        let id = Uuid::new_v4();
        let bytes = line_pdf(length);
        let storage_path = store_pdf(&state.upload_dir, id, &bytes).await.unwrap();
        insert_revision(
            &state.db,
            id,
            drawing_id,
            "takeoff.pdf",
            &storage_path,
            bytes.len() as i64,
        )
        .await
        .unwrap();
        id
    }

    fn json_request(
        uri: &str,
        payload: serde_json::Value,
    ) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(payload.to_string()))
            .unwrap()
    }

    /// Tests that touch the database read DATABASE_URL (falling back to the same
    /// default the binary uses) and run migrations against it, same as `main`.
    /// Requires a reachable, disposable Postgres instance.
    async fn test_state() -> AppState {
        let upload_dir = std::env::temp_dir().join(format!("plandelta-{}", Uuid::new_v4()));
        tokio::fs::create_dir_all(&upload_dir).await.unwrap();
        let database_url = env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/plandelta".to_owned());
        let db = connect_db(&database_url)
            .await
            .expect("DATABASE_URL must point at a reachable Postgres instance for tests");
        AppState { upload_dir, db }
    }

    #[tokio::test]
    async fn boq_takeoffs_persist_and_compare_only_explicitly_mapped_quantities() {
        use tower::ServiceExt;

        let state = test_state().await;
        let upload_dir = state.upload_dir.clone();
        let db = state.db.clone();
        let (project_id,): (Uuid,) = sqlx::query_as(
            "INSERT INTO projects (organization_id, name) VALUES ($1, $2) RETURNING id",
        )
        .bind(Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap())
        .bind(format!("BOQ integration {}", Uuid::new_v4()))
        .fetch_one(&db)
        .await
        .unwrap();
        let (drawing_id,): (Uuid,) =
            sqlx::query_as("INSERT INTO drawings (project_id, name) VALUES ($1, $2) RETURNING id")
                .bind(project_id)
                .bind("Takeoff integration")
                .fetch_one(&db)
                .await
                .unwrap();
        let revision_one = add_test_revision(&state, drawing_id, 10).await;
        let revision_two = add_test_revision(&state, drawing_id, 15).await;
        let app = build_app(state.clone());

        let response = app
            .clone()
            .oneshot(json_request(
                &format!("/api/v1/projects/{project_id}/boq-items"),
                serde_json::json!({
                    "code": "WALL-01",
                    "description": "Measured wall line",
                    "unit": "m"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let item: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let item_id = item["id"].as_str().unwrap();

        let make_takeoff = |revision_id: Uuid| {
            json_request(
                &format!("/api/v1/projects/{project_id}/revisions/{revision_id}/takeoffs"),
                serde_json::json!({
                    "units_per_pdf_point": 1.0,
                    "unit": "m",
                    "scale_uncertainty_percent": 1.0,
                    "assignments": [{
                        "page_number": 1,
                        "path_index": 0,
                        "boq_item_id": item_id,
                        "measurement_kind": "length"
                    }]
                }),
            )
        };
        let response = app
            .clone()
            .oneshot(make_takeoff(revision_one))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let first: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(first["lines"][0]["quantity"], 10.0);

        let response = app
            .clone()
            .oneshot(make_takeoff(revision_two))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let second: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(second["lines"][0]["quantity"], 15.0);

        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/takeoffs/{}",
                        first["id"].as_str().unwrap()
                    ))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let restored: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(restored["lines"][0]["quantity"], 10.0);

        let response = app
            .oneshot(json_request(
                "/api/v1/quantity-delta",
                serde_json::json!({
                    "previous_takeoff_id": first["id"],
                    "current_takeoff_id": second["id"]
                }),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(delta["rows"][0]["quantity_delta"], 5.0);
        assert_eq!(delta["rows"][0]["status"], "comparable");

        sqlx::query("DELETE FROM projects WHERE id = $1")
            .bind(project_id)
            .execute(&db)
            .await
            .unwrap();
        tokio::fs::remove_dir_all(upload_dir).await.unwrap();
    }

    #[tokio::test]
    async fn project_listing_isolated_by_organization() {
        use tower::ServiceExt;

        let state = test_state().await;
        let db = state.db.clone();
        let organization_id = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization_id)
            .bind(format!("Tenant {}", organization_id))
            .execute(&db)
            .await
            .unwrap();

        let project_name = format!("Tenant project {}", Uuid::new_v4());
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/api/v1/projects")
            .header("content-type", "application/json")
            .header("x-test-organization-id", organization_id.to_string())
            .body(axum::body::Body::from(
                serde_json::json!({ "name": project_name }).to_string(),
            ))
            .unwrap();
        let app = build_app(state);
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);

        let default_response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri("/api/v1/projects")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(default_response.status(), StatusCode::OK);
        let default_body = axum::body::to_bytes(default_response.into_body(), 16_384)
            .await
            .unwrap();
        let default_projects: serde_json::Value = serde_json::from_slice(&default_body).unwrap();
        assert!(!default_projects
            .as_array()
            .unwrap()
            .iter()
            .any(|project| project["name"] == project_name));

        let tenant_response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri("/api/v1/projects")
                    .header("x-test-organization-id", organization_id.to_string())
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(tenant_response.status(), StatusCode::OK);
        let tenant_body = axum::body::to_bytes(tenant_response.into_body(), 16_384)
            .await
            .unwrap();
        let tenant_projects: serde_json::Value = serde_json::from_slice(&tenant_body).unwrap();
        assert!(tenant_projects
            .as_array()
            .unwrap()
            .iter()
            .any(|project| project["name"] == project_name));

        sqlx::query("DELETE FROM projects WHERE organization_id = $1")
            .bind(organization_id)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM organizations WHERE id = $1")
            .bind(organization_id)
            .execute(&db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn upload_endpoint_stores_pdf_and_returns_identifier() {
        use tower::ServiceExt;

        let state = test_state().await;
        let upload_dir = state.upload_dir.clone();
        let app = build_app(state);
        let content = b"%PDF-1.7\nfixture";
        let response = app
            .oneshot(multipart_request(
                "/api/v1/drawings",
                "drawing.pdf",
                content,
            ))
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
        assert_eq!(payload["revision_number"], 1);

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

        let state = test_state().await;
        let upload_dir = state.upload_dir.clone();
        let app = build_app(state);
        let response = app
            .oneshot(multipart_request(
                "/api/v1/drawings",
                "drawing.pdf",
                b"not a PDF",
            ))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        tokio::fs::remove_dir_all(upload_dir).await.unwrap();
    }

    #[tokio::test]
    async fn upload_endpoint_returns_413_for_oversized_pdf() {
        use tower::ServiceExt;

        let state = test_state().await;
        let upload_dir = state.upload_dir.clone();
        let app = build_app(state);
        let mut content = vec![b'x'; MAX_UPLOAD_BYTES + 1];
        content[..5].copy_from_slice(b"%PDF-");
        let response = app
            .oneshot(multipart_request("/api/v1/drawings", "large.pdf", &content))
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

        let state = test_state().await;
        let upload_dir = state.upload_dir.clone();
        let app = build_app(state);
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
        tokio::fs::remove_dir_all(upload_dir).await.unwrap();
    }

    #[tokio::test]
    async fn two_revisions_can_be_stored_and_retrieved_under_one_drawing() {
        use tower::ServiceExt;

        let state = test_state().await;
        let upload_dir = state.upload_dir.clone();
        let db = state.db.clone();
        let app = build_app(state);

        // Revision 1: creates the drawing.
        let response = app
            .clone()
            .oneshot(multipart_request(
                "/api/v1/drawings",
                "site-plan.pdf",
                b"%PDF-1.7\nrev1",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let first: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let drawing_id = first["drawing_id"].as_str().unwrap().to_owned();
        assert_eq!(first["revision_number"], 1);

        // Revision 2: added to the same drawing.
        let response = app
            .clone()
            .oneshot(multipart_request(
                &format!("/api/v1/drawings/{drawing_id}/revisions"),
                "site-plan.pdf",
                b"%PDF-1.7\nrev2",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let second: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(second["drawing_id"], drawing_id);
        assert_eq!(second["revision_number"], 2);

        // Both revisions are retrievable, in order, under that one drawing.
        let request = axum::http::Request::builder()
            .uri(format!("/api/v1/drawings/{drawing_id}/revisions"))
            .body(axum::body::Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let revisions: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(revisions.as_array().unwrap().len(), 2);
        assert_eq!(revisions[0]["revision_number"], 1);
        assert_eq!(revisions[1]["revision_number"], 2);

        sqlx::query("DELETE FROM drawings WHERE id = $1::uuid")
            .bind(&drawing_id)
            .execute(&db)
            .await
            .unwrap();
        tokio::fs::remove_dir_all(upload_dir).await.unwrap();
    }
}
