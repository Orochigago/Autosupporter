use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::engine::{EngineError, TriangulationEngine};
use crate::core::mesh::{Mesh, MeshAnalysis, MeshError};
use crate::core::models::{MeshMetrics, TriangulationRequest, TriangulationResult};
use crate::core::orient::{find_best_orientation_semantic, OrientOptions};
use crate::core::support_mesh::build_supported_model_mesh;
use crate::core::supports::{
    apply_calibration_to_success_score, detect_islands_for_mesh, generate_supports,
    DetectedIsland, GeneratedSupports, DEFAULT_RAFT_CLEARANCE_MM,
    MULTI_PLATE_RAFT_CLEARANCE_MM,
};

#[derive(Debug, Error)]
pub enum PlateError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Mesh(#[from] MeshError),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("model '{0}' not found on plate")]
    ModelNotFound(String),
    #[error("plate has no models to export")]
    EmptyPlate,
}

fn default_scale() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlateModel {
    pub id: String,
    pub name: String,
    pub stl_filename: String,
    pub offset_x_mm: f64,
    pub offset_y_mm: f64,
    pub rx_deg: f64,
    pub ry_deg: f64,
    #[serde(default)]
    pub rz_deg: f64,
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default)]
    pub mirror_x: bool,
    #[serde(default)]
    pub manual_orientation: bool,
    pub z_lift_mm: f64,
    pub baseline_max_area_mm2: f64,
    pub baseline_overhang_area_mm2: f64,
    pub analysis: MeshAnalysis,
    pub supports: Option<GeneratedSupports>,
    #[serde(default)]
    pub islands: Vec<DetectedIsland>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModelTransformPatch {
    pub offset_x_mm: Option<f64>,
    pub offset_y_mm: Option<f64>,
    pub rx_deg: Option<f64>,
    pub ry_deg: Option<f64>,
    pub rz_deg: Option<f64>,
    pub scale: Option<f64>,
    pub mirror_x: Option<bool>,
    pub auto_orient_now: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlateSettings {
    pub printer_id: String,
    pub resin_id: String,
    pub ambient_temp_c: f64,
    pub layer_height_mm: f64,
    pub k_macchina: f64,
    pub vat_preheated: bool,
    pub auto_orient: bool,
    pub auto_supports: bool,
}

impl Default for PlateSettings {
    fn default() -> Self {
        Self {
            printer_id: "elegoo_saturn_4_ultra_16k".to_string(),
            resin_id: "anycubic_water_wash_abs_like_3_0".to_string(),
            ambient_temp_c: 22.0,
            layer_height_mm: 0.05,
            k_macchina: 1.12,
            vat_preheated: false,
            auto_orient: true,
            auto_supports: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlateState {
    pub next_seq: u64,
    pub settings: PlateSettings,
    pub models: Vec<PlateModel>,
    pub last_triangulation: Option<TriangulationResult>,
}

impl Default for PlateState {
    fn default() -> Self {
        Self {
            next_seq: 1,
            settings: PlateSettings::default(),
            models: Vec::new(),
            last_triangulation: None,
        }
    }
}

pub struct PlateStore {
    state_path: PathBuf,
    uploads_dir: PathBuf,
    pub state: PlateState,
}

impl PlateStore {
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Self, PlateError> {
        let dir = data_dir.as_ref();
        let uploads_dir = dir.join("uploads");
        fs::create_dir_all(&uploads_dir)?;
        let state_path = dir.join("plate_state.json");
        let state = if state_path.exists() {
            let raw = fs::read_to_string(&state_path)?;
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            PlateState::default()
        };
        Ok(Self {
            state_path,
            uploads_dir,
            state,
        })
    }

    pub fn save(&self) -> Result<(), PlateError> {
        let raw = serde_json::to_string_pretty(&self.state)?;
        fs::write(&self.state_path, raw)?;
        Ok(())
    }

    pub fn model_stl_path(&self, id: &str) -> Result<PathBuf, PlateError> {
        let model = self
            .state
            .models
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| PlateError::ModelNotFound(id.to_string()))?;
        Ok(self.uploads_dir.join(&model.stl_filename))
    }

    pub fn raw_stl_path(&self, filename: &str) -> PathBuf {
        self.uploads_dir.join(format!("raw_{filename}"))
    }

    pub fn add_model(
        &mut self,
        name: String,
        stl_bytes: &[u8],
        engine: &TriangulationEngine,
    ) -> Result<PlateModel, PlateError> {
        // Validate STL bytes up front before persisting.
        let raw_mesh = Mesh::from_stl_bytes(stl_bytes)?;
        let id = format!("model_{}", self.state.next_seq);
        self.state.next_seq += 1;
        let stl_filename = format!("{id}.stl");

        fs::write(self.raw_stl_path(&stl_filename), stl_bytes)?;

        let placeholder_analysis = raw_mesh.decimated_for_search(2_000).analyze(38.0);
        let model = PlateModel {
            id,
            name,
            stl_filename,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
            rx_deg: 0.0,
            ry_deg: 0.0,
            rz_deg: 0.0,
            scale: 1.0,
            mirror_x: false,
            manual_orientation: false,
            z_lift_mm: if self.state.settings.auto_supports {
                DEFAULT_RAFT_CLEARANCE_MM
            } else {
                0.0
            },
            baseline_max_area_mm2: placeholder_analysis.max_area_mm2,
            baseline_overhang_area_mm2: placeholder_analysis.overhang_area_mm2,
            analysis: placeholder_analysis,
            supports: None,
            islands: Vec::new(),
        };
        self.state.models.push(model);
        self.auto_arrange(engine)?;
        self.recompute_all(engine)?;
        self.save()?;
        Ok(self.state.models.last().cloned().expect("just pushed"))
    }

    pub fn transform_model(
        &mut self,
        id: &str,
        patch: ModelTransformPatch,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        let model = self
            .state
            .models
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| PlateError::ModelNotFound(id.to_string()))?;

        let mut geometry_changed = false;
        if let Some(x) = patch.offset_x_mm.filter(|v| v.is_finite()) {
            model.offset_x_mm = round2(x);
        }
        if let Some(y) = patch.offset_y_mm.filter(|v| v.is_finite()) {
            model.offset_y_mm = round2(y);
        }
        if let Some(rx) = patch.rx_deg.filter(|v| v.is_finite()) {
            model.rx_deg = round2(rx);
            model.manual_orientation = true;
            geometry_changed = true;
        }
        if let Some(ry) = patch.ry_deg.filter(|v| v.is_finite()) {
            model.ry_deg = round2(ry);
            model.manual_orientation = true;
            geometry_changed = true;
        }
        if let Some(rz) = patch.rz_deg.filter(|v| v.is_finite()) {
            model.rz_deg = round2(rz);
            geometry_changed = true;
        }
        if let Some(scale) = patch.scale.filter(|v| v.is_finite() && *v >= 0.1 && *v <= 5.0) {
            model.scale = round2(scale);
            geometry_changed = true;
        }
        if let Some(mirror) = patch.mirror_x {
            model.mirror_x = mirror;
            geometry_changed = true;
        }
        if patch.auto_orient_now == Some(true) {
            model.manual_orientation = false;
            geometry_changed = true;
        }

        // Clamp X/Y inside printer build plate bounds so models stay printable.
        if let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) {
            if let Some(m) = self.state.models.iter_mut().find(|m| m.id == id) {
                let half_x = printer.build_volume_mm.x * 0.5;
                let half_y = printer.build_volume_mm.y * 0.5;
                m.offset_x_mm = round2(m.offset_x_mm.clamp(-half_x, half_x));
                m.offset_y_mm = round2(m.offset_y_mm.clamp(-half_y, half_y));
            }
        }

        if geometry_changed {
            self.recompute_all(engine)?;
        }
        self.save()?;
        Ok(())
    }

    pub fn duplicate_model(
        &mut self,
        id: &str,
        engine: &TriangulationEngine,
    ) -> Result<PlateModel, PlateError> {
        let orig = self
            .state
            .models
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or_else(|| PlateError::ModelNotFound(id.to_string()))?;

        let raw_bytes = fs::read(self.raw_stl_path(&orig.stl_filename))?;
        let new_id = format!("model_{}", self.state.next_seq);
        self.state.next_seq += 1;
        let new_stl = format!("{new_id}.stl");
        fs::write(self.raw_stl_path(&new_stl), &raw_bytes)?;

        let mut clone = orig;
        clone.id = new_id;
        clone.stl_filename = new_stl;
        clone.name = format!("{} (copia)", clone.name);
        self.state.models.push(clone);
        self.auto_arrange(engine)?;
        self.recompute_all(engine)?;
        self.save()?;
        Ok(self.state.models.last().cloned().expect("just pushed"))
    }

    pub fn arrange_plate(&mut self, engine: &TriangulationEngine) -> Result<(), PlateError> {
        self.auto_arrange(engine)?;
        self.save()?;
        Ok(())
    }

    pub fn remove_model(&mut self, id: &str, engine: &TriangulationEngine) -> Result<(), PlateError> {
        let idx = self
            .state
            .models
            .iter()
            .position(|m| m.id == id)
            .ok_or_else(|| PlateError::ModelNotFound(id.to_string()))?;
        let removed = self.state.models.remove(idx);
        let _ = fs::remove_file(self.uploads_dir.join(&removed.stl_filename));
        let _ = fs::remove_file(self.raw_stl_path(&removed.stl_filename));
        self.auto_arrange(engine)?;
        self.recompute_all(engine)?;
        self.save()?;
        Ok(())
    }

    pub fn update_settings(
        &mut self,
        settings: PlateSettings,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        let auto_orient_toggled_on = settings.auto_orient && !self.state.settings.auto_orient;
        self.state.settings = settings;
        if auto_orient_toggled_on {
            for m in &mut self.state.models {
                m.manual_orientation = false;
            }
        }
        self.recompute_all(engine)?;
        self.save()?;
        Ok(())
    }

    /// Packs models cleanly along a centered grid on the active printer build plate.
    fn auto_arrange(&mut self, engine: &TriangulationEngine) -> Result<(), PlateError> {
        let count = self.state.models.len();
        if count == 0 {
            return Ok(());
        }
        if count == 1 {
            self.state.models[0].offset_x_mm = 0.0;
            self.state.models[0].offset_y_mm = 0.0;
            return Ok(());
        }
        let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) else {
            return Ok(());
        };
        let cols = (count as f64).sqrt().ceil() as usize;
        let rows = (count as f64 / cols as f64).ceil() as usize;
        let spacing_x = (printer.build_volume_mm.x * 0.72) / cols.max(1) as f64;
        let spacing_y = (printer.build_volume_mm.y * 0.72) / rows.max(1) as f64;

        for (i, m) in self.state.models.iter_mut().enumerate() {
            let r = i / cols;
            let c = i % cols;
            m.offset_x_mm = round2((c as f64 - (cols - 1) as f64 * 0.5) * spacing_x);
            m.offset_y_mm = round2((r as f64 - (rows - 1) as f64 * 0.5) * spacing_y);
        }
        Ok(())
    }

    /// Re-orients (when auto_orient is on and not manually overridden), re-runs physics triangulation
    /// across the full plate, and regenerates 3D supports (when auto_supports is on).
    pub fn recompute_all(&mut self, engine: &TriangulationEngine) -> Result<(), PlateError> {
        if self.state.models.is_empty() {
            self.state.last_triangulation = None;
            return Ok(());
        }

        let is_multi_plate = self.state.models.len() > 1;
        let crit_angle = if is_multi_plate { 33.0 } else { 36.0 };
        let z_lift = if self.state.settings.auto_supports {
            if is_multi_plate {
                MULTI_PLATE_RAFT_CLEARANCE_MM
            } else {
                DEFAULT_RAFT_CLEARANCE_MM
            }
        } else {
            0.0
        };

        let (px_um, py_um) = engine
            .db()
            .find_printer(&self.state.settings.printer_id)
            .map(|p| (p.pixel_xy_um.x, p.pixel_xy_um.y))
            .unwrap_or((14.0, 19.0));
        let orient_opts = OrientOptions {
            pixel_x_um: px_um,
            pixel_y_um: py_um,
            layer_height_mm: self.state.settings.layer_height_mm,
            critical_overhang_angle_deg: crit_angle,
            allow_inversion: false,
        };

        let uploads_dir = self.uploads_dir.clone();
        let mut loaded_meshes: Vec<(usize, Mesh)> = Vec::with_capacity(self.state.models.len());

        for (idx, m) in self.state.models.iter_mut().enumerate() {
            let raw_path = uploads_dir.join(format!("raw_{}", m.stl_filename));
            if !raw_path.exists() {
                continue;
            }
            let bytes = fs::read(&raw_path)?;
            let raw_mesh = Mesh::from_stl_bytes(&bytes)?;
            let scaled_base = raw_mesh.transformed(m.scale, m.mirror_x, 0.0, 0.0, 0.0, 0.0);

            let (rx, ry, rz, base_area, base_overhang) =
                if self.state.settings.auto_orient && !m.manual_orientation {
                    let o = find_best_orientation_semantic(&scaled_base, &orient_opts);
                    (
                        o.rx_deg,
                        o.ry_deg,
                        m.rz_deg,
                        o.baseline_max_area_mm2,
                        o.baseline_overhang_area_mm2,
                    )
                } else {
                    let a = scaled_base.decimated_for_search(8_000).analyze(crit_angle);
                    (
                        m.rx_deg,
                        m.ry_deg,
                        m.rz_deg,
                        a.max_area_mm2,
                        a.overhang_area_mm2,
                    )
                };

            let floor_mesh = raw_mesh.transformed(m.scale, m.mirror_x, rx, ry, rz, 0.0);
            let analysis = floor_mesh.analyze(crit_angle);
            let lifted_mesh = floor_mesh.oriented(0.0, 0.0, z_lift);
            fs::write(uploads_dir.join(&m.stl_filename), lifted_mesh.to_binary_stl())?;

            m.rx_deg = rx;
            m.ry_deg = ry;
            m.rz_deg = rz;
            m.z_lift_mm = z_lift;
            m.baseline_max_area_mm2 = base_area;
            m.baseline_overhang_area_mm2 = base_overhang;
            m.analysis = analysis;
            loaded_meshes.push((idx, floor_mesh));
        }

        let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) else {
            return Err(PlateError::Engine(EngineError::UnknownPrinter(
                self.state.settings.printer_id.clone(),
            )));
        };
        let plate_area = printer.build_volume_mm.x * printer.build_volume_mm.y;

        let total_volume_cm3: f64 = self
            .state
            .models
            .iter()
            .map(|m| m.analysis.volume_cm3)
            .sum::<f64>()
            .max(0.01);
        let total_area_mm2: f64 = self
            .state
            .models
            .iter()
            .map(|m| m.analysis.max_area_mm2)
            .sum::<f64>()
            .clamp(1.0, plate_area);
        let max_height_mm: f64 = self
            .state
            .models
            .iter()
            .map(|m| m.analysis.height_mm + m.z_lift_mm)
            .fold(0.0_f64, f64::max)
            .clamp(0.1, printer.build_volume_mm.z);

        let req = TriangulationRequest {
            printer_id: self.state.settings.printer_id.clone(),
            resin_id: self.state.settings.resin_id.clone(),
            ambient_temp_c: self.state.settings.ambient_temp_c,
            layer_height_mm: self.state.settings.layer_height_mm,
            k_macchina: self.state.settings.k_macchina,
            pigment_factor: None,
            vat_preheated: self.state.settings.vat_preheated,
            mesh: MeshMetrics {
                volume_cm3: round2(total_volume_cm3),
                max_area_mm2: round2(total_area_mm2),
                height_mm: round2(max_height_mm),
                is_multi_plate,
                has_enclosed_cavities: false,
            },
        };

        let result = engine.triangulate(&req)?;
        let support_preset = result.supports.clone();

        for m in &mut self.state.models {
            m.supports = None;
            m.islands.clear();
        }
        if self.state.settings.auto_supports {
            for (idx, floor_mesh) in loaded_meshes {
                let mut best_rx = self.state.models[idx].rx_deg;
                let mut best_ry = self.state.models[idx].ry_deg;
                let mut best_floor = floor_mesh;
                let mut best_sup = generate_supports(&best_floor, &support_preset, z_lift);
                apply_calibration_to_success_score(&mut best_sup, self.state.settings.k_macchina);

                // If < 80% at initial orientation, automatically try alternative upper-hemisphere
                // orientations and support strategies until >= 80% is achieved.
                if best_sup.counts.success_probability_pct < 80.0 {
                    const ALT_ORIENTATIONS: &[(f64, f64)] = &[
                        (-25.0, 0.0),
                        (-35.0, 0.0),
                        (0.0, -25.0),
                        (0.0, -35.0),
                        (-25.0, -20.0),
                        (-25.0, 20.0),
                        (25.0, 0.0),
                        (0.0, 25.0),
                        (-15.0, -30.0),
                        (-15.0, 30.0),
                        (30.0, -20.0),
                        (30.0, 20.0),
                        (-40.0, 0.0),
                        (0.0, -40.0),
                        (0.0, 0.0),
                    ];
                    let raw_path = self.raw_stl_path(&self.state.models[idx].stl_filename);
                    if let Ok(raw_bytes) = fs::read(&raw_path) {
                        if let Ok(raw_mesh) = Mesh::from_stl_bytes(&raw_bytes) {
                            let scale = self.state.models[idx].scale;
                            let mirror_x = self.state.models[idx].mirror_x;
                            let rz = self.state.models[idx].rz_deg;
                            let orig_rx = best_rx;
                            let orig_ry = best_ry;
                            let mut changed = false;

                            for &(alt_rx, alt_ry) in ALT_ORIENTATIONS {
                                if (alt_rx - orig_rx).abs() < 3.0 && (alt_ry - orig_ry).abs() < 3.0 {
                                    continue;
                                }
                                let alt_floor = raw_mesh.transformed(scale, mirror_x, alt_rx, alt_ry, rz, 0.0);
                                let mut alt_sup = generate_supports(&alt_floor, &support_preset, z_lift);
                                apply_calibration_to_success_score(&mut alt_sup, self.state.settings.k_macchina);
                                if alt_sup.counts.success_probability_pct > best_sup.counts.success_probability_pct {
                                    best_rx = alt_rx;
                                    best_ry = alt_ry;
                                    best_floor = alt_floor;
                                    best_sup = alt_sup;
                                    changed = true;
                                }
                                if best_sup.counts.success_probability_pct >= 80.0 {
                                    break;
                                }
                            }

                            if changed {
                                let lifted = best_floor.oriented(0.0, 0.0, z_lift);
                                fs::write(
                                    uploads_dir.join(&self.state.models[idx].stl_filename),
                                    lifted.to_binary_stl(),
                                )?;
                                self.state.models[idx].rx_deg = best_rx;
                                self.state.models[idx].ry_deg = best_ry;
                                self.state.models[idx].analysis = best_floor.analyze(crit_angle);
                            }
                        }
                    }
                }

                self.state.models[idx].islands = best_sup.islands.clone();
                self.state.models[idx].supports = Some(best_sup);
            }
        } else {
            for (idx, floor_mesh) in loaded_meshes {
                self.state.models[idx].islands = detect_islands_for_mesh(&floor_mesh, z_lift);
            }
        }

        self.state.last_triangulation = Some(result);
        Ok(())
    }

    /// Merges all oriented/lifted models and their generated 3D support structures into a single STL.
    pub fn build_supported_plate_mesh(&self) -> Result<(Mesh, TriangulationResult), PlateError> {
        if self.state.models.is_empty() {
            return Err(PlateError::EmptyPlate);
        }
        let tri = self
            .state
            .last_triangulation
            .clone()
            .ok_or(PlateError::EmptyPlate)?;

        let mut merged_tris = Vec::new();
        for m in &self.state.models {
            let stl_path = self.uploads_dir.join(&m.stl_filename);
            let bytes = fs::read(&stl_path)?;
            let lifted_mesh = Mesh::from_stl_bytes(&bytes)?;
            let combined = if let Some(sup) = &m.supports {
                build_supported_model_mesh(&lifted_mesh, sup)
            } else {
                lifted_mesh
            };
            for t in combined.triangles {
                merged_tris.push(t.translate(m.offset_x_mm, m.offset_y_mm, 0.0));
            }
        }
        Ok((Mesh { triangles: merged_tris }, tri))
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
