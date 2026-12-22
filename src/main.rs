use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3080);

    let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    let web_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web");

    let db = DatabaseRegistry::load_from_dir(&data_dir).unwrap_or_else(|e| {
        eprintln!("Failed to load databases from {}: {e}", data_dir.display());
        std::process::exit(1);
    });

    println!(
        "Loaded {} printers and {} resins from {}",
        db.printers.len(),
        db.resins.len(),
        data_dir.display()
    );

    let state = AppState {
        engine: Arc::new(TriangulationEngine::new(db)),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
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
