use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::calibration::CalibrationState;
use crate::core::engine::{EngineError, TriangulationEngine};
use crate::core::mesh::{Mesh, MeshAnalysis, MeshError};
use crate::core::models::{
    MeshMetrics, PrinterSpec, ResinColor, TriangulationRequest, TriangulationResult,
};
use crate::core::orient::{find_best_orientation_semantic, OrientOptions};
use crate::core::support_mesh::build_supported_model_mesh;
use crate::core::supports::{
    apply_calibration_to_success_score, detect_islands_for_mesh, generate_supports,
    DetectedIsland, GeneratedSupports, DEFAULT_RAFT_CLEARANCE_MM,
    MULTI_PLATE_RAFT_CLEARANCE_MM,
};

const INTER_MODEL_GAP_MM: f64 = 2.0;
const PROJECTED_RAFT_MARGIN_MM: f64 = 2.5;
const REFERENCE_MINI_FOOTPRINT_MM: [f64; 2] = [34.0, 34.0];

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
    #[error("{0} model(s) exceed the build plate bounds; remove or rearrange them before exporting")]
    OverflowOnPlate(usize),
}

fn default_scale() -> f64 {
    1.0
}

fn default_true() -> bool {
    true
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
    #[serde(default)]
    pub footprint_width_mm: f64,
    #[serde(default)]
    pub footprint_depth_mm: f64,
    #[serde(default = "default_true")]
    pub in_bounds: bool,
    #[serde(default)]
    pub collides_other: bool,
    pub analysis: MeshAnalysis,
    pub supports: Option<GeneratedSupports>,
    #[serde(default)]
    pub islands: Vec<DetectedIsland>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlateCapacity {
    pub plate_x_mm: f64,
    pub plate_y_mm: f64,
    pub plate_z_mm: f64,
    pub usable_x_mm: f64,
    pub usable_y_mm: f64,
    pub models_on_plate: usize,
    pub models_fitting: usize,
    pub overflow_count: usize,
    pub max_supported_miniatures: usize,
    pub reference_footprint_mm: [f64; 2],
    pub utilization_pct: f64,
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
    #[serde(default)]
    pub color_override: Option<ResinColor>,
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
            printer_id: "elegoo_saturn_4_ultra_12k".to_string(),
            resin_id: "anycubic_water_wash_abs_like_3_0".to_string(),
            color_override: None,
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
    #[serde(default)]
    pub capacity: PlateCapacity,
}

impl Default for PlateState {
    fn default() -> Self {
        Self {
            next_seq: 1,
            settings: PlateSettings::default(),
            models: Vec::new(),
            last_triangulation: None,
            capacity: PlateCapacity::default(),
        }
    }
}

pub struct PlateStore {
    state_path: PathBuf,
    calibrations_path: PathBuf,
    uploads_dir: PathBuf,
    pub state: PlateState,
    calibrations: HashMap<String, CalibrationState>,
}

impl PlateStore {
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Self, PlateError> {
        let dir = data_dir.as_ref();
        let uploads_dir = dir.join("uploads");
        fs::create_dir_all(&uploads_dir)?;
        let state_path = dir.join("plate_state.json");
        let calibrations_path = dir.join("calibrations.json");
        let state = if state_path.exists() {
            let raw = fs::read_to_string(&state_path)?;
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            PlateState::default()
        };
        let calibrations = if calibrations_path.exists() {
            let raw = fs::read_to_string(&calibrations_path).unwrap_or_default();
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            HashMap::new()
        };
        Ok(Self {
            state_path,
            calibrations_path,
            uploads_dir,
            state,
            calibrations,
        })
    }

    pub fn save(&self) -> Result<(), PlateError> {
        let raw = serde_json::to_string_pretty(&self.state)?;
        fs::write(&self.state_path, raw)?;
        Ok(())
    }

    pub fn save_calibration(&mut self, cal: CalibrationState) -> Result<(), PlateError> {
        let key = format!("{}:{}", cal.printer_id, cal.resin_id);
        self.calibrations.insert(key, cal);
        let raw = serde_json::to_string_pretty(&self.calibrations)?;
        fs::write(&self.calibrations_path, raw)?;
        Ok(())
    }

    pub fn saved_k_macchina(&self, printer_id: &str, resin_id: &str) -> f64 {
        let key = format!("{printer_id}:{resin_id}");
        if let Some(cal) = self.calibrations.get(&key) {
            return cal.k_macchina;
        }
        if matches!(
            printer_id,
            "elegoo_saturn_4_ultra_12k" | "elegoo_saturn_4_ultra_16k"
        ) && resin_id == "anycubic_water_wash_abs_like_3_0"
        {
            1.12
        } else {
            1.0
        }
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
            footprint_width_mm: round2(placeholder_analysis.bounds.size_mm.x + 2.0 * PROJECTED_RAFT_MARGIN_MM),
            footprint_depth_mm: round2(placeholder_analysis.bounds.size_mm.y + 2.0 * PROJECTED_RAFT_MARGIN_MM),
            in_bounds: true,
            collides_other: false,
            analysis: placeholder_analysis,
            supports: None,
            islands: Vec::new(),
        };
        self.state.models.push(model);
        self.recompute_all(engine)?;
        self.auto_arrange(engine)?;
        self.refresh_capacity_and_collisions(engine);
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

        if geometry_changed {
            self.recompute_all(engine)?;
        }
        self.refresh_capacity_and_collisions(engine);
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
        let lifted_bytes = fs::read(self.uploads_dir.join(&orig.stl_filename)).unwrap_or_else(|_| raw_bytes.clone());
        let new_id = format!("model_{}", self.state.next_seq);
        self.state.next_seq += 1;
        let new_stl = format!("{new_id}.stl");
        fs::write(self.raw_stl_path(&new_stl), &raw_bytes)?;
        fs::write(self.uploads_dir.join(&new_stl), &lifted_bytes)?;

        let mut clone = orig;
        clone.id = new_id;
        clone.stl_filename = new_stl;
        clone.name = format!("{} (copia)", clone.name);
        self.state.models.push(clone);
        self.auto_arrange(engine)?;
        self.refresh_global_triangulation_only(engine)?;
        self.refresh_capacity_and_collisions(engine);
        self.save()?;
        Ok(self.state.models.last().cloned().expect("just pushed"))
    }

    /// Clones a model (reusing its computed oriented mesh & supports) to fill the active printer plate.
    pub fn fill_plate_with_selected(
        &mut self,
        id: &str,
        max_copies: Option<usize>,
        engine: &TriangulationEngine,
    ) -> Result<usize, PlateError> {
        let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) else {
            return Err(PlateError::Engine(EngineError::UnknownPrinter(
                self.state.settings.printer_id.clone(),
            )));
        };
        let orig = self
            .state
            .models
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or_else(|| PlateError::ModelNotFound(id.to_string()))?;

        let fp = [
            orig.footprint_width_mm.max(REFERENCE_MINI_FOOTPRINT_MM[0]),
            orig.footprint_depth_mm.max(REFERENCE_MINI_FOOTPRINT_MM[1]),
        ];
        let cap = compute_max_miniatures(printer, fp);
        let desired_total = max_copies.unwrap_or(cap).clamp(1, cap.max(1));
        let existing = self.state.models.len();
        if desired_total <= existing {
            self.auto_arrange(engine)?;
            self.refresh_capacity_and_collisions(engine);
            self.save()?;
            return Ok(0);
        }

        let to_add = (desired_total - existing).min(36);
        let raw_bytes = fs::read(self.raw_stl_path(&orig.stl_filename))?;
        let lifted_bytes =
            fs::read(self.uploads_dir.join(&orig.stl_filename)).unwrap_or_else(|_| raw_bytes.clone());

        for n in 1..=to_add {
            let new_id = format!("model_{}", self.state.next_seq);
            self.state.next_seq += 1;
            let new_stl = format!("{new_id}.stl");
            fs::write(self.raw_stl_path(&new_stl), &raw_bytes)?;
            fs::write(self.uploads_dir.join(&new_stl), &lifted_bytes)?;

            let mut clone = orig.clone();
            clone.id = new_id;
            clone.stl_filename = new_stl;
            clone.name = format!("{} #{}", orig.name, existing + n);
            self.state.models.push(clone);
        }

        self.auto_arrange(engine)?;
        self.refresh_global_triangulation_only(engine)?;
        self.refresh_capacity_and_collisions(engine);
        self.save()?;
        Ok(to_add)
    }

    pub fn arrange_plate(&mut self, engine: &TriangulationEngine) -> Result<(), PlateError> {
        self.auto_arrange(engine)?;
        self.refresh_capacity_and_collisions(engine);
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
        self.refresh_capacity_and_collisions(engine);
        self.save()?;
        Ok(())
    }

    pub fn update_settings(
        &mut self,
        mut settings: PlateSettings,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        let combo_changed = settings.printer_id != self.state.settings.printer_id
            || settings.resin_id != self.state.settings.resin_id;
        let k_manually_edited = (settings.k_macchina - self.state.settings.k_macchina).abs() > 0.005;
        if combo_changed && !k_manually_edited {
            settings.k_macchina = self.saved_k_macchina(&settings.printer_id, &settings.resin_id);
        }

        let auto_orient_toggled_on = settings.auto_orient && !self.state.settings.auto_orient;
        self.state.settings = settings;
        if auto_orient_toggled_on {
            for m in &mut self.state.models {
                m.manual_orientation = false;
            }
        }
        self.recompute_all(engine)?;
        if combo_changed {
            self.auto_arrange(engine)?;
        }
        self.refresh_capacity_and_collisions(engine);
        self.save()?;
        Ok(())
    }

    /// 2D shelf bin-packer using actual supported XY footprints (model + supports + raft).
    /// Models that exceed the active build plate are cleanly placed in an overflow lane outside -Y
    /// and flagged `in_bounds = false` without deleting user work.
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
        let usable_w = (printer.build_volume_mm.x - 2.0 * printer.safe_margin_mm).max(10.0);
        let usable_d = (printer.build_volume_mm.y - 2.0 * printer.safe_margin_mm).max(10.0);

        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|&a, &b| {
            let da = model_footprint(&self.state.models[a]).1;
            let db = model_footprint(&self.state.models[b]).1;
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut rows: Vec<(f64, Vec<(usize, f64, f64)>)> = Vec::new();
        let mut curr_row: Vec<(usize, f64, f64)> = Vec::new();
        let mut curr_w = 0.0_f64;
        let mut curr_h = 0.0_f64;

        for idx in order {
            let (w, d) = model_footprint(&self.state.models[idx]);
            let need_w = if curr_row.is_empty() {
                w
            } else {
                curr_w + INTER_MODEL_GAP_MM + w
            };
            if !curr_row.is_empty() && need_w > usable_w {
                rows.push((curr_h, std::mem::take(&mut curr_row)));
                curr_w = w;
                curr_h = d;
                curr_row.push((idx, w, d));
            } else {
                curr_w = need_w;
                curr_h = curr_h.max(d);
                curr_row.push((idx, w, d));
            }
        }
        if !curr_row.is_empty() {
            rows.push((curr_h, curr_row));
        }

        // Split rows into fitting vs overflow rows against usable_d
        let mut fitting_rows = Vec::new();
        let mut overflow_items = Vec::new();
        let mut used_d = 0.0_f64;
        for (rh, items) in rows {
            let next_d = if fitting_rows.is_empty() {
                rh
            } else {
                used_d + INTER_MODEL_GAP_MM + rh
            };
            if fitting_rows.is_empty() && items.len() == 1 && items[0].1 <= usable_w && items[0].2 <= usable_d {
                used_d = rh;
                fitting_rows.push((rh, items));
            } else if next_d <= usable_d && items.iter().all(|it| it.1 <= usable_w) {
                used_d = next_d;
                fitting_rows.push((rh, items));
            } else {
                overflow_items.extend(items);
            }
        }

        let mut cursor_y = used_d * 0.5;
        for (rh, items) in fitting_rows {
            let row_w: f64 = items.iter().map(|it| it.1).sum::<f64>()
                + INTER_MODEL_GAP_MM * (items.len().saturating_sub(1) as f64);
            let mut cursor_x = -row_w * 0.5;
            let center_y = cursor_y - rh * 0.5;
            for (idx, w, _) in items {
                let m = &mut self.state.models[idx];
                m.offset_x_mm = round2(cursor_x + w * 0.5);
                m.offset_y_mm = round2(center_y);
                cursor_x += w + INTER_MODEL_GAP_MM;
            }
            cursor_y -= rh + INTER_MODEL_GAP_MM;
        }

        // Place any overflow items neatly outside the front (-Y) edge of the plate
        if !overflow_items.is_empty() {
            let ov_w: f64 = overflow_items.iter().map(|it| it.1).sum::<f64>()
                + INTER_MODEL_GAP_MM * (overflow_items.len().saturating_sub(1) as f64);
            let mut cursor_x = -ov_w * 0.5;
            let ov_y = -printer.build_volume_mm.y * 0.5 - 24.0;
            for (idx, w, _) in overflow_items {
                let m = &mut self.state.models[idx];
                m.offset_x_mm = round2(cursor_x + w * 0.5);
                m.offset_y_mm = round2(ov_y);
                cursor_x += w + INTER_MODEL_GAP_MM;
            }
        }
        Ok(())
    }

    /// Computes bounds checking, AABB raft collision flags, and plate miniature capacity.
    pub fn refresh_capacity_and_collisions(&mut self, engine: &TriangulationEngine) {
        let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) else {
            return;
        };
        let half_x = (printer.build_volume_mm.x - 2.0 * printer.safe_margin_mm) * 0.5;
        let half_y = (printer.build_volume_mm.y - 2.0 * printer.safe_margin_mm) * 0.5;
        let usable_x = (half_x * 2.0).max(10.0);
        let usable_y = (half_y * 2.0).max(10.0);

        let mut boxes = Vec::with_capacity(self.state.models.len());
        let mut used_area = 0.0_f64;
        let mut overflow_count = 0usize;

        for m in &mut self.state.models {
            let (w, d) = model_footprint(m);
            m.footprint_width_mm = round2(w);
            m.footprint_depth_mm = round2(d);
            let min_x = m.offset_x_mm - w * 0.5;
            let max_x = m.offset_x_mm + w * 0.5;
            let min_y = m.offset_y_mm - d * 0.5;
            let max_y = m.offset_y_mm + d * 0.5;
            let in_bounds = min_x >= -half_x - 0.15
                && max_x <= half_x + 0.15
                && min_y >= -half_y - 0.15
                && max_y <= half_y + 0.15;
            m.in_bounds = in_bounds;
            m.collides_other = false;
            if in_bounds {
                used_area += w * d;
            } else {
                overflow_count += 1;
            }
            boxes.push((min_x, max_x, min_y, max_y));
        }

        for i in 0..boxes.len() {
            for j in (i + 1)..boxes.len() {
                let (ax0, ax1, ay0, ay1) = boxes[i];
                let (bx0, bx1, by0, by1) = boxes[j];
                let overlap_x = ax0 < bx1 && ax1 > bx0;
                let overlap_y = ay0 < by1 && ay1 > by0;
                if overlap_x && overlap_y {
                    self.state.models[i].collides_other = true;
                    self.state.models[j].collides_other = true;
                }
            }
        }

        let ref_fp = if self.state.models.is_empty() {
            REFERENCE_MINI_FOOTPRINT_MM
        } else {
            let avg_w = self
                .state
                .models
                .iter()
                .map(|m| m.footprint_width_mm)
                .sum::<f64>()
                / (self.state.models.len() as f64);
            let avg_d = self
                .state
                .models
                .iter()
                .map(|m| m.footprint_depth_mm)
                .sum::<f64>()
                / (self.state.models.len() as f64);
            [round2(avg_w.max(10.0)), round2(avg_d.max(10.0))]
        };
        let max_supported_miniatures = compute_max_miniatures(printer, ref_fp);

        self.state.capacity = PlateCapacity {
            plate_x_mm: printer.build_volume_mm.x,
            plate_y_mm: printer.build_volume_mm.y,
            plate_z_mm: printer.build_volume_mm.z,
            usable_x_mm: round2(usable_x),
            usable_y_mm: round2(usable_y),
            models_on_plate: self.state.models.len(),
            models_fitting: self.state.models.len().saturating_sub(overflow_count),
            overflow_count,
            max_supported_miniatures,
            reference_footprint_mm: ref_fp,
            utilization_pct: round2(((used_area / (usable_x * usable_y)) * 100.0).min(100.0)),
        };
    }

    pub fn recompute_global_triangulation_if_stale(
        &mut self,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        self.refresh_global_triangulation_only(engine)?;
        self.save()?;
        Ok(())
    }

    fn refresh_global_triangulation_only(
        &mut self,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        if self.state.models.is_empty() {
            self.state.last_triangulation = None;
            return Ok(());
        }
        let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) else {
            return Err(PlateError::Engine(EngineError::UnknownPrinter(
                self.state.settings.printer_id.clone(),
            )));
        };
        let plate_area = printer.build_volume_mm.x * printer.build_volume_mm.y;
        let is_multi_plate = self.state.models.len() > 1;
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
            color_override: self.state.settings.color_override,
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
        self.state.last_triangulation = Some(engine.triangulate(&req)?);
        Ok(())
    }

    /// Pre-triangulates physics for the active printer/resin/color/temp, orients using the
    /// real critical overhang angle, triangulates global plate parameters, and regenerates supports.
    pub fn recompute_all(&mut self, engine: &TriangulationEngine) -> Result<(), PlateError> {
        if self.state.models.is_empty() {
            self.state.last_triangulation = None;
            self.refresh_capacity_and_collisions(engine);
            return Ok(());
        }

        let is_multi_plate = self.state.models.len() > 1;
        let pre_tri_req = TriangulationRequest {
            printer_id: self.state.settings.printer_id.clone(),
            resin_id: self.state.settings.resin_id.clone(),
            color_override: self.state.settings.color_override,
            ambient_temp_c: self.state.settings.ambient_temp_c,
            layer_height_mm: self.state.settings.layer_height_mm,
            k_macchina: self.state.settings.k_macchina,
            pigment_factor: None,
            vat_preheated: self.state.settings.vat_preheated,
            mesh: MeshMetrics {
                volume_cm3: 20.0,
                max_area_mm2: 800.0,
                height_mm: 40.0,
                is_multi_plate,
                has_enclosed_cavities: false,
            },
        };
        let crit_angle = engine
            .triangulate(&pre_tri_req)
            .map(|r| r.supports.critical_overhang_angle_deg)
            .unwrap_or(if is_multi_plate { 33.0 } else { 36.0 });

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

        self.refresh_global_triangulation_only(engine)?;
        let result = self
            .state
            .last_triangulation
            .clone()
            .expect("just computed triangulation");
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

        self.refresh_capacity_and_collisions(engine);
        Ok(())
    }

    /// Merges all oriented/lifted models and their generated 3D support structures into a single STL.
    pub fn build_supported_plate_mesh(&self) -> Result<(Mesh, TriangulationResult), PlateError> {
        if self.state.models.is_empty() {
            return Err(PlateError::EmptyPlate);
        }
        let overflow = self.state.models.iter().filter(|m| !m.in_bounds).count();
        if overflow > 0 {
            return Err(PlateError::OverflowOnPlate(overflow));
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

fn model_footprint(m: &PlateModel) -> (f64, f64) {
    if let Some(sup) = &m.supports {
        let rw = (sup.raft.max_x - sup.raft.min_x).max(0.0);
        let rd = (sup.raft.max_y - sup.raft.min_y).max(0.0);
        (m.analysis.bounds.size_mm.x.max(rw), m.analysis.bounds.size_mm.y.max(rd))
    } else {
        (
            m.analysis.bounds.size_mm.x + 2.0 * PROJECTED_RAFT_MARGIN_MM,
            m.analysis.bounds.size_mm.y + 2.0 * PROJECTED_RAFT_MARGIN_MM,
        )
    }
}

fn compute_max_miniatures(printer: &PrinterSpec, fp: [f64; 2]) -> usize {
    let usable_w = (printer.build_volume_mm.x - 2.0 * printer.safe_margin_mm).max(0.0);
    let usable_d = (printer.build_volume_mm.y - 2.0 * printer.safe_margin_mm).max(0.0);
    let w = fp[0].max(1.0);
    let d = fp[1].max(1.0);
    let g = INTER_MODEL_GAP_MM;
    let fit_a = (((usable_w + g) / (w + g)).floor() as usize)
        * (((usable_d + g) / (d + g)).floor() as usize);
    let fit_b = (((usable_w + g) / (d + g)).floor() as usize)
        * (((usable_d + g) / (w + g)).floor() as usize);
    fit_a.max(fit_b)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
