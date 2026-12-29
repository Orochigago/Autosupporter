use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::{EngineError, TriangulationEngine};
use autosupporter::core::plate::{PlateError, PlateStore};
use autosupporter::core::supports::{GeneratedSupports, RaftGeometry, SupportClassCounts};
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
    assert_eq!(json["resins_count"], 37);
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

#[tokio::test]
async fn arrange_supports_anchor_unified_raft_and_cancels_on_overflow() {
    let app = test_app("arrange_opts");
    let stl = cube_ascii_stl(35.0);

    // Upload 2 models (each ~40x40 mm with projected margin)
    let mut ids = Vec::new();
    for name in ["a.stl", "b.stl"] {
        let up = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/plate/models?name={name}"))
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(stl.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::OK);
        let j: serde_json::Value =
            serde_json::from_slice(&up.into_body().collect().await.unwrap().to_bytes()).unwrap();
        ids.push(
            j["plate"]["models"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }

    // 1. Arrange at corner without unified raft
    let corner_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/arrange")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"anchor":"corner"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(corner_res.status(), StatusCode::OK);
    let corner_json: serde_json::Value =
        serde_json::from_slice(&corner_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    for m in corner_json["plate"]["models"].as_array().unwrap() {
        assert_eq!(m["in_bounds"], true);
        assert_eq!(m["collides_other"], false);
        assert!(m["offset_x_mm"].as_f64().unwrap() < 0.0);
        assert!(m["offset_y_mm"].as_f64().unwrap() < 0.0);
    }

    // 2. Arrange at side with unified raft connecting both models
    let unified_body = serde_json::json!({
        "anchor": "side",
        "unified_raft_model_ids": ids
    });
    let uni_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/arrange")
                .header("content-type", "application/json")
                .body(Body::from(unified_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(uni_res.status(), StatusCode::OK);
    let uni_json: serde_json::Value =
        serde_json::from_slice(&uni_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(!uni_json["plate"]["shared_raft_links"].as_array().unwrap().is_empty());

    // 3. Overflow without unified raft -> best-effort: the oversized model is parked
    // outside the plate and flagged, the fitting one stays on it.
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/plate/models/{}", ids[0]))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"scale":4.5}"#))
                .unwrap(),
        )
        .await
        .unwrap();

    let ov_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/arrange")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"anchor":"center"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ov_res.status(), StatusCode::OK, "best-effort arrange must not fail");

    let after = app
        .clone()
        .oneshot(Request::builder().uri("/api/plate").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let after_json: serde_json::Value =
        serde_json::from_slice(&after.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let big = &after_json["plate"]["models"][0];
    let small = &after_json["plate"]["models"][1];
    assert_eq!(big["in_bounds"], false, "oversized model must be parked outside");
    assert_eq!(small["in_bounds"], true, "the fitting model must stay on the plate");
    assert_eq!(small["collides_other"], false);

    // 4. Overflow WITH unified raft -> strict cancel without moving anything.
    let (bx, by) = (
        big["offset_x_mm"].as_f64().unwrap(),
        big["offset_y_mm"].as_f64().unwrap(),
    );
    let uni_ov = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/arrange")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({"anchor": "center", "unified_raft_model_ids": ids}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(uni_ov.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let after2 = app
        .oneshot(Request::builder().uri("/api/plate").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let after2_json: serde_json::Value =
        serde_json::from_slice(&after2.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let big2 = &after2_json["plate"]["models"][0];
    assert!(
        (big2["offset_x_mm"].as_f64().unwrap() - bx).abs() < 1e-6
            && (big2["offset_y_mm"].as_f64().unwrap() - by).abs() < 1e-6,
        "overflow unified-raft arrange must cancel without moving models!"
    );
}

#[tokio::test]
async fn uploads_ten_models_all_present_with_consistent_stl() {
    let app = test_app("batch10");
    let stl = cube_ascii_stl(12.0).into_bytes();

    for i in 0..10 {
        let up = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/plate/models?name=m{i}.stl"))
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(stl.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::OK, "upload {i} must succeed");
    }

    let plate_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/plate").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&plate_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let models = json["plate"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 10, "all 10 uploaded models must be on the plate");
    let mut ids: Vec<&str> = models.iter().map(|m| m["id"].as_str().unwrap()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 10, "model ids must be unique");

    // Every served STL must be a complete binary STL (no torn/partial reads).
    for m in models {
        let id = m["id"].as_str().unwrap();
        let stl_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/plate/models/{id}/stl"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stl_res.status(), StatusCode::OK, "stl of {id} must be served");
        let bytes = stl_res.into_body().collect().await.unwrap().to_bytes();
        assert!(bytes.len() >= 84, "stl of {id} is too short");
        let ntri = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        assert!(ntri > 0, "stl of {id} has no triangles");
        assert_eq!(
            bytes.len(),
            84 + 50 * ntri,
            "stl of {id} is truncated or inconsistent"
        );
    }
}

#[test]
fn failed_add_model_leaves_no_partial_state() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let db = DatabaseRegistry::load_from_dir(root.join("data")).expect("DB load");
    let engine = TriangulationEngine::new(db);
    let tmp_dir = std::env::temp_dir().join(format!(
        "autosupporter_api_test_rollback_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut store = PlateStore::load(&tmp_dir).expect("plate store init");
    // With an unknown printer the post-push recompute fails, exercising the rollback.
    store.state.settings.printer_id = "nonexistent_printer".to_string();

    let stl = cube_ascii_stl(10.0).into_bytes();
    let err = store
        .add_model("a.stl".to_string(), &stl, &engine)
        .expect_err("add with unknown printer must fail");
    assert!(
        matches!(err, PlateError::Engine(EngineError::UnknownPrinter(_))),
        "unexpected error: {err:?}"
    );
    assert!(
        store.state.models.is_empty(),
        "a failed add must not leave a zombie model behind"
    );
    assert_eq!(store.state.next_seq, 1, "model id sequence must be rolled back");
    assert!(
        !store.raw_stl_path("model_1.stl").exists(),
        "raw STL of the rolled-back model must be removed"
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn invalid_upload_is_rejected_and_leaves_plate_unchanged() {
    let app = test_app("upload_garbage");
    let bad = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/models?name=broken.stl")
                .header("content-type", "application/octet-stream")
                .body(Body::from("not an stl at all".as_bytes().to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let plate_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/plate").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&plate_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(json["plate"]["models"].as_array().unwrap().len(), 0);

    // A good upload after the failure gets a clean id and lands on the plate.
    let up = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/models?name=ok.stl")
                .header("content-type", "application/octet-stream")
                .body(Body::from(cube_ascii_stl(10.0).into_bytes()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(up.status(), StatusCode::OK);
    let j: serde_json::Value =
        serde_json::from_slice(&up.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let models = j["plate"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["id"].as_str().unwrap(), "model_1");
}

/// Supports whose raft protrudes far to one side make the footprint bounds asymmetric
/// around the model origin; auto_arrange must place by footprint center, not origin.
fn stub_supports(raft_min_x: f64, raft_max_x: f64) -> GeneratedSupports {
    GeneratedSupports {
        z_lift_mm: 0.5,
        body_clearance_mm: 0.65,
        neck_constriction_ratio: 0.65,
        raft: RaftGeometry {
            min_x: raft_min_x,
            max_x: raft_max_x,
            min_y: -20.0,
            max_y: 20.0,
            thickness_mm: 0.5,
            bevel_deg: 45.0,
            margin_mm: 1.0,
            feet: Vec::new(),
            links: Vec::new(),
        },
        tips: Vec::new(),
        trunks: Vec::new(),
        branches: Vec::new(),
        bracing: Vec::new(),
        counts: SupportClassCounts::default(),
        pillars: Vec::new(),
        islands: Vec::new(),
    }
}

#[test]
fn auto_arrange_places_asymmetric_footprints_without_collisions() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let db = DatabaseRegistry::load_from_dir(root.join("data")).expect("DB load");
    let engine = TriangulationEngine::new(db);
    let tmp_dir = std::env::temp_dir().join(format!(
        "autosupporter_api_test_asym_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut store = PlateStore::load(&tmp_dir).expect("plate store init");

    let stl = cube_ascii_stl(10.0).into_bytes();
    store.add_model("a.stl".to_string(), &stl, &engine).unwrap();
    store.add_model("b.stl".to_string(), &stl, &engine).unwrap();

    store.state.models[0].supports = Some(stub_supports(-5.0, 55.0));
    store.state.models[1].supports = Some(stub_supports(-55.0, 5.0));

    // duplicate_model re-runs auto_arrange without regenerating supports.
    store.duplicate_model("model_2", &engine).unwrap();

    for m in &store.state.models {
        assert!(m.in_bounds, "{} must sit on the plate", m.name);
        assert!(!m.collides_other, "{} must not collide with its neighbours", m.name);
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn recompute_is_incremental_and_leaves_unchanged_models_untouched() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let db = DatabaseRegistry::load_from_dir(root.join("data")).expect("DB load");
    let engine = TriangulationEngine::new(db);
    let tmp_dir = std::env::temp_dir().join(format!(
        "autosupporter_api_test_incr_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut store = PlateStore::load(&tmp_dir).expect("plate store init");

    let stl = cube_ascii_stl(10.0).into_bytes();
    store.add_model("a.stl".to_string(), &stl, &engine).unwrap();
    store.add_model("b.stl".to_string(), &stl, &engine).unwrap();

    // Stub A's computed supports: an incremental recompute must leave them alone.
    store.state.models[0].supports = Some(stub_supports(-5.0, 55.0));
    store.add_model("c.stl".to_string(), &stl, &engine).unwrap();

    let a = &store.state.models[0];
    let kept = a.supports.as_ref().expect("A's cached supports must survive the add");
    assert_eq!(
        kept.raft.max_x, 55.0,
        "adding a model must not recompute untouched models"
    );
    assert!(
        store.state.models[2].compute_key.is_some(),
        "the new model must still be computed"
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
