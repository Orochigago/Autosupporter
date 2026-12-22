use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::mesh::Mesh;
use crate::core::models::TriangulationResult;

#[derive(Debug, Error)]
pub enum SatelliteError {
    #[error("ELEGOO SatelLite.exe not found (install ELEGOO SatelLite or set ELEGOO_SATELLITE_PATH)")]
    ExecutableNotFound,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to launch ELEGOO SatelLite: {0}")]
    LaunchFailed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SatelliteExportReport {
    pub stl_path: String,
    pub profile_path: String,
    pub triangle_count: usize,
    pub launched: bool,
    pub satellite_exe: Option<String>,
}

pub fn find_elegoo_satellite() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("ELEGOO_SATELLITE_PATH") {
        let p = PathBuf::from(env_path);
        if p.exists() {
            return Some(p);
        }
    }
    let candidates = [
        r"C:\Program Files\ELEGOO SatelLite\ELEGOO SatelLite.exe",
        r"C:\Program Files (x86)\ELEGOO SatelLite\ELEGOO SatelLite.exe",
    ];
    candidates.iter().map(PathBuf::from).find(|p| p.exists())
}

pub fn export_plate_for_satellite(
    merged_mesh: &Mesh,
    exports_dir: &Path,
    tri: &TriangulationResult,
    launch: bool,
) -> Result<SatelliteExportReport, SatelliteError> {
    fs::create_dir_all(exports_dir)?;
    let stl_path = exports_dir.join("autosupporter_satellite_plate.stl");
    let profile_path = exports_dir.join("autosupporter_satellite_profile.txt");

    fs::write(&stl_path, merged_mesh.to_binary_stl())?;

    let profile_txt = format!(
        "Autosupporter MSLA — Profilo per ELEGOO SatelLite\n\
Printer: {}\n\
Resin: {} ({:?})\n\
\n\
[Esposizione & Distacco Tilt Release]\n\
Normal exposure: {:.2} s\n\
Bottom layers: {} @ {:.1} s\n\
Transition layers: {}\n\
Lift speed: {:.0} mm/min (max film: {:.0} mm/min)\n\
Wait after retract: {:.1} s\n\
Wait before lift: {:.1} s\n\
\n\
[Supporti Antigravity già inclusi nella mesh STL]\n\
f_tilt={:.2}, f_eta={:.2}, f_mech={:.2}, f_mass={:.2}\n\
Body clearance: {:.2} mm | Critical angle: {:.0}°\n\
\n\
[Nota operativa]\n\
Non rigenerare i supporti in SatelLite: la mesh contiene già modello orientato, alberi parent-child, bracing sottile e skate raft 45°.\n",
        tri.printer_id,
        tri.resin_id,
        tri.resin_confidence_tier,
        tri.exposure.normal_exposure_s,
        tri.peel_thermal.bottom_layers,
        tri.peel_thermal.bottom_exposure_s,
        tri.peel_thermal.transition_layers,
        tri.peel_thermal.lift_speed_mm_min,
        tri.peel_thermal.film_max_lift_speed_mm_min,
        tri.peel_thermal.wait_after_retract_s,
        tri.peel_thermal.wait_before_lift_s,
        tri.supports.f_tilt,
        tri.supports.f_eta,
        tri.supports.f_mech,
        tri.supports.f_mass,
        tri.supports.body_clearance_mm,
        tri.supports.critical_overhang_angle_deg,
    );
    fs::write(&profile_path, profile_txt)?;

    let exe = find_elegoo_satellite();
    let mut launched = false;
    if launch {
        let exe_path = exe.as_ref().ok_or(SatelliteError::ExecutableNotFound)?;
        Command::new(exe_path)
            .arg(&stl_path)
            .spawn()
            .map_err(|e| SatelliteError::LaunchFailed(e.to_string()))?;
        launched = true;
    }

    Ok(SatelliteExportReport {
        stl_path: stl_path.display().to_string(),
        profile_path: profile_path.display().to_string(),
        triangle_count: merged_mesh.triangles.len(),
        launched,
        satellite_exe: exe.map(|p| p.display().to_string()),
    })
}
