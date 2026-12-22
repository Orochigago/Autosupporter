use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MeshError {
    #[error("empty STL input")]
    EmptyInput,
    #[error("invalid binary STL: {0}")]
    InvalidBinary(String),
    #[error("invalid ASCII STL: {0}")]
    InvalidAscii(String),
    #[error("STL contains no valid triangles")]
    NoTriangles,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn minus(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }

    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-12 {
            Self::new(self.x / len, self.y / len, self.z / len)
        } else {
            Self::new(0.0, 0.0, 1.0)
        }
    }

    pub fn rotate_xyz(self, rx_rad: f64, ry_rad: f64, rz_rad: f64) -> Self {
        let (sx, cx) = rx_rad.sin_cos();
        let (sy, cy) = ry_rad.sin_cos();
        let (sz, cz) = rz_rad.sin_cos();
        // Rotate X -> Y -> Z
        let y1 = self.y * cx - self.z * sx;
        let z1 = self.y * sx + self.z * cx;
        let x2 = self.x * cy + z1 * sy;
        let z2 = -self.x * sy + z1 * cy;
        let x3 = x2 * cz - y1 * sz;
        let y3 = x2 * sz + y1 * cz;
        Self::new(x3, y3, z2)
    }

    pub fn scale(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    pub fn mirror_x(self) -> Self {
        Self::new(-self.x, self.y, self.z)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Triangle {
    pub a: Vec3,
    pub b: Vec3,
    pub c: Vec3,
}

impl Triangle {
    pub fn normal(self) -> Vec3 {
        self.b.minus(self.a).cross(self.c.minus(self.a)).normalize()
    }

    pub fn area(self) -> f64 {
        0.5 * self.b.minus(self.a).cross(self.c.minus(self.a)).length()
    }

    pub fn centroid(self) -> Vec3 {
        Vec3::new(
            (self.a.x + self.b.x + self.c.x) / 3.0,
            (self.a.y + self.b.y + self.c.y) / 3.0,
            (self.a.z + self.b.z + self.c.z) / 3.0,
        )
    }

    pub fn rotate_xyz(self, rx_rad: f64, ry_rad: f64, rz_rad: f64) -> Self {
        Self {
            a: self.a.rotate_xyz(rx_rad, ry_rad, rz_rad),
            b: self.b.rotate_xyz(rx_rad, ry_rad, rz_rad),
            c: self.c.rotate_xyz(rx_rad, ry_rad, rz_rad),
        }
    }

    pub fn scale(self, s: f64) -> Self {
        Self {
            a: self.a.scale(s),
            b: self.b.scale(s),
            c: self.c.scale(s),
        }
    }

    pub fn mirror_x(self) -> Self {
        // Flip winding order when mirroring so outward normals stay valid.
        Self {
            a: self.a.mirror_x(),
            b: self.c.mirror_x(),
            c: self.b.mirror_x(),
        }
    }

    pub fn translate(self, dx: f64, dy: f64, dz: f64) -> Self {
        let shift = |v: Vec3| Vec3::new(v.x + dx, v.y + dy, v.z + dz);
        Self {
            a: shift(self.a),
            b: shift(self.b),
            c: shift(self.c),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshBounds {
    pub min: Vec3,
    pub max: Vec3,
    pub size_mm: Vec3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshAnalysis {
    pub triangle_count: usize,
    pub bounds: MeshBounds,
    pub volume_cm3: f64,
    pub max_area_mm2: f64,
    pub max_area_z_mm: f64,
    pub height_mm: f64,
    pub overhang_area_mm2: f64,
    pub overhang_face_count: usize,
    pub footprint_area_mm2: f64,
}

#[derive(Debug, Clone)]
pub struct Mesh {
    pub triangles: Vec<Triangle>,
}

impl Mesh {
    pub fn from_stl_bytes(bytes: &[u8]) -> Result<Self, MeshError> {
        if bytes.is_empty() {
            return Err(MeshError::EmptyInput);
        }
        // Binary STL check: exact header (80) + u32 count (4) + count * 50 bytes.
        if bytes.len() >= 84 {
            let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
            let expected = 84usize.saturating_add(count.saturating_mul(50));
            if expected == bytes.len() && count > 0 {
                return Self::parse_binary(bytes, count);
            }
        }
        Self::parse_ascii(bytes)
    }

    fn parse_binary(bytes: &[u8], count: usize) -> Result<Self, MeshError> {
        let mut triangles = Vec::with_capacity(count);
        for i in 0..count {
            let off = 84 + i * 50;
            // Skip normal (12 bytes); compute geometric normal when needed.
            let a = read_vec3_le(bytes, off + 12)?;
            let b = read_vec3_le(bytes, off + 24)?;
            let c = read_vec3_le(bytes, off + 36)?;
            if a.x.is_finite() && b.x.is_finite() && c.x.is_finite() {
                triangles.push(Triangle { a, b, c });
            }
        }
        if triangles.is_empty() {
            return Err(MeshError::NoTriangles);
        }
        Ok(Self { triangles })
    }

    fn parse_ascii(bytes: &[u8]) -> Result<Self, MeshError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| MeshError::InvalidAscii("non-UTF8 bytes and size does not match binary STL".into()))?;
        let mut triangles = Vec::new();
        let mut verts = Vec::with_capacity(3);
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("vertex ") {
                let mut parts = rest.split_whitespace();
                let x: f64 = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| MeshError::InvalidAscii(format!("bad vertex X in '{trimmed}'")))?;
                let y: f64 = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| MeshError::InvalidAscii(format!("bad vertex Y in '{trimmed}'")))?;
                let z: f64 = parts
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| MeshError::InvalidAscii(format!("bad vertex Z in '{trimmed}'")))?;
                verts.push(Vec3::new(x, y, z));
                if verts.len() == 3 {
                    triangles.push(Triangle {
                        a: verts[0],
                        b: verts[1],
                        c: verts[2],
                    });
                    verts.clear();
                }
            }
        }
        if triangles.is_empty() {
            return Err(MeshError::NoTriangles);
        }
        Ok(Self { triangles })
    }

    pub fn to_binary_stl(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(84 + self.triangles.len() * 50);
        let mut header = [0u8; 80];
        let tag = b"Autosupporter MSLA Oriented STL";
        header[..tag.len()].copy_from_slice(tag);
        out.extend_from_slice(&header);
        out.extend_from_slice(&(self.triangles.len() as u32).to_le_bytes());
        for t in &self.triangles {
            let n = t.normal();
            for v in [n, t.a, t.b, t.c] {
                out.extend_from_slice(&(v.x as f32).to_le_bytes());
                out.extend_from_slice(&(v.y as f32).to_le_bytes());
                out.extend_from_slice(&(v.z as f32).to_le_bytes());
            }
            out.extend_from_slice(&0u16.to_le_bytes());
        }
        out
    }

    pub fn bounds(&self) -> MeshBounds {
        let mut min = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut max = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for t in &self.triangles {
            for v in [t.a, t.b, t.c] {
                min.x = min.x.min(v.x);
                min.y = min.y.min(v.y);
                min.z = min.z.min(v.z);
                max.x = max.x.max(v.x);
                max.y = max.y.max(v.y);
                max.z = max.z.max(v.z);
            }
        }
        MeshBounds {
            min,
            max,
            size_mm: Vec3::new(max.x - min.x, max.y - min.y, max.z - min.z),
        }
    }

    /// Applies scale, optional X-mirror, XYZ rotation (degrees), centers XY at origin, and rests min.z at `z_floor`.
    pub fn transformed(
        &self,
        scale: f64,
        mirror_x: bool,
        rx_deg: f64,
        ry_deg: f64,
        rz_deg: f64,
        z_floor: f64,
    ) -> Self {
        let s = if scale.is_finite() && scale > 0.01 { scale } else { 1.0 };
        let rx = rx_deg.to_radians();
        let ry = ry_deg.to_radians();
        let rz = rz_deg.to_radians();
        let transformed: Vec<Triangle> = self
            .triangles
            .iter()
            .map(|t| {
                let t = if (s - 1.0).abs() > 1e-6 { t.scale(s) } else { *t };
                let t = if mirror_x { t.mirror_x() } else { t };
                t.rotate_xyz(rx, ry, rz)
            })
            .collect();
        let tmp = Mesh { triangles: transformed };
        let b = tmp.bounds();
        let dx = -0.5 * (b.min.x + b.max.x);
        let dy = -0.5 * (b.min.y + b.max.y);
        let dz = z_floor - b.min.z;
        Mesh {
            triangles: tmp
                .triangles
                .into_iter()
                .map(|t| t.translate(dx, dy, dz))
                .collect(),
        }
    }

    /// Rotates around X/Y (degrees), centers XY at origin, and rests min.z at `z_floor`.
    pub fn oriented(&self, rx_deg: f64, ry_deg: f64, z_floor: f64) -> Self {
        self.transformed(1.0, false, rx_deg, ry_deg, 0.0, z_floor)
    }

    /// Returns a lightweight strided copy capped at `max_tris` for fast orientation search on huge sculpts.
    pub fn decimated_for_search(&self, max_tris: usize) -> Self {
        if self.triangles.len() <= max_tris || max_tris == 0 {
            return self.clone();
        }
        let step = self.triangles.len() / max_tris;
        let sampled = self
            .triangles
            .iter()
            .step_by(step.max(1))
            .copied()
            .collect();
        Self { triangles: sampled }
    }

    pub fn analyze(&self, critical_overhang_angle_deg: f64) -> MeshAnalysis {
        let bounds = self.bounds();
        let height_mm = bounds.size_mm.z.max(0.01);
        let footprint_area_mm2 = (bounds.size_mm.x * bounds.size_mm.y).max(0.01);

        // Signed tetrahedron volume (in mm³ -> cm³).
        let mut signed_vol_mm3 = 0.0;
        let mut overhang_area_mm2 = 0.0;
        let mut overhang_face_count = 0usize;
        // Overhang threshold: downward normal angle from horizontal < critical_angle
        // <=> n.z < -sin(critical_angle).
        let nz_threshold = -critical_overhang_angle_deg.to_radians().sin();

        for t in &self.triangles {
            signed_vol_mm3 += t.a.dot(t.b.cross(t.c)) / 6.0;
            let n = t.normal();
            if n.z < nz_threshold {
                overhang_area_mm2 += t.area();
                overhang_face_count += 1;
            }
        }
        let volume_cm3 = (signed_vol_mm3.abs() / 1000.0).max(0.001);

        // Approximate peak cross-section area across sampled Z slices.
        // For high-poly sculpted meshes (> 30k tris), use 20 slices on a single-pass bucketed check.
        let slices = if self.triangles.len() > 30_000 { 20usize } else { 40usize };
        let mut slice_sums = vec![0.0_f64; slices];
        let dz_inv = slices as f64 / height_mm;

        for t in &self.triangles {
            let z_min = t.a.z.min(t.b.z).min(t.c.z);
            let z_max = t.a.z.max(t.b.z).max(t.c.z);
            let i_start = (((z_min - bounds.min.z) * dz_inv).floor() as isize).clamp(1, slices as isize - 1) as usize;
            let i_end = (((z_max - bounds.min.z) * dz_inv).ceil() as isize).clamp(1, slices as isize - 1) as usize;
            let n = t.normal();
            let tx = -n.y;
            let ty = n.x;
            for (i, slot) in slice_sums.iter_mut().enumerate().take(i_end + 1).skip(i_start) {
                let z = bounds.min.z + (height_mm * i as f64) / slices as f64;
                if let Some(contrib) = triangle_slice_shoelace(t, n, tx, ty, z) {
                    *slot += contrib;
                }
            }
        }

        let mut max_area_mm2 = 0.0;
        let mut max_area_z_mm = bounds.min.z;
        for (i, sum) in slice_sums.iter().enumerate().skip(1) {
            let area = (0.5 * sum).abs();
            if area > max_area_mm2 {
                max_area_mm2 = area;
                max_area_z_mm = bounds.min.z + (height_mm * i as f64) / slices as f64;
            }
        }
        if max_area_mm2 < 1e-3 {
            // Fallback for open/thin shells where Green's theorem cancels out.
            max_area_mm2 = (bounds.size_mm.x * bounds.size_mm.y * 0.35).max(1.0);
        }

        MeshAnalysis {
            triangle_count: self.triangles.len(),
            bounds,
            volume_cm3: round2(volume_cm3),
            max_area_mm2: round2(max_area_mm2),
            max_area_z_mm: round2(max_area_z_mm),
            height_mm: round2(height_mm),
            overhang_area_mm2: round2(overhang_area_mm2),
            overhang_face_count,
            footprint_area_mm2: round2(footprint_area_mm2),
        }
    }
}

/// Single-triangle shoelace contribution at plane Z.
fn triangle_slice_shoelace(t: &Triangle, n: Vec3, tx: f64, ty: f64, z: f64) -> Option<f64> {
    let mut pts = [(0.0_f64, 0.0_f64); 2];
    let mut count = 0usize;
    for (p0, p1) in [(t.a, t.b), (t.b, t.c), (t.c, t.a)] {
        let d0 = p0.z - z;
        let d1 = p1.z - z;
        if ((d0 < 0.0 && d1 >= 0.0) || (d0 >= 0.0 && d1 < 0.0)) && count < 2 {
            let frac = d0 / (d0 - d1);
            pts[count] = (p0.x + frac * (p1.x - p0.x), p0.y + frac * (p1.y - p0.y));
            count += 1;
        }
    }
    if count == 2 {
        let (p, q) = if n.z >= 0.0 {
            (pts[0], pts[1])
        } else {
            (pts[1], pts[0])
        };
        let dot = (q.0 - p.0) * tx + (q.1 - p.1) * ty;
        let (a, b) = if dot >= 0.0 { (p, q) } else { (q, p) };
        Some(a.0 * b.1 - b.0 * a.1)
    } else {
        None
    }
}

fn read_vec3_le(bytes: &[u8], off: usize) -> Result<Vec3, MeshError> {
    let slice = bytes
        .get(off..off + 12)
        .ok_or_else(|| MeshError::InvalidBinary("truncated vertex data".into()))?;
    let x = f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as f64;
    let y = f32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]) as f64;
    let z = f32::from_le_bytes([slice[8], slice[9], slice[10], slice[11]]) as f64;
    Ok(Vec3::new(x, y, z))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
