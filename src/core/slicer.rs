use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::models::{PrinterSpec, TriangulationResult};
use crate::core::satellite::find_elegoo_satellite;

#[derive(Debug, Error)]
pub enum SlicerError {
    #[error("PrusaSlicer CLI not found (install PrusaSlicer or set PRUSA_SLICER_PATH)")]
    PrusaSlicerMissing,
    #[error("sidecar execution failed: {0}")]
    ExecutionFailed(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarStatus {
    pub prusa_slicer_path: Option<String>,
    pub uvtools_path: Option<String>,
    pub elegoo_satellite_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceExportReport {
    pub prusa_command: String,
    pub output_sl1_path: String,
    pub output_final_path: Option<String>,
    pub target_format: String,
    pub uvtools_used: bool,
}

pub fn find_prusa_slicer() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("PRUSA_SLICER_PATH") {
        let p = PathBuf::from(env_path);
        if p.exists() {
            return Some(p);
        }
    }
    let candidates = [
        r"C:\Program Files\Prusa3D\PrusaSlicer\prusa-slicer-console.exe",
        r"C:\Program Files\Prusa3D\PrusaSlicer\prusa-slicer.exe",
        r"C:\Program Files (x86)\Prusa3D\PrusaSlicer\prusa-slicer-console.exe",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
}

pub fn find_uvtools() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("UVTOOLS_PATH") {
        let p = PathBuf::from(env_path);
        if p.exists() {
            return Some(p);
        }
    }
    let candidates = [r"C:\Program Files\UVtools\UVtoolsCmd.exe"];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
}

pub fn sidecar_status() -> SidecarStatus {
    SidecarStatus {
        prusa_slicer_path: find_prusa_slicer().map(|p| p.display().to_string()),
        uvtools_path: find_uvtools().map(|p| p.display().to_string()),
        elegoo_satellite_path: find_elegoo_satellite().map(|p| p.display().to_string()),
    }
}

/// Generates a minimal PrusaSlicer mSLA `.ini` config populated from our triangulated physics profile
/// and the active printer's physical build volume and LCD resolution.
pub fn write_prusa_ini(
    path: &Path,
    layer_height_mm: f64,
    tri: &TriangulationResult,
    printer: Option<&PrinterSpec>,
) -> Result<(), SlicerError> {
    let mut printer_block = String::new();
    if let Some(p) = printer {
        let bx = p.build_volume_mm.x;
        let by = p.build_volume_mm.y;
        let bz = p.build_volume_mm.z;
        let px_res = p.display_resolution.map(|r| r.x).unwrap_or(0);
        let py_res = p.display_resolution.map(|r| r.y).unwrap_or(0);
        printer_block = format!(
            "bed_shape = 0x0,{bx:.2}x0,{bx:.2}x{by:.2},0x{by:.2}\n\
max_print_height = {bz:.2}\n\
display_width = {bx:.2}\n\
display_height = {by:.2}\n\
display_pixels_x = {px_res}\n\
display_pixels_y = {py_res}\n"
        );
    }
    let ini = format!(
        "printer_technology = SLA\n\
{printer_block}\
layer_height = {layer_height_mm:.3}\n\
initial_layer_height = {layer_height_mm:.3}\n\
exposure_time = {:.2}\n\
initial_exposure_time = {:.2}\n\
faded_layers = {}\n\
supports_enable = 1\n\
support_head_front_diameter = {:.2}\n\
support_head_penetration = {:.2}\n\
support_base_height = {:.2}\n\
pad_enable = 1\n",
        tri.exposure.normal_exposure_s,
        tri.peel_thermal.bottom_exposure_s,
        tri.peel_thermal.transition_layers,
        tri.supports.tip_diameter_mm,
        tri.supports.tip_penetration_mm,
        tri.supports.raft_thickness_mm,
    );
    std::fs::write(path, ini)?;
    Ok(())
}

/// Invokes PrusaSlicer headless CLI to export `.sl1`, and optionally converts it with UVtoolsCmd
/// to Elegoo `.goo` or `.ctb`.
pub fn export_with_sidecars(
    stl_paths: &[PathBuf],
    output_dir: &Path,
    target_format: &str,
    layer_height_mm: f64,
    tri: &TriangulationResult,
    printer: Option<&PrinterSpec>,
) -> Result<SliceExportReport, SlicerError> {
    let prusa = find_prusa_slicer().ok_or(SlicerError::PrusaSlicerMissing)?;
    std::fs::create_dir_all(output_dir)?;

    let ini_path = output_dir.join("autosupporter_profile.ini");
    write_prusa_ini(&ini_path, layer_height_mm, tri, printer)?;

    let sl1_path = output_dir.join("plate_export.sl1");
    let mut cmd = Command::new(&prusa);
    cmd.arg("--export-sla")
        .arg("--load")
        .arg(&ini_path)
        .arg("--output")
        .arg(&sl1_path)
        .arg("--merge");
    for p in stl_paths {
        cmd.arg(p);
    }

    let prusa_cmd_str = format!("{cmd:?}");
    let out = cmd
        .output()
        .map_err(|e| SlicerError::ExecutionFailed(e.to_string()))?;
    if !out.status.success() {
        return Err(SlicerError::ExecutionFailed(format!(
            "PrusaSlicer exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )));
    }

    let mut uvtools_used = false;
    let mut output_final_path = None;
    let fmt = target_format.trim_start_matches('.').to_lowercase();
    if matches!(fmt.as_str(), "goo" | "ctb" | "prz") {
        if let Some(uv) = find_uvtools() {
            let converted = output_dir.join(format!("plate_export.{fmt}"));
            let uv_out = Command::new(&uv)
                .arg("convert")
                .arg(&sl1_path)
                .arg(&fmt)
                .arg(&converted)
                .output()
                .map_err(|e| SlicerError::ExecutionFailed(e.to_string()))?;
            if uv_out.status.success() && converted.exists() {
                uvtools_used = true;
                output_final_path = Some(converted.display().to_string());
            }
        }
    }

    Ok(SliceExportReport {
        prusa_command: prusa_cmd_str,
        output_sl1_path: sl1_path.display().to_string(),
        output_final_path,
        target_format: fmt,
        uvtools_used,
    })
}
