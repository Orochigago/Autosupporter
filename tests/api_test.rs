use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn test_app() -> axum::Router {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let db = DatabaseRegistry::load_from_dir(root.join("data")).expect("DB load");
    let state = AppState {
        engine: Arc::new(TriangulationEngine::new(db)),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
    };
    build_router(state, root.join("web"))
}

#[tokio::test]
async fn health_and_catalog_endpoints_return_ok() {
    let app = test_app();
    let res = app
        .clone()
        .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["printers_count"], 3);
    assert_eq!(json["resins_count"], 1);
}

#[tokio::test]
async fn triangulate_returns_404_and_422_with_uniform_error_envelope() {
    let app = test_app();

    let not_found = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/triangulate")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"printer_id":"missing","resin_id":"anycubic_water_wash_abs_like_3_0","ambient_temp_c":22,"mesh":{"volume_cm3":10,"max_area_mm2":100,"height_mm":20,"is_multi_plate":false}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
    let nf_body: serde_json::Value =
        serde_json::from_slice(&not_found.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(nf_body["error"]["code"], "RESOURCE_NOT_FOUND");

    let invalid = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/triangulate")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"printer_id":"elegoo_mars_5_ultra_9k","resin_id":"anycubic_water_wash_abs_like_3_0","ambient_temp_c":22,"mesh":{"volume_cm3":10,"max_area_mm2":100,"height_mm":999,"is_multi_plate":false}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let inv_body: serde_json::Value =
        serde_json::from_slice(&invalid.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(inv_body["error"]["code"], "VALIDATION_ERROR");
}
