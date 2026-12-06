use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{oneshot, Mutex, RwLock};

use crate::models::delivery::StreamerStatus;
use crate::services::storage;

fn token_fingerprint(token: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    token.hash(&mut hasher);
    hasher.finish()
}

fn is_sensitive_log_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("bot_token")
        || lower.contains("token=")
        || lower.contains("api_hash")
        || lower.contains("user_session")
}

fn spawn_log_drain<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    reader: R,
    label: &'static str,
    recent_lines: Arc<std::sync::Mutex<VecDeque<String>>>,
) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if is_sensitive_log_line(&line) {
                continue;
            }
            if let Ok(mut buf) = recent_lines.lock() {
                if buf.len() >= 20 {
                    buf.pop_front();
                }
                buf.push_back(format!("[{label}] {line}"));
            }
            log::debug!("[fsb:{label}] {line}");
        }
    });
}

fn remove_plaintext_session_files(workdir: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let p = workdir.join(format!("fsb.session{suffix}"));
        if p.exists() {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn persist_session_if_present(workdir: &Path, token_fp: Option<u64>) {
    let Some(fp) = token_fp else {
        return;
    };
    let session_path = workdir.join("fsb.session");
    if let Ok(bytes) = std::fs::read(&session_path) {
        if !bytes.is_empty() {
            if let Err(err) = storage::save_encrypted_streamer_session(fp, &bytes) {
                log::warn!("Failed to encrypt and save streamer session: {err}");
            }
        }
    }
}

fn restore_session_if_matching(workdir: &Path, token_fp: Option<u64>) -> bool {
    remove_plaintext_session_files(workdir);
    let Some(fp) = token_fp else {
        return false;
    };
    match storage::load_encrypted_streamer_session(fp) {
        Ok(Some(bytes)) => {
            if let Err(err) = std::fs::write(workdir.join("fsb.session"), bytes) {
                log::warn!("Failed to restore streamer session to workdir: {err}");
                false
            } else {
                log::info!("Restored encrypted Go streamer session for current account.");
                true
            }
        }
        Ok(None) => false,
        Err(err) => {
            log::warn!("Could not decrypt saved streamer session (starting fresh): {err}");
            false
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct StreamerPidRecord {
    pid: u32,
    port: u16,
    exe_path: String,
    workdir: String,
}

fn get_pid_file_path() -> PathBuf {
    storage::get_storage_dir().join("fsb.pid")
}

fn write_pid_record(pid: u32, port: u16, exe_path: &Path, workdir: &Path) {
    let dir = storage::get_storage_dir();
    let _ = std::fs::create_dir_all(&dir);
    let record = StreamerPidRecord {
        pid,
        port,
        exe_path: exe_path.to_string_lossy().to_string(),
        workdir: workdir.to_string_lossy().to_string(),
    };
    if let Ok(bytes) = serde_json::to_vec(&record) {
        let _ = std::fs::write(get_pid_file_path(), bytes);
    }
}

fn remove_pid_record() {
    let path = get_pid_file_path();
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
}

/// Verifies that an observed OS process matches Cineforge's recorded PID metadata
/// (exact executable path and Cineforge's `--port` + loopback `--host` arguments).
/// Never matches based on process name alone.
fn matches_cineforge_process(
    record: &StreamerPidRecord,
    expected_exe: &Path,
    actual_exe: &str,
    actual_cmdline: &str,
) -> bool {
    let norm = |s: &str| s.trim().trim_start_matches(r"\\?\").to_ascii_lowercase();
    let expected = norm(&expected_exe.to_string_lossy());
    let recorded = norm(&record.exe_path);
    let actual = norm(actual_exe);
    if actual.is_empty() || actual != expected || actual != recorded {
        return false;
    }

    let port_flag = format!("--port {}", record.port);
    let host_flag = format!("http://127.0.0.1:{}", record.port);
    actual_cmdline.contains(&port_flag) && actual_cmdline.contains(&host_flag)
}

async fn cleanup_verified_leftover_process(expected_exe: &Path) {
    let pid_path = get_pid_file_path();
    let Ok(bytes) = std::fs::read(&pid_path) else {
        return;
    };
    let Ok(record) = serde_json::from_slice::<StreamerPidRecord>(&bytes) else {
        remove_pid_record();
        return;
    };

    if record.pid == 0 {
        remove_pid_record();
        return;
    }

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!(
            "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={}' -ErrorAction SilentlyContinue; \
             if ($p) {{ @{{ exe = $p.ExecutablePath; cmd = $p.CommandLine }} | ConvertTo-Json -Compress }}",
            record.pid
        );
        if let Ok(output) = tokio::process::Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .await
        {
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !stdout.is_empty() {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&stdout) {
                    let actual_exe = val.get("exe").and_then(|v| v.as_str()).unwrap_or("");
                    let actual_cmd = val.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
                    if matches_cineforge_process(&record, expected_exe, actual_exe, actual_cmd) {
                        log::warn!(
                            "Terminating verified leftover Cineforge streamer process PID {} on port {}.",
                            record.pid,
                            record.port
                        );
                        let kill_script = format!(
                            "Stop-Process -Id {} -ErrorAction SilentlyContinue; \
                             Wait-Process -Id {} -Timeout 1 -ErrorAction SilentlyContinue; \
                             Stop-Process -Id {} -Force -ErrorAction SilentlyContinue",
                            record.pid, record.pid, record.pid
                        );
                        let _ = tokio::process::Command::new("powershell")
                            .creation_flags(CREATE_NO_WINDOW)
                            .args(["-NoProfile", "-NonInteractive", "-Command", &kill_script])
                            .output()
                            .await;
                    } else {
                        log::info!(
                            "Recorded PID {} does not match Cineforge streamer executable/port; leaving process untouched.",
                            record.pid
                        );
                    }
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    let _ = expected_exe;

    remove_pid_record();
}

async fn graceful_stop_child(child: &mut tokio::process::Child, pid: u32) {
    if let Ok(Some(_)) = child.try_wait() {
        return;
    }

    #[cfg(target_os = "windows")]
    if pid > 0 {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = tokio::process::Command::new("taskkill")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .await;

        if tokio::time::timeout(Duration::from_millis(1500), child.wait())
            .await
            .is_ok()
        {
            return;
        }
        log::warn!(
            "Go streamer sidecar PID {} did not exit gracefully within timeout; force-killing.",
            pid
        );
    }

    #[cfg(not(target_os = "windows"))]
    let _ = pid;

    let _ = child.kill().await;
    let _ = child.wait().await;
}

fn force_cleanup_verified_pid_sync(expected_exe: &Path) {
    let pid_path = get_pid_file_path();
    let Ok(bytes) = std::fs::read(&pid_path) else {
        return;
    };
    let Ok(record) = serde_json::from_slice::<StreamerPidRecord>(&bytes) else {
        remove_pid_record();
        return;
    };

    if record.pid == 0 {
        remove_pid_record();
        return;
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!(
            "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={}' -ErrorAction SilentlyContinue; \
             if ($p) {{ @{{ exe = $p.ExecutablePath; cmd = $p.CommandLine }} | ConvertTo-Json -Compress }}",
            record.pid
        );
        if let Ok(output) = std::process::Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
        {
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !stdout.is_empty() {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&stdout) {
                    let actual_exe = val.get("exe").and_then(|v| v.as_str()).unwrap_or("");
                    let actual_cmd = val.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
                    if matches_cineforge_process(&record, expected_exe, actual_exe, actual_cmd) {
                        let kill_script = format!(
                            "Stop-Process -Id {} -Force -ErrorAction SilentlyContinue",
                            record.pid
                        );
                        let _ = std::process::Command::new("powershell")
                            .creation_flags(CREATE_NO_WINDOW)
                            .args(["-NoProfile", "-NonInteractive", "-Command", &kill_script])
                            .output();
                    }
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    let _ = expected_exe;

    remove_pid_record();
}

struct SidecarInner {
    status: Arc<RwLock<StreamerStatus>>,
    lifecycle_lock: Arc<Mutex<()>>,
    shutdown_handle: Arc<Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>>,
    port: Arc<RwLock<Option<u16>>>,
    active_token_fp: Arc<RwLock<Option<u64>>>,
    active_token: Arc<RwLock<Option<String>>>,
    last_started_at: Arc<RwLock<Option<Instant>>>,
    recent_crashes: Arc<Mutex<VecDeque<Instant>>>,
    is_app_shutting_down: Arc<AtomicBool>,
    start_count: Arc<AtomicUsize>,
    is_mock: bool,
    client: reqwest::Client,
}

pub struct StreamerSidecarService {
    inner: Arc<SidecarInner>,
}

impl StreamerSidecarService {
    /// Creates a production instance targeting the real Go streamer executable.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(SidecarInner {
                status: Arc::new(RwLock::new(StreamerStatus::Stopped)),
                lifecycle_lock: Arc::new(Mutex::new(())),
                shutdown_handle: Arc::new(Mutex::new(None)),
                port: Arc::new(RwLock::new(None)),
                active_token_fp: Arc::new(RwLock::new(None)),
                active_token: Arc::new(RwLock::new(None)),
                last_started_at: Arc::new(RwLock::new(None)),
                recent_crashes: Arc::new(Mutex::new(VecDeque::new())),
                is_app_shutting_down: Arc::new(AtomicBool::new(false)),
                start_count: Arc::new(AtomicUsize::new(0)),
                is_mock: false,
                client: reqwest::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap_or_default(),
            }),
        }
    }

    /// Creates a mock instance for testing without spawning external processes.
    pub fn new_mock(port: u16) -> Self {
        Self {
            inner: Arc::new(SidecarInner {
                status: Arc::new(RwLock::new(StreamerStatus::Running {
                    port,
                    host: format!("http://127.0.0.1:{port}"),
                    pid: 9999,
                })),
                lifecycle_lock: Arc::new(Mutex::new(())),
                shutdown_handle: Arc::new(Mutex::new(None)),
                port: Arc::new(RwLock::new(Some(port))),
                active_token_fp: Arc::new(RwLock::new(None)),
                active_token: Arc::new(RwLock::new(None)),
                last_started_at: Arc::new(RwLock::new(None)),
                recent_crashes: Arc::new(Mutex::new(VecDeque::new())),
                is_app_shutting_down: Arc::new(AtomicBool::new(false)),
                start_count: Arc::new(AtomicUsize::new(1)),
                is_mock: true,
                client: reqwest::Client::builder()
                    .timeout(Duration::from_secs(2))
                    .build()
                    .unwrap_or_default(),
            }),
        }
    }

    /// Marks the desktop app as shutting down so any pending crash-restart is cancelled.
    pub fn mark_app_shutting_down(&self) {
        self.inner.is_app_shutting_down.store(true, Ordering::SeqCst);
    }

    /// Synchronous panic/drop fallback to clean up any verified Cineforge-owned `fsb.exe`.
    pub fn force_cleanup_sync(&self) {
        self.mark_app_shutting_down();
        if self.inner.is_mock {
            return;
        }
        if let Ok(exe_path) = Self::find_executable() {
            force_cleanup_verified_pid_sync(&exe_path);
        }
    }

    /// Cleans up any verified stale Cineforge-owned `fsb.exe` left behind by a previous crash.
    pub async fn cleanup_stale_on_startup(&self) {
        if self.inner.is_mock {
            return;
        }
        let _guard = self.inner.lifecycle_lock.lock().await;
        if matches!(*self.inner.status.read().await, StreamerStatus::Running { .. }) {
            return;
        }
        if let Ok(exe_path) = Self::find_executable() {
            cleanup_verified_leftover_process(&exe_path).await;
        }
    }

    /// Discovers the sidecar executable location across dev, sidecar folder, and installed directory.
    pub fn find_executable() -> Result<PathBuf, String> {
        let mut candidates = Vec::new();

        // 1. Next to current executable (installed Windows package)
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                candidates.push(parent.join("fsb.exe"));
                candidates.push(parent.join("binaries").join("fsb.exe"));
                candidates.push(parent.join("binaries").join("fsb-x86_64-pc-windows-msvc.exe"));
            }
        }

        // 2. Local workspace src-tauri/binaries/
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        candidates.push(manifest_dir.join("binaries").join("fsb-x86_64-pc-windows-msvc.exe"));
        candidates.push(manifest_dir.join("binaries").join("fsb.exe"));

        // 3. TG-FileStreamBot directory in repo root
        if let Some(workspace_root) = manifest_dir.parent() {
            candidates.push(workspace_root.join("TG-FileStreamBot").join("fsb.exe"));
        }

        // 4. Current working directory
        candidates.push(PathBuf::from("TG-FileStreamBot/fsb.exe"));
        candidates.push(PathBuf::from("fsb.exe"));

        for p in candidates {
            if p.is_file() {
                log::info!("Discovered Go streamer sidecar executable at: {:?}", p);
                return Ok(p);
            }
        }

        Err("Go streamer sidecar executable (fsb.exe) not found in candidate paths.".to_string())
    }

    /// Discovers the working directory for the streamer (where fsb.session and fsb.env reside).
    pub fn find_workdir() -> Result<PathBuf, String> {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        // 1. Workspace TG-FileStreamBot
        if let Some(root) = manifest_dir.parent() {
            let p = root.join("TG-FileStreamBot");
            if p.is_dir() {
                return Ok(p);
            }
        }

        // 2. Relative to current dir
        let local_p = PathBuf::from("TG-FileStreamBot");
        if local_p.is_dir() {
            return Ok(local_p);
        }

        // 3. %APPDATA%\Cineforge
        if let Ok(appdata) = std::env::var("APPDATA") {
            let p = Path::new(&appdata).join("Cineforge");
            if p.is_dir() {
                return Ok(p);
            }
        }

        // 4. Fallback to current working directory
        std::env::current_dir().map_err(|e| e.to_string())
    }

    /// Starts the Go streamer sidecar process on an ephemeral loopback port using default configuration.
    pub async fn start(&self) -> Result<u16, String> {
        self.start_with_token(None).await
    }

    /// Starts the Go streamer sidecar process on an ephemeral loopback port,
    /// injecting the personal streamer bot token only at runtime.
    /// If the sidecar is already running with a different (or missing) token,
    /// it stops the existing process and restarts with the new token.
    pub async fn start_with_token(&self, bot_token: Option<&str>) -> Result<u16, String> {
        self.inner.start_with_token(bot_token).await
    }

    /// Checks whether the streamer HTTP service is responsive on the given port.
    pub async fn check_health(&self, port: u16) -> bool {
        self.inner.check_health(port).await
    }

    /// Stops the running Go streamer sidecar process cleanly and purges temporary session files.
    pub async fn stop(&self) -> Result<(), String> {
        self.inner.stop().await
    }

    /// Stops the sidecar and permanently clears both plaintext and encrypted streamer session data.
    /// Called on Telegram disconnect or account switch.
    pub async fn clear_saved_session(&self) -> Result<(), String> {
        self.inner.clear_saved_session().await
    }

    /// Returns the current sidecar status.
    pub async fn get_status(&self) -> StreamerStatus {
        self.inner.status.read().await.clone()
    }

    /// Returns the active port if the sidecar is running.
    pub async fn get_port(&self) -> Option<u16> {
        *self.inner.port.read().await
    }

    /// Constructs the direct streamer URL for a given message ID and auth hash.
    pub async fn get_stream_url(&self, message_id: i64, hash: &str) -> Option<String> {
        let port = self.get_port().await?;
        Some(format!("http://127.0.0.1:{port}/stream/{message_id}?hash={hash}"))
    }
}

impl SidecarInner {
    fn start_with_token<'a>(
        self: &'a Arc<Self>,
        bot_token: Option<&'a str>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u16, String>> + Send + 'a>> {
        Box::pin(async move {
        if self.is_app_shutting_down.load(Ordering::SeqCst) {
            return Err("Application is shutting down.".to_string());
        }

        let _guard = self.lifecycle_lock.lock().await;

        let requested_token = bot_token.map(str::trim).filter(|t| !t.is_empty());
        let requested_fp = requested_token.map(token_fingerprint);

        if self.is_mock {
            let p = self.port.read().await.unwrap_or(8080);
            let current_status = self.status.read().await.clone();
            let current_fp = *self.active_token_fp.read().await;

            if matches!(current_status, StreamerStatus::Running { .. }) && current_fp == requested_fp
            {
                return Ok(p);
            }

            *self.active_token_fp.write().await = requested_fp;
            *self.active_token.write().await = requested_token.map(str::to_string);
            self.start_count.fetch_add(1, Ordering::SeqCst);
            *self.port.write().await = Some(p);
            *self.status.write().await = StreamerStatus::Running {
                port: p,
                host: format!("http://127.0.0.1:{p}"),
                pid: 9999,
            };
            return Ok(p);
        }

        // Check if already running with the exact same token and healthy
        {
            let current_status = self.status.read().await.clone();
            let current_fp = *self.active_token_fp.read().await;
            if let StreamerStatus::Running { port, .. } = current_status {
                if current_fp == requested_fp && self.check_health(port).await {
                    return Ok(port);
                }
                if current_fp != requested_fp {
                    log::info!(
                        "Restarting Go streamer sidecar to activate updated bot token."
                    );
                } else {
                    log::warn!(
                        "Go streamer sidecar on port {} failed health check; restarting.",
                        port
                    );
                }
                let _ = self.stop_locked().await;
            }
        }

        *self.status.write().await = StreamerStatus::Starting;

        let exe_path = StreamerSidecarService::find_executable()?;
        let workdir = StreamerSidecarService::find_workdir().unwrap_or_else(|_| PathBuf::from("."));

        // Terminate any verified leftover Cineforge streamer process before spawning a new one
        cleanup_verified_leftover_process(&exe_path).await;

        let (restored_from_cache, first_attempt) = self
            .spawn_and_wait_once(&exe_path, &workdir, requested_token, requested_fp, true)
            .await;

        match first_attempt {
            Ok(port) => Ok(port),
            Err(first_err) if restored_from_cache => {
                log::warn!(
                    "Go streamer startup failed with saved session ({first_err}); clearing saved session and retrying once cleanly."
                );
                let _ = storage::delete_encrypted_streamer_session();
                let (_, retry_attempt) = self
                    .spawn_and_wait_once(&exe_path, &workdir, requested_token, requested_fp, false)
                    .await;
                retry_attempt
            }
            Err(first_err) => Err(first_err),
        }
        })
    }

    async fn spawn_and_wait_once(
        self: &Arc<Self>,
        exe_path: &Path,
        workdir: &Path,
        requested_token: Option<&str>,
        requested_fp: Option<u64>,
        allow_cached_session: bool,
    ) -> (bool, Result<u16, String>) {
        let restored_from_cache = if allow_cached_session {
            restore_session_if_matching(workdir, requested_fp)
        } else {
            remove_plaintext_session_files(workdir);
            false
        };

        // Allocate a free ephemeral port on 127.0.0.1
        let port = match std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr().map(|a| a.port()))
        {
            Ok(p) => p,
            Err(e) => {
                return (
                    restored_from_cache,
                    Err(format!("Failed to bind ephemeral port for streamer: {e}")),
                );
            }
        };

        let host = format!("http://127.0.0.1:{port}");
        log::info!("Starting Go streamer sidecar on {} (workdir: {:?})", host, workdir);

        let mut cmd = tokio::process::Command::new(exe_path);
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.arg("run")
            .arg("--port")
            .arg(port.to_string())
            .arg("--host")
            .arg(&host)
            .env("LOG_CHANNEL", "0")
            .current_dir(workdir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        if let Ok((api_id, api_hash)) = crate::config::resolve_telegram_credentials() {
            cmd.env("API_ID", api_id.to_string());
            cmd.env("API_HASH", api_hash);
        } else {
            if let Ok(api_id) = std::env::var("API_ID") {
                if !api_id.trim().is_empty() {
                    cmd.env("API_ID", api_id.trim());
                }
            }
            if let Ok(api_hash) = std::env::var("API_HASH") {
                if !api_hash.trim().is_empty() {
                    cmd.env("API_HASH", api_hash.trim());
                }
            }
        }

        if let Some(token) = requested_token {
            cmd.env("BOT_TOKEN", token);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let err_msg = format!("Failed to spawn Go streamer sidecar (fsb.exe): {e}");
                log::error!("{err_msg}");
                return (restored_from_cache, Err(err_msg));
            }
        };

        let recent_logs = Arc::new(std::sync::Mutex::new(VecDeque::new()));
        if let Some(stdout) = child.stdout.take() {
            spawn_log_drain(stdout, "stdout", Arc::clone(&recent_logs));
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_log_drain(stderr, "stderr", Arc::clone(&recent_logs));
        }

        let pid = child.id().unwrap_or(0);
        write_pid_record(pid, port, exe_path, workdir);
        log::info!("Go streamer sidecar process spawned with PID {}", pid);

        // Wait for health check confirmation
        let poll_start = std::time::Instant::now();
        let timeout_limit = Duration::from_secs(30);
        let mut ready = false;

        while poll_start.elapsed() < timeout_limit {
            tokio::time::sleep(Duration::from_millis(150)).await;

            // Check if process exited prematurely
            if let Ok(Some(status)) = child.try_wait() {
                remove_pid_record();
                remove_plaintext_session_files(workdir);
                let err_msg =
                    format!("Go streamer sidecar exited unexpectedly with status: {status:?}");
                log::error!("{err_msg}");
                if let Ok(buf) = recent_logs.lock() {
                    if !buf.is_empty() {
                        log::warn!("Recent Go streamer output before exit: {}", buf.iter().cloned().collect::<Vec<_>>().join(" | "));
                    }
                }
                *self.status.write().await = StreamerStatus::Exited {
                    code: status.code(),
                };
                *self.active_token_fp.write().await = None;
                return (restored_from_cache, Err(err_msg));
            }

            if self.check_health(port).await {
                ready = true;
                break;
            }
        }

        if !ready {
            let _ = child.kill().await;
            let _ = child.wait().await;
            remove_pid_record();
            remove_plaintext_session_files(workdir);
            let err_msg = format!(
                "Go streamer sidecar failed to become ready on port {port} within 30 seconds."
            );
            log::error!("{err_msg}");
            if let Ok(buf) = recent_logs.lock() {
                if !buf.is_empty() {
                    log::warn!("Recent Go streamer output before timeout: {}", buf.iter().cloned().collect::<Vec<_>>().join(" | "));
                }
            }
            *self.status.write().await = StreamerStatus::Failed {
                error: err_msg.clone(),
            };
            *self.active_token_fp.write().await = None;
            return (restored_from_cache, Err(err_msg));
        }

        persist_session_if_present(workdir, requested_fp);
        log::info!(
            "Go streamer sidecar became ready in {}ms on {}",
            poll_start.elapsed().as_millis(),
            host
        );

        *self.port.write().await = Some(port);
        *self.active_token_fp.write().await = requested_fp;
        *self.active_token.write().await = requested_token.map(str::to_string);
        *self.last_started_at.write().await = Some(Instant::now());
        self.start_count.fetch_add(1, Ordering::SeqCst);
        *self.status.write().await = StreamerStatus::Running {
            port,
            host: host.clone(),
            pid,
        };

        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        *self.shutdown_handle.lock().await = Some((stop_tx, done_rx));

        let weak_self: Weak<SidecarInner> = Arc::downgrade(self);
        let status_arc = Arc::clone(&self.status);
        let port_arc = Arc::clone(&self.port);
        let token_fp_arc = Arc::clone(&self.active_token_fp);
        let token_arc = Arc::clone(&self.active_token);
        let started_at_arc = Arc::clone(&self.last_started_at);
        let crashes_arc = Arc::clone(&self.recent_crashes);
        let shutting_down_arc = Arc::clone(&self.is_app_shutting_down);

        tokio::spawn(async move {
            tokio::select! {
                _ = stop_rx => {
                    graceful_stop_child(&mut child, pid).await;
                    remove_pid_record();
                    log::info!("Go streamer sidecar process stopped.");
                }
                exit_res = child.wait() => {
                    remove_pid_record();
                    if let Ok(exit_status) = exit_res {
                        log::warn!("Go streamer sidecar process exited unexpectedly: {:?}", exit_status);
                        *status_arc.write().await = StreamerStatus::Exited {
                            code: exit_status.code(),
                        };
                        *port_arc.write().await = None;
                        *token_fp_arc.write().await = None;

                        let saved_token = token_arc.read().await.clone();
                        if !shutting_down_arc.load(Ordering::SeqCst) {
                            if let Some(token) = saved_token {
                                let now = Instant::now();
                                let ran_healthy = started_at_arc
                                    .read()
                                    .await
                                    .map(|t| now.duration_since(t) >= Duration::from_secs(30))
                                    .unwrap_or(false);

                                let backoff_opt = {
                                    let mut crashes = crashes_arc.lock().await;
                                    if ran_healthy {
                                        crashes.clear();
                                    } else {
                                        while let Some(front) = crashes.front() {
                                            if now.duration_since(*front) > Duration::from_secs(60) {
                                                crashes.pop_front();
                                            } else {
                                                break;
                                            }
                                        }
                                    }

                                    if crashes.len() >= 3 {
                                        None
                                    } else {
                                        crashes.push_back(now);
                                        let delay = match crashes.len() {
                                            1 => Duration::from_secs(1),
                                            2 => Duration::from_secs(3),
                                            _ => Duration::from_secs(8),
                                        };
                                        Some(delay)
                                    }
                                };

                                match backoff_opt {
                                    Some(delay) => {
                                        log::info!(
                                            "Scheduling safe Go streamer sidecar restart in {}s...",
                                            delay.as_secs()
                                        );
                                        tokio::spawn(async move {
                                            tokio::time::sleep(delay).await;
                                            if shutting_down_arc.load(Ordering::SeqCst) {
                                                return;
                                            }
                                            if let Some(inner) = weak_self.upgrade() {
                                                if let Err(err) = inner.start_with_token(Some(token.as_str())).await {
                                                    log::warn!("Auto-restart of Go streamer sidecar failed: {err}");
                                                }
                                            }
                                        });
                                    }
                                    None => {
                                        log::error!(
                                            "Go streamer sidecar crashed 3 times within 60s; pausing automatic restart to avoid a rapid restart loop."
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let _ = done_tx.send(());
        });

        log::info!(
            "Go streamer sidecar successfully initialized and listening on {}",
            host
        );
        (restored_from_cache, Ok(port))
    }

    /// Checks whether the streamer HTTP service is responsive on the given port.
    async fn check_health(&self, port: u16) -> bool {
        let url = format!("http://127.0.0.1:{port}/");
        match self.client.get(&url).send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    async fn stop_locked(&self) -> Result<(), String> {
        let active_fp = *self.active_token_fp.read().await;
        *self.active_token.write().await = None;
        let handle = self.shutdown_handle.lock().await.take();
        if let Some((stop_tx, done_rx)) = handle {
            log::info!("Terminating Go streamer sidecar process...");
            let _ = stop_tx.send(());
            let _ = tokio::time::timeout(Duration::from_secs(4), done_rx).await;
        }

        *self.status.write().await = StreamerStatus::Stopped;
        *self.port.write().await = None;
        *self.active_token_fp.write().await = None;
        remove_pid_record();

        // Persist the latest SQLite session encrypted with DPAPI, then remove plaintext files
        if let Ok(workdir) = StreamerSidecarService::find_workdir() {
            persist_session_if_present(&workdir, active_fp);
            remove_plaintext_session_files(&workdir);
        }
        Ok(())
    }

    /// Stops the running Go streamer sidecar process cleanly and purges temporary session files.
    async fn stop(&self) -> Result<(), String> {
        let _guard = self.lifecycle_lock.lock().await;
        self.stop_locked().await
    }

    /// Stops the sidecar and permanently clears both plaintext and encrypted streamer session data.
    /// Called on Telegram disconnect or account switch.
    async fn clear_saved_session(&self) -> Result<(), String> {
        let _guard = self.lifecycle_lock.lock().await;
        *self.active_token.write().await = None;
        let handle = self.shutdown_handle.lock().await.take();
        if let Some((stop_tx, done_rx)) = handle {
            let _ = stop_tx.send(());
            let _ = tokio::time::timeout(Duration::from_secs(4), done_rx).await;
        }

        *self.status.write().await = StreamerStatus::Stopped;
        *self.port.write().await = None;
        *self.active_token_fp.write().await = None;
        remove_pid_record();

        if let Ok(workdir) = StreamerSidecarService::find_workdir() {
            remove_plaintext_session_files(&workdir);
        }
        if let Err(err) = storage::delete_encrypted_streamer_session() {
            log::warn!("Failed to delete encrypted streamer session: {err}");
        }
        Ok(())
    }
}

/// Spawns a non-blocking background task to provision the user's personal streamer bot
/// and start the Go streamer sidecar as soon as Telegram is connected.
/// If warmup fails, the app remains usable and playback will retry on demand.
pub fn spawn_streamer_warmup(
    auth: Arc<crate::services::telegram_auth::TelegramAuthService>,
    provisioning: Arc<crate::services::bot_provisioning::BotProvisioningService>,
    sidecar: Arc<StreamerSidecarService>,
) {
    let start_epoch = provisioning.current_epoch();
    tokio::spawn(async move {
        let status = match auth.get_status().await {
            Ok(s) => s,
            Err(err) => {
                log::warn!("Background streamer warmup skipped (auth status error): {err}");
                return;
            }
        };

        if !status.connected || provisioning.current_epoch() != start_epoch {
            return;
        }

        let Some(user) = status.user else {
            return;
        };

        let mtproto_client = match auth.backend().as_ref() {
            crate::services::telegram_auth::TelegramBackendKind::Mtproto(m) => {
                m.get_client().await.ok()
            }
            crate::services::telegram_auth::TelegramBackendKind::Mock(_) => None,
        };

        if let Err(err) = provisioning
            .ensure_bot_provisioned(&user, mtproto_client.as_ref())
            .await
        {
            log::warn!(
                "Background streamer warmup: personal bot provisioning failed (will retry on playback): {err}"
            );
            return;
        }

        if provisioning.current_epoch() != start_epoch {
            log::info!("Background streamer warmup aborted: Telegram session changed or disconnected.");
            return;
        }

        let Some(runtime_token) = provisioning
            .get_runtime_token()
            .await
            .filter(|t| !t.trim().is_empty())
        else {
            log::warn!("Background streamer warmup: personal bot token unavailable (will retry on playback).");
            return;
        };

        if provisioning.current_epoch() != start_epoch {
            log::info!("Background streamer warmup aborted before sidecar launch: Telegram session changed.");
            return;
        }

        match sidecar.start_with_token(Some(runtime_token.as_str())).await {
            Ok(port) => {
                if provisioning.current_epoch() != start_epoch {
                    log::info!("Background streamer warmup finished after disconnect; stopping sidecar.");
                    let _ = sidecar.clear_saved_session().await;
                } else {
                    log::info!("Background streamer warmup ready on port {port}.");
                }
            }
            Err(err) => {
                log::warn!(
                    "Background streamer warmup: Go streamer sidecar failed to start (will retry on playback): {err}"
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_executable_discovers_binary() {
        let res = StreamerSidecarService::find_executable();
        assert!(res.is_ok(), "Expected to find fsb.exe in project: {:?}", res);
        let path = res.unwrap();
        assert!(path.is_file(), "Executable must be an existing file");
    }

    #[test]
    fn test_find_workdir_discovers_valid_directory() {
        let res = StreamerSidecarService::find_workdir();
        assert!(res.is_ok(), "Expected to find streamer working dir: {:?}", res);
        let dir = res.unwrap();
        assert!(dir.is_dir(), "Workdir must be a directory");
    }

    #[tokio::test]
    async fn test_mock_streamer_lifecycle() {
        let service = StreamerSidecarService::new_mock(59199);
        let port = service.start().await.expect("Mock start should succeed");
        assert_eq!(port, 59199);

        let status = service.get_status().await;
        match status {
            StreamerStatus::Running { port, host, .. } => {
                assert_eq!(port, 59199);
                assert_eq!(host, "http://127.0.0.1:59199");
            }
            _ => panic!("Expected running status, got {:?}", status),
        }

        let stream_url = service.get_stream_url(100, "abc123").await;
        assert_eq!(
            stream_url,
            Some("http://127.0.0.1:59199/stream/100?hash=abc123".to_string())
        );

        service.stop().await.expect("Stop should succeed");
        let stopped_status = service.get_status().await;
        assert_eq!(stopped_status, StreamerStatus::Stopped);
    }

    #[tokio::test]
    async fn test_mock_streamer_start_with_token() {
        let service = StreamerSidecarService::new_mock(59199);
        assert_eq!(service.inner.start_count.load(Ordering::SeqCst), 1);

        // Starting without a token reuses the initial token-less instance
        let port0 = service.start().await.expect("Mock start should succeed");
        assert_eq!(port0, 59199);
        assert_eq!(service.inner.start_count.load(Ordering::SeqCst), 1);

        // Switching from no token to personal bot token must rebind/restart (start_count increments)
        let port1 = service
            .start_with_token(Some("123456:personal_bot_token_a"))
            .await
            .expect("Mock start with personal token should succeed");
        assert_eq!(port1, 59199);
        assert_eq!(service.inner.start_count.load(Ordering::SeqCst), 2);
        assert_eq!(
            *service.inner.active_token_fp.read().await,
            Some(token_fingerprint("123456:personal_bot_token_a"))
        );

        // Calling again with the SAME personal token reuses the running process (no restart)
        let port2 = service
            .start_with_token(Some("123456:personal_bot_token_a"))
            .await
            .expect("Reuse with same token should succeed");
        assert_eq!(port2, 59199);
        assert_eq!(service.inner.start_count.load(Ordering::SeqCst), 2);

        // Switching to a DIFFERENT personal token restarts with the new token
        let port3 = service
            .start_with_token(Some("789012:personal_bot_token_b"))
            .await
            .expect("Restart with new token should succeed");
        assert_eq!(port3, 59199);
        assert_eq!(service.inner.start_count.load(Ordering::SeqCst), 3);
        assert_eq!(
            *service.inner.active_token_fp.read().await,
            Some(token_fingerprint("789012:personal_bot_token_b"))
        );

        service.stop().await.expect("Stop should succeed");
        assert!(service.inner.active_token_fp.read().await.is_none());
    }

    #[tokio::test]
    async fn test_warmup_and_clear_saved_session() {
        let user = crate::models::telegram::TelegramUserInfo {
            id: 424242,
            first_name: "Warmup".to_string(),
            last_name: None,
            username: Some("warmup_user".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(crate::services::telegram_auth::TelegramAuthService::new_mock_connected(user));
        let provisioning = Arc::new(crate::services::bot_provisioning::BotProvisioningService::new_mock(
            777777,
            "cf_warmup_bot",
            "warmup_mock_token",
        ));
        let sidecar = Arc::new(StreamerSidecarService::new_mock(59200));

        spawn_streamer_warmup(
            Arc::clone(&auth),
            Arc::clone(&provisioning),
            Arc::clone(&sidecar),
        );

        // Wait briefly for the spawned warmup task to configure the mock sidecar token
        for _ in 0..20 {
            if *sidecar.inner.active_token_fp.read().await == Some(token_fingerprint("warmup_mock_token")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            *sidecar.inner.active_token_fp.read().await,
            Some(token_fingerprint("warmup_mock_token"))
        );

        sidecar
            .clear_saved_session()
            .await
            .expect("clear_saved_session should succeed");
        assert_eq!(sidecar.get_status().await, StreamerStatus::Stopped);
        assert!(sidecar.inner.active_token_fp.read().await.is_none());
    }

    #[test]
    fn test_matches_cineforge_process_verification() {
        let exe = PathBuf::from(r"C:\Program Files\Cineforge\fsb.exe");
        let record = StreamerPidRecord {
            pid: 1234,
            port: 55123,
            exe_path: exe.to_string_lossy().to_string(),
            workdir: r"C:\Users\test\AppData\Roaming\Cineforge".to_string(),
        };

        // Exact Cineforge executable + port + loopback host matches
        assert!(matches_cineforge_process(
            &record,
            &exe,
            r"C:\Program Files\Cineforge\fsb.exe",
            r#""C:\Program Files\Cineforge\fsb.exe" run --port 55123 --host http://127.0.0.1:55123"#,
        ));

        // Same process name in another folder must NEVER match
        assert!(!matches_cineforge_process(
            &record,
            &exe,
            r"C:\OtherApp\fsb.exe",
            r#""C:\OtherApp\fsb.exe" run --port 55123 --host http://127.0.0.1:55123"#,
        ));

        // Same executable on a different port must NEVER match
        assert!(!matches_cineforge_process(
            &record,
            &exe,
            r"C:\Program Files\Cineforge\fsb.exe",
            r#""C:\Program Files\Cineforge\fsb.exe" run --port 9999 --host http://127.0.0.1:9999"#,
        ));
    }

    #[tokio::test]
    async fn test_warmup_aborts_on_disconnect_epoch_bump() {
        let user = crate::models::telegram::TelegramUserInfo {
            id: 515151,
            first_name: "Race".to_string(),
            last_name: None,
            username: Some("race_user".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(crate::services::telegram_auth::TelegramAuthService::new_mock_connected(user));
        let provisioning = Arc::new(crate::services::bot_provisioning::BotProvisioningService::new_mock(
            666666,
            "cf_race_bot",
            "race_mock_token",
        ));
        let sidecar = Arc::new(StreamerSidecarService::new_mock(59201));

        spawn_streamer_warmup(
            Arc::clone(&auth),
            Arc::clone(&provisioning),
            Arc::clone(&sidecar),
        );
        // Simulate immediate disconnect before warmup completes
        provisioning.clear_runtime_tokens().await;
        tokio::time::sleep(Duration::from_millis(80)).await;

        assert!(sidecar.inner.active_token_fp.read().await.is_none());
    }

    #[tokio::test]
    async fn test_shutdown_flag_blocks_new_starts() {
        let service = StreamerSidecarService::new_mock(59202);
        service.mark_app_shutting_down();
        let res = service.start_with_token(Some("123:abc")).await;
        assert!(res.is_err());
    }
}
