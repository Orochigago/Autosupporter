use std::f64::consts::TAU;

use crate::core::mesh::{Mesh, Triangle, Vec3};
use crate::core::supports::GeneratedSupports;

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
        // Cap ends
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

/// Synthesizes watertight 3D triangle geometry for all generated supports and beveled skate raft,
/// and merges it with `oriented_lifted_mesh` for export to ELEGOO SatelLite / slicers.
pub fn build_supported_model_mesh(
    oriented_lifted_mesh: &Mesh,
    supports: &GeneratedSupports,
) -> Mesh {
    let mut tris = oriented_lifted_mesh.triangles.clone();

    // 1. Skate / Beveled Raft pads (45° sloped edge: top radius = foot_r - thickness)
    let h_raft = supports.raft.thickness_mm.max(0.8);
    let bevel_inset = h_raft * (90.0 - supports.raft.bevel_deg).to_radians().tan().max(0.2);
    for foot in &supports.raft.feet {
        let r_bot = foot.radius_mm.max(1.8);
        let r_top = (r_bot - bevel_inset).max(0.8);
        push_tapered_segment(
            &mut tris,
            Vec3::new(foot.x, foot.y, 0.0),
            Vec3::new(foot.x, foot.y, h_raft),
            r_bot,
            r_top,
            10,
        );
    }

    // 2. Parent Trunks
    for tr in &supports.trunks {
        push_tapered_segment(
            &mut tris,
            Vec3::new(tr.base_x, tr.base_y, tr.z_base),
            Vec3::new(tr.top_x, tr.top_y, tr.top_z),
            tr.lower_diameter_mm * 0.5,
            tr.upper_diameter_mm * 0.5,
            8,
        );
    }

    // 3. Child Branches & Tip Cones
    for br in &supports.branches {
        let tip = &supports.tips[br.tip_index];
        let p_start = Vec3::new(br.start_x, br.start_y, br.start_z);
        let p_end = Vec3::new(br.end_x, br.end_y, br.end_z + tip.penetration_mm * 0.5);
        let r_shaft = br.diameter_mm * 0.5;
        let r_tip = tip.tip_diameter_mm * 0.5;

        // Split into angled branch up to 1.5 mm below tip + fine contact cone
        let axis = p_end.minus(p_start);
        let len = axis.length();
        if len > 2.0 {
            let neck_frac = (len - 1.5) / len;
            let p_neck = Vec3::new(
                p_start.x + axis.x * neck_frac,
                p_start.y + axis.y * neck_frac,
                p_start.z + axis.z * neck_frac,
            );
            push_tapered_segment(&mut tris, p_start, p_neck, r_shaft, r_shaft * 0.75, 6);
            push_tapered_segment(&mut tris, p_neck, p_end, r_shaft * 0.75, r_tip, 6);
        } else {
            push_tapered_segment(&mut tris, p_start, p_end, r_shaft, r_tip, 6);
        }
    }

    // 4. Selective Thin Cross-Bracing Struts
    for st in &supports.bracing {
        push_tapered_segment(
            &mut tris,
            Vec3::new(st.x1, st.y1, st.z1),
            Vec3::new(st.x2, st.y2, st.z2),
            st.diameter_mm * 0.5,
            st.diameter_mm * 0.5,
            6,
        );
    }

    Mesh { triangles: tris }
}
