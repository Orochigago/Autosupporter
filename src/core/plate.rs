use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::calibration::CalibrationState;
use crate::core::engine::{EngineError, TriangulationEngine};
use crate::core::mesh::{Mesh, MeshAnalysis, MeshError};
use crate::core::models::{
    MeshMetrics, PrinterSpec, ResinColor, SupportPreset, TriangulationRequest, TriangulationResult,
};
use crate::core::orient::{find_best_orientation_semantic, OrientOptions};
use crate::core::support_mesh::{
    build_supported_model_mesh, grid_raft_lattice_links, push_grid_raft_lattice, push_raft_link_bar,
    GridRaftLattice, GRID_LATTICE_HOLE_MM, GRID_LATTICE_LINE_MM,
};
use crate::core::supports::{
    apply_calibration_to_success_score, detect_islands_for_mesh, generate_supports,
    refresh_tensile_safety_factor, DetectedIsland, GeneratedSupports, RaftLink,
    DEFAULT_RAFT_CLEARANCE_MM, MULTI_PLATE_RAFT_CLEARANCE_MM,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaftMode {
    #[default]
    Individual,
    Unified,
    Grid,
}

const INTER_MODEL_GAP_MM: f64 = 2.0;
const UNIFIED_RAFT_GAP_MM: f64 = 0.8;
const PROJECTED_RAFT_MARGIN_MM: f64 = 2.5;
const REFERENCE_MINI_FOOTPRINT_MM: [f64; 2] = [34.0, 34.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrangeAnchor {
    #[default]
    Center,
    Side,
    Corner,
}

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
    #[error("Auto-disponi annullato: i modelli supportati ({req_w:.1}×{req_d:.1} mm) strabordano dall'area utile del piatto ({usable_w:.1}×{usable_d:.1} mm).")]
    ArrangeOverflow {
        req_w: f64,
        req_d: f64,
        usable_w: f64,
        usable_d: f64,
    },
}

/// Writes `bytes` to `path` atomically: writes to a temp sibling first, then renames
/// over the destination. Concurrent readers (the served STLs are rewritten on every
/// recompute) never observe a truncated/partial file.
pub fn write_atomic(path: impl AsRef<Path>, bytes: &[u8]) -> Result<(), PlateError> {
    let path = path.as_ref();
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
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
    /// Incremental-recompute cache keys: `prep_key` covers mesh/orientation work,
    /// `compute_key` adds the support preset (so supports regenerate when it changes).
    #[serde(default)]
    pub prep_key: Option<u64>,
    #[serde(default)]
    pub compute_key: Option<u64>,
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
    #[serde(default)]
    pub unified_raft_model_ids: Vec<String>,
    #[serde(default)]
    pub shared_raft_links: Vec<RaftLink>,
    /// Waffle grid raft (square holes) covering the grid area in Grid mode;
    /// emitted as triangles by `push_grid_raft_lattice` on export.
    #[serde(default)]
    pub grid_raft_lattice: Option<GridRaftLattice>,
    #[serde(default)]
    pub raft_mode: RaftMode,
}

impl Default for PlateState {
    fn default() -> Self {
        Self {
            next_seq: 1,
            settings: PlateSettings::default(),
            models: Vec::new(),
            last_triangulation: None,
            capacity: PlateCapacity::default(),
            unified_raft_model_ids: Vec::new(),
            shared_raft_links: Vec::new(),
            grid_raft_lattice: None,
            raft_mode: RaftMode::default(),
        }
    }
}

pub struct PlateStore {
    state_path: PathBuf,
    calibrations_path: PathBuf,
    pub uploads_dir: PathBuf,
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

    /// Rebuilds the transformed floor mesh of a model from its raw STL (no orientation search).
    fn floor_mesh_for(&self, idx: usize) -> Result<Mesh, PlateError> {
        let m = &self.state.models[idx];
        let bytes = fs::read(self.raw_stl_path(&m.stl_filename))?;
        let raw = Mesh::from_stl_bytes(&bytes)?;
        Ok(raw.transformed(m.scale, m.mirror_x, m.rx_deg, m.ry_deg, m.rz_deg, 0.0))
    }

    /// Stores the cache keys from the model's final state (the alt-orientation search
    /// may have changed rx/ry) after its supports/islands have been generated.
    fn store_compute_keys(
        &mut self,
        idx: usize,
        crit_angle: f64,
        z_lift: f64,
        preset: &SupportPreset,
    ) {
        let m = &mut self.state.models[idx];
        m.prep_key = Some(prep_key_for(m, &self.state.settings, crit_angle, z_lift));
        m.compute_key = Some(compute_key_for(m, &self.state.settings, crit_angle, z_lift, preset));
    }

    pub fn add_model(
        &mut self,
        name: String,
        stl_bytes: &[u8],
        engine: &TriangulationEngine,
    ) -> Result<PlateModel, PlateError> {
        // Fallible preparation first: a failed parse/write must not touch the plate state.
        let raw_mesh = Mesh::from_stl_bytes(stl_bytes)?;
        let placeholder_analysis = raw_mesh.decimated_for_search(2_000).analyze(38.0);
        let seq = self.state.next_seq;
        let id = format!("model_{seq}");
        let stl_filename = format!("{id}.stl");
        let raw_path = self.raw_stl_path(&stl_filename);
        write_atomic(&raw_path, stl_bytes)?;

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
            prep_key: None,
            compute_key: None,
        };
        self.state.next_seq = seq + 1;
        self.state.models.push(model);

        // All-or-nothing commit: on failure roll back the pushed model so no
        // "zombie" model lingers in the plate state after an errored upload.
        let result = self
            .recompute_all(engine)
            .and_then(|_| self.auto_arrange(engine))
            .and_then(|_| {
                self.refresh_capacity_and_collisions(engine);
                self.save()
            });
        if let Err(err) = result {
            self.rollback_pushed_models(1, seq);
            return Err(err);
        }
        Ok(self.state.models.last().cloned().expect("just pushed"))
    }

    /// Removes the `count` most recently pushed models (with their files) and restores `seq`,
    /// keeping the plate state free of partial/zombie entries after a failed commit.
    fn rollback_pushed_models(&mut self, count: usize, seq: u64) {
        for _ in 0..count {
            if let Some(m) = self.state.models.pop() {
                let _ = fs::remove_file(self.raw_stl_path(&m.stl_filename));
                let _ = fs::remove_file(self.uploads_dir.join(&m.stl_filename));
            }
        }
        self.state.next_seq = seq;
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
        let seq = self.state.next_seq;
        let new_id = format!("model_{seq}");
        self.state.next_seq = seq + 1;
        let new_stl = format!("{new_id}.stl");
        write_atomic(self.raw_stl_path(&new_stl), &raw_bytes)?;
        write_atomic(self.uploads_dir.join(&new_stl), &lifted_bytes)?;

        let mut clone = orig;
        clone.id = new_id;
        clone.stl_filename = new_stl;
        clone.name = format!("{} (copia)", clone.name);
        self.state.models.push(clone);
        let result = self
            .auto_arrange(engine)
            .and_then(|_| self.refresh_global_triangulation_only(engine))
            .and_then(|_| {
                self.refresh_capacity_and_collisions(engine);
                self.save()
            });
        if let Err(err) = result {
            self.rollback_pushed_models(1, seq);
            return Err(err);
        }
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

        let seq0 = self.state.next_seq;
        let mut pushed = 0usize;
        for n in 1..=to_add {
            let new_id = format!("model_{}", self.state.next_seq);
            self.state.next_seq += 1;
            let new_stl = format!("{new_id}.stl");
            if let Err(err) = write_atomic(self.raw_stl_path(&new_stl), &raw_bytes)
                .and_then(|_| write_atomic(self.uploads_dir.join(&new_stl), &lifted_bytes))
            {
                self.rollback_pushed_models(pushed, seq0);
                return Err(err);
            }

            let mut clone = orig.clone();
            clone.id = new_id;
            clone.stl_filename = new_stl;
            clone.name = format!("{} #{}", orig.name, existing + n);
            self.state.models.push(clone);
            pushed += 1;
        }

        let result = self
            .auto_arrange(engine)
            .and_then(|_| self.refresh_global_triangulation_only(engine))
            .and_then(|_| {
                self.refresh_capacity_and_collisions(engine);
                self.save()
            });
        if let Err(err) = result {
            self.rollback_pushed_models(pushed, seq0);
            return Err(err);
        }
        Ok(to_add)
    }

    pub fn arrange_plate(&mut self, engine: &TriangulationEngine) -> Result<(), PlateError> {
        self.arrange_plate_with_options(ArrangeAnchor::Center, None, RaftMode::default(), engine)
    }

    /// Strict collision-free 2D arrangement for supported models:
    /// - Uses exact asymmetric bounds of model + supports + raft so neither models nor supports collide.
    /// - Places the packed block at `Center`, `Side`, or `Corner`.
    /// - If `raft_mode == Unified` and `unified_raft_ids` has >= 2 models, packs them tightly (`0.8 mm` gap) and unites their
    ///   rafts with shared beveled bridge links (`shared_raft_links`).
    /// - If `raft_mode == Grid`, arranges models in a regular grid (rows x cols) with uniform spacing.
    /// - On overflow beyond the usable plate area: unified rafts cancel with `Err` (they must stay
    ///   contiguous); otherwise keeps the fitting rows and parks the excess outside the front edge.
    pub fn arrange_plate_with_options(
        &mut self,
        anchor: ArrangeAnchor,
        unified_raft_ids: Option<Vec<String>>,
        raft_mode: RaftMode,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        if self.state.models.is_empty() {
            return Ok(());
        }
        let Some(printer) = engine.db().find_printer(&self.state.settings.printer_id) else {
            return Err(PlateError::Engine(EngineError::UnknownPrinter(
                self.state.settings.printer_id.clone(),
            )));
        };
        let usable_w = (printer.build_volume_mm.x - 2.0 * printer.safe_margin_mm).max(10.0);
        let usable_d = (printer.build_volume_mm.y - 2.0 * printer.safe_margin_mm).max(10.0);

        // Grid mode: regular rows x cols layout
        if matches!(raft_mode, RaftMode::Grid) {
            self.state.raft_mode = RaftMode::Grid;
            return self.arrange_grid(anchor, usable_w, usable_d, engine);
        }

        // Unified raft mode: uses unified_raft_ids
        if matches!(raft_mode, RaftMode::Unified) {
            self.state.raft_mode = RaftMode::Unified;
            return self.arrange_unified(anchor, unified_raft_ids, usable_w, usable_d, engine);
        }

        // Individual mode (default): standard shelf packing
        self.state.raft_mode = RaftMode::Individual;
        self.arrange_individual(anchor, usable_w, usable_d, engine)
    }

    /// Grid arrangement: models in regular rows x cols with uniform spacing.
    ///
    /// Also builds a physical waffle grid raft: a lattice of crossing ribs with square
    /// holes spanning the whole grid area (`state.grid_raft_lattice`), turned into
    /// triangles by `push_grid_raft_lattice` on export. The ribs pass under every model
    /// footprint, so all individual rafts are welded into a single fused plate.
    fn arrange_grid(
        &mut self,
        anchor: ArrangeAnchor,
        usable_w: f64,
        usable_d: f64,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        let count = self.state.models.len();
        if count == 0 {
            return Ok(());
        }
        if count == 1 {
            self.state.models[0].offset_x_mm = 0.0;
            self.state.models[0].offset_y_mm = 0.0;
            self.state.unified_raft_model_ids.clear();
            self.state.shared_raft_links.clear();
            self.state.grid_raft_lattice = None;
            self.refresh_capacity_and_collisions(engine);
            self.save()?;
            return Ok(());
        }

        // Compute grid dimensions: aim for square-ish grid
        let cols = (count as f64).sqrt().ceil() as usize;
        let rows = (count + cols - 1) / cols;

        // Compute max footprint per cell
        let mut max_w = 0.0_f64;
        let mut max_d = 0.0_f64;
        for m in &self.state.models {
            let (w, d) = model_footprint(m);
            max_w = max_w.max(w);
            max_d = max_d.max(d);
        }

        // Cell size includes gap
        let cell_w = max_w + INTER_MODEL_GAP_MM;
        let cell_d = max_d + INTER_MODEL_GAP_MM;

        let grid_w = cell_w * cols as f64 - INTER_MODEL_GAP_MM;
        let grid_d = cell_d * rows as f64 - INTER_MODEL_GAP_MM;

        // Check overflow
        if grid_w > usable_w + 0.05 || grid_d > usable_d + 0.05 {
            // Try to fit by reducing to Individual arrangement
            return self.arrange_individual(anchor, usable_w, usable_d, engine);
        }

        // Origin based on anchor
        let (origin_x, origin_y) = match anchor {
            ArrangeAnchor::Center => (-grid_w * 0.5, grid_d * 0.5),
            ArrangeAnchor::Side => (-usable_w * 0.5, grid_d * 0.5),
            ArrangeAnchor::Corner => (-usable_w * 0.5, -usable_d * 0.5 + grid_d),
        };

        // Place models in grid order
        for (idx, m) in self.state.models.iter_mut().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let (cx, cy) = model_footprint_center(m);
            m.offset_x_mm = round2(origin_x + col as f64 * cell_w + max_w * 0.5 - cx);
            m.offset_y_mm = round2(origin_y - row as f64 * cell_d - max_d * 0.5 - cy);
        }

        // Waffle grid raft: crossing ribs with square holes spanning the whole grid
        // area. `push_grid_raft_lattice` turns this spec into triangles on export;
        // the matching rib links keep the plate 3D preview in sync.
        let lattice = GridRaftLattice {
            min_x: round2(origin_x),
            max_x: round2(origin_x + grid_w),
            min_y: round2(origin_y - grid_d),
            max_y: round2(origin_y),
            hole_mm: GRID_LATTICE_HOLE_MM,
            line_mm: GRID_LATTICE_LINE_MM,
        };

        // Mark every model as part of the shared raft so export fuses the plate.
        self.state.unified_raft_model_ids = self.state.models.iter().map(|m| m.id.clone()).collect();
        self.state.shared_raft_links = grid_raft_lattice_links(&lattice);
        self.state.grid_raft_lattice = Some(lattice);
        self.refresh_capacity_and_collisions(engine);
        self.save()?;
        Ok(())
    }

    /// Unified raft arrangement: selected models packed tightly with shared raft links.
    fn arrange_unified(
        &mut self,
        anchor: ArrangeAnchor,
        unified_raft_ids: Option<Vec<String>>,
        usable_w: f64,
        usable_d: f64,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        let merge_set: Vec<usize> = match unified_raft_ids {
            Some(ids) if ids.len() >= 2 => self
                .state
                .models
                .iter()
                .enumerate()
                .filter(|(_, m)| ids.contains(&m.id))
                .map(|(i, _)| i)
                .collect(),
            _ => Vec::new(),
        };
        let has_unified = merge_set.len() >= 2;
        let gap = if has_unified {
            UNIFIED_RAFT_GAP_MM
        } else {
            INTER_MODEL_GAP_MM
        };

        // Pack every model into a local shelf layout [0..pack_w, 0..pack_d].
        // Unified models are grouped first so they sit adjacent to each other.
        let mut order: Vec<usize> = (0..self.state.models.len()).collect();
        order.sort_by(|&a, &b| {
            let a_in = merge_set.contains(&a);
            let b_in = merge_set.contains(&b);
            b_in.cmp(&a_in).then_with(|| {
                let (_, _, y0a, y1a) = model_footprint_bounds(&self.state.models[a]);
                let (_, _, y0b, y1b) = model_footprint_bounds(&self.state.models[b]);
                (y1b - y0b)
                    .partial_cmp(&(y1a - y0a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        });

        let mut rows: Vec<(f64, Vec<(usize, f64, f64, f64, f64)>)> = Vec::new();
        let mut curr_row: Vec<(usize, f64, f64, f64, f64)> = Vec::new();
        let mut curr_w = 0.0_f64;
        let mut curr_d = 0.0_f64;

        for idx in order {
            let (min_x, max_x, min_y, max_y) = model_footprint_bounds(&self.state.models[idx]);
            let w = (max_x - min_x).max(0.5);
            let d = (max_y - min_y).max(0.5);
            let row_gap = if curr_row.is_empty() { 0.0 } else { gap };
            if !curr_row.is_empty() && curr_w + row_gap + w > usable_w {
                rows.push((curr_d, std::mem::take(&mut curr_row)));
                curr_w = w;
                curr_d = d;
                curr_row.push((idx, min_x, max_x, min_y, max_y));
            } else {
                curr_w += row_gap + w;
                curr_d = curr_d.max(d);
                curr_row.push((idx, min_x, max_x, min_y, max_y));
            }
        }
        if !curr_row.is_empty() {
            rows.push((curr_d, curr_row));
        }

        let pack_w = rows
            .iter()
            .map(|(_, items)| {
                items
                    .iter()
                    .map(|it| (it.2 - it.1).max(0.5))
                    .sum::<f64>()
                    + gap * (items.len().saturating_sub(1) as f64)
            })
            .fold(0.0_f64, f64::max);
        let pack_d = rows.iter().map(|(rd, _)| *rd).sum::<f64>()
            + gap * (rows.len().saturating_sub(1) as f64);

        let overflow = pack_w > usable_w + 0.05 || pack_d > usable_d + 0.05;

        // Unified rafts must stay contiguous on the plate: strict cancel without mutating anything.
        if has_unified && overflow {
            return Err(PlateError::ArrangeOverflow {
                req_w: round2(pack_w),
                req_d: round2(pack_d),
                usable_w: round2(usable_w),
                usable_d: round2(usable_d),
            });
        }

        // Best-effort overflow: keep the rows that fit the usable area and park the
        // excess outside the front (-Y) edge (flagged `in_bounds = false`).
        let mut overflow_items = Vec::new();
        let mut block_d = pack_d;
        if overflow {
            let mut fitting_rows = Vec::new();
            let mut used_d = 0.0_f64;
            for (rd, items) in rows {
                let row_w: f64 = items
                    .iter()
                    .map(|it| (it.2 - it.1).max(0.5))
                    .sum::<f64>()
                    + gap * (items.len().saturating_sub(1) as f64);
                let next_d = if fitting_rows.is_empty() {
                    rd
                } else {
                    used_d + gap + rd
                };
                if next_d <= usable_d + 0.05 && row_w <= usable_w + 0.05 {
                    used_d = next_d;
                    fitting_rows.push((rd, items));
                    continue;
                }
                // The row as a whole does not fit: salvage the single items that do.
                for it in items {
                    let it_w = (it.2 - it.1).max(0.5);
                    let it_d = (it.4 - it.3).max(0.5);
                    let next_d = if fitting_rows.is_empty() {
                        it_d
                    } else {
                        used_d + gap + it_d
                    };
                    if next_d <= usable_d + 0.05 && it_w <= usable_w + 0.05 {
                        used_d = next_d;
                        fitting_rows.push((it_d, vec![it]));
                    } else {
                        overflow_items.push(it);
                    }
                }
            }
            rows = fitting_rows;
            block_d = used_d;
        }

        let origin_y_top = match anchor {
            ArrangeAnchor::Center | ArrangeAnchor::Side => block_d * 0.5,
            ArrangeAnchor::Corner => -usable_d * 0.5 + block_d,
        };

        let mut candidate_positions = vec![(0.0_f64, 0.0_f64); self.state.models.len()];
        let mut cursor_y = origin_y_top;

        for (rd, items) in rows {
            let row_w: f64 = items
                .iter()
                .map(|it| (it.2 - it.1).max(0.5))
                .sum::<f64>()
                + gap * (items.len().saturating_sub(1) as f64);
            let mut cursor_x = match anchor {
                ArrangeAnchor::Center => -row_w * 0.5,
                ArrangeAnchor::Side | ArrangeAnchor::Corner => -usable_w * 0.5,
            };
            let target_center_y = cursor_y - rd * 0.5;
            for (idx, min_x, max_x, min_y, max_y) in items {
                let w = (max_x - min_x).max(0.5);
                let target_center_x = cursor_x + w * 0.5;
                let local_cx = 0.5 * (min_x + max_x);
                let local_cy = 0.5 * (min_y + max_y);
                candidate_positions[idx] = (
                    round2(target_center_x - local_cx),
                    round2(target_center_y - local_cy),
                );
                cursor_x += w + gap;
            }
            cursor_y -= rd + gap;
        }

        // Park the overflow items in one lane outside the front (-Y) edge; the lane
        // starts 24 mm below the plate so even deep items never overlap the plate.
        if !overflow_items.is_empty() {
            let ov_w: f64 = overflow_items
                .iter()
                .map(|it| (it.2 - it.1).max(0.5))
                .sum::<f64>()
                + gap * (overflow_items.len().saturating_sub(1) as f64);
            let mut cursor_x = -ov_w * 0.5;
            let ov_top = -engine.db().find_printer(&self.state.settings.printer_id)
                .map(|p| p.build_volume_mm.y * 0.5 + 24.0)
                .unwrap_or(100.0);
            for (idx, min_x, max_x, min_y, max_y) in overflow_items {
                let w = (max_x - min_x).max(0.5);
                let d = (max_y - min_y).max(0.5);
                candidate_positions[idx] = (
                    round2(cursor_x + w * 0.5 - 0.5 * (min_x + max_x)),
                    round2(ov_top - d * 0.5 - 0.5 * (min_y + max_y)),
                );
                cursor_x += w + gap;
            }
        }

        // Apply positions atomically after passing bounds validation.
        for (i, (ox, oy)) in candidate_positions.into_iter().enumerate() {
            self.state.models[i].offset_x_mm = ox;
            self.state.models[i].offset_y_mm = oy;
        }

        // Build shared connecting raft bridges for unified raft mode.
        if has_unified {
            self.state.unified_raft_model_ids = merge_set
                .iter()
                .map(|&i| self.state.models[i].id.clone())
                .collect();
            self.state.shared_raft_links = build_shared_raft_links(&self.state.models, &merge_set);
        } else {
            self.state.unified_raft_model_ids.clear();
            self.state.shared_raft_links.clear();
        }
        self.state.grid_raft_lattice = None;

        self.refresh_capacity_and_collisions(engine);
        self.save()?;
        Ok(())
    }

    /// Individual arrangement: standard shelf packing (original behavior).
    fn arrange_individual(
        &mut self,
        anchor: ArrangeAnchor,
        usable_w: f64,
        usable_d: f64,
        engine: &TriangulationEngine,
    ) -> Result<(), PlateError> {
        let count = self.state.models.len();
        if count == 0 {
            return Ok(());
        }
        if count == 1 {
            self.state.models[0].offset_x_mm = 0.0;
            self.state.models[0].offset_y_mm = 0.0;
            self.state.unified_raft_model_ids.clear();
            self.state.shared_raft_links.clear();
            self.state.grid_raft_lattice = None;
            self.refresh_capacity_and_collisions(engine);
            self.save()?;
            return Ok(());
        }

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
            let need_h = if curr_row.is_empty() {
                d
            } else {
                curr_h.max(d)
            };
            if !curr_row.is_empty() && (need_w > usable_w || need_h > usable_d) {
                rows.push((curr_h, std::mem::take(&mut curr_row)));
                curr_w = w;
                curr_h = d;
                curr_row.push((idx, w, d));
            } else {
                curr_w = need_w;
                curr_h = need_h;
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

        let mut cursor_y = match anchor {
            ArrangeAnchor::Center | ArrangeAnchor::Side => used_d * 0.5,
            ArrangeAnchor::Corner => -usable_d * 0.5 + used_d,
        };
        for (rh, items) in fitting_rows {
            let row_w: f64 = items.iter().map(|it| it.1).sum::<f64>()
                + INTER_MODEL_GAP_MM * (items.len().saturating_sub(1) as f64);
            let mut cursor_x = match anchor {
                ArrangeAnchor::Center => -row_w * 0.5,
                ArrangeAnchor::Side | ArrangeAnchor::Corner => -usable_w * 0.5,
            };
            let center_y = cursor_y - rh * 0.5;
            for (idx, w, _) in items {
                let (cx, cy) = model_footprint_center(&self.state.models[idx]);
                let m = &mut self.state.models[idx];
                m.offset_x_mm = round2(cursor_x + w * 0.5 - cx);
                m.offset_y_mm = round2(center_y - cy);
                cursor_x += w + INTER_MODEL_GAP_MM;
            }
            cursor_y -= rh + INTER_MODEL_GAP_MM;
        }

        // Place any overflow items neatly outside the front (-Y) edge of the plate
        if !overflow_items.is_empty() {
            let ov_w: f64 = overflow_items.iter().map(|it| it.1).sum::<f64>()
                + INTER_MODEL_GAP_MM * (overflow_items.len().saturating_sub(1) as f64);
            let mut cursor_x = -ov_w * 0.5;
            let ov_top = -engine.db().find_printer(&self.state.settings.printer_id)
                .map(|p| p.build_volume_mm.y * 0.5 + 24.0)
                .unwrap_or(100.0);
            for (idx, w, d) in overflow_items {
                let (cx, cy) = model_footprint_center(&self.state.models[idx]);
                let m = &mut self.state.models[idx];
                m.offset_x_mm = round2(cursor_x + w * 0.5 - cx);
                m.offset_y_mm = round2(ov_top - d * 0.5 - cy);
                cursor_x += w + INTER_MODEL_GAP_MM;
            }
        }

        self.state.unified_raft_model_ids.clear();
        self.state.shared_raft_links.clear();
        self.state.grid_raft_lattice = None;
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
            let need_h = if curr_row.is_empty() {
                d
            } else {
                curr_h.max(d)
            };
            if !curr_row.is_empty() && (need_w > usable_w || need_h > usable_d) {
                rows.push((curr_h, std::mem::take(&mut curr_row)));
                curr_w = w;
                curr_h = d;
                curr_row.push((idx, w, d));
            } else {
                curr_w = need_w;
                curr_h = need_h;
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
                let (cx, cy) = model_footprint_center(&self.state.models[idx]);
                let m = &mut self.state.models[idx];
                m.offset_x_mm = round2(cursor_x + w * 0.5 - cx);
                m.offset_y_mm = round2(center_y - cy);
                cursor_x += w + INTER_MODEL_GAP_MM;
            }
            cursor_y -= rh + INTER_MODEL_GAP_MM;
        }

        // Place any overflow items neatly outside the front (-Y) edge of the plate,
        // with the lane starting 24 mm below the plate so deep items never overlap it.
        if !overflow_items.is_empty() {
            let ov_w: f64 = overflow_items.iter().map(|it| it.1).sum::<f64>()
                + INTER_MODEL_GAP_MM * (overflow_items.len().saturating_sub(1) as f64);
            let mut cursor_x = -ov_w * 0.5;
            let ov_top = -printer.build_volume_mm.y * 0.5 - 24.0;
            for (idx, w, d) in overflow_items {
                let (cx, cy) = model_footprint_center(&self.state.models[idx]);
                let m = &mut self.state.models[idx];
                m.offset_x_mm = round2(cursor_x + w * 0.5 - cx);
                m.offset_y_mm = round2(ov_top - d * 0.5 - cy);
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
            let (l_min_x, l_max_x, l_min_y, l_max_y) = model_footprint_bounds(m);
            let w = (l_max_x - l_min_x).max(0.5);
            let d = (l_max_y - l_min_y).max(0.5);
            m.footprint_width_mm = round2(w);
            m.footprint_depth_mm = round2(d);
            let min_x = m.offset_x_mm + l_min_x;
            let max_x = m.offset_x_mm + l_max_x;
            let min_y = m.offset_y_mm + l_min_y;
            let max_y = m.offset_y_mm + l_max_y;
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
            if m.prep_key == Some(prep_key_for(m, &self.state.settings, crit_angle, z_lift)) {
                continue;
            }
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
            write_atomic(uploads_dir.join(&m.stl_filename), &lifted_mesh.to_binary_stl())?;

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
        let support_preset = result.supports;

        // Regenerate supports/islands only for models whose compute key changed.
        let mut regen: Vec<usize> = Vec::new();
        for idx in 0..self.state.models.len() {
            let m = &mut self.state.models[idx];
            if m.compute_key
                == Some(compute_key_for(
                    m,
                    &self.state.settings,
                    crit_angle,
                    z_lift,
                    &support_preset,
                ))
            {
                continue;
            }
            m.supports = None;
            m.islands.clear();
            regen.push(idx);
        }
        let mut floor_by_idx: HashMap<usize, Mesh> = loaded_meshes.into_iter().collect();
        if self.state.settings.auto_supports {
            for idx in regen {
                let floor_mesh = match floor_by_idx.remove(&idx) {
                    Some(mesh) => mesh,
                    None => self.floor_mesh_for(idx)?,
                };
                let mut best_rx = self.state.models[idx].rx_deg;
                let mut best_ry = self.state.models[idx].ry_deg;
                let mut best_floor = floor_mesh;
                let mut best_sup = generate_supports(&best_floor, &support_preset, z_lift);
                apply_calibration_to_success_score(&mut best_sup, self.state.settings.k_macchina);

                if best_sup.counts.success_probability_pct < 80.0 {
                    // shortcut: only the 5 highest-yield alternate orientations are tried
                    // (latency budget: each attempt is a full support generation); widen this
                    // list if sub-80% rescue rates regress on hard sculpts.
                    const ALT_ORIENTATIONS: &[(f64, f64)] = &[
                        (-25.0, 0.0),
                        (-35.0, 0.0),
                        (0.0, -25.0),
                        (0.0, -35.0),
                        (-25.0, -20.0),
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
                                write_atomic(
                                    uploads_dir.join(&self.state.models[idx].stl_filename),
                                    &lifted.to_binary_stl(),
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
                self.store_compute_keys(idx, crit_angle, z_lift, &support_preset);
            }
        } else {
            for idx in regen {
                let floor_mesh = match floor_by_idx.remove(&idx) {
                    Some(mesh) => mesh,
                    None => self.floor_mesh_for(idx)?,
                };
                self.state.models[idx].islands = detect_islands_for_mesh(&floor_mesh, z_lift);
                self.store_compute_keys(idx, crit_angle, z_lift, &support_preset);
            }
        }

        // Audit scores of every model (cached ones included) stay exact: the plate-wide
        // mass drifts with each add but only the tensile demand term depends on it.
        for m in &mut self.state.models {
            if let Some(sup) = m.supports.as_mut() {
                refresh_tensile_safety_factor(sup, &support_preset);
                apply_calibration_to_success_score(sup, self.state.settings.k_macchina);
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
        // Grid mode: emit the waffle lattice (square holes) as non-overlapping boxes;
        // other modes include shared unified-raft connector bars in the exported STL.
        if let Some(lattice) = &self.state.grid_raft_lattice {
            push_grid_raft_lattice(&mut merged_tris, lattice, tri.supports.raft_thickness_mm);
        } else {
            for link in &self.state.shared_raft_links {
                push_raft_link_bar(&mut merged_tris, link, tri.supports.raft_thickness_mm, tri.supports.raft_bevel_deg);
            }
        }
        Ok((Mesh { triangles: merged_tris }, tri))
    }
}

/// Exact asymmetric XY bounding box (min_x, max_x, min_y, max_y) in model-local coordinates
/// covering mesh geometry + raft + every protruding support trunk/branch/tip.
fn model_footprint_bounds(m: &PlateModel) -> (f64, f64, f64, f64) {
    let mut min_x = m.analysis.bounds.min.x;
    let mut max_x = m.analysis.bounds.max.x;
    let mut min_y = m.analysis.bounds.min.y;
    let mut max_y = m.analysis.bounds.max.y;

    if let Some(sup) = &m.supports {
        if sup.raft.max_x > sup.raft.min_x {
            min_x = min_x.min(sup.raft.min_x);
            max_x = max_x.max(sup.raft.max_x);
        }
        if sup.raft.max_y > sup.raft.min_y {
            min_y = min_y.min(sup.raft.min_y);
            max_y = max_y.max(sup.raft.max_y);
        }
        for t in &sup.tips {
            let r = t.tip_diameter_mm * 0.5;
            min_x = min_x.min(t.x - r);
            max_x = max_x.max(t.x + r);
            min_y = min_y.min(t.y - r);
            max_y = max_y.max(t.y + r);
        }
        for tr in &sup.trunks {
            let r = tr.lower_diameter_mm * 0.5;
            min_x = min_x.min(tr.base_x - r);
            max_x = max_x.max(tr.base_x + r);
            min_y = min_y.min(tr.base_y - r);
            max_y = max_y.max(tr.base_y + r);
        }
        for br in &sup.branches {
            let r = br.diameter_mm * 0.5;
            for (px, py) in [(br.start_x, br.start_y), (br.end_x, br.end_y)] {
                min_x = min_x.min(px - r);
                max_x = max_x.max(px + r);
                min_y = min_y.min(py - r);
                max_y = max_y.max(py + r);
            }
            if let (Some(mx), Some(my)) = (br.mid_x, br.mid_y) {
                min_x = min_x.min(mx - r);
                max_x = max_x.max(mx + r);
                min_y = min_y.min(my - r);
                max_y = max_y.max(my + r);
            }
        }
    } else {
        min_x -= PROJECTED_RAFT_MARGIN_MM;
        max_x += PROJECTED_RAFT_MARGIN_MM;
        min_y -= PROJECTED_RAFT_MARGIN_MM;
        max_y += PROJECTED_RAFT_MARGIN_MM;
    }
    (min_x, max_x, min_y, max_y)
}

fn model_footprint(m: &PlateModel) -> (f64, f64) {
    let (x0, x1, y0, y1) = model_footprint_bounds(m);
    ((x1 - x0).max(0.5), (y1 - y0).max(0.5))
}

/// Footprint center in model-local coordinates (off-origin when supports/raft
/// protrude asymmetrically, so placements must subtract it).
fn model_footprint_center(m: &PlateModel) -> (f64, f64) {
    let (min_x, max_x, min_y, max_y) = model_footprint_bounds(m);
    (0.5 * (min_x + max_x), 0.5 * (min_y + max_y))
}

/// Cache key for the mesh-preparation work (parse, orientation, analysis, lifted STL):
/// independent of the support preset, so it can be checked before the preset exists.
fn prep_key_for(m: &PlateModel, settings: &PlateSettings, crit_angle: f64, z_lift: f64) -> u64 {
    let mut h = DefaultHasher::new();
    serde_json::to_string(settings).unwrap_or_default().hash(&mut h);
    crit_angle.to_bits().hash(&mut h);
    z_lift.to_bits().hash(&mut h);
    m.stl_filename.hash(&mut h);
    m.scale.to_bits().hash(&mut h);
    m.mirror_x.hash(&mut h);
    m.manual_orientation.hash(&mut h);
    m.rx_deg.to_bits().hash(&mut h);
    m.ry_deg.to_bits().hash(&mut h);
    m.rz_deg.to_bits().hash(&mut h);
    h.finish()
}

/// Full cache key: prep inputs plus the support preset, so supports regenerate
/// whenever the preset changes (e.g. plate mass tier crossings).
fn compute_key_for(
    m: &PlateModel,
    settings: &PlateSettings,
    crit_angle: f64,
    z_lift: f64,
    preset: &SupportPreset,
) -> u64 {
    let mut h = DefaultHasher::new();
    prep_key_for(m, settings, crit_angle, z_lift).hash(&mut h);
    // shortcut: only the >= 80 g step of the plate-wide mass gates support geometry, so the
    // continuous mass drift is excluded here; scores are exact via `refresh_tensile_safety_factor`.
    (preset.estimated_mass_g >= 80.0).hash(&mut h);
    let mut p = preset.clone();
    p.estimated_mass_g = 0.0;
    serde_json::to_string(&p).unwrap_or_default().hash(&mut h);
    h.finish()
}

/// Unites the rafts of all models in `merge_indices` via Prim's MST over closest foot/center pairs.
fn build_shared_raft_links(models: &[PlateModel], merge_indices: &[usize]) -> Vec<RaftLink> {
    let k = merge_indices.len();
    if k < 2 {
        return Vec::new();
    }
    let anchor_pts = |m: &PlateModel| -> Vec<(f64, f64)> {
        if let Some(sup) = &m.supports {
            if !sup.raft.feet.is_empty() {
                return sup
                    .raft
                    .feet
                    .iter()
                    .map(|f| (m.offset_x_mm + f.x, m.offset_y_mm + f.y))
                    .collect();
            }
        }
        vec![(m.offset_x_mm, m.offset_y_mm)]
    };

    let pts: Vec<Vec<(f64, f64)>> = merge_indices.iter().map(|&i| anchor_pts(&models[i])).collect();
    let closest_pair = |a: usize, b: usize| -> ((f64, f64), (f64, f64), f64) {
        let mut best = (pts[a][0], pts[b][0], f64::INFINITY);
        for &pa in &pts[a] {
            for &pb in &pts[b] {
                let d = (pb.0 - pa.0).hypot(pb.1 - pa.1);
                if d < best.2 {
                    best = (pa, pb, d);
                }
            }
        }
        best
    };

    let mut in_tree = vec![false; k];
    in_tree[0] = true;
    let mut links = Vec::new();

    for _ in 1..k {
        let mut best_edge: Option<(usize, (f64, f64), (f64, f64), f64)> = None;
        for i in 0..k {
            if !in_tree[i] {
                continue;
            }
            for j in 0..k {
                if in_tree[j] {
                    continue;
                }
                let (pa, pb, d) = closest_pair(i, j);
                if best_edge.is_none_or(|(_, _, _, bd)| d < bd) {
                    best_edge = Some((j, pa, pb, d));
                }
            }
        }
        if let Some((j, pa, pb, _)) = best_edge {
            in_tree[j] = true;
            links.push(RaftLink {
                x1: round2(pa.0),
                y1: round2(pa.1),
                x2: round2(pb.0),
                y2: round2(pb.1),
                width_mm: 3.0,
            });
            // Add a second parallel bridge if models have multiple feet for torsional rigidity
            if pts[j].len() >= 2 {
                let mut second: Option<((f64, f64), (f64, f64), f64)> = None;
                for (ii, &in_i) in in_tree.iter().enumerate() {
                    if !in_i || ii == j {
                        continue;
                    }
                    for &p1 in &pts[ii] {
                        for &p2 in &pts[j] {
                            let same = (p1.0 - pa.0).hypot(p1.1 - pa.1) < 2.0
                                && (p2.0 - pb.0).hypot(p2.1 - pb.1) < 2.0;
                            if same {
                                continue;
                            }
                            let d = (p2.0 - p1.0).hypot(p2.1 - p1.1);
                            if d < 28.0 && second.is_none_or(|(_, _, bd)| d < bd) {
                                second = Some((p1, p2, d));
                            }
                        }
                    }
                }
                if let Some((s1, s2, _)) = second {
                    links.push(RaftLink {
                        x1: round2(s1.0),
                        y1: round2(s1.1),
                        x2: round2(s2.0),
                        y2: round2(s2.1),
                        width_mm: 2.6,
                    });
                }
            }
        }
    }
    links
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
