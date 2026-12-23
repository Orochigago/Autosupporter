use std::f64::consts::PI;

use thiserror::Error;

use crate::core::db::DatabaseRegistry;
use crate::core::models::{
    ConfidenceTier, Diagnostic, DiagnosticSeverity, ExposureProfile, ExposureSource,
    JacobsCurvePoint, PeelMechanism, PeelThermalProfile, ReleaseFilm, ResinClass, SupportPreset,
    TriangulationRequest, TriangulationResult, ValidationError,
};
use crate::core::validators::validate_request;

// shortcut: MVP empirical constants not published in TDS; tagged as estimated in output.
const JACOBS_OVERCURE_ALPHA: f64 = 1.2;
const ARRHENIUS_EA_OVER_R_K: f64 = 3500.0;
const STEFAN_NOMINAL_GAP_M: f64 = 0.0005;
const TILT_RELEASE_PEEL_FACTOR: f64 = 0.45;
const GRAVITY_M_S2: f64 = 9.80665;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("unknown printer_id '{0}'")]
    UnknownPrinter(String),
    #[error("unknown resin_id '{0}'")]
    UnknownResin(String),
    #[error(transparent)]
    Validation(#[from] ValidationError),
}

pub struct TriangulationEngine {
    db: DatabaseRegistry,
}

impl TriangulationEngine {
    pub fn new(db: DatabaseRegistry) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &DatabaseRegistry {
        &self.db
    }

    pub fn triangulate(&self, req: &TriangulationRequest) -> Result<TriangulationResult, EngineError> {
        let printer = self
            .db
            .find_printer(&req.printer_id)
            .ok_or_else(|| EngineError::UnknownPrinter(req.printer_id.clone()))?;
        let resin = self
            .db
            .find_resin(&req.resin_id)
            .ok_or_else(|| EngineError::UnknownResin(req.resin_id.clone()))?;

        validate_request(req, printer)?;

        let mut diagnostics = Vec::new();
        let mut estimated_fields: Vec<String> = printer
            .estimated_fields
            .iter()
            .map(|f| format!("printer.{f}"))
            .chain(resin.estimated_fields.iter().map(|f| format!("resin.{f}")))
            .collect();
        let mut hardware_todos: Vec<String> = printer
            .hardware_todos
            .iter()
            .chain(resin.hardware_todos.iter())
            .cloned()
            .collect();

        // Phase 1: Optical exposure (Jacobs curve with resin-class fallback)
        let (i_eff, irradiance_is_estimated) = match printer.irradiance_mw_cm2 {
            Some(v) => (v, false),
            None => (printer.irradiance_baseline_mw_cm2, true),
        };
        let k_pigment = req.pigment_factor.unwrap_or(resin.pigment_factor_default);
        let safety_margin = match resin.confidence_tier {
            ConfidenceTier::IsoVerified => 1.00,
            ConfidenceTier::VendorTds => 1.05,
            ConfidenceTier::Estimated => 1.10,
        };

        let curve_layers_um = [20.0, 30.0, 50.0, 75.0, 100.0, 150.0];
        let (normal_exposure_s, source, curve_points) = match (resin.ec_mj_cm2, resin.dp_um) {
            (Some(ec), Some(dp)) => {
                estimated_fields.push("exposure.alpha_overcure".to_string());
                let calc = |layer_um: f64| {
                    (ec * (JACOBS_OVERCURE_ALPHA * layer_um / dp).exp() / i_eff)
                        * k_pigment
                        * req.k_macchina
                        * safety_margin
                };
                let pts = curve_layers_um
                    .iter()
                    .map(|&l| JacobsCurvePoint {
                        layer_um: l,
                        exposure_s: round2(calc(l)),
                    })
                    .collect();
                (
                    round2(calc(req.layer_height_mm * 1000.0)),
                    ExposureSource::JacobsDirect,
                    pts,
                )
            }
            _ => {
                let class_base_50um_s = match resin.resin_class {
                    ResinClass::AbsLike => 2.2,
                    ResinClass::Standard => 2.0,
                    ResinClass::Tough => 2.6,
                    ResinClass::Elastomer => 4.0,
                    ResinClass::HighDetail => 2.1,
                };
                estimated_fields.push("exposure.class_fallback_50um_s".to_string());
                let calc = |layer_um: f64| {
                    class_base_50um_s
                        * (layer_um / 50.0)
                        * (4.25 / i_eff)
                        * k_pigment
                        * req.k_macchina
                        * safety_margin
                };
                let pts = curve_layers_um
                    .iter()
                    .map(|&l| JacobsCurvePoint {
                        layer_um: l,
                        exposure_s: round2(calc(l)),
                    })
                    .collect();
                diagnostics.push(Diagnostic {
                    code: "JACOBS_CLASS_FALLBACK".to_string(),
                    severity: DiagnosticSeverity::Info,
                    message: "Ec/Dp missing in resin DB: using resin-class baseline scaled by layer height and confidence margin.".to_string(),
                });
                (
                    round2(calc(req.layer_height_mm * 1000.0)),
                    ExposureSource::ClassFallback,
                    pts,
                )
            }
        };

        // Phase 2: Thermal viscosity, film speed limits, Tilt Release & Stefan peel force
        let effective_temp_c = if printer.has_vat_heater && req.vat_preheated {
            req.ambient_temp_c
                .max(printer.vat_heater_target_c.unwrap_or(25.0))
        } else {
            if printer.has_vat_heater && !req.vat_preheated && req.ambient_temp_c < 20.0 {
                diagnostics.push(Diagnostic {
                    code: "PREHEAT_RECOMMENDED".to_string(),
                    severity: DiagnosticSeverity::Warning,
                    message: "Printer has an integrated vat heater: enable vat preheating below 20 °C to reduce resin viscosity.".to_string(),
                });
            }
            req.ambient_temp_c
        };

        let t_k = effective_temp_c + 273.15;
        let effective_viscosity_mpa_s = resin.viscosity_25c_mpa_s
            * (ARRHENIUS_EA_OVER_R_K * (1.0 / t_k - 1.0 / 298.15)).exp();
        estimated_fields.push("peel_thermal.arrhenius_ea_over_r".to_string());

        let film_max_lift_speed_mm_min = match printer.release_film {
            ReleaseFilm::Acf => 300.0,
            ReleaseFilm::PtfeHybrid => 180.0,
            ReleaseFilm::Pfa => 120.0,
            ReleaseFilm::Fep => 80.0,
        };

        let plate_area = printer.build_volume_mm.x * printer.build_volume_mm.y;
        let plate_occupancy_pct = (req.mesh.max_area_mm2 / plate_area) * 100.0;
        let multi_plate_mode = req.mesh.is_multi_plate || plate_occupancy_pct >= 35.0;

        let (
            bottom_layers,
            mut bottom_exposure_s,
            transition_layers,
            mut wait_after_retract_s,
            wait_before_lift_s,
        ): (u32, f64, u32, f64, f64) = match (printer.peel_mechanism, multi_plate_mode) {
            (PeelMechanism::TiltRelease, false) => (5, 31.0, 3, 2.5, 1.0),
            (PeelMechanism::TiltRelease, true) => (7, 37.5, 5, 5.0, 2.0),
            (PeelMechanism::VerticalLift, false) => (5, 32.0, 4, 3.0, 1.0),
            (PeelMechanism::VerticalLift, true) => (7, 38.0, 5, 5.5, 2.0),
        };

        // High-viscosity resin (e.g. Anycubic Water-Wash ABS-Like 3.0 @ 400-500 mPa·s) needs extra settle time.
        if resin.viscosity_25c_mpa_s >= 350.0 {
            wait_after_retract_s = if multi_plate_mode {
                wait_after_retract_s.max(5.5)
            } else {
                wait_after_retract_s.max(3.5)
            };
        }

        let mut lift_speed_mm_min = if multi_plate_mode {
            film_max_lift_speed_mm_min * 0.85
        } else {
            film_max_lift_speed_mm_min
        };

        if effective_temp_c < 15.0 {
            bottom_exposure_s *= 1.35;
            lift_speed_mm_min *= 0.65;
            wait_after_retract_s += 3.0;
            diagnostics.push(Diagnostic {
                code: "CRITICAL_LOW_TEMPERATURE".to_string(),
                severity: DiagnosticSeverity::Critical,
                message: format!(
                    "Effective resin temperature {effective_temp_c:.1} °C (< 15 °C): high viscosity risk; bottom exposure +35%, lift speed -35%, wait_after_retract +3.0 s."
                ),
            });
        } else if effective_temp_c < 20.0 {
            bottom_exposure_s *= 1.20;
            lift_speed_mm_min *= 0.75;
            wait_after_retract_s += 2.0;
            diagnostics.push(Diagnostic {
                code: "LOW_TEMPERATURE".to_string(),
                severity: DiagnosticSeverity::Warning,
                message: format!(
                    "Effective resin temperature {effective_temp_c:.1} °C (< 20 °C): bottom exposure +20%, lift speed -25%, wait_after_retract +2.0 s."
                ),
            });
        }

        let eta_pa_s = effective_viscosity_mpa_s * 1e-3;
        let r_m = (req.mesh.max_area_mm2 * 1e-6 / PI).sqrt();
        let dh_dt_m_s = (lift_speed_mm_min / 60.0) * 1e-3;
        let vertical_peel_n = (3.0 * PI * eta_pa_s * r_m.powi(4)
            / (2.0 * STEFAN_NOMINAL_GAP_M.powi(3)))
            * dh_dt_m_s;
        let tilt_factor = match printer.peel_mechanism {
            PeelMechanism::TiltRelease => {
                estimated_fields.push("peel_thermal.tilt_release_factor".to_string());
                TILT_RELEASE_PEEL_FACTOR
            }
            PeelMechanism::VerticalLift => 1.0,
        };
        estimated_fields.push("peel_thermal.stefan_nominal_gap_m".to_string());
        let estimated_peel_force_n = vertical_peel_n * tilt_factor;
        let estimated_peel_force_kgf = estimated_peel_force_n / GRAVITY_M_S2;

        if multi_plate_mode && !req.mesh.is_multi_plate {
            diagnostics.push(Diagnostic {
                code: "HIGH_PLATE_OCCUPANCY".to_string(),
                severity: DiagnosticSeverity::Info,
                message: format!(
                    "Cross-section occupies {plate_occupancy_pct:.1}% of plate (>= 35%): switched to multi-plate Tilt Release profile."
                ),
            });
        }

        // Phase 3: Deterministic 4-factor parametric support sizing (Antigravity Spec §5)
        let estimated_mass_g = req.mesh.volume_cm3 * resin.solid_density_g_cm3;
        let f_tilt = match (printer.peel_mechanism, multi_plate_mode) {
            (PeelMechanism::TiltRelease, false) => 0.85,
            (PeelMechanism::TiltRelease, true) => 0.95,
            (PeelMechanism::VerticalLift, _) => 1.00,
        };
        let f_eta = (resin.viscosity_25c_mpa_s / 200.0).max(0.5).powf(0.20);
        let elong_pct = resin.elongation_pct.unwrap_or(20.0);
        let f_mech = 1.0 + 0.005 * (elong_pct - 20.0).max(0.0);
        let f_mass: f64 = if estimated_mass_g < 15.0 {
            1.00
        } else if estimated_mass_g < 80.0 {
            1.15
        } else {
            1.35
        };

        let base_crit = if multi_plate_mode { 35.0 } else { 38.0 };
        let critical_overhang_angle_deg = if f_eta > 1.10 { base_crit - 2.0 } else { base_crit };
        let anchor_density = if multi_plate_mode { "high" } else { "standard" };

        let is_heavy_functional = estimated_mass_g >= 80.0;
        let (base_tip, tip_penetration_mm, base_shaft, bracing_spacing_mm) = if is_heavy_functional {
            (0.60, 0.30, 1.60, 10.0)
        } else {
            (0.30, 0.10, 1.00, 10.0)
        };

        let tip_scale = (f_tilt * f_eta * f_mass.sqrt()).clamp(0.85, 1.30);
        let tip_diameter_mm = round2(base_tip * tip_scale);
        let shaft_diameter_mm = round2(base_shaft * f_mech * f_mass.sqrt());
        let bracing_diameter_mm = round2((0.55 * shaft_diameter_mm).clamp(0.45, 1.10));
        let bracing_trigger_height_mm = round2(10.0 / f_mech);
        let body_clearance_mm = round2(
            (0.50 + 0.0005 * (resin.viscosity_25c_mpa_s - 200.0).max(0.0)).max(0.50),
        );

        let suction_cup_warning = req.mesh.has_enclosed_cavities
            || req.mesh.volume_cm3 >= 60.0
            || req.mesh.max_area_mm2 >= 2500.0;

        if suction_cup_warning {
            diagnostics.push(Diagnostic {
                code: "SUCTION_CUP_ADVISORY".to_string(),
                severity: DiagnosticSeverity::Warning,
                message: "High cross-section/volume or enclosed cavities detected: hollow part and add drainage holes toward -Z.".to_string(),
            });
        }
        if resin.is_water_wash {
            diagnostics.push(Diagnostic {
                code: "WATER_WASH_REMOVAL_PROTOCOL".to_string(),
                severity: DiagnosticSeverity::Info,
                message: "Rimozione supporti pre-UV in acqua calda 40–50 °C (20–60 s miniature, max 3 min), asciugatura completa, poi cura UV 3 min.".to_string(),
            });
        }

        hardware_todos.push(
            "TODO(hw): validate Stefan peel force and Tilt Release timings with physical print feedback"
                .to_string(),
        );

        Ok(TriangulationResult {
            printer_id: printer.id.clone(),
            resin_id: resin.id.clone(),
            resin_confidence_tier: resin.confidence_tier,
            exposure: ExposureProfile {
                normal_exposure_s,
                irradiance_used_mw_cm2: i_eff,
                irradiance_is_estimated,
                k_pigment,
                k_macchina: req.k_macchina,
                confidence_safety_margin: safety_margin,
                source,
                curve_points,
            },
            peel_thermal: PeelThermalProfile {
                effective_temp_c: round2(effective_temp_c),
                effective_viscosity_mpa_s: round2(effective_viscosity_mpa_s),
                film_max_lift_speed_mm_min,
                lift_speed_mm_min: round2(lift_speed_mm_min),
                plate_occupancy_pct: round2(plate_occupancy_pct),
                multi_plate_mode,
                bottom_layers,
                bottom_exposure_s: round2(bottom_exposure_s),
                transition_layers,
                wait_after_retract_s: round2(wait_after_retract_s),
                wait_before_lift_s: round2(wait_before_lift_s),
                estimated_peel_force_n: round2(estimated_peel_force_n),
                estimated_peel_force_kgf: round2(estimated_peel_force_kgf),
            },
            supports: SupportPreset {
                estimated_mass_g: round2(estimated_mass_g),
                f_tilt,
                f_eta: round2(f_eta),
                f_mech: round2(f_mech),
                f_mass,
                tip_diameter_mm,
                tip_penetration_mm,
                shaft_diameter_mm,
                bracing_diameter_mm,
                bracing_trigger_height_mm,
                body_clearance_mm,
                cone_draft_angle_deg: 60.0,
                bracing_spacing_mm,
                raft_thickness_mm: 0.5,
                raft_bevel_deg: 45.0,
                critical_overhang_angle_deg,
                anchor_density: anchor_density.to_string(),
                suction_cup_warning,
            },
            diagnostics,
            estimated_fields,
            hardware_todos,
        })
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
