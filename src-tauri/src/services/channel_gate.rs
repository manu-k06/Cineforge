use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, RwLock};

use crate::models::delivery::CandidateDeliveryRequest;
use crate::models::search::{
    ChannelAccessStatus, ChannelGateResponse, ChannelRequirement, ChannelTargetView,
};
use crate::services::telegram_auth::TelegramAuthService;
use crate::services::telegram_search_parser::{parse_channel_link, ParsedChannelTarget};

pub const MAX_GATE_RETRIES: usize = 2;
pub const DEFAULT_PROPAGATION_WAIT_MS: u64 = 2000;
const FLOW_TTL: Duration = Duration::from_secs(900);

pub type GateBoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Outcome of attempting to join a Telegram channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinChannelOutcome {
    JoinedPublic(String),
    JoinedPrivate(String),
    AlreadyParticipant,
    RequestSent,
}

/// Structured join failure classifications mapped to safe user messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelJoinErrorKind {
    InvalidTelegramLink,
    NonTelegramLink,
    RateLimited(u64),
    InviteExpired,
    PermissionDenied,
    NotConnected,
    ChannelNotFound,
    Failed,
}

impl ChannelJoinErrorKind {
    pub fn to_status(&self) -> ChannelAccessStatus {
        match self {
            Self::InvalidTelegramLink | Self::NonTelegramLink => ChannelAccessStatus::InvalidChannel,
            Self::RateLimited(_) => ChannelAccessStatus::RateLimited,
            Self::NotConnected => ChannelAccessStatus::NotConnected,
            Self::InviteExpired | Self::PermissionDenied | Self::ChannelNotFound | Self::Failed => {
                ChannelAccessStatus::Failed
            }
        }
    }

    pub fn retry_available(&self) -> bool {
        !matches!(
            self,
            Self::InvalidTelegramLink | Self::NonTelegramLink | Self::InviteExpired
        )
    }

    pub fn retry_after_seconds(&self) -> Option<u64> {
        match self {
            Self::RateLimited(secs) => Some(*secs),
            _ => None,
        }
    }

    pub fn friendly_message(&self) -> String {
        match self {
            Self::InvalidTelegramLink => {
                "The channel link provided by this bot is invalid.".to_string()
            }
            Self::NonTelegramLink => {
                "Only authentic Telegram channel links can be joined.".to_string()
            }
            Self::RateLimited(secs) => format!(
                "Telegram is temporarily limiting channel joins. Please wait {secs} seconds and tap Try again."
            ),
            Self::InviteExpired => {
                "This channel invite link has expired or is no longer valid.".to_string()
            }
            Self::PermissionDenied => {
                "Your Telegram account does not have permission to join this channel.".to_string()
            }
            Self::NotConnected => {
                "Your Telegram account is disconnected. Please reconnect Telegram and try again."
                    .to_string()
            }
            Self::ChannelNotFound => {
                "The required Telegram channel could not be found.".to_string()
            }
            Self::Failed => {
                "Could not verify channel access right now. Please tap Try again.".to_string()
            }
        }
    }
}

/// Classifies raw join errors into safe structured categories without leaking MTProto internals.
pub fn classify_join_error(raw: &str) -> ChannelJoinErrorKind {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("not connected") || lower.contains("not authenticated") || lower.contains("disconnected") {
        return ChannelJoinErrorKind::NotConnected;
    }
    if lower.contains("only authentic telegram") || lower.contains("non-telegram") {
        return ChannelJoinErrorKind::NonTelegramLink;
    }
    if lower.contains("invalid") && lower.contains("link") {
        return ChannelJoinErrorKind::InvalidTelegramLink;
    }
    if lower.contains("flood_wait") || lower.contains("rate limit") {
        let secs = extract_digits_after_flood(&lower).unwrap_or(30);
        return ChannelJoinErrorKind::RateLimited(secs);
    }
    if lower.contains("invite_hash_expired") || lower.contains("expired") {
        return ChannelJoinErrorKind::InviteExpired;
    }
    if lower.contains("channel_private")
        || lower.contains("chat_write_forbidden")
        || lower.contains("permission")
        || lower.contains("banned")
    {
        return ChannelJoinErrorKind::PermissionDenied;
    }
    if lower.contains("username_not_occupied")
        || lower.contains("username_invalid")
        || lower.contains("not a channel")
        || lower.contains("not found")
    {
        return ChannelJoinErrorKind::ChannelNotFound;
    }
    ChannelJoinErrorKind::Failed
}

fn extract_digits_after_flood(lower: &str) -> Option<u64> {
    let idx = lower.find("flood_wait")?;
    let rest = &lower[idx + "flood_wait".len()..];
    let digits: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u64>().ok()
}

/// Canonical deduplication key for a parsed Telegram channel target.
pub fn canonical_target_key(target: &ParsedChannelTarget) -> String {
    match target {
        ParsedChannelTarget::Public(u) => format!("pub:{}", u.to_ascii_lowercase()),
        ParsedChannelTarget::Private(h) => format!("priv:{h}"),
    }
}

/// Builds a safe, user-facing `ChannelTargetView` without ever exposing invite hashes or internal URLs.
pub fn build_safe_channel_view(
    url: &str,
    state: ChannelAccessStatus,
    approval_required: bool,
    fallback_title: Option<&str>,
) -> ChannelTargetView {
    match parse_channel_link(url) {
        Some(ParsedChannelTarget::Public(username)) => {
            let clean = username.trim_start_matches('@');
            let handle = format!("@{clean}");
            let safe_title = fallback_title
                .map(str::trim)
                .filter(|t| !t.is_empty() && !t.contains("http") && !t.contains('+'))
                .map(ToString::to_string)
                .unwrap_or_else(|| handle.clone());
            ChannelTargetView {
                title: safe_title,
                username: Some(handle),
                telegram_url: Some(format!("https://t.me/{clean}")),
                state,
                approval_required,
            }
        }
        Some(ParsedChannelTarget::Private(_)) => {
            let safe_title = fallback_title
                .map(str::trim)
                .filter(|t| {
                    !t.is_empty()
                        && !t.contains("http")
                        && !t.contains('+')
                        && !t.contains("joinchat")
                })
                .map(ToString::to_string)
                .unwrap_or_else(|| "Private Telegram Channel".to_string());
            ChannelTargetView {
                title: safe_title,
                username: None,
                telegram_url: None,
                state,
                approval_required,
            }
        }
        None => ChannelTargetView {
            title: "Telegram Channel".to_string(),
            username: None,
            telegram_url: None,
            state,
            approval_required,
        },
    }
}

/// Builds a list of safe channel views from a `ChannelRequirement`, deduplicated by canonical target.
pub fn build_safe_channels_from_req(
    req: &ChannelRequirement,
    state: ChannelAccessStatus,
    approval_required: bool,
) -> Vec<ChannelTargetView> {
    let mut seen = HashSet::new();
    let mut views = Vec::new();
    for url in req.all_channel_urls() {
        let key = parse_channel_link(&url)
            .map(|t| canonical_target_key(&t))
            .unwrap_or_else(|| url.to_ascii_lowercase());
        if seen.insert(key) {
            views.push(build_safe_channel_view(
                &url,
                state,
                approval_required,
                req.channel_title.as_deref(),
            ));
        }
    }
    if views.is_empty() {
        if let Some(ref username) = req.channel_username {
            let clean = username.trim_start_matches('@');
            views.push(ChannelTargetView {
                title: req
                    .channel_title
                    .clone()
                    .unwrap_or_else(|| format!("@{clean}")),
                username: Some(format!("@{clean}")),
                telegram_url: Some(format!("https://t.me/{clean}")),
                state,
                approval_required,
            });
        }
    }
    views
}

/// Abstract channel joiner so both live MTProto/mock services and deterministic unit tests
/// share the exact same resolution state machine.
pub trait ChannelJoiner: Send {
    fn join_channel<'a>(
        &'a mut self,
        url: &'a str,
    ) -> GateBoxFuture<'a, Result<JoinChannelOutcome, ChannelJoinErrorKind>>;

    fn sleep_ms<'a>(&'a mut self, ms: u64) -> GateBoxFuture<'a, ()>;
}

/// Result of attempting to resolve all channels in a gate before retrying the bot action.
#[derive(Debug, Clone, PartialEq)]
pub enum GateResolution {
    ReadyToRetry {
        channels: Vec<ChannelTargetView>,
    },
    GateBlocked(ChannelGateResponse),
}

/// Server-side retry action associated with an opaque `flow_id`.
#[derive(Debug, Clone)]
pub enum RetryActionKind {
    MovieSearch {
        query: String,
        page: i64,
        max_pages: i64,
    },
    TvSearch {
        query: String,
        year: Option<i32>,
        media_type: Option<String>,
    },
    TvStep {
        tv_session_id: String,
        step_message_id: i64,
        callback_data: String,
    },
    TvEpisodes {
        tv_session_id: String,
    },
    DeliverCandidate {
        request: CandidateDeliveryRequest,
    },
    DeliverTvEpisode {
        tv_session_id: String,
        candidate_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct StoredGateFlow {
    pub flow_id: String,
    pub account_scope: String,
    pub generation: u64,
    pub action: RetryActionKind,
    pub created_at: Instant,
}

/// Centralized channel-gate coordinator shared across movie search, TV search, TV steps,
/// episode polling, and final delivery.
pub struct ChannelGateService {
    auth_service: Arc<TelegramAuthService>,
    generation: AtomicU64,
    active_account_scope: RwLock<Option<String>>,
    flows: RwLock<HashMap<String, StoredGateFlow>>,
    flow_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    next_flow_seq: AtomicU64,
    propagation_wait_ms: u64,
}

impl ChannelGateService {
    pub fn new(auth_service: Arc<TelegramAuthService>) -> Self {
        Self {
            auth_service,
            generation: AtomicU64::new(1),
            active_account_scope: RwLock::new(None),
            flows: RwLock::new(HashMap::new()),
            flow_locks: Mutex::new(HashMap::new()),
            next_flow_seq: AtomicU64::new(1),
            propagation_wait_ms: DEFAULT_PROPAGATION_WAIT_MS,
        }
    }

    pub fn with_propagation_wait_ms(mut self, ms: u64) -> Self {
        self.propagation_wait_ms = ms;
        self
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Cancels all in-flight gate flows and clears saved retry state when Telegram
    /// disconnects, reconnects, or switches accounts.
    pub async fn reset_for_auth_change(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.active_account_scope.write().await = None;
        self.flows.write().await.clear();
        self.flow_locks.lock().await.clear();
    }

    /// Verifies Telegram is still connected and detects account switches cleanly.
    pub async fn sync_account_scope(&self) -> Result<(u64, String), ChannelJoinErrorKind> {
        let status = self
            .auth_service
            .get_status()
            .await
            .map_err(|_| ChannelJoinErrorKind::NotConnected)?;
        if !status.connected {
            self.reset_for_auth_change().await;
            return Err(ChannelJoinErrorKind::NotConnected);
        }

        let scope = status
            .user
            .as_ref()
            .map(|u| format!("tg_{}", u.id))
            .unwrap_or_else(|| "tg_connected".to_string());

        let changed = {
            let guard = self.active_account_scope.read().await;
            guard.as_deref().is_some_and(|prev| prev != scope)
        };
        if changed {
            self.generation.fetch_add(1, Ordering::SeqCst);
            self.flows.write().await.clear();
            self.flow_locks.lock().await.clear();
        }
        *self.active_account_scope.write().await = Some(scope.clone());
        Ok((self.current_generation(), scope))
    }

    /// Serializes join/retry flows per logical action key (title/session/action).
    pub async fn acquire_action_lock(&self, dedup_key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.flow_locks.lock().await;
        if locks.len() > 256 {
            locks.retain(|_, v| Arc::strong_count(v) > 1);
        }
        Arc::clone(
            locks
                .entry(dedup_key.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub async fn register_flow(
        &self,
        action: RetryActionKind,
        account_scope: &str,
        generation: u64,
    ) -> String {
        let seq = self.next_flow_seq.fetch_add(1, Ordering::SeqCst);
        let flow_id = format!("gate_{seq}");
        let mut flows = self.flows.write().await;
        let now = Instant::now();
        flows.retain(|_, f| now.duration_since(f.created_at) < FLOW_TTL);
        flows.insert(
            flow_id.clone(),
            StoredGateFlow {
                flow_id: flow_id.clone(),
                account_scope: account_scope.to_string(),
                generation,
                action,
                created_at: now,
            },
        );
        flow_id
    }

    pub async fn get_flow(&self, flow_id: &str) -> Result<StoredGateFlow, ChannelJoinErrorKind> {
        let (cur_gen, cur_scope) = self.sync_account_scope().await?;
        let mut flows = self.flows.write().await;
        let now = Instant::now();
        flows.retain(|_, f| now.duration_since(f.created_at) < FLOW_TTL);

        let flow = flows.get(flow_id).cloned().ok_or(ChannelJoinErrorKind::Failed)?;
        if flow.generation != cur_gen || flow.account_scope != cur_scope {
            flows.remove(flow_id);
            return Err(ChannelJoinErrorKind::NotConnected);
        }
        Ok(flow)
    }

    /// Resolves all deduplicated Telegram channels in a `ChannelRequirement` using `joiner`.
    /// Stops immediately on `RequestSent` (approval required), auth generation change, or join errors.
    pub async fn resolve_gate_targets<J: ChannelJoiner>(
        &self,
        req: &ChannelRequirement,
        joiner: &mut J,
        expected_generation: u64,
    ) -> GateResolution {
        let raw_urls = req.all_channel_urls();
        if raw_urls.is_empty() {
            return GateResolution::GateBlocked(ChannelGateResponse {
                status: ChannelAccessStatus::ChannelAccessRequired,
                channels: build_safe_channels_from_req(
                    req,
                    ChannelAccessStatus::ChannelAccessRequired,
                    false,
                ),
                retry_available: true,
                approval_required: false,
                message: "Join the required Telegram channel to continue.".to_string(),
                flow_id: None,
                retry_after_seconds: None,
            });
        }

        let mut seen = HashSet::new();
        let mut unique_urls = Vec::new();
        for url in raw_urls {
            match parse_channel_link(&url) {
                Some(parsed) => {
                    let key = canonical_target_key(&parsed);
                    if seen.insert(key) {
                        unique_urls.push(url);
                    }
                }
                None => {
                    let err_kind = if url.trim().starts_with("http://")
                        || url.trim().starts_with("https://")
                    {
                        let lower = url.to_ascii_lowercase();
                        if !lower.contains("t.me/")
                            && !lower.contains("telegram.me/")
                            && !lower.contains("telegram.dog/")
                        {
                            ChannelJoinErrorKind::NonTelegramLink
                        } else {
                            ChannelJoinErrorKind::InvalidTelegramLink
                        }
                    } else {
                        ChannelJoinErrorKind::InvalidTelegramLink
                    };
                    return GateResolution::GateBlocked(ChannelGateResponse {
                        status: err_kind.to_status(),
                        channels: vec![build_safe_channel_view(
                            &url,
                            err_kind.to_status(),
                            false,
                            req.channel_title.as_deref(),
                        )],
                        retry_available: err_kind.retry_available(),
                        approval_required: false,
                        message: err_kind.friendly_message(),
                        flow_id: None,
                        retry_after_seconds: None,
                    });
                }
            }
        }

        let mut resolved_views = Vec::with_capacity(unique_urls.len());
        let mut any_newly_joined = false;

        for ch_url in &unique_urls {
            if self.current_generation() != expected_generation {
                let err = ChannelJoinErrorKind::NotConnected;
                return GateResolution::GateBlocked(ChannelGateResponse {
                    status: err.to_status(),
                    channels: resolved_views,
                    retry_available: true,
                    approval_required: false,
                    message: err.friendly_message(),
                    flow_id: None,
                    retry_after_seconds: None,
                });
            }

            match joiner.join_channel(ch_url).await {
                Ok(JoinChannelOutcome::JoinedPublic(_))
                | Ok(JoinChannelOutcome::JoinedPrivate(_)) => {
                    any_newly_joined = true;
                    resolved_views.push(build_safe_channel_view(
                        ch_url,
                        ChannelAccessStatus::JoinedChecking,
                        false,
                        req.channel_title.as_deref(),
                    ));
                }
                Ok(JoinChannelOutcome::AlreadyParticipant) => {
                    resolved_views.push(build_safe_channel_view(
                        ch_url,
                        ChannelAccessStatus::AlreadyMember,
                        false,
                        req.channel_title.as_deref(),
                    ));
                }
                Ok(JoinChannelOutcome::RequestSent) => {
                    resolved_views.push(build_safe_channel_view(
                        ch_url,
                        ChannelAccessStatus::ApprovalRequired,
                        true,
                        req.channel_title.as_deref(),
                    ));
                    return GateResolution::GateBlocked(ChannelGateResponse {
                        status: ChannelAccessStatus::ApprovalRequired,
                        channels: resolved_views,
                        retry_available: true,
                        approval_required: true,
                        message: "Your request to join the channel was sent. Once it is approved, tap Try again.".to_string(),
                        flow_id: None,
                        retry_after_seconds: None,
                    });
                }
                Err(err_kind) => {
                    resolved_views.push(build_safe_channel_view(
                        ch_url,
                        err_kind.to_status(),
                        false,
                        req.channel_title.as_deref(),
                    ));
                    return GateResolution::GateBlocked(ChannelGateResponse {
                        status: err_kind.to_status(),
                        channels: resolved_views,
                        retry_available: err_kind.retry_available(),
                        approval_required: false,
                        message: err_kind.friendly_message(),
                        flow_id: None,
                        retry_after_seconds: err_kind.retry_after_seconds(),
                    });
                }
            }
        }

        if any_newly_joined && self.propagation_wait_ms > 0 {
            joiner.sleep_ms(self.propagation_wait_ms).await;
            if self.current_generation() != expected_generation {
                let err = ChannelJoinErrorKind::NotConnected;
                return GateResolution::GateBlocked(ChannelGateResponse {
                    status: err.to_status(),
                    channels: resolved_views,
                    retry_available: true,
                    approval_required: false,
                    message: err.friendly_message(),
                    flow_id: None,
                    retry_after_seconds: None,
                });
            }
        }

        GateResolution::ReadyToRetry {
            channels: resolved_views,
        }
    }

    /// Builds a clean `ChannelGateResponse` when bounded retries were exhausted without clearing the gate.
    pub fn build_exhausted_gate_response(
        &self,
        req: &ChannelRequirement,
        flow_id: Option<String>,
    ) -> ChannelGateResponse {
        ChannelGateResponse {
            status: ChannelAccessStatus::ChannelAccessRequired,
            channels: build_safe_channels_from_req(
                req,
                ChannelAccessStatus::ChannelAccessRequired,
                false,
            ),
            retry_available: true,
            approval_required: false,
            message: "Join the required Telegram channel to continue, then tap Try again."
                .to_string(),
            flow_id,
            retry_after_seconds: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::telegram::TelegramUserInfo;

    struct ScriptedJoiner {
        outcomes: HashMap<String, Result<JoinChannelOutcome, ChannelJoinErrorKind>>,
        joined_calls: Vec<String>,
        on_join: Option<Box<dyn FnMut() + Send>>,
    }

    impl ScriptedJoiner {
        fn new() -> Self {
            Self {
                outcomes: HashMap::new(),
                joined_calls: Vec::new(),
                on_join: None,
            }
        }
    }

    impl ChannelJoiner for ScriptedJoiner {
        fn join_channel<'a>(
            &'a mut self,
            url: &'a str,
        ) -> GateBoxFuture<'a, Result<JoinChannelOutcome, ChannelJoinErrorKind>> {
            Box::pin(async move {
                self.joined_calls.push(url.to_string());
                if let Some(ref mut hook) = self.on_join {
                    hook();
                }
                if let Some(res) = self.outcomes.get(url) {
                    return res.clone();
                }
                match parse_channel_link(url) {
                    Some(ParsedChannelTarget::Public(u)) => Ok(JoinChannelOutcome::JoinedPublic(u)),
                    Some(ParsedChannelTarget::Private(h)) => {
                        Ok(JoinChannelOutcome::JoinedPrivate(h))
                    }
                    None => Err(ChannelJoinErrorKind::InvalidTelegramLink),
                }
            })
        }

        fn sleep_ms<'a>(&'a mut self, _ms: u64) -> GateBoxFuture<'a, ()> {
            Box::pin(async {})
        }
    }

    fn connected_svc(user_id: i64) -> Arc<ChannelGateService> {
        let user = TelegramUserInfo {
            id: user_id,
            first_name: "Test".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        Arc::new(ChannelGateService::new(auth).with_propagation_wait_ms(0))
    }

    #[tokio::test]
    async fn resolves_public_private_already_member_and_deduplicates_links() {
        let svc = connected_svc(101);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

        let req = ChannelRequirement {
            required: true,
            channel_title: None,
            channel_username: Some("updates_chan".to_string()),
            invite_url: Some("https://t.me/updates_chan".to_string()),
            channel_urls: vec![
                "https://t.me/updates_chan".to_string(),
                "https://telegram.me/updates_chan".to_string(),
                "@updates_chan".to_string(),
                "https://t.me/+secretInviteHash123".to_string(),
                "https://t.me/already_chan".to_string(),
            ],
            message: "Join required".to_string(),
            retry_callback: Some("i_joined".to_string()),
            retry_start_payload: None,
        };

        let mut joiner = ScriptedJoiner::new();
        joiner.outcomes.insert(
            "https://t.me/already_chan".to_string(),
            Ok(JoinChannelOutcome::AlreadyParticipant),
        );

        let res = svc
            .resolve_gate_targets(&req, &mut joiner, expected_gen)
            .await;

        match res {
            GateResolution::ReadyToRetry { channels } => {
                assert_eq!(joiner.joined_calls.len(), 3, "Duplicate t.me/telegram.me/@ targets must be deduplicated");
                assert_eq!(channels.len(), 3);
                // Private invite hash must NEVER leak in ChannelTargetView
                let serialized = serde_json::to_string(&channels).unwrap();
                assert!(!serialized.contains("secretInviteHash123"));
            }
            other => panic!("Expected ReadyToRetry, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn approval_required_stops_immediately_with_friendly_message() {
        let svc = connected_svc(102);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

        let req = ChannelRequirement {
            required: true,
            channel_title: None,
            channel_username: None,
            invite_url: Some("https://t.me/+approvalHash".to_string()),
            channel_urls: vec![
                "https://t.me/+approvalHash".to_string(),
                "https://t.me/second_chan".to_string(),
            ],
            message: "Join".to_string(),
            retry_callback: None,
            retry_start_payload: None,
        };

        let mut joiner = ScriptedJoiner::new();
        joiner.outcomes.insert(
            "https://t.me/+approvalHash".to_string(),
            Ok(JoinChannelOutcome::RequestSent),
        );

        let res = svc
            .resolve_gate_targets(&req, &mut joiner, expected_gen)
            .await;

        match res {
            GateResolution::GateBlocked(gate) => {
                assert_eq!(gate.status, ChannelAccessStatus::ApprovalRequired);
                assert!(gate.approval_required);
                assert!(gate.retry_available);
                assert_eq!(
                    gate.message,
                    "Your request to join the channel was sent. Once it is approved, tap Try again."
                );
                assert_eq!(joiner.joined_calls.len(), 1, "Must stop immediately on RequestSent");
                assert!(!serde_json::to_string(&gate).unwrap().contains("approvalHash"));
            }
            other => panic!("Expected GateBlocked ApprovalRequired, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn handles_flood_wait_external_url_and_invalid_telegram_link() {
        let svc = connected_svc(103);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

        // 1. Flood wait
        let flood_req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://t.me/flood_chan".to_string()],
            ..Default::default()
        };
        let mut flood_joiner = ScriptedJoiner::new();
        flood_joiner.outcomes.insert(
            "https://t.me/flood_chan".to_string(),
            Err(ChannelJoinErrorKind::RateLimited(42)),
        );
        match svc
            .resolve_gate_targets(&flood_req, &mut flood_joiner, expected_gen)
            .await
        {
            GateResolution::GateBlocked(g) => {
                assert_eq!(g.status, ChannelAccessStatus::RateLimited);
                assert_eq!(g.retry_after_seconds, Some(42));
            }
            other => panic!("Expected RateLimited, got {:?}", other),
        }

        // 2. Non-Telegram external URL
        let ext_req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://evil.example.com/join".to_string()],
            ..Default::default()
        };
        let mut ext_joiner = ScriptedJoiner::new();
        match svc
            .resolve_gate_targets(&ext_req, &mut ext_joiner, expected_gen)
            .await
        {
            GateResolution::GateBlocked(g) => {
                assert_eq!(g.status, ChannelAccessStatus::InvalidChannel);
                assert!(!g.retry_available);
                assert!(ext_joiner.joined_calls.is_empty());
            }
            other => panic!("Expected InvalidChannel, got {:?}", other),
        }

        // 3. Malformed Telegram link
        let bad_req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://t.me/".to_string()],
            ..Default::default()
        };
        let mut bad_joiner = ScriptedJoiner::new();
        match svc
            .resolve_gate_targets(&bad_req, &mut bad_joiner, expected_gen)
            .await
        {
            GateResolution::GateBlocked(g) => {
                assert_eq!(g.status, ChannelAccessStatus::InvalidChannel);
                assert!(!g.retry_available);
            }
            other => panic!("Expected InvalidChannel for malformed link, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn disconnect_and_account_switch_cancel_pending_flows() {
        let svc = connected_svc(201);
        let (expected_gen, scope) = svc.sync_account_scope().await.unwrap();
        let flow_id = svc
            .register_flow(
                RetryActionKind::TvEpisodes {
                    tv_session_id: "sess_1".to_string(),
                },
                &scope,
                expected_gen,
            )
            .await;

        assert!(svc.get_flow(&flow_id).await.is_ok());

        // Simulate disconnect / account switch resetting generation & flows
        svc.reset_for_auth_change().await;
        assert_ne!(svc.current_generation(), expected_gen);
        assert!(matches!(
            svc.get_flow(&flow_id).await,
            Err(ChannelJoinErrorKind::Failed)
        ));

        // Simulate disconnect during active multi-channel join
        let (gen2, _) = svc.sync_account_scope().await.unwrap();
        let req = ChannelRequirement {
            required: true,
            channel_urls: vec![
                "https://t.me/chan_one".to_string(),
                "https://t.me/chan_two".to_string(),
            ],
            ..Default::default()
        };
        let svc_clone = Arc::clone(&svc);
        let mut joiner = ScriptedJoiner::new();
        joiner.on_join = Some(Box::new(move || {
            svc_clone.generation.fetch_add(1, Ordering::SeqCst);
        }));
        match svc.resolve_gate_targets(&req, &mut joiner, gen2).await {
            GateResolution::GateBlocked(g) => {
                assert_eq!(g.status, ChannelAccessStatus::NotConnected);
                assert_eq!(joiner.joined_calls.len(), 1);
            }
            other => panic!("Expected NotConnected abort on generation change, got {:?}", other),
        }
    }
}

