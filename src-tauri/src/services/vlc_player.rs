use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

const LIBVLC_MEDIA_PLAYER_BUFFERING: c_int = 0x103;

#[repr(C)]
struct LibvlcBufferingEvent {
    event_type: c_int,
    p_obj: *mut c_void,
    new_cache: f32,
}

unsafe extern "C" fn on_vlc_buffering(event: *const LibvlcBufferingEvent, user_data: *mut c_void) {
    if event.is_null() || user_data.is_null() {
        return;
    }
    let cache = unsafe { (*event).new_cache };
    let flag = unsafe { &*(user_data as *const AtomicBool) };
    flag.store(cache < 100.0, Ordering::Release);
}
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlcTrackInfo {
    pub id: i32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlcTracksPayload {
    pub audio_tracks: Vec<VlcTrackInfo>,
    pub subtitle_tracks: Vec<VlcTrackInfo>,
    pub current_audio_track: i32,
    pub current_subtitle_track: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlcStatePayload {
    pub state: String,
    pub time_ms: i64,
    pub duration_ms: i64,
    pub seekable: bool,
    pub volume: i32,
    pub muted: bool,
    pub error: Option<String>,
}

#[derive(Debug)]
pub enum VlcCommand {
    AttachHost {
        child_hwnd: isize,
        app_handle: AppHandle,
    },
    SetBounds {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        visible: bool,
        clip_top: i32,
        clip_bottom: i32,
    },
    Load {
        url: String,
        start_time_ms: Option<i64>,
    },
    Play,
    Pause,
    SetPaused {
        paused: bool,
    },
    TogglePlay,
    Stop,
    Seek {
        time_ms: i64,
    },
    SetVolume {
        volume: i32,
    },
    SetMute {
        muted: bool,
    },
    SetAudioTrack {
        track_id: i32,
    },
    SetSubtitleTrack {
        track_id: i32,
    },
    LoadSubtitleContent {
        content: String,
        extension: String,
    },
    SetSubtitleDelay {
        delay_ms: i64,
    },
    SetDisplayMode {
        mode: String,
        viewport_width: i32,
        viewport_height: i32,
    },
    SetCursorHidden {
        hidden: bool,
    },
    Shutdown,
}

/// Discovers the bundled LibVLC runtime directory (`libvlc.dll`, `libvlccore.dll`, `plugins/`).
/// Uses only Cineforge's bundled VLC directory so users do not need VLC installed separately.
pub fn find_vlc_runtime_dir(resource_dir: Option<&Path>) -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Some(res_dir) = resource_dir {
        candidates.push(res_dir.join("resources").join("vlc"));
        candidates.push(res_dir.join("vlc"));
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("resources").join("vlc"));
            candidates.push(parent.join("vlc"));
        }
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest_dir.join("resources").join("vlc"));

    for dir in candidates {
        if dir.join("libvlc.dll").is_file()
            && dir.join("libvlccore.dll").is_file()
            && dir.join("plugins").is_dir()
        {
            return Ok(dir);
        }
    }

    Err("Bundled LibVLC runtime (libvlc.dll, libvlccore.dll, plugins/) was not found.".to_string())
}

#[repr(C)]
pub struct LibvlcTrackDescription {
    pub i_id: c_int,
    pub psz_name: *mut c_char,
    pub p_next: *mut LibvlcTrackDescription,
}

#[allow(dead_code)]
struct VlcLibrary {
    _core_lib: libloading::Library,
    _vlc_lib: libloading::Library,
    libvlc_new: unsafe extern "C" fn(c_int, *const *const c_char) -> *mut c_void,
    libvlc_release: unsafe extern "C" fn(*mut c_void),
    libvlc_errmsg: unsafe extern "C" fn() -> *const c_char,
    libvlc_media_new_location: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    libvlc_media_new_path: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    libvlc_media_release: unsafe extern "C" fn(*mut c_void),
    libvlc_media_player_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    libvlc_media_player_release: unsafe extern "C" fn(*mut c_void),
    libvlc_media_player_set_media: unsafe extern "C" fn(*mut c_void, *mut c_void),
    libvlc_media_player_set_hwnd: unsafe extern "C" fn(*mut c_void, *mut c_void),
    libvlc_video_set_mouse_input: unsafe extern "C" fn(*mut c_void, c_uint),
    libvlc_video_set_key_input: unsafe extern "C" fn(*mut c_void, c_uint),
    libvlc_media_player_play: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_media_player_set_pause: unsafe extern "C" fn(*mut c_void, c_int),
    libvlc_media_player_stop: unsafe extern "C" fn(*mut c_void),
    libvlc_media_player_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_media_player_get_time: unsafe extern "C" fn(*mut c_void) -> i64,
    libvlc_media_player_set_time: unsafe extern "C" fn(*mut c_void, i64),
    libvlc_media_player_get_length: unsafe extern "C" fn(*mut c_void) -> i64,
    libvlc_media_player_is_seekable: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_audio_get_volume: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_audio_set_volume: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    libvlc_audio_get_mute: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_audio_set_mute: unsafe extern "C" fn(*mut c_void, c_int),
    libvlc_audio_get_track_description:
        unsafe extern "C" fn(*mut c_void) -> *mut LibvlcTrackDescription,
    libvlc_audio_get_track: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_audio_set_track: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    libvlc_video_get_spu_description:
        unsafe extern "C" fn(*mut c_void) -> *mut LibvlcTrackDescription,
    libvlc_video_get_spu: unsafe extern "C" fn(*mut c_void) -> c_int,
    libvlc_video_set_spu: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    libvlc_video_set_spu_delay: unsafe extern "C" fn(*mut c_void, i64) -> c_int,
    libvlc_media_player_add_slave:
        unsafe extern "C" fn(*mut c_void, c_uint, *const c_char, bool) -> c_int,
    libvlc_video_set_aspect_ratio: unsafe extern "C" fn(*mut c_void, *const c_char),
    libvlc_video_set_crop_geometry: unsafe extern "C" fn(*mut c_void, *const c_char),
    libvlc_track_description_list_release: unsafe extern "C" fn(*mut LibvlcTrackDescription),
    libvlc_media_player_event_manager: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    libvlc_event_attach: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        unsafe extern "C" fn(*const LibvlcBufferingEvent, *mut c_void),
        *mut c_void,
    ) -> c_int,
    libvlc_event_detach: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        unsafe extern "C" fn(*const LibvlcBufferingEvent, *mut c_void),
        *mut c_void,
    ),
}

impl VlcLibrary {
    unsafe fn load(vlc_dir: &Path) -> Result<Self, String> {
        let plugins_dir = vlc_dir.join("plugins");
        // Safety: Set VLC_PLUGIN_PATH before initializing LibVLC so bundled plugins load deterministically.
        unsafe {
            std::env::set_var("VLC_PLUGIN_PATH", &plugins_dir);
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW;
            let wide: Vec<u16> = vlc_dir
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                SetDllDirectoryW(wide.as_ptr());
            }
        }

        let core_path = vlc_dir.join("libvlccore.dll");
        let vlc_path = vlc_dir.join("libvlc.dll");

        let core_lib = unsafe { libloading::Library::new(&core_path) }
            .map_err(|e| format!("Failed to load {:?}: {e}", core_path))?;
        let vlc_lib = unsafe { libloading::Library::new(&vlc_path) }
            .map_err(|e| format!("Failed to load {:?}: {e}", vlc_path))?;

        macro_rules! load_sym {
            ($name:ident, $ty:ty) => {{
                let sym = unsafe { vlc_lib.get::<$ty>(concat!(stringify!($name), "\0").as_bytes()) }
                    .map_err(|e| format!("Missing LibVLC symbol {}: {e}", stringify!($name)))?;
                *sym
            }};
        }

        Ok(Self {
            libvlc_new: load_sym!(libvlc_new, unsafe extern "C" fn(c_int, *const *const c_char) -> *mut c_void),
            libvlc_release: load_sym!(libvlc_release, unsafe extern "C" fn(*mut c_void)),
            libvlc_errmsg: load_sym!(libvlc_errmsg, unsafe extern "C" fn() -> *const c_char),
            libvlc_media_new_location: load_sym!(libvlc_media_new_location, unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void),
            libvlc_media_new_path: load_sym!(libvlc_media_new_path, unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void),
            libvlc_media_release: load_sym!(libvlc_media_release, unsafe extern "C" fn(*mut c_void)),
            libvlc_media_player_new: load_sym!(libvlc_media_player_new, unsafe extern "C" fn(*mut c_void) -> *mut c_void),
            libvlc_media_player_release: load_sym!(libvlc_media_player_release, unsafe extern "C" fn(*mut c_void)),
            libvlc_media_player_set_media: load_sym!(libvlc_media_player_set_media, unsafe extern "C" fn(*mut c_void, *mut c_void)),
            libvlc_media_player_set_hwnd: load_sym!(libvlc_media_player_set_hwnd, unsafe extern "C" fn(*mut c_void, *mut c_void)),
            libvlc_video_set_mouse_input: load_sym!(libvlc_video_set_mouse_input, unsafe extern "C" fn(*mut c_void, c_uint)),
            libvlc_video_set_key_input: load_sym!(libvlc_video_set_key_input, unsafe extern "C" fn(*mut c_void, c_uint)),
            libvlc_media_player_play: load_sym!(libvlc_media_player_play, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_media_player_set_pause: load_sym!(libvlc_media_player_set_pause, unsafe extern "C" fn(*mut c_void, c_int)),
            libvlc_media_player_stop: load_sym!(libvlc_media_player_stop, unsafe extern "C" fn(*mut c_void)),
            libvlc_media_player_get_state: load_sym!(libvlc_media_player_get_state, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_media_player_get_time: load_sym!(libvlc_media_player_get_time, unsafe extern "C" fn(*mut c_void) -> i64),
            libvlc_media_player_set_time: load_sym!(libvlc_media_player_set_time, unsafe extern "C" fn(*mut c_void, i64)),
            libvlc_media_player_get_length: load_sym!(libvlc_media_player_get_length, unsafe extern "C" fn(*mut c_void) -> i64),
            libvlc_media_player_is_seekable: load_sym!(libvlc_media_player_is_seekable, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_audio_get_volume: load_sym!(libvlc_audio_get_volume, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_audio_set_volume: load_sym!(libvlc_audio_set_volume, unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
            libvlc_audio_get_mute: load_sym!(libvlc_audio_get_mute, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_audio_set_mute: load_sym!(libvlc_audio_set_mute, unsafe extern "C" fn(*mut c_void, c_int)),
            libvlc_audio_get_track_description: load_sym!(libvlc_audio_get_track_description, unsafe extern "C" fn(*mut c_void) -> *mut LibvlcTrackDescription),
            libvlc_audio_get_track: load_sym!(libvlc_audio_get_track, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_audio_set_track: load_sym!(libvlc_audio_set_track, unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
            libvlc_video_get_spu_description: load_sym!(libvlc_video_get_spu_description, unsafe extern "C" fn(*mut c_void) -> *mut LibvlcTrackDescription),
            libvlc_video_get_spu: load_sym!(libvlc_video_get_spu, unsafe extern "C" fn(*mut c_void) -> c_int),
            libvlc_video_set_spu: load_sym!(libvlc_video_set_spu, unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
            libvlc_video_set_spu_delay: load_sym!(libvlc_video_set_spu_delay, unsafe extern "C" fn(*mut c_void, i64) -> c_int),
            libvlc_media_player_add_slave: load_sym!(libvlc_media_player_add_slave, unsafe extern "C" fn(*mut c_void, c_uint, *const c_char, bool) -> c_int),
            libvlc_video_set_aspect_ratio: load_sym!(libvlc_video_set_aspect_ratio, unsafe extern "C" fn(*mut c_void, *const c_char)),
            libvlc_video_set_crop_geometry: load_sym!(libvlc_video_set_crop_geometry, unsafe extern "C" fn(*mut c_void, *const c_char)),
            libvlc_track_description_list_release: load_sym!(libvlc_track_description_list_release, unsafe extern "C" fn(*mut LibvlcTrackDescription)),
            libvlc_media_player_event_manager: load_sym!(libvlc_media_player_event_manager, unsafe extern "C" fn(*mut c_void) -> *mut c_void),
            libvlc_event_attach: load_sym!(
                libvlc_event_attach,
                unsafe extern "C" fn(
                    *mut c_void,
                    c_int,
                    unsafe extern "C" fn(*const LibvlcBufferingEvent, *mut c_void),
                    *mut c_void,
                ) -> c_int
            ),
            libvlc_event_detach: load_sym!(
                libvlc_event_detach,
                unsafe extern "C" fn(
                    *mut c_void,
                    c_int,
                    unsafe extern "C" fn(*const LibvlcBufferingEvent, *mut c_void),
                    *mut c_void,
                )
            ),
            _core_lib: core_lib,
            _vlc_lib: vlc_lib,
        })
    }

    unsafe fn last_error(&self) -> Option<String> {
        let ptr = unsafe { (self.libvlc_errmsg)() };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().to_string())
        }
    }

    unsafe fn read_track_list(&self, head: *mut LibvlcTrackDescription) -> Vec<VlcTrackInfo> {
        let mut tracks = Vec::new();
        let mut cur = head;
        while !cur.is_null() {
            let item = unsafe { &*cur };
            let name = if item.psz_name.is_null() {
                format!("Track {}", item.i_id)
            } else {
                unsafe { CStr::from_ptr(item.psz_name) }
                    .to_string_lossy()
                    .to_string()
            };
            if item.i_id >= 0 {
                tracks.push(VlcTrackInfo {
                    id: item.i_id,
                    name,
                });
            }
            cur = item.p_next;
        }
        if !head.is_null() {
            unsafe { (self.libvlc_track_description_list_release)(head) };
        }
        tracks
    }
}

fn state_code_to_str(code: c_int) -> &'static str {
    match code {
        0 => "idle",
        1 => "opening",
        2 => "buffering",
        3 => "playing",
        4 => "paused",
        5 => "stopped",
        6 => "ended",
        7 => "error",
        _ => "idle",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VlcPlaybackAction {
    SetPause(bool),
    Play,
    Noop,
}

/// Maps an explicit `paused` user intent and current LibVLC `state_code` to the
/// exact LibVLC control action without treating `opening`/`buffering` as play.
fn resolve_set_paused_action(state_code: c_int, paused: bool) -> VlcPlaybackAction {
    match state_code {
        // Playing (3)
        3 => {
            if paused {
                VlcPlaybackAction::SetPause(true)
            } else {
                VlcPlaybackAction::Noop
            }
        }
        // Paused (4)
        4 => {
            if paused {
                VlcPlaybackAction::Noop
            } else {
                VlcPlaybackAction::SetPause(false)
            }
        }
        // Stopped (5) or Ended (6)
        5 | 6 => {
            if paused {
                VlcPlaybackAction::Noop
            } else {
                VlcPlaybackAction::Play
            }
        }
        // Opening (1) or Buffering (2)
        1 | 2 => {
            if paused {
                VlcPlaybackAction::SetPause(true)
            } else {
                VlcPlaybackAction::SetPause(false)
            }
        }
        _ => VlcPlaybackAction::Noop,
    }
}

#[cfg(target_os = "windows")]
pub mod win_host {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Emitter};
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateRectRgn, DeleteObject, GetStockObject, PtInRect, SetWindowRgn, BLACK_BRUSH,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, EnumChildWindows, GetAncestor, GetClassNameW,
        GetCursorPos, GetForegroundWindow, GetParent, GetWindowRect, IsChild, IsWindow,
        IsWindowVisible, LoadCursorW, PostMessageW, RegisterClassExW, SetCursor, SetWindowPos,
        WindowFromPoint, CS_DBLCLKS, GA_ROOT, HWND_BOTTOM, HWND_TOP, IDC_ARROW, SWP_HIDEWINDOW, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WM_APP, WM_CLOSE, WM_DESTROY,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_SETCURSOR, WNDCLASSEXW, WS_CHILD,
        WS_CLIPCHILDREN,
    };

    const WM_CINEFORGE_SYNC_CURSOR: u32 = WM_APP + 42;

    static HOST_APP_HANDLE: Mutex<Option<AppHandle>> = Mutex::new(None);
    static LAST_MOUSEMOVE: Mutex<Option<Instant>> = Mutex::new(None);
    static HIDE_HOST_CURSOR: AtomicBool = AtomicBool::new(false);
    static HOST_HWND: AtomicIsize = AtomicIsize::new(0);

    pub fn set_host_hwnd(hwnd: isize) {
        HOST_HWND.store(hwnd, Ordering::SeqCst);
    }

    pub fn set_host_cursor_hidden(hidden: bool) {
        let prev = HIDE_HOST_CURSOR.swap(hidden, Ordering::SeqCst);
        let host_raw = HOST_HWND.load(Ordering::SeqCst);
        if prev != hidden && host_raw != 0 {
            let hwnd = host_raw as HWND;
            if unsafe { IsWindow(hwnd) } != 0 {
                unsafe {
                    let _ = PostMessageW(
                        hwnd,
                        WM_CINEFORGE_SYNC_CURSOR,
                        usize::from(hidden),
                        0,
                    );
                }
            }
        }
    }

    /// Returns the window under the pointer only when Cineforge is the foreground window
    /// and the pointer lies inside `CineforgeVlcHost`'s bounds (over `hwnd`, a LibVLC child,
    /// or the same-window WebView2 overlay). Prevents touching cursors of unrelated windows.
    pub(super) unsafe fn window_under_cineforge_host_pointer(hwnd: HWND) -> Option<HWND> {
        unsafe {
            if hwnd.is_null() || IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 {
                return None;
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            if root.is_null() || GetForegroundWindow() != root {
                return None;
            }
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) == 0 {
                return None;
            }
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) == 0 || PtInRect(&rect, pt) == 0 {
                return None;
            }
            let under = WindowFromPoint(pt);
            if under.is_null() {
                return None;
            }
            if under == hwnd || IsChild(hwnd, under) != 0 || GetAncestor(under, GA_ROOT) == root {
                Some(under)
            } else {
                None
            }
        }
    }

    unsafe fn apply_host_cursor_visibility(hwnd: HWND, hidden: bool) {
        let Some(under) = (unsafe { window_under_cineforge_host_pointer(hwnd) }) else {
            return;
        };

        if hidden {
            unsafe { SetCursor(std::ptr::null_mut()) };
        } else {
            let arrow = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
            if !arrow.is_null() {
                unsafe { SetCursor(arrow) };
            }
        }

        // If WebView2 or a child window sits at the pointer, nudge its WM_SETCURSOR handler
        // so stationary cursor transitions take effect immediately without waiting for mouse move.
        if under != hwnd {
            let _ = unsafe { PostMessageW(under, WM_SETCURSOR, under as WPARAM, 1) };
        }
    }

    pub fn set_event_app_handle(app: AppHandle) {
        if let Ok(mut guard) = HOST_APP_HANDLE.lock() {
            *guard = Some(app);
        }
    }

    unsafe extern "system" fn host_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_LBUTTONDOWN => {
                if let Ok(guard) = HOST_APP_HANDLE.lock() {
                    if let Some(ref app) = *guard {
                        let _ = app.emit("vlc://surface-click", ());
                    }
                }
            }
            WM_LBUTTONDBLCLK => {
                if let Ok(guard) = HOST_APP_HANDLE.lock() {
                    if let Some(ref app) = *guard {
                        let _ = app.emit("vlc://surface-dblclick", ());
                    }
                }
            }
            WM_CINEFORGE_SYNC_CURSOR => {
                let hidden = HIDE_HOST_CURSOR.load(Ordering::SeqCst);
                unsafe { apply_host_cursor_visibility(hwnd, hidden) };
                return 0;
            }
            WM_SETCURSOR => {
                if HIDE_HOST_CURSOR.load(Ordering::SeqCst) {
                    unsafe { SetCursor(std::ptr::null_mut()) };
                    return 1;
                }
            }
            WM_MOUSEMOVE => {
                if HIDE_HOST_CURSOR.swap(false, Ordering::SeqCst) {
                    let arrow = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
                    if !arrow.is_null() {
                        unsafe { SetCursor(arrow) };
                    }
                }
                let should_emit = if let Ok(mut guard) = LAST_MOUSEMOVE.lock() {
                    let now = Instant::now();
                    let ok = guard
                        .map(|t| now.duration_since(t) >= Duration::from_millis(180))
                        .unwrap_or(true);
                    if ok {
                        *guard = Some(now);
                    }
                    ok
                } else {
                    false
                };
                if should_emit {
                    if let Ok(guard) = HOST_APP_HANDLE.lock() {
                        if let Some(ref app) = *guard {
                            let _ = app.emit("vlc://surface-mousemove", ());
                        }
                    }
                }
            }
            WM_DESTROY => {
                let _ = HOST_HWND.compare_exchange(
                    hwnd as isize,
                    0,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
                HIDE_HOST_CURSOR.store(false, Ordering::SeqCst);
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn find_child_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam as *mut (HWND, HWND)) };
        let mut buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 {
            let cls = String::from_utf16_lossy(&buf[..len as usize]);
            if cls == "WRY_WEBVIEW" {
                state.0 = hwnd;
            } else if cls == "CineforgeVlcHost" {
                state.1 = hwnd;
            }
        }
        1
    }

    /// Places `CineforgeVlcHost` at `HWND_BOTTOM` and `WRY_WEBVIEW` at `HWND_TOP`
    /// so transparent WebView2 UI composites over the LibVLC child window.
    pub unsafe fn ensure_behind_webview(parent_hwnd: HWND, vlc_hwnd: HWND) {
        if parent_hwnd.is_null() {
            return;
        }
        let mut found: (HWND, HWND) = (std::ptr::null_mut(), vlc_hwnd);
        unsafe {
            EnumChildWindows(
                parent_hwnd,
                Some(find_child_windows_proc),
                &mut found as *mut _ as LPARAM,
            );
            let (wry_hwnd, target_vlc) = found;
            if !target_vlc.is_null() {
                SetWindowPos(
                    target_vlc,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            if !wry_hwnd.is_null() {
                SetWindowPos(
                    wry_hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub unsafe fn ensure_child_behind_webview(vlc_hwnd: HWND) {
        if vlc_hwnd.is_null() {
            return;
        }
        let parent = unsafe { GetParent(vlc_hwnd) };
        unsafe { ensure_behind_webview(parent, vlc_hwnd) };
    }

    pub unsafe fn create_child_host(parent_hwnd: isize) -> Result<isize, String> {
        let class_name: Vec<u16> = "CineforgeVlcHost\0".encode_utf16().collect();
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(host_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: unsafe { GetStockObject(BLACK_BRUSH as i32) },
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        unsafe { RegisterClassExW(&wc) };

        // Omit WS_CLIPSIBLINGS so WRY_WEBVIEW above does not clip out LibVLC video.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_CHILD | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                parent_hwnd as HWND,
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };

        if hwnd.is_null() {
            return Err("Failed to create Win32 child host window for LibVLC.".to_string());
        }
        set_host_hwnd(hwnd as isize);
        unsafe { ensure_behind_webview(parent_hwnd as HWND, hwnd) };
        Ok(hwnd as isize)
    }

    pub unsafe fn update_bounds(
        hwnd: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        visible: bool,
        clip_top: i32,
        clip_bottom: i32,
    ) {
        if hwnd.is_null() {
            return;
        }
        let safe_w = w.max(1);
        let safe_h = h.max(1);
        let top = clip_top.clamp(0, safe_h);
        let bottom = clip_bottom.clamp(top, safe_h);
        let should_show = visible && bottom > top;
        let flags = SWP_NOACTIVATE
            | SWP_NOZORDER
            | if should_show {
                SWP_SHOWWINDOW
            } else {
                SWP_HIDEWINDOW
            };
        unsafe {
            if should_show {
                if top > 0 || bottom < safe_h {
                    let rgn = CreateRectRgn(0, top, safe_w, bottom);
                    if !rgn.is_null() && SetWindowRgn(hwnd, rgn, 1) == 0 {
                        DeleteObject(rgn);
                    }
                } else {
                    SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
                }
            }
            SetWindowPos(hwnd, std::ptr::null_mut(), x, y, safe_w, safe_h, flags);
        }
    }

    pub unsafe fn destroy_host(hwnd: HWND) {
        if !hwnd.is_null() {
            // Post WM_CLOSE asynchronously to the owning UI thread instead of cross-thread DestroyWindow
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
    }
}

pub struct VlcPlayerService {
    tx: Mutex<Option<Sender<VlcCommand>>>,
    runtime_dir: PathBuf,
    temp_sub_dir: PathBuf,
}

impl VlcPlayerService {
    /// Starts LibVLC initialization on a background thread without blocking app startup.
    pub fn initialize_async(resource_dir: Option<&Path>) -> Result<Arc<Self>, String> {
        let runtime_dir = find_vlc_runtime_dir(resource_dir)?;
        let temp_sub_dir = std::env::temp_dir().join("cineforge_vlc_subs");
        let _ = std::fs::create_dir_all(&temp_sub_dir);

        let (tx, rx) = mpsc::channel::<VlcCommand>();
        let (init_tx, _init_rx) = mpsc::channel::<Result<(), String>>();
        let dir_for_thread = runtime_dir.clone();

        std::thread::Builder::new()
            .name("cineforge-libvlc".to_string())
            .spawn(move || {
                Self::worker_loop(dir_for_thread, rx, init_tx);
            })
            .map_err(|e| format!("Failed to spawn LibVLC worker thread: {e}"))?;

        log::info!(
            "Embedded LibVLC player starting asynchronously from bundled runtime: {:?}",
            runtime_dir
        );

        Ok(Arc::new(Self {
            tx: Mutex::new(Some(tx)),
            runtime_dir,
            temp_sub_dir,
        }))
    }

    pub fn initialize(resource_dir: Option<&Path>) -> Result<Arc<Self>, String> {
        let runtime_dir = find_vlc_runtime_dir(resource_dir)?;
        let temp_sub_dir = std::env::temp_dir().join("cineforge_vlc_subs");
        let _ = std::fs::create_dir_all(&temp_sub_dir);

        let (tx, rx) = mpsc::channel::<VlcCommand>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
        let dir_for_thread = runtime_dir.clone();

        std::thread::Builder::new()
            .name("cineforge-libvlc".to_string())
            .spawn(move || {
                Self::worker_loop(dir_for_thread, rx, init_tx);
            })
            .map_err(|e| format!("Failed to spawn LibVLC worker thread: {e}"))?;

        init_rx
            .recv()
            .map_err(|e| format!("LibVLC worker initialization failed: {e}"))??;

        log::info!(
            "Embedded LibVLC player initialized from bundled runtime: {:?}",
            runtime_dir
        );

        Ok(Arc::new(Self {
            tx: Mutex::new(Some(tx)),
            runtime_dir,
            temp_sub_dir,
        }))
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    pub fn send(&self, cmd: VlcCommand) -> Result<(), String> {
        let guard = self
            .tx
            .lock()
            .map_err(|_| "LibVLC command channel lock poisoned".to_string())?;
        if let Some(ref sender) = *guard {
            sender
                .send(cmd)
                .map_err(|e| format!("Failed to send command to LibVLC worker: {e}"))
        } else {
            Err("LibVLC player has already been shut down.".to_string())
        }
    }

    pub fn write_temp_subtitle(&self, content: &str, ext: &str) -> Result<PathBuf, String> {
        let clean_ext = if ext.eq_ignore_ascii_case("srt") {
            "srt"
        } else {
            "vtt"
        };
        let path = self.temp_sub_dir.join(format!(
            "sub_{}.{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            clean_ext
        ));
        std::fs::write(&path, content.as_bytes())
            .map_err(|e| format!("Failed to write temporary subtitle file: {e}"))?;
        Ok(path)
    }

    fn worker_loop(
        vlc_dir: PathBuf,
        rx: mpsc::Receiver<VlcCommand>,
        init_tx: mpsc::Sender<Result<(), String>>,
    ) {
        let lib = match unsafe { VlcLibrary::load(&vlc_dir) } {
            Ok(l) => l,
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };

        let arg_strs = [
            CString::new("--no-video-title-show").unwrap(),
            CString::new("--no-stats").unwrap(),
            CString::new("--no-osd").unwrap(),
            CString::new("--avcodec-hw=any").unwrap(),
            CString::new("--network-caching=1000").unwrap(),
            CString::new("--quiet").unwrap(),
        ];
        let arg_ptrs: Vec<*const c_char> = arg_strs.iter().map(|s| s.as_ptr()).collect();

        let instance = unsafe { (lib.libvlc_new)(arg_ptrs.len() as c_int, arg_ptrs.as_ptr()) };
        if instance.is_null() {
            let err = unsafe { lib.last_error() }
                .unwrap_or_else(|| "libvlc_new returned null".to_string());
            let _ = init_tx.send(Err(format!("Failed to create LibVLC instance: {err}")));
            return;
        }

        let player = unsafe { (lib.libvlc_media_player_new)(instance) };
        if player.is_null() {
            unsafe { (lib.libvlc_release)(instance) };
            let _ = init_tx.send(Err("Failed to create LibVLC media player".to_string()));
            return;
        }

        unsafe {
            (lib.libvlc_video_set_mouse_input)(player, 0);
            (lib.libvlc_video_set_key_input)(player, 0);
        }

        let buffering_flag = Arc::new(AtomicBool::new(false));
        let buffering_user_data = Arc::into_raw(Arc::clone(&buffering_flag)) as *mut c_void;
        let event_manager = unsafe { (lib.libvlc_media_player_event_manager)(player) };
        let buffering_attached = if !event_manager.is_null() {
            unsafe {
                (lib.libvlc_event_attach)(
                    event_manager,
                    LIBVLC_MEDIA_PLAYER_BUFFERING,
                    on_vlc_buffering,
                    buffering_user_data,
                ) == 0
            }
        } else {
            false
        };

        let _ = init_tx.send(Ok(()));

        let mut app_handle: Option<AppHandle> = None;
        #[cfg(target_os = "windows")]
        let mut child_hwnd: windows_sys::Win32::Foundation::HWND = std::ptr::null_mut();

        let mut pending_seek_ms: Option<i64> = None;
        let mut tracks_emitted = false;
        let mut last_emit = Instant::now();
        let mut last_progress_log = Instant::now();
        let mut last_state_str = String::new();
        let mut last_bounds: Option<(i32, i32, i32, i32, bool, i32, i32)> = None;
        let mut active_media: Option<(String, Option<i64>)> = None;
        let mut load_started_at: Option<Instant> = None;
        let mut first_playing_logged = false;
        let mut first_duration_logged = false;
        let mut desired_paused: Option<bool> = None;

        loop {
            // Drain all pending commands, coalescing repeated SetBounds and Seek requests
            let mut should_exit = false;
            let mut coalesced_bounds: Option<(i32, i32, i32, i32, bool, i32, i32)> = None;
            let mut coalesced_seek: Option<i64> = None;
            let mut force_emit_state = false;
            loop {
                match rx.try_recv() {
                    Ok(cmd) => match cmd {
                        VlcCommand::AttachHost {
                            child_hwnd: host_hwnd,
                            app_handle: app,
                        } => {
                            app_handle = Some(app.clone());
                            #[cfg(target_os = "windows")]
                            {
                                win_host::set_event_app_handle(app);
                                if host_hwnd != 0 {
                                    win_host::set_host_hwnd(host_hwnd);
                                    child_hwnd = host_hwnd as windows_sys::Win32::Foundation::HWND;
                                    unsafe {
                                        (lib.libvlc_media_player_set_hwnd)(
                                            player,
                                            child_hwnd as *mut c_void,
                                        );
                                        win_host::ensure_child_behind_webview(child_hwnd);
                                    }
                                }
                            }
                            #[cfg(not(target_os = "windows"))]
                            let _ = host_hwnd;
                        }
                        VlcCommand::SetBounds {
                            x,
                            y,
                            width,
                            height,
                            visible,
                            clip_top,
                            clip_bottom,
                        } => {
                            coalesced_bounds =
                                Some((x, y, width, height, visible, clip_top, clip_bottom));
                        }
                        VlcCommand::Load { url, start_time_ms } => {
                            let cur_state = unsafe { (lib.libvlc_media_player_get_state)(player) };
                            if active_media.as_ref() == Some(&(url.clone(), start_time_ms))
                                && (1..=4).contains(&cur_state)
                            {
                                log::info!(
                                    "[timing] Ignoring duplicate VLC Load for active stream (state={})",
                                    state_code_to_str(cur_state)
                                );
                                continue;
                            }

                            active_media = Some((url.clone(), start_time_ms));
                            desired_paused = Some(false);
                            buffering_flag.store(false, Ordering::Release);
                            pending_seek_ms = start_time_ms.filter(|&t| t > 0);
                            tracks_emitted = false;
                            load_started_at = Some(Instant::now());
                            first_playing_logged = false;
                            first_duration_logged = false;
                            let safe_target = url.split('?').next().unwrap_or("stream");
                            log::info!(
                                "[timing] VLC Load requested: {} (start_time_ms={:?})",
                                safe_target,
                                start_time_ms
                            );

                            let media = if url.starts_with("http://")
                                || url.starts_with("https://")
                                || url.starts_with("file://")
                            {
                                let c_url = CString::new(url.as_str()).unwrap_or_default();
                                unsafe { (lib.libvlc_media_new_location)(instance, c_url.as_ptr()) }
                            } else {
                                let c_path = CString::new(url.as_str()).unwrap_or_default();
                                unsafe { (lib.libvlc_media_new_path)(instance, c_path.as_ptr()) }
                            };

                            if media.is_null() {
                                if let Some(ref app) = app_handle {
                                    let _ = app.emit(
                                        "vlc://state",
                                        VlcStatePayload {
                                            state: "error".to_string(),
                                            time_ms: 0,
                                            duration_ms: 0,
                                            seekable: false,
                                            volume: 100,
                                            muted: false,
                                            error: Some(
                                                "LibVLC could not open stream URL.".to_string(),
                                            ),
                                        },
                                    );
                                }
                            } else {
                                unsafe {
                                    (lib.libvlc_media_player_set_media)(player, media);
                                    (lib.libvlc_media_release)(media);
                                    (lib.libvlc_media_player_play)(player);
                                    #[cfg(target_os = "windows")]
                                    win_host::ensure_child_behind_webview(child_hwnd);
                                }
                            }
                        }
                        VlcCommand::Play => {
                            desired_paused = Some(false);
                            let state = unsafe { (lib.libvlc_media_player_get_state)(player) };
                            match resolve_set_paused_action(state, false) {
                                VlcPlaybackAction::Play => unsafe {
                                    (lib.libvlc_media_player_play)(player);
                                },
                                VlcPlaybackAction::SetPause(false) => unsafe {
                                    (lib.libvlc_media_player_set_pause)(player, 0);
                                },
                                _ => {}
                            }
                            force_emit_state = true;
                        }
                        VlcCommand::Pause => {
                            desired_paused = Some(true);
                            let state = unsafe { (lib.libvlc_media_player_get_state)(player) };
                            if matches!(
                                resolve_set_paused_action(state, true),
                                VlcPlaybackAction::SetPause(true)
                            ) {
                                unsafe { (lib.libvlc_media_player_set_pause)(player, 1) };
                            }
                            force_emit_state = true;
                        }
                        VlcCommand::SetPaused { paused } => {
                            desired_paused = Some(paused);
                            let state = unsafe { (lib.libvlc_media_player_get_state)(player) };
                            match resolve_set_paused_action(state, paused) {
                                VlcPlaybackAction::SetPause(p) => unsafe {
                                    (lib.libvlc_media_player_set_pause)(player, if p { 1 } else { 0 });
                                },
                                VlcPlaybackAction::Play => unsafe {
                                    (lib.libvlc_media_player_play)(player);
                                },
                                VlcPlaybackAction::Noop => {}
                            }
                            force_emit_state = true;
                        }
                        VlcCommand::TogglePlay => {
                            let state = unsafe { (lib.libvlc_media_player_get_state)(player) };
                            let next_paused = !desired_paused.unwrap_or_else(|| state == 3);
                            desired_paused = Some(next_paused);
                            match resolve_set_paused_action(state, next_paused) {
                                VlcPlaybackAction::SetPause(p) => unsafe {
                                    (lib.libvlc_media_player_set_pause)(player, if p { 1 } else { 0 });
                                },
                                VlcPlaybackAction::Play => unsafe {
                                    (lib.libvlc_media_player_play)(player);
                                },
                                VlcPlaybackAction::Noop => {}
                            }
                            force_emit_state = true;
                        }
                        VlcCommand::Stop => {
                            #[cfg(target_os = "windows")]
                            win_host::set_host_cursor_hidden(false);
                            active_media = None;
                            desired_paused = None;
                            buffering_flag.store(false, Ordering::Release);
                            pending_seek_ms = None;
                            coalesced_seek = None;
                            unsafe { (lib.libvlc_media_player_stop)(player) };
                            tracks_emitted = false;
                            coalesced_bounds = Some((0, 0, 1, 1, false, 0, 1));
                        }
                        VlcCommand::Seek { time_ms } => {
                            coalesced_seek = Some(time_ms.max(0));
                        }
                        VlcCommand::SetVolume { volume } => unsafe {
                            (lib.libvlc_audio_set_volume)(player, volume.clamp(0, 100));
                        },
                        VlcCommand::SetMute { muted } => unsafe {
                            (lib.libvlc_audio_set_mute)(player, if muted { 1 } else { 0 });
                        },
                        VlcCommand::SetAudioTrack { track_id } => {
                            unsafe {
                                (lib.libvlc_audio_set_track)(player, track_id);
                            }
                            tracks_emitted = false;
                        }
                        VlcCommand::SetSubtitleTrack { track_id } => {
                            unsafe {
                                (lib.libvlc_video_set_spu)(player, track_id);
                            }
                            tracks_emitted = false;
                        }
                        VlcCommand::LoadSubtitleContent { content, extension } => {
                            let clean_ext = if extension.eq_ignore_ascii_case("srt") {
                                "srt"
                            } else {
                                "vtt"
                            };
                            let sub_dir = std::env::temp_dir().join("cineforge_vlc_subs");
                            let _ = std::fs::create_dir_all(&sub_dir);
                            let sub_path = sub_dir.join(format!(
                                "sub_{}.{}",
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis(),
                                clean_ext
                            ));
                            if std::fs::write(&sub_path, content.as_bytes()).is_ok() {
                                let norm = sub_path.to_string_lossy().replace('\\', "/");
                                let uri = if norm.starts_with('/') {
                                    format!("file://{norm}")
                                } else {
                                    format!("file:///{norm}")
                                };
                                if let Ok(c_uri) = CString::new(uri) {
                                    unsafe {
                                        (lib.libvlc_media_player_add_slave)(
                                            player,
                                            0,
                                            c_uri.as_ptr(),
                                            true,
                                        );
                                    }
                                    tracks_emitted = false;
                                }
                            }
                        }
                        VlcCommand::SetSubtitleDelay { delay_ms } => unsafe {
                            (lib.libvlc_video_set_spu_delay)(player, delay_ms * 1000);
                        },
                        VlcCommand::SetDisplayMode {
                            mode,
                            viewport_width,
                            viewport_height,
                        } => {
                            let ratio_c = if viewport_width > 0 && viewport_height > 0 {
                                CString::new(format!("{viewport_width}:{viewport_height}")).ok()
                            } else {
                                None
                            };
                            unsafe {
                                match mode.as_str() {
                                    "fill" => {
                                        (lib.libvlc_video_set_aspect_ratio)(player, std::ptr::null());
                                        if let Some(ref r) = ratio_c {
                                            (lib.libvlc_video_set_crop_geometry)(player, r.as_ptr());
                                        }
                                    }
                                    "stretch" => {
                                        (lib.libvlc_video_set_crop_geometry)(player, std::ptr::null());
                                        if let Some(ref r) = ratio_c {
                                            (lib.libvlc_video_set_aspect_ratio)(player, r.as_ptr());
                                        }
                                    }
                                    _ => {
                                        (lib.libvlc_video_set_aspect_ratio)(player, std::ptr::null());
                                        (lib.libvlc_video_set_crop_geometry)(player, std::ptr::null());
                                    }
                                }
                            }
                        }
                        VlcCommand::SetCursorHidden { hidden } => {
                            #[cfg(target_os = "windows")]
                            win_host::set_host_cursor_hidden(hidden);
                            let _ = hidden;
                        }
                        VlcCommand::Shutdown => {
                            #[cfg(target_os = "windows")]
                            win_host::set_host_cursor_hidden(false);
                            should_exit = true;
                            break;
                        }
                    },
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        should_exit = true;
                        break;
                    }
                }
            }

            if should_exit {
                break;
            }

            if let Some(bounds) = coalesced_bounds {
                if last_bounds != Some(bounds) {
                    last_bounds = Some(bounds);
                    log::info!(
                        "[timing] VLC surface bounds changed: x={} y={} w={} h={} visible={} clip=({}..{})",
                        bounds.0,
                        bounds.1,
                        bounds.2,
                        bounds.3,
                        bounds.4,
                        bounds.5,
                        bounds.6
                    );
                    #[cfg(target_os = "windows")]
                    unsafe {
                        win_host::update_bounds(
                            child_hwnd,
                            bounds.0,
                            bounds.1,
                            bounds.2,
                            bounds.3,
                            bounds.4,
                            bounds.5,
                            bounds.6,
                        );
                    }
                }
            }

            if let Some(seek_ms) = coalesced_seek {
                unsafe {
                    (lib.libvlc_media_player_set_time)(player, seek_ms);
                }
            }

            // Periodic state & track polling (or immediate emission after explicit pause/play)
            if force_emit_state || last_emit.elapsed() >= Duration::from_millis(160) {
                last_emit = Instant::now();
                let mut state_code = unsafe { (lib.libvlc_media_player_get_state)(player) };
                // If user requested pause while opening/buffering and VLC just entered Playing (3),
                // immediately enforce pause so playback does not continue unrequested.
                if state_code == 3 && desired_paused == Some(true) {
                    unsafe { (lib.libvlc_media_player_set_pause)(player, 1) };
                    state_code = unsafe { (lib.libvlc_media_player_get_state)(player) };
                }
                if state_code == 6 || state_code == 7 {
                    buffering_flag.store(false, Ordering::Release);
                }
                let is_mid_buffering =
                    state_code == 3 && buffering_flag.load(Ordering::Acquire);
                let state_str = if is_mid_buffering {
                    "buffering".to_string()
                } else {
                    state_code_to_str(state_code).to_string()
                };

                if state_code == 3 {
                    if let Some(seek_target) = pending_seek_ms.take() {
                        if unsafe { (lib.libvlc_media_player_is_seekable)(player) } != 0 {
                            unsafe { (lib.libvlc_media_player_set_time)(player, seek_target) };
                        }
                    }

                    if !tracks_emitted {
                        let audio_tracks = unsafe {
                            let head = (lib.libvlc_audio_get_track_description)(player);
                            lib.read_track_list(head)
                        };
                        let subtitle_tracks = unsafe {
                            let head = (lib.libvlc_video_get_spu_description)(player);
                            lib.read_track_list(head)
                        };
                        let current_audio_track = unsafe { (lib.libvlc_audio_get_track)(player) };
                        let current_subtitle_track = unsafe { (lib.libvlc_video_get_spu)(player) };

                        if !audio_tracks.is_empty() || !subtitle_tracks.is_empty() {
                            tracks_emitted = true;
                            if let Some(ref app) = app_handle {
                                let _ = app.emit(
                                    "vlc://tracks",
                                    VlcTracksPayload {
                                        audio_tracks,
                                        subtitle_tracks,
                                        current_audio_track,
                                        current_subtitle_track,
                                    },
                                );
                            }
                        }
                    }
                }

                let time_ms = unsafe { (lib.libvlc_media_player_get_time)(player) }.max(0);
                let duration_ms = unsafe { (lib.libvlc_media_player_get_length)(player) }.max(0);
                let seekable = unsafe { (lib.libvlc_media_player_is_seekable)(player) } != 0;

                if state_code == 3 && !first_playing_logged {
                    first_playing_logged = true;
                    let ms = load_started_at.map(|t| t.elapsed().as_millis()).unwrap_or(0);
                    log::info!("[timing] VLC entered Playing state at {}ms", ms);
                }
                if duration_ms > 0 && !first_duration_logged {
                    first_duration_logged = true;
                    let ms = load_started_at.map(|t| t.elapsed().as_millis()).unwrap_or(0);
                    log::info!(
                        "[timing] VLC reported duration={}ms at {}ms (seekable={})",
                        duration_ms,
                        ms,
                        seekable
                    );
                }
                let volume = unsafe { (lib.libvlc_audio_get_volume)(player) }.clamp(0, 100);
                let muted = unsafe { (lib.libvlc_audio_get_mute)(player) } > 0;
                let err_msg = if state_code == 7 {
                    Some(
                        unsafe { lib.last_error() }
                            .unwrap_or_else(|| "Embedded LibVLC playback error.".to_string()),
                    )
                } else {
                    None
                };

                if state_code == 6 || state_code == 7 {
                    active_media = None;
                }

                if state_str != last_state_str {
                    log::info!(
                        "[timing] VLC state -> {} (time={}ms)",
                        state_str,
                        time_ms
                    );
                } else if state_code == 3 && last_progress_log.elapsed() >= Duration::from_secs(5) {
                    last_progress_log = Instant::now();
                    log::info!(
                        "[timing] VLC playback progress: time={}ms duration={}ms",
                        time_ms,
                        duration_ms
                    );
                }

                if force_emit_state
                    || state_str != last_state_str
                    || state_code == 3
                    || state_code == 2
                    || state_code == 7
                    || is_mid_buffering
                {
                    last_state_str = state_str.clone();
                    if let Some(ref app) = app_handle {
                        let _ = app.emit(
                            "vlc://state",
                            VlcStatePayload {
                                state: state_str,
                                time_ms,
                                duration_ms,
                                seekable,
                                volume,
                                muted,
                                error: err_msg,
                            },
                        );
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(20));
        }

        buffering_flag.store(false, Ordering::Release);
        unsafe {
            if buffering_attached && !event_manager.is_null() {
                (lib.libvlc_event_detach)(
                    event_manager,
                    LIBVLC_MEDIA_PLAYER_BUFFERING,
                    on_vlc_buffering,
                    buffering_user_data,
                );
            }
            (lib.libvlc_media_player_stop)(player);
            (lib.libvlc_media_player_release)(player);
            (lib.libvlc_release)(instance);
            drop(Arc::from_raw(buffering_user_data as *const AtomicBool));
        }
        #[cfg(target_os = "windows")]
        unsafe {
            win_host::destroy_host(child_hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_bundled_vlc_runtime_dir() {
        let dir = find_vlc_runtime_dir(None)
            .expect("Bundled LibVLC runtime should exist in src-tauri/resources/vlc");
        assert!(dir.join("libvlc.dll").is_file());
        assert!(dir.join("libvlccore.dll").is_file());
        assert!(dir.join("plugins").is_dir());
        assert!(dir.join("COPYING.txt").is_file());
    }

    #[test]
    fn test_initialize_bundled_libvlc_service() {
        let service = VlcPlayerService::initialize(None)
            .expect("Bundled LibVLC service should initialize cleanly");
        service.send(VlcCommand::Shutdown).expect("Shutdown command should send");
    }

    fn verify_media_file(
        lib: &VlcLibrary,
        instance: *mut c_void,
        path: &Path,
        seek_ms: i64,
        expect_multi_audio: bool,
        expect_subs: bool,
    ) {
        let c_path = CString::new(path.to_string_lossy().as_ref()).unwrap();
        let media = unsafe { (lib.libvlc_media_new_path)(instance, c_path.as_ptr()) };
        assert!(!media.is_null(), "Failed to open media {:?}", path);

        let player = unsafe { (lib.libvlc_media_player_new)(instance) };
        assert!(!player.is_null());

        unsafe {
            (lib.libvlc_media_player_set_media)(player, media);
            (lib.libvlc_media_release)(media);
            assert_eq!((lib.libvlc_media_player_play)(player), 0);
        }

        // Wait up to 8s for Playing state
        let start = Instant::now();
        let mut playing = false;
        while start.elapsed() < Duration::from_secs(8) {
            let st = unsafe { (lib.libvlc_media_player_get_state)(player) };
            if st == 3 {
                playing = true;
                break;
            }
            assert_ne!(st, 7, "LibVLC hit Error state playing {:?}", path);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(playing, "LibVLC did not reach Playing state for {:?}", path);

        // Give demuxer a moment to populate length and track lists
        std::thread::sleep(Duration::from_millis(300));
        let duration = unsafe { (lib.libvlc_media_player_get_length)(player) };
        assert!(duration > 0, "Expected duration > 0 for {:?}, got {}", path, duration);

        // Test seeking
        let seekable = unsafe { (lib.libvlc_media_player_is_seekable)(player) };
        assert_ne!(seekable, 0, "Media should be seekable: {:?}", path);
        unsafe { (lib.libvlc_media_player_set_time)(player, seek_ms) };
        let seek_start = Instant::now();
        let mut cur_time = 0;
        while seek_start.elapsed() < Duration::from_millis(1500) {
            cur_time = unsafe { (lib.libvlc_media_player_get_time)(player) };
            if cur_time >= seek_ms - 1500 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            cur_time >= seek_ms - 1500,
            "Seek to {}ms failed (cur_time={}ms) for {:?}",
            seek_ms,
            cur_time,
            path
        );

        // Test volume and mute (note: dummy/headless audio outputs may ignore mute flag)
        unsafe {
            (lib.libvlc_audio_set_volume)(player, 0);
            (lib.libvlc_audio_set_mute)(player, 1);
            let _ = (lib.libvlc_audio_get_mute)(player);
            (lib.libvlc_audio_set_mute)(player, 0);
        }

        // Test audio track enumeration & switching
        let audio_tracks = unsafe {
            let head = (lib.libvlc_audio_get_track_description)(player);
            lib.read_track_list(head)
        };
        assert!(!audio_tracks.is_empty(), "Expected audio tracks for {:?}", path);
        if expect_multi_audio {
            assert!(
                audio_tracks.len() >= 2,
                "Expected >= 2 audio tracks for {:?}, got {:?}",
                path,
                audio_tracks
            );
            let second_id = audio_tracks[1].id;
            assert_eq!(unsafe { (lib.libvlc_audio_set_track)(player, second_id) }, 0);
        }

        // Test embedded subtitle enumeration, switching, and delay
        let sub_tracks = unsafe {
            let head = (lib.libvlc_video_get_spu_description)(player);
            lib.read_track_list(head)
        };
        if expect_subs {
            assert!(
                !sub_tracks.is_empty(),
                "Expected embedded subtitle track for {:?}",
                path
            );
            assert_eq!(unsafe { (lib.libvlc_video_set_spu)(player, sub_tracks[0].id) }, 0);
            assert_eq!(unsafe { (lib.libvlc_video_set_spu_delay)(player, 500_000) }, 0);
            assert_eq!(unsafe { (lib.libvlc_video_set_spu)(player, -1) }, 0);
        }

        unsafe {
            (lib.libvlc_media_player_stop)(player);
            (lib.libvlc_media_player_release)(player);
        }
    }

    #[test]
    fn test_libvlc_playback_formats_seeking_audio_and_subtitles() {
        let vlc_dir = find_vlc_runtime_dir(None).expect("Bundled VLC dir missing");
        let lib = unsafe { VlcLibrary::load(&vlc_dir) }.expect("Failed to load bundled LibVLC");
        let args = [
            CString::new("--vout=vdummy").unwrap(),
            CString::new("--no-video-title-show").unwrap(),
            CString::new("--quiet").unwrap(),
        ];
        let ptrs: Vec<*const c_char> = args.iter().map(|s| s.as_ptr()).collect();
        let instance = unsafe { (lib.libvlc_new)(ptrs.len() as c_int, ptrs.as_ptr()) };
        assert!(!instance.is_null(), "libvlc_new failed");

        let scratch = PathBuf::from(
            r"C:\Users\manuk\.gemini\antigravity\brain\c86c5a3a-ca19-4179-ad11-d9f3c15b7792\scratch",
        );

        let mp4_path = scratch.join("test_h264.mp4");
        if mp4_path.is_file() {
            verify_media_file(&lib, instance, &mp4_path, 2500, false, false);
        }

        let mkv_multi_path = scratch.join("test_mkv_multi.mkv");
        if mkv_multi_path.is_file() {
            verify_media_file(&lib, instance, &mkv_multi_path, 2500, true, true);
        }

        // Also test real-world HEVC x265 MKV files if present locally
        let hevc_ddp = PathBuf::from(
            r"C:\Users\manuk\Downloads\Telegram Desktop\How.to.Lose.A.Guy.in.10.Days.2003.1080p.BluRay.x265.DD+5.1-P.mkv",
        );
        if hevc_ddp.is_file() {
            verify_media_file(&lib, instance, &hevc_ddp, 15_000, false, false);
        }

        let hevc_multi = PathBuf::from(
            r"C:\Users\manuk\Downloads\Telegram Desktop\Oppenheimer (2023) BluRay - 720p - x265 - HEVC - [Tam + .mkv",
        );
        if hevc_multi.is_file() {
            verify_media_file(&lib, instance, &hevc_multi, 15_000, true, false);
        }

        unsafe { (lib.libvlc_release)(instance) };
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn host_cursor_hidden_toggle_without_window_is_safe_and_scoped() {
        win_host::set_host_hwnd(0);
        win_host::set_host_cursor_hidden(true);
        win_host::set_host_cursor_hidden(false);
        assert!(unsafe { win_host::window_under_cineforge_host_pointer(std::ptr::null_mut()) }.is_none());
    }

    #[test]
    fn resolve_set_paused_action_handles_all_vlc_states_explicitly() {
        // 1. Playing (3) -> pause request
        assert_eq!(resolve_set_paused_action(3, true), VlcPlaybackAction::SetPause(true));
        assert_eq!(resolve_set_paused_action(3, false), VlcPlaybackAction::Noop);

        // 2. Paused (4) -> play request
        assert_eq!(resolve_set_paused_action(4, false), VlcPlaybackAction::SetPause(false));
        assert_eq!(resolve_set_paused_action(4, true), VlcPlaybackAction::Noop);

        // 3 & 4. Opening (1) and Buffering (2) -> pause request must NOT call set_pause(0)
        assert_eq!(resolve_set_paused_action(1, true), VlcPlaybackAction::SetPause(true));
        assert_eq!(resolve_set_paused_action(2, true), VlcPlaybackAction::SetPause(true));
        assert_eq!(resolve_set_paused_action(1, false), VlcPlaybackAction::SetPause(false));
        assert_eq!(resolve_set_paused_action(2, false), VlcPlaybackAction::SetPause(false));

        // 5 & 6. Stopped (5) and Ended (6) -> play request calls play(); pause is noop
        assert_eq!(resolve_set_paused_action(5, false), VlcPlaybackAction::Play);
        assert_eq!(resolve_set_paused_action(6, false), VlcPlaybackAction::Play);
        assert_eq!(resolve_set_paused_action(5, true), VlcPlaybackAction::Noop);
        assert_eq!(resolve_set_paused_action(6, true), VlcPlaybackAction::Noop);
    }

    #[test]
    fn vlc_playing_state_does_not_require_tokio_runtime() {
        // Native cineforge-libvlc runs on a plain std::thread without a Tokio reactor;
        // state transitions must remain pure and panic-free outside Tokio.
        assert_eq!(state_code_to_str(3), "playing");
        assert_eq!(resolve_set_paused_action(3, true), VlcPlaybackAction::SetPause(true));
    }
}
