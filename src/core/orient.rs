use serde::{Deserialize, Serialize};

use crate::core::mesh::{Mesh, MeshAnalysis};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrientationResult {
    pub rx_deg: f64,
    pub ry_deg: f64,
    pub score: f64,
    pub analysis: MeshAnalysis,
    pub baseline_max_area_mm2: f64,
    pub baseline_overhang_area_mm2: f64,
}

/// Searches a compact grid of practical MSLA print orientations (avoiding flat suction planes
/// and extreme overhangs) to minimize peel cross-section and overhang area.
/// Uses a strided subset when the mesh is very high-poly (> 8k tris) so search stays < 50 ms.
pub fn find_best_orientation(mesh: &Mesh, critical_overhang_angle_deg: f64) -> OrientationResult {
    let search_mesh = mesh.decimated_for_search(8_000);
    let base_mesh = search_mesh.oriented(0.0, 0.0, 0.0);
    let base = base_mesh.analyze(critical_overhang_angle_deg);

    // Classic MSLA tilts: 0, 25, 35, 45° across cardinal & diagonal directions.
    let candidates: &[(f64, f64)] = &[
        (0.0, 0.0),
        (25.0, 0.0),
        (-25.0, 0.0),
        (0.0, 25.0),
        (0.0, -25.0),
        (35.0, 0.0),
        (-35.0, 0.0),
        (0.0, 35.0),
        (0.0, -35.0),
        (45.0, 0.0),
        (-45.0, 0.0),
        (0.0, 45.0),
        (0.0, -45.0),
        (30.0, 30.0),
        (30.0, -30.0),
        (-30.0, 30.0),
        (-30.0, -30.0),
        (45.0, 35.0),
        (45.0, -35.0),
        (-45.0, 35.0),
        (-45.0, -35.0),
    ];

    let max_area_ref = base.max_area_mm2.max(1.0);
    let overhang_ref = base.overhang_area_mm2.max(1.0);
    let height_ref = base.height_mm.max(1.0);

    let mut best = (0.0, 0.0, f64::INFINITY, base.clone());

    for &(rx, ry) in candidates {
        let candidate_mesh = search_mesh.oriented(rx, ry, 0.0);
        let analysis = candidate_mesh.analyze(critical_overhang_angle_deg);
        // Penalize large peel cross-section hardest (Stefan r^4), then overhangs, then extra print time (Z).
        let score = 0.55 * (analysis.max_area_mm2 / max_area_ref)
            + 0.35 * (analysis.overhang_area_mm2 / overhang_ref)
            + 0.10 * (analysis.height_mm / height_ref);
        if score < best.2 {
            best = (rx, ry, score, analysis);
        }
    }

    OrientationResult {
        rx_deg: best.0,
        ry_deg: best.1,
        score: (best.2 * 1000.0).round() / 1000.0,
        analysis: best.3,
        baseline_max_area_mm2: base.max_area_mm2,
        baseline_overhang_area_mm2: base.overhang_area_mm2,
    }
}
