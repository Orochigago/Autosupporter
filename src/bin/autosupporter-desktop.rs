#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use autosupporter::api::{build_router, AppState};
use autosupporter::core::db::DatabaseRegistry;
use autosupporter::core::engine::TriangulationEngine;
use autosupporter::core::plate::PlateStore;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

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

fn main() {
    let preferred_port: u16 = std::env::var("PORT")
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

    let state = AppState {
        engine: Arc::new(std::sync::RwLock::new(TriangulationEngine::new(db))),
        calibrations: Arc::new(Mutex::new(HashMap::new())),
        plate: Arc::new(Mutex::new(plate)),
        data_dir,
        exports_dir,
    };

    let (ready_tx, ready_rx) = mpsc::channel::<Result<String, String>>();
    thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("Failed to build runtime: {e}")));
                return;
            }
        };

        rt.block_on(async move {
            let app = build_router(state, web_dir);
            let preferred_addr = SocketAddr::from(([127, 0, 0, 1], preferred_port));
            let listener = match tokio::net::TcpListener::bind(preferred_addr).await {
                Ok(l) => l,
                Err(_) => {
                    let fallback = SocketAddr::from(([127, 0, 0, 1], 0));
                    match tokio::net::TcpListener::bind(fallback).await {
                        Ok(l) => l,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!("Failed to bind server: {e}")));
                            return;
                        }
                    }
                }
            };

            let url = match listener.local_addr() {
                Ok(a) => format!("http://{a}"),
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("Failed to read local addr: {e}")));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(url));
            let _ = axum::serve(listener, app).await;
        });
    });

    let url = match ready_rx.recv() {
        Ok(Ok(u)) => u,
        Ok(Err(e)) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
        Err(_) => {
            eprintln!("Server thread exited unexpectedly");
            std::process::exit(1);
        }
    };

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Autosupporter — MSLA Workbench")
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_min_inner_size(LogicalSize::new(1024.0, 680.0))
        .build(&event_loop)
        .expect("failed to create native window");

    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .build(&window)
        .expect("failed to create WebView2 view");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}
