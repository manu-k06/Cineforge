use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crate::models::search::ChannelRequirement;
use crate::services::telegram_auth::TelegramAuthService;
use crate::services::telegram_search_parser::{parse_channel_link, ParsedChannelTarget};

pub const MAX_GATE_RETRIES: usize = 2;
pub const DEFAULT_PROPAGATION_WAIT_MS: u64 = 2000;

pub type GateBoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Outcome of attempting to join a Telegram channel internally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinChannelOutcome {
    JoinedPublic(String),
    JoinedPrivate(String),
    AlreadyParticipant,
    RequestSent,
}

/// Internal-only join failure classifications mapped to standard friendly operation messages.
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
    pub fn friendly_message(&self) -> String {
        match self {
            Self::RateLimited(secs) => {
                format!("Telegram rate limit reached. Please wait {secs} seconds and try again.")
            }
            Self::NotConnected => {
                "Your Telegram account is disconnected. Please reconnect Telegram and try again."
                    .to_string()
            }
            Self::InvalidTelegramLink
            | Self::NonTelegramLink
            | Self::InviteExpired
            | Self::PermissionDenied
            | Self::ChannelNotFound
            | Self::Failed => "This title requires access before streams can be shown.".to_string(),
        }
    }
}

/// Classifies raw join errors internally without leaking MTProto details, bot usernames, or hashes.
pub fn classify_join_error(raw: &str) -> ChannelJoinErrorKind {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("not connected")
        || lower.contains("not authenticated")
        || lower.contains("disconnected")
    {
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

/// Abstract channel joiner so both live MTProto/mock services and deterministic unit tests
/// share the exact same internal resolution engine.
pub trait ChannelJoiner: Send {
    fn join_channel<'a>(
        &'a mut self,
        url: &'a str,
    ) -> GateBoxFuture<'a, Result<JoinChannelOutcome, ChannelJoinErrorKind>>;

    fn sleep_ms<'a>(&'a mut self, ms: u64) -> GateBoxFuture<'a, ()>;
}

/// Internal result of attempting to resolve all channels in a gate before retrying the bot action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateResolution {
    ReadyToRetry {
        joined_count: usize,
        already_member_count: usize,
        request_sent_count: usize,
    },
    Blocked(ChannelJoinErrorKind),
}

/// Internal-only coordinator for Telegram channel-membership gates.
/// Handles deduplicated auto-joining, propagation waits, bounded retries, per-action locking,
/// and immediate cancellation on Telegram disconnect or account switch—without exposing any
/// channel UI, invite links, or retry tokens to the frontend.
pub struct ChannelGateService {
    auth_service: Arc<TelegramAuthService>,
    generation: AtomicU64,
    active_account_scope: RwLock<Option<String>>,
    flow_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    propagation_wait_ms: u64,
}

impl ChannelGateService {
    pub fn new(auth_service: Arc<TelegramAuthService>) -> Self {
        Self {
            auth_service,
            generation: AtomicU64::new(1),
            active_account_scope: RwLock::new(None),
            flow_locks: Mutex::new(HashMap::new()),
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

    /// Cancels all in-flight gate flows when Telegram disconnects, reconnects, or switches accounts.
    pub async fn reset_for_auth_change(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *self.active_account_scope.write().await = None;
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
            self.flow_locks.lock().await.clear();
        }
        *self.active_account_scope.write().await = Some(scope.clone());
        Ok((self.current_generation(), scope))
    }

    /// Serializes internal join/retry flows per logical action key (title/session/action).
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

    /// Resolves all deduplicated Telegram channels in a `ChannelRequirement` internally:
    /// - `AlreadyParticipant`: retries immediately without waiting.
    /// - `JoinedPublic` / `JoinedPrivate`: waits briefly for propagation, then retries.
    /// - `RequestSent`: waits briefly for the bounded retry window (never surfaces an approval UI).
    /// - Generation change (disconnect / account switch): cancels immediately.
    pub async fn resolve_gate_targets<J: ChannelJoiner>(
        &self,
        req: &ChannelRequirement,
        joiner: &mut J,
        expected_generation: u64,
    ) -> GateResolution {
        let raw_urls = req.all_channel_urls();
        if raw_urls.is_empty() {
            return GateResolution::Blocked(ChannelJoinErrorKind::InvalidTelegramLink);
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
                    let lower = url.trim().to_ascii_lowercase();
                    let err_kind = if (lower.starts_with("http://") || lower.starts_with("https://"))
                        && !lower.contains("t.me/")
                        && !lower.contains("telegram.me/")
                        && !lower.contains("telegram.dog/")
                    {
                        ChannelJoinErrorKind::NonTelegramLink
                    } else {
                        ChannelJoinErrorKind::InvalidTelegramLink
                    };
                    return GateResolution::Blocked(err_kind);
                }
            }
        }

        let mut joined_count = 0usize;
        let mut already_member_count = 0usize;
        let mut request_sent_count = 0usize;

        for ch_url in &unique_urls {
            if self.current_generation() != expected_generation {
                return GateResolution::Blocked(ChannelJoinErrorKind::NotConnected);
            }

            match joiner.join_channel(ch_url).await {
                Ok(JoinChannelOutcome::JoinedPublic(_))
                | Ok(JoinChannelOutcome::JoinedPrivate(_)) => {
                    joined_count += 1;
                }
                Ok(JoinChannelOutcome::AlreadyParticipant) => {
                    already_member_count += 1;
                }
                Ok(JoinChannelOutcome::RequestSent) => {
                    request_sent_count += 1;
                }
                Err(err_kind) => {
                    return GateResolution::Blocked(err_kind);
                }
            }
        }

        // Already-member retries immediately; new joins or pending approval requests wait briefly.
        if (joined_count > 0 || request_sent_count > 0) && self.propagation_wait_ms > 0 {
            joiner.sleep_ms(self.propagation_wait_ms).await;
            if self.current_generation() != expected_generation {
                return GateResolution::Blocked(ChannelJoinErrorKind::NotConnected);
            }
        }

        GateResolution::ReadyToRetry {
            joined_count,
            already_member_count,
            request_sent_count,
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
        sleep_calls: usize,
        on_join: Option<Box<dyn FnMut() + Send>>,
    }

    impl ScriptedJoiner {
        fn new() -> Self {
            Self {
                outcomes: HashMap::new(),
                joined_calls: Vec::new(),
                sleep_calls: 0,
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
            self.sleep_calls += 1;
            Box::pin(async {})
        }
    }

    fn connected_svc(user_id: i64, wait_ms: u64) -> Arc<ChannelGateService> {
        let user = TelegramUserInfo {
            id: user_id,
            first_name: "Test".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        Arc::new(ChannelGateService::new(auth).with_propagation_wait_ms(wait_ms))
    }

    #[tokio::test]
    async fn resolves_public_private_and_deduplicates_links_internally() {
        let svc = connected_svc(101, 2000);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

        let req = ChannelRequirement {
            required: true,
            channel_urls: vec![
                "https://t.me/updates_chan".to_string(),
                "https://telegram.me/updates_chan".to_string(),
                "@updates_chan".to_string(),
                "https://t.me/+secretInviteHash123".to_string(),
            ],
            ..Default::default()
        };

        let mut joiner = ScriptedJoiner::new();
        let res = svc
            .resolve_gate_targets(&req, &mut joiner, expected_gen)
            .await;

        assert_eq!(
            res,
            GateResolution::ReadyToRetry {
                joined_count: 2,
                already_member_count: 0,
                request_sent_count: 0,
            }
        );
        assert_eq!(joiner.joined_calls.len(), 2);
        assert_eq!(joiner.sleep_calls, 1);
    }

    #[tokio::test]
    async fn already_member_retries_immediately_without_propagation_wait() {
        let svc = connected_svc(102, 2000);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

        let req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://t.me/already_chan".to_string()],
            ..Default::default()
        };

        let mut joiner = ScriptedJoiner::new();
        joiner.outcomes.insert(
            "https://t.me/already_chan".to_string(),
            Ok(JoinChannelOutcome::AlreadyParticipant),
        );

        let res = svc
            .resolve_gate_targets(&req, &mut joiner, expected_gen)
            .await;

        assert_eq!(
            res,
            GateResolution::ReadyToRetry {
                joined_count: 0,
                already_member_count: 1,
                request_sent_count: 0,
            }
        );
        assert_eq!(joiner.sleep_calls, 0, "Already-member must retry immediately");
    }

    #[tokio::test]
    async fn request_sent_performs_bounded_internal_retry_without_exposing_ui_state() {
        let svc = connected_svc(103, 100);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

        let req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://t.me/+approvalHash".to_string()],
            ..Default::default()
        };

        let mut joiner = ScriptedJoiner::new();
        joiner.outcomes.insert(
            "https://t.me/+approvalHash".to_string(),
            Ok(JoinChannelOutcome::RequestSent),
        );

        let res = svc
            .resolve_gate_targets(&req, &mut joiner, expected_gen)
            .await;

        assert_eq!(
            res,
            GateResolution::ReadyToRetry {
                joined_count: 0,
                already_member_count: 0,
                request_sent_count: 1,
            }
        );
        assert_eq!(joiner.sleep_calls, 1);
    }

    #[tokio::test]
    async fn handles_flood_wait_external_url_and_invalid_telegram_link() {
        let svc = connected_svc(104, 0);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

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
        assert_eq!(
            svc.resolve_gate_targets(&flood_req, &mut flood_joiner, expected_gen)
                .await,
            GateResolution::Blocked(ChannelJoinErrorKind::RateLimited(42))
        );

        let ext_req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://evil.example.com/join".to_string()],
            ..Default::default()
        };
        let mut ext_joiner = ScriptedJoiner::new();
        assert_eq!(
            svc.resolve_gate_targets(&ext_req, &mut ext_joiner, expected_gen)
                .await,
            GateResolution::Blocked(ChannelJoinErrorKind::NonTelegramLink)
        );
        assert!(ext_joiner.joined_calls.is_empty());

        let bad_req = ChannelRequirement {
            required: true,
            channel_urls: vec!["https://t.me/".to_string()],
            ..Default::default()
        };
        let mut bad_joiner = ScriptedJoiner::new();
        assert_eq!(
            svc.resolve_gate_targets(&bad_req, &mut bad_joiner, expected_gen)
                .await,
            GateResolution::Blocked(ChannelJoinErrorKind::InvalidTelegramLink)
        );
    }

    #[tokio::test]
    async fn disconnect_and_account_switch_cancel_internal_retry() {
        let svc = connected_svc(201, 0);
        let (expected_gen, _) = svc.sync_account_scope().await.unwrap();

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

        let res = svc
            .resolve_gate_targets(&req, &mut joiner, expected_gen)
            .await;
        assert_eq!(res, GateResolution::Blocked(ChannelJoinErrorKind::NotConnected));
        assert_eq!(joiner.joined_calls.len(), 1);
    }
}
