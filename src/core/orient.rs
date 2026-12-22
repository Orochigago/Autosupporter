use serde::{Deserialize, Serialize};

use crate::core::mesh::{Mesh, MeshAnalysis, Vec3};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrientOptions {
    pub pixel_x_um: f64,
    pub pixel_y_um: f64,
    pub layer_height_mm: f64,
    pub critical_overhang_angle_deg: f64,
    pub allow_inversion: bool,
}

impl OrientOptions {
    pub fn with_angle(critical_overhang_angle_deg: f64) -> Self {
        Self {
            pixel_x_um: 14.0,
            pixel_y_um: 19.0,
            layer_height_mm: 0.05,
            critical_overhang_angle_deg,
            allow_inversion: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrientationResult {
    pub rx_deg: f64,
    pub ry_deg: f64,
    pub score: f64,
    pub optimal_theta_v_deg: f64,
    pub slender_component_detected: bool,
    pub analysis: MeshAnalysis,
    pub baseline_max_area_mm2: f64,
    pub baseline_overhang_area_mm2: f64,
}

/// Computes diagonal effective pixel pitch p_eff = sqrt((px^2 + py^2)/2) and optimal vertical angle
/// theta_V = 90° - atan(layer_um / p_eff) to minimize stair-stepping on anisotropic MSLA pixels.
pub fn compute_optimal_theta_v_deg(pixel_x_um: f64, pixel_y_um: f64, layer_height_mm: f64) -> f64 {
    let p_eff = ((pixel_x_um * pixel_x_um + pixel_y_um * pixel_y_um) * 0.5).sqrt().max(1.0);
    let layer_um = (layer_height_mm * 1000.0).max(5.0);
    let theta_h = (layer_um / p_eff).atan().to_degrees();
    (90.0 - theta_h).clamp(8.0, 45.0)
}

/// Detects whether the mesh (or any of its spatial octants) contains a slender beam/weapon
/// (aspect ratio > 5:1) and returns its dominant unit direction vector in local space.
fn detect_slender_axis(mesh: &Mesh) -> Option<Vec3> {
    let b = mesh.bounds();
    let mut dims = [
        (b.size_mm.x, Vec3::new(1.0, 0.0, 0.0)),
        (b.size_mm.y, Vec3::new(0.0, 1.0, 0.0)),
        (b.size_mm.z, Vec3::new(0.0, 0.0, 1.0)),
    ];
    dims.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    if dims[1].0 > 0.1 && (dims[0].0 / dims[1].0) > 5.0 {
        return Some(dims[0].1);
    }

    // Check high-aspect-ratio protruding sub-regions (e.g. sword/spear on a miniature).
    let cx = 0.5 * (b.min.x + b.max.x);
    let cy = 0.5 * (b.min.y + b.max.y);
    let mut right_span = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
    let mut left_span = right_span;
    for t in &mesh.triangles {
        let c = t.centroid();
        let target = if c.x >= cx { &mut right_span } else { &mut left_span };
        target[0] = target[0].min(c.x);
        target[1] = target[1].max(c.x);
        target[2] = target[2].min(c.y);
        target[3] = target[3].max(c.y);
        target[4] = target[4].min(c.z);
        target[5] = target[5].max(c.z);
    }
    for span in [right_span, left_span] {
        let dx = (span[1] - span[0]).max(0.1);
        let dy = (span[3] - span[2]).max(0.1);
        let dz = (span[5] - span[4]).max(0.1);
        let mut s = [(dx, Vec3::new(1.0, 0.0, 0.0)), (dy, Vec3::new(0.0, 1.0, 0.0)), (dz, Vec3::new(0.0, 0.0, 1.0))];
        s.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        if s[0].0 / s[1].0 > 5.0 && (cy.is_finite()) {
            return Some(s[0].1);
        }
    }
    None
}

pub fn find_best_orientation(mesh: &Mesh, critical_overhang_angle_deg: f64) -> OrientationResult {
    find_best_orientation_semantic(mesh, &OrientOptions::with_angle(critical_overhang_angle_deg))
}

/// Semantic MSLA orientator (Antigravity Bibbia Tecnica §1):
/// - Restricts search to upper hemisphere (dot(rotated_up, +Z) >= cos(50°)) unless allow_inversion=true.
/// - Includes printer-specific arctan(L / p_eff) tilt candidates.
/// - Penalizes horizontal slender weapons/beams, front high-saliency faces pointing to -Z, and large Stefan peel areas.
pub fn find_best_orientation_semantic(mesh: &Mesh, opts: &OrientOptions) -> OrientationResult {
    let search_mesh = mesh.decimated_for_search(8_000);
    let base_mesh = search_mesh.oriented(0.0, 0.0, 0.0);
    let base = base_mesh.analyze(opts.critical_overhang_angle_deg);

    let theta_v = (compute_optimal_theta_v_deg(opts.pixel_x_um, opts.pixel_y_um, opts.layer_height_mm) * 100.0).round() / 100.0;
    let slender_axis = detect_slender_axis(&search_mesh);

    // Upper-hemisphere candidates: backward/side tilts + exact arctan angles (never upside-down!).
    let mut candidates: Vec<(f64, f64)> = vec![
        (0.0, 0.0),
        (theta_v, 0.0),
        (15.0, 0.0),
        (25.0, 0.0),
        (35.0, 0.0),
        (42.0, 0.0),
        (-15.0, 0.0),
        (-theta_v, 0.0),
        (-25.0, 0.0),
        (-35.0, 0.0),
        (-theta_v, 10.0),
        (-theta_v, -10.0),
        (0.0, 15.0),
        (0.0, -15.0),
        (0.0, theta_v),
        (0.0, -theta_v),
        (0.0, 35.0),
        (0.0, -35.0),
        (theta_v, 15.0),
        (theta_v, -15.0),
        (25.0, 25.0),
        (25.0, -25.0),
        (35.0, 25.0),
        (35.0, -25.0),
    ];
    if opts.allow_inversion {
        candidates.push((180.0, 0.0));
    }

    let cos_50 = 50.0_f64.to_radians().cos();
    let max_area_ref = base.max_area_mm2.max(1.0);
    let overhang_ref = base.overhang_area_mm2.max(1.0);
    let height_ref = base.height_mm.max(1.0);

    let mut best = (0.0, 0.0, f64::INFINITY, base.clone());

    for &(rx, ry) in &candidates {
        let up_rotated = Vec3::new(0.0, 0.0, 1.0).rotate_xyz(rx.to_radians(), ry.to_radians(), 0.0);
        if !opts.allow_inversion && up_rotated.z < cos_50 {
            continue;
        }

        let candidate_mesh = search_mesh.oriented(rx, ry, 0.0);
        let analysis = candidate_mesh.analyze(opts.critical_overhang_angle_deg);

        // Front-saliency penalty: avoid burying front-facing (-Y) detail under downward (-Z) supports.
        let front_facing_down = candidate_mesh
            .triangles
            .iter()
            .filter(|t| {
                let n = t.normal();
                n.z < -0.35 && t.centroid().y < 0.0
            })
            .map(|t| t.area())
            .sum::<f64>();
        let saliency_term = (front_facing_down / overhang_ref).min(2.0);

        // Slender component penalty: forbid near-horizontal orientation of swords/spears/rods.
        let slender_term = if let Some(axis) = slender_axis {
            let rot_axis = axis.rotate_xyz(rx.to_radians(), ry.to_radians(), 0.0).normalize();
            let horiz = 1.0 - rot_axis.z.abs(); // 1.0 if horizontal, 0.0 if vertical
            horiz * 0.85
        } else {
            0.0
        };

        // Arctan pixel alignment bonus when tilt angle matches theta_v within 4°.
        let tilt_deg = up_rotated.z.clamp(-1.0, 1.0).acos().to_degrees();
        let arctan_penalty = ((tilt_deg - theta_v).abs() / 45.0) * 0.12;

        // Progressive base penalty: prefer smaller footprint near bottom (Stefan r^4).
        let footprint_term = (analysis.footprint_area_mm2 / max_area_ref.max(analysis.footprint_area_mm2)).min(1.5);

        let score = 0.36 * (analysis.max_area_mm2 / max_area_ref)
            + 0.26 * (analysis.overhang_area_mm2 / overhang_ref)
            + 0.18 * saliency_term
            + 0.10 * footprint_term
            + 0.07 * (analysis.height_mm / height_ref)
            + slender_term
            + arctan_penalty;

        if score < best.2 {
            best = (rx, ry, score, analysis);
        }
    }

    OrientationResult {
        rx_deg: best.0,
        ry_deg: best.1,
        score: (best.2 * 1000.0).round() / 1000.0,
        optimal_theta_v_deg: theta_v,
        slender_component_detected: slender_axis.is_some(),
        analysis: best.3,
        baseline_max_area_mm2: base.max_area_mm2,
        baseline_overhang_area_mm2: base.overhang_area_mm2,
    }
}
