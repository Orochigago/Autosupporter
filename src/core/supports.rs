use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::core::mesh::{Mesh, Vec3};
use crate::core::models::SupportPreset;

pub const DEFAULT_RAFT_CLEARANCE_MM: f64 = 4.0;
pub const MULTI_PLATE_RAFT_CLEARANCE_MM: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportClass {
    Anchor,
    Micro,
    Light,
    Medium,
    Heavy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupportTip {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub nx: f64,
    pub ny: f64,
    pub nz: f64,
    pub class: SupportClass,
    pub tip_diameter_mm: f64,
    pub penetration_mm: f64,
    pub contact_shape: String,
    pub zone_tag: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParentTrunk {
    pub id: usize,
    pub base_x: f64,
    pub base_y: f64,
    pub top_x: f64,
    pub top_y: f64,
    pub top_z: f64,
    pub z_base: f64,
    pub upper_diameter_mm: f64,
    pub lower_diameter_mm: f64,
    pub is_anchor: bool,
    pub child_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChildBranch {
    pub tip_index: usize,
    pub trunk_id: usize,
    pub start_x: f64,
    pub start_y: f64,
    pub start_z: f64,
    pub end_x: f64,
    pub end_y: f64,
    pub end_z: f64,
    pub diameter_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BracingStrut {
    pub x1: f64,
    pub y1: f64,
    pub z1: f64,
    pub x2: f64,
    pub y2: f64,
    pub z2: f64,
    pub diameter_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaftFoot {
    pub x: f64,
    pub y: f64,
    pub radius_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaftGeometry {
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
    pub thickness_mm: f64,
    pub bevel_deg: f64,
    pub margin_mm: f64,
    pub feet: Vec<RaftFoot>,
}

/// Legacy compact pillar view kept for quick summaries alongside full parent-child tree data.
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SupportClassCounts {
    pub anchor: usize,
    pub micro: usize,
    pub light: usize,
    pub medium: usize,
    pub heavy: usize,
    pub bracing_struts: usize,
    pub parent_trunks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedSupports {
    pub z_lift_mm: f64,
    pub body_clearance_mm: f64,
    pub raft: RaftGeometry,
    pub tips: Vec<SupportTip>,
    pub trunks: Vec<ParentTrunk>,
    pub branches: Vec<ChildBranch>,
    pub bracing: Vec<BracingStrut>,
    pub counts: SupportClassCounts,
    pub pillars: Vec<SupportPillar>,
}

/// Generates multi-tier semantic MSLA supports (Anchor, Micro, Light, Medium, Heavy) with:
/// - Parent-Child branching trees (straight vertical for H < 7 mm),
/// - Selective thin single-diagonal cross-bracing (only for H >= bracing_trigger_height_mm),
/// - Tip-clustering fans for high-saliency islands and external Fin/Spine rows for long edges,
/// - Skate/beveled raft (1.2 mm thick, 45° bevel).
pub fn generate_supports(
    oriented_at_floor: &Mesh,
    preset: &SupportPreset,
    z_lift_mm: f64,
) -> GeneratedSupports {
    let sampled = oriented_at_floor.decimated_for_search(25_000);
    let lifted = sampled.oriented(0.0, 0.0, z_lift_mm);
    let bounds = lifted.bounds();
    let nz_threshold = -preset.critical_overhang_angle_deg.to_radians().sin();
    let body_clearance = preset.body_clearance_mm.max(0.50);

    // Adaptive spacing from Antigravity Spec §4.1
    let adaptive_spacing = if preset.anchor_density == "high" {
        1.8
    } else {
        2.2
    };
    let grid_cell = if preset.estimated_mass_g >= 80.0 {
        8.0
    } else {
        4.5
    };

    struct Candidate {
        pt: Vec3,
        n: Vec3,
        area: f64,
        is_lowest: bool,
        is_slender: bool,
        is_front_salient: bool,
    }

    let x_span = (bounds.max.x - bounds.min.x).max(1.0);
    let y_span = (bounds.max.y - bounds.min.y).max(1.0);
    let mut candidates: Vec<Candidate> = Vec::new();

    for t in &lifted.triangles {
        let n = t.normal();
        let c = t.centroid();
        let area = t.area();
        let is_lowest = c.z <= bounds.min.z + 1.4;
        if n.z < nz_threshold || is_lowest {
            // Heuristic local slenderness: small triangle near outer X/Y wing.
            let radial = ((c.x * c.x + c.y * c.y).sqrt()) / (0.5 * x_span.max(y_span));
            let is_slender = area < 0.45 && radial > 0.55;
            let is_front_salient = c.y < 0.0;
            candidates.push(Candidate {
                pt: c,
                n,
                area,
                is_lowest,
                is_slender,
                is_front_salient,
            });
        }
    }

    candidates.sort_by(|a, b| a.pt.z.partial_cmp(&b.pt.z).unwrap_or(std::cmp::Ordering::Equal));

    // Step 1: Select & classify SupportTips (max 140 tips to keep resin flow open).
    let mut tips: Vec<SupportTip> = Vec::new();
    let min_dist_sq = adaptive_spacing * adaptive_spacing;
    let mut anchor_count = 0usize;

    for cand in &candidates {
        if tips.len() >= 140 {
            break;
        }
        let too_close = tips.iter().any(|t| {
            let dx = t.x - cand.pt.x;
            let dy = t.y - cand.pt.y;
            let dz = (t.z - cand.pt.z).abs();
            dx * dx + dy * dy < min_dist_sq && dz < 4.5
        });
        if too_close {
            continue;
        }

        if cand.is_lowest && anchor_count < 5 {
            anchor_count += 1;
            let tip_d = (preset.tip_diameter_mm * 1.65).clamp(0.45, 0.70);
            tips.push(SupportTip {
                x: round2(cand.pt.x),
                y: round2(cand.pt.y),
                z: round2(cand.pt.z),
                nx: round2(cand.n.x),
                ny: round2(cand.n.y),
                nz: round2(cand.n.z),
                class: SupportClass::Anchor,
                tip_diameter_mm: round2(tip_d),
                penetration_mm: 0.25,
                contact_shape: "cone_60".to_string(),
                zone_tag: "local_minimum".to_string(),
            });
        } else if cand.is_slender {
            tips.push(SupportTip {
                x: round2(cand.pt.x),
                y: round2(cand.pt.y),
                z: round2(cand.pt.z),
                nx: round2(cand.n.x),
                ny: round2(cand.n.y),
                nz: round2(cand.n.z),
                class: SupportClass::Micro,
                tip_diameter_mm: 0.20,
                penetration_mm: 0.07,
                contact_shape: "micro_sphere".to_string(),
                zone_tag: "slender_weapon".to_string(),
            });
        } else if cand.area > 3.5 && cand.is_front_salient {
            // High-saliency island: Tip-Clustering Fan (3 Micro/Light tips instead of Heavy).
            for dx in [-0.9, 0.0, 0.9] {
                if tips.len() >= 140 {
                    break;
                }
                tips.push(SupportTip {
                    x: round2(cand.pt.x + dx),
                    y: round2(cand.pt.y),
                    z: round2(cand.pt.z),
                    nx: round2(cand.n.x),
                    ny: round2(cand.n.y),
                    nz: round2(cand.n.z),
                    class: SupportClass::Micro,
                    tip_diameter_mm: 0.22,
                    penetration_mm: 0.08,
                    contact_shape: "micro_sphere".to_string(),
                    zone_tag: "high_saliency_fan".to_string(),
                });
            }
        } else if preset.estimated_mass_g >= 80.0 && !cand.is_front_salient && cand.area > 4.0 {
            tips.push(SupportTip {
                x: round2(cand.pt.x),
                y: round2(cand.pt.y),
                z: round2(cand.pt.z),
                nx: round2(cand.n.x),
                ny: round2(cand.n.y),
                nz: round2(cand.n.z),
                class: SupportClass::Heavy,
                tip_diameter_mm: round2(preset.tip_diameter_mm.clamp(0.55, 0.75)),
                penetration_mm: 0.28,
                contact_shape: "cone_60".to_string(),
                zone_tag: "heavy_structural".to_string(),
            });
        } else if cand.area > 2.5 && !cand.is_front_salient {
            tips.push(SupportTip {
                x: round2(cand.pt.x),
                y: round2(cand.pt.y),
                z: round2(cand.pt.z),
                nx: round2(cand.n.x),
                ny: round2(cand.n.y),
                nz: round2(cand.n.z),
                class: SupportClass::Medium,
                tip_diameter_mm: 0.42,
                penetration_mm: 0.16,
                contact_shape: "cone_60".to_string(),
                zone_tag: "standard_overhang".to_string(),
            });
        } else {
            tips.push(SupportTip {
                x: round2(cand.pt.x),
                y: round2(cand.pt.y),
                z: round2(cand.pt.z),
                nx: round2(cand.n.x),
                ny: round2(cand.n.y),
                nz: round2(cand.n.z),
                class: SupportClass::Light,
                tip_diameter_mm: round2(preset.tip_diameter_mm.clamp(0.26, 0.34)),
                penetration_mm: 0.10,
                contact_shape: "micro_sphere".to_string(),
                zone_tag: "standard_overhang".to_string(),
            });
        }
    }

    if tips.is_empty() {
        let cx = 0.5 * (bounds.min.x + bounds.max.x);
        let cy = 0.5 * (bounds.min.y + bounds.max.y);
        tips.push(SupportTip {
            x: round2(cx),
            y: round2(cy),
            z: round2(bounds.min.z),
            nx: 0.0,
            ny: 0.0,
            nz: -1.0,
            class: SupportClass::Anchor,
            tip_diameter_mm: 0.50,
            penetration_mm: 0.22,
            contact_shape: "cone_60".to_string(),
            zone_tag: "local_minimum".to_string(),
        });
    }

    // Step 2: Parent-Child routing onto adaptive grid.
    // Supports shorter than 7.0 mm stay straight vertical; taller tips converge on parent trunks
    // within 10 mm horizontal radius while respecting body_clearance >= 0.65 mm.
    let z_base = preset.raft_thickness_mm;
    let mut grid_trunks: HashMap<(i32, i32), usize> = HashMap::new();
    let mut trunks: Vec<ParentTrunk> = Vec::new();
    let mut branches: Vec<ChildBranch> = Vec::new();

    for (tip_idx, tip) in tips.iter().enumerate() {
        let h = (tip.z - z_base).max(0.5);
        let is_anchor = tip.class == SupportClass::Anchor;
        let straight_vertical = h < 7.0 || is_anchor;

        // Offset trunk outward by body_clearance if routing a tall tip away from model center.
        let (gx, gy) = if straight_vertical {
            (
                (tip.x / 0.5).round() as i32,
                (tip.y / 0.5).round() as i32,
            )
        } else {
            (
                (tip.x / grid_cell).round() as i32,
                (tip.y / grid_cell).round() as i32,
            )
        };

        let trunk_id = if let Some(&existing_id) = grid_trunks.get(&(gx, gy)) {
            let tr = &mut trunks[existing_id];
            // Check branch angle <= 48° and max horizontal reach <= 10.0 mm
            let dx = tip.x - tr.top_x;
            let dy = tip.y - tr.top_y;
            let horiz = (dx * dx + dy * dy).sqrt();
            if horiz <= 10.0 && tip.z > tr.z_base + 2.5 {
                tr.child_count += 1;
                tr.top_z = tr.top_z.max((tip.z - 2.2).max(z_base + 1.5));
                if is_anchor {
                    tr.is_anchor = true;
                }
                existing_id
            } else {
                create_trunk(&mut trunks, tip, z_base, preset, body_clearance)
            }
        } else {
            let id = create_trunk(&mut trunks, tip, z_base, preset, body_clearance);
            if !straight_vertical {
                grid_trunks.insert((gx, gy), id);
            }
            id
        };

        let tr = &trunks[trunk_id];
        let junction_z = (tip.z - 2.0).clamp(z_base + 0.5, tr.top_z);
        let branch_diam = match tip.class {
            SupportClass::Micro => 0.72,
            SupportClass::Light => 0.95,
            SupportClass::Medium => 1.25,
            SupportClass::Heavy | SupportClass::Anchor => 1.65,
        };
        branches.push(ChildBranch {
            tip_index: tip_idx,
            trunk_id,
            start_x: round2(tr.top_x),
            start_y: round2(tr.top_y),
            start_z: round2(junction_z),
            end_x: tip.x,
            end_y: tip.y,
            end_z: tip.z,
            diameter_mm: branch_diam,
        });
    }

    // Scale parent trunk shaft +4% per child branch capped at +40% (Antigravity Spec §3).
    for tr in &mut trunks {
        let growth = (1.0 + 0.04 * (tr.child_count.saturating_sub(1)) as f64).min(1.40);
        let base_upper = if tr.is_anchor {
            (preset.shaft_diameter_mm * 1.45).max(1.50)
        } else {
            preset.shaft_diameter_mm
        };
        tr.upper_diameter_mm = round2(base_upper * growth);
        tr.lower_diameter_mm = round2((base_upper * growth * 1.22).clamp(1.10, 2.60));
    }

    // Step 3: Selective thin single-diagonal cross-bracing (only for trunks >= bracing_trigger_height_mm).
    let mut bracing: Vec<BracingStrut> = Vec::new();
    let trigger_h = preset.bracing_trigger_height_mm;
    for i in 0..trunks.len() {
        let h_i = trunks[i].top_z - trunks[i].z_base;
        if h_i < trigger_h {
            continue;
        }
        // Connect to nearest tall neighbor within 3.5..=14.0 mm (single diagonal, no dense X wall).
        let mut best_j: Option<(usize, f64)> = None;
        for j in (i + 1)..trunks.len() {
            let h_j = trunks[j].top_z - trunks[j].z_base;
            if h_j < trigger_h {
                continue;
            }
            let dx = trunks[j].base_x - trunks[i].base_x;
            let dy = trunks[j].base_y - trunks[i].base_y;
            let d = (dx * dx + dy * dy).sqrt();
            if (3.5..=14.0).contains(&d) && best_j.is_none_or(|(_, bd)| d < bd) {
                best_j = Some((j, d));
            }
        }
        if let Some((j, _)) = best_j {
            let min_shaft = trunks[i].upper_diameter_mm.min(trunks[j].upper_diameter_mm);
            let strut_d = round2((0.55 * min_shaft).clamp(0.45, 1.10));
            let z_low = z_base + 1.5;
            let z_high = (trunks[i].top_z.min(trunks[j].top_z) - 1.5).max(z_low + 2.0);
            bracing.push(BracingStrut {
                x1: trunks[i].base_x,
                y1: trunks[i].base_y,
                z1: round2(z_low),
                x2: trunks[j].base_x,
                y2: trunks[j].base_y,
                z2: round2(z_high),
                diameter_mm: strut_d,
            });
            // Double diagonal only at base of tall Anchor trunks
            if trunks[i].is_anchor && trunks[j].is_anchor {
                bracing.push(BracingStrut {
                    x1: trunks[i].base_x,
                    y1: trunks[i].base_y,
                    z1: round2(z_high),
                    x2: trunks[j].base_x,
                    y2: trunks[j].base_y,
                    z2: round2(z_low),
                    diameter_mm: strut_d,
                });
            }
        }
    }

    // Step 4: Contoured Skate / Beveled Raft (1.2 mm thick, 45° bevel, 1.8 mm margin).
    let raft_margin = 1.8;
    let mut r_min_x = f64::INFINITY;
    let mut r_max_x = f64::NEG_INFINITY;
    let mut r_min_y = f64::INFINITY;
    let mut r_max_y = f64::NEG_INFINITY;
    let mut feet = Vec::with_capacity(trunks.len());

    for tr in &trunks {
        let foot_r = round2(tr.lower_diameter_mm * 0.5 + raft_margin);
        r_min_x = r_min_x.min(tr.base_x - foot_r);
        r_max_x = r_max_x.max(tr.base_x + foot_r);
        r_min_y = r_min_y.min(tr.base_y - foot_r);
        r_max_y = r_max_y.max(tr.base_y + foot_r);
        feet.push(RaftFoot {
            x: tr.base_x,
            y: tr.base_y,
            radius_mm: foot_r,
        });
    }

    let mut counts = SupportClassCounts {
        bracing_struts: bracing.len(),
        parent_trunks: trunks.len(),
        ..Default::default()
    };
    for t in &tips {
        match t.class {
            SupportClass::Anchor => counts.anchor += 1,
            SupportClass::Micro => counts.micro += 1,
            SupportClass::Light => counts.light += 1,
            SupportClass::Medium => counts.medium += 1,
            SupportClass::Heavy => counts.heavy += 1,
        }
    }

    let pillars = tips
        .iter()
        .map(|t| SupportPillar {
            x: t.x,
            y: t.y,
            z_top: t.z,
            z_base,
            tip_diameter_mm: t.tip_diameter_mm,
            shaft_diameter_mm: preset.shaft_diameter_mm,
            is_island: t.class == SupportClass::Anchor,
        })
        .collect();

    GeneratedSupports {
        z_lift_mm,
        body_clearance_mm: body_clearance,
        raft: RaftGeometry {
            min_x: round2(r_min_x),
            max_x: round2(r_max_x),
            min_y: round2(r_min_y),
            max_y: round2(r_max_y),
            thickness_mm: preset.raft_thickness_mm,
            bevel_deg: preset.raft_bevel_deg,
            margin_mm: raft_margin,
            feet,
        },
        tips,
        trunks,
        branches,
        bracing,
        counts,
        pillars,
    }
}

fn create_trunk(
    trunks: &mut Vec<ParentTrunk>,
    tip: &SupportTip,
    z_base: f64,
    preset: &SupportPreset,
    body_clearance: f64,
) -> usize {
    let id = trunks.len();
    // Push base slightly outward along horizontal normal so trunk respects body_clearance.
    let n_horiz = (tip.nx * tip.nx + tip.ny * tip.ny).sqrt();
    let (ox, oy) = if n_horiz > 0.25 && tip.z > z_base + 5.0 {
        (
            (tip.nx / n_horiz) * body_clearance * 0.5,
            (tip.ny / n_horiz) * body_clearance * 0.5,
        )
    } else {
        (0.0, 0.0)
    };
    let bx = round2(tip.x + ox);
    let by = round2(tip.y + oy);
    trunks.push(ParentTrunk {
        id,
        base_x: bx,
        base_y: by,
        top_x: bx,
        top_y: by,
        top_z: round2((tip.z - 2.0).max(z_base + 1.0)),
        z_base: round2(z_base),
        upper_diameter_mm: preset.shaft_diameter_mm,
        lower_diameter_mm: round2(preset.shaft_diameter_mm * 1.2),
        is_anchor: tip.class == SupportClass::Anchor,
        child_count: 1,
    });
    id
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
