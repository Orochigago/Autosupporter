use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_autosupporter-cli")
}

fn temp_data_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("autosupporter_cli_test_{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    std::fs::copy(src.join("printers_db.json"), dir.join("printers_db.json")).unwrap();
    std::fs::copy(src.join("resins_db.json"), dir.join("resins_db.json")).unwrap();
    dir
}

#[test]
fn cli_list_returns_printers_and_resins() {
    let data = temp_data_dir("list");
    let out = Command::new(cli_bin())
        .arg("list")
        .env("AUTOSUPPORTER_DATA_DIR", &data)
        .output()
        .expect("run cli list");
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["printers"].as_array().unwrap().len(), 25);
    assert_eq!(json["resins"].as_array().unwrap().len(), 37);
}

#[test]
fn cli_triangulate_and_feedback_persist_k_macchina() {
    let data = temp_data_dir("tri_fb");

    let mut fb_child = Command::new(cli_bin())
        .arg("feedback")
        .env("AUTOSUPPORTER_DATA_DIR", &data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    fb_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(
            br#"{"printer_id":"elegoo_saturn_4_ultra_16k","resin_id":"anycubic_water_wash_abs_like_3_0","feedback":"soft_detail"}"#,
        )
        .unwrap();
    let fb_out = fb_child.wait_with_output().unwrap();
    assert!(fb_out.status.success());
    let fb_json: serde_json::Value = serde_json::from_slice(&fb_out.stdout).unwrap();
    assert!((fb_json["updated_k_macchina"].as_f64().unwrap() - 1.08).abs() < 1e-6);

    let mut tri_child = Command::new(cli_bin())
        .arg("triangulate")
        .env("AUTOSUPPORTER_DATA_DIR", &data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    tri_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(
            br#"{"printer_id":"elegoo_saturn_4_ultra_16k","resin_id":"anycubic_water_wash_abs_like_3_0","ambient_temp_c":22.0,"mesh":{"volume_cm3":30.0,"max_area_mm2":900.0,"height_mm":45.0,"is_multi_plate":false}}"#,
        )
        .unwrap();
    let tri_out = tri_child.wait_with_output().unwrap();
    assert!(tri_out.status.success());
    let tri_json: serde_json::Value = serde_json::from_slice(&tri_out.stdout).unwrap();
    assert!((tri_json["exposure"]["k_macchina"].as_f64().unwrap() - 1.08).abs() < 1e-6);
}
