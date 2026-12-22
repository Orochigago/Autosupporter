use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceTier {
    IsoVerified,
    VendorTds,
    Estimated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseFilm {
    Acf,
    PtfeHybrid,
    Pfa,
    Fep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeelMechanism {
    TiltRelease,
    VerticalLift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResinClass {
    AbsLike,
    Standard,
    Tough,
    Elastomer,
    HighDetail,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3Mm {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec2Um {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vec2Px {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterSpec {
    pub id: String,
    pub name: String,
    pub build_volume_mm: Vec3Mm,
    pub pixel_xy_um: Vec2Um,
    pub display_resolution: Option<Vec2Px>,
    pub wavelength_nm: u16,
    pub irradiance_mw_cm2: Option<f64>,
    pub irradiance_baseline_mw_cm2: f64,
    pub has_vat_heater: bool,
    pub vat_heater_target_c: Option<f64>,
    pub release_film: ReleaseFilm,
    pub peel_mechanism: PeelMechanism,
    pub auto_leveling: bool,
    pub network_protocol: String,
    pub confidence_tier: ConfidenceTier,
    pub estimated_fields: Vec<String>,
    pub hardware_todos: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResinSpec {
    pub id: String,
    pub name: String,
    pub confidence_tier: ConfidenceTier,
    pub resin_class: ResinClass,
    #[serde(default)]
    pub is_water_wash: bool,
    pub liquid_density_g_cm3: f64,
    pub solid_density_g_cm3: f64,
    pub viscosity_25c_mpa_s: f64,
    pub viscosity_range_mpa_s: Option<[f64; 2]>,
    pub shore_hardness: String,
    pub tensile_mpa: Option<f64>,
    pub elongation_pct: Option<f64>,
    pub hdt_045mpa_c: Option<f64>,
    pub shrinkage_pct_range: Option<[f64; 2]>,
    pub ec_mj_cm2: Option<f64>,
    pub dp_um: Option<f64>,
    pub pigment_factor_default: f64,
    pub estimated_fields: Vec<String>,
    pub hardware_todos: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshMetrics {
    pub volume_cm3: f64,
    pub max_area_mm2: f64,
    pub height_mm: f64,
    pub is_multi_plate: bool,
    #[serde(default)]
    pub has_enclosed_cavities: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriangulationRequest {
    pub printer_id: String,
    pub resin_id: String,
    pub ambient_temp_c: f64,
    pub mesh: MeshMetrics,
    #[serde(default = "default_layer_height_mm")]
    pub layer_height_mm: f64,
    #[serde(default = "default_k_macchina")]
    pub k_macchina: f64,
    pub pigment_factor: Option<f64>,
    #[serde(default)]
    pub vat_preheated: bool,
}

fn default_layer_height_mm() -> f64 {
    0.05
}

fn default_k_macchina() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExposureSource {
    JacobsDirect,
    ClassFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JacobsCurvePoint {
    pub layer_um: f64,
    pub exposure_s: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExposureProfile {
    pub normal_exposure_s: f64,
    pub irradiance_used_mw_cm2: f64,
    pub irradiance_is_estimated: bool,
    pub k_pigment: f64,
    pub k_macchina: f64,
    pub confidence_safety_margin: f64,
    pub source: ExposureSource,
    pub curve_points: Vec<JacobsCurvePoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeelThermalProfile {
    pub effective_temp_c: f64,
    pub effective_viscosity_mpa_s: f64,
    pub film_max_lift_speed_mm_min: f64,
    pub lift_speed_mm_min: f64,
    pub plate_occupancy_pct: f64,
    pub multi_plate_mode: bool,
    pub bottom_layers: u32,
    pub bottom_exposure_s: f64,
    pub transition_layers: u32,
    pub wait_after_retract_s: f64,
    pub wait_before_lift_s: f64,
    pub estimated_peel_force_n: f64,
    pub estimated_peel_force_kgf: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupportPreset {
    pub estimated_mass_g: f64,
    pub f_tilt: f64,
    pub f_eta: f64,
    pub f_mech: f64,
    pub f_mass: f64,
    pub tip_diameter_mm: f64,
    pub tip_penetration_mm: f64,
    pub shaft_diameter_mm: f64,
    pub bracing_diameter_mm: f64,
    pub bracing_trigger_height_mm: f64,
    pub body_clearance_mm: f64,
    pub cone_draft_angle_deg: f64,
    pub bracing_spacing_mm: f64,
    pub raft_thickness_mm: f64,
    pub raft_bevel_deg: f64,
    pub critical_overhang_angle_deg: f64,
    pub anchor_density: String,
    pub suction_cup_warning: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: DiagnosticSeverity,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriangulationResult {
    pub printer_id: String,
    pub resin_id: String,
    pub resin_confidence_tier: ConfidenceTier,
    pub exposure: ExposureProfile,
    pub peel_thermal: PeelThermalProfile,
    pub supports: SupportPreset,
    pub diagnostics: Vec<Diagnostic>,
    pub estimated_fields: Vec<String>,
    pub hardware_todos: Vec<String>,
}

#[derive(Debug, Error)]
pub enum ValidationError {
    #[error("validation failed for '{field}': {reason}")]
    InvalidField { field: String, reason: String },
}
