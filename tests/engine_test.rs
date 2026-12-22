use std::path::PathBuf;

use autosupporter::core::calibration::{apply_feedback, CalibrationState, PrintFeedback};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::{EngineError, TriangulationEngine};
use autosupporter::core::models::{
    ConfidenceTier, DiagnosticSeverity, ExposureSource, MeshMetrics, ResinClass, ResinSpec,
    TriangulationRequest,
};

fn load_engine() -> TriangulationEngine {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    let db = DatabaseRegistry::load_from_dir(dir).expect("DB load");
    TriangulationEngine::new(db)
}

fn sample_req(printer_id: &str, temp_c: f64, is_multi_plate: bool, vat_preheated: bool) -> TriangulationRequest {
    TriangulationRequest {
        printer_id: printer_id.to_string(),
        resin_id: "anycubic_water_wash_abs_like_3_0".to_string(),
        ambient_temp_c: temp_c,
        mesh: MeshMetrics {
            volume_cm3: 45.0,
            max_area_mm2: 1200.0,
            height_mm: 80.0,
            is_multi_plate,
            has_enclosed_cavities: false,
        },
        layer_height_mm: 0.05,
        k_macchina: 1.0,
        pigment_factor: None,
        vat_preheated,
    }
}

#[test]
fn triangulates_all_three_printers_with_class_fallback() {
    let engine = load_engine();
    for pid in [
        "elegoo_saturn_4_ultra_12k",
        "elegoo_saturn_4_ultra_16k",
        "elegoo_mars_5_ultra_9k",
    ] {
        let res = engine
            .triangulate(&sample_req(pid, 22.0, false, false))
            .expect("valid triangulation");
        assert_eq!(res.exposure.source, ExposureSource::ClassFallback);
        assert!(res.exposure.normal_exposure_s > 2.0);
        assert_eq!(res.exposure.curve_points.len(), 6);
        assert_eq!(res.peel_thermal.film_max_lift_speed_mm_min, 120.0);
    }
}

#[test]
fn jacobs_direct_formula_used_when_ec_dp_present() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    let mut db = DatabaseRegistry::load_from_dir(dir).expect("DB load");
    db.resins.push(ResinSpec {
        id: "ameralabs_amd3_ref".to_string(),
        name: "AmeraLabs AMD-3".to_string(),
        confidence_tier: ConfidenceTier::IsoVerified,
        resin_class: ResinClass::HighDetail,
        is_water_wash: false,
        liquid_density_g_cm3: 1.119,
        solid_density_g_cm3: 1.243,
        viscosity_25c_mpa_s: 390.0,
        viscosity_range_mpa_s: None,
        shore_hardness: "85D".to_string(),
        tensile_mpa: None,
        elongation_pct: None,
        hdt_045mpa_c: Some(128.42),
        shrinkage_pct_range: None,
        ec_mj_cm2: Some(1.14),
        dp_um: Some(82.0),
        pigment_factor_default: 1.0,
        estimated_fields: vec![],
        hardware_todos: vec![],
    });
    let engine = TriangulationEngine::new(db);
    let mut req = sample_req("elegoo_saturn_4_ultra_16k", 25.0, false, false);
    req.resin_id = "ameralabs_amd3_ref".to_string();
    let res = engine.triangulate(&req).expect("Jacobs direct");
    assert_eq!(res.exposure.source, ExposureSource::JacobsDirect);
    assert!((res.exposure.confidence_safety_margin - 1.0).abs() < f64::EPSILON);
}

#[test]
fn low_temperature_triggers_compensation_and_heater_advice() {
    let engine = load_engine();
    let cold_no_heat = engine
        .triangulate(&sample_req("elegoo_saturn_4_ultra_16k", 16.0, false, false))
        .expect("cold run");
    assert!(cold_no_heat
        .diagnostics
        .iter()
        .any(|d| d.code == "PREHEAT_RECOMMENDED"));
    assert!(cold_no_heat
        .diagnostics
        .iter()
        .any(|d| d.code == "LOW_TEMPERATURE" && d.severity == DiagnosticSeverity::Warning));
    assert!(cold_no_heat.peel_thermal.bottom_exposure_s > 35.0);
    assert!(cold_no_heat.peel_thermal.lift_speed_mm_min < 120.0);

    let cold_preheated = engine
        .triangulate(&sample_req("elegoo_saturn_4_ultra_16k", 16.0, false, true))
        .expect("preheated run");
    assert_eq!(cold_preheated.peel_thermal.effective_temp_c, 25.0);
    assert!(!cold_preheated
        .diagnostics
        .iter()
        .any(|d| d.code == "LOW_TEMPERATURE"));

    let freezing = engine
        .triangulate(&sample_req("elegoo_mars_5_ultra_9k", 13.0, false, false))
        .expect("sub-15C run");
    assert!(freezing
        .diagnostics
        .iter()
        .any(|d| d.code == "CRITICAL_LOW_TEMPERATURE" && d.severity == DiagnosticSeverity::Critical));
}

#[test]
fn multi_plate_adjusts_tilt_release_and_overhang_angle() {
    let engine = load_engine();
    let single = engine
        .triangulate(&sample_req("elegoo_saturn_4_ultra_12k", 22.0, false, false))
        .expect("single");
    let multi = engine
        .triangulate(&sample_req("elegoo_saturn_4_ultra_12k", 22.0, true, false))
        .expect("multi");

    assert!(!single.peel_thermal.multi_plate_mode);
    assert!(multi.peel_thermal.multi_plate_mode);
    assert_eq!(multi.peel_thermal.bottom_layers, 7);
    assert_eq!(multi.peel_thermal.transition_layers, 5);
    assert!(multi.peel_thermal.wait_after_retract_s > single.peel_thermal.wait_after_retract_s);
    assert!(multi.peel_thermal.wait_before_lift_s > single.peel_thermal.wait_before_lift_s);
    assert!((single.supports.critical_overhang_angle_deg - 36.0).abs() < f64::EPSILON);
    assert!((multi.supports.critical_overhang_angle_deg - 33.0).abs() < f64::EPSILON);
    assert_eq!(multi.supports.anchor_density, "high");
}

#[test]
fn rejects_missing_ids_and_out_of_bounds_mesh() {
    let engine = load_engine();
    let err_printer = engine
        .triangulate(&sample_req("nonexistent_printer", 22.0, false, false))
        .expect_err("unknown printer");
    assert!(matches!(err_printer, EngineError::UnknownPrinter(_)));

    let mut tall_req = sample_req("elegoo_mars_5_ultra_9k", 22.0, false, false);
    tall_req.mesh.height_mm = 180.0; // Mars 5 Ultra max Z is 165 mm
    let err_tall = engine
        .triangulate(&tall_req)
        .expect_err("exceeds Mars 5 Ultra Z");
    assert!(matches!(err_tall, EngineError::Validation(_)));

    let mut neg_req = sample_req("elegoo_saturn_4_ultra_12k", 22.0, false, false);
    neg_req.mesh.volume_cm3 = -5.0;
    assert!(matches!(
        engine.triangulate(&neg_req).expect_err("negative volume"),
        EngineError::Validation(_)
    ));
}

#[test]
fn adaptive_k_macchina_updates_and_clamps() {
    let mut state = CalibrationState::new("elegoo_saturn_4_ultra_16k", "anycubic_water_wash_abs_like_3_0");
    let adj1 = apply_feedback(&mut state, PrintFeedback::SoftDetail);
    assert!((adj1.updated_k_macchina - 1.08).abs() < 1e-6);
    for _ in 0..10 {
        apply_feedback(&mut state, PrintFeedback::SoftDetail);
    }
    assert!((state.k_macchina - 1.50).abs() < 1e-6);
}
