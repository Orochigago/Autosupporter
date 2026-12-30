use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::mesh::{Mesh, MeshError};
use crate::core::models::TriangulationResult;
use crate::core::plate::PlateStore;
use crate::core::support_mesh::build_supported_model_mesh;

#[derive(Debug, Error)]
pub enum SatelliteError {
    #[error("ELEGOO SatelLite.exe not found (install ELEGOO SatelLite or set ELEGOO_SATELLITE_PATH)")]
    ExecutableNotFound,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Mesh error: {0}")]
    Mesh(#[from] MeshError),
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
Colore attivo: {:?} (k_pigment={:.2}, z_bleed_offset={:+.3} mm)\n\
\n\
[Esposizione & Cinetica]\n\
Normal exposure: {:.2} s (k_temp={:.2}, film_scatter={:.2})\n\
Bottom layers: {} @ {:.1} s (burn-in {:.2} mm)\n\
Transition layers: {}\n\
Anti-Aliasing consigliato: AA {} / Grey {}%\n\
\n\
[Distacco Bifase & Tempi]\n\
Stage 1 lift: {:.2} mm @ {:.0} mm/min (max film: {:.0} mm/min)\n\
Stage 2 lift: {:.2} mm @ {:.0} mm/min (totale: {:.2} mm)\n\
Retract speed: {:.0} mm/min\n\
Wait after retract: {:.1} s | Wait before lift: {:.1} s\n\
\n\
[Supporti Fisico-Meccanici già inclusi nella mesh STL]\n\
f_peel={:.2}, f_eta={:.2}, f_mech={:.2}, f_mass={:.2}\n\
tip_scale={:.2} | min_pixel_tip={:.2} mm | shaft_scale={:.2}\n\
Strozzatura breakaway neck: {:.2}×\n\
Body clearance: {:.2} mm | Critical angle: {:.0}°\n\
\n\
[Protocollo Rimozione]\n\
{}\n\
\n\
[Nota operativa]\n\
Non rigenerare i supporti in SatelLite: la mesh contiene già modello orientato, alberi parent-child, bracing sottile e lattice raft {:.1} mm.\n",
        tri.printer_id,
        tri.resin_id,
        tri.resin_confidence_tier,
        tri.exposure.color_used,
        tri.exposure.k_pigment,
        tri.supports.z_bleed_offset_mm,
        tri.exposure.normal_exposure_s,
        tri.exposure.temp_kinetic_factor,
        tri.exposure.film_scatter_factor,
        tri.peel_thermal.bottom_layers,
        tri.peel_thermal.bottom_exposure_s,
        tri.peel_thermal.burn_in_thickness_mm,
        tri.peel_thermal.transition_layers,
        tri.exposure.recommended_aa_level,
        tri.exposure.recommended_aa_grey_pct,
        tri.peel_thermal.lift_distance_stage1_mm,
        tri.peel_thermal.lift_speed_mm_min,
        tri.peel_thermal.film_max_lift_speed_mm_min,
        tri.peel_thermal.lift_distance_stage2_mm,
        tri.peel_thermal.lift_speed_stage2_mm_min,
        tri.peel_thermal.total_lift_distance_mm,
        tri.peel_thermal.retract_speed_mm_min,
        tri.peel_thermal.wait_after_retract_s,
        tri.peel_thermal.wait_before_lift_s,
        tri.supports.f_tilt,
        tri.supports.f_eta,
        tri.supports.f_mech,
        tri.supports.f_mass,
        tri.supports.tip_scale,
        tri.supports.min_pixel_tip_mm,
        tri.supports.shaft_scale,
        tri.supports.neck_constriction_ratio,
        tri.supports.body_clearance_mm,
        tri.supports.critical_overhang_angle_deg,
        tri.supports.removal_protocol,
        tri.supports.raft_thickness_mm,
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

/// Exports each model as a separate STL (model + supports + raft) into a folder.
/// Used when raft_mode is Individual (no shared raft).
///
/// SatelLite cannot import ZIP archives (the plate comes up empty), so the STLs are
/// written as plain files to `exports_dir/autosupporter_satellite_models/` and the
/// report returns the folder path in `stl_path`. When launching, the first STL file
/// path is passed to SatelLite so the plate opens with at least one model.
pub fn export_plate_for_satellite_models(
    plate_store: &PlateStore,
    exports_dir: &Path,
    tri: &TriangulationResult,
    launch: bool,
) -> Result<SatelliteExportReport, SatelliteError> {
    let models_dir = exports_dir.join("autosupporter_satellite_models");
    fs::create_dir_all(&models_dir)?;
    let profile_path = models_dir.join("autosupporter_satellite_profile.txt");

    // Write profile (same as single STL export)
    let profile_txt = format!(
        "Autosupporter MSLA — Profilo per ELEGOO SatelLite (modelli separati)\n\
        Printer: {}\n\
        Resin: {} ({:?})\n\
        Colore attivo: {:?} (k_pigment={:.2}, z_bleed_offset={:+.3} mm)\n\
        \n\
        [Esposizione & Cinetica]\n\
        Normal exposure: {:.2} s (k_temp={:.2}, film_scatter={:.2})\n\
        Bottom layers: {} @ {:.1} s (burn-in {:.2} mm)\n\
        Transition layers: {}\n\
        Anti-Aliasing consigliato: AA {} / Grey {}%\n\
        \n\
        [Distacco Bifase & Tempi]\n\
        Stage 1 lift: {:.2} mm @ {:.0} mm/min (max film: {:.0} mm/min)\n\
        Stage 2 lift: {:.2} mm @ {:.0} mm/min (totale: {:.2} mm)\n\
        Retract speed: {:.0} mm/min\n\
        Wait after retract: {:.1} s | Wait before lift: {:.1} s\n\
        \n\
        [Supporti Fisico-Meccanici già inclusi in ogni STL]\n\
        f_peel={:.2}, f_eta={:.2}, f_mech={:.2}, f_mass={:.2}\n\
        tip_scale={:.2} | min_pixel_tip={:.2} mm | shaft_scale={:.2}\n\
        Strozzatura breakaway neck: {:.2}×\n\
        Body clearance: {:.2} mm | Critical angle: {:.0}°\n\
        \n\
        [Protocollo Rimozione]\n\
        {}\n\
        \n\
        [Nota operativa]\n\
        Ogni STL contiene modello orientato + supporti + zattera individuale.\n\
        Importa ogni file model_*.stl della cartella in SatelLite: i modelli saranno separati e spostabili.\n",
        tri.printer_id,
        tri.resin_id,
        tri.resin_confidence_tier,
        tri.exposure.color_used,
        tri.exposure.k_pigment,
        tri.supports.z_bleed_offset_mm,
        tri.exposure.normal_exposure_s,
        tri.exposure.temp_kinetic_factor,
        tri.exposure.film_scatter_factor,
        tri.peel_thermal.bottom_layers,
        tri.peel_thermal.bottom_exposure_s,
        tri.peel_thermal.burn_in_thickness_mm,
        tri.peel_thermal.transition_layers,
        tri.exposure.recommended_aa_level,
        tri.exposure.recommended_aa_grey_pct,
        tri.peel_thermal.lift_distance_stage1_mm,
        tri.peel_thermal.lift_speed_mm_min,
        tri.peel_thermal.film_max_lift_speed_mm_min,
        tri.peel_thermal.lift_distance_stage2_mm,
        tri.peel_thermal.lift_speed_stage2_mm_min,
        tri.peel_thermal.total_lift_distance_mm,
        tri.peel_thermal.retract_speed_mm_min,
        tri.peel_thermal.wait_after_retract_s,
        tri.peel_thermal.wait_before_lift_s,
        tri.supports.f_tilt,
        tri.supports.f_eta,
        tri.supports.f_mech,
        tri.supports.f_mass,
        tri.supports.tip_scale,
        tri.supports.min_pixel_tip_mm,
        tri.supports.shaft_scale,
        tri.supports.neck_constriction_ratio,
        tri.supports.body_clearance_mm,
        tri.supports.critical_overhang_angle_deg,
        tri.supports.removal_protocol,
    );
    fs::write(&profile_path, &profile_txt)?;

    // Write one STL per model (model + supports + raft baked in) into the folder
    let mut first_stl: Option<PathBuf> = None;
    let mut total_triangles: usize = 0;
    for m in &plate_store.state.models {
        let src_path = plate_store.uploads_dir.join(&m.stl_filename);
        let bytes = fs::read(&src_path)?;
        let lifted_mesh = Mesh::from_stl_bytes(&bytes)?;
        let combined = if let Some(sup) = &m.supports {
            build_supported_model_mesh(&lifted_mesh, sup)
        } else {
            lifted_mesh
        };
        total_triangles += combined.triangles.len();
        let safe_name: String = m
            .name
            .chars()
            .map(|c| match c {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                other => other,
            })
            .collect();
        let out_path = models_dir.join(format!("model_{safe_name}.stl"));
        fs::write(&out_path, combined.to_binary_stl())?;
        if first_stl.is_none() {
            first_stl = Some(out_path);
        }
    }

    let exe = find_elegoo_satellite();
    let mut launched = false;
    if launch {
        let exe_path = exe.as_ref().ok_or(SatelliteError::ExecutableNotFound)?;
        // SatelLite accepts STL file paths (not folders): open with the first model.
        let mut cmd = Command::new(exe_path);
        if let Some(first) = &first_stl {
            cmd.arg(first);
        }
        cmd.spawn()
            .map_err(|e| SatelliteError::LaunchFailed(e.to_string()))?;
        launched = true;
    }

    Ok(SatelliteExportReport {
        stl_path: models_dir.display().to_string(),
        profile_path: profile_path.display().to_string(),
        triangle_count: total_triangles,
        launched,
        satellite_exe: exe.map(|p| p.display().to_string()),
    })
}
