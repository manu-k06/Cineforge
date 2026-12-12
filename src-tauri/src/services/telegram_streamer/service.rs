//! In-process `TelegramStreamerService` owning the Rust MTProto streamer client,
//! lifecycle state machine, single-flight startup, encrypted session restore/persistence,
//! account isolation, and active stream cancellation.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use grammers_client::sender::UpdatesConfiguration;
use grammers_client::session::storages::MemorySession;
use grammers_client::session::types::{ChannelState, DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_client::session::{Session, SessionData};
use grammers_client::update::Update;
use grammers_client::{Client, SenderPool};
use tokio::sync::{mpsc, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;

use super::cache::{block_cache_max_bytes, BlockCache, DocumentCache};
use super::download::{
    stream_range_with_cache, BoxFuture, CancelToken, ChunkFetcher, DownloadConfig,
    GrammersChunkFetcher,
};
use super::error::StreamError;
use super::extract_forwarded_document_meta;
use super::location::{validate_forwarded_document_meta, ForwardedDocumentMeta};
use super::range::{open_ended_read_ahead_bytes, parse_bounded_media_range, ByteRange};
use super::token::StreamTokenSigner;
use crate::services::bot_provisioning::BotProvisioningService;
use crate::services::storage::{
    bot_token_fingerprint, delete_encrypted_rust_streamer_session,
    load_encrypted_rust_streamer_session, save_encrypted_rust_streamer_session,
};
use crate::services::telegram_auth::{PersistedSessionData, TelegramAuthService};

/// Explicit lifecycle states for `TelegramStreamerService`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamerLifecycleState {
    Stopped,
    Starting,
    Ready,
    Failed(String),
    Stopping,
}

/// Account credentials needed to connect the personal streamer bot client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamerAccountSession {
    pub account_scope: String,
    pub bot_token: Option<String>,
    pub api_id: i32,
    pub api_hash: String,
}

/// `MemorySession`-backed `Session` that keeps a serializable `SessionData` snapshot
/// so valid bot sessions can be restored into `MemorySession` and persisted encrypted.
pub struct RestorableMemorySession {
    inner: MemorySession,
    snapshot: std::sync::Mutex<SessionData>,
}

impl RestorableMemorySession {
    pub fn from_session_data(data: SessionData) -> Self {
        let snapshot = SessionData {
            home_dc: data.home_dc,
            dc_options: data.dc_options.clone(),
            peer_infos: data.peer_infos.clone(),
            updates_state: data.updates_state.clone(),
        };
        Self {
            inner: MemorySession::from(data),
            snapshot: std::sync::Mutex::new(snapshot),
        }
    }

    pub fn snapshot_bytes(&self) -> Result<Vec<u8>, StreamError> {
        let guard = self.snapshot.lock().map_err(|_| {
            StreamError::TransientNetwork("session snapshot lock poisoned".to_string())
        })?;
        let persisted = PersistedSessionData::from(&*guard);
        serde_json::to_vec(&persisted)
            .map_err(|e| StreamError::TransientNetwork(format!("session encode failed: {e}")))
    }
}

impl Session for RestorableMemorySession {
    type Error = <MemorySession as Session>::Error;

    fn home_dc_id(&self) -> Result<i32, Self::Error> {
        self.inner.home_dc_id()
    }

    fn set_home_dc_id(&self, dc_id: i32) -> grammers_client::session::BoxFuture<'_, Result<(), Self::Error>> {
        if let Ok(mut guard) = self.snapshot.lock() {
            guard.home_dc = dc_id;
        }
        self.inner.set_home_dc_id(dc_id)
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, Self::Error> {
        self.inner.dc_option(dc_id)
    }

    fn set_dc_option(
        &self,
        dc_option: &DcOption,
    ) -> grammers_client::session::BoxFuture<'_, Result<(), Self::Error>> {
        if let Ok(mut guard) = self.snapshot.lock() {
            guard.dc_options.insert(dc_option.id, dc_option.clone());
        }
        self.inner.set_dc_option(dc_option)
    }

    fn peer(&self, peer: PeerId) -> grammers_client::session::BoxFuture<'_, Result<Option<PeerInfo>, Self::Error>> {
        self.inner.peer(peer)
    }

    fn cache_peer(&self, peer: PeerInfo) -> grammers_client::session::BoxFuture<'_, Result<(), Self::Error>> {
        if let Ok(mut guard) = self.snapshot.lock() {
            guard
                .peer_infos
                .entry(peer.id())
                .or_insert_with(|| peer.clone())
                .extend_info(&peer);
        }
        self.inner.cache_peer(peer)
    }

    fn updates_state(&self) -> grammers_client::session::BoxFuture<'_, Result<UpdatesState, Self::Error>> {
        self.inner.updates_state()
    }

    fn set_update_state(
        &self,
        update: UpdateState,
    ) -> grammers_client::session::BoxFuture<'_, Result<(), Self::Error>> {
        if let Ok(mut guard) = self.snapshot.lock() {
            match &update {
                UpdateState::All(all) => guard.updates_state = all.clone(),
                UpdateState::Primary { pts, date, seq } => {
                    guard.updates_state.pts = *pts;
                    guard.updates_state.date = *date;
                    guard.updates_state.seq = *seq;
                }
                UpdateState::Secondary { qts } => guard.updates_state.qts = *qts,
                UpdateState::Channel { id, pts } => {
                    if let Some(ch) = guard.updates_state.channels.iter_mut().find(|c| c.id == *id) {
                        ch.pts = *pts;
                    } else {
                        guard
                            .updates_state
                            .channels
                            .push(ChannelState { id: *id, pts: *pts });
                    }
                }
            }
        }
        self.inner.set_update_state(update)
    }
}

/// Encrypted session persistence abstraction so unit tests can verify restore/create/replace
/// without touching real DPAPI files on disk.
pub trait StreamerSessionStore: Send + Sync {
    fn load(&self, token_fp: u64) -> Result<Option<SessionData>, StreamError>;
    fn save(&self, token_fp: u64, bytes: &[u8]) -> Result<(), StreamError>;
    fn delete(&self) -> Result<(), StreamError>;
}

/// Production encrypted session store backed by Windows DPAPI (`rust_streamer_session.enc`).
pub struct EncryptedDiskSessionStore;

impl StreamerSessionStore for EncryptedDiskSessionStore {
    fn load(&self, token_fp: u64) -> Result<Option<SessionData>, StreamError> {
        let Some(plaintext) = load_encrypted_rust_streamer_session(token_fp)
            .map_err(|e| StreamError::TransientNetwork(format!("session decrypt failed: {e}")))?
        else {
            return Ok(None);
        };

        match serde_json::from_slice::<PersistedSessionData>(&plaintext) {
            Ok(persisted) => Ok(Some(SessionData::from(persisted))),
            Err(_) => {
                // Corrupt or incompatible payload: delete and fall back to fresh bot sign-in.
                let _ = delete_encrypted_rust_streamer_session();
                Ok(None)
            }
        }
    }

    fn save(&self, token_fp: u64, bytes: &[u8]) -> Result<(), StreamError> {
        save_encrypted_rust_streamer_session(token_fp, bytes)
            .map_err(|e| StreamError::TransientNetwork(format!("session encrypt failed: {e}")))
    }

    fn delete(&self) -> Result<(), StreamError> {
        delete_encrypted_rust_streamer_session()
            .map_err(|e| StreamError::TransientNetwork(format!("session delete failed: {e}")))
    }
}

/// Bounded in-memory inbox of documents received by the streamer-bot's own MTProto session.
/// Ensures `file_reference` and `forwarded_message_id` come from the same bot session that
/// performs `upload.getFile`.
pub struct BotInbox {
    max_entries: usize,
    by_document_id: std::sync::Mutex<HashMap<i64, (std::time::Instant, ForwardedDocumentMeta)>>,
    notify: Notify,
}

impl Default for BotInbox {
    fn default() -> Self {
        Self::new(128)
    }
}

impl BotInbox {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            by_document_id: std::sync::Mutex::new(HashMap::new()),
            notify: Notify::new(),
        }
    }

    pub fn record_meta(&self, meta: ForwardedDocumentMeta) -> Result<(), StreamError> {
        validate_forwarded_document_meta(&meta)?;
        let mut guard = self.by_document_id.lock().map_err(|_| {
            StreamError::TransientNetwork("bot inbox lock poisoned".to_string())
        })?;
        if guard.len() >= self.max_entries {
            if let Some(oldest_doc_id) = guard
                .iter()
                .min_by_key(|(_, (ts, _))| *ts)
                .map(|(doc_id, _)| *doc_id)
            {
                guard.remove(&oldest_doc_id);
            }
        }
        guard.insert(meta.document_id, (std::time::Instant::now(), meta));
        drop(guard);
        self.notify.notify_waiters();
        Ok(())
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.by_document_id.lock() {
            guard.clear();
        }
    }

    pub async fn wait_for_document(
        &self,
        document_id: i64,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<ForwardedDocumentMeta, StreamError> {
        if document_id == 0 {
            return Err(StreamError::InvalidDocumentMetadata(
                "document_id must be non-zero".to_string(),
            ));
        }

        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                return Err(StreamError::Cancelled);
            }

            // Register notification future BEFORE checking the map to avoid missed wakeups.
            let notified = self.notify.notified();
            if let Ok(guard) = self.by_document_id.lock() {
                if let Some((_, meta)) = guard.get(&document_id) {
                    let cloned = meta.clone();
                    validate_forwarded_document_meta(&cloned)?;
                    return Ok(cloned);
                }
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(StreamError::MissingFileReference);
            }

            tokio::select! {
                _ = cancel.cancelled() => return Err(StreamError::Cancelled),
                _ = tokio::time::sleep_until(deadline) => {
                    return Err(StreamError::MissingFileReference);
                }
                _ = notified => {}
            }
        }
    }
}

/// Owns the live `ChunkFetcher` (wrapping `grammers_client::Client`), its `BotInbox`,
/// and its `SenderPool` runner + update listener tasks.
pub struct OwnedStreamerClient {
    pub account_scope: String,
    pub fetcher: Arc<dyn ChunkFetcher>,
    pub bot_inbox: Arc<BotInbox>,
    disconnect_cb: Option<Box<dyn FnOnce() + Send + Sync>>,
    runner_handle: Option<JoinHandle<()>>,
    updates_handle: Option<JoinHandle<()>>,
}

impl OwnedStreamerClient {
    pub fn from_fetcher(account_scope: impl Into<String>, fetcher: Arc<dyn ChunkFetcher>) -> Self {
        Self {
            account_scope: account_scope.into(),
            fetcher,
            bot_inbox: Arc::new(BotInbox::default()),
            disconnect_cb: None,
            runner_handle: None,
            updates_handle: None,
        }
    }

    pub fn from_fetcher_with_inbox(
        account_scope: impl Into<String>,
        fetcher: Arc<dyn ChunkFetcher>,
        bot_inbox: Arc<BotInbox>,
    ) -> Self {
        Self {
            account_scope: account_scope.into(),
            fetcher,
            bot_inbox,
            disconnect_cb: None,
            runner_handle: None,
            updates_handle: None,
        }
    }

    pub fn with_lifecycle(
        account_scope: impl Into<String>,
        fetcher: Arc<dyn ChunkFetcher>,
        bot_inbox: Arc<BotInbox>,
        disconnect_cb: Box<dyn FnOnce() + Send + Sync>,
        runner_handle: JoinHandle<()>,
        updates_handle: JoinHandle<()>,
    ) -> Self {
        Self {
            account_scope: account_scope.into(),
            fetcher,
            bot_inbox,
            disconnect_cb: Some(disconnect_cb),
            runner_handle: Some(runner_handle),
            updates_handle: Some(updates_handle),
        }
    }

    pub fn shutdown(mut self) {
        self.bot_inbox.clear();
        if let Some(cb) = self.disconnect_cb.take() {
            cb();
        }
        if let Some(handle) = self.updates_handle.take() {
            handle.abort();
        }
        if let Some(handle) = self.runner_handle.take() {
            handle.abort();
        }
    }
}

/// Abstraction over Telegram auth/provisioning so unit tests can mock connection lifecycles.
pub trait StreamerBackend: Send + Sync {
    fn current_connected_account(&self) -> BoxFuture<'_, Option<StreamerAccountSession>>;

    fn connect_streamer_client(
        &self,
        session: StreamerAccountSession,
        cancel: CancelToken,
    ) -> BoxFuture<'_, Result<OwnedStreamerClient, StreamError>>;
}

/// Live backend backed by `TelegramAuthService`, `BotProvisioningService`, and `EncryptedDiskSessionStore`.
pub struct LiveStreamerBackend {
    auth: Arc<TelegramAuthService>,
    provisioning: Arc<BotProvisioningService>,
    session_store: Arc<dyn StreamerSessionStore>,
}

impl LiveStreamerBackend {
    pub fn new(
        auth: Arc<TelegramAuthService>,
        provisioning: Arc<BotProvisioningService>,
    ) -> Self {
        Self {
            auth,
            provisioning,
            session_store: Arc::new(EncryptedDiskSessionStore),
        }
    }

    async fn spawn_and_authorize(
        api_id: i32,
        session_data: SessionData,
        cancel: &CancelToken,
    ) -> Result<
        (
            Client,
            JoinHandle<()>,
            tokio::sync::mpsc::Receiver<grammers_client::session::updates::UpdatesLike>,
            Arc<RestorableMemorySession>,
        ),
        StreamError,
    > {
        let mem_session = Arc::new(RestorableMemorySession::from_session_data(session_data));
        let pool = SenderPool::new(Arc::clone(&mem_session), api_id);
        let handle = pool.handle;
        let runner = pool.runner;
        let updates_rx = pool.updates;
        let runner_handle = tokio::spawn(async move {
            runner.run().await;
        });
        let client = Client::new(handle);

        if cancel.is_cancelled() {
            client.disconnect();
            runner_handle.abort();
            return Err(StreamError::Cancelled);
        }

        Ok((client, runner_handle, updates_rx, mem_session))
    }

    fn spawn_bot_update_listener(
        client: Client,
        updates_rx: tokio::sync::mpsc::Receiver<grammers_client::session::updates::UpdatesLike>,
        bot_inbox: Arc<BotInbox>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut stream = match client
                .stream_updates(updates_rx, UpdatesConfiguration { catch_up: false })
                .await
            {
                Ok(s) => s,
                Err(err) => {
                    log::warn!("[rust-streamer] Bot update listener failed to start: {err}");
                    return;
                }
            };

            loop {
                match stream.next().await {
                    Ok(Update::NewMessage(msg)) => {
                        if let Ok(meta) = extract_forwarded_document_meta(&msg) {
                            let bot_msg_id = meta.forwarded_message_id;
                            let dc_id = meta.dc_id;
                            let size = meta.total_size;
                            if bot_inbox.record_meta(meta).is_ok() {
                                log::info!(
                                    "[rust-streamer] Bot session resolved forwarded document (bot_msg_id={}, dc_id={}, size={}, file_reference_present=true)",
                                    bot_msg_id,
                                    dc_id,
                                    size
                                );
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        log::warn!("[rust-streamer] Bot update stream ended: {err}");
                        break;
                    }
                }
            }
        })
    }
}

impl StreamerBackend for LiveStreamerBackend {
    fn current_connected_account(&self) -> BoxFuture<'_, Option<StreamerAccountSession>> {
        Box::pin(async move {
            let status = self.auth.get_status().await.ok()?;
            if !status.connected {
                return None;
            }
            let user_info = status.user?;
            let (owner, scope_acct) = crate::services::storage::get_active_storage_scope();
            let account_id = status
                .active_account_id
                .or(scope_acct)
                .unwrap_or_else(|| format!("tg_{}", user_info.id));
            let account_scope = format!("{owner}:{account_id}");

            let (api_id, api_hash) = crate::config::resolve_telegram_credentials().ok()?;

            let client = match self.auth.backend().as_ref() {
                crate::services::telegram_auth::TelegramBackendKind::Mtproto(m) => {
                    m.get_client().await.ok()
                }
                crate::services::telegram_auth::TelegramBackendKind::Mock(_) => None,
            };
            let _ = self
                .provisioning
                .ensure_bot_provisioned(&user_info, client.as_ref())
                .await
                .ok()?;
            let bot_token = self
                .provisioning
                .get_runtime_token()
                .await
                .filter(|t| !t.trim().is_empty())?;

            Some(StreamerAccountSession {
                account_scope,
                bot_token: Some(bot_token),
                api_id,
                api_hash,
            })
        })
    }

    fn connect_streamer_client(
        &self,
        session: StreamerAccountSession,
        cancel: CancelToken,
    ) -> BoxFuture<'_, Result<OwnedStreamerClient, StreamError>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(StreamError::Cancelled);
            }

            let token = session.bot_token.as_deref().ok_or_else(|| {
                StreamError::InvalidDocumentMetadata("missing streamer bot token".to_string())
            })?;
            let token_fp = bot_token_fingerprint(token);

            // 1. Attempt to restore an encrypted session for the active account/bot token.
            if let Ok(Some(restored_data)) = self.session_store.load(token_fp) {
                if let Ok((client, runner_handle, updates_rx, _mem_session)) =
                    Self::spawn_and_authorize(session.api_id, restored_data, &cancel).await
                {
                    let authorized = tokio::select! {
                        _ = cancel.cancelled() => {
                            client.disconnect();
                            runner_handle.abort();
                            return Err(StreamError::Cancelled);
                        }
                        res = client.is_authorized() => res.unwrap_or(false),
                    };

                    if authorized {
                        log::info!(
                            "[rust-streamer] Restored encrypted session for scope={}",
                            session.account_scope
                        );
                        let bot_inbox = Arc::new(BotInbox::default());
                        let updates_handle = Self::spawn_bot_update_listener(
                            client.clone(),
                            updates_rx,
                            Arc::clone(&bot_inbox),
                        );
                        let client_for_disconnect = client.clone();
                        return Ok(OwnedStreamerClient::with_lifecycle(
                            session.account_scope,
                            Arc::new(GrammersChunkFetcher::new(client)),
                            bot_inbox,
                            Box::new(move || client_for_disconnect.disconnect()),
                            runner_handle,
                            updates_handle,
                        ));
                    }

                    // Restored session was revoked/invalid: tear down and re-sign in.
                    client.disconnect();
                    runner_handle.abort();
                    let _ = self.session_store.delete();
                }
            }

            // 2. No valid session exists: sign in with bot token and persist encrypted session.
            let (client, runner_handle, updates_rx, mem_session) =
                Self::spawn_and_authorize(session.api_id, SessionData::default(), &cancel).await?;

            let sign_in_res = tokio::select! {
                _ = cancel.cancelled() => {
                    client.disconnect();
                    runner_handle.abort();
                    return Err(StreamError::Cancelled);
                }
                res = client.bot_sign_in(token, &session.api_hash) => res,
            };

            if let Err(err) = sign_in_res {
                client.disconnect();
                runner_handle.abort();
                return Err(super::error::classify_invocation_error(&err, 0));
            }

            let authorized = tokio::select! {
                _ = cancel.cancelled() => {
                    client.disconnect();
                    runner_handle.abort();
                    return Err(StreamError::Cancelled);
                }
                res = client.is_authorized() => res.unwrap_or(false),
            };

            if !authorized {
                client.disconnect();
                runner_handle.abort();
                return Err(StreamError::AuthKeyUnregistered { dc_id: 0 });
            }

            if let Ok(encoded) = mem_session.snapshot_bytes() {
                if let Err(err) = self.session_store.save(token_fp, &encoded) {
                    log::warn!("Failed to persist encrypted Rust streamer session: {err}");
                } else {
                    log::info!(
                        "[rust-streamer] Signed in bot and persisted encrypted session for scope={}",
                        session.account_scope
                    );
                }
            }

            let bot_inbox = Arc::new(BotInbox::default());
            let updates_handle = Self::spawn_bot_update_listener(
                client.clone(),
                updates_rx,
                Arc::clone(&bot_inbox),
            );
            let client_for_disconnect = client.clone();
            Ok(OwnedStreamerClient::with_lifecycle(
                session.account_scope,
                Arc::new(GrammersChunkFetcher::new(client)),
                bot_inbox,
                Box::new(move || client_for_disconnect.disconnect()),
                runner_handle,
                updates_handle,
            ))
        })
    }
}

/// Active stream handle returned by `TelegramStreamerService::open_stream`.
pub struct OpenedRustStream {
    pub stream_id: u64,
    pub meta: ForwardedDocumentMeta,
    pub range: ByteRange,
    pub is_partial: bool,
    pub receiver: mpsc::Receiver<Result<Vec<u8>, StreamError>>,
    pub cancel: CancelToken,
}

/// Upper bound for diagnostic per-stream probe counters. These are not required
/// for correctness, so the map is reset rather than growing for a whole session.
const MAX_PROBE_COUNTERS: usize = 4096;

/// In-process Rust Telegram media streamer service with explicit lifecycle & single-flight startup.
pub struct TelegramStreamerService {
    backend: Arc<dyn StreamerBackend>,
    state: Arc<RwLock<StreamerLifecycleState>>,
    owned_client: Arc<RwLock<Option<OwnedStreamerClient>>>,
    startup_mutex: Mutex<()>,
    dc_prep_mutex: Mutex<()>,
    prepared_dcs: RwLock<HashSet<i32>>,
    startup_cancel: Arc<RwLock<Option<CancelToken>>>,
    generation: AtomicU64,
    next_stream_id: AtomicU64,
    stop_transitions: AtomicU64,
    cache: Arc<std::sync::Mutex<DocumentCache>>,
    block_cache: Arc<BlockCache>,
    probe_counts: Arc<std::sync::Mutex<HashMap<i32, u64>>>,
    signer: Arc<RwLock<StreamTokenSigner>>,
    active_streams: Arc<std::sync::Mutex<HashMap<u64, CancelToken>>>,
    download_config: DownloadConfig,
}

impl std::fmt::Debug for TelegramStreamerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramStreamerService").finish()
    }
}

impl TelegramStreamerService {
    pub fn new(auth: Arc<TelegramAuthService>, provisioning: Arc<BotProvisioningService>) -> Self {
        Self::with_backend(Arc::new(LiveStreamerBackend::new(auth, provisioning)))
    }

    pub fn with_backend(backend: Arc<dyn StreamerBackend>) -> Self {
        Self {
            backend,
            state: Arc::new(RwLock::new(StreamerLifecycleState::Stopped)),
            owned_client: Arc::new(RwLock::new(None)),
            startup_mutex: Mutex::new(()),
            dc_prep_mutex: Mutex::new(()),
            prepared_dcs: RwLock::new(HashSet::new()),
            startup_cancel: Arc::new(RwLock::new(None)),
            generation: AtomicU64::new(0),
            next_stream_id: AtomicU64::new(1),
            stop_transitions: AtomicU64::new(0),
            cache: Arc::new(std::sync::Mutex::new(DocumentCache::new(
                256,
                Duration::from_secs(3600),
            ))),
            block_cache: Arc::new(BlockCache::new(block_cache_max_bytes())),
            probe_counts: Arc::new(std::sync::Mutex::new(HashMap::new())),
            signer: Arc::new(RwLock::new(StreamTokenSigner::new_random())),
            active_streams: Arc::new(std::sync::Mutex::new(HashMap::new())),
            download_config: DownloadConfig::default(),
        }
    }

    pub async fn state(&self) -> StreamerLifecycleState {
        self.state.read().await.clone()
    }

    pub async fn is_ready(&self) -> bool {
        *self.state.read().await == StreamerLifecycleState::Ready
            && self.owned_client.read().await.is_some()
    }

    pub async fn active_account_scope(&self) -> Option<String> {
        self.owned_client
            .read()
            .await
            .as_ref()
            .map(|c| c.account_scope.clone())
    }

    /// Number of actual shutdown transitions executed (used to verify idempotency in tests).
    pub fn stop_transition_count(&self) -> u64 {
        self.stop_transitions.load(Ordering::SeqCst)
    }

    /// Starts the Rust streamer only if Telegram is already connected; stays `Stopped` otherwise.
    pub async fn start_if_telegram_connected(&self) -> bool {
        if self.backend.current_connected_account().await.is_none() {
            return false;
        }
        self.ensure_ready().await.is_ok()
    }

    /// Non-blocking startup helper for app boot and connect hooks.
    /// Restores/connects the streamer session only — does not prewarm DCs 1-5 at startup.
    pub fn spawn_warmup(service: Arc<Self>) {
        tokio::spawn(async move {
            let _ = service.start_if_telegram_connected().await;
        });
    }

    /// Bounded readiness helper for playback startup:
    /// - Returns immediately if already `Ready` for the current connected account.
    /// - Otherwise retries `ensure_ready()` at `retry_interval` up to `timeout`.
    /// - Detects account switches during retry and restarts for the new account.
    /// - Never blocks indefinitely past `timeout`.
    pub async fn ensure_ready_with_retry(
        &self,
        timeout: Duration,
        retry_interval: Duration,
    ) -> Result<String, StreamError> {
        let wait_start = std::time::Instant::now();
        let deadline = wait_start + timeout;

        if self.is_ready().await {
            if let (Some(active), Some(current)) = (
                self.active_account_scope().await,
                self.backend.current_connected_account().await,
            ) {
                if active == current.account_scope {
                    return Ok(active);
                }
            }
        }

        log::info!(
            "[timing] Rust readiness wait started (timeout={}ms, interval={}ms)",
            timeout.as_millis(),
            retry_interval.as_millis()
        );

        let mut expected_scope: Option<String> = self
            .backend
            .current_connected_account()
            .await
            .map(|a| a.account_scope);

        loop {
            let current_acct = self.backend.current_connected_account().await;
            let Some(acct) = current_acct else {
                log::warn!(
                    "[timing] Rust readiness wait timed out after {}ms (Telegram disconnected)",
                    wait_start.elapsed().as_millis()
                );
                return Err(StreamError::Cancelled);
            };

            if let Some(ref prev_scope) = expected_scope {
                if prev_scope != &acct.account_scope {
                    log::info!(
                        "[rust-streamer] Account changed during readiness wait; restarting for new account"
                    );
                    self.reset_for_account_switch().await;
                    expected_scope = Some(acct.account_scope.clone());
                }
            } else {
                expected_scope = Some(acct.account_scope.clone());
            }

            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                log::warn!(
                    "[timing] Rust readiness wait timed out after {}ms",
                    wait_start.elapsed().as_millis()
                );
                return Err(StreamError::Timeout);
            }

            match tokio::time::timeout(remaining, self.ensure_ready()).await {
                Ok(Ok(scope)) => {
                    if scope == acct.account_scope {
                        log::info!(
                            "[timing] Rust streamer became ready after {}ms",
                            wait_start.elapsed().as_millis()
                        );
                        return Ok(scope);
                    }
                    self.reset_for_account_switch().await;
                }
                Ok(Err(err)) => {
                    let rem_after = deadline.saturating_duration_since(std::time::Instant::now());
                    if rem_after.is_zero() {
                        log::warn!(
                            "[timing] Rust readiness wait timed out after {}ms ({err})",
                            wait_start.elapsed().as_millis()
                        );
                        return Err(err);
                    }
                    tokio::time::sleep(retry_interval.min(rem_after)).await;
                }
                Err(_) => {
                    log::warn!(
                        "[timing] Rust readiness wait timed out after {}ms",
                        wait_start.elapsed().as_millis()
                    );
                    return Err(StreamError::Timeout);
                }
            }
        }
    }

    /// Single-flight startup: concurrent callers share one startup operation.
    pub async fn ensure_ready(&self) -> Result<String, StreamError> {
        let _startup_guard = self.startup_mutex.lock().await;

        let Some(account) = self.backend.current_connected_account().await else {
            self.stop_internal(false).await;
            return Err(StreamError::InvalidDocumentMetadata(
                "Telegram is not connected".to_string(),
            ));
        };

        if *self.state.read().await == StreamerLifecycleState::Ready {
            if let Some(existing) = self.owned_client.read().await.as_ref() {
                if existing.account_scope == account.account_scope {
                    return Ok(existing.account_scope.clone());
                }
            }
            self.stop_internal(true).await;
        }

        let start_gen = self.generation.load(Ordering::SeqCst);
        let cancel = CancelToken::new();
        *self.startup_cancel.write().await = Some(cancel.clone());
        *self.state.write().await = StreamerLifecycleState::Starting;
        log::info!(
            "[rust-streamer] Lifecycle: Stopped -> Starting (scope={})",
            account.account_scope
        );

        let connect_res = self
            .backend
            .connect_streamer_client(account.clone(), cancel.clone())
            .await;

        *self.startup_cancel.write().await = None;

        if self.generation.load(Ordering::SeqCst) != start_gen || cancel.is_cancelled() {
            if let Ok(client) = connect_res {
                client.shutdown();
            }
            *self.state.write().await = StreamerLifecycleState::Stopped;
            return Err(StreamError::Cancelled);
        }

        match connect_res {
            Ok(client) => {
                let scope = client.account_scope.clone();
                *self.owned_client.write().await = Some(client);
                *self.state.write().await = StreamerLifecycleState::Ready;
                log::info!("[rust-streamer] Lifecycle: Starting -> Ready (scope={scope})");
                Ok(scope)
            }
            Err(err) => {
                let msg = err.to_string();
                *self.state.write().await = StreamerLifecycleState::Failed(msg.clone());
                log::warn!("[rust-streamer] Lifecycle: Starting -> Failed ({msg})");
                Err(err)
            }
        }
    }

    /// Idempotent shutdown: cancels active streams and stops the client while preserving encrypted
    /// disk sessions.
    pub async fn stop(&self) {
        self.stop_internal(false).await;
    }

    /// Stops the client, cancels active streams, and clears all in-memory metadata & tokens.
    pub async fn stop_for_disconnect(&self) {
        self.stop_internal(true).await;
    }

    /// Stops the old account's streamer and clears old in-memory state before account switch.
    pub async fn reset_for_account_switch(&self) {
        self.stop_internal(true).await;
    }

    async fn stop_internal(&self, clear_metadata: bool) {
        let already_stopped = *self.state.read().await == StreamerLifecycleState::Stopped
            && self.owned_client.read().await.is_none()
            && self.startup_cancel.read().await.is_none()
            && self
                .active_streams
                .lock()
                .map(|m| m.is_empty())
                .unwrap_or(true);

        if already_stopped && !clear_metadata {
            return;
        }

        self.stop_transitions.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.state.write().await = StreamerLifecycleState::Stopping;

        if let Some(cancel) = self.startup_cancel.write().await.take() {
            cancel.cancel();
        }

        let cancelled_count = self.cancel_all_active_streams();

        if let Some(client) = self.owned_client.write().await.take() {
            client.shutdown();
        }
        self.prepared_dcs.write().await.clear();
        self.block_cache.clear();

        if clear_metadata {
            if let Ok(mut cache) = self.cache.lock() {
                cache.clear();
            }
            if let Ok(mut probes) = self.probe_counts.lock() {
                probes.clear();
            }
            *self.signer.write().await = StreamTokenSigner::new_random();
        }

        *self.state.write().await = StreamerLifecycleState::Stopped;
        log::info!(
            "[rust-streamer] Lifecycle: Stopping -> Stopped (clear_metadata={}, cancelled_streams={})",
            clear_metadata,
            cancelled_count
        );
    }

    fn cancel_all_active_streams(&self) -> usize {
        if let Ok(mut active) = self.active_streams.lock() {
            let count = active.len();
            for (_, token) in active.drain() {
                token.cancel();
            }
            return count;
        }
        0
    }

    /// Idempotently prepares the owned streamer-bot client for `dc_id` (exporting/importing
    /// authorization and warming the DC connection before VLC requests any ranges).
    pub async fn prepare_document_dc(&self, dc_id: i32) -> Result<(), StreamError> {
        if dc_id <= 0 {
            return Err(StreamError::InvalidDocumentMetadata(
                "dc_id must be positive".to_string(),
            ));
        }

        let _prep_guard = self.dc_prep_mutex.lock().await;
        if self.prepared_dcs.read().await.contains(&dc_id) {
            return Ok(());
        }

        if !self.is_ready().await {
            return Err(StreamError::Cancelled);
        }

        let fetcher = {
            let guard = self.owned_client.read().await;
            let Some(client) = guard.as_ref() else {
                return Err(StreamError::Cancelled);
            };
            Arc::clone(&client.fetcher)
        };

        let prep_start = std::time::Instant::now();
        log::info!("[timing] Rust document DC preparation started (dc_id={dc_id})");
        fetcher.copy_auth_to_dc(dc_id).await?;
        self.prepared_dcs.write().await.insert(dc_id);
        log::info!(
            "[timing] Rust document DC preparation completed (dc_id={dc_id}, elapsed={}ms)",
            prep_start.elapsed().as_millis()
        );
        Ok(())
    }

    /// Resolves and validates a forwarded document from the streamer-bot's own session (`BotInbox`)
    /// without registering it yet (allowing DC preparation before registration).
    pub async fn resolve_forwarded_document_for_bot(
        &self,
        expected_account_scope: &str,
        expected_document_id: i64,
        timeout: Duration,
    ) -> Result<ForwardedDocumentMeta, StreamError> {
        if !self.is_ready().await {
            return Err(StreamError::Cancelled);
        }

        let (active_scope, bot_inbox) = {
            let guard = self.owned_client.read().await;
            let Some(client) = guard.as_ref() else {
                return Err(StreamError::Cancelled);
            };
            (client.account_scope.clone(), Arc::clone(&client.bot_inbox))
        };

        if active_scope != expected_account_scope {
            return Err(StreamError::InvalidDocumentMetadata(
                "account scope mismatch while resolving forwarded document".to_string(),
            ));
        }

        let wait_cancel = CancelToken::new();
        let meta = bot_inbox
            .wait_for_document(expected_document_id, timeout, &wait_cancel)
            .await?;

        validate_forwarded_document_meta(&meta)?;
        log::info!(
            "[timing] Rust forward resolved with file_reference_present=true (bot_msg_id={}, dc_id={}, size={})",
            meta.forwarded_message_id,
            meta.dc_id,
            meta.total_size
        );
        Ok(meta)
    }

    /// Resolves a forwarded document from the streamer-bot's own session (`BotInbox`),
    /// prepares its Telegram DC, validates all required metadata, registers it, and returns `(meta, token)`.
    pub async fn resolve_and_register_forwarded_document(
        &self,
        expected_account_scope: &str,
        expected_document_id: i64,
        timeout: Duration,
    ) -> Result<(ForwardedDocumentMeta, String), StreamError> {
        let meta = self
            .resolve_forwarded_document_for_bot(
                expected_account_scope,
                expected_document_id,
                timeout,
            )
            .await?;
        self.prepare_document_dc(meta.dc_id).await?;
        let token = self
            .register_resolved_stream(expected_account_scope, meta.clone())
            .await?;
        Ok((meta, token))
    }

    /// Records and returns the 1-based probe/range request count for a registered stream.
    pub fn record_probe_request(&self, message_id: i32) -> u64 {
        if let Ok(mut probes) = self.probe_counts.lock() {
            if !probes.contains_key(&message_id) && probes.len() >= MAX_PROBE_COUNTERS {
                probes.clear();
            }
            let entry = probes.entry(message_id).or_insert(0);
            *entry += 1;
            return *entry;
        }
        1
    }

    /// Registers resolved document metadata for `expected_account_scope` and returns a signed stream token.
    /// Rejects incomplete metadata (including empty `file_reference`) before any token is created.
    pub async fn register_resolved_stream(
        &self,
        expected_account_scope: &str,
        meta: ForwardedDocumentMeta,
    ) -> Result<String, StreamError> {
        validate_forwarded_document_meta(&meta)?;

        if !self.is_ready().await {
            return Err(StreamError::Cancelled);
        }
        let Some(active_scope) = self.active_account_scope().await else {
            return Err(StreamError::Cancelled);
        };
        if active_scope != expected_account_scope {
            return Err(StreamError::InvalidDocumentMetadata(
                "account scope mismatch while registering stream".to_string(),
            ));
        }

        let token = self.signer.read().await.sign(
            &active_scope,
            meta.forwarded_message_id,
            meta.document_id,
            meta.total_size,
        );

        let bot_msg_id = meta.forwarded_message_id;
        let dc_id = meta.dc_id;
        let total_size = meta.total_size;
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(&active_scope, meta);
        }
        if let Ok(mut probes) = self.probe_counts.lock() {
            if probes.len() >= MAX_PROBE_COUNTERS && !probes.contains_key(&bot_msg_id) {
                probes.clear();
            }
            probes.insert(bot_msg_id, 0);
        }

        log::info!(
            "[timing] Rust stream metadata registered (bot_msg_id={}, dc_id={}, size={})",
            bot_msg_id,
            dc_id,
            total_size
        );

        Ok(token)
    }

    /// Validates the token, parses the HTTP Range header, and starts a cancellable chunk stream.
    pub async fn open_stream(
        &self,
        message_id: i32,
        token: &str,
        range_header: Option<&str>,
    ) -> Result<OpenedRustStream, StreamError> {
        if !self.is_ready().await {
            return Err(StreamError::Cancelled);
        }

        let (account_scope, fetcher) = {
            let guard = self.owned_client.read().await;
            let Some(client) = guard.as_ref() else {
                return Err(StreamError::Cancelled);
            };
            (client.account_scope.clone(), Arc::clone(&client.fetcher))
        };

        let meta = {
            let mut cache = self.cache.lock().map_err(|_| {
                StreamError::TransientNetwork("metadata cache lock poisoned".to_string())
            })?;
            cache.get(&account_scope, message_id).ok_or_else(|| {
                log::info!(
                    "[rust-streamer] reason=stream_expired msg_id={} (no cached metadata after session reset)",
                    message_id
                );
                StreamError::InvalidDocumentMetadata(format!(
                    "no cached metadata for forwarded message {message_id}"
                ))
            })?
        };

        let valid = self.signer.read().await.verify(
            &account_scope,
            meta.forwarded_message_id,
            meta.document_id,
            meta.total_size,
            token,
        );
        if !valid {
            log::info!(
                "[rust-streamer] reason=session_reset msg_id={} (expired or mismatched stream token)",
                message_id
            );
            return Err(StreamError::InvalidRange("invalid stream token".to_string()));
        }

        let range = parse_bounded_media_range(
            range_header,
            meta.total_size,
            open_ended_read_ahead_bytes(),
        )?;
        let is_partial = range_header.is_some();

        let stream_id = self.next_stream_id.fetch_add(1, Ordering::SeqCst);
        let cancel = CancelToken::new();
        if let Ok(mut active) = self.active_streams.lock() {
            active.insert(stream_id, cancel.clone());
        }

        let receiver = match stream_range_with_cache(
            fetcher,
            &meta,
            range,
            self.download_config.clone(),
            cancel.clone(),
            &account_scope,
            Some(Arc::clone(&self.block_cache)),
        ) {
            Ok(rx) => rx,
            Err(err) => {
                if let Ok(mut active) = self.active_streams.lock() {
                    active.remove(&stream_id);
                }
                return Err(err);
            }
        };

        Ok(OpenedRustStream {
            stream_id,
            meta,
            range,
            is_partial,
            receiver,
            cancel,
        })
    }

    pub fn unregister_stream(&self, stream_id: u64) {
        if let Ok(mut active) = self.active_streams.lock() {
            if let Some(token) = active.remove(&stream_id) {
                token.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::telegram_streamer::download::FetchOutcome;
    use grammers_client::tl;
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Notify;

    struct MockFetcher {
        data: Vec<u8>,
        block_until_cancelled: bool,
        started_notify: Option<Arc<Notify>>,
    }

    impl ChunkFetcher for MockFetcher {
        fn fetch_chunk<'a>(
            &'a self,
            _dc_id: i32,
            _location: &'a tl::enums::InputFileLocation,
            offset: i64,
            limit: i32,
        ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
            Box::pin(async move {
                if let Some(n) = &self.started_notify {
                    n.notify_one();
                }
                if self.block_until_cancelled {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                let start = offset as usize;
                let end = (start + limit as usize).min(self.data.len());
                Ok(FetchOutcome::Bytes(self.data[start..end].to_vec()))
            })
        }

        fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct MockSessionStore {
        stored: std::sync::Mutex<Option<(u64, Vec<u8>)>>,
    }

    impl MockSessionStore {
        fn empty() -> Self {
            Self {
                stored: std::sync::Mutex::new(None),
            }
        }

        fn with_raw(token_fp: u64, bytes: Vec<u8>) -> Self {
            Self {
                stored: std::sync::Mutex::new(Some((token_fp, bytes))),
            }
        }
    }

    impl StreamerSessionStore for MockSessionStore {
        fn load(&self, token_fp: u64) -> Result<Option<SessionData>, StreamError> {
            let mut guard = self.stored.lock().unwrap();
            let Some((fp, bytes)) = guard.as_ref() else {
                return Ok(None);
            };
            if *fp != token_fp {
                *guard = None;
                return Ok(None);
            }
            match serde_json::from_slice::<PersistedSessionData>(bytes) {
                Ok(p) => Ok(Some(SessionData::from(p))),
                Err(_) => {
                    *guard = None;
                    Ok(None)
                }
            }
        }

        fn save(&self, token_fp: u64, bytes: &[u8]) -> Result<(), StreamError> {
            *self.stored.lock().unwrap() = Some((token_fp, bytes.to_vec()));
            Ok(())
        }

        fn delete(&self) -> Result<(), StreamError> {
            *self.stored.lock().unwrap() = None;
            Ok(())
        }
    }

    struct MockBackend {
        account: std::sync::Mutex<Option<StreamerAccountSession>>,
        connect_calls: AtomicUsize,
        sign_in_calls: AtomicUsize,
        connect_delay_ms: u64,
        connect_started: Option<Arc<Notify>>,
        fetcher: Arc<dyn ChunkFetcher>,
        session_store: Option<Arc<MockSessionStore>>,
    }

    impl MockBackend {
        fn new(account: Option<StreamerAccountSession>, fetcher: Arc<dyn ChunkFetcher>) -> Self {
            Self {
                account: std::sync::Mutex::new(account),
                connect_calls: AtomicUsize::new(0),
                sign_in_calls: AtomicUsize::new(0),
                connect_delay_ms: 0,
                connect_started: None,
                fetcher,
                session_store: None,
            }
        }
    }

    impl StreamerBackend for MockBackend {
        fn current_connected_account(&self) -> BoxFuture<'_, Option<StreamerAccountSession>> {
            let acct = self.account.lock().unwrap().clone();
            Box::pin(async move { acct })
        }

        fn connect_streamer_client(
            &self,
            session: StreamerAccountSession,
            cancel: CancelToken,
        ) -> BoxFuture<'_, Result<OwnedStreamerClient, StreamError>> {
            self.connect_calls.fetch_add(1, Ordering::SeqCst);
            let delay = self.connect_delay_ms;
            let notify = self.connect_started.clone();
            let fetcher = Arc::clone(&self.fetcher);
            let store = self.session_store.clone();
            let did_sign_in = if let Some(ref s) = store {
                let fp = bot_token_fingerprint(session.bot_token.as_deref().unwrap_or(""));
                if let Ok(Some(restored)) = s.load(fp) {
                    let _mem = RestorableMemorySession::from_session_data(restored);
                    false
                } else {
                    self.sign_in_calls.fetch_add(1, Ordering::SeqCst);
                    let fresh = RestorableMemorySession::from_session_data(SessionData::default());
                    let bytes = fresh.snapshot_bytes().unwrap();
                    s.save(fp, &bytes).unwrap();
                    true
                }
            } else {
                false
            };
            let _ = did_sign_in;

            Box::pin(async move {
                if let Some(n) = notify {
                    n.notify_one();
                }
                if delay > 0 {
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(StreamError::Cancelled),
                        _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
                    }
                }
                Ok(OwnedStreamerClient::from_fetcher(session.account_scope, fetcher))
            })
        }
    }

    fn acct(scope: &str) -> StreamerAccountSession {
        StreamerAccountSession {
            account_scope: scope.to_string(),
            bot_token: Some("mock_bot_token".to_string()),
            api_id: 12345,
            api_hash: "mock_hash".to_string(),
        }
    }

    fn sample_meta(msg_id: i32, size: u64) -> ForwardedDocumentMeta {
        ForwardedDocumentMeta {
            forwarded_message_id: msg_id,
            document_id: 9001,
            access_hash: 9002,
            file_reference: vec![1, 2, 3],
            dc_id: 2,
            total_size: size,
            mime_type: "video/mp4".to_string(),
            filename: "sample.mp4".to_string(),
        }
    }

    #[tokio::test]
    async fn readiness_retry_handles_ready_transient_timeout_and_account_switch() {
        let fetcher = Arc::new(MockFetcher {
            data: vec![0u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });

        // 1. Already ready -> immediate return with zero extra connect calls.
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher.clone()));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend.clone()));
        svc.ensure_ready().await.unwrap();
        let start = std::time::Instant::now();
        let scope = svc
            .ensure_ready_with_retry(Duration::from_secs(2), Duration::from_millis(50))
            .await
            .unwrap();
        assert_eq!(scope, "owner:tg_1");
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(backend.connect_calls.load(Ordering::SeqCst), 1);

        // 2. Becomes ready during retry -> Rust is used.
        struct FlakyBackend {
            failures_left: AtomicUsize,
            account: std::sync::Mutex<Option<StreamerAccountSession>>,
            fetcher: Arc<dyn ChunkFetcher>,
        }
        impl StreamerBackend for FlakyBackend {
            fn current_connected_account(&self) -> BoxFuture<'_, Option<StreamerAccountSession>> {
                let a = self.account.lock().unwrap().clone();
                Box::pin(async move { a })
            }
            fn connect_streamer_client(
                &self,
                session: StreamerAccountSession,
                _cancel: CancelToken,
            ) -> BoxFuture<'_, Result<OwnedStreamerClient, StreamError>> {
                let fail = self
                    .failures_left
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_sub(1))
                    .is_ok();
                let f = Arc::clone(&self.fetcher);
                Box::pin(async move {
                    if fail {
                        Err(StreamError::TransientNetwork("starting".to_string()))
                    } else {
                        Ok(OwnedStreamerClient::from_fetcher(session.account_scope, f))
                    }
                })
            }
        }
        let flaky = Arc::new(FlakyBackend {
            failures_left: AtomicUsize::new(2),
            account: std::sync::Mutex::new(Some(acct("owner:tg_flaky"))),
            fetcher: fetcher.clone(),
        });
        let svc_flaky = Arc::new(TelegramStreamerService::with_backend(flaky));
        let scope_flaky = svc_flaky
            .ensure_ready_with_retry(Duration::from_secs(2), Duration::from_millis(10))
            .await
            .unwrap();
        assert_eq!(scope_flaky, "owner:tg_flaky");

        // 3. Remains unavailable -> bounded timeout returns Err without blocking indefinitely.
        let always_fail = Arc::new(FlakyBackend {
            failures_left: AtomicUsize::new(100),
            account: std::sync::Mutex::new(Some(acct("owner:tg_fail"))),
            fetcher: fetcher.clone(),
        });
        let svc_fail = Arc::new(TelegramStreamerService::with_backend(always_fail));
        let t0 = std::time::Instant::now();
        let res_fail = svc_fail
            .ensure_ready_with_retry(Duration::from_millis(80), Duration::from_millis(15))
            .await;
        assert!(res_fail.is_err());
        assert!(t0.elapsed() < Duration::from_millis(500));

        // 4. Account changes during retry -> restarts for new account.
        let switching = Arc::new(FlakyBackend {
            failures_left: AtomicUsize::new(1),
            account: std::sync::Mutex::new(Some(acct("owner:tg_a"))),
            fetcher,
        });
        let svc_switch = Arc::new(TelegramStreamerService::with_backend(switching.clone()));
        let sw_clone = Arc::clone(&switching);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            *sw_clone.account.lock().unwrap() = Some(acct("owner:tg_b"));
        });
        let switched_scope = svc_switch
            .ensure_ready_with_retry(Duration::from_secs(2), Duration::from_millis(15))
            .await
            .unwrap();
        assert_eq!(switched_scope, "owner:tg_b");
    }

    #[tokio::test]
    async fn session_restore_creates_reuses_and_replaces_invalid_sessions() {
        let fetcher = Arc::new(MockFetcher {
            data: vec![0u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });
        let store = Arc::new(MockSessionStore::empty());
        let mut backend_inner = MockBackend::new(Some(acct("owner:tg_1")), fetcher.clone());
        backend_inner.session_store = Some(Arc::clone(&store));
        let backend = Arc::new(backend_inner);
        let svc = TelegramStreamerService::with_backend(backend.clone());

        // 1. No session exists -> signs in once and persists encrypted session
        svc.ensure_ready().await.unwrap();
        assert_eq!(backend.sign_in_calls.load(Ordering::SeqCst), 1);
        assert!(store.stored.lock().unwrap().is_some());

        // 2. Restart / reconnect -> restores valid session without calling bot_sign_in again
        svc.stop().await;
        svc.ensure_ready().await.unwrap();
        assert_eq!(backend.sign_in_calls.load(Ordering::SeqCst), 1);

        // 3. Invalid/corrupt session -> replaced cleanly with new sign-in
        let fp = bot_token_fingerprint("mock_bot_token");
        let bad_store = Arc::new(MockSessionStore::with_raw(fp, b"not-valid-json".to_vec()));
        let mut backend2_inner = MockBackend::new(Some(acct("owner:tg_1")), fetcher);
        backend2_inner.session_store = Some(Arc::clone(&bad_store));
        let backend2 = Arc::new(backend2_inner);
        let svc2 = TelegramStreamerService::with_backend(backend2.clone());
        svc2.ensure_ready().await.unwrap();
        assert_eq!(backend2.sign_in_calls.load(Ordering::SeqCst), 1);
        assert!(bad_store
            .load(fp)
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn stays_stopped_when_telegram_disconnected() {
        let fetcher = Arc::new(MockFetcher {
            data: vec![0u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });
        let backend = Arc::new(MockBackend::new(None, fetcher));
        let svc = TelegramStreamerService::with_backend(backend.clone());

        assert!(!svc.start_if_telegram_connected().await);
        assert_eq!(svc.state().await, StreamerLifecycleState::Stopped);
        assert!(!svc.is_ready().await);
        assert_eq!(backend.connect_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn starts_when_connected_and_shares_single_flight_ensure_ready() {
        let fetcher = Arc::new(MockFetcher {
            data: vec![0u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });
        let mut backend_inner = MockBackend::new(Some(acct("owner:tg_1")), fetcher);
        backend_inner.connect_delay_ms = 25;
        let backend = Arc::new(backend_inner);
        let svc = Arc::new(TelegramStreamerService::with_backend(backend.clone()));

        let (r1, r2) = tokio::join!(svc.ensure_ready(), svc.ensure_ready());
        assert_eq!(r1.unwrap(), "owner:tg_1");
        assert_eq!(r2.unwrap(), "owner:tg_1");
        assert_eq!(backend.connect_calls.load(Ordering::SeqCst), 1);
        assert!(svc.is_ready().await);
    }

    #[tokio::test]
    async fn disconnect_during_startup_cancels_and_stays_stopped() {
        let notify = Arc::new(Notify::new());
        let fetcher = Arc::new(MockFetcher {
            data: vec![0u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });
        let mut backend_inner = MockBackend::new(Some(acct("owner:tg_1")), fetcher);
        backend_inner.connect_delay_ms = 500;
        backend_inner.connect_started = Some(Arc::clone(&notify));
        let backend = Arc::new(backend_inner);
        let svc = Arc::new(TelegramStreamerService::with_backend(backend));

        let svc_clone = Arc::clone(&svc);
        let start_handle = tokio::spawn(async move { svc_clone.ensure_ready().await });
        notify.notified().await;
        svc.stop_for_disconnect().await;

        let res = start_handle.await.unwrap();
        assert!(matches!(res, Err(StreamError::Cancelled)));
        assert_eq!(svc.state().await, StreamerLifecycleState::Stopped);
        assert!(!svc.is_ready().await);
    }

    #[tokio::test]
    async fn account_switch_during_playback_cancels_stream_and_invalidates_old_session() {
        let started = Arc::new(Notify::new());
        let fetcher = Arc::new(MockFetcher {
            data: vec![7u8; 64 * 1024],
            block_until_cancelled: true,
            started_notify: Some(Arc::clone(&started)),
        });
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend.clone()));

        let scope = svc.ensure_ready().await.unwrap();
        let token = svc
            .register_resolved_stream(&scope, sample_meta(10, 64 * 1024))
            .await
            .unwrap();

        assert!(svc
            .register_resolved_stream("owner:tg_2", sample_meta(11, 64 * 1024))
            .await
            .is_err());

        let mut opened = svc.open_stream(10, &token, Some("bytes=0-1023")).await.unwrap();
        started.notified().await;

        *backend.account.lock().unwrap() = Some(acct("owner:tg_2"));
        svc.reset_for_account_switch().await;

        let next = tokio::time::timeout(Duration::from_secs(1), opened.receiver.recv())
            .await
            .unwrap();
        assert!(matches!(next, Some(Err(StreamError::Cancelled)) | None));

        let new_scope = svc.ensure_ready().await.unwrap();
        assert_eq!(new_scope, "owner:tg_2");
        assert!(svc.open_stream(10, &token, None).await.is_err());
    }

    #[tokio::test]
    async fn app_shutdown_cancels_active_stream_and_is_idempotent() {
        let started = Arc::new(Notify::new());
        let fetcher = Arc::new(MockFetcher {
            data: vec![9u8; 64 * 1024],
            block_until_cancelled: true,
            started_notify: Some(Arc::clone(&started)),
        });
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend));

        let scope = svc.ensure_ready().await.unwrap();
        let token = svc
            .register_resolved_stream(&scope, sample_meta(55, 64 * 1024))
            .await
            .unwrap();
        let mut opened = svc.open_stream(55, &token, None).await.unwrap();
        started.notified().await;

        svc.stop().await;
        assert_eq!(svc.state().await, StreamerLifecycleState::Stopped);
        assert_eq!(svc.stop_transition_count(), 1);

        // Second defensive stop() is an idempotent no-op.
        svc.stop().await;
        assert_eq!(svc.stop_transition_count(), 1);

        let next = tokio::time::timeout(Duration::from_secs(1), opened.receiver.recv())
            .await
            .unwrap();
        assert!(matches!(next, Some(Err(StreamError::Cancelled)) | None));
    }

    #[tokio::test]
    async fn bot_session_resolves_valid_file_reference_and_rejects_empty_file_reference() {
        let fetcher = Arc::new(MockFetcher {
            data: vec![5u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend));
        let scope = svc.ensure_ready().await.unwrap();

        // 1. Empty file_reference must be rejected before any token is created.
        let mut empty_ref_meta = sample_meta(201, 64 * 1024);
        empty_ref_meta.file_reference.clear();
        assert_eq!(
            svc.register_resolved_stream(&scope, empty_ref_meta).await,
            Err(StreamError::MissingFileReference)
        );

        // 2. Valid metadata arriving in the bot's own BotInbox resolves and registers cleanly.
        let inbox = {
            let guard = svc.owned_client.read().await;
            Arc::clone(&guard.as_ref().unwrap().bot_inbox)
        };
        assert_eq!(
            inbox.record_meta(ForwardedDocumentMeta {
                forwarded_message_id: 301,
                document_id: 9001,
                access_hash: 9002,
                file_reference: vec![],
                dc_id: 2,
                total_size: 64 * 1024,
                mime_type: "video/mp4".to_string(),
                filename: "bad.mp4".to_string(),
            }),
            Err(StreamError::MissingFileReference)
        );

        inbox.record_meta(sample_meta(302, 64 * 1024)).unwrap();
        let (resolved_meta, token) = svc
            .resolve_and_register_forwarded_document(&scope, 9001, Duration::from_millis(200))
            .await
            .unwrap();
        assert_eq!(resolved_meta.forwarded_message_id, 302);
        assert!(!resolved_meta.file_reference.is_empty());

        let opened = svc.open_stream(302, &token, Some("bytes=0-15")).await.unwrap();
        assert_eq!(opened.meta.forwarded_message_id, 302);
        svc.unregister_stream(opened.stream_id);
    }

    #[tokio::test]
    async fn bot_resolution_times_out_cleanly_when_document_never_arrives() {
        let fetcher = Arc::new(MockFetcher {
            data: vec![5u8; 64 * 1024],
            block_until_cancelled: false,
            started_notify: None,
        });
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend));
        let scope = svc.ensure_ready().await.unwrap();

        let res = svc
            .resolve_and_register_forwarded_document(&scope, 424242, Duration::from_millis(20))
            .await;
        assert_eq!(res, Err(StreamError::MissingFileReference));
    }

    #[tokio::test]
    async fn prepare_document_dc_is_idempotent_rejects_invalid_and_clears_on_stop() {
        struct CountingDcFetcher {
            dc_calls: AtomicUsize,
            fail_dc: bool,
        }
        impl ChunkFetcher for CountingDcFetcher {
            fn fetch_chunk<'a>(
                &'a self,
                _dc_id: i32,
                _location: &'a tl::enums::InputFileLocation,
                _offset: i64,
                _limit: i32,
            ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
                Box::pin(async { Ok(FetchOutcome::Bytes(vec![1u8; 16])) })
            }
            fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
                self.dc_calls.fetch_add(1, Ordering::SeqCst);
                let fail = self.fail_dc;
                Box::pin(async move {
                    if fail {
                        Err(StreamError::TransientNetwork("dc auth failed".to_string()))
                    } else {
                        Ok(())
                    }
                })
            }
        }

        let fetcher = Arc::new(CountingDcFetcher {
            dc_calls: AtomicUsize::new(0),
            fail_dc: false,
        });
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher.clone()));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend));
        let scope = svc.ensure_ready().await.unwrap();

        // Invalid DC rejected.
        assert!(matches!(
            svc.prepare_document_dc(0).await,
            Err(StreamError::InvalidDocumentMetadata(_))
        ));
        assert_eq!(fetcher.dc_calls.load(Ordering::SeqCst), 0);

        // Repeated prepare_document_dc(5) calls only invoke copy_auth_to_dc once.
        svc.prepare_document_dc(5).await.unwrap();
        svc.prepare_document_dc(5).await.unwrap();
        assert_eq!(fetcher.dc_calls.load(Ordering::SeqCst), 1);

        // Stop clears prepared DCs so next startup prepares cleanly again.
        svc.stop().await;
        svc.ensure_ready().await.unwrap();
        svc.prepare_document_dc(5).await.unwrap();
        assert_eq!(fetcher.dc_calls.load(Ordering::SeqCst), 2);

        // DC preparation failure prevents stream registration.
        let failing_fetcher = Arc::new(CountingDcFetcher {
            dc_calls: AtomicUsize::new(0),
            fail_dc: true,
        });
        let failing_svc = Arc::new(TelegramStreamerService::with_backend(Arc::new(
            MockBackend::new(Some(acct("owner:tg_1")), failing_fetcher),
        )));
        let f_scope = failing_svc.ensure_ready().await.unwrap();
        {
            let guard = failing_svc.owned_client.read().await;
            guard
                .as_ref()
                .unwrap()
                .bot_inbox
                .record_meta(sample_meta(400, 64 * 1024))
                .unwrap();
        }
        let err = failing_svc
            .resolve_and_register_forwarded_document(&f_scope, 9001, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(matches!(err, StreamError::TransientNetwork(_)));
        let _ = scope;
    }

    #[tokio::test]
    async fn startup_warmup_connects_session_without_prewarming_dcs_and_prepares_only_selected_dc() {
        struct RecordingDcFetcher {
            prepared: std::sync::Mutex<Vec<i32>>,
        }
        impl ChunkFetcher for RecordingDcFetcher {
            fn fetch_chunk<'a>(
                &'a self,
                _dc_id: i32,
                _location: &'a tl::enums::InputFileLocation,
                _offset: i64,
                _limit: i32,
            ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
                Box::pin(async { Ok(FetchOutcome::Bytes(vec![1u8; 16])) })
            }
            fn copy_auth_to_dc(&self, target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
                if let Ok(mut g) = self.prepared.lock() {
                    g.push(target_dc);
                }
                Box::pin(async { Ok(()) })
            }
        }

        let fetcher = Arc::new(RecordingDcFetcher {
            prepared: std::sync::Mutex::new(Vec::new()),
        });
        let backend = Arc::new(MockBackend::new(Some(acct("owner:tg_1")), fetcher.clone()));
        let svc = Arc::new(TelegramStreamerService::with_backend(backend.clone()));

        // 1. Startup warmup connects the session without prewarming DCs 1..5.
        TelegramStreamerService::spawn_warmup(Arc::clone(&svc));
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(svc.is_ready().await);
        assert!(fetcher.prepared.lock().unwrap().is_empty());

        // 2. Preparing & registering the actual file's DC (DC 5) prepares ONLY DC 5 (idempotently).
        let scope = svc.active_account_scope().await.unwrap();
        svc.prepare_document_dc(5).await.unwrap();
        svc.prepare_document_dc(5).await.unwrap();
        svc.register_resolved_stream(&scope, sample_meta(701, 64 * 1024))
            .await
            .unwrap();
        assert_eq!(*fetcher.prepared.lock().unwrap(), vec![5]);

        // 3. Selecting a second file on a different DC (DC 2) prepares only DC 2.
        svc.prepare_document_dc(2).await.unwrap();
        assert_eq!(*fetcher.prepared.lock().unwrap(), vec![5, 2]);

        // 4. Account switch and disconnect clear prepared DCs so state is not reused.
        *backend.account.lock().unwrap() = Some(acct("owner:tg_2"));
        svc.reset_for_account_switch().await;
        assert!(svc.prepared_dcs.read().await.is_empty());
        let new_scope = svc.ensure_ready().await.unwrap();
        assert_eq!(new_scope, "owner:tg_2");
        svc.prepare_document_dc(5).await.unwrap();
        assert_eq!(*fetcher.prepared.lock().unwrap(), vec![5, 2, 5]);
        svc.stop_for_disconnect().await;
        assert!(svc.prepared_dcs.read().await.is_empty());
        assert_eq!(svc.block_cache.len(), 0);
    }
}
