use autosupporter::core::mesh::Mesh;
use autosupporter::core::models::SupportPreset;
use autosupporter::core::orient::find_best_orientation;
use autosupporter::core::supports::{generate_supports, DEFAULT_RAFT_CLEARANCE_MM};

fn slab_ascii_stl(lx: f64, ly: f64, lz: f64) -> String {
    let tris = [
        ((0.0, 0.0, 0.0), (lx, ly, 0.0), (lx, 0.0, 0.0)),
        ((0.0, 0.0, 0.0), (0.0, ly, 0.0), (lx, ly, 0.0)),
        ((0.0, 0.0, lz), (lx, 0.0, lz), (lx, ly, lz)),
        ((0.0, 0.0, lz), (lx, ly, lz), (0.0, ly, lz)),
        ((0.0, 0.0, 0.0), (lx, 0.0, 0.0), (lx, 0.0, lz)),
        ((0.0, 0.0, 0.0), (lx, 0.0, lz), (0.0, 0.0, lz)),
        ((0.0, ly, 0.0), (lx, ly, lz), (lx, ly, 0.0)),
        ((0.0, ly, 0.0), (0.0, ly, lz), (lx, ly, lz)),
        ((0.0, 0.0, 0.0), (0.0, 0.0, lz), (0.0, ly, lz)),
        ((0.0, 0.0, 0.0), (0.0, ly, lz), (0.0, ly, 0.0)),
        ((lx, 0.0, 0.0), (lx, ly, lz), (lx, 0.0, lz)),
        ((lx, 0.0, 0.0), (lx, ly, 0.0), (lx, ly, lz)),
    ];
    let mut out = String::from("solid slab\n");
    for (a, b, c) in tris {
        out.push_str(&format!(
            "facet normal 0 0 0\n  outer loop\n    vertex {} {} {}\n    vertex {} {} {}\n    vertex {} {} {}\n  endloop\nendfacet\n",
            a.0, a.1, a.2, b.0, b.1, b.2, c.0, c.1, c.2
        ));
    }
    out.push_str("endsolid slab\n");
    out
}

#[test]
fn parses_ascii_and_binary_stl_and_computes_volume() {
    let ascii = slab_ascii_stl(40.0, 30.0, 10.0); // 12,000 mm³ = 12.0 cm³
    let mesh = Mesh::from_stl_bytes(ascii.as_bytes()).expect("ASCII STL");
    let analysis = mesh.analyze(38.0);
    assert_eq!(analysis.triangle_count, 12);
    assert!((analysis.volume_cm3 - 12.0).abs() < 0.05);

    let bin = mesh.to_binary_stl();
    let roundtrip = Mesh::from_stl_bytes(&bin).expect("binary STL");
    assert_eq!(roundtrip.triangles.len(), 12);
    let rt_analysis = roundtrip.analyze(38.0);
    assert!((rt_analysis.volume_cm3 - 12.0).abs() < 0.05);
}

#[test]
fn auto_orient_tilts_flat_slab_to_reduce_peel_area() {
    let mesh = Mesh::from_stl_bytes(slab_ascii_stl(60.0, 40.0, 8.0).as_bytes()).expect("slab");
    let res = find_best_orientation(&mesh, 38.0);
    assert!(
        res.rx_deg.abs() > 0.0 || res.ry_deg.abs() > 0.0,
        "expected flat slab to be tilted, got rx={} ry={}",
        res.rx_deg,
        res.ry_deg
    );
    assert!(res.analysis.max_area_mm2 <= res.baseline_max_area_mm2);
}

#[test]
fn generates_raft_and_vertical_support_pillars() {
    let mesh = Mesh::from_stl_bytes(slab_ascii_stl(30.0, 30.0, 10.0).as_bytes())
        .expect("slab")
        .oriented(35.0, 0.0, 0.0);
    let preset = SupportPreset {
        estimated_mass_g: 10.8,
        f_tilt: 0.85,
        f_eta: 1.18,
        f_mech: 1.10,
        f_mass: 1.0,
        tip_diameter_mm: 0.30,
        tip_penetration_mm: 0.10,
        shaft_diameter_mm: 1.10,
        bracing_diameter_mm: 0.61,
        bracing_trigger_height_mm: 9.1,
        body_clearance_mm: 0.65,
        cone_draft_angle_deg: 60.0,
        bracing_spacing_mm: 10.0,
        raft_thickness_mm: 1.2,
        raft_bevel_deg: 45.0,
        critical_overhang_angle_deg: 36.0,
        anchor_density: "standard".to_string(),
        suction_cup_warning: false,
        ..Default::default()
    };
    let sup = generate_supports(&mesh, &preset, DEFAULT_RAFT_CLEARANCE_MM);
    assert!(!sup.tips.is_empty());
    assert!(!sup.trunks.is_empty());
    assert!(sup.raft.max_x > sup.raft.min_x);
    assert!(sup.raft.thickness_mm >= 1.2);
}
