use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use autosupporter::core::plate::PlateStore;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn test_app(tag: &str) -> axum::Router {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let db = DatabaseRegistry::load_from_dir(root.join("data")).expect("DB load");
    let tmp_dir = std::env::temp_dir().join(format!("autosupporter_api_test_{tag}"));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let plate = PlateStore::load(&tmp_dir).expect("plate store init");
    let state = AppState {
        engine: Arc::new(std::sync::RwLock::new(TriangulationEngine::new(db))),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
        plate: Arc::new(Mutex::new(plate)),
        data_dir: tmp_dir.clone(),
        exports_dir: tmp_dir.join("exports"),
    };
    build_router(state, root.join("web"))
}

fn cube_ascii_stl(size: f64) -> String {
    let s = size;
    let tris = [
        // Bottom (z=0)
        ((0.0, 0.0, 0.0), (s, s, 0.0), (s, 0.0, 0.0)),
        ((0.0, 0.0, 0.0), (0.0, s, 0.0), (s, s, 0.0)),
        // Top (z=s)
        ((0.0, 0.0, s), (s, 0.0, s), (s, s, s)),
        ((0.0, 0.0, s), (s, s, s), (0.0, s, s)),
        // Front (y=0)
        ((0.0, 0.0, 0.0), (s, 0.0, 0.0), (s, 0.0, s)),
        ((0.0, 0.0, 0.0), (s, 0.0, s), (0.0, 0.0, s)),
        // Back (y=s)
        ((0.0, s, 0.0), (s, s, s), (s, s, 0.0)),
        ((0.0, s, 0.0), (0.0, s, s), (s, s, s)),
        // Left (x=0)
        ((0.0, 0.0, 0.0), (0.0, 0.0, s), (0.0, s, s)),
        ((0.0, 0.0, 0.0), (0.0, s, s), (0.0, s, 0.0)),
        // Right (x=s)
        ((s, 0.0, 0.0), (s, s, s), (s, 0.0, s)),
        ((s, 0.0, 0.0), (s, s, 0.0), (s, s, s)),
    ];
    let mut out = String::from("solid cube\n");
    for (a, b, c) in tris {
        out.push_str(&format!(
            "facet normal 0 0 0\n  outer loop\n    vertex {} {} {}\n    vertex {} {} {}\n    vertex {} {} {}\n  endloop\nendfacet\n",
            a.0, a.1, a.2, b.0, b.1, b.2, c.0, c.1, c.2
        ));
    }
    out.push_str("endsolid cube\n");
    out
}

#[tokio::test]
async fn health_and_catalog_endpoints_return_ok() {
    let app = test_app("health");
    let res = app
        .clone()
        .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["printers_count"], 25);
    assert_eq!(json["resins_count"], 36);
}

#[tokio::test]
async fn triangulate_returns_404_and_422_with_uniform_error_envelope() {
    let app = test_app("tri_err");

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

#[tokio::test]
async fn plate_upload_orient_support_and_delete_flow() {
    let app = test_app("plate_flow");
    let stl = cube_ascii_stl(20.0);

    let upload_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/models?name=cube.stl")
                .header("content-type", "application/octet-stream")
                .body(Body::from(stl))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(upload_res.status(), StatusCode::OK);
    let payload: serde_json::Value =
        serde_json::from_slice(&upload_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(payload["plate"]["models"].as_array().unwrap().len(), 1);
    let model = &payload["plate"]["models"][0];
    let model_id = model["id"].as_str().unwrap().to_string();
    assert!(model["supports"].is_null(), "Upload must start in preview-first mode");

    let sup_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/auto-support")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sup_res.status(), StatusCode::OK);
    let sup_payload: serde_json::Value =
        serde_json::from_slice(&sup_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let sup_model = &sup_payload["plate"]["models"][0];
    assert!(!sup_model["supports"]["pillars"].as_array().unwrap().is_empty());
    assert!(sup_model["supports"]["counts"]["audit_passes"].as_u64().unwrap() >= 1);
    assert!(sup_payload["plate"]["last_triangulation"]["exposure"]["normal_exposure_s"]
        .as_f64()
        .unwrap()
        > 2.0);

    let stl_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/plate/models/{model_id}/stl"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stl_res.status(), StatusCode::OK);
    let stl_bytes = stl_res.into_body().collect().await.unwrap().to_bytes();
    assert!(stl_bytes.len() > 84);

    // Move + scale + rotate model
    let patch_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/plate/models/{model_id}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"offset_x_mm":25.0,"offset_y_mm":-15.0,"scale":1.5,"rz_deg":45.0,"mirror_x":true}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(patch_res.status(), StatusCode::OK);
    let patch_json: serde_json::Value =
        serde_json::from_slice(&patch_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let patched = &patch_json["plate"]["models"][0];
    assert_eq!(patched["offset_x_mm"], 25.0);
    assert_eq!(patched["offset_y_mm"], -15.0);
    assert_eq!(patched["scale"], 1.5);
    assert_eq!(patched["mirror_x"], true);

    // Duplicate model -> should switch plate to multi_plate_mode
    let dup_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/plate/models/{model_id}/duplicate"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup_res.status(), StatusCode::OK);
    let dup_json: serde_json::Value =
        serde_json::from_slice(&dup_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(dup_json["plate"]["models"].as_array().unwrap().len(), 2);
    assert_eq!(
        dup_json["plate"]["last_triangulation"]["peel_thermal"]["multi_plate_mode"],
        true
    );

    let del_res = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/plate/models/{model_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_res.status(), StatusCode::OK);
    let del_payload: serde_json::Value =
        serde_json::from_slice(&del_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(del_payload["plate"]["models"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn plate_capacity_scales_across_printers_and_user_preset_saves() {
    let app = test_app("capacity");
    let stl = cube_ascii_stl(30.0);
    let up = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/models?name=mini.stl")
                .header("content-type", "application/octet-stream")
                .body(Body::from(stl))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(up.status(), StatusCode::OK);
    let up_json: serde_json::Value =
        serde_json::from_slice(&up.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let cap_12k = up_json["plate"]["capacity"]["max_supported_miniatures"]
        .as_u64()
        .unwrap();

    // Switch to Jupiter SE (277.85 x 156.26 mm) -> larger capacity
    let set_jup = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/plate/settings")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"printer_id":"elegoo_jupiter_se_6k","resin_id":"anycubic_water_wash_abs_like_3_0","ambient_temp_c":22.0,"layer_height_mm":0.05,"k_macchina":1.0,"vat_preheated":false,"auto_orient":true,"auto_supports":false}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(set_jup.status(), StatusCode::OK);
    let jup_json: serde_json::Value =
        serde_json::from_slice(&set_jup.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let cap_jup = jup_json["plate"]["capacity"]["max_supported_miniatures"]
        .as_u64()
        .unwrap();

    // Switch to Prusa SL1S (127 x 80 mm) -> smaller capacity
    let set_sl1s = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/plate/settings")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"printer_id":"prusa_sl1s_speed","resin_id":"anycubic_water_wash_abs_like_3_0","ambient_temp_c":22.0,"layer_height_mm":0.05,"k_macchina":1.0,"vat_preheated":false,"auto_orient":true,"auto_supports":false}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(set_sl1s.status(), StatusCode::OK);
    let sl1s_json: serde_json::Value =
        serde_json::from_slice(&set_sl1s.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let cap_sl1s = sl1s_json["plate"]["capacity"]["max_supported_miniatures"]
        .as_u64()
        .unwrap();

    assert!(cap_jup > cap_12k && cap_12k > cap_sl1s, "cap_jup={cap_jup}, cap_12k={cap_12k}, cap_sl1s={cap_sl1s}");

    // Save custom user resin preset
    let preset_res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/presets/resins")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"id":"user_test_blend","name":"User Test Blend","category":"abs_like","color":"grey","confidence_tier":"estimated","resin_class":"abs_like","liquid_density_g_cm3":1.1,"solid_density_g_cm3":1.16,"viscosity_25c_mpa_s":250.0,"shore_hardness":"82D","pigment_factor_default":1.0,"estimated_fields":[],"hardware_todos":[]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(preset_res.status(), StatusCode::OK);
}
