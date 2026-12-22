use std::collections::HashMap;

use crate::core::mesh::{Mesh, Triangle, Vec3};

struct IndexedTri {
    a: Vec3,
    e1: Vec3,
    e2: Vec3,
    z_min: f64,
    z_max: f64,
}

/// Fast 2D XY spatial grid accelerator for exact Möller–Trumbore ray-triangle
/// and cylindrical clearance checks against a lifted MSLA model mesh.
pub struct MeshCollider {
    cell_size: f64,
    tris: Vec<IndexedTri>,
    grid: HashMap<(i32, i32), Vec<usize>>,
}

impl MeshCollider {
    pub fn new(mesh: &Mesh, cell_size: f64) -> Self {
        let cell_size = cell_size.max(0.5);
        let mut tris = Vec::with_capacity(mesh.triangles.len());
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();

        for (idx, t) in mesh.triangles.iter().enumerate() {
            let e1 = t.b.minus(t.a);
            let e2 = t.c.minus(t.a);
            let z_min = t.a.z.min(t.b.z).min(t.c.z);
            let z_max = t.a.z.max(t.b.z).max(t.c.z);
            tris.push(IndexedTri {
                a: t.a,
                e1,
                e2,
                z_min,
                z_max,
            });

            let x_min = t.a.x.min(t.b.x).min(t.c.x);
            let x_max = t.a.x.max(t.b.x).max(t.c.x);
            let y_min = t.a.y.min(t.b.y).min(t.c.y);
            let y_max = t.a.y.max(t.b.y).max(t.c.y);

            let gx0 = (x_min / cell_size).floor() as i32;
            let gx1 = (x_max / cell_size).floor() as i32;
            let gy0 = (y_min / cell_size).floor() as i32;
            let gy1 = (y_max / cell_size).floor() as i32;
            for gx in gx0..=gx1 {
                for gy in gy0..=gy1 {
                    grid.entry((gx, gy)).or_default().push(idx);
                }
            }
        }

        Self {
            cell_size,
            tris,
            grid,
        }
    }

    /// Exact Möller–Trumbore ray-triangle test across all grid cells overlapped by the ray segment.
    pub fn ray_intersects(&self, origin: Vec3, dir: Vec3, t_min: f64, t_max: f64) -> Option<f64> {
        let p_end = Vec3::new(
            origin.x + dir.x * t_max,
            origin.y + dir.y * t_max,
            origin.z + dir.z * t_max,
        );
        let z_lo = origin.z.min(p_end.z) - 1e-4;
        let z_hi = origin.z.max(p_end.z) + 1e-4;

        let gx0 = (origin.x.min(p_end.x) / self.cell_size).floor() as i32;
        let gx1 = (origin.x.max(p_end.x) / self.cell_size).floor() as i32;
        let gy0 = (origin.y.min(p_end.y) / self.cell_size).floor() as i32;
        let gy1 = (origin.y.max(p_end.y) / self.cell_size).floor() as i32;

        let mut best: Option<f64> = None;
        for gx in gx0..=gx1 {
            for gy in gy0..=gy1 {
                let Some(bucket) = self.grid.get(&(gx, gy)) else {
                    continue;
                };
                for &ti in bucket {
                    let tri = &self.tris[ti];
                    if tri.z_max < z_lo || tri.z_min > z_hi {
                        continue;
                    }
                    if let Some(t) = ray_tri_mt(origin, dir, tri, t_min, best.unwrap_or(t_max)) {
                        best = Some(t);
                    }
                }
            }
        }
        best
    }

    /// Returns true iff a cylinder from `p0` to `p1` with radius `clearance_radius`
    /// has zero intersections with the model mesh (tests center + 4 perimeter rays).
    pub fn segment_clears_mesh(&self, p0: Vec3, p1: Vec3, clearance_radius: f64) -> bool {
        let delta = p1.minus(p0);
        let len = delta.length();
        if len < 1e-4 {
            return true;
        }
        let dir = Vec3::new(delta.x / len, delta.y / len, delta.z / len);
        if self.ray_intersects(p0, dir, 0.0, len).is_some() {
            return false;
        }
        if clearance_radius <= 0.01 {
            return true;
        }
        let ref_v = if dir.z.abs() < 0.9 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        let u = dir.cross(ref_v).normalize();
        let v = dir.cross(u).normalize();
        for (su, sv) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let off = Vec3::new(
                (u.x * su + v.x * sv) * clearance_radius,
                (u.y * su + v.y * sv) * clearance_radius,
                (u.z * su + v.z * sv) * clearance_radius,
            );
            let o = Vec3::new(p0.x + off.x, p0.y + off.y, p0.z + off.z);
            if self.ray_intersects(o, dir, 0.0, len).is_some() {
                return false;
            }
        }
        true
    }

    /// Fast vertical clearance check for a parent trunk dropping from `z_top` to `z_base`.
    pub fn vertical_drop_clear(
        &self,
        x: f64,
        y: f64,
        z_top: f64,
        z_base: f64,
        clearance_radius: f64,
    ) -> bool {
        self.segment_clears_mesh(
            Vec3::new(x, y, z_top),
            Vec3::new(x, y, z_base),
            clearance_radius,
        )
    }

    /// Checks whether a point is strictly outside a closed mesh via odd-even vertical ray parity.
    pub fn is_point_inside_mesh(&self, p: Vec3) -> bool {
        let dir = Vec3::new(0.0, 0.0, 1.0);
        let gx = (p.x / self.cell_size).floor() as i32;
        let gy = (p.y / self.cell_size).floor() as i32;
        let Some(bucket) = self.grid.get(&(gx, gy)) else {
            return false;
        };
        let mut hits = Vec::new();
        for &ti in bucket {
            let tri = &self.tris[ti];
            if tri.z_max < p.z {
                continue;
            }
            if let Some(t) = ray_tri_mt(p, dir, tri, 1e-4, 1e6) {
                if !hits.iter().any(|&h: &f64| (h - t).abs() < 1e-4) {
                    hits.push(t);
                }
            }
        }
        hits.len() % 2 == 1
    }
}

fn ray_tri_mt(origin: Vec3, dir: Vec3, tri: &IndexedTri, t_min: f64, t_max: f64) -> Option<f64> {
    const EPS: f64 = 1e-9;
    let pvec = dir.cross(tri.e2);
    let det = tri.e1.dot(pvec);
    if det.abs() < EPS {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = origin.minus(tri.a);
    let u = tvec.dot(pvec) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qvec = tvec.cross(tri.e1);
    let v = dir.dot(qvec) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = tri.e2.dot(qvec) * inv_det;
    if t >= t_min && t <= t_max {
        Some(t)
    } else {
        None
    }
}

/// Helper for tests: build collider from a triangle list.
pub fn collider_from_triangles(triangles: Vec<Triangle>) -> MeshCollider {
    MeshCollider::new(&Mesh { triangles }, 2.0)
}
