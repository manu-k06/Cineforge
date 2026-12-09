pub mod api;
pub mod commands;
pub mod config;
pub mod models;
pub mod server;
pub mod services;

#[cfg(not(test))]
use commands::VlcState;
#[cfg(not(test))]
use services::vlc_player::{VlcCommand, VlcPlayerService};
#[cfg(not(test))]
use std::sync::Arc;
use std::sync::Mutex;
#[cfg(not(test))]
use tauri::Manager;
use tokio::sync::oneshot;

pub struct ShutdownState(pub Mutex<Option<oneshot::Sender<()>>>);
#[cfg(not(test))]
pub struct RustStreamerState(
    pub Arc<services::telegram_streamer::TelegramStreamerService>,
);

#[cfg(not(test))]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    config::load_env_files();
    let config = config::ServerConfig::default();
    let running_server = tauri::async_runtime::block_on(async {
        server::start_server(config).await
    })
    .expect("failed to start local Axum API service");

    let backend_info = running_server.info.clone();
    let shutdown_tx = running_server.shutdown_tx;
    let rust_streamer_service = running_server.rust_streamer;

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_log::Builder::default()
                .level(log::LevelFilter::Info)
                .build(),
        )
        .setup(|app| {
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                if let Err(err) = app.deep_link().register("cineforge") {
                    log::warn!("Failed to register cineforge:// deep link scheme: {err}");
                }
            }
            let resource_dir = app.path().resource_dir().ok();
            let vlc_result = VlcPlayerService::initialize_async(resource_dir.as_deref());

            if let Ok(ref vlc) = vlc_result {
                if let Some(window) = app.get_webview_window("main") {
                    #[cfg(target_os = "windows")]
                    {
                        if let Ok(hwnd) = window.hwnd() {
                            match unsafe {
                                services::vlc_player::win_host::create_child_host(hwnd.0 as isize)
                            } {
                                Ok(child_hwnd) => {
                                    let _ = vlc.send(VlcCommand::AttachHost {
                                        child_hwnd,
                                        app_handle: app.handle().clone(),
                                    });
                                }
                                Err(err) => {
                                    log::error!("Failed to create LibVLC child host window: {err}");
                                }
                            }
                        }
                    }
                }
            } else if let Err(ref err) = vlc_result {
                log::error!("Embedded LibVLC initialization failed: {err}");
            }

            app.manage(VlcState(vlc_result));
            Ok(())
        })
        .manage(backend_info)
        .manage(ShutdownState(Mutex::new(shutdown_tx)))
        .manage(RustStreamerState(rust_streamer_service))
        .invoke_handler(tauri::generate_handler![
            commands::get_backend_info,
            commands::vlc_set_bounds,
            commands::vlc_load,
            commands::vlc_play,
            commands::vlc_pause,
            commands::vlc_set_paused,
            commands::vlc_toggle_play,
            commands::vlc_stop,
            commands::vlc_seek,
            commands::vlc_set_volume,
            commands::vlc_set_mute,
            commands::vlc_set_audio_track,
            commands::vlc_set_subtitle_track,
            commands::vlc_load_subtitle_content,
            commands::vlc_set_subtitle_delay,
            commands::vlc_set_display_mode,
            commands::vlc_set_cursor_hidden,
            commands::vlc_set_fullscreen,
            commands::vlc_get_fullscreen,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            log::info!("Application exiting, shutting down LibVLC, Rust streamer, and local Axum server...");
            if let Some(vlc_state) = app_handle.try_state::<VlcState>() {
                if let Ok(ref vlc) = vlc_state.0 {
                    let _ = vlc.send(VlcCommand::Shutdown);
                }
            }
            let mut sent_server_shutdown = false;
            if let Some(state) = app_handle.try_state::<ShutdownState>() {
                if let Ok(mut lock) = state.0.lock() {
                    if let Some(tx) = lock.take() {
                        sent_server_shutdown = tx.send(()).is_ok();
                    }
                }
            }
            // Axum graceful shutdown owns stopping RustStreamerService once; only fall back
            // defensively here if the server shutdown channel was already consumed.
            if !sent_server_shutdown {
                if let Some(rust_state) = app_handle.try_state::<RustStreamerState>() {
                    let rust_streamer = Arc::clone(&rust_state.0);
                    tauri::async_runtime::block_on(async move {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_secs(5),
                            rust_streamer.stop(),
                        )
                        .await;
                    });
                }
            }
        }
    });
}
