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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResinCategory {
    #[default]
    Standard,
    AbsLike,
    #[serde(rename = "high_res_8k")]
    HighRes8k,
    WaterWashable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResinColor {
    #[default]
    Grey,
    NavyGrey,
    Black,
    White,
    WhiteSmoke,
    Beige,
    Clear,
    TranslucentGreen,
    AquaBlue,
    Red,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorOpticalProfile {
    pub hex: &'static str,
    pub k_pigment: f64,
    pub dp_color_scale: f64,
    pub bottom_color_factor: f64,
    pub z_bleed_offset_mm: f64,
}

impl ResinColor {
    pub fn optical_profile(self) -> ColorOpticalProfile {
        match self {
            ResinColor::Grey => ColorOpticalProfile {
                hex: "#7d848d",
                k_pigment: 1.00,
                dp_color_scale: 1.00,
                bottom_color_factor: 1.00,
                z_bleed_offset_mm: 0.000,
            },
            ResinColor::NavyGrey => ColorOpticalProfile {
                hex: "#485366",
                k_pigment: 1.18,
                dp_color_scale: 0.82,
                bottom_color_factor: 1.10,
                z_bleed_offset_mm: 0.000,
            },
            ResinColor::Black => ColorOpticalProfile {
                hex: "#1e2024",
                k_pigment: 1.55,
                dp_color_scale: 0.65,
                bottom_color_factor: 1.32,
                z_bleed_offset_mm: 0.020,
            },
            ResinColor::White => ColorOpticalProfile {
                hex: "#ebeef2",
                k_pigment: 1.12,
                dp_color_scale: 0.96,
                bottom_color_factor: 1.08,
                z_bleed_offset_mm: -0.010,
            },
            ResinColor::WhiteSmoke => ColorOpticalProfile {
                hex: "#dcdedf",
                k_pigment: 1.06,
                dp_color_scale: 0.97,
                bottom_color_factor: 1.04,
                z_bleed_offset_mm: -0.005,
            },
            ResinColor::Beige => ColorOpticalProfile {
                hex: "#dfc09f",
                k_pigment: 1.04,
                dp_color_scale: 0.95,
                bottom_color_factor: 1.03,
                z_bleed_offset_mm: 0.000,
            },
            ResinColor::Clear => ColorOpticalProfile {
                hex: "#cbe7ff",
                k_pigment: 0.88,
                dp_color_scale: 1.45,
                bottom_color_factor: 0.88,
                z_bleed_offset_mm: -0.025,
            },
            ResinColor::TranslucentGreen => ColorOpticalProfile {
                hex: "#2cb696",
                k_pigment: 0.95,
                dp_color_scale: 1.22,
                bottom_color_factor: 0.94,
                z_bleed_offset_mm: -0.015,
            },
            ResinColor::AquaBlue => ColorOpticalProfile {
                hex: "#3898ec",
                k_pigment: 0.96,
                dp_color_scale: 1.18,
                bottom_color_factor: 0.95,
                z_bleed_offset_mm: -0.012,
            },
            ResinColor::Red => ColorOpticalProfile {
                hex: "#b8443a",
                k_pigment: 1.28,
                dp_color_scale: 0.78,
                bottom_color_factor: 1.15,
                z_bleed_offset_mm: 0.010,
            },
        }
    }
}

fn default_safe_margin_mm() -> f64 {
    2.0
}

fn default_native_format() -> String {
    "goo".to_string()
}

fn default_color_hex() -> String {
    "#7d848d".to_string()
}

fn default_unit_scale() -> f64 {
    1.0
}

fn default_min_pixel_tip_mm() -> f64 {
    0.16
}

fn default_neck_constriction_ratio() -> f64 {
    0.65
}

fn default_overhang_spacing_mm() -> f64 {
    3.0
}

fn default_tip_tensile_mpa() -> f64 {
    40.0
}

fn default_removal_protocol() -> String {
    "Rimozione pre-UV delicata dal collo esterno prima della cura UV.".to_string()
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
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub resolution_class: String,
    #[serde(default = "default_safe_margin_mm")]
    pub safe_margin_mm: f64,
    #[serde(default = "default_native_format")]
    pub native_format: String,
    #[serde(default)]
    pub is_user_preset: bool,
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
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub category: ResinCategory,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub color: ResinColor,
    #[serde(default = "default_color_hex")]
    pub color_hex: String,
    #[serde(default)]
    pub is_user_preset: bool,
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
    pub color_override: Option<ResinColor>,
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
    #[serde(default = "default_unit_scale")]
    pub temp_kinetic_factor: f64,
    #[serde(default = "default_unit_scale")]
    pub film_scatter_factor: f64,
    #[serde(default)]
    pub color_used: ResinColor,
    #[serde(default)]
    pub recommended_aa_level: u8,
    #[serde(default)]
    pub recommended_aa_grey_pct: u8,
    pub source: ExposureSource,
    pub curve_points: Vec<JacobsCurvePoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeelThermalProfile {
    pub effective_temp_c: f64,
    pub effective_viscosity_mpa_s: f64,
    pub film_max_lift_speed_mm_min: f64,
    pub lift_speed_mm_min: f64,
    #[serde(default)]
    pub lift_speed_stage2_mm_min: f64,
    #[serde(default)]
    pub retract_speed_mm_min: f64,
    #[serde(default)]
    pub lift_distance_stage1_mm: f64,
    #[serde(default)]
    pub lift_distance_stage2_mm: f64,
    #[serde(default)]
    pub total_lift_distance_mm: f64,
    #[serde(default)]
    pub burn_in_thickness_mm: f64,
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
    #[serde(default = "default_min_pixel_tip_mm")]
    pub min_pixel_tip_mm: f64,
    #[serde(default = "default_unit_scale")]
    pub tip_scale: f64,
    #[serde(default = "default_unit_scale")]
    pub penetration_scale: f64,
    #[serde(default)]
    pub z_bleed_offset_mm: f64,
    #[serde(default = "default_unit_scale")]
    pub shaft_scale: f64,
    #[serde(default = "default_neck_constriction_ratio")]
    pub neck_constriction_ratio: f64,
    #[serde(default = "default_overhang_spacing_mm")]
    pub overhang_spacing_mm: f64,
    #[serde(default = "default_unit_scale")]
    pub load_voxel_scale: f64,
    #[serde(default = "default_tip_tensile_mpa")]
    pub tip_tensile_strength_mpa: f64,
    #[serde(default = "default_removal_protocol")]
    pub removal_protocol: String,
}

impl Default for SupportPreset {
    fn default() -> Self {
        Self {
            estimated_mass_g: 20.0,
            f_tilt: 0.98,
            f_eta: 1.0,
            f_mech: 1.0,
            f_mass: 1.0,
            tip_diameter_mm: 0.30,
            tip_penetration_mm: 0.10,
            shaft_diameter_mm: 1.00,
            bracing_diameter_mm: 0.55,
            bracing_trigger_height_mm: 9.1,
            body_clearance_mm: 0.65,
            cone_draft_angle_deg: 60.0,
            bracing_spacing_mm: 10.0,
            raft_thickness_mm: 0.50,
            raft_bevel_deg: 45.0,
            critical_overhang_angle_deg: 36.0,
            anchor_density: "standard".to_string(),
            suction_cup_warning: false,
            min_pixel_tip_mm: default_min_pixel_tip_mm(),
            tip_scale: 1.0,
            penetration_scale: 1.0,
            z_bleed_offset_mm: 0.0,
            shaft_scale: 1.0,
            neck_constriction_ratio: default_neck_constriction_ratio(),
            overhang_spacing_mm: default_overhang_spacing_mm(),
            load_voxel_scale: 1.0,
            tip_tensile_strength_mpa: default_tip_tensile_mpa(),
            removal_protocol: default_removal_protocol(),
        }
    }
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
