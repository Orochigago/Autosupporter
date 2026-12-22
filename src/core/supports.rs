use serde::{Deserialize, Serialize};

use crate::core::mesh::{Mesh, Vec3};
use crate::core::models::SupportPreset;

pub const DEFAULT_RAFT_CLEARANCE_MM: f64 = 4.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupportPillar {
    pub x: f64,
    pub y: f64,
    pub z_top: f64,
    pub z_base: f64,
    pub tip_diameter_mm: f64,
    pub shaft_diameter_mm: f64,
    pub is_island: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaftGeometry {
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
    pub thickness_mm: f64,
    pub bevel_deg: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedSupports {
    pub z_lift_mm: f64,
    pub raft: RaftGeometry,
    pub pillars: Vec<SupportPillar>,
}

/// Generates vertical MVP support pillars (tip cone + shaft) and a raft footprint for an oriented mesh
/// lifted by `DEFAULT_RAFT_CLEARANCE_MM` above the build plate.
/// shortcut: vertical pillars only; full branching/braced organic trees are delegated to PrusaSlicer CLI during export.
pub fn generate_supports(
    oriented_at_floor: &Mesh,
    preset: &SupportPreset,
    z_lift_mm: f64,
) -> GeneratedSupports {
    let sampled = oriented_at_floor.decimated_for_search(25_000);
    let lifted = sampled.oriented(0.0, 0.0, z_lift_mm);
    let bounds = lifted.bounds();
    let nz_threshold = -preset.critical_overhang_angle_deg.to_radians().sin();
    let spacing = if preset.anchor_density == "high" {
        3.8
    } else {
        5.2
    };
    let shaft_diameter = (preset.tip_diameter_mm * 2.2).max(1.1);
    let raft_margin = 3.0;

    let mut candidates: Vec<(Vec3, bool)> = Vec::new();
    for t in &lifted.triangles {
        let n = t.normal();
        let c = t.centroid();
        let is_lowest_band = c.z <= bounds.min.z + 1.2;
        if n.z < nz_threshold || is_lowest_band {
            candidates.push((c, is_lowest_band));
        }
    }

    // Prioritize lowest points first so islands and base edges always receive anchors.
    candidates.sort_by(|a, b| a.0.z.partial_cmp(&b.0.z).unwrap_or(std::cmp::Ordering::Equal));

    let mut pillars: Vec<SupportPillar> = Vec::new();
    let min_dist_sq = spacing * spacing;

    for (pt, is_island) in candidates {
        if pillars.len() >= 180 {
            break;
        }
        let too_close = pillars.iter().any(|p| {
            let dx = p.x - pt.x;
            let dy = p.y - pt.y;
            let dz = (p.z_top - pt.z).abs();
            dx * dx + dy * dy < min_dist_sq && dz < 6.0
        });
        if !too_close {
            pillars.push(SupportPillar {
                x: round2(pt.x),
                y: round2(pt.y),
                z_top: round2(pt.z),
                z_base: round2(preset.raft_thickness_mm),
                tip_diameter_mm: preset.tip_diameter_mm,
                shaft_diameter_mm: round2(shaft_diameter),
                is_island,
            });
        }
    }

    // Guarantee at least 1 central anchor if the mesh has no detected overhang faces.
    if pillars.is_empty() {
        let cx = 0.5 * (bounds.min.x + bounds.max.x);
        let cy = 0.5 * (bounds.min.y + bounds.max.y);
        pillars.push(SupportPillar {
            x: round2(cx),
            y: round2(cy),
            z_top: round2(bounds.min.z),
            z_base: round2(preset.raft_thickness_mm),
            tip_diameter_mm: preset.tip_diameter_mm,
            shaft_diameter_mm: round2(shaft_diameter),
            is_island: true,
        });
    }

    let raft = RaftGeometry {
        min_x: round2(bounds.min.x - raft_margin),
        max_x: round2(bounds.max.x + raft_margin),
        min_y: round2(bounds.min.y - raft_margin),
        max_y: round2(bounds.max.y + raft_margin),
        thickness_mm: preset.raft_thickness_mm,
        bevel_deg: preset.raft_bevel_deg,
    };

    GeneratedSupports {
        z_lift_mm,
        raft,
        pillars,
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
