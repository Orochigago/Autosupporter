use std::path::PathBuf;

use autosupporter::core::calibration::{apply_feedback, CalibrationState, PrintFeedback};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::{EngineError, TriangulationEngine};
use autosupporter::core::models::{
    ConfidenceTier, DiagnosticSeverity, ExposureSource, MeshMetrics, ResinCategory, ResinClass,
    ResinColor, ResinSpec, TriangulationRequest,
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
        color_override: None,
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
        brand: "AmeraLabs".to_string(),
        category: ResinCategory::HighRes8k,
        tags: vec!["high_res_8k".to_string()],
        color: ResinColor::Grey,
        color_hex: "#7d848d".to_string(),
        is_user_preset: false,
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
    assert!((single.supports.critical_overhang_angle_deg - 38.0).abs() < f64::EPSILON);
    assert!((multi.supports.critical_overhang_angle_deg - 35.0).abs() < f64::EPSILON);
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

#[test]
fn fragile_clear_8k_vs_elastic_black_abs_like_differentiate_physics() {
    let engine = load_engine();
    let mut req_8k_clear = sample_req("elegoo_saturn_4_ultra_16k", 22.0, false, false);
    req_8k_clear.resin_id = "phrozen_aqua_8k_grey".to_string();
    req_8k_clear.color_override = Some(ResinColor::Clear);
    let r_clear = engine.triangulate(&req_8k_clear).expect("8K clear");

    let mut req_abs_black = sample_req("elegoo_saturn_4_ultra_16k", 22.0, false, false);
    req_abs_black.resin_id = "anycubic_water_wash_abs_like_3_0".to_string();
    req_abs_black.color_override = Some(ResinColor::Black);
    let r_black = engine.triangulate(&req_abs_black).expect("ABS black");

    assert!(r_clear.exposure.normal_exposure_s < r_black.exposure.normal_exposure_s);
    assert!(r_clear.peel_thermal.bottom_exposure_s < r_black.peel_thermal.bottom_exposure_s);
    assert!(r_clear.supports.tip_penetration_mm < r_black.supports.tip_penetration_mm);
    assert!((r_clear.supports.neck_constriction_ratio - 0.55).abs() < 1e-6);
    assert!((r_black.supports.neck_constriction_ratio - 0.65).abs() < 1e-6);
}

#[test]
fn large_6k_fep_vertical_lift_vs_16k_tilt_release_enforce_pixel_floor_and_lift() {
    let engine = load_engine();
    let r_jup = engine
        .triangulate(&sample_req("elegoo_jupiter_se_6k", 22.0, false, false))
        .expect("Jupiter SE 6K");
    let r_s4u = engine
        .triangulate(&sample_req("elegoo_saturn_4_ultra_16k", 22.0, false, false))
        .expect("Saturn 4U 16K");

    assert!(
        r_jup.supports.min_pixel_tip_mm >= 0.19,
        "51 um pixel pitch must raise minimum tip floor, got {}",
        r_jup.supports.min_pixel_tip_mm
    );
    assert!(r_jup.peel_thermal.total_lift_distance_mm > r_s4u.peel_thermal.total_lift_distance_mm);
    assert!(r_jup.peel_thermal.bottom_exposure_s > r_s4u.peel_thermal.bottom_exposure_s);
    assert!(r_jup.supports.f_tilt > r_s4u.supports.f_tilt);
}

#[test]
fn elegoo_8k_abs_like_3_0_white_smoke_triangulates_within_vendor_window() {
    let engine = load_engine();
    let mut req = sample_req("elegoo_saturn_4_ultra_12k", 22.0, false, false);
    req.resin_id = "elegoo_8k_abs_like_3_0_white_smoke".to_string();
    req.k_macchina = 1.0;
    let res = engine.triangulate(&req).expect("Elegoo 8K ABS-Like 3.0 White Smoke");
    assert!(
        (2.1..=3.0).contains(&res.exposure.normal_exposure_s),
        "exposure {} s outside Elegoo Saturn 4U baseline",
        res.exposure.normal_exposure_s
    );
    assert_eq!(res.exposure.color_used, ResinColor::WhiteSmoke);
    assert!((res.exposure.k_pigment - 1.06).abs() < 1e-6);
    assert!((res.supports.neck_constriction_ratio - 0.55).abs() < 1e-6);
    assert!((res.supports.z_bleed_offset_mm - (-0.005)).abs() < 1e-6);
    assert!((res.supports.tip_tensile_strength_mpa - 45.6).abs() < 1e-6);
}
