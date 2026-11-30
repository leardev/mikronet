use axum::http::StatusCode;

use crate::common::{As, TestApp};

#[tokio::test]
async fn openapi_document_is_served_without_authentication() {
    let app = TestApp::new().await;
    let r = app.get_as("/openapi/v1.json", As::Anonymous).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.content_type().starts_with("application/json"));
    let spec = r.json();
    assert!(spec["paths"]["/api/v1/clients/{id}"]["get"].is_object());
}

#[tokio::test]
async fn roles_gate_the_api() {
    let app = TestApp::new().await;
    assert_eq!(app.get_as("/api/v1/settings", As::Admin).await.status, StatusCode::OK);
    assert_eq!(app.get_as("/api/v1/settings", As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get_as("/api/v1/settings", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get_as("/api/v1/dashboard", As::Viewer).await.status, StatusCode::OK);
    let status = app.get_as("/api/v1/auth/status", As::Viewer).await.ok();
    assert_eq!(status["authenticated"], true);
    assert_eq!(status["role"], "viewer");
}
