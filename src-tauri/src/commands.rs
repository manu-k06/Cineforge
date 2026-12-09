use crate::server::BackendInfo;
use crate::services::vlc_player::{VlcCommand, VlcPlayerService};
use std::sync::Arc;
use tauri::State;

pub struct VlcState(pub Result<Arc<VlcPlayerService>, String>);

fn get_vlc<'a>(state: &'a State<'_, VlcState>) -> Result<&'a Arc<VlcPlayerService>, String> {
    match &state.0 {
        Ok(svc) => Ok(svc),
        Err(err) => Err(err.clone()),
    }
}

/// Tauri command invoked by the desktop frontend to discover the local Axum backend address.
#[tauri::command]
pub fn get_backend_info(state: State<'_, BackendInfo>) -> BackendInfo {
    state.inner().clone()
}

#[tauri::command]
pub fn vlc_set_bounds(
    state: State<'_, VlcState>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    visible: bool,
    clip_top: Option<i32>,
    clip_bottom: Option<i32>,
) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetBounds {
        x,
        y,
        width,
        height,
        visible,
        clip_top: clip_top.unwrap_or(0),
        clip_bottom: clip_bottom.unwrap_or(height),
    })
}

#[tauri::command]
pub fn vlc_load(
    state: State<'_, VlcState>,
    url: String,
    start_time_ms: Option<i64>,
) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::Load { url, start_time_ms })
}

#[tauri::command]
pub fn vlc_play(state: State<'_, VlcState>) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::Play)
}

#[tauri::command]
pub fn vlc_pause(state: State<'_, VlcState>) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::Pause)
}

#[tauri::command]
pub fn vlc_set_paused(state: State<'_, VlcState>, paused: bool) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetPaused { paused })
}

#[tauri::command]
pub fn vlc_toggle_play(state: State<'_, VlcState>) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::TogglePlay)
}

#[tauri::command]
pub fn vlc_stop(state: State<'_, VlcState>) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::Stop)
}

#[tauri::command]
pub fn vlc_seek(state: State<'_, VlcState>, time_ms: i64) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::Seek { time_ms })
}

#[tauri::command]
pub fn vlc_set_volume(state: State<'_, VlcState>, volume: i32) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetVolume { volume })
}

#[tauri::command]
pub fn vlc_set_mute(state: State<'_, VlcState>, muted: bool) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetMute { muted })
}

#[tauri::command]
pub fn vlc_set_audio_track(state: State<'_, VlcState>, track_id: i32) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetAudioTrack { track_id })
}

#[tauri::command]
pub fn vlc_set_subtitle_track(state: State<'_, VlcState>, track_id: i32) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetSubtitleTrack { track_id })
}

#[tauri::command]
pub fn vlc_load_subtitle_content(
    state: State<'_, VlcState>,
    content: String,
    extension: String,
) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::LoadSubtitleContent { content, extension })
}

#[tauri::command]
pub fn vlc_set_subtitle_delay(state: State<'_, VlcState>, delay_ms: i64) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetSubtitleDelay { delay_ms })
}

#[tauri::command]
pub fn vlc_set_display_mode(
    state: State<'_, VlcState>,
    mode: String,
    viewport_width: i32,
    viewport_height: i32,
) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetDisplayMode {
        mode,
        viewport_width,
        viewport_height,
    })
}

#[cfg(not(test))]
#[tauri::command]
pub fn vlc_set_cursor_hidden(state: State<'_, VlcState>, hidden: bool) -> Result<(), String> {
    get_vlc(&state)?.send(VlcCommand::SetCursorHidden { hidden })
}

#[cfg(not(test))]
#[tauri::command]
pub fn vlc_set_fullscreen(window: tauri::WebviewWindow, fullscreen: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    crate::services::vlc_player::win_host::set_host_cursor_hidden(false);
    window
        .set_fullscreen(fullscreen)
        .map_err(|e| format!("Failed to toggle fullscreen: {e}"))?;
    #[cfg(target_os = "windows")]
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            crate::services::vlc_player::win_host::ensure_behind_webview(
                hwnd.0 as windows_sys::Win32::Foundation::HWND,
                std::ptr::null_mut(),
            );
        }
    }
    window
        .is_fullscreen()
        .map_err(|e| format!("Failed to read fullscreen state: {e}"))
}

#[cfg(not(test))]
#[tauri::command]
pub fn vlc_get_fullscreen(window: tauri::WebviewWindow) -> Result<bool, String> {
    window
        .is_fullscreen()
        .map_err(|e| format!("Failed to read fullscreen state: {e}"))
}
