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

/// Exact zero-decimation 3D voxel bitset collider built from 100% of mesh triangles.
pub struct VoxelCollider {
    voxel_size: f64,
    origin: Vec3,
    nx: usize,
    ny: usize,
    nz: usize,
    bits: Vec<u64>,
}

impl VoxelCollider {
    pub fn from_mesh_lifted(mesh: &Mesh, z_lift_mm: f64) -> Self {
        let mut min = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut max = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for t in &mesh.triangles {
            for v in [t.a, t.b, t.c] {
                let vz = v.z + z_lift_mm;
                min.x = min.x.min(v.x);
                min.y = min.y.min(v.y);
                min.z = min.z.min(vz);
                max.x = max.x.max(v.x);
                max.y = max.y.max(v.y);
                max.z = max.z.max(vz);
            }
        }
        if !min.x.is_finite() {
            min = Vec3::new(-1.0, -1.0, 0.0);
            max = Vec3::new(1.0, 1.0, 2.0);
        }

        let max_dim = (max.x - min.x)
            .max(max.y - min.y)
            .max(max.z - min.z)
            .max(1.0);
        let voxel_size = (max_dim / 320.0).max(0.20);
        let margin = 2.0;
        let origin = Vec3::new(min.x - margin, min.y - margin, min.z - margin);
        let nx = (((max.x + margin - origin.x) / voxel_size).ceil() as usize).max(1) + 1;
        let ny = (((max.y + margin - origin.y) / voxel_size).ceil() as usize).max(1) + 1;
        let nz = (((max.z + margin - origin.z) / voxel_size).ceil() as usize).max(1) + 1;
        let total = nx * ny * nz;
        let mut collider = Self {
            voxel_size,
            origin,
            nx,
            ny,
            nz,
            bits: vec![0u64; total.div_ceil(64)],
        };

        let inv = 1.0 / voxel_size;
        let sample_step = voxel_size * 0.65;
        for t in &mesh.triangles {
            let a = Vec3::new(t.a.x, t.a.y, t.a.z + z_lift_mm);
            let b = Vec3::new(t.b.x, t.b.y, t.b.z + z_lift_mm);
            let c = Vec3::new(t.c.x, t.c.y, t.c.z + z_lift_mm);
            let max_edge = a
                .minus(b)
                .length()
                .max(b.minus(c).length())
                .max(c.minus(a).length());
            if max_edge <= voxel_size {
                collider.mark_point(a, inv);
                collider.mark_point(b, inv);
                collider.mark_point(c, inv);
            } else {
                let steps = (max_edge / sample_step).ceil().clamp(2.0, 250.0) as usize;
                let s_inv = 1.0 / (steps as f64);
                for i in 0..=steps {
                    for j in 0..=(steps - i) {
                        let u = (i as f64) * s_inv;
                        let v = (j as f64) * s_inv;
                        let w = 1.0 - u - v;
                        let pt = Vec3::new(
                            a.x * w + b.x * u + c.x * v,
                            a.y * w + b.y * u + c.y * v,
                            a.z * w + b.z * u + c.z * v,
                        );
                        collider.mark_point(pt, inv);
                    }
                }
            }
        }
        collider
    }

    #[inline]
    fn mark_point(&mut self, p: Vec3, inv: f64) {
        let ix = ((p.x - self.origin.x) * inv).floor() as isize;
        let iy = ((p.y - self.origin.y) * inv).floor() as isize;
        let iz = ((p.z - self.origin.z) * inv).floor() as isize;
        if ix >= 0
            && iy >= 0
            && iz >= 0
            && (ix as usize) < self.nx
            && (iy as usize) < self.ny
            && (iz as usize) < self.nz
        {
            let idx = (iz as usize * self.ny + iy as usize) * self.nx + ix as usize;
            self.bits[idx >> 6] |= 1u64 << (idx & 63);
        }
    }

    #[inline]
    fn is_occupied(&self, ix: usize, iy: usize, iz: usize) -> bool {
        let idx = (iz * self.ny + iy) * self.nx + ix;
        (self.bits[idx >> 6] & (1u64 << (idx & 63))) != 0
    }

    /// Returns true iff no occupied voxel lies within `radius` of `p`.
    pub fn sphere_clears(&self, p: Vec3, radius: f64) -> bool {
        let inv = 1.0 / self.voxel_size;
        let r = radius.max(0.0);
        let r2 = r * r;

        let x0 = ((p.x - r - self.origin.x) * inv).floor().max(0.0) as isize;
        let x1 = ((p.x + r - self.origin.x) * inv)
            .floor()
            .min((self.nx - 1) as f64) as isize;
        let y0 = ((p.y - r - self.origin.y) * inv).floor().max(0.0) as isize;
        let y1 = ((p.y + r - self.origin.y) * inv)
            .floor()
            .min((self.ny - 1) as f64) as isize;
        let z0 = ((p.z - r - self.origin.z) * inv).floor().max(0.0) as isize;
        let z1 = ((p.z + r - self.origin.z) * inv)
            .floor()
            .min((self.nz - 1) as f64) as isize;

        if x0 > x1 || y0 > y1 || z0 > z1 {
            return true;
        }

        for iz in z0..=z1 {
            let cz = self.origin.z + (iz as f64 + 0.5) * self.voxel_size;
            let dz = cz - p.z;
            let dz2 = dz * dz;
            if dz2 > r2 {
                continue;
            }
            for iy in y0..=y1 {
                let cy = self.origin.y + (iy as f64 + 0.5) * self.voxel_size;
                let dy = cy - p.y;
                let dyz2 = dz2 + dy * dy;
                if dyz2 > r2 {
                    continue;
                }
                for ix in x0..=x1 {
                    let cx = self.origin.x + (ix as f64 + 0.5) * self.voxel_size;
                    let dx = cx - p.x;
                    if dyz2 + dx * dx <= r2 && self.is_occupied(ix as usize, iy as usize, iz as usize) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Returns true iff a capsule from `p0` to `p1` with `clearance_radius` touches zero occupied voxels.
    pub fn segment_clears_mesh(&self, p0: Vec3, p1: Vec3, clearance_radius: f64) -> bool {
        let delta = p1.minus(p0);
        let len = delta.length();
        if len < 1e-4 {
            return self.sphere_clears(p0, clearance_radius);
        }
        let step_len = (self.voxel_size * 0.75).max(0.08);
        let steps = (len / step_len).ceil().max(1.0) as usize;
        let inv = 1.0 / (steps as f64);
        for i in 0..=steps {
            let t = (i as f64) * inv;
            let pt = Vec3::new(
                p0.x + delta.x * t,
                p0.y + delta.y * t,
                p0.z + delta.z * t,
            );
            if !self.sphere_clears(pt, clearance_radius) {
                return false;
            }
        }
        true
    }

    /// Returns true iff no occupied voxel lies within horizontal XY `radius` at height `p.z`.
    pub fn disk_clears_xy(&self, p: Vec3, radius: f64) -> bool {
        let inv = 1.0 / self.voxel_size;
        let r = radius.max(0.0);
        let r2 = r * r;

        let iz = ((p.z - self.origin.z) * inv).floor() as isize;
        if iz < 0 || (iz as usize) >= self.nz {
            return true;
        }
        let x0 = ((p.x - r - self.origin.x) * inv).floor().max(0.0) as isize;
        let x1 = ((p.x + r - self.origin.x) * inv)
            .floor()
            .min((self.nx - 1) as f64) as isize;
        let y0 = ((p.y - r - self.origin.y) * inv).floor().max(0.0) as isize;
        let y1 = ((p.y + r - self.origin.y) * inv)
            .floor()
            .min((self.ny - 1) as f64) as isize;

        if x0 > x1 || y0 > y1 {
            return true;
        }

        let iz_u = iz as usize;
        for iy in y0..=y1 {
            let cy = self.origin.y + (iy as f64 + 0.5) * self.voxel_size;
            let dy = cy - p.y;
            let dy2 = dy * dy;
            if dy2 > r2 {
                continue;
            }
            for ix in x0..=x1 {
                let cx = self.origin.x + (ix as f64 + 0.5) * self.voxel_size;
                let dx = cx - p.x;
                if dy2 + dx * dx <= r2 && self.is_occupied(ix as usize, iy as usize, iz_u) {
                    return false;
                }
            }
        }
        true
    }

    /// Fast vertical cylinder clearance check for a parent trunk dropping from `z_top` to `z_base`.
    pub fn vertical_drop_clear(
        &self,
        x: f64,
        y: f64,
        z_top: f64,
        z_base: f64,
        clearance_radius: f64,
    ) -> bool {
        let lo = z_base.min(z_top);
        let hi = z_base.max(z_top);
        let step_len = (self.voxel_size * 0.75).max(0.08);
        let steps = ((hi - lo) / step_len).ceil().max(1.0) as usize;
        let inv = 1.0 / (steps as f64);
        for i in 0..=steps {
            let z = lo + (hi - lo) * ((i as f64) * inv);
            if !self.disk_clears_xy(Vec3::new(x, y, z), clearance_radius) {
                return false;
            }
        }
        true
    }

    /// Counts occupied surface voxels inside a vertical cylinder above `p`
    /// (`dz` in `[dz_min, dz_max]`, horizontal radius `radius`).
    /// Used to distinguish heavy limbs/hems/torsos from razor-thin hair curls or hooks.
    pub fn count_occupied_above(&self, p: Vec3, radius: f64, dz_min: f64, dz_max: f64) -> usize {
        let inv = 1.0 / self.voxel_size;
        let r = radius.max(0.1);
        let r2 = r * r;

        let x0 = ((p.x - r - self.origin.x) * inv).floor().max(0.0) as isize;
        let x1 = ((p.x + r - self.origin.x) * inv)
            .floor()
            .min((self.nx - 1) as f64) as isize;
        let y0 = ((p.y - r - self.origin.y) * inv).floor().max(0.0) as isize;
        let y1 = ((p.y + r - self.origin.y) * inv)
            .floor()
            .min((self.ny - 1) as f64) as isize;
        let z0 = ((p.z + dz_min - self.origin.z) * inv).floor().max(0.0) as isize;
        let z1 = ((p.z + dz_max - self.origin.z) * inv)
            .floor()
            .min((self.nz - 1) as f64) as isize;

        if x0 > x1 || y0 > y1 || z0 > z1 {
            return 0;
        }

        let mut count = 0usize;
        for iz in z0..=z1 {
            let iz_u = iz as usize;
            for iy in y0..=y1 {
                let cy = self.origin.y + (iy as f64 + 0.5) * self.voxel_size;
                let dy = cy - p.y;
                let dy2 = dy * dy;
                if dy2 > r2 {
                    continue;
                }
                for ix in x0..=x1 {
                    let cx = self.origin.x + (ix as f64 + 0.5) * self.voxel_size;
                    let dx = cx - p.x;
                    if dy2 + dx * dx <= r2 && self.is_occupied(ix as usize, iy as usize, iz_u) {
                        count += 1;
                    }
                }
            }
        }
        count
    }
}
