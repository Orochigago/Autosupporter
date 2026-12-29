use crate::core::models::{PrinterSpec, ResinSpec, TriangulationRequest, ValidationError};

fn err(field: &str, reason: impl Into<String>) -> ValidationError {
    ValidationError::InvalidField {
        field: field.to_string(),
        reason: reason.into(),
    }
}

fn check_finite_range(field: &str, val: f64, min: f64, max: f64) -> Result<(), ValidationError> {
    if !val.is_finite() || val < min || val > max {
        return Err(err(
            field,
            format!("value {val} out of plausible range [{min}, {max}]"),
        ));
    }
    Ok(())
}

pub fn validate_printer(p: &PrinterSpec) -> Result<(), ValidationError> {
    if p.id.trim().is_empty() {
        return Err(err("printer.id", "must not be empty"));
    }
    if p.name.trim().is_empty() {
        return Err(err("printer.name", "must not be empty"));
    }
    for (axis, v) in [
        ("build_volume_mm.x", p.build_volume_mm.x),
        ("build_volume_mm.y", p.build_volume_mm.y),
        ("build_volume_mm.z", p.build_volume_mm.z),
    ] {
        if !v.is_finite() || v <= 0.0 {
            return Err(err(axis, format!("must be > 0, got {v}")));
        }
    }
    check_finite_range("safe_margin_mm", p.safe_margin_mm, 0.0, 15.0)?;
    if p.build_volume_mm.x <= 2.0 * p.safe_margin_mm + 20.0 {
        return Err(err(
            "safe_margin_mm",
            format!(
                "build_volume_mm.x ({}) too small for safe_margin_mm ({})",
                p.build_volume_mm.x, p.safe_margin_mm
            ),
        ));
    }
    if p.build_volume_mm.y <= 2.0 * p.safe_margin_mm + 20.0 {
        return Err(err(
            "safe_margin_mm",
            format!(
                "build_volume_mm.y ({}) too small for safe_margin_mm ({})",
                p.build_volume_mm.y, p.safe_margin_mm
            ),
        ));
    }
    check_finite_range("pixel_xy_um.x", p.pixel_xy_um.x, 5.0, 200.0)?;
    check_finite_range("pixel_xy_um.y", p.pixel_xy_um.y, 5.0, 200.0)?;
    if let Some(res) = p.display_resolution {
        if res.x > 0 && res.y > 0 {
            let calc_px_x = (p.build_volume_mm.x * 1000.0) / (res.x as f64);
            let calc_px_y = (p.build_volume_mm.y * 1000.0) / (res.y as f64);
            let ratio_x = calc_px_x / p.pixel_xy_um.x;
            let ratio_y = calc_px_y / p.pixel_xy_um.y;
            if !(0.85..=1.15).contains(&ratio_x) {
                return Err(err(
                    "pixel_xy_um.x",
                    format!(
                        "pixel X {} µm deviates >15% from build_volume/resolution ({calc_px_x:.2} µm)",
                        p.pixel_xy_um.x
                    ),
                ));
            }
            if !(0.85..=1.15).contains(&ratio_y) {
                return Err(err(
                    "pixel_xy_um.y",
                    format!(
                        "pixel Y {} µm deviates >15% from build_volume/resolution ({calc_px_y:.2} µm)",
                        p.pixel_xy_um.y
                    ),
                ));
            }
        }
    }
    check_finite_range(
        "irradiance_baseline_mw_cm2",
        p.irradiance_baseline_mw_cm2,
        1.0,
        50.0,
    )?;
    if let Some(irr) = p.irradiance_mw_cm2 {
        check_finite_range("irradiance_mw_cm2", irr, 1.0, 50.0)?;
    }
    if let Some(target) = p.vat_heater_target_c {
        check_finite_range("vat_heater_target_c", target, 15.0, 45.0)?;
    }
    Ok(())
}

pub fn validate_resin(r: &ResinSpec) -> Result<(), ValidationError> {
    if r.id.trim().is_empty() {
        return Err(err("resin.id", "must not be empty"));
    }
    if r.name.trim().is_empty() {
        return Err(err("resin.name", "must not be empty"));
    }
    if let Some(dp) = r.dp_um {
        if !dp.is_finite() {
            return Err(err("dp_um", "must be finite"));
        }
        // Catch the exact TDS unit typo documented in the spec (e.g. 0.082 µm instead of 82 µm).
        if dp < 1.0 {
            return Err(err(
                "dp_um",
                format!(
                    "value {dp} µm is implausible: likely mm instead of µm (e.g. 0.082 mm = 82 µm)"
                ),
            ));
        }
        check_finite_range("dp_um", dp, 20.0, 500.0)?;
    }
    if let Some(ec) = r.ec_mj_cm2 {
        check_finite_range("ec_mj_cm2", ec, 0.5, 50.0)?;
    }
    check_finite_range("liquid_density_g_cm3", r.liquid_density_g_cm3, 0.8, 2.5)?;
    check_finite_range("solid_density_g_cm3", r.solid_density_g_cm3, 0.8, 2.5)?;
    if r.solid_density_g_cm3 < r.liquid_density_g_cm3 {
        return Err(err(
            "solid_density_g_cm3",
            format!(
                "solid density ({}) must be >= liquid density ({})",
                r.solid_density_g_cm3, r.liquid_density_g_cm3
            ),
        ));
    }
    check_finite_range("viscosity_25c_mpa_s", r.viscosity_25c_mpa_s, 10.0, 10000.0)?;
    check_finite_range("pigment_factor_default", r.pigment_factor_default, 0.5, 2.5)?;
    let hex = r.color_hex.trim();
    if !hex.is_empty()
        && !(hex.len() == 7
            && hex.starts_with('#')
            && hex[1..].bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(err(
            "color_hex",
            format!("expected #RRGGBB format, got '{hex}'"),
        ));
    }
    Ok(())
}

pub fn validate_request(
    req: &TriangulationRequest,
    printer: &PrinterSpec,
) -> Result<(), ValidationError> {
    check_finite_range("ambient_temp_c", req.ambient_temp_c, 5.0, 45.0)?;
    check_finite_range("layer_height_mm", req.layer_height_mm, 0.01, 0.20)?;
    check_finite_range("k_macchina", req.k_macchina, 0.5, 2.0)?;
    if let Some(kf) = req.pigment_factor {
        check_finite_range("pigment_factor", kf, 0.5, 2.5)?;
    }
    if !req.mesh.volume_cm3.is_finite() || req.mesh.volume_cm3 <= 0.0 {
        return Err(err("mesh.volume_cm3", "must be > 0"));
    }
    if !req.mesh.max_area_mm2.is_finite() || req.mesh.max_area_mm2 <= 0.0 {
        return Err(err("mesh.max_area_mm2", "must be > 0"));
    }
    if !req.mesh.height_mm.is_finite() || req.mesh.height_mm <= 0.0 {
        return Err(err("mesh.height_mm", "must be > 0"));
    }
    if req.mesh.height_mm > printer.build_volume_mm.z {
        return Err(err(
            "mesh.height_mm",
            format!(
                "model height {:.2} mm exceeds {} max Z {:.2} mm",
                req.mesh.height_mm, printer.name, printer.build_volume_mm.z
            ),
        ));
    }
    let plate_area = printer.build_volume_mm.x * printer.build_volume_mm.y;
    if req.mesh.max_area_mm2 > plate_area {
        return Err(err(
            "mesh.max_area_mm2",
            format!(
                "cross-section {:.2} mm² exceeds {} plate area {:.2} mm²",
                req.mesh.max_area_mm2, printer.name, plate_area
            ),
        ));
    }
    Ok(())
}
