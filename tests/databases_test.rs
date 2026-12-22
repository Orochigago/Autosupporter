use std::path::PathBuf;

use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::models::ConfidenceTier;
use autosupporter::core::validators::validate_resin;

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data")
}

#[test]
fn loads_initial_printers_and_resin_databases() {
    let db = DatabaseRegistry::load_from_dir(data_dir()).expect("databases should load");
    assert_eq!(db.printers.len(), 3);
    assert!(db.find_printer("elegoo_saturn_4_ultra_12k").is_some());
    let s4u16k = db
        .find_printer("elegoo_saturn_4_ultra_16k")
        .expect("16K printer present");
    assert!(s4u16k.has_vat_heater);
    let m5u = db
        .find_printer("elegoo_mars_5_ultra_9k")
        .expect("Mars 5 Ultra present");
    assert!((m5u.build_volume_mm.z - 165.0).abs() < f64::EPSILON);

    let resin = db
        .find_resin("anycubic_water_wash_abs_like_3_0")
        .expect("initial resin present");
    assert_eq!(resin.confidence_tier, ConfidenceTier::VendorTds);
    assert!(resin.is_water_wash);
    assert!((resin.viscosity_25c_mpa_s - 450.0).abs() < f64::EPSILON);
    assert!(resin.ec_mj_cm2.is_none());
    assert!(resin.dp_um.is_none());
}

#[test]
fn rejects_dp_unit_typo_in_mm_instead_of_um() {
    let db = DatabaseRegistry::load_from_dir(data_dir()).expect("databases should load");
    let mut bad = db.resins[0].clone();
    bad.dp_um = Some(0.082);
    let err = validate_resin(&bad).expect_err("0.082 um must be rejected as mm typo");
    let msg = err.to_string();
    assert!(
        msg.contains("mm instead of µm"),
        "unexpected error message: {msg}"
    );
}

#[test]
fn rejects_implausible_density_and_viscosity() {
    let db = DatabaseRegistry::load_from_dir(data_dir()).expect("databases should load");
    let mut bad_density = db.resins[0].clone();
    bad_density.solid_density_g_cm3 = 1.05;
    bad_density.liquid_density_g_cm3 = 1.20;
    assert!(validate_resin(&bad_density).is_err());

    let mut bad_visc = db.resins[0].clone();
    bad_visc.viscosity_25c_mpa_s = 25000.0;
    assert!(validate_resin(&bad_visc).is_err());
}
