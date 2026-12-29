use autosupporter::core::collision::{MeshCollider, VoxelCollider};
use autosupporter::core::mesh::{Mesh, Triangle, Vec3};
use autosupporter::core::models::SupportPreset;
use autosupporter::core::supports::generate_supports;

fn add_box(tris: &mut Vec<Triangle>, min: Vec3, max: Vec3) {
    let p000 = Vec3::new(min.x, min.y, min.z);
    let p100 = Vec3::new(max.x, min.y, min.z);
    let p110 = Vec3::new(max.x, max.y, min.z);
    let p010 = Vec3::new(min.x, max.y, min.z);
    let p001 = Vec3::new(min.x, min.y, max.z);
    let p101 = Vec3::new(max.x, min.y, max.z);
    let p111 = Vec3::new(max.x, max.y, max.z);
    let p011 = Vec3::new(min.x, max.y, max.z);

    // Bottom (-Z)
    tris.push(Triangle { a: p000, b: p110, c: p100 });
    tris.push(Triangle { a: p000, b: p010, c: p110 });
    // Top (+Z)
    tris.push(Triangle { a: p001, b: p101, c: p111 });
    tris.push(Triangle { a: p001, b: p111, c: p011 });
    // -Y
    tris.push(Triangle { a: p000, b: p100, c: p101 });
    tris.push(Triangle { a: p000, b: p101, c: p001 });
    // +Y
    tris.push(Triangle { a: p010, b: p111, c: p110 });
    tris.push(Triangle { a: p010, b: p011, c: p111 });
    // -X
    tris.push(Triangle { a: p000, b: p001, c: p011 });
    tris.push(Triangle { a: p000, b: p011, c: p010 });
    // +X
    tris.push(Triangle { a: p100, b: p110, c: p111 });
    tris.push(Triangle { a: p100, b: p111, c: p101 });
}

#[test]
fn two_tier_overhang_never_pierces_lower_geometry() {
    let mut tris = Vec::new();
    // Lower "leg/thigh" box: X[-6,6], Y[-6,6], Z[0,10] (lifted -> Z[4,14])
    add_box(&mut tris, Vec3::new(-6.0, -6.0, 0.0), Vec3::new(6.0, 6.0, 10.0));
    // Upper "belt/sword" overhang slab: X[-8,8], Y[-8,8], Z[18,22] (lifted -> Z[22,26])
    add_box(&mut tris, Vec3::new(-8.0, -8.0, 18.0), Vec3::new(8.0, 8.0, 22.0));
    let mesh = Mesh { triangles: tris };

    let preset = SupportPreset {
        estimated_mass_g: 28.0,
        f_tilt: 0.90,
        f_eta: 1.00,
        f_mech: 1.05,
        f_mass: 1.00,
        tip_diameter_mm: 0.30,
        tip_penetration_mm: 0.10,
        shaft_diameter_mm: 1.00,
        bracing_diameter_mm: 0.55,
        bracing_trigger_height_mm: 9.1,
        body_clearance_mm: 0.65,
        cone_draft_angle_deg: 60.0,
        bracing_spacing_mm: 8.0,
        raft_thickness_mm: 1.20,
        raft_bevel_deg: 45.0,
        critical_overhang_angle_deg: 36.0,
        anchor_density: "medium".to_string(),
        suction_cup_warning: false,
        ..Default::default()
    };

    let z_lift = 4.0;
    let supports = generate_supports(&mesh, &preset, z_lift);
    let lifted = mesh.oriented(0.0, 0.0, z_lift);
    let collider = MeshCollider::new(&lifted, 2.0);
    let voxel_collider = VoxelCollider::from_mesh_lifted(&mesh, z_lift);

    assert!(!supports.tips.is_empty(), "Expected generated tips");
    assert!(supports.tips.len() <= 65, "Tip count should stay sparse: {}", supports.tips.len());

    // At least one tip must support the upper slab overhang (Z >= 21.5)
    assert!(
        supports.tips.iter().any(|t| t.z >= 21.5),
        "Expected at least one tip on upper overhang"
    );

    // Every trunk must clear the lower leg box with body_clearance
    for tr in &supports.trunks {
        assert!(
            collider.vertical_drop_clear(
                tr.base_x,
                tr.base_y,
                tr.top_z,
                tr.z_base,
                tr.upper_diameter_mm * 0.5 + 0.55
            ),
            "Trunk {} at ({}, {}) z={}..{} pierced mesh!",
            tr.id,
            tr.base_x,
            tr.base_y,
            tr.z_base,
            tr.top_z
        );
    }

    // Every branch / elbow segment must clear the mesh, stay short, and stay <= 52 deg from vertical
    let max_tan = 52.0_f64.to_radians().tan();
    let check_angle = |a: Vec3, b: Vec3, label: &str| {
        let horiz = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        let dz = (b.z - a.z).abs();
        if horiz > 0.2 {
            assert!(
                dz > 0.2 && horiz / dz <= max_tan,
                "{label} exceeded 52 deg angle from vertical: horiz={horiz:.2}, dz={dz:.2}"
            );
        }
    };
    for br in &supports.branches {
        let tip = &supports.tips[br.tip_index];
        let p_start = Vec3::new(br.start_x, br.start_y, br.start_z);
        let p_neck = Vec3::new(tip.neck_x, tip.neck_y, tip.neck_z);
        let r_clear = br.diameter_mm * 0.5 + 0.55;
        if let (Some(mx), Some(my), Some(mz)) = (br.mid_x, br.mid_y, br.mid_z) {
            let p_mid = Vec3::new(mx, my, mz);
            check_angle(p_start, p_mid, "start->mid");
            check_angle(p_mid, p_neck, "mid->neck");
            assert!(p_start.minus(p_mid).length() <= 16.5);
            assert!(p_mid.minus(p_neck).length() <= 16.5);
            assert!(
                collider.segment_clears_mesh(p_start, p_mid, r_clear)
                    && voxel_collider.segment_clears_mesh(p_start, p_mid, r_clear),
                "Branch start->mid for tip {} pierced mesh!",
                br.tip_index
            );
            assert!(
                collider.segment_clears_mesh(p_mid, p_neck, r_clear)
                    && voxel_collider.segment_clears_mesh(p_mid, p_neck, r_clear),
                "Branch mid->neck for tip {} pierced mesh!",
                br.tip_index
            );
        } else if (p_start.x - p_neck.x).abs() < 0.05 && (p_start.y - p_neck.y).abs() < 0.05 {
            assert!(
                voxel_collider.vertical_drop_clear(p_neck.x, p_neck.y, p_neck.z, p_start.z, r_clear),
                "Vertical branch start->neck for tip {} pierced mesh!",
                br.tip_index
            );
        } else {
            check_angle(p_start, p_neck, "start->neck");
            assert!(p_start.minus(p_neck).length() <= 15.0);
            assert!(
                collider.segment_clears_mesh(p_start, p_neck, r_clear)
                    && voxel_collider.segment_clears_mesh(p_start, p_neck, r_clear),
                "Branch start->neck for tip {} pierced mesh!",
                br.tip_index
            );
        }
    }

    // Every bracing strut must clear the mesh AND terminate strictly on real parent trunks
    for st in &supports.bracing {
        let on_trunk = |x: f64, y: f64, z: f64| {
            supports.trunks.iter().any(|tr| {
                (tr.base_x - x).abs() < 0.05
                    && (tr.base_y - y).abs() < 0.05
                    && z >= tr.z_base - 0.05
                    && z <= tr.top_z + 0.05
            })
        };
        assert!(on_trunk(st.x1, st.y1, st.z1), "Bracing start floating in mid-air!");
        assert!(on_trunk(st.x2, st.y2, st.z2), "Bracing end floating in mid-air!");
        assert!(
            collider.segment_clears_mesh(
                Vec3::new(st.x1, st.y1, st.z1),
                Vec3::new(st.x2, st.y2, st.z2),
                st.diameter_mm * 0.5 + 0.55
            ),
            "Bracing strut pierced mesh!"
        );
    }

    // Connected web raft must link every foot when >= 2 feet exist
    if supports.raft.feet.len() >= 2 {
        assert!(
            supports.raft.links.len() >= supports.raft.feet.len() - 1,
            "Lattice raft must connect every support foot"
        );
    }
    assert!(supports.counts.audit_passes >= 1, "Layer audit must execute at least 1 pass");

    // Micro/Light tips must use micro_sphere with shallow penetration
    for tip in &supports.tips {
        if matches!(
            tip.class,
            autosupporter::core::supports::SupportClass::Micro
                | autosupporter::core::supports::SupportClass::Light
        ) {
            assert_eq!(tip.contact_shape, "micro_sphere");
            assert!(tip.penetration_mm <= 0.12);
        }
    }
}

#[test]
fn detects_and_supports_tiny_hanging_islands_above_body() {
    let mut tris = Vec::new();
    // Main body box X[-5,5], Y[-5,5], Z[0,25]
    add_box(&mut tris, Vec3::new(-5.0, -5.0, 0.0), Vec3::new(5.0, 5.0, 25.0));
    // Tiny hanging beak/hook island high above body at X[6.2, 6.8], Y[-0.3, 0.3], Z[30.0, 32.0]
    add_box(&mut tris, Vec3::new(6.2, -0.3, 30.0), Vec3::new(6.8, 0.3, 32.0));
    let mesh = Mesh { triangles: tris };

    let preset = SupportPreset {
        estimated_mass_g: 28.0,
        f_tilt: 0.90,
        f_eta: 1.00,
        f_mech: 1.05,
        f_mass: 1.00,
        tip_diameter_mm: 0.30,
        tip_penetration_mm: 0.10,
        shaft_diameter_mm: 1.00,
        bracing_diameter_mm: 0.55,
        bracing_trigger_height_mm: 9.1,
        body_clearance_mm: 0.65,
        cone_draft_angle_deg: 60.0,
        bracing_spacing_mm: 8.0,
        raft_thickness_mm: 1.20,
        raft_bevel_deg: 45.0,
        critical_overhang_angle_deg: 36.0,
        anchor_density: "medium".to_string(),
        suction_cup_warning: false,
        ..Default::default()
    };

    let supports = generate_supports(&mesh, &preset, 4.0);
    assert_eq!(supports.counts.unrouted_islands, 0, "All true islands should be routed");
    assert!(
        supports.tips.iter().any(|t| t.x >= 5.8 && t.z >= 33.5 && t.contact_shape == "micro_sphere"),
        "Tiny hanging island at Z=34 mm must be detected and supported with a micro_sphere tip"
    );
}

#[test]
fn elevated_second_leg_gets_structural_anchor_or_medium_and_full_penetration() {
    use autosupporter::core::support_mesh::build_supported_model_mesh;
    use autosupporter::core::supports::SupportClass;

    let mut tris = Vec::new();
    // Low leg at X[-6,-3], Y[-1.5,1.5], Z[0,16]
    add_box(&mut tris, Vec3::new(-6.0, -1.5, 0.0), Vec3::new(-3.0, 1.5, 16.0));
    // Elevated second leg 4 mm higher at X[3,6], Y[-1.5,1.5], Z[4,16]
    add_box(&mut tris, Vec3::new(3.0, -1.5, 4.0), Vec3::new(6.0, 1.5, 16.0));
    // Torso slab tying both legs together Z[16,22]
    add_box(&mut tris, Vec3::new(-6.0, -2.0, 16.0), Vec3::new(6.0, 2.0, 22.0));
    let mesh = Mesh { triangles: tris };

    let preset = SupportPreset {
        estimated_mass_g: 28.0,
        f_tilt: 0.90,
        f_eta: 1.00,
        f_mech: 1.05,
        f_mass: 1.00,
        tip_diameter_mm: 0.30,
        tip_penetration_mm: 0.12,
        shaft_diameter_mm: 1.00,
        bracing_diameter_mm: 0.55,
        bracing_trigger_height_mm: 9.1,
        body_clearance_mm: 0.65,
        cone_draft_angle_deg: 60.0,
        bracing_spacing_mm: 8.0,
        raft_thickness_mm: 0.50,
        raft_bevel_deg: 45.0,
        critical_overhang_angle_deg: 36.0,
        anchor_density: "medium".to_string(),
        suction_cup_warning: false,
        ..Default::default()
    };

    let supports = generate_supports(&mesh, &preset, 5.0);
    let high_leg_structural = supports.tips.iter().any(|t| {
        t.x >= 2.5
            && (t.z - 9.0).abs() < 1.2
            && matches!(t.class, SupportClass::Anchor | SupportClass::Medium)
    });
    assert!(
        high_leg_structural,
        "Elevated second leg (ΔZ=4mm) must receive Anchor or Medium, got: {:?}",
        supports.tips
    );

    // Verify support mesh actually penetrates by full tip.penetration_mm (not halved)
    let lifted = mesh.oriented(0.0, 0.0, 5.0);
    let combined = build_supported_model_mesh(&lifted, &supports);
    let sample_tip = supports
        .tips
        .iter()
        .find(|t| t.x >= 2.5 && (t.z - 9.0).abs() < 1.2)
        .expect("elevated leg tip");
    let expected_pen_z = sample_tip.z - sample_tip.nz * sample_tip.penetration_mm;
    let max_support_z_near_tip = combined.triangles[lifted.triangles.len()..]
        .iter()
        .flat_map(|t| [t.a, t.b, t.c])
        .filter(|v| (v.x - sample_tip.x).abs() < 0.8 && (v.y - sample_tip.y).abs() < 0.8)
        .map(|v| v.z)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_support_z_near_tip >= expected_pen_z - 0.02,
        "Support mesh tip Z ({max_support_z_near_tip:.3}) should reach full penetration Z ({expected_pen_z:.3})"
    );
}
