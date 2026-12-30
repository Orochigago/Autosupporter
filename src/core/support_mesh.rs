use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::core::mesh::{Mesh, Triangle, Vec3};
use crate::core::supports::{GeneratedSupports, RaftLink};

/// Square hole edge (mm) of the grid-raft waffle lattice.
pub const GRID_LATTICE_HOLE_MM: f64 = 4.0;
/// Rib width (mm) of the grid-raft waffle lattice.
pub const GRID_LATTICE_LINE_MM: f64 = 1.5;

/// Appends a tapered cylinder / frustum between two 3D points into `tris`.
fn push_tapered_segment(
    tris: &mut Vec<Triangle>,
    p0: Vec3,
    p1: Vec3,
    r0: f64,
    r1: f64,
    segments: usize,
) {
    let axis = p1.minus(p0);
    let len = axis.length();
    if len < 1e-4 {
        return;
    }
    let dir = Vec3::new(axis.x / len, axis.y / len, axis.z / len);
    let ref_vec = if dir.z.abs() < 0.9 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    };
    let u = dir.cross(ref_vec).normalize();
    let v = dir.cross(u).normalize();

    let mut ring0 = Vec::with_capacity(segments);
    let mut ring1 = Vec::with_capacity(segments);
    for i in 0..segments {
        let ang = TAU * (i as f64) / (segments as f64);
        let (sa, ca) = ang.sin_cos();
        let radial = Vec3::new(u.x * ca + v.x * sa, u.y * ca + v.y * sa, u.z * ca + v.z * sa);
        ring0.push(Vec3::new(
            p0.x + radial.x * r0,
            p0.y + radial.y * r0,
            p0.z + radial.z * r0,
        ));
        ring1.push(Vec3::new(
            p1.x + radial.x * r1,
            p1.y + radial.y * r1,
            p1.z + radial.z * r1,
        ));
    }

    for i in 0..segments {
        let j = (i + 1) % segments;
        tris.push(Triangle {
            a: ring0[i],
            b: ring0[j],
            c: ring1[j],
        });
        tris.push(Triangle {
            a: ring0[i],
            b: ring1[j],
            c: ring1[i],
        });
        tris.push(Triangle {
            a: p0,
            b: ring0[j],
            c: ring0[i],
        });
        tris.push(Triangle {
            a: p1,
            b: ring1[i],
            c: ring1[j],
        });
    }
}

/// Appends a UV sphere at `center` with `radius` for micro-sphere contact bulbs & smooth elbows.
fn push_uv_sphere(
    tris: &mut Vec<Triangle>,
    center: Vec3,
    radius: f64,
    stacks: usize,
    slices: usize,
) {
    if radius <= 1e-4 || stacks < 2 || slices < 3 {
        return;
    }
    let pt = |phi: f64, theta: f64| {
        let (sp, cp) = phi.sin_cos();
        let (st, ct) = theta.sin_cos();
        Vec3::new(
            center.x + radius * sp * ct,
            center.y + radius * sp * st,
            center.z + radius * cp,
        )
    };
    for i in 0..stacks {
        let phi0 = PI * (i as f64) / (stacks as f64);
        let phi1 = PI * ((i + 1) as f64) / (stacks as f64);
        for j in 0..slices {
            let theta0 = TAU * (j as f64) / (slices as f64);
            let theta1 = TAU * ((j + 1) as f64) / (slices as f64);
            let a = pt(phi0, theta0);
            let b = pt(phi1, theta0);
            let c = pt(phi1, theta1);
            let d = pt(phi0, theta1);
            if i != 0 {
                tris.push(Triangle { a, b, c: d });
            }
            if i + 1 != stacks {
                tris.push(Triangle { a: b, b: c, c: d });
            }
        }
    }
}

/// Appends a single watertight beveled raft connector bar at Z=[0..h_raft].
pub fn push_raft_link_bar(tris: &mut Vec<Triangle>, link: &RaftLink, h_raft: f64, bevel_deg: f64) {
    let h = h_raft.max(0.3);
    let bevel_inset = h * (90.0 - bevel_deg).to_radians().tan().max(0.2);
    let dx = link.x2 - link.x1;
    let dy = link.y2 - link.y1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.2 {
        return;
    }
    let nx = -dy / len;
    let ny = dx / len;
    let hw_bot = (link.width_mm * 0.5).max(0.9);
    let hw_top = (hw_bot - bevel_inset * 0.6).max(0.55);
    let b0 = Vec3::new(link.x1 + nx * hw_bot, link.y1 + ny * hw_bot, 0.0);
    let b1 = Vec3::new(link.x2 + nx * hw_bot, link.y2 + ny * hw_bot, 0.0);
    let b2 = Vec3::new(link.x2 - nx * hw_bot, link.y2 - ny * hw_bot, 0.0);
    let b3 = Vec3::new(link.x1 - nx * hw_bot, link.y1 - ny * hw_bot, 0.0);
    let t0 = Vec3::new(link.x1 + nx * hw_top, link.y1 + ny * hw_top, h);
    let t1 = Vec3::new(link.x2 + nx * hw_top, link.y2 + ny * hw_top, h);
    let t2 = Vec3::new(link.x2 - nx * hw_top, link.y2 - ny * hw_top, h);
    let t3 = Vec3::new(link.x1 - nx * hw_top, link.y1 - ny * hw_top, h);
    tris.push(Triangle { a: b0, b: b2, c: b1 });
    tris.push(Triangle { a: b0, b: b3, c: b2 });
    tris.push(Triangle { a: t0, b: t1, c: t2 });
    tris.push(Triangle { a: t0, b: t2, c: t3 });
    for (p0, p1, q1, q0) in [(b0, b1, t1, t0), (b1, b2, t2, t1), (b2, b3, t3, t2), (b3, b0, t0, t3)] {
        tris.push(Triangle { a: p0, b: p1, c: q1 });
        tris.push(Triangle { a: p0, b: q1, c: q0 });
    }
}

/// Rectangular area covered by the grid-raft waffle lattice (plate coordinates):
/// crossing ribs of `line_mm` width leaving square holes of ~`hole_mm`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GridRaftLattice {
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
    /// Target square hole edge in mm (pitch is `hole_mm + line_mm`).
    pub hole_mm: f64,
    /// Rib width in mm.
    pub line_mm: f64,
}

/// Rib center positions along one axis: the first/last rib sit flush with the area
/// edges (`line_mm / 2` inset) and all ribs are evenly spaced, so every hole stays
/// square regardless of the area size.
fn lattice_axis_positions(min: f64, max: f64, hole_mm: f64, line_mm: f64) -> Vec<f64> {
    let inner = (max - min) - line_mm;
    if inner <= 0.0 {
        return Vec::new();
    }
    let pitch = (hole_mm + line_mm).max(line_mm * 1.5);
    let segments = ((inner / pitch).round() as usize).max(1);
    let step = inner / segments as f64;
    (0..=segments)
        .map(|k| min + line_mm * 0.5 + k as f64 * step)
        .collect()
}

/// One `RaftLink` per lattice rib, used to preview the waffle raft on the plate UI.
pub fn grid_raft_lattice_links(lattice: &GridRaftLattice) -> Vec<RaftLink> {
    let xs = lattice_axis_positions(lattice.min_x, lattice.max_x, lattice.hole_mm, lattice.line_mm);
    let ys = lattice_axis_positions(lattice.min_y, lattice.max_y, lattice.hole_mm, lattice.line_mm);
    let mut links = Vec::with_capacity(xs.len() + ys.len());
    for &y in &ys {
        links.push(RaftLink {
            x1: lattice.min_x,
            y1: y,
            x2: lattice.max_x,
            y2: y,
            width_mm: lattice.line_mm,
        });
    }
    for &x in &xs {
        links.push(RaftLink {
            x1: x,
            y1: lattice.min_y,
            x2: x,
            y2: lattice.max_y,
            width_mm: lattice.line_mm,
        });
    }
    links
}

/// Appends one watertight axis-aligned box (bottom, top and 4 walls) at Z=[0..h].
fn push_lattice_box(tris: &mut Vec<Triangle>, x0: f64, y0: f64, x1: f64, y1: f64, h: f64) {
    if x1 - x0 <= 1e-4 || y1 - y0 <= 1e-4 {
        return;
    }
    let bl = Vec3::new(x0, y0, 0.0);
    let br = Vec3::new(x1, y0, 0.0);
    let tr = Vec3::new(x1, y1, 0.0);
    let tl = Vec3::new(x0, y1, 0.0);
    let bl_t = Vec3::new(x0, y0, h);
    let br_t = Vec3::new(x1, y0, h);
    let tr_t = Vec3::new(x1, y1, h);
    let tl_t = Vec3::new(x0, y1, h);
    // Bottom face (-Z) and top face (+Z).
    tris.push(Triangle { a: bl, b: tl, c: tr });
    tris.push(Triangle { a: bl, b: tr, c: br });
    tris.push(Triangle { a: bl_t, b: br_t, c: tr_t });
    tris.push(Triangle { a: bl_t, b: tr_t, c: tl_t });
    // Walls, walking the footprint counter-clockwise so normals point outward.
    for (p0, p1, q0, q1) in [
        (bl, br, bl_t, br_t),
        (br, tr, br_t, tr_t),
        (tr, tl, tr_t, tl_t),
        (tl, bl, tl_t, bl_t),
    ] {
        tris.push(Triangle { a: p0, b: p1, c: q1 });
        tris.push(Triangle { a: p0, b: q1, c: q0 });
    }
}

/// Appends the grid-raft waffle lattice (crossing ribs with square holes) at
/// Z=[0..h_raft] as triangles covering the whole `lattice` area.
///
/// The ribs are decomposed into non-overlapping boxes: full-width horizontal bands
/// plus vertical segments filling only the gaps between them. Their union is exactly
/// the rib pattern, so the mesh never self-intersects and every hole is a clean
/// square opening of ~`hole_mm`.
pub fn push_grid_raft_lattice(tris: &mut Vec<Triangle>, lattice: &GridRaftLattice, h_raft: f64) {
    let h = h_raft.max(0.3);
    let line = lattice.line_mm.max(0.5);
    let hole = lattice.hole_mm.max(1.0);
    let xs = lattice_axis_positions(lattice.min_x, lattice.max_x, hole, line);
    let ys = lattice_axis_positions(lattice.min_y, lattice.max_y, hole, line);
    if xs.is_empty() || ys.is_empty() {
        return;
    }
    let hw = line * 0.5;
    // Horizontal ribs span the full area so the outer perimeter is closed.
    for &cy in &ys {
        push_lattice_box(tris, lattice.min_x, cy - hw, lattice.max_x, cy + hw, h);
    }
    // Vertical ribs fill only the gaps between consecutive horizontal ribs.
    for w in ys.windows(2) {
        let (y0, y1) = (w[0] + hw, w[1] - hw);
        if y1 - y0 <= 1e-4 {
            continue;
        }
        for &cx in &xs {
            push_lattice_box(tris, cx - hw, y0, cx + hw, y1, h);
        }
    }
}

/// Synthesizes watertight 3D triangle geometry for all generated supports and beveled skate raft,
/// and merges it with `oriented_lifted_mesh` for export to ELEGOO SatelLite / slicers.
pub fn build_supported_model_mesh(
    oriented_lifted_mesh: &Mesh,
    supports: &GeneratedSupports,
) -> Mesh {
    let mut tris = oriented_lifted_mesh.triangles.clone();

    // 1. Connected Web / Lattice Raft (beveled pads + beveled interconnecting bars)
    let h_raft = supports.raft.thickness_mm.max(0.3);
    let bevel_inset = h_raft * (90.0 - supports.raft.bevel_deg).to_radians().tan().max(0.2);
    for foot in &supports.raft.feet {
        let r_bot = foot.radius_mm.max(1.0);
        let r_top = (r_bot - bevel_inset * 0.45).max(0.6);
        push_tapered_segment(
            &mut tris,
            Vec3::new(foot.x, foot.y, 0.0),
            Vec3::new(foot.x, foot.y, h_raft),
            r_bot,
            r_top,
            12,
        );
    }
    for link in &supports.raft.links {
        push_raft_link_bar(&mut tris, link, h_raft, supports.raft.bevel_deg);
    }

    // 2. Parent Trunks
    for tr in &supports.trunks {
        push_tapered_segment(
            &mut tris,
            Vec3::new(tr.base_x, tr.base_y, tr.z_base),
            Vec3::new(tr.top_x, tr.top_y, tr.top_z),
            tr.lower_diameter_mm * 0.5,
            tr.upper_diameter_mm * 0.5,
            10,
        );
    }

    // 3. Child Branches, Elbows, Tapered Necks & Micro-Sphere Contact Bulbs
    for br in &supports.branches {
        let tip = &supports.tips[br.tip_index];
        let p_start = Vec3::new(br.start_x, br.start_y, br.start_z);
        let p_neck = Vec3::new(tip.neck_x, tip.neck_y, tip.neck_z);
        let p_tip = Vec3::new(
            tip.x - tip.nx * tip.penetration_mm,
            tip.y - tip.ny * tip.penetration_mm,
            tip.z - tip.nz * tip.penetration_mm,
        );
        let r_shaft = br.diameter_mm * 0.5;
        let r_tip = tip.tip_diameter_mm * 0.5;
        let breakaway = supports.neck_constriction_ratio.clamp(0.50, 0.72);
        let neck_ratio = match tip.class {
            crate::core::supports::SupportClass::Anchor
            | crate::core::supports::SupportClass::Heavy
            | crate::core::supports::SupportClass::Medium => (breakaway + 0.07).min(0.75),
            _ => breakaway,
        };

        if let (Some(mx), Some(my), Some(mz)) = (br.mid_x, br.mid_y, br.mid_z) {
            let p_mid = Vec3::new(mx, my, mz);
            push_tapered_segment(&mut tris, p_start, p_mid, r_shaft, r_shaft * 0.85, 8);
            push_uv_sphere(&mut tris, p_mid, r_shaft * 0.88, 5, 8);
            push_tapered_segment(&mut tris, p_mid, p_neck, r_shaft * 0.85, r_shaft * neck_ratio, 8);
        } else {
            push_tapered_segment(&mut tris, p_start, p_neck, r_shaft, r_shaft * neck_ratio, 8);
        }

        // Smooth joint sphere at neck transition + fine tapered neck break-point into tip
        push_uv_sphere(&mut tris, p_neck, r_shaft * (neck_ratio + 0.01), 5, 8);
        push_tapered_segment(&mut tris, p_neck, p_tip, r_shaft * neck_ratio, r_tip, 8);

        if tip.contact_shape == "micro_sphere" {
            let sphere_r = (tip.tip_diameter_mm + 0.08) * 0.5;
            push_uv_sphere(&mut tris, p_tip, sphere_r, 6, 10);
        }
    }

    // 4. Selective Thin Cross-Bracing Struts (with watertight joint spheres at both ends)
    for st in &supports.bracing {
        let p1 = Vec3::new(st.x1, st.y1, st.z1);
        let p2 = Vec3::new(st.x2, st.y2, st.z2);
        let r = st.diameter_mm * 0.5;
        push_uv_sphere(&mut tris, p1, r * 1.05, 5, 8);
        push_uv_sphere(&mut tris, p2, r * 1.05, 5, 8);
        push_tapered_segment(&mut tris, p1, p2, r, r, 8);
    }

    Mesh { triangles: tris }
}
