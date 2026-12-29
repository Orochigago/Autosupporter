use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use autosupporter::core::plate::PlateStore;
use autosupporter::core::slicer::sidecar_status;

fn resolve_resource_dir(name: &str) -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let candidate = exe_dir.join(name);
            if candidate.exists() {
                return candidate;
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name)
}

#[cfg(target_os = "windows")]
fn open_browser(url: &str) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}

#[cfg(not(target_os = "windows"))]
fn open_browser(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[tokio::main]
async fn main() {
    let no_open = std::env::args().any(|a| a == "--no-open")
        || std::env::var("NO_OPEN").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3080);

    let data_dir = resolve_resource_dir("data");
    let web_dir = resolve_resource_dir("web");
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
        engine: Arc::new(std::sync::RwLock::new(TriangulationEngine::new(db))),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
        plate: Arc::new(Mutex::new(plate)),
        data_dir,
        exports_dir,
    };

    let app = build_router(state, web_dir);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let url = format!("http://{addr}");
    println!("Autosupporter workbench listening on {url}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");

    if !no_open {
        open_browser(&url);
    }

    axum::serve(listener, app)
        .await
        .expect("server exited with error");
}
