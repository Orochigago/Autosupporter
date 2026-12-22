use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;

use crate::core::calibration::{apply_feedback, CalibrationAdjustment, CalibrationState, PrintFeedback};
use crate::core::engine::{EngineError, TriangulationEngine};
use crate::core::models::{PrinterSpec, ResinSpec, TriangulationRequest, TriangulationResult};
use crate::net::sdcp_client::{estimate_upload, SdcpV3Client, UploadEstimate};

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<TriangulationEngine>,
    pub calibrations: Arc<Mutex<HashMap<(String, String), CalibrationState>>>,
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
}

#[derive(Debug, Serialize)]
pub struct PrintersResponse {
    pub printers: Vec<PrinterSpec>,
}

#[derive(Debug, Serialize)]
pub struct ResinsResponse {
    pub resins: Vec<ResinSpec>,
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
        .route("/api/triangulate", post(triangulate))
        .route("/api/calibration/feedback", post(calibration_feedback))
        .route("/api/network/sdcp/estimate-upload", post(sdcp_estimate_upload))
        .fallback_service(ServeDir::new(web_dir))
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        printers_count: state.engine.db().printers.len(),
        resins_count: state.engine.db().resins.len(),
    })
}

async fn list_printers(State(state): State<AppState>) -> Json<PrintersResponse> {
    Json(PrintersResponse {
        printers: state.engine.db().printers.clone(),
    })
}

async fn list_resins(State(state): State<AppState>) -> Json<ResinsResponse> {
    Json(ResinsResponse {
        resins: state.engine.db().resins.clone(),
    })
}

async fn triangulate(
    State(state): State<AppState>,
    Json(req): Json<TriangulationRequest>,
) -> Result<Json<TriangulationResult>, ApiError> {
    state.engine.triangulate(&req).map(Json).map_err(|e| match e {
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
    if state.engine.db().find_printer(&req.printer_id).is_none() {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: format!("unknown printer_id '{}'", req.printer_id),
            details: None,
        });
    }
    if state.engine.db().find_resin(&req.resin_id).is_none() {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            code: "RESOURCE_NOT_FOUND",
            message: format!("unknown resin_id '{}'", req.resin_id),
            details: None,
        });
    }
    let mut map = state.calibrations.lock().map_err(|_| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: "INTERNAL_ERROR",
        message: "calibration state lock poisoned".to_string(),
        details: None,
    })?;
    let entry = map
        .entry((req.printer_id.clone(), req.resin_id.clone()))
        .or_insert_with(|| CalibrationState::new(req.printer_id, req.resin_id));
    Ok(Json(apply_feedback(entry, req.feedback)))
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
