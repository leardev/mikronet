//! API error type, rendered the way ASP.NET Core [ApiController] renders the matching results.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Debug)]
pub enum ApiError {
    /// `NotFound()` — RFC 9110 problem details
    NotFound,
    /// `NotFound("text")` / `NotFound(new {...})`
    NotFoundWith(Value),
    /// `BadRequest("text")` / `BadRequest(new {...})`
    BadRequest(Value),
    /// `Conflict(...)`
    Conflict(Value),
    Unauthorized,
    Forbidden,
    /// `StatusCode(n, body)`
    Status(StatusCode, Value),
    /// [ApiController] automatic model-validation 400 (`errors` = field -> messages)
    Validation(Value),
    Internal(anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        ApiError::BadRequest(Value::String(msg.into()))
    }
    pub fn bad_request_json(v: Value) -> Self {
        ApiError::BadRequest(v)
    }
    pub fn not_found_msg(msg: impl Into<String>) -> Self {
        ApiError::NotFoundWith(Value::String(msg.into()))
    }
    /// `The {field} field is required.` validation problem, as ASP.NET emits for missing required inputs.
    pub fn required(field: &str) -> Self {
        ApiError::Validation(json!({ field: [format!("The {field} field is required.")] }))
    }
    /// 400 RFC 9110 problem details with a `title`.
    pub fn problem(title: impl Into<String>) -> Self {
        ApiError::BadRequest(json!({ "type": "https://tools.ietf.org/html/rfc9110#section-15.5.1", "title": title.into(), "status": 400 }))
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        ApiError::Conflict(Value::String(msg.into()))
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError::Internal(e.into())
    }
}

fn trace_id() -> String {
    format!("00-{}-{}-00", uuid::Uuid::new_v4().simple(), &uuid::Uuid::new_v4().simple().to_string()[..16])
}

fn problem(status: StatusCode, title: &str, type_: &str) -> Response {
    problem_body(status, json!({ "type": type_, "title": title, "status": status.as_u16(), "traceId": trace_id() }))
}

fn problem_body(status: StatusCode, body: Value) -> Response {
    let mut r = (status, body.to_string()).into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json; charset=utf-8"));
    r
}

/// Strings are written as text/plain (ASP.NET's StringOutputFormatter), everything else as JSON.
pub fn object_result(status: StatusCode, v: Value) -> Response {
    match v {
        Value::String(s) => {
            let mut r = (status, s).into_response();
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
            r
        }
        other => {
            let mut r = (status, crate::json::to_string(&other).unwrap_or_default()).into_response();
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
            r
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            ApiError::NotFound => problem(StatusCode::NOT_FOUND, "Not Found", "https://tools.ietf.org/html/rfc9110#section-15.5.5"),
            ApiError::NotFoundWith(v) => object_result(StatusCode::NOT_FOUND, v),
            ApiError::BadRequest(v) => object_result(StatusCode::BAD_REQUEST, v),
            ApiError::Conflict(v) => object_result(StatusCode::CONFLICT, v),
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED.into_response(),
            ApiError::Forbidden => StatusCode::FORBIDDEN.into_response(),
            ApiError::Status(s, v) => object_result(s, v),
            ApiError::Validation(errors) => problem_body(
                StatusCode::BAD_REQUEST,
                json!({
                    "type": "https://tools.ietf.org/html/rfc9110#section-15.5.1",
                    "title": "One or more validation errors occurred.",
                    "status": 400,
                    "errors": errors,
                    "traceId": trace_id(),
                }),
            ),
            ApiError::Internal(e) => {
                tracing::error!("Unhandled error: {e:#}");
                problem(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "An error occurred while processing your request.",
                    "https://tools.ietf.org/html/rfc9110#section-15.6.1",
                )
            }
        }
    }
}

/// `Ok(value)` as a JSON 200 response.
pub fn ok<T: serde::Serialize>(v: T) -> ApiResult<Response> {
    Ok(json_response(StatusCode::OK, &v))
}

pub fn json_response<T: serde::Serialize>(status: StatusCode, v: &T) -> Response {
    match crate::json::to_vec(v) {
        Ok(body) => {
            let mut r = (status, body).into_response();
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
            r
        }
        Err(e) => ApiError::Internal(e.into()).into_response(),
    }
}

/// `NoContent()`
pub fn no_content() -> ApiResult<Response> {
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `CreatedAtAction(...)` — 201 with JSON body (Location header omitted by the frontend anyway).
pub fn created<T: serde::Serialize>(v: T) -> ApiResult<Response> {
    Ok(json_response(StatusCode::CREATED, &v))
}
