use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, RwLock as StdRwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

use grammers_client::client::{LoginToken, PasswordToken};
use grammers_client::{Client, SenderPool};
use grammers_session::types::{ChannelState, DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_session::{BoxFuture, Session, SessionData};
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};

use crate::models::telegram::{
    TelegramAccountSummary, TelegramAccountsListResponse, TelegramAuthActionResponse,
    TelegramAuthStatusResponse, TelegramQrResponse, TelegramUserInfo,
};
use crate::services::storage;

fn now_timestamp_label() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    secs.to_string()
}

fn format_display_name(user: &TelegramUserInfo) -> String {
    match (&user.first_name, &user.last_name) {
        (f, Some(l)) if !l.trim().is_empty() => format!("{} {}", f.trim(), l.trim()),
        (f, _) if !f.trim().is_empty() => f.trim().to_string(),
        _ => user
            .username
            .as_deref()
            .map(|u| format!("@{u}"))
            .unwrap_or_else(|| format!("Telegram {}", user.id)),
    }
}

fn mask_phone_label(phone: Option<&str>) -> Option<String> {
    let p = phone?.trim();
    if p.is_empty() {
        return None;
    }
    if p.len() <= 4 {
        return Some(p.to_string());
    }
    let tail = &p[p.len() - 4..];
    Some(format!("***{tail}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TelegramAccountRecord {
    account_id: String,
    telegram_user_id: i64,
    display_name: String,
    username: Option<String>,
    phone_label: Option<String>,
    connected: bool,
    last_used_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct TelegramAccountRegistry {
    active_account_id: Option<String>,
    accounts: Vec<TelegramAccountRecord>,
}

fn load_or_init_registry(owner_id: &str) -> TelegramAccountRegistry {
    if let Ok(Some(bytes)) = storage::load_account_registry(owner_id) {
        if let Ok(reg) = serde_json::from_slice::<TelegramAccountRegistry>(&bytes) {
            return reg;
        }
    }

    let mut reg = TelegramAccountRegistry::default();
    if let Ok(true) = storage::migrate_legacy_single_session(owner_id, "legacy_migrated") {
        reg.active_account_id = Some("legacy_migrated".to_string());
        reg.accounts.push(TelegramAccountRecord {
            account_id: "legacy_migrated".to_string(),
            telegram_user_id: 0,
            display_name: "Migrated Telegram Account".to_string(),
            username: None,
            phone_label: None,
            connected: true,
            last_used_at: now_timestamp_label(),
        });
        save_registry(owner_id, &reg);
    }
    reg
}

fn save_registry(owner_id: &str, reg: &TelegramAccountRegistry) {
    if let Ok(bytes) = serde_json::to_vec(reg) {
        let _ = storage::save_account_registry(owner_id, &bytes);
    }
}

/// Serialized session payload for DPAPI encryption at rest.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PersistedSessionData {
    pub home_dc: i32,
    pub dc_options: HashMap<i32, DcOption>,
    pub peer_infos: HashMap<PeerId, PeerInfo>,
    pub updates_state: UpdatesState,
}

impl From<&SessionData> for PersistedSessionData {
    fn from(data: &SessionData) -> Self {
        Self {
            home_dc: data.home_dc,
            dc_options: data.dc_options.clone(),
            peer_infos: data.peer_infos.clone(),
            updates_state: data.updates_state.clone(),
        }
    }
}

impl From<PersistedSessionData> for SessionData {
    fn from(data: PersistedSessionData) -> Self {
        Self {
            home_dc: data.home_dc,
            dc_options: data.dc_options,
            peer_infos: data.peer_infos,
            updates_state: data.updates_state,
        }
    }
}

#[derive(Debug)]
pub enum DpapiSessionError {
    Poisoned,
    Storage(String),
}

impl std::fmt::Display for DpapiSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Poisoned => write!(f, "session lock is poisoned"),
            Self::Storage(err) => write!(f, "storage error: {err}"),
        }
    }
}

impl std::error::Error for DpapiSessionError {}

/// Custom thread-safe Session storage implementation that persists genuine
/// Telegram MTProto permanent authorization keys, DC options, and updates state
/// directly via Windows DPAPI.
pub struct DpapiSession {
    data: Mutex<SessionData>,
    target_path: StdRwLock<Option<PathBuf>>,
}

impl DpapiSession {
    pub fn new(data: SessionData) -> Self {
        Self {
            data: Mutex::new(data),
            target_path: StdRwLock::new(None),
        }
    }

    pub fn new_with_path(data: SessionData, path: Option<PathBuf>) -> Self {
        Self {
            data: Mutex::new(data),
            target_path: StdRwLock::new(path),
        }
    }

    pub fn set_target_path(&self, path: Option<PathBuf>) {
        if let Ok(mut guard) = self.target_path.write() {
            *guard = path;
        }
    }

    pub fn data(&self) -> Result<MutexGuard<'_, SessionData>, DpapiSessionError> {
        self.data.lock().map_err(|_| DpapiSessionError::Poisoned)
    }

    pub fn clone_session_data(&self) -> Result<SessionData, DpapiSessionError> {
        let guard = self.data()?;
        Ok(SessionData {
            home_dc: guard.home_dc,
            dc_options: guard.dc_options.clone(),
            peer_infos: guard.peer_infos.clone(),
            updates_state: guard.updates_state.clone(),
        })
    }

    /// Encrypts and writes the session data to the configured account path (no-op if pending in-memory).
    pub fn save_to_dpapi(&self) -> Result<(), DpapiSessionError> {
        let path_opt = self
            .target_path
            .read()
            .map_err(|_| DpapiSessionError::Poisoned)?
            .clone();
        let Some(path) = path_opt else {
            return Ok(());
        };
        let session_data = self.clone_session_data()?;
        let persisted = PersistedSessionData::from(&session_data);
        let serialized = serde_json::to_vec(&persisted)
            .map_err(|e| DpapiSessionError::Storage(e.to_string()))?;
        if let (Some(account_dir), Some(owner_dir)) = (path.parent(), path.parent().and_then(|p| p.parent())) {
            let owner = owner_dir.file_name().and_then(|s| s.to_str()).unwrap_or("guest");
            let account = account_dir.file_name().and_then(|s| s.to_str()).unwrap_or("default");
            storage::save_account_session(owner, account, &serialized)
                .map_err(|e| DpapiSessionError::Storage(e.to_string()))?;
        }
        Ok(())
    }

    /// Loads and decrypts the session data for a specific owner and account.
    pub fn load_for_account(owner_id: &str, account_id: &str) -> Result<Self, DpapiSessionError> {
        let path = storage::get_account_session_file_path(owner_id, account_id);
        if let Ok(Some(plaintext)) = storage::load_account_session(owner_id, account_id) {
            if let Ok(persisted) = serde_json::from_slice::<PersistedSessionData>(&plaintext) {
                let session_data = SessionData::from(persisted);
                return Ok(Self::new_with_path(session_data, Some(path)));
            }
        }
        Ok(Self::new_with_path(SessionData::default(), Some(path)))
    }
}

impl Session for DpapiSession {
    type Error = DpapiSessionError;

    fn home_dc_id(&self) -> Result<i32, Self::Error> {
        Ok(self.data()?.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            self.data()?.home_dc = dc_id;
            let _ = self.save_to_dpapi();
            Ok(())
        })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, Self::Error> {
        Ok(self.data()?.dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), Self::Error>> {
        let dc_option = dc_option.clone();
        Box::pin(async move {
            self.data()?
                .dc_options
                .insert(dc_option.id, dc_option.clone());
            let _ = self.save_to_dpapi();
            Ok(())
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, Self::Error>> {
        Box::pin(async move { Ok(self.data()?.peer_infos.get(&peer).cloned()) })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            self.data()?
                .peer_infos
                .entry(peer.id())
                .or_insert_with(|| peer.clone())
                .extend_info(&peer);
            let _ = self.save_to_dpapi();
            Ok(())
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, Self::Error>> {
        Box::pin(async move { Ok(self.data()?.updates_state.clone()) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            let mut data = self.data()?;
            match update {
                UpdateState::All(updates_state) => {
                    data.updates_state = updates_state;
                }
                UpdateState::Primary { pts, date, seq } => {
                    data.updates_state.pts = pts;
                    data.updates_state.date = date;
                    data.updates_state.seq = seq;
                }
                UpdateState::Secondary { qts } => {
                    data.updates_state.qts = qts;
                }
                UpdateState::Channel { id, pts } => {
                    data.updates_state.channels.retain(|c| c.id != id);
                    data.updates_state.channels.push(ChannelState { id, pts });
                }
            }
            drop(data);
            let _ = self.save_to_dpapi();
            Ok(())
        })
    }
}

/// Renders a given Telegram login URI (`tg://login?token=...`) into an inline SVG string.
pub fn render_qr_svg(uri: &str) -> Result<String, String> {
    use qrcode::render::svg;
    use qrcode::QrCode;

    let code = QrCode::new(uri.as_bytes()).map_err(|e| format!("Failed to generate QR: {e}"))?;
    let image = code
        .render::<svg::Color>()
        .min_dimensions(256, 256)
        .dark_color(svg::Color("#0c0e14"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Ok(image)
}

/// Strongly-typed credentials for Telegram MTProto client.
/// Loaded strictly from supported configuration without hardcoded fallbacks.
#[derive(Clone, Debug)]
pub struct TelegramAuthConfig {
    pub api_id: i32,
    pub api_hash: String,
}

impl TelegramAuthConfig {
    /// Loads Telegram API credentials from runtime environment or build-time Rust fallback.
    pub fn from_env() -> Result<Self, String> {
        let (api_id, api_hash) = crate::config::resolve_telegram_credentials()?;
        Ok(Self { api_id, api_hash })
    }
}

/// State tracking for ongoing authorization.
pub enum MtprotoAuthState {
    Disconnected,
    Connected {
        account_id: String,
        user: TelegramUserInfo,
    },
}

enum PendingAuthStep {
    QrPending {
        dc_id: i32,
        token: Vec<u8>,
        expires_at: std::time::Instant,
        qr_uri: String,
        qr_svg: String,
    },
    CodePending {
        login_token: LoginToken,
    },
    PasswordPending {
        password_token: PasswordToken,
        hint: Option<String>,
    },
}

struct PendingLoginContext {
    client: Client,
    session: Arc<DpapiSession>,
    runner_task: tokio::task::JoinHandle<()>,
    step: PendingAuthStep,
}

pub struct MtprotoTelegramBackend {
    config_result: Result<TelegramAuthConfig, String>,
    owner_id: Arc<RwLock<String>>,
    active_account_id: Arc<RwLock<Option<String>>>,
    client: Arc<RwLock<Option<Client>>>,
    session: Arc<RwLock<Arc<DpapiSession>>>,
    auth_state: Arc<RwLock<MtprotoAuthState>>,
    runner_task: Arc<RwLock<Option<tokio::task::JoinHandle<()>>>>,
    pending_login: Arc<RwLock<Option<PendingLoginContext>>>,
    /// Throttles opportunistic session restores in `get_status`, keyed by
    /// `owner|account`, so a poll cannot trigger a Telegram connection each time.
    restore_attempt: Arc<tokio::sync::Mutex<Option<(String, std::time::Instant)>>>,
}

fn get_cached_personal_bot() -> Option<crate::models::provisioning::PersonalBotInfo> {
    storage::load_encrypted_bot_mapping()
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<crate::models::provisioning::PersonalBotMapping>(&bytes).ok())
        .map(|m| crate::models::provisioning::PersonalBotInfo {
            bot_id: m.bot_id,
            bot_username: m.bot_username,
            status: "ready".to_string(),
        })
}

impl MtprotoTelegramBackend {
    pub fn new(config_result: Result<TelegramAuthConfig, String>) -> Self {
        let owner_id = "guest".to_string();
        let reg = load_or_init_registry(&owner_id);
        let active_id = reg.active_account_id.clone();
        storage::set_active_storage_scope(Some(&owner_id), active_id.as_deref());

        let initial_session = if let Some(ref acc_id) = active_id {
            DpapiSession::load_for_account(&owner_id, acc_id)
                .unwrap_or_else(|_| DpapiSession::new(SessionData::default()))
        } else {
            DpapiSession::new(SessionData::default())
        };

        Self {
            config_result,
            owner_id: Arc::new(RwLock::new(owner_id)),
            active_account_id: Arc::new(RwLock::new(active_id)),
            client: Arc::new(RwLock::new(None)),
            session: Arc::new(RwLock::new(Arc::new(initial_session))),
            auth_state: Arc::new(RwLock::new(MtprotoAuthState::Disconnected)),
            runner_task: Arc::new(RwLock::new(None)),
            pending_login: Arc::new(RwLock::new(None)),
            restore_attempt: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    async fn clear_in_memory_client(&self, sign_out_remote: bool) {
        let client_opt = {
            let mut client_lock = self.client.write().await;
            client_lock.take()
        };
        if let Some(client) = client_opt {
            if sign_out_remote {
                let _ = client.sign_out().await;
            }
            client.disconnect();
        }
        let task_opt = {
            let mut task_lock = self.runner_task.write().await;
            task_lock.take()
        };
        if let Some(task) = task_opt {
            task.abort();
        }
        *self.auth_state.write().await = MtprotoAuthState::Disconnected;
    }

    async fn clear_pending_login(&self) {
        let pending_opt = self.pending_login.write().await.take();
        if let Some(p) = pending_opt {
            p.client.disconnect();
            p.runner_task.abort();
        }
    }

    async fn spawn_client_for_session(
        &self,
        session: Arc<DpapiSession>,
    ) -> Result<(Client, tokio::task::JoinHandle<()>), String> {
        let config = self.config_result.as_ref().map_err(|e| e.clone())?;
        let pool = SenderPool::new(session, config.api_id);
        let handle = pool.handle;
        let runner = pool.runner;
        let runner_handle = tokio::spawn(async move {
            runner.run().await;
        });
        Ok((Client::new(handle), runner_handle))
    }

    /// Initializes client connection to Telegram MTProto servers for the active account.
    async fn get_or_create_client(&self) -> Result<Client, String> {
        let mut client_lock = self.client.write().await;
        if let Some(ref client) = *client_lock {
            return Ok(client.clone());
        }

        let session = Arc::clone(&*self.session.read().await);
        let (client, runner_handle) = self.spawn_client_for_session(session).await?;
        *self.runner_task.write().await = Some(runner_handle);
        *client_lock = Some(client.clone());
        Ok(client)
    }

    /// Returns the active client or initializes a new connection.
    pub async fn get_client(&self) -> Result<Client, String> {
        self.get_or_create_client().await
    }

    async fn finalize_pending_login(
        &self,
        user_info: TelegramUserInfo,
    ) -> Result<String, String> {
        let pending = self
            .pending_login
            .write()
            .await
            .take()
            .ok_or_else(|| "Pending login session missing.".to_string())?;

        let owner = self.owner_id.read().await.clone();
        let mut reg = load_or_init_registry(&owner);

        // Reuse existing stable account_id if this Telegram user ID is already registered
        let account_id = reg
            .accounts
            .iter()
            .find(|a| a.telegram_user_id == user_info.id && user_info.id != 0)
            .map(|a| a.account_id.clone())
            .unwrap_or_else(|| format!("tg_{}", user_info.id));

        let target_path = storage::get_account_session_file_path(&owner, &account_id);
        pending.session.set_target_path(Some(target_path));
        pending
            .session
            .save_to_dpapi()
            .map_err(|e| format!("Failed to persist encrypted Telegram session: {e}"))?;

        let record = TelegramAccountRecord {
            account_id: account_id.clone(),
            telegram_user_id: user_info.id,
            display_name: format_display_name(&user_info),
            username: user_info.username.clone(),
            phone_label: mask_phone_label(user_info.phone.as_deref()),
            connected: true,
            last_used_at: now_timestamp_label(),
        };

        if let Some(existing) = reg.accounts.iter_mut().find(|a| a.account_id == account_id) {
            *existing = record;
        } else {
            reg.accounts.push(record);
        }
        reg.active_account_id = Some(account_id.clone());
        save_registry(&owner, &reg);

        // Cleanly disconnect previous active client WITHOUT signing it out remotely
        self.clear_in_memory_client(false).await;
        storage::set_active_storage_scope(Some(&owner), Some(&account_id));

        *self.active_account_id.write().await = Some(account_id.clone());
        *self.session.write().await = pending.session;
        *self.client.write().await = Some(pending.client);
        *self.runner_task.write().await = Some(pending.runner_task);
        *self.auth_state.write().await = MtprotoAuthState::Connected {
            account_id: account_id.clone(),
            user: user_info,
        };

        Ok(account_id)
    }

    pub async fn get_status(&self) -> Result<TelegramAuthStatusResponse, String> {
        let state = self.auth_state.read().await;
        match &*state {
            MtprotoAuthState::Connected { account_id, user } => Ok(TelegramAuthStatusResponse {
                connected: true,
                status: "connected".to_string(),
                user: Some(user.clone()),
                personal_bot: get_cached_personal_bot(),
                active_account_id: Some(account_id.clone()),
            }),
            MtprotoAuthState::Disconnected => {
                drop(state);
                let owner = self.owner_id.read().await.clone();
                let active_id_opt = self.active_account_id.read().await.clone();

                if let Some(acc_id) = active_id_opt {
                    let has_file = storage::get_account_session_file_path(&owner, &acc_id).exists();
                    if has_file && self.config_result.is_ok() {
                        // Restoring a saved session requires live Telegram I/O. Poll
                        // throttling keeps `GET /status` cheap and prevents a failed
                        // restore from reconnecting on every frontend poll.
                        const RESTORE_RETRY: std::time::Duration =
                            std::time::Duration::from_secs(30);
                        let restore_key = format!("{owner}|{acc_id}");
                        let should_attempt = match self.restore_attempt.try_lock() {
                            Ok(mut gate) => {
                                let fresh = gate
                                    .as_ref()
                                    .map(|(key, at)| {
                                        key != &restore_key || at.elapsed() >= RESTORE_RETRY
                                    })
                                    .unwrap_or(true);
                                if fresh {
                                    *gate = Some((restore_key, std::time::Instant::now()));
                                }
                                fresh
                            }
                            // Another poll is already restoring: report the cached
                            // state instead of queueing more network work.
                            Err(_) => false,
                        };

                        if should_attempt {
                            storage::set_active_storage_scope(Some(&owner), Some(&acc_id));
                            if let Ok(client) = self.get_or_create_client().await {
                                if let Ok(true) = client.is_authorized().await {
                                    if let Ok(me) = client.get_me().await {
                                        let user_info = TelegramUserInfo {
                                            id: me.id().bare_id().unwrap_or(0),
                                            first_name: me.first_name().unwrap_or("User").to_string(),
                                            last_name: me.last_name().map(|s| s.to_string()),
                                            username: me.username().map(|s| s.to_string()),
                                            phone: me.phone().map(|s| s.to_string()),
                                            is_premium: false,
                                        };

                                        let mut reg = load_or_init_registry(&owner);
                                        if let Some(rec) = reg.accounts.iter_mut().find(|a| a.account_id == acc_id) {
                                            rec.telegram_user_id = user_info.id;
                                            rec.display_name = format_display_name(&user_info);
                                            rec.username = user_info.username.clone();
                                            rec.phone_label = mask_phone_label(user_info.phone.as_deref());
                                            rec.connected = true;
                                            rec.last_used_at = now_timestamp_label();
                                            save_registry(&owner, &reg);
                                        }

                                        *self.auth_state.write().await = MtprotoAuthState::Connected {
                                            account_id: acc_id.clone(),
                                            user: user_info.clone(),
                                        };

                                        return Ok(TelegramAuthStatusResponse {
                                            connected: true,
                                            status: "connected".to_string(),
                                            user: Some(user_info),
                                            personal_bot: get_cached_personal_bot(),
                                            active_account_id: Some(acc_id),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }

                Ok(TelegramAuthStatusResponse {
                    connected: false,
                    status: "disconnected".to_string(),
                    user: None,
                    personal_bot: None,
                    active_account_id: None,
                })
            }
        }
    }

    pub async fn list_accounts(&self) -> TelegramAccountsListResponse {
        let owner = self.owner_id.read().await.clone();
        let reg = load_or_init_registry(&owner);
        let active_id = self.active_account_id.read().await.clone().or(reg.active_account_id);
        let accounts = reg
            .accounts
            .into_iter()
            .map(|a| TelegramAccountSummary {
                active: active_id.as_deref() == Some(a.account_id.as_str()),
                account_id: a.account_id,
                telegram_user_id: a.telegram_user_id,
                display_name: a.display_name,
                username: a.username,
                phone_label: a.phone_label,
                connected: a.connected,
                last_used_at: a.last_used_at,
            })
            .collect();

        TelegramAccountsListResponse {
            owner_id: owner,
            active_account_id: active_id,
            accounts,
        }
    }

    pub async fn set_owner(&self, owner_id: Option<String>) -> Result<TelegramAuthStatusResponse, String> {
        let normalized_owner = owner_id
            .as_deref()
            .map(storage::sanitize_scope_segment)
            .filter(|s| !s.is_empty());

        // Always clear active in-memory client & pending login without deleting any disk sessions
        self.clear_pending_login().await;
        self.clear_in_memory_client(false).await;

        let Some(uid) = normalized_owner else {
            *self.owner_id.write().await = "guest".to_string();
            *self.active_account_id.write().await = None;
            *self.session.write().await = Arc::new(DpapiSession::new(SessionData::default()));
            storage::set_active_storage_scope(None, None);
            return Ok(TelegramAuthStatusResponse {
                connected: false,
                status: "disconnected".to_string(),
                user: None,
                personal_bot: None,
                active_account_id: None,
            });
        };

        let reg = load_or_init_registry(&uid);
        let next_active = reg.active_account_id.clone();
        *self.owner_id.write().await = uid.clone();
        *self.active_account_id.write().await = next_active.clone();

        if let Some(ref acc_id) = next_active {
            storage::set_active_storage_scope(Some(&uid), Some(acc_id));
            let loaded = DpapiSession::load_for_account(&uid, acc_id)
                .unwrap_or_else(|_| DpapiSession::new(SessionData::default()));
            *self.session.write().await = Arc::new(loaded);
        } else {
            storage::set_active_storage_scope(Some(&uid), None);
            *self.session.write().await = Arc::new(DpapiSession::new(SessionData::default()));
        }

        self.get_status().await
    }

    pub async fn switch_account(&self, account_id: &str) -> Result<TelegramAuthActionResponse, String> {
        let owner = self.owner_id.read().await.clone();
        let mut reg = load_or_init_registry(&owner);
        let Some(idx) = reg.accounts.iter().position(|a| a.account_id == account_id) else {
            return Err("Selected Telegram account was not found locally.".to_string());
        };

        self.clear_pending_login().await;
        self.clear_in_memory_client(false).await;

        storage::set_active_storage_scope(Some(&owner), Some(account_id));
        let loaded_session = Arc::new(
            DpapiSession::load_for_account(&owner, account_id)
                .map_err(|e| format!("Failed to load saved Telegram session: {e}"))?,
        );
        *self.session.write().await = Arc::clone(&loaded_session);
        *self.active_account_id.write().await = Some(account_id.to_string());

        reg.active_account_id = Some(account_id.to_string());
        reg.accounts[idx].last_used_at = now_timestamp_label();

        if self.config_result.is_ok() {
            if let Ok(client) = self.get_or_create_client().await {
                if let Ok(true) = client.is_authorized().await {
                    if let Ok(me) = client.get_me().await {
                        let user_info = TelegramUserInfo {
                            id: me.id().bare_id().unwrap_or(0),
                            first_name: me.first_name().unwrap_or("User").to_string(),
                            last_name: me.last_name().map(|s| s.to_string()),
                            username: me.username().map(|s| s.to_string()),
                            phone: me.phone().map(|s| s.to_string()),
                            is_premium: false,
                        };
                        reg.accounts[idx].telegram_user_id = user_info.id;
                        reg.accounts[idx].display_name = format_display_name(&user_info);
                        reg.accounts[idx].username = user_info.username.clone();
                        reg.accounts[idx].phone_label = mask_phone_label(user_info.phone.as_deref());
                        reg.accounts[idx].connected = true;
                        save_registry(&owner, &reg);

                        *self.auth_state.write().await = MtprotoAuthState::Connected {
                            account_id: account_id.to_string(),
                            user: user_info.clone(),
                        };

                        return Ok(TelegramAuthActionResponse {
                            status: "connected".to_string(),
                            message: format!("Switched active Telegram account to {}.", format_display_name(&user_info)),
                            user: Some(user_info),
                            hint: None,
                            account_id: Some(account_id.to_string()),
                        });
                    }
                }
            }
        }

        reg.accounts[idx].connected = false;
        save_registry(&owner, &reg);

        Ok(TelegramAuthActionResponse {
            status: "disconnected".to_string(),
            message: "Saved session expired or offline. Please reconnect this account.".to_string(),
            user: None,
            hint: None,
            account_id: Some(account_id.to_string()),
        })
    }

    pub async fn start_qr(&self) -> Result<TelegramQrResponse, String> {
        let config = self.config_result.as_ref().map_err(|e| e.clone())?;
        self.clear_pending_login().await;

        let pending_session = Arc::new(DpapiSession::new(SessionData::default()));
        let (client, runner_task) = self.spawn_client_for_session(Arc::clone(&pending_session)).await?;

        let mut current_dc = 2;
        let mut attempts = 0;

        loop {
            let request = tl::functions::auth::ExportLoginToken {
                api_id: config.api_id,
                api_hash: config.api_hash.clone(),
                except_ids: Vec::new(),
            };

            let response = match client.invoke_in_dc(current_dc, &request).await {
                Ok(r) => r,
                Err(e) => {
                    client.disconnect();
                    runner_task.abort();
                    return Err(format!("Failed to export login token from Telegram (DC {current_dc}): {e}"));
                }
            };

            match response {
                tl::enums::auth::LoginToken::Token(token) => {
                    let token_b64 = base64::Engine::encode(
                        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                        &token.token,
                    );
                    let qr_uri = format!("tg://login?token={token_b64}");
                    let qr_svg = render_qr_svg(&qr_uri)?;

                    *self.pending_login.write().await = Some(PendingLoginContext {
                        client,
                        session: pending_session,
                        runner_task,
                        step: PendingAuthStep::QrPending {
                            dc_id: current_dc,
                            token: token.token,
                            expires_at: std::time::Instant::now()
                                + std::time::Duration::from_secs(token.expires as u64),
                            qr_uri: qr_uri.clone(),
                            qr_svg: qr_svg.clone(),
                        },
                    });

                    return Ok(TelegramQrResponse {
                        qr_uri,
                        qr_svg,
                        expires_in: token.expires,
                    });
                }
                tl::enums::auth::LoginToken::MigrateTo(migrate) => {
                    attempts += 1;
                    if attempts > 3 {
                        client.disconnect();
                        runner_task.abort();
                        return Err(format!(
                            "Exceeded maximum DC migration attempts during QR export (target DC: {})",
                            migrate.dc_id
                        ));
                    }
                    log::info!("Telegram QR login requested DC migration to DC {}", migrate.dc_id);
                    current_dc = migrate.dc_id;
                    let _ = pending_session.set_home_dc_id(migrate.dc_id).await;
                }
                tl::enums::auth::LoginToken::Success(_) => {
                    client.disconnect();
                    runner_task.abort();
                    return Err("Unexpected immediate success on QR export".to_string());
                }
            }
        }
    }

    pub async fn check_qr(&self) -> Result<TelegramAuthActionResponse, String> {
        let config = self.config_result.as_ref().map_err(|e| e.clone())?;
        let (dc_id, expires_at, client) = {
            let pending_guard = self.pending_login.read().await;
            let Some(ref pending) = *pending_guard else {
                return Err("No QR login in progress. Please start a new QR code.".to_string());
            };
            match &pending.step {
                PendingAuthStep::QrPending { dc_id, expires_at, .. } => {
                    (*dc_id, *expires_at, pending.client.clone())
                }
                _ => {
                    return Err("No QR login in progress. Please start a new QR code.".to_string());
                }
            }
        };

        if std::time::Instant::now() > expires_at {
            self.clear_pending_login().await;
            return Ok(TelegramAuthActionResponse {
                status: "expired".to_string(),
                message: "QR code has expired. Please refresh the code.".to_string(),
                user: None,
                hint: None,
                account_id: None,
            });
        }

        let request = tl::functions::auth::ExportLoginToken {
            api_id: config.api_id,
            api_hash: config.api_hash.clone(),
            except_ids: Vec::new(),
        };

        let response = client
            .invoke_in_dc(dc_id, &request)
            .await
            .map_err(|e| format!("Failed to poll QR status: {e}"))?;

        match response {
            tl::enums::auth::LoginToken::Success(auth_success) => {
                if let tl::enums::auth::Authorization::Authorization(auth) = auth_success.authorization {
                    if let tl::enums::User::User(u) = auth.user {
                        let user_info = TelegramUserInfo {
                            id: u.id,
                            first_name: u.first_name.unwrap_or_default(),
                            last_name: u.last_name,
                            username: u.username,
                            phone: u.phone,
                            is_premium: false,
                        };
                        let account_id = self.finalize_pending_login(user_info.clone()).await?;
                        return Ok(TelegramAuthActionResponse {
                            status: "connected".to_string(),
                            message: "Successfully connected via QR code!".to_string(),
                            user: Some(user_info),
                            hint: None,
                            account_id: Some(account_id),
                        });
                    }
                }

                Ok(TelegramAuthActionResponse {
                    status: "qr_pending".to_string(),
                    message: "Waiting for approval in Telegram mobile app...".to_string(),
                    user: None,
                    hint: None,
                    account_id: None,
                })
            }
            tl::enums::auth::LoginToken::Token(_) => Ok(TelegramAuthActionResponse {
                status: "qr_pending".to_string(),
                message: "Waiting for approval in Telegram mobile app...".to_string(),
                user: None,
                hint: None,
                account_id: None,
            }),
            tl::enums::auth::LoginToken::MigrateTo(migrate) => {
                log::info!("QR scan approved with DC migration required to DC {}", migrate.dc_id);
                let import_req = tl::functions::auth::ImportLoginToken {
                    token: migrate.token.clone(),
                };
                let imported = client
                    .invoke_in_dc(migrate.dc_id, &import_req)
                    .await
                    .map_err(|e| format!("Failed to import login token into target DC {}: {e}", migrate.dc_id))?;

                match imported {
                    tl::enums::auth::LoginToken::Success(auth_success) => {
                        if let tl::enums::auth::Authorization::Authorization(auth) = auth_success.authorization {
                            if let tl::enums::User::User(u) = auth.user {
                                let user_info = TelegramUserInfo {
                                    id: u.id,
                                    first_name: u.first_name.unwrap_or_default(),
                                    last_name: u.last_name,
                                    username: u.username,
                                    phone: u.phone,
                                    is_premium: false,
                                };
                                {
                                    let pending_guard = self.pending_login.read().await;
                                    if let Some(ref p) = *pending_guard {
                                        let _ = p.session.set_home_dc_id(migrate.dc_id).await;
                                    }
                                }
                                let account_id = self.finalize_pending_login(user_info.clone()).await?;
                                return Ok(TelegramAuthActionResponse {
                                    status: "connected".to_string(),
                                    message: "Successfully connected via QR code across data centers!".to_string(),
                                    user: Some(user_info),
                                    hint: None,
                                    account_id: Some(account_id),
                                });
                            }
                        }
                        Ok(TelegramAuthActionResponse {
                            status: "qr_pending".to_string(),
                            message: "Waiting for approval in Telegram mobile app...".to_string(),
                            user: None,
                            hint: None,
                            account_id: None,
                        })
                    }
                    tl::enums::auth::LoginToken::Token(t) => {
                        let token_b64 = base64::Engine::encode(
                            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                            &t.token,
                        );
                        let qr_uri = format!("tg://login?token={token_b64}");
                        let qr_svg = render_qr_svg(&qr_uri)?;
                        let mut pending_guard = self.pending_login.write().await;
                        if let Some(ref mut pending) = *pending_guard {
                            pending.step = PendingAuthStep::QrPending {
                                dc_id: migrate.dc_id,
                                token: t.token,
                                expires_at: std::time::Instant::now()
                                    + std::time::Duration::from_secs(t.expires as u64),
                                qr_uri,
                                qr_svg,
                            };
                        }
                        Ok(TelegramAuthActionResponse {
                            status: "qr_pending".to_string(),
                            message: "QR code updated for your account data center.".to_string(),
                            user: None,
                            hint: None,
                            account_id: None,
                        })
                    }
                    tl::enums::auth::LoginToken::MigrateTo(other) => {
                        Err(format!("Chained DC migration not supported: DC {}", other.dc_id))
                    }
                }
            }
        }
    }

    pub async fn request_phone_code(&self, phone: &str) -> Result<TelegramAuthActionResponse, String> {
        let config = self.config_result.as_ref().map_err(|e| e.clone())?;
        self.clear_pending_login().await;

        let pending_session = Arc::new(DpapiSession::new(SessionData::default()));
        let (client, runner_task) = self.spawn_client_for_session(Arc::clone(&pending_session)).await?;
        let clean_phone = phone.trim().to_string();

        let login_token = match client.request_login_code(&clean_phone, &config.api_hash).await {
            Ok(t) => t,
            Err(e) => {
                client.disconnect();
                runner_task.abort();
                return Err(format!("Failed to request verification code: {e}"));
            }
        };

        *self.pending_login.write().await = Some(PendingLoginContext {
            client,
            session: pending_session,
            runner_task,
            step: PendingAuthStep::CodePending { login_token },
        });

        Ok(TelegramAuthActionResponse {
            status: "code_pending".to_string(),
            message: format!("Verification code sent for {clean_phone}"),
            user: None,
            hint: None,
            account_id: None,
        })
    }

    pub async fn submit_code(&self, code: &str) -> Result<TelegramAuthActionResponse, String> {
        let sign_in_res = {
            let pending_guard = self.pending_login.read().await;
            let Some(ref pending) = *pending_guard else {
                return Err("No phone code login in progress.".to_string());
            };
            let PendingAuthStep::CodePending { ref login_token } = pending.step else {
                return Err("No phone code login in progress.".to_string());
            };
            pending.client.sign_in(login_token, code.trim()).await
        };

        match sign_in_res {
            Ok(user) => {
                let user_info = TelegramUserInfo {
                    id: user.id().bare_id().unwrap_or(0),
                    first_name: user.first_name().unwrap_or("User").to_string(),
                    last_name: user.last_name().map(|s| s.to_string()),
                    username: user.username().map(|s| s.to_string()),
                    phone: user.phone().map(|s| s.to_string()),
                    is_premium: false,
                };
                let account_id = self.finalize_pending_login(user_info.clone()).await?;
                Ok(TelegramAuthActionResponse {
                    status: "connected".to_string(),
                    message: "Successfully signed in with verification code!".to_string(),
                    user: Some(user_info),
                    hint: None,
                    account_id: Some(account_id),
                })
            }
            Err(grammers_client::SignInError::PasswordRequired(password_token)) => {
                let hint = password_token.hint().map(|s| s.to_string());
                let mut pending_guard = self.pending_login.write().await;
                if let Some(ref mut pending) = *pending_guard {
                    pending.step = PendingAuthStep::PasswordPending {
                        password_token,
                        hint: hint.clone(),
                    };
                }
                Ok(TelegramAuthActionResponse {
                    status: "password_pending".to_string(),
                    message: "Two-step verification password is required.".to_string(),
                    user: None,
                    hint,
                    account_id: None,
                })
            }
            Err(grammers_client::SignInError::InvalidCode) => Ok(TelegramAuthActionResponse {
                status: "invalid_code".to_string(),
                message: "The verification code you entered is invalid. Please try again.".to_string(),
                user: None,
                hint: None,
                account_id: None,
            }),
            Err(e) => Err(format!("Sign in failed: {e}")),
        }
    }

    pub async fn submit_password(&self, password: &str) -> Result<TelegramAuthActionResponse, String> {
        let (client, password_token, hint) = {
            let mut pending_guard = self.pending_login.write().await;
            let Some(ref mut pending) = *pending_guard else {
                return Err("No password pending. Please restart login.".to_string());
            };
            let prev = std::mem::replace(
                &mut pending.step,
                PendingAuthStep::QrPending {
                    dc_id: 2,
                    token: Vec::new(),
                    expires_at: std::time::Instant::now(),
                    qr_uri: String::new(),
                    qr_svg: String::new(),
                },
            );
            match prev {
                PendingAuthStep::PasswordPending { password_token, hint } => {
                    (pending.client.clone(), password_token, hint)
                }
                _ => {
                    return Err("No password pending. Please restart login.".to_string());
                }
            }
        };

        match client.check_password(password_token, password.trim()).await {
            Ok(user) => {
                let user_info = TelegramUserInfo {
                    id: user.id().bare_id().unwrap_or(0),
                    first_name: user.first_name().unwrap_or("User").to_string(),
                    last_name: user.last_name().map(|s| s.to_string()),
                    username: user.username().map(|s| s.to_string()),
                    phone: user.phone().map(|s| s.to_string()),
                    is_premium: false,
                };
                let account_id = self.finalize_pending_login(user_info.clone()).await?;
                Ok(TelegramAuthActionResponse {
                    status: "connected".to_string(),
                    message: "Two-step verification successful! Connected to Telegram.".to_string(),
                    user: Some(user_info),
                    hint: None,
                    account_id: Some(account_id),
                })
            }
            Err(grammers_client::SignInError::InvalidPassword(retry_token)) => {
                let mut pending_guard = self.pending_login.write().await;
                if let Some(ref mut pending) = *pending_guard {
                    pending.step = PendingAuthStep::PasswordPending {
                        password_token: retry_token,
                        hint: hint.clone(),
                    };
                }
                Ok(TelegramAuthActionResponse {
                    status: "invalid_password".to_string(),
                    message: "The 2FA password is incorrect. Please try again.".to_string(),
                    user: None,
                    hint,
                    account_id: None,
                })
            }
            Err(e) => Err(format!("Password verification failed: {e}")),
        }
    }

    pub async fn disconnect_account(
        &self,
        account_id: Option<&str>,
        remove_all: bool,
    ) -> Result<TelegramAuthActionResponse, String> {
        let owner = self.owner_id.read().await.clone();

        if remove_all {
            self.clear_pending_login().await;
            self.clear_in_memory_client(true).await;
            *self.active_account_id.write().await = None;
            *self.session.write().await = Arc::new(DpapiSession::new(SessionData::default()));
            storage::set_active_storage_scope(Some(&owner), None);
            let _ = storage::delete_all_owner_accounts(&owner);

            return Ok(TelegramAuthActionResponse {
                status: "disconnected".to_string(),
                message: "All local Telegram accounts removed for this Cineforge profile.".to_string(),
                user: None,
                hint: None,
                account_id: None,
            });
        }

        let current_active = self.active_account_id.read().await.clone();
        let target_id = account_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(current_active.clone());

        let Some(target_id) = target_id else {
            self.clear_in_memory_client(false).await;
            return Ok(TelegramAuthActionResponse {
                status: "disconnected".to_string(),
                message: "No active Telegram account to disconnect.".to_string(),
                user: None,
                hint: None,
                account_id: None,
            });
        };

        let is_disconnecting_active = current_active.as_deref() == Some(target_id.as_str());
        if is_disconnecting_active {
            self.clear_in_memory_client(true).await;
            *self.active_account_id.write().await = None;
            *self.session.write().await = Arc::new(DpapiSession::new(SessionData::default()));
            storage::set_active_storage_scope(Some(&owner), None);
        }

        let _ = storage::delete_account_dir(&owner, &target_id);
        let mut reg = load_or_init_registry(&owner);
        reg.accounts.retain(|a| a.account_id != target_id);
        if reg.active_account_id.as_deref() == Some(target_id.as_str()) {
            reg.active_account_id = reg.accounts.first().map(|a| a.account_id.clone());
        }
        let fallback_id = reg.active_account_id.clone();
        save_registry(&owner, &reg);

        if is_disconnecting_active {
            if let Some(next_id) = fallback_id {
                return self.switch_account(&next_id).await;
            }
        }

        Ok(TelegramAuthActionResponse {
            status: if is_disconnecting_active {
                "disconnected".to_string()
            } else {
                "connected".to_string()
            },
            message: "Selected Telegram account disconnected.".to_string(),
            user: None,
            hint: None,
            account_id: Some(target_id),
        })
    }

    pub async fn disconnect(&self) -> Result<TelegramAuthActionResponse, String> {
        self.disconnect_account(None, false).await
    }
}

/// Simulated mock backend for fast, deterministic unit & integration tests.
pub struct MockTelegramBackend {
    pub state: Arc<RwLock<TelegramAuthStatusResponse>>,
    pub mock_hint: Option<String>,
}

impl MockTelegramBackend {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(TelegramAuthStatusResponse {
                connected: false,
                status: "disconnected".to_string(),
                user: None,
                personal_bot: None,
                active_account_id: None,
            })),
            mock_hint: Some("Cineforge 2FA Hint".to_string()),
        }
    }

    pub fn new_connected(user: TelegramUserInfo) -> Self {
        let acc_id = format!("tg_{}", user.id);
        Self {
            state: Arc::new(RwLock::new(TelegramAuthStatusResponse {
                connected: true,
                status: "connected".to_string(),
                user: Some(user),
                personal_bot: Some(crate::models::provisioning::PersonalBotInfo {
                    bot_id: 88888888,
                    bot_username: "cf_mock_streamer_bot".to_string(),
                    status: "ready".to_string(),
                }),
                active_account_id: Some(acc_id),
            })),
            mock_hint: None,
        }
    }

    pub async fn get_status(&self) -> Result<TelegramAuthStatusResponse, String> {
        let state = self.state.read().await;
        Ok(state.clone())
    }

    pub async fn start_qr(&self) -> Result<TelegramQrResponse, String> {
        let qr_uri = "tg://login?token=mock_test_token_abcdef123456".to_string();
        let qr_svg = render_qr_svg(&qr_uri)?;

        let mut state = self.state.write().await;
        state.status = "qr_pending".to_string();
        state.connected = false;

        Ok(TelegramQrResponse {
            qr_uri,
            qr_svg,
            expires_in: 60,
        })
    }

    pub async fn check_qr(&self) -> Result<TelegramAuthActionResponse, String> {
        let mut state = self.state.write().await;
        if state.status == "qr_pending" {
            let user = TelegramUserInfo {
                id: 99887766,
                first_name: "MockUser".to_string(),
                last_name: Some("Tester".to_string()),
                username: Some("mock_tester".to_string()),
                phone: Some("+1234567890".to_string()),
                is_premium: true,
            };
            state.connected = true;
            state.status = "connected".to_string();
            state.user = Some(user.clone());

            let dummy_session = PersistedSessionData::from(&SessionData::default());
            let json = serde_json::to_vec(&dummy_session).unwrap();
            let _ = storage::save_encrypted_session(&json);

            Ok(TelegramAuthActionResponse {
                status: "connected".to_string(),
                message: "Mock QR scan approved!".to_string(),
                user: Some(user),
                hint: None,
                account_id: Some("tg_99887766".to_string()),
            })
        } else {
            Ok(TelegramAuthActionResponse {
                status: state.status.clone(),
                message: "No QR pending".to_string(),
                user: state.user.clone(),
                hint: None,
                account_id: state.active_account_id.clone(),
            })
        }
    }

    pub async fn request_phone_code(&self, phone: &str) -> Result<TelegramAuthActionResponse, String> {
        let mut state = self.state.write().await;
        state.status = "code_pending".to_string();
        state.connected = false;

        Ok(TelegramAuthActionResponse {
            status: "code_pending".to_string(),
            message: format!("Mock verification code sent to {phone}"),
            user: None,
            hint: None,
            account_id: None,
        })
    }

    pub async fn submit_code(&self, code: &str) -> Result<TelegramAuthActionResponse, String> {
        let mut state = self.state.write().await;
        if code == "2fa_code" {
            state.status = "password_pending".to_string();
            return Ok(TelegramAuthActionResponse {
                status: "password_pending".to_string(),
                message: "2FA password required".to_string(),
                user: None,
                hint: self.mock_hint.clone(),
                account_id: None,
            });
        }

        if code == "12345" {
            let user = TelegramUserInfo {
                id: 11223344,
                first_name: "PhoneUser".to_string(),
                last_name: None,
                username: Some("phone_user".to_string()),
                phone: Some("+1987654321".to_string()),
                is_premium: false,
            };
            state.connected = true;
            state.status = "connected".to_string();
            state.user = Some(user.clone());
            state.active_account_id = Some("tg_11223344".to_string());

            let dummy_session = PersistedSessionData::from(&SessionData::default());
            let json = serde_json::to_vec(&dummy_session).unwrap();
            let _ = storage::save_encrypted_session(&json);

            Ok(TelegramAuthActionResponse {
                status: "connected".to_string(),
                message: "Signed in successfully with phone code!".to_string(),
                user: Some(user),
                hint: None,
                account_id: Some("tg_11223344".to_string()),
            })
        } else {
            Ok(TelegramAuthActionResponse {
                status: "invalid_code".to_string(),
                message: "Invalid verification code".to_string(),
                user: None,
                hint: None,
                account_id: None,
            })
        }
    }

    pub async fn submit_password(&self, password: &str) -> Result<TelegramAuthActionResponse, String> {
        let mut state = self.state.write().await;
        if password == "correct_password" {
            let user = TelegramUserInfo {
                id: 44556677,
                first_name: "2faUser".to_string(),
                last_name: None,
                username: Some("secure_user".to_string()),
                phone: Some("+1122334455".to_string()),
                is_premium: true,
            };
            state.connected = true;
            state.status = "connected".to_string();
            state.user = Some(user.clone());
            state.active_account_id = Some("tg_44556677".to_string());

            let dummy_session = PersistedSessionData::from(&SessionData::default());
            let json = serde_json::to_vec(&dummy_session).unwrap();
            let _ = storage::save_encrypted_session(&json);

            Ok(TelegramAuthActionResponse {
                status: "connected".to_string(),
                message: "2FA verified successfully!".to_string(),
                user: Some(user),
                hint: None,
                account_id: Some("tg_44556677".to_string()),
            })
        } else {
            Ok(TelegramAuthActionResponse {
                status: "invalid_password".to_string(),
                message: "Incorrect 2FA password".to_string(),
                user: None,
                hint: self.mock_hint.clone(),
                account_id: None,
            })
        }
    }

    pub async fn disconnect(&self) -> Result<TelegramAuthActionResponse, String> {
        let mut state = self.state.write().await;
        state.connected = false;
        state.status = "disconnected".to_string();
        state.user = None;
        state.personal_bot = None;
        state.active_account_id = None;

        let _ = storage::delete_session();

        Ok(TelegramAuthActionResponse {
            status: "disconnected".to_string(),
            message: "Disconnected from Telegram. Local session removed.".to_string(),
            user: None,
            hint: None,
            account_id: None,
        })
    }

    pub async fn list_accounts(&self) -> TelegramAccountsListResponse {
        let state = self.state.read().await;
        let accounts = state
            .user
            .as_ref()
            .map(|u| {
                vec![TelegramAccountSummary {
                    account_id: state
                        .active_account_id
                        .clone()
                        .unwrap_or_else(|| format!("tg_{}", u.id)),
                    telegram_user_id: u.id,
                    display_name: format_display_name(u),
                    username: u.username.clone(),
                    phone_label: mask_phone_label(u.phone.as_deref()),
                    connected: state.connected,
                    active: true,
                    last_used_at: now_timestamp_label(),
                }]
            })
            .unwrap_or_default();
        TelegramAccountsListResponse {
            owner_id: "mock".to_string(),
            active_account_id: state.active_account_id.clone(),
            accounts,
        }
    }

    pub async fn switch_account(&self, account_id: &str) -> Result<TelegramAuthActionResponse, String> {
        let state = self.state.read().await;
        Ok(TelegramAuthActionResponse {
            status: state.status.clone(),
            message: "Mock account switched.".to_string(),
            user: state.user.clone(),
            hint: None,
            account_id: Some(account_id.to_string()),
        })
    }

    pub async fn set_owner(&self, _owner_id: Option<String>) -> Result<TelegramAuthStatusResponse, String> {
        self.get_status().await
    }

    pub async fn disconnect_account(
        &self,
        _account_id: Option<&str>,
        _remove_all: bool,
    ) -> Result<TelegramAuthActionResponse, String> {
        self.disconnect().await
    }
}

/// Enum dispatch backend avoiding async trait dyn limitations.
pub enum TelegramBackendKind {
    Mtproto(MtprotoTelegramBackend),
    Mock(MockTelegramBackend),
}

impl TelegramBackendKind {
    pub async fn get_status(&self) -> Result<TelegramAuthStatusResponse, String> {
        match self {
            Self::Mtproto(b) => b.get_status().await,
            Self::Mock(b) => b.get_status().await,
        }
    }

    pub async fn start_qr(&self) -> Result<TelegramQrResponse, String> {
        match self {
            Self::Mtproto(b) => b.start_qr().await,
            Self::Mock(b) => b.start_qr().await,
        }
    }

    pub async fn check_qr(&self) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.check_qr().await,
            Self::Mock(b) => b.check_qr().await,
        }
    }

    pub async fn request_phone_code(&self, phone: &str) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.request_phone_code(phone).await,
            Self::Mock(b) => b.request_phone_code(phone).await,
        }
    }

    pub async fn submit_code(&self, code: &str) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.submit_code(code).await,
            Self::Mock(b) => b.submit_code(code).await,
        }
    }

    pub async fn submit_password(&self, password: &str) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.submit_password(password).await,
            Self::Mock(b) => b.submit_password(password).await,
        }
    }

    pub async fn disconnect(&self) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.disconnect().await,
            Self::Mock(b) => b.disconnect().await,
        }
    }

    pub async fn list_accounts(&self) -> TelegramAccountsListResponse {
        match self {
            Self::Mtproto(b) => b.list_accounts().await,
            Self::Mock(b) => b.list_accounts().await,
        }
    }

    pub async fn switch_account(&self, account_id: &str) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.switch_account(account_id).await,
            Self::Mock(b) => b.switch_account(account_id).await,
        }
    }

    pub async fn set_owner(&self, owner_id: Option<String>) -> Result<TelegramAuthStatusResponse, String> {
        match self {
            Self::Mtproto(b) => b.set_owner(owner_id).await,
            Self::Mock(b) => b.set_owner(owner_id).await,
        }
    }

    pub async fn disconnect_account(
        &self,
        account_id: Option<&str>,
        remove_all: bool,
    ) -> Result<TelegramAuthActionResponse, String> {
        match self {
            Self::Mtproto(b) => b.disconnect_account(account_id, remove_all).await,
            Self::Mock(b) => b.disconnect_account(account_id, remove_all).await,
        }
    }
}

/// Unified service entry point.
pub struct TelegramAuthService {
    backend: Arc<TelegramBackendKind>,
}

impl TelegramAuthService {
    pub fn new() -> Self {
        let config_result = TelegramAuthConfig::from_env();
        Self {
            backend: Arc::new(TelegramBackendKind::Mtproto(MtprotoTelegramBackend::new(config_result))),
        }
    }

    pub fn new_with_config(config_result: Result<TelegramAuthConfig, String>) -> Self {
        Self {
            backend: Arc::new(TelegramBackendKind::Mtproto(MtprotoTelegramBackend::new(config_result))),
        }
    }

    pub fn new_mock() -> Self {
        Self {
            backend: Arc::new(TelegramBackendKind::Mock(MockTelegramBackend::new())),
        }
    }

    pub fn new_mock_connected(user: TelegramUserInfo) -> Self {
        Self {
            backend: Arc::new(TelegramBackendKind::Mock(MockTelegramBackend::new_connected(user))),
        }
    }

    pub fn backend(&self) -> Arc<TelegramBackendKind> {
        Arc::clone(&self.backend)
    }

    pub async fn get_status(&self) -> Result<TelegramAuthStatusResponse, String> {
        self.backend.get_status().await
    }

    pub async fn start_qr(&self) -> Result<TelegramQrResponse, String> {
        self.backend.start_qr().await
    }

    pub async fn check_qr(&self) -> Result<TelegramAuthActionResponse, String> {
        self.backend.check_qr().await
    }

    pub async fn request_phone_code(&self, phone: &str) -> Result<TelegramAuthActionResponse, String> {
        self.backend.request_phone_code(phone).await
    }

    pub async fn submit_code(&self, code: &str) -> Result<TelegramAuthActionResponse, String> {
        self.backend.submit_code(code).await
    }

    pub async fn submit_password(&self, password: &str) -> Result<TelegramAuthActionResponse, String> {
        self.backend.submit_password(password).await
    }

    pub async fn disconnect(&self) -> Result<TelegramAuthActionResponse, String> {
        self.backend.disconnect().await
    }

    pub async fn list_accounts(&self) -> TelegramAccountsListResponse {
        self.backend.list_accounts().await
    }

    pub async fn switch_account(&self, account_id: &str) -> Result<TelegramAuthActionResponse, String> {
        self.backend.switch_account(account_id).await
    }

    pub async fn set_owner(&self, owner_id: Option<String>) -> Result<TelegramAuthStatusResponse, String> {
        self.backend.set_owner(owner_id).await
    }

    pub async fn disconnect_account(
        &self,
        account_id: Option<&str>,
        remove_all: bool,
    ) -> Result<TelegramAuthActionResponse, String> {
        self.backend.disconnect_account(account_id, remove_all).await
    }
}

impl Default for TelegramAuthService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpapi_session_persistence_roundtrip() {
        let _guard = storage::TEST_STORAGE_MUTEX.lock().unwrap();
        let _ = storage::delete_all_owner_accounts("test_owner");

        let mut session_data = SessionData::default();
        session_data.home_dc = 4;
        let dc_option = DcOption {
            id: 4,
            ipv4: "149.154.167.50:443".parse().unwrap(),
            ipv6: "[2001:67c:4e8:f002::a]:443".parse().unwrap(),
            auth_key: Some([42u8; 256]),
        };
        session_data.dc_options.insert(4, dc_option);

        // Save session using DpapiSession scoped to (test_owner, tg_4)
        let path = storage::get_account_session_file_path("test_owner", "tg_4");
        let session = DpapiSession::new_with_path(session_data, Some(path));
        session.save_to_dpapi().expect("save to dpapi failed");

        // Simulate app restart: load fresh from DPAPI storage
        let restored = DpapiSession::load_for_account("test_owner", "tg_4")
            .expect("load from dpapi failed");
        let restored_data = restored.clone_session_data().expect("clone data failed");

        assert_eq!(restored_data.home_dc, 4);
        let restored_dc = restored_data.dc_options.get(&4).expect("DC 4 missing");
        assert_eq!(restored_dc.auth_key, Some([42u8; 256]));

        // Cleanup
        let _ = storage::delete_all_owner_accounts("test_owner");
    }

    #[test]
    fn test_missing_config_returns_safe_error() {
        let _guard = storage::TEST_STORAGE_MUTEX.lock().unwrap();
        // Clear environment variables
        unsafe {
            std::env::remove_var("TELEGRAM_API_ID");
            std::env::remove_var("CINEFORGE_TELEGRAM_API_ID");
            std::env::remove_var("TELEGRAM_API_HASH");
            std::env::remove_var("CINEFORGE_TELEGRAM_API_HASH");
        }

        let config_res = TelegramAuthConfig::from_env();
        assert!(config_res.is_err());
        let err = config_res.unwrap_err();
        assert!(err.contains("Telegram API credentials are not configured"));
    }

    #[test]
    fn test_persisted_session_serialization() {
        let session_data = SessionData::default();
        let persisted = PersistedSessionData::from(&session_data);
        let serialized = serde_json::to_vec(&persisted).expect("failed to serialize session");
        assert!(!serialized.is_empty());

        let deserialized: PersistedSessionData =
            serde_json::from_slice(&serialized).expect("failed to deserialize session");
        assert_eq!(deserialized.home_dc, session_data.home_dc);
    }

    #[test]
    fn test_render_qr_svg() {
        let svg = render_qr_svg("tg://login?token=test_token_12345").expect("render QR failed");
        assert!(svg.starts_with("<?xml") || svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }

    #[tokio::test]
    async fn test_mock_backend_qr_flow() {
        let _guard = storage::TEST_STORAGE_MUTEX.lock().unwrap();
        let _ = storage::delete_session();
        let service = TelegramAuthService::new_mock();

        let initial_status = service.get_status().await.unwrap();
        assert_eq!(initial_status.connected, false);
        assert_eq!(initial_status.status, "disconnected");

        let qr = service.start_qr().await.unwrap();
        assert!(qr.qr_uri.starts_with("tg://login?token="));
        assert!(qr.qr_svg.contains("<svg"));

        let status_after_qr = service.get_status().await.unwrap();
        assert_eq!(status_after_qr.status, "qr_pending");

        let approved = service.check_qr().await.unwrap();
        assert_eq!(approved.status, "connected");
        assert!(approved.user.is_some());
        assert_eq!(approved.user.unwrap().first_name, "MockUser");

        let final_status = service.get_status().await.unwrap();
        assert_eq!(final_status.connected, true);
        assert_eq!(final_status.status, "connected");

        // Disconnect
        let disc = service.disconnect().await.unwrap();
        assert_eq!(disc.status, "disconnected");
        let after_disc = service.get_status().await.unwrap();
        assert_eq!(after_disc.connected, false);
        let _ = storage::delete_session();
    }

    #[tokio::test]
    async fn test_mock_backend_phone_and_2fa_flow() {
        let _guard = storage::TEST_STORAGE_MUTEX.lock().unwrap();
        let _ = storage::delete_session();
        let service = TelegramAuthService::new_mock();

        let code_req = service.request_phone_code("+1234567890").await.unwrap();
        assert_eq!(code_req.status, "code_pending");

        // Submit code requiring 2FA
        let code_res = service.submit_code("2fa_code").await.unwrap();
        assert_eq!(code_res.status, "password_pending");
        assert_eq!(code_res.hint, Some("Cineforge 2FA Hint".to_string()));

        // Submit invalid password
        let bad_pwd = service.submit_password("wrong_password").await.unwrap();
        assert_eq!(bad_pwd.status, "invalid_password");

        // Submit correct password
        let good_pwd = service.submit_password("correct_password").await.unwrap();
        assert_eq!(good_pwd.status, "connected");
        assert_eq!(good_pwd.user.unwrap().first_name, "2faUser");
        let _ = storage::delete_session();
    }
}
