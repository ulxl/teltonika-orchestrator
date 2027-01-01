#![windows_subsystem = "windows"]

use rust_app::server::{self, AppState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tao::dpi::LogicalSize;
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use tokio::net::TcpListener;
use wry::WebViewBuilder;

/// Sent when the user agrees to close the app during an operation.
struct CloseConfirmed;

fn close_question() -> (&'static str, &'static str) {
    if rust_app::config::is_indonesian() {
        (
            "Masih ada operasi yang berjalan",
            "Menutup aplikasi sekarang akan menghentikan operasi tersebut.\n\n\
             Perangkat yang sedang di-update atau di-restore dapat berhenti di tengah proses.\n\n\
             Tetap tutup aplikasi?",
        )
    } else {
        (
            "Operation still running",
            "Closing now stops the current operation.\n\n\
             A device that is being updated or restored can be left unfinished.\n\n\
             Close anyway?",
        )
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    rust_app::updater::cleanup_old_executable();
    rust_app::job::remove_old_job_files();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let state = AppState::new();
    rt.spawn(rust_app::schedule::run_scheduler(state.clone()));

    let (port_tx, port_rx) = std::sync::mpsc::channel::<u16>();

    let server_state = state.clone();
    rt.spawn(async move {
        let listener = match TcpListener::bind("127.0.0.1:45678").await {
            Ok(l) => l,
            Err(_) => TcpListener::bind("127.0.0.1:0").await.expect("Failed to bind port"),
        };
        let local_addr = listener.local_addr().expect("Failed to get local address");
        port_tx.send(local_addr.port()).expect("Failed to send port");

        let app = server::create_router(server_state, local_addr.port());
        axum::serve(listener, app).await.expect("Server failed");
    });

    let port = port_rx.recv().expect("Failed to receive port");
    let server_url = format!("http://127.0.0.1:{}", port);

    let event_loop = EventLoopBuilder::<CloseConfirmed>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(concat!("Teltonika Orchestrator v", env!("CARGO_PKG_VERSION")))
        .with_inner_size(LogicalSize::new(1380.0, 860.0))
        .with_min_inner_size(LogicalSize::new(1024.0, 700.0))
        .build(&event_loop)?;

    // The token reaches only this window. It is never served over HTTP, where other programs could read it.
    let init_script = format!(
        "if (location.origin === '{}') {{ window.__SESSION_TOKEN = '{}'; }}",
        server_url, state.session_token
    );
    let allowed_prefix = format!("{}/", server_url);

    let _webview = WebViewBuilder::new()
        .with_initialization_script(&init_script)
        .with_navigation_handler(move |url| url.starts_with(&allowed_prefix) || url.starts_with("blob:"))
        .with_url(&server_url)
        .build(&window)?;

    let proxy = event_loop.create_proxy();
    let asking = Arc::new(AtomicBool::new(false));
    let close_dialog = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .set_parent(&window);

    event_loop.run(move |event, _, control_flow| {
        let _ = &_webview;
        *control_flow = ControlFlow::Wait;
        match event {
            tao::event::Event::WindowEvent { event: tao::event::WindowEvent::CloseRequested, .. } => {
                if !state.job.is_busy() && !state.update.is_active() {
                    *control_flow = ControlFlow::Exit;
                } else if !asking.swap(true, Ordering::SeqCst) {
                    // Asked on another thread, so the window keeps showing progress.
                    let (dialog, proxy, asking) = (close_dialog.clone(), proxy.clone(), asking.clone());
                    std::thread::spawn(move || {
                        let (title, text) = close_question();
                        let answer = dialog.set_title(title).set_description(text).show();
                        asking.store(false, Ordering::SeqCst);
                        if answer == rfd::MessageDialogResult::Yes {
                            let _ = proxy.send_event(CloseConfirmed);
                        }
                    });
                }
            }
            tao::event::Event::UserEvent(CloseConfirmed) => *control_flow = ControlFlow::Exit,
            _ => {}
        }
    });
}
