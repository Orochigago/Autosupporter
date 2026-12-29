use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use autosupporter::core::mesh::{Mesh, Triangle, Vec3};
use autosupporter::core::models::SupportPreset;
use autosupporter::core::orient::{
    compute_optimal_theta_v_deg, find_best_orientation_semantic, OrientOptions,
};
use autosupporter::core::plate::PlateStore;
use autosupporter::core::support_mesh::build_supported_model_mesh;
use autosupporter::core::supports::{generate_supports, MULTI_PLATE_RAFT_CLEARANCE_MM};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn box_tris(x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64) -> Vec<Triangle> {
    let raw = [
        ((x0, y0, z0), (x1, y1, z0), (x1, y0, z0)),
        ((x0, y0, z0), (x0, y1, z0), (x1, y1, z0)),
        ((x0, y0, z1), (x1, y0, z1), (x1, y1, z1)),
        ((x0, y0, z1), (x1, y1, z1), (x0, y1, z1)),
        ((x0, y0, z0), (x1, y0, z0), (x1, y0, z1)),
        ((x0, y0, z0), (x1, y0, z1), (x0, y0, z1)),
        ((x0, y1, z0), (x1, y1, z1), (x1, y1, z0)),
        ((x0, y1, z0), (x0, y1, z1), (x1, y1, z1)),
        ((x0, y0, z0), (x0, y0, z1), (x0, y1, z1)),
        ((x0, y0, z0), (x0, y1, z1), (x0, y1, z0)),
        ((x1, y0, z0), (x1, y1, z1), (x1, y0, z1)),
        ((x1, y0, z0), (x1, y1, z0), (x1, y1, z1)),
    ];
    raw.into_iter()
        .map(|(a, b, c)| Triangle {
            a: Vec3::new(a.0, a.1, a.2),
            b: Vec3::new(b.0, b.1, b.2),
            c: Vec3::new(c.0, c.1, c.2),
        })
        .collect()
}

#[test]
fn arctan_angle_matches_saturn4u_16k_spec() {
    let theta_v = compute_optimal_theta_v_deg(14.0, 19.0, 0.05);
    assert!((theta_v - 18.46).abs() < 0.2, "got {theta_v}");
}

#[test]
fn semantic_orientator_never_flips_upright_miniature_upside_down() {
    // Upright T-shaped figure (wider shoulder canopy at top, boots at bottom)
    let mut tris = box_tris(-4.0, -4.0, 0.0, 4.0, 4.0, 22.0);
    tris.extend(box_tris(-12.0, -6.0, 22.0, 12.0, 6.0, 32.0));
    let mesh = Mesh { triangles: tris };

    let res = find_best_orientation_semantic(&mesh, &OrientOptions::with_angle(36.0));
    let up = Vec3::new(0.0, 0.0, 1.0).rotate_xyz(
        res.rx_deg.to_radians(),
        res.ry_deg.to_radians(),
        0.0,
    );
    assert!(
        up.z >= 50.0_f64.to_radians().cos() - 1e-6,
        "model was flipped! up.z={} (rx={}, ry={})",
        up.z,
        res.rx_deg,
        res.ry_deg
    );
}

#[test]
fn slender_blade_avoids_horizontal_orientation() {
    // Slender vertical sword (2 x 2 x 40 mm, aspect ratio 20:1)
    let mesh = Mesh {
        triangles: box_tris(-1.0, -1.0, 0.0, 1.0, 1.0, 40.0),
    };
    let res = find_best_orientation_semantic(&mesh, &OrientOptions::with_angle(36.0));
    assert!(res.slender_component_detected);
    let rot_axis = Vec3::new(0.0, 0.0, 1.0)
        .rotate_xyz(res.rx_deg.to_radians(), res.ry_deg.to_radians(), 0.0)
        .normalize();
    assert!(rot_axis.z.abs() > 0.70, "slender blade tilted too flat: z={}", rot_axis.z);
}

#[test]
fn generates_thin_selective_bracing_and_printable_stl_mesh() {
    // Wide elevated canopy at z=16..24 mm so trunks are > 9.1 mm tall and brace cleanly
    let mesh = Mesh {
        triangles: box_tris(-12.0, -8.0, 0.0, 12.0, 8.0, 8.0),
    }
    .oriented(20.0, 0.0, 0.0);

    let preset = SupportPreset {
        estimated_mass_g: 12.0,
        f_tilt: 0.85,
        f_eta: 1.18,
        f_mech: 1.10,
        f_mass: 1.0,
        tip_diameter_mm: 0.30,
        tip_penetration_mm: 0.10,
        shaft_diameter_mm: 1.10,
        bracing_diameter_mm: 0.61,
        bracing_trigger_height_mm: 9.1,
        body_clearance_mm: 0.65,
        cone_draft_angle_deg: 60.0,
        bracing_spacing_mm: 10.0,
        raft_thickness_mm: 1.2,
        raft_bevel_deg: 45.0,
        critical_overhang_angle_deg: 36.0,
        anchor_density: "standard".to_string(),
        suction_cup_warning: false,
        ..Default::default()
    };
    let sup = generate_supports(&mesh, &preset, MULTI_PLATE_RAFT_CLEARANCE_MM + 8.0);
    assert!(!sup.trunks.is_empty());
    assert!(!sup.branches.is_empty());
    assert!(sup.body_clearance_mm >= 0.65);
    for st in &sup.bracing {
        assert!(st.diameter_mm <= 0.65 * 1.60 + 0.01);
    }

    let lifted = mesh.oriented(0.0, 0.0, MULTI_PLATE_RAFT_CLEARANCE_MM + 8.0);
    let merged = build_supported_model_mesh(&lifted, &sup);
    assert!(merged.triangles.len() > lifted.triangles.len());
    let bin = merged.to_binary_stl();
    assert!(Mesh::from_stl_bytes(&bin).is_ok());
}

#[tokio::test]
async fn open_satellite_endpoint_exports_supported_stl_and_profile() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let db = DatabaseRegistry::load_from_dir(root.join("data")).expect("DB load");
    let tmp_dir = std::env::temp_dir().join("autosupporter_sat_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let plate = PlateStore::load(&tmp_dir).expect("plate init");
    let state = AppState {
        engine: Arc::new(std::sync::RwLock::new(TriangulationEngine::new(db))),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
        plate: Arc::new(Mutex::new(plate)),
        data_dir: tmp_dir.clone(),
        exports_dir: tmp_dir.join("exports"),
    };
    let app = build_router(state, root.join("web"));

    let stl_bytes = Mesh {
        triangles: box_tris(0.0, 0.0, 0.0, 20.0, 20.0, 10.0),
    }
    .to_binary_stl();

    let up = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/models?name=mini.stl")
                .header("content-type", "application/octet-stream")
                .body(Body::from(stl_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(up.status(), StatusCode::OK);

    let sat = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/plate/open-satellite")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"launch":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sat.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&sat.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(!body["launched"].as_bool().unwrap());
    assert!(std::path::Path::new(body["stl_path"].as_str().unwrap()).exists());
    assert!(std::path::Path::new(body["profile_path"].as_str().unwrap()).exists());
}
