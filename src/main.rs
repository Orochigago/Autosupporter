use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use autosupporter::core::plate::PlateStore;
use autosupporter::core::slicer::sidecar_status;

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3080);

    let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    let web_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web");
    let exports_dir = data_dir.join("exports");

    let db = DatabaseRegistry::load_from_dir(&data_dir).unwrap_or_else(|e| {
        eprintln!("Failed to load databases from {}: {e}", data_dir.display());
        std::process::exit(1);
    });

    let plate = PlateStore::load(&data_dir).unwrap_or_else(|e| {
        eprintln!("Failed to initialize plate store: {e}");
        std::process::exit(1);
    });

    let sc = sidecar_status();
    println!(
        "Loaded {} printers, {} resins, {} models on plate",
        db.printers.len(),
        db.resins.len(),
        plate.state.models.len()
    );
    println!(
        "Sidecars — PrusaSlicer: {}, UVtools: {}",
        sc.prusa_slicer_path.as_deref().unwrap_or("missing"),
        sc.uvtools_path.as_deref().unwrap_or("missing")
    );

    let state = AppState {
        engine: Arc::new(TriangulationEngine::new(db)),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
        plate: Arc::new(Mutex::new(plate)),
        exports_dir,
    };

    let app = build_router(state, web_dir);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    println!("Autosupporter workbench listening on http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");
    axum::serve(listener, app)
        .await
        .expect("server exited with error");
}
