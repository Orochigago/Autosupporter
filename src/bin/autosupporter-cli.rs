use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use autosupporter::core::calibration::{apply_feedback, CalibrationState, PrintFeedback};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use autosupporter::core::models::TriangulationRequest;
use autosupporter::core::satellite::find_elegoo_satellite;
use autosupporter::core::slicer::{find_uvtools, sidecar_status};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
struct FeedbackInput {
    printer_id: String,
    resin_id: String,
    feedback: PrintFeedback,
}

#[derive(Debug, Serialize)]
struct ListOutput {
    printers: Vec<autosupporter::core::models::PrinterSpec>,
    resins: Vec<autosupporter::core::models::ResinSpec>,
    calibrations: HashMap<String, f64>,
    uvtools_path: Option<String>,
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("AUTOSUPPORTER_DATA_DIR") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return pb;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside = dir.join("data");
            if beside.exists() {
                return beside;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data")
}

fn load_calibrations(path: &Path) -> HashMap<String, CalibrationState> {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(map) = serde_json::from_str(&raw) {
            return map;
        }
    }
    HashMap::new()
}

fn save_calibrations(path: &Path, map: &HashMap<String, CalibrationState>) -> Result<(), String> {
    let raw = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    fs::write(path, raw).map_err(|e| e.to_string())
}

fn read_stdin_all() -> Result<String, String> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("failed to read stdin: {e}"))?;
    Ok(buf)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("help");
    let data_dir = resolve_data_dir();
    let cal_path = data_dir.join("calibrations.json");

    let db = match DatabaseRegistry::load_from_dir(&data_dir) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("{{\"error\": \"{}\"}}", e.to_string().replace('"', "\\\""));
            std::process::exit(1);
        }
    };

    match cmd {
        "list" => {
            let cals = load_calibrations(&cal_path);
            let k_map = cals
                .into_iter()
                .map(|(k, v)| (k, v.k_macchina))
                .collect();
            let out = ListOutput {
                printers: db.printers,
                resins: db.resins,
                calibrations: k_map,
                uvtools_path: sidecar_status().uvtools_path,
            };
            println!("{}", serde_json::to_string(&out).unwrap());
        }
        "triangulate" => {
            let raw = match read_stdin_all() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{{\"error\": \"{e}\"}}");
                    std::process::exit(2);
                }
            };
            let mut req: TriangulationRequest = match serde_json::from_str(&raw) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("{{\"error\": \"invalid JSON input: {e}\"}}");
                    std::process::exit(2);
                }
            };
            // Apply persisted k_macchina if caller left default 1.0 and calibration exists.
            if (req.k_macchina - 1.0).abs() < f64::EPSILON {
                let cals = load_calibrations(&cal_path);
                let key = format!("{}:{}", req.printer_id, req.resin_id);
                if let Some(st) = cals.get(&key) {
                    req.k_macchina = st.k_macchina;
                }
            }
            let engine = TriangulationEngine::new(db);
            match engine.triangulate(&req) {
                Ok(res) => println!("{}", serde_json::to_string(&res).unwrap()),
                Err(e) => {
                    eprintln!("{{\"error\": \"{}\"}}", e.to_string().replace('"', "\\\""));
                    std::process::exit(3);
                }
            }
        }
        "feedback" => {
            let raw = match read_stdin_all() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{{\"error\": \"{e}\"}}");
                    std::process::exit(2);
                }
            };
            let input: FeedbackInput = match serde_json::from_str(&raw) {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("{{\"error\": \"invalid JSON input: {e}\"}}");
                    std::process::exit(2);
                }
            };
            if db.find_printer(&input.printer_id).is_none() || db.find_resin(&input.resin_id).is_none() {
                eprintln!("{{\"error\": \"unknown printer_id or resin_id\"}}");
                std::process::exit(3);
            }
            let mut cals = load_calibrations(&cal_path);
            let key = format!("{}:{}", input.printer_id, input.resin_id);
            let entry = cals
                .entry(key)
                .or_insert_with(|| CalibrationState::new(input.printer_id, input.resin_id));
            let adj = apply_feedback(entry, input.feedback);
            if let Err(e) = save_calibrations(&cal_path, &cals) {
                eprintln!("{{\"error\": \"{e}\"}}");
                std::process::exit(4);
            }
            println!("{}", serde_json::to_string(&adj).unwrap());
        }
        "convert" => {
            let (Some(input_sl1), Some(fmt), Some(output_path)) =
                (args.get(2), args.get(3), args.get(4))
            else {
                eprintln!("{{\"error\": \"usage: autosupporter-cli convert <input.sl1> <goo|ctb> <output>\"}}");
                std::process::exit(2);
            };
            let Some(uv) = find_uvtools() else {
                eprintln!("{{\"error\": \"UVtoolsCmd.exe not found\"}}");
                std::process::exit(4);
            };
            let status = std::process::Command::new(&uv)
                .args(["convert", input_sl1, fmt, output_path])
                .status();
            match status {
                Ok(s) if s.success() => {
                    println!("{{\"ok\": true, \"output\": \"{}\"}}", output_path.replace('\\', "\\\\"));
                }
                Ok(s) => {
                    eprintln!("{{\"error\": \"UVtoolsCmd exited with {s}\"}}");
                    std::process::exit(4);
                }
                Err(e) => {
                    eprintln!("{{\"error\": \"failed to invoke UVtoolsCmd: {e}\"}}");
                    std::process::exit(4);
                }
            }
        }
        "open-satellite" => {
            let Some(stl_path) = args.get(2) else {
                eprintln!("{{\"error\": \"usage: autosupporter-cli open-satellite <model.stl>\"}}");
                std::process::exit(2);
            };
            let Some(exe) = find_elegoo_satellite() else {
                eprintln!("{{\"error\": \"ELEGOO SatelLite.exe not found\"}}");
                std::process::exit(4);
            };
            match std::process::Command::new(&exe).arg(stl_path).spawn() {
                Ok(_) => println!("{{\"ok\": true, \"launched\": \"{}\"}}", stl_path.replace('\\', "\\\\")),
                Err(e) => {
                    eprintln!("{{\"error\": \"failed to launch ELEGOO SatelLite: {e}\"}}");
                    std::process::exit(4);
                }
            }
        }
        _ => {
            println!("Usage: autosupporter-cli <list|triangulate|feedback|convert|open-satellite>");
        }
    }
}
