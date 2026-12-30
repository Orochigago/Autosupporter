use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;

use crate::core::calibration::{apply_feedback, CalibrationAdjustment, CalibrationState, PrintFeedback};
use crate::core::engine::{EngineError, TriangulationEngine};
use crate::core::models::{PrinterSpec, ResinSpec, TriangulationRequest, TriangulationResult};
use crate::core::plate::{
    ArrangeAnchor, ModelTransformPatch, PlateError, PlateSettings, PlateState, PlateStore, RaftMode,
};
use crate::core::satellite::{export_plate_for_satellite, export_plate_for_satellite_models, SatelliteExportReport};
use crate::core::slicer::{export_with_sidecars, sidecar_status, SidecarStatus, SliceExportReport};
use crate::net::sdcp_client::{estimate_upload, SdcpV3Client, UploadEstimate};

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<RwLock<TriangulationEngine>>,
    pub calibrations: Arc<Mutex<HashMap<(String, String), CalibrationState>>>,
    pub plate: Arc<Mutex<PlateStore>>,
    pub data_dir: PathBuf,
    pub exports_dir: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct ApiErrorEnvelope {
    pub error: ApiErrorBody,
}

pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(ApiErrorEnvelope {
            error: ApiErrorBody {
                code: self.code.to_string(),
                message: self.message,
                details: self.details,
            },
        });
        (self.status, body).into_response()
    }
}

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub printers_count: usize,
    pub resins_count: usize,
    pub sidecars: SidecarStatus,
}

#[derive(Debug, Serialize)]
pub struct PrintersResponse {
    pub printers: Vec<PrinterSpec>,
}

#[derive(Debug, Serialize)]
pub struct ResinsResponse {
    pub resins: Vec<ResinSpec>,
}

#[derive(Debug, Serialize)]
pub struct PlateResponse {
    pub plate: PlateState,
    pub sidecars: SidecarStatus,
}

#[derive(Debug, Deserialize)]
pub struct UploadModelQuery {
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ExportRequest {
    #[serde(default = "default_export_format")]
    pub format: String,
}

#[derive(Debug, Deserialize)]
pub struct OpenSatelliteRequest {
    #[serde(default = "default_true")]
    pub launch: bool,
}

#[derive(Debug, Deserialize)]
pub struct FillPlateRequest {
    pub model_id: String,
    #[serde(default)]
    pub count: Option<usize>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ArrangeRequest {
    #[serde(default)]
    pub anchor: ArrangeAnchor,
    #[serde(default)]
    pub unified_raft_model_ids: Option<Vec<String>>,
    #[serde(default)]
    pub raft_mode: RaftMode,
}

fn default_true() -> bool {
    true
}

fn default_export_format() -> String {
    "goo".to_string()
}

#[derive(Debug, Deserialize)]
pub struct CalibrationFeedbackRequest {
    pub printer_id: String,
    pub resin_id: String,
    pub feedback: PrintFeedback,
}

#[derive(Debug, Deserialize)]
pub struct EstimateUploadRequest {
    pub file_size_bytes: u64,
    pub ip: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EstimateUploadResponse {
    pub estimate: UploadEstimate,
    pub discovery_udp_port: u16,
    pub ws_endpoint: Option<String>,
    pub upload_endpoint: Option<String>,
    pub camera_endpoint: Option<String>,
    pub hardware_todo: &'static str,
}

pub fn build_router(state: AppState, web_dir: PathBuf) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/printers", get(list_printers))
        .route("/api/resins", get(list_resins))
        .route("/api/presets/printers", post(save_printer_preset))
        .route("/api/presets/resins", post(save_resin_preset))
        .route("/api/triangulate", post(triangulate))
        .route("/api/calibration/feedback", post(calibration_feedback))
        .route("/api/network/sdcp/estimate-upload", post(sdcp_estimate_upload))
        .route("/api/plate", get(get_plate))
        .route("/api/plate/settings", put(update_plate_settings))
        .route(
            "/api/plate/models",
            post(upload_plate_model).layer(DefaultBodyLimit::max(512 * 1024 * 1024)),
        )
        .route("/api/plate/models/{id}", delete(delete_plate_model))
        .route("/api/plate/models/{id}", patch(patch_plate_model))
        .route("/api/plate/models/{id}/duplicate", post(duplicate_plate_model))
        .route("/api/plate/models/{id}/stl", get(get_plate_model_stl))
        .route("/api/plate/arrange", post(arrange_plate))
        .route("/api/plate/fill", post(fill_plate))
        .route("/api/plate/auto-support", post(auto_support_plate))
        .route("/api/plate/export", post(export_plate))
        .route("/api/plate/open-satellite", post(open_satellite))
        .fallback_service(ServeDir::new(web_dir))
        .with_state(state)
}

fn lock_err(msg: &'static str) -> ApiError {
    ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: msg.to_string(),
        details: None,
    }
}

fn map_plate_err(e: PlateError) -> ApiError {
    match e {
        PlateError::ModelNotFound(_) => ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: e.to_string(),
            details: None,
        },
        PlateError::Mesh(_)
        | PlateError::EmptyPlate
        | PlateError::OverflowOnPlate(_)
        | PlateError::ArrangeOverflow { .. } => ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: e.to_string(),
            details: None,
        },
        PlateError::Engine(EngineError::UnknownPrinter(_))
        | PlateError::Engine(EngineError::UnknownResin(_)) => ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: e.to_string(),
            details: None,
        },
        PlateError::Engine(EngineError::Validation(_)) => ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: e.to_string(),
            details: None,
        },
        PlateError::Io(_) | PlateError::Json(_) => ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "INTERNAL_ERROR",
            message: e.to_string(),
            details: None,
        },
    }
}

async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, ApiError> {
    let eng = state
        .engine
        .read()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    Ok(Json(HealthResponse {
        status: "ok",
        printers_count: eng.db().printers.len(),
        resins_count: eng.db().resins.len(),
        sidecars: sidecar_status(),
    }))
}

async fn list_printers(State(state): State<AppState>) -> Result<Json<PrintersResponse>, ApiError> {
    let eng = state
        .engine
        .read()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    Ok(Json(PrintersResponse {
        printers: eng.db().printers.clone(),
    }))
}

async fn list_resins(State(state): State<AppState>) -> Result<Json<ResinsResponse>, ApiError> {
    let eng = state
        .engine
        .read()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    Ok(Json(ResinsResponse {
        resins: eng.db().resins.clone(),
    }))
}

async fn save_printer_preset(
    State(state): State<AppState>,
    Json(printer): Json<PrinterSpec>,
) -> Result<Json<PrinterSpec>, ApiError> {
    let mut eng = state
        .engine
        .write()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    let saved = eng
        .db_mut()
        .save_user_printer_preset(&state.data_dir, printer)
        .map_err(|e| ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: e.to_string(),
            details: None,
        })?;
    Ok(Json(saved))
}

async fn save_resin_preset(
    State(state): State<AppState>,
    Json(resin): Json<ResinSpec>,
) -> Result<Json<ResinSpec>, ApiError> {
    let mut eng = state
        .engine
        .write()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    let saved = eng
        .db_mut()
        .save_user_resin_preset(&state.data_dir, resin)
        .map_err(|e| ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: e.to_string(),
            details: None,
        })?;
    Ok(Json(saved))
}

async fn get_plate(State(state): State<AppState>) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.refresh_capacity_and_collisions(&eng);
        if !store.state.models.is_empty()
            && store
                .state
                .last_triangulation
                .as_ref()
                .is_some_and(|t| t.peel_thermal.total_lift_distance_mm <= 0.0)
        {
            let _ = store.recompute_global_triangulation_if_stale(&eng);
        }
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("plate fetch task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn update_plate_settings(
    State(state): State<AppState>,
    Json(settings): Json<PlateSettings>,
) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.update_settings(settings, &eng).map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("settings update task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn upload_plate_model(
    State(state): State<AppState>,
    Query(query): Query<UploadModelQuery>,
    body: Bytes,
) -> Result<Json<PlateResponse>, ApiError> {
    let raw_name = query
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("model.stl");
    let clean_name = raw_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("model.stl")
        .to_string();

    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.add_model(clean_name, &body, &eng).map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("background mesh task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn patch_plate_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<ModelTransformPatch>,
) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store
            .transform_model(&id, patch, &eng)
            .map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("background transform task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn duplicate_plate_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.duplicate_model(&id, &eng).map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("background duplicate task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn arrange_plate(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<PlateResponse>, ApiError> {
    let req: ArrangeRequest = if body.is_empty() {
        ArrangeRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: format!("invalid arrange request: {e}"),
            details: None,
        })?
    };
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();

    // Backward compatibility: if unified_raft_model_ids is provided with ≥2 models,
    // automatically use Unified raft mode (for legacy clients/tests)
    let effective_raft_mode = if let Some(ref ids) = req.unified_raft_model_ids {
        if ids.len() >= 2 {
            RaftMode::Unified
        } else {
            req.raft_mode
        }
    } else {
        req.raft_mode
    };

    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store
            .arrange_plate_with_options(req.anchor, req.unified_raft_model_ids, effective_raft_mode, &eng)
            .map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("arrange task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn fill_plate(
    State(state): State<AppState>,
    Json(req): Json<FillPlateRequest>,
) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store
            .fill_plate_with_selected(&req.model_id, req.count, &eng)
            .map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("fill plate task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn auto_support_plate(
    State(state): State<AppState>,
) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.state.settings.auto_supports = true;
        store.recompute_all(&eng).map_err(map_plate_err)?;
        store.save().map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("auto-support task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn delete_plate_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PlateResponse>, ApiError> {
    let plate_arc = state.plate.clone();
    let engine_arc = state.engine.clone();
    let plate_state = tokio::task::spawn_blocking(move || -> Result<PlateState, ApiError> {
        let eng = engine_arc
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let mut store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.remove_model(&id, &eng).map_err(map_plate_err)?;
        Ok(store.state.clone())
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("delete task failed: {e}"),
        details: None,
    })??;

    Ok(Json(PlateResponse {
        plate: plate_state,
        sidecars: sidecar_status(),
    }))
}

async fn get_plate_model_stl(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let path = {
        let store = state
            .plate
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        store.model_stl_path(&id).map_err(map_plate_err)?
    };
    let bytes = std::fs::read(&path).map_err(|e| ApiError {
        status: StatusCode::NOT_FOUND,
        code: "RESOURCE_NOT_FOUND",
        message: format!("STL file not found: {e}"),
        details: None,
    })?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response())
}

async fn export_plate(
    State(state): State<AppState>,
    Json(req): Json<ExportRequest>,
) -> Result<Json<SliceExportReport>, ApiError> {
    let (stl_paths, layer_height_mm, tri, printer) = {
        let eng = state
            .engine
            .read()
            .map_err(|_| lock_err("engine lock poisoned"))?;
        let store = state
            .plate
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;
        if store.state.models.is_empty() {
            return Err(map_plate_err(PlateError::EmptyPlate));
        }
        let overflow = store.state.models.iter().filter(|m| !m.in_bounds).count();
        if overflow > 0 {
            return Err(map_plate_err(PlateError::OverflowOnPlate(overflow)));
        }
        let tri = store
            .state
            .last_triangulation
            .clone()
            .ok_or_else(|| ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                code: "VALIDATION_ERROR",
                message: "plate has no computed triangulation profile".to_string(),
                details: None,
            })?;
        let printer = eng.db().find_printer(&store.state.settings.printer_id).cloned();
        let mut paths = Vec::with_capacity(store.state.models.len());
        for m in &store.state.models {
            paths.push(store.model_stl_path(&m.id).map_err(map_plate_err)?);
        }
        (paths, store.state.settings.layer_height_mm, tri, printer)
    };

    let report = export_with_sidecars(
        &stl_paths,
        &state.exports_dir,
        &req.format,
        layer_height_mm,
        &tri,
        printer.as_ref(),
    )
    .map_err(|e| ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        code: "SLICER_ERROR",
        message: e.to_string(),
        details: None,
    })?;

    Ok(Json(report))
}

async fn open_satellite(
    State(state): State<AppState>,
    Json(req): Json<OpenSatelliteRequest>,
) -> Result<Json<SatelliteExportReport>, ApiError> {
    let plate_arc = state.plate.clone();
    let exports_dir = state.exports_dir.clone();
    let launch = req.launch;

    let report = tokio::task::spawn_blocking(move || -> Result<SatelliteExportReport, ApiError> {
        let store = plate_arc
            .lock()
            .map_err(|_| lock_err("plate state lock poisoned"))?;

        // If unified raft is active, export single fused STL; otherwise export separate model STLs in a folder
        if !store.state.unified_raft_model_ids.is_empty() {
            let (mesh, tri) = store.build_supported_plate_mesh().map_err(map_plate_err)?;
            export_plate_for_satellite(&mesh, &exports_dir, &tri, launch).map_err(|e| ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                code: "SATELLITE_ERROR",
                message: e.to_string(),
                details: None,
            })
        } else {
            let tri = store
                .state
                .last_triangulation
                .clone()
                .ok_or_else(|| PlateError::EmptyPlate)
                .map_err(map_plate_err)?;
            export_plate_for_satellite_models(&store, &exports_dir, &tri, launch).map_err(|e| ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                code: "SATELLITE_ERROR",
                message: e.to_string(),
                details: None,
            })
        }
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: format!("satellite export task failed: {e}"),
        details: None,
    })??;

    Ok(Json(report))
}

async fn triangulate(
    State(state): State<AppState>,
    Json(req): Json<TriangulationRequest>,
) -> Result<Json<TriangulationResult>, ApiError> {
    let eng = state
        .engine
        .read()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    eng.triangulate(&req).map(Json).map_err(|e| match e {
        EngineError::UnknownPrinter(_) | EngineError::UnknownResin(_) => ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: e.to_string(),
            details: None,
        },
        EngineError::Validation(v) => ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: v.to_string(),
            details: None,
        },
    })
}

async fn calibration_feedback(
    State(state): State<AppState>,
    Json(req): Json<CalibrationFeedbackRequest>,
) -> Result<Json<CalibrationAdjustment>, ApiError> {
    let eng = state
        .engine
        .read()
        .map_err(|_| lock_err("engine lock poisoned"))?;
    if eng.db().find_printer(&req.printer_id).is_none() {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: format!("unknown printer_id '{}'", req.printer_id),
            details: None,
        });
    }
    if eng.db().find_resin(&req.resin_id).is_none() {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: format!("unknown resin_id '{}'", req.resin_id),
            details: None,
        });
    }
    let (adj, updated_state) = {
        let mut map = state
            .calibrations
            .lock()
            .map_err(|_| lock_err("calibration state lock poisoned"))?;
        let entry = map
            .entry((req.printer_id.clone(), req.resin_id.clone()))
            .or_insert_with(|| {
                let mut st = CalibrationState::new(req.printer_id.clone(), req.resin_id.clone());
                if let Ok(store) = state.plate.lock() {
                    st.k_macchina = store.saved_k_macchina(&req.printer_id, &req.resin_id);
                }
                st
            });
        (apply_feedback(entry, req.feedback), entry.clone())
    };

    if let Ok(mut store) = state.plate.lock() {
        let _ = store.save_calibration(updated_state);
        if store.state.settings.printer_id == req.printer_id
            && store.state.settings.resin_id == req.resin_id
        {
            store.state.settings.k_macchina = adj.updated_k_macchina;
            let _ = store.recompute_all(&eng);
            let _ = store.save();
        }
    }

    Ok(Json(adj))
}

async fn sdcp_estimate_upload(
    Json(req): Json<EstimateUploadRequest>,
) -> Result<Json<EstimateUploadResponse>, ApiError> {
    if req.file_size_bytes == 0 {
        return Err(ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: "file_size_bytes must be > 0".to_string(),
            details: None,
        });
    }
    let ip_clean = req.ip.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(ip) = ip_clean {
        if ip.parse::<std::net::IpAddr>().is_err() {
            return Err(ApiError {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                code: "VALIDATION_ERROR",
                message: format!("invalid static IP '{ip}'"),
                details: None,
            });
        }
    }
    Ok(Json(EstimateUploadResponse {
        estimate: estimate_upload(req.file_size_bytes),
        discovery_udp_port: crate::net::sdcp_client::SDCP_DISCOVERY_PORT,
        ws_endpoint: ip_clean.map(SdcpV3Client::ws_url),
        upload_endpoint: ip_clean.map(SdcpV3Client::upload_url),
        camera_endpoint: ip_clean.map(SdcpV3Client::camera_url),
        hardware_todo: "TODO(hw): validate SDCP v3.0 upload & camera paths against Elegoo resin firmware",
    }))
}
