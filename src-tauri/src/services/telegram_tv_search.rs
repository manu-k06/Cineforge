use regex::Regex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};

use crate::models::search::{
    ChannelGateResponse, ChannelRequirement, SearchCandidate, SearchPaginationInfo,
    TvBotStepResponse, TvEpisodesPollResponse, TvStepKind, TvStepOption, TvStepRequest,
};
use crate::services::channel_gate::{
    ChannelJoinErrorKind, ChannelJoiner, GateBoxFuture, GateResolution, RetryActionKind,
    MAX_GATE_RETRIES,
};
use crate::services::sanitize::sanitize_movie_query;
use crate::services::telegram_auth::{TelegramAuthService, TelegramBackendKind};
use crate::services::telegram_delivery::{
    extract_bot_chat_message, is_genuine_media_doc, BotChatMessage, TelegramDeliveryService,
};
use crate::services::telegram_search_parser::{
    detect_channel_requirement, detect_language, extract_pagination, parse_deep_link,
    RawBotMessage,
};
#[cfg(test)]
use crate::services::telegram_search_parser::RawInlineButton;

const DEFAULT_TV_BOT_USERNAME: &str = "hosicocat3bot";
const SESSION_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_SESSIONS: usize = 24;
const EPISODE_QUIET_WINDOW: Duration = Duration::from_millis(1300);
const EPISODE_MAX_WAIT: Duration = Duration::from_secs(20);
const INITIAL_POLL_DELAY: Duration = Duration::from_millis(280);
const FOLLOWUP_POLL_DELAY: Duration = Duration::from_millis(350);

static QUALITY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(2160p|4k|1080p|720p|480p|360p|h\.?264|h\.?265|hevc)\b").unwrap());
static SEASON_BTN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^season\s*\d+$").unwrap());
static EPISODE_BTN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(e|ep|episode)\s*\d+$|^s\d+\s*e\d+$").unwrap());
static RESOLUTION_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-zA-Z0-9])(2160p|4k|1080p|720p|480p|360p)(?:[^a-zA-Z0-9]|$)").unwrap());
static TV_SE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])s0*(\d{1,2})[\s._-]*e0*(\d{1,3})(?:[^a-z0-9]|$)").unwrap());
static TV_X_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])(\d{1,2})x0*(\d{1,3})(?:[^a-z0-9]|$)").unwrap());
static TV_SEASON_EP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])season[\s._-]+0*(\d{1,2})[\s._-]+(?:episode|ep)[\s._-]+0*(\d{1,3})(?:[^a-z0-9]|$)").unwrap()
});
static TV_EP_ONLY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])(?:episode|ep)[\s._-]+0*(\d{1,3})(?:[^a-z0-9]|$)").unwrap());
static TV_SEASON_ONLY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])(?:season[\s._-]+0*(\d{1,2})|s0*(\d{1,2}))(?:[^a-z0-9]|$)").unwrap());
static CAPTION_EP_TITLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^[\s○•*-]*episode\s+title\s*:\s*(.+?)\s*$").unwrap());
static CAPTION_EP_NUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^[\s○•*-]*episode\s+number\s*:\s*0*(\d{1,3})(?:\s*/\s*\d+)?\s*$").unwrap());
static FILENAME_TECH_TAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s._-])(2160p|1080p|720p|480p|360p|4k|uhd|10bit|8bit|web-?dl|webrip|bluray|bdrip|brrip|hdrip|hdtv|h\.?26[45]|x26[45]|hevc|av1|aac|ddp|ac3|dual[\s._-]*audio|multi|@\w+|\.(?:mkv|mp4|avi|webm|mov))").unwrap()
});

#[derive(Debug, Error)]
pub enum TelegramTvSearchError {
    #[error("Your Telegram account is not connected. Please connect your account in settings to search TV shows.")]
    NotConnected,
    #[error("TV search session expired or was replaced by a newer search. Please reload this title.")]
    SessionInvalid,
    #[error("Selected episode was not found in this TV search session.")]
    EpisodeNotFound,
    #[error("No exact match for \"{0}\" was found on @{1}.")]
    ShowMatchNotFound(String, String),
    #[error("TV bot @{0} did not respond within {1} seconds.")]
    Timeout(String, u64),
    #[error("TV search failed: {0}")]
    General(String),
}

#[derive(Debug, Clone)]
pub struct SavedTvEpisode {
    pub candidate_id: String,
    pub source_bot: String,
    pub source_message_id: i32,
    pub title: String,
}

#[derive(Debug, Clone)]
struct TvSearchSession {
    #[allow(dead_code)]
    pub tv_session_id: String,
    pub generation: u64,
    pub bot_username: String,
    pub step_message_id: i64,
    #[allow(dead_code)]
    pub baseline_msg_id: i64,
    pub episode_cursor_id: i64,
    pub collecting_episodes: bool,
    pub collection_started_at: Option<Instant>,
    pub last_episode_at: Option<Instant>,
    pub pagination: Option<SearchPaginationInfo>,
    pub channel_requirement: Option<ChannelRequirement>,
    pub saved_episodes: HashMap<String, SavedTvEpisode>,
    pub last_touched: Instant,
}

pub struct TelegramTvSearchService {
    auth_service: Arc<TelegramAuthService>,
    delivery_service: Arc<TelegramDeliveryService>,
    bot_username: String,
    bot_chat_lock: Arc<Mutex<()>>,
    sessions: Arc<RwLock<HashMap<String, TvSearchSession>>>,
    generation_seq: Arc<AtomicU64>,
    session_seq: Arc<AtomicU64>,
}

impl TelegramTvSearchService {
    pub fn new(
        auth_service: Arc<TelegramAuthService>,
        delivery_service: Arc<TelegramDeliveryService>,
    ) -> Self {
        let bot_username = std::env::var("TELEGRAM_TV_BOT_USERNAME")
            .unwrap_or_else(|_| DEFAULT_TV_BOT_USERNAME.to_string())
            .trim_start_matches('@')
            .to_string();

        Self {
            auth_service,
            delivery_service,
            bot_username,
            bot_chat_lock: Arc::new(Mutex::new(())),
            sessions: Arc::new(RwLock::new(HashMap::new())),
            generation_seq: Arc::new(AtomicU64::new(0)),
            session_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn bot_username(&self) -> &str {
        &self.bot_username
    }

    /// Resolves a saved episode strictly from `tv_session_id` + `candidate_id`
    /// without accepting any frontend-supplied bot name or message ID.
    pub async fn resolve_saved_episode(
        &self,
        tv_session_id: &str,
        candidate_id: &str,
    ) -> Result<SavedTvEpisode, TelegramTvSearchError> {
        let mut sessions = self.sessions.write().await;
        prune_expired_sessions(&mut sessions, Instant::now());

        let session = sessions
            .get_mut(tv_session_id)
            .ok_or(TelegramTvSearchError::SessionInvalid)?;
        session.last_touched = Instant::now();

        session
            .saved_episodes
            .get(candidate_id)
            .cloned()
            .ok_or(TelegramTvSearchError::EpisodeNotFound)
    }

    pub async fn start_tv_search(
        &self,
        query: &str,
    ) -> Result<TvBotStepResponse, TelegramTvSearchError> {
        self.start_tv_search_with_context(query, None, Some("tv")).await
    }

    pub async fn start_tv_search_with_context(
        &self,
        query: &str,
        target_year: Option<i32>,
        target_media_type: Option<&str>,
    ) -> Result<TvBotStepResponse, TelegramTvSearchError> {
        let clean_query = query.trim();
        if clean_query.is_empty() {
            return Err(TelegramTvSearchError::General(
                "Show title query cannot be empty.".to_string(),
            ));
        }

        let status = self
            .auth_service
            .get_status()
            .await
            .map_err(TelegramTvSearchError::General)?;
        if !status.connected {
            return Err(TelegramTvSearchError::NotConnected);
        }

        let generation = self.generation_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let sess_num = self.session_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let tv_session_id = format!("tvs-{}-{}", generation, sess_num);

        match self.auth_service.backend().as_ref() {
            TelegramBackendKind::Mock(_) => {
                let step_msg_id = 1000 + sess_num as i64;
                let session = TvSearchSession {
                    tv_session_id: tv_session_id.clone(),
                    generation,
                    bot_username: self.bot_username.clone(),
                    step_message_id: step_msg_id,
                    baseline_msg_id: step_msg_id,
                    episode_cursor_id: step_msg_id,
                    collecting_episodes: false,
                    collection_started_at: None,
                    last_episode_at: None,
                    pagination: None,
                    channel_requirement: None,
                    saved_episodes: HashMap::new(),
                    last_touched: Instant::now(),
                };
                let mut sessions = self.sessions.write().await;
                prune_expired_sessions(&mut sessions, Instant::now());
                sessions.insert(tv_session_id.clone(), session);

                Ok(TvBotStepResponse {
                    tv_session_id,
                    step: TvStepKind::Language,
                    step_message_id: step_msg_id,
                    prompt: format!("Title: {clean_query}\nSelect the language you need...!"),
                    options: vec![TvStepOption {
                        label: "English".to_string(),
                        callback_data: Some("mock_lang_en".to_string()),
                        url: None,
                    }],
                    episodes: vec![],
                    episodes_pending: false,
                    episodes_partial: false,
                    cursor_msg_id: step_msg_id,
                    pagination: None,
                    channel_requirement: None,
                    channel_access: None,
                })
            }
            TelegramBackendKind::Mtproto(mtproto) => {
                let _chat_guard = self.bot_chat_lock.lock().await;
                if self.generation_seq.load(Ordering::SeqCst) != generation {
                    return Err(TelegramTvSearchError::SessionInvalid);
                }

                let client = mtproto
                    .get_client()
                    .await
                    .map_err(TelegramTvSearchError::General)?;
                let bot_peer = resolve_bot_peer(&client, &self.bot_username).await?;

                let pre_send_max_id = fetch_latest_msg_id(&client, &bot_peer).await;
                let sent_msg_id = send_text_message(&client, &bot_peer, clean_query).await?;
                let min_msg_id = sent_msg_id.unwrap_or(0).max(pre_send_max_id);

                let poll_start = Instant::now();
                let timeout = Duration::from_secs(12);
                let mut bot_msg: Option<BotChatMessage> = None;
                let mut first_poll = true;

                while poll_start.elapsed() < timeout {
                    if self.generation_seq.load(Ordering::SeqCst) != generation {
                        return Err(TelegramTvSearchError::SessionInvalid);
                    }
                    tokio::time::sleep(if first_poll {
                        first_poll = false;
                        INITIAL_POLL_DELAY
                    } else {
                        FOLLOWUP_POLL_DELAY
                    })
                    .await;
                    let msgs = fetch_history_messages(&client, &bot_peer, 8, min_msg_id as i32).await;
                    if let Some(m) = msgs
                        .into_iter()
                        .filter(|m| !m.out && (m.id as i64) > min_msg_id)
                        .max_by_key(|m| m.id)
                    {
                        bot_msg = Some(m);
                        break;
                    }
                }

                let mut msg = bot_msg.ok_or_else(|| {
                    TelegramTvSearchError::Timeout(self.bot_username.clone(), 12)
                })?;

                let mut parsed = classify_step_message(&msg, &self.bot_username);

                // If the bot returned a "Choose the series/movie" list (or initial show-selection menu),
                // auto-select ONLY an exact normalized match for the user's chosen title (never fuzzy).
                if parsed.step == TvStepKind::ShowMatch || parsed.step == TvStepKind::Selection {
                    let chosen = select_exact_show_match(
                        &parsed.options,
                        clean_query,
                        target_year,
                        target_media_type,
                    )
                    .ok_or_else(|| {
                        TelegramTvSearchError::ShowMatchNotFound(
                            clean_query.to_string(),
                            self.bot_username.clone(),
                        )
                    })?;

                    let cb_data = chosen.callback_data.ok_or_else(|| {
                        TelegramTvSearchError::ShowMatchNotFound(
                            clean_query.to_string(),
                            self.bot_username.clone(),
                        )
                    })?;

                    let pre_edit_date = msg.edit_date;
                    let pre_text = msg.text.clone();
                    let pre_max_id = fetch_latest_msg_id(&client, &bot_peer).await.max(msg.id as i64);
                    let history_floor_id = (msg.id as i64 - 1).min(pre_max_id).max(0) as i32;

                    let cb_url = click_callback_button(&client, &bot_peer, msg.id, &cb_data).await?;
                    if let Some(url) = cb_url {
                        if let Some((target_bot, payload)) = parse_deep_link(&url) {
                            if target_bot.eq_ignore_ascii_case(&self.bot_username) {
                                let _ = start_bot_with_payload(&client, &bot_peer, &payload).await;
                            }
                        }
                    }

                    let wait_start = Instant::now();
                    let wait_limit = Duration::from_secs(10);
                    let mut next_msg: Option<BotChatMessage> = None;
                    let mut first_wait = true;

                    while wait_start.elapsed() < wait_limit {
                        if self.generation_seq.load(Ordering::SeqCst) != generation {
                            return Err(TelegramTvSearchError::SessionInvalid);
                        }
                        tokio::time::sleep(if first_wait {
                            first_wait = false;
                            INITIAL_POLL_DELAY
                        } else {
                            FOLLOWUP_POLL_DELAY
                        })
                        .await;
                        let recent = fetch_history_messages(&client, &bot_peer, 10, history_floor_id).await;

                        if let Some(newer) = recent
                            .iter()
                            .filter(|m| !m.out && (m.id as i64) > pre_max_id)
                            .max_by_key(|m| m.id)
                            .cloned()
                        {
                            next_msg = Some(newer);
                            break;
                        }

                        if let Some(updated) = recent.into_iter().find(|m| m.id == msg.id) {
                            if updated.edit_date != pre_edit_date || updated.text != pre_text {
                                next_msg = Some(updated);
                                break;
                            }
                        }
                    }

                    msg = next_msg.ok_or_else(|| {
                        TelegramTvSearchError::Timeout(self.bot_username.clone(), 10)
                    })?;
                    parsed = classify_step_message(&msg, &self.bot_username);
                    if parsed.step == TvStepKind::ShowMatch {
                        return Err(TelegramTvSearchError::ShowMatchNotFound(
                            clean_query.to_string(),
                            self.bot_username.clone(),
                        ));
                    }
                }

                // If the bot returned a channel-membership gate during TV search, auto-join & retry boundedly.
                let mut tv_channel_access: Option<ChannelGateResponse> = None;
                if let Some(gate) = parsed.channel_requirement.clone() {
                    let gate_svc = self.delivery_service.channel_gate();
                    if let Ok((expected_gen, account_scope)) = gate_svc.sync_account_scope().await {
                        let mut current_gate = gate;
                        let mut handled_gates = std::collections::HashSet::new();
                        for attempt in 1..=MAX_GATE_RETRIES {
                            let sig = format!(
                                "{:?}|{:?}|{:?}",
                                current_gate.all_channel_urls(),
                                current_gate.retry_callback,
                                current_gate.retry_start_payload
                            );
                            if !handled_gates.insert(sig) {
                                let flow_id = gate_svc
                                    .register_flow(
                                        RetryActionKind::TvSearch {
                                            query: clean_query.to_string(),
                                            year: target_year,
                                            media_type: target_media_type.map(ToString::to_string),
                                        },
                                        &account_scope,
                                        expected_gen,
                                    )
                                    .await;
                                tv_channel_access = Some(
                                    gate_svc.build_exhausted_gate_response(&current_gate, Some(flow_id)),
                                );
                                break;
                            }

                            let res = resolve_gate_with_delivery(
                                &self.delivery_service,
                                &current_gate,
                                expected_gen,
                            )
                            .await;
                            match res {
                                GateResolution::GateBlocked(mut blocked) => {
                                    let flow_id = gate_svc
                                        .register_flow(
                                            RetryActionKind::TvSearch {
                                                query: clean_query.to_string(),
                                                year: target_year,
                                                media_type: target_media_type
                                                    .map(ToString::to_string),
                                            },
                                            &account_scope,
                                            expected_gen,
                                        )
                                        .await;
                                    blocked.flow_id = Some(flow_id);
                                    tv_channel_access = Some(blocked);
                                    break;
                                }
                                GateResolution::ReadyToRetry { .. } => {
                                    let retry_pre_max =
                                        fetch_latest_msg_id(&client, &bot_peer).await.max(msg.id as i64);
                                    let retry_pre_edit = msg.edit_date;
                                    let retry_pre_text = msg.text.clone();
                                    if let Some(ref cb) = current_gate.retry_callback {
                                        let _ = click_callback_button(&client, &bot_peer, msg.id, cb)
                                            .await;
                                    } else if let Some(ref payload) = current_gate.retry_start_payload {
                                        let _ = start_bot_with_payload(&client, &bot_peer, payload)
                                            .await;
                                    } else {
                                        let _ = send_text_message(
                                            &client,
                                            &bot_peer,
                                            clean_query,
                                        )
                                        .await;
                                    }
                                    tokio::time::sleep(Duration::from_millis(1200)).await;
                                    let recent = fetch_history_messages(
                                        &client,
                                        &bot_peer,
                                        12,
                                        (msg.id as i64 - 1).max(0) as i32,
                                    )
                                    .await;
                                    if let Some(updated) = recent
                                        .iter()
                                        .filter(|m| !m.out && (m.id as i64) > retry_pre_max)
                                        .max_by_key(|m| m.id)
                                        .cloned()
                                        .or_else(|| {
                                            recent.into_iter().find(|m| {
                                                m.id == msg.id
                                                    && (m.edit_date != retry_pre_edit
                                                        || m.text != retry_pre_text)
                                            })
                                        })
                                    {
                                        msg = updated;
                                        parsed = classify_step_message(&msg, &self.bot_username);
                                        if let Some(next_gate) = parsed.channel_requirement.clone() {
                                            current_gate = next_gate;
                                            if attempt >= MAX_GATE_RETRIES {
                                                let flow_id = gate_svc
                                                    .register_flow(
                                                        RetryActionKind::TvSearch {
                                                            query: clean_query.to_string(),
                                                            year: target_year,
                                                            media_type: target_media_type
                                                                .map(ToString::to_string),
                                                        },
                                                        &account_scope,
                                                        expected_gen,
                                                    )
                                                    .await;
                                                tv_channel_access = Some(
                                                    gate_svc.build_exhausted_gate_response(
                                                        &current_gate,
                                                        Some(flow_id),
                                                    ),
                                                );
                                            }
                                            continue;
                                        }
                                        tv_channel_access = None;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }

                let session = TvSearchSession {
                    tv_session_id: tv_session_id.clone(),
                    generation,
                    bot_username: self.bot_username.clone(),
                    step_message_id: msg.id as i64,
                    baseline_msg_id: msg.id as i64,
                    episode_cursor_id: msg.id as i64,
                    collecting_episodes: false,
                    collection_started_at: None,
                    last_episode_at: None,
                    pagination: parsed.pagination.clone(),
                    channel_requirement: parsed.channel_requirement.clone(),
                    saved_episodes: HashMap::new(),
                    last_touched: Instant::now(),
                };
                {
                    let mut sessions = self.sessions.write().await;
                    prune_expired_sessions(&mut sessions, Instant::now());
                    sessions.insert(tv_session_id.clone(), session);
                }

                Ok(TvBotStepResponse {
                    tv_session_id,
                    step: parsed.step,
                    step_message_id: msg.id as i64,
                    prompt: parsed.prompt,
                    options: parsed.options,
                    episodes: vec![],
                    episodes_pending: false,
                    episodes_partial: false,
                    cursor_msg_id: msg.id as i64,
                    pagination: parsed.pagination,
                    channel_requirement: parsed.channel_requirement,
                    channel_access: tv_channel_access,
                })
            }
        }
    }

    pub async fn advance_tv_step(
        &self,
        req: &TvStepRequest,
    ) -> Result<TvBotStepResponse, TelegramTvSearchError> {
        let (generation, bot_username, expected_step_msg_id) = {
            let mut sessions = self.sessions.write().await;
            prune_expired_sessions(&mut sessions, Instant::now());
            let session = sessions
                .get_mut(&req.tv_session_id)
                .ok_or(TelegramTvSearchError::SessionInvalid)?;
            if session.generation != self.generation_seq.load(Ordering::SeqCst)
                || session.step_message_id != req.step_message_id
            {
                return Err(TelegramTvSearchError::SessionInvalid);
            }
            session.last_touched = Instant::now();
            (
                session.generation,
                session.bot_username.clone(),
                session.step_message_id,
            )
        };

        match self.auth_service.backend().as_ref() {
            TelegramBackendKind::Mock(_) => {
                if req.callback_data == "mock_lang_en" {
                    Ok(TvBotStepResponse {
                        tv_session_id: req.tv_session_id.clone(),
                        step: TvStepKind::Season,
                        step_message_id: expected_step_msg_id,
                        prompt: "Language: English\nSelect the season you need...!".to_string(),
                        options: vec![TvStepOption {
                            label: "Season 1".to_string(),
                            callback_data: Some("mock_s1".to_string()),
                            url: None,
                        }],
                        episodes: vec![],
                        episodes_pending: false,
                        episodes_partial: false,
                        cursor_msg_id: expected_step_msg_id,
                        pagination: None,
                        channel_requirement: None,
                        channel_access: None,
                    })
                } else if req.callback_data == "mock_s1" {
                    Ok(TvBotStepResponse {
                        tv_session_id: req.tv_session_id.clone(),
                        step: TvStepKind::Quality,
                        step_message_id: expected_step_msg_id,
                        prompt: "Season: Season 1\nSelect the quality you need...!".to_string(),
                        options: vec![TvStepOption {
                            label: "720p.H.264".to_string(),
                            callback_data: Some("mock_q_720p".to_string()),
                            url: None,
                        }],
                        episodes: vec![],
                        episodes_pending: false,
                        episodes_partial: false,
                        cursor_msg_id: expected_step_msg_id,
                        pagination: None,
                        channel_requirement: None,
                        channel_access: None,
                    })
                } else {
                    let ep = SearchCandidate {
                        candidate_id: format!("tv-{}-1001", bot_username),
                        source_bot: bot_username.clone(),
                        source_message_id: 1001,
                        start_payload: None,
                        callback_data: None,
                        display_text: "Loki.S01E01.720p.DSNP.WEBRip.x264.mkv".to_string(),
                        title: "Loki S01E01".to_string(),
                        size: Some("212.4 MB".to_string()),
                        size_bytes: Some(222_717_542),
                        quality: "720P".to_string(),
                        language: Some("English".to_string()),
                        extension: Some("mkv".to_string()),
                        container: Some("mkv".to_string()),
                        browser_playable: false,
                        playback_mode: "external".to_string(),
                        compatibility_reason: None,
                        page_number: 1,
                        media_type: Some("tv".to_string()),
                        original_filename: Some("Loki.S01E01.720p.DSNP.WEBRip.x264.mkv".to_string()),
                        season: Some(1),
                        episode: Some(1),
                        episode_title: None,
                    };
                    let mut sessions = self.sessions.write().await;
                    if let Some(s) = sessions.get_mut(&req.tv_session_id) {
                        s.saved_episodes.insert(
                            ep.candidate_id.clone(),
                            SavedTvEpisode {
                                candidate_id: ep.candidate_id.clone(),
                                source_bot: bot_username,
                                source_message_id: 1001,
                                title: ep.display_text.clone(),
                            },
                        );
                    }
                    Ok(TvBotStepResponse {
                        tv_session_id: req.tv_session_id.clone(),
                        step: TvStepKind::Episodes,
                        step_message_id: expected_step_msg_id,
                        prompt: "Season 1 [720p.H.264]".to_string(),
                        options: vec![],
                        episodes: vec![ep],
                        episodes_pending: false,
                        episodes_partial: false,
                        cursor_msg_id: 1001,
                        pagination: None,
                        channel_requirement: None,
                        channel_access: None,
                    })
                }
            }
            TelegramBackendKind::Mtproto(mtproto) => {
                let _chat_guard = self.bot_chat_lock.lock().await;
                if self.generation_seq.load(Ordering::SeqCst) != generation {
                    return Err(TelegramTvSearchError::SessionInvalid);
                }

                let client = mtproto
                    .get_client()
                    .await
                    .map_err(TelegramTvSearchError::General)?;
                let bot_peer = resolve_bot_peer(&client, &bot_username).await?;

                // Snapshot current step message edit_date + latest chat msg id before clicking
                let pre_step_msg = fetch_exact_message_by_id(
                    &client,
                    expected_step_msg_id as i32,
                )
                .await;
                let pre_edit_date = pre_step_msg.as_ref().and_then(|m| m.edit_date);
                let pre_max_id = fetch_latest_msg_id(&client, &bot_peer).await;

                let cb_url = click_callback_button(
                    &client,
                    &bot_peer,
                    expected_step_msg_id as i32,
                    &req.callback_data,
                )
                .await?;

                if let Some(url) = cb_url {
                    if let Some((target_bot, payload)) = parse_deep_link(&url) {
                        if target_bot.eq_ignore_ascii_case(&bot_username) {
                            let _ = start_bot_with_payload(&client, &bot_peer, &payload).await;
                        }
                    }
                }

                // Wait briefly for either: (a) an in-place edit of step_message_id, OR (b) new messages (FSub gate, new button menu, or episodes)
                let poll_start = Instant::now();
                let wait_limit = Duration::from_secs(8);
                let history_floor_id = (expected_step_msg_id - 1).min(pre_max_id).max(0) as i32;
                let mut edited_msg: Option<BotChatMessage> = None;
                let mut new_msgs: Vec<BotChatMessage> = Vec::new();
                let mut first_poll = true;

                while poll_start.elapsed() < wait_limit {
                    if self.generation_seq.load(Ordering::SeqCst) != generation {
                        return Err(TelegramTvSearchError::SessionInvalid);
                    }
                    tokio::time::sleep(if first_poll {
                        first_poll = false;
                        INITIAL_POLL_DELAY
                    } else {
                        FOLLOWUP_POLL_DELAY
                    })
                    .await;

                    let recent = fetch_history_messages(&client, &bot_peer, 20, history_floor_id).await;
                    let incoming_new: Vec<BotChatMessage> = recent
                        .iter()
                        .filter(|m| !m.out && (m.id as i64) > pre_max_id)
                        .cloned()
                        .collect();

                    if !incoming_new.is_empty() {
                        new_msgs = incoming_new;
                        break;
                    }

                    if let Some(updated) =
                        recent.into_iter().find(|m| m.id as i64 == expected_step_msg_id)
                    {
                        if updated.edit_date != pre_edit_date
                            || updated.text != pre_step_msg.as_ref().map(|m| m.text.as_str()).unwrap_or("")
                        {
                            edited_msg = Some(updated);
                            break;
                        }
                    }
                }

                // Case A: The bot edited the step card in-place (Language -> Season -> Quality, or FSub gate)
                if new_msgs.is_empty() {
                    if let Some(mut msg) = edited_msg {
                        let mut parsed = classify_step_message(&msg, &bot_username);
                        let mut step_channel_access: Option<ChannelGateResponse> = None;
                        if let Some(gate) = parsed.channel_requirement.clone() {
                            let gate_svc = self.delivery_service.channel_gate();
                            if let Ok((expected_gen, account_scope)) =
                                gate_svc.sync_account_scope().await
                            {
                                match resolve_gate_with_delivery(
                                    &self.delivery_service,
                                    &gate,
                                    expected_gen,
                                )
                                .await
                                {
                                    GateResolution::GateBlocked(mut blocked) => {
                                        let flow_id = gate_svc
                                            .register_flow(
                                                RetryActionKind::TvStep {
                                                    tv_session_id: req.tv_session_id.clone(),
                                                    step_message_id: expected_step_msg_id,
                                                    callback_data: req.callback_data.clone(),
                                                },
                                                &account_scope,
                                                expected_gen,
                                            )
                                            .await;
                                        blocked.flow_id = Some(flow_id);
                                        step_channel_access = Some(blocked);
                                    }
                                    GateResolution::ReadyToRetry { .. } => {
                                        if let Some(ref cb) = gate.retry_callback {
                                            let _ = click_callback_button(
                                                &client,
                                                &bot_peer,
                                                msg.id,
                                                cb,
                                            )
                                            .await;
                                        } else if let Some(ref payload) = gate.retry_start_payload {
                                            let _ = start_bot_with_payload(
                                                &client,
                                                &bot_peer,
                                                payload,
                                            )
                                            .await;
                                        } else {
                                            let _ = click_callback_button(
                                                &client,
                                                &bot_peer,
                                                expected_step_msg_id as i32,
                                                &req.callback_data,
                                            )
                                            .await;
                                        }
                                        tokio::time::sleep(Duration::from_millis(800)).await;
                                        let recent = fetch_history_messages(
                                            &client,
                                            &bot_peer,
                                            20,
                                            history_floor_id,
                                        )
                                        .await;
                                        if let Some(updated) =
                                            recent.into_iter().find(|m| m.id == msg.id)
                                        {
                                            msg = updated;
                                            parsed = classify_step_message(&msg, &bot_username);
                                        }
                                        if let Some(ref still_gate) = parsed.channel_requirement {
                                            let flow_id = gate_svc
                                                .register_flow(
                                                    RetryActionKind::TvStep {
                                                        tv_session_id: req.tv_session_id.clone(),
                                                        step_message_id: expected_step_msg_id,
                                                        callback_data: req.callback_data.clone(),
                                                    },
                                                    &account_scope,
                                                    expected_gen,
                                                )
                                                .await;
                                            step_channel_access = Some(
                                                gate_svc.build_exhausted_gate_response(
                                                    still_gate,
                                                    Some(flow_id),
                                                ),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        let mut sessions = self.sessions.write().await;
                        if let Some(s) = sessions.get_mut(&req.tv_session_id) {
                            s.step_message_id = msg.id as i64;
                            s.pagination = parsed.pagination.clone();
                            s.channel_requirement = parsed.channel_requirement.clone();
                            s.last_touched = Instant::now();
                        }
                        return Ok(TvBotStepResponse {
                            tv_session_id: req.tv_session_id.clone(),
                            step: parsed.step,
                            step_message_id: msg.id as i64,
                            prompt: parsed.prompt,
                            options: parsed.options,
                            episodes: vec![],
                            episodes_pending: false,
                            episodes_partial: false,
                            cursor_msg_id: pre_max_id,
                            pagination: parsed.pagination,
                            channel_requirement: parsed.channel_requirement,
                            channel_access: step_channel_access,
                        });
                    }
                }

                // Case B: New messages arrived (FSub gate and/or episode media files)
                let mut gate_req: Option<(i32, ChannelRequirement)> = None;
                for m in new_msgs.iter().rev() {
                    if let Some(req_gate) =
                        detect_channel_requirement(&m.text, &m.buttons, Some(&bot_username))
                    {
                        gate_req = Some((m.id, req_gate));
                        break;
                    }
                }

                if let Some((gate_msg_id, gate)) = gate_req {
                    let gate_svc = self.delivery_service.channel_gate();
                    let (expected_gen, account_scope) = gate_svc
                        .sync_account_scope()
                        .await
                        .map_err(|_| TelegramTvSearchError::NotConnected)?;
                    let mut current_gate = gate;
                    let mut current_gate_msg_id = gate_msg_id;
                    let mut handled_gates = std::collections::HashSet::new();

                    for attempt in 1..=MAX_GATE_RETRIES {
                        let sig = format!(
                            "{:?}|{:?}|{:?}",
                            current_gate.all_channel_urls(),
                            current_gate.retry_callback,
                            current_gate.retry_start_payload
                        );
                        if !handled_gates.insert(sig) {
                            let flow_id = gate_svc
                                .register_flow(
                                    RetryActionKind::TvStep {
                                        tv_session_id: req.tv_session_id.clone(),
                                        step_message_id: expected_step_msg_id,
                                        callback_data: req.callback_data.clone(),
                                    },
                                    &account_scope,
                                    expected_gen,
                                )
                                .await;
                            let resp = gate_svc
                                .build_exhausted_gate_response(&current_gate, Some(flow_id));
                            return Ok(TvBotStepResponse {
                                tv_session_id: req.tv_session_id.clone(),
                                step: TvStepKind::Episodes,
                                step_message_id: expected_step_msg_id,
                                prompt: resp.message.clone(),
                                options: vec![],
                                episodes: vec![],
                                episodes_pending: false,
                                episodes_partial: false,
                                cursor_msg_id: pre_max_id,
                                pagination: None,
                                channel_requirement: Some(current_gate),
                                channel_access: Some(resp),
                            });
                        }

                        match resolve_gate_with_delivery(
                            &self.delivery_service,
                            &current_gate,
                            expected_gen,
                        )
                        .await
                        {
                            GateResolution::GateBlocked(mut blocked) => {
                                let flow_id = gate_svc
                                    .register_flow(
                                        RetryActionKind::TvStep {
                                            tv_session_id: req.tv_session_id.clone(),
                                            step_message_id: expected_step_msg_id,
                                            callback_data: req.callback_data.clone(),
                                        },
                                        &account_scope,
                                        expected_gen,
                                    )
                                    .await;
                                blocked.flow_id = Some(flow_id);
                                return Ok(TvBotStepResponse {
                                    tv_session_id: req.tv_session_id.clone(),
                                    step: TvStepKind::Episodes,
                                    step_message_id: expected_step_msg_id,
                                    prompt: blocked.message.clone(),
                                    options: vec![],
                                    episodes: vec![],
                                    episodes_pending: false,
                                    episodes_partial: false,
                                    cursor_msg_id: pre_max_id,
                                    pagination: None,
                                    channel_requirement: Some(current_gate),
                                    channel_access: Some(blocked),
                                });
                            }
                            GateResolution::ReadyToRetry { .. } => {
                                if let Some(ref retry_cb) = current_gate.retry_callback {
                                    let _ = click_callback_button(
                                        &client,
                                        &bot_peer,
                                        current_gate_msg_id,
                                        retry_cb,
                                    )
                                    .await;
                                } else if let Some(ref payload) = current_gate.retry_start_payload {
                                    let _ = start_bot_with_payload(&client, &bot_peer, payload)
                                        .await;
                                } else {
                                    let _ = click_callback_button(
                                        &client,
                                        &bot_peer,
                                        expected_step_msg_id as i32,
                                        &req.callback_data,
                                    )
                                    .await;
                                }
                                tokio::time::sleep(Duration::from_millis(800)).await;
                                new_msgs = fetch_history_messages(
                                    &client,
                                    &bot_peer,
                                    25,
                                    pre_max_id as i32,
                                )
                                .await;
                                if let Some((next_id, next_gate)) =
                                    new_msgs.iter().rev().find_map(|m| {
                                        detect_channel_requirement(
                                            &m.text,
                                            &m.buttons,
                                            Some(&bot_username),
                                        )
                                        .map(|g| (m.id, g))
                                    })
                                {
                                    current_gate = next_gate;
                                    current_gate_msg_id = next_id;
                                    if attempt >= MAX_GATE_RETRIES {
                                        let flow_id = gate_svc
                                            .register_flow(
                                                RetryActionKind::TvStep {
                                                    tv_session_id: req.tv_session_id.clone(),
                                                    step_message_id: expected_step_msg_id,
                                                    callback_data: req.callback_data.clone(),
                                                },
                                                &account_scope,
                                                expected_gen,
                                            )
                                            .await;
                                        let resp = gate_svc.build_exhausted_gate_response(
                                            &current_gate,
                                            Some(flow_id),
                                        );
                                        return Ok(TvBotStepResponse {
                                            tv_session_id: req.tv_session_id.clone(),
                                            step: TvStepKind::Episodes,
                                            step_message_id: expected_step_msg_id,
                                            prompt: resp.message.clone(),
                                            options: vec![],
                                            episodes: vec![],
                                            episodes_pending: false,
                                            episodes_partial: false,
                                            cursor_msg_id: pre_max_id,
                                            pagination: None,
                                            channel_requirement: Some(current_gate),
                                            channel_access: Some(resp),
                                        });
                                    }
                                    continue;
                                }
                                break;
                            }
                        }
                    }
                }

                let (episodes, max_seen_id, pagination) =
                    collect_episodes_from_messages(&new_msgs, pre_max_id, &bot_username);

                // If no media documents arrived yet, check if the bot sent a NEW button menu message
                // (e.g., Season, Quality, Episode selection, etc.) instead of editing in-place.
                if episodes.is_empty() {
                    if let Some(menu_step) =
                        classify_new_menu_message(&new_msgs, pre_max_id, &bot_username)
                    {
                        let menu_msg_id = menu_step
                            .pagination
                            .as_ref()
                            .and_then(|p| p.source_message_id)
                            .unwrap_or(max_seen_id.max(pre_max_id));
                        let mut sessions = self.sessions.write().await;
                        if let Some(s) = sessions.get_mut(&req.tv_session_id) {
                            s.step_message_id = menu_msg_id;
                            s.episode_cursor_id = menu_msg_id;
                            s.collecting_episodes = false;
                            s.pagination = menu_step.pagination.clone();
                            s.channel_requirement = menu_step.channel_requirement.clone();
                            s.last_touched = Instant::now();
                        }
                        return Ok(TvBotStepResponse {
                            tv_session_id: req.tv_session_id.clone(),
                            step: menu_step.step,
                            step_message_id: menu_msg_id,
                            prompt: menu_step.prompt,
                            options: menu_step.options,
                            episodes: vec![],
                            episodes_pending: false,
                            episodes_partial: false,
                            cursor_msg_id: menu_msg_id,
                            pagination: menu_step.pagination,
                            channel_requirement: menu_step.channel_requirement,
                            channel_access: None,
                        });
                    }
                }

                let now = Instant::now();
                {
                    let mut sessions = self.sessions.write().await;
                    if let Some(s) = sessions.get_mut(&req.tv_session_id) {
                        s.collecting_episodes = true;
                        s.collection_started_at = Some(now);
                        if !episodes.is_empty() {
                            s.last_episode_at = Some(now);
                        }
                        s.episode_cursor_id = max_seen_id.max(pre_max_id);
                        s.pagination = pagination.clone();
                        for ep in &episodes {
                            s.saved_episodes.insert(
                                ep.candidate_id.clone(),
                                SavedTvEpisode {
                                    candidate_id: ep.candidate_id.clone(),
                                    source_bot: ep.source_bot.clone(),
                                    source_message_id: ep.source_message_id as i32,
                                    title: ep.display_text.clone(),
                                },
                            );
                        }
                        s.last_touched = now;
                    }
                }

                Ok(TvBotStepResponse {
                    tv_session_id: req.tv_session_id.clone(),
                    step: TvStepKind::Episodes,
                    step_message_id: expected_step_msg_id,
                    prompt: "Episode files".to_string(),
                    options: vec![],
                    episodes,
                    episodes_pending: true,
                    episodes_partial: false,
                    cursor_msg_id: max_seen_id.max(pre_max_id),
                    pagination,
                    channel_requirement: None,
                    channel_access: None,
                })
            }
        }
    }

    pub async fn poll_tv_episodes(
        &self,
        tv_session_id: &str,
    ) -> Result<TvEpisodesPollResponse, TelegramTvSearchError> {
        let (generation, bot_username, cursor_id, started_at, last_ep_at) = {
            let mut sessions = self.sessions.write().await;
            prune_expired_sessions(&mut sessions, Instant::now());
            let s = sessions
                .get_mut(tv_session_id)
                .ok_or(TelegramTvSearchError::SessionInvalid)?;
            if s.generation != self.generation_seq.load(Ordering::SeqCst) {
                return Err(TelegramTvSearchError::SessionInvalid);
            }
            s.last_touched = Instant::now();
            (
                s.generation,
                s.bot_username.clone(),
                s.episode_cursor_id,
                s.collection_started_at.unwrap_or_else(Instant::now),
                s.last_episode_at,
            )
        };

        let backend = self.auth_service.backend();
        if let TelegramBackendKind::Mock(_) = backend.as_ref() {
            return Ok(TvEpisodesPollResponse {
                tv_session_id: tv_session_id.to_string(),
                episodes: vec![],
                episodes_pending: false,
                episodes_partial: false,
                cursor_msg_id: cursor_id,
                pagination: None,
                channel_requirement: None,
                channel_access: None,
            });
        }

        let TelegramBackendKind::Mtproto(mtproto) = backend.as_ref() else {
            unreachable!();
        };

        let _chat_guard = self.bot_chat_lock.lock().await;
        if self.generation_seq.load(Ordering::SeqCst) != generation {
            return Err(TelegramTvSearchError::SessionInvalid);
        }

        let client = mtproto
            .get_client()
            .await
            .map_err(TelegramTvSearchError::General)?;
        let bot_peer = resolve_bot_peer(&client, &bot_username).await?;

        let mut msgs = fetch_history_messages(&client, &bot_peer, 30, cursor_id as i32).await;
        let (mut new_episodes, mut max_seen_id, mut pagination) =
            collect_episodes_from_messages(&msgs, cursor_id, &bot_username);

        // If episode polling encountered an FSub gate with no episodes yet, resolve & retry boundedly.
        let mut poll_channel_req: Option<ChannelRequirement> = None;
        let mut poll_channel_access: Option<ChannelGateResponse> = None;
        if new_episodes.is_empty() {
            if let Some((gate_msg_id, gate)) = msgs.iter().rev().find_map(|m| {
                if m.out || (m.id as i64) <= cursor_id {
                    return None;
                }
                detect_channel_requirement(&m.text, &m.buttons, Some(&bot_username))
                    .map(|g| (m.id, g))
            }) {
                let gate_svc = self.delivery_service.channel_gate();
                if let Ok((expected_gen, account_scope)) = gate_svc.sync_account_scope().await {
                    match resolve_gate_with_delivery(&self.delivery_service, &gate, expected_gen)
                        .await
                    {
                        GateResolution::GateBlocked(mut blocked) => {
                            let flow_id = gate_svc
                                .register_flow(
                                    RetryActionKind::TvEpisodes {
                                        tv_session_id: tv_session_id.to_string(),
                                    },
                                    &account_scope,
                                    expected_gen,
                                )
                                .await;
                            blocked.flow_id = Some(flow_id);
                            poll_channel_req = Some(gate);
                            poll_channel_access = Some(blocked);
                        }
                        GateResolution::ReadyToRetry { .. } => {
                            if let Some(ref cb) = gate.retry_callback {
                                let _ =
                                    click_callback_button(&client, &bot_peer, gate_msg_id, cb)
                                        .await;
                            } else if let Some(ref payload) = gate.retry_start_payload {
                                let _ = start_bot_with_payload(&client, &bot_peer, payload).await;
                            }
                            tokio::time::sleep(Duration::from_millis(800)).await;
                            msgs = fetch_history_messages(&client, &bot_peer, 30, cursor_id as i32)
                                .await;
                            let (ep2, max2, pag2) =
                                collect_episodes_from_messages(&msgs, cursor_id, &bot_username);
                            new_episodes = ep2;
                            max_seen_id = max_seen_id.max(max2);
                            if pag2.is_some() {
                                pagination = pag2;
                            }
                            if new_episodes.is_empty() {
                                if let Some(still_gate) = msgs.iter().rev().find_map(|m| {
                                    if m.out || (m.id as i64) <= cursor_id {
                                        return None;
                                    }
                                    detect_channel_requirement(
                                        &m.text,
                                        &m.buttons,
                                        Some(&bot_username),
                                    )
                                }) {
                                    let flow_id = gate_svc
                                        .register_flow(
                                            RetryActionKind::TvEpisodes {
                                                tv_session_id: tv_session_id.to_string(),
                                            },
                                            &account_scope,
                                            expected_gen,
                                        )
                                        .await;
                                    poll_channel_access = Some(
                                        gate_svc.build_exhausted_gate_response(
                                            &still_gate,
                                            Some(flow_id),
                                        ),
                                    );
                                    poll_channel_req = Some(still_gate);
                                }
                            }
                        }
                    }
                }
            }
        }

        let now = Instant::now();
        let mut sessions = self.sessions.write().await;
        let s = sessions
            .get_mut(tv_session_id)
            .ok_or(TelegramTvSearchError::SessionInvalid)?;

        if !new_episodes.is_empty() {
            s.last_episode_at = Some(now);
        }
        s.episode_cursor_id = max_seen_id.max(cursor_id);
        if pagination.is_some() {
            s.pagination = pagination.clone();
        }
        for ep in &new_episodes {
            s.saved_episodes.insert(
                ep.candidate_id.clone(),
                SavedTvEpisode {
                    candidate_id: ep.candidate_id.clone(),
                    source_bot: ep.source_bot.clone(),
                    source_message_id: ep.source_message_id as i32,
                    title: ep.display_text.clone(),
                },
            );
        }
        s.last_touched = now;

        let effective_last = s.last_episode_at.or(last_ep_at);
        let timed_out = now.saturating_duration_since(started_at) >= EPISODE_MAX_WAIT;
        let settled = effective_last
            .is_some_and(|t| now.saturating_duration_since(t) >= EPISODE_QUIET_WINDOW);

        let episodes_pending = if poll_channel_access.is_some() {
            false
        } else {
            !(timed_out || settled)
        };
        let episodes_partial = timed_out && !s.saved_episodes.is_empty();
        if !episodes_pending {
            s.collecting_episodes = false;
        }

        Ok(TvEpisodesPollResponse {
            tv_session_id: tv_session_id.to_string(),
            episodes: new_episodes,
            episodes_pending,
            episodes_partial,
            cursor_msg_id: s.episode_cursor_id,
            pagination: s.pagination.clone(),
            channel_requirement: poll_channel_req,
            channel_access: poll_channel_access,
        })
    }
}

async fn resolve_gate_with_delivery(
    delivery: &TelegramDeliveryService,
    gate: &ChannelRequirement,
    expected_gen: u64,
) -> GateResolution {
    struct DeliveryJoiner<'a>(&'a TelegramDeliveryService);
    impl ChannelJoiner for DeliveryJoiner<'_> {
        fn join_channel<'a>(
            &'a mut self,
            url: &'a str,
        ) -> GateBoxFuture<
            'a,
            Result<crate::services::channel_gate::JoinChannelOutcome, ChannelJoinErrorKind>,
        > {
            Box::pin(async move { self.0.join_channel_kind(url).await })
        }
        fn sleep_ms<'a>(&'a mut self, ms: u64) -> GateBoxFuture<'a, ()> {
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            })
        }
    }
    let mut joiner = DeliveryJoiner(delivery);
    delivery
        .channel_gate()
        .resolve_gate_targets(gate, &mut joiner, expected_gen)
        .await
}

pub(crate) struct ClassifiedStep {
    pub step: TvStepKind,
    pub prompt: String,
    pub options: Vec<TvStepOption>,
    pub pagination: Option<SearchPaginationInfo>,
    pub channel_requirement: Option<ChannelRequirement>,
}

pub(crate) fn classify_step_message(msg: &BotChatMessage, bot_username: &str) -> ClassifiedStep {
    let raw_msg = RawBotMessage {
        message_id: msg.id as i64,
        text: msg.text.clone(),
        buttons: msg.buttons.clone(),
    };
    let pagination = extract_pagination(&raw_msg.text, &raw_msg.buttons, raw_msg.message_id);
    let channel_requirement =
        detect_channel_requirement(&msg.text, &msg.buttons, Some(bot_username));

    let lower = msg.text.to_lowercase();
    let options: Vec<TvStepOption> = msg
        .buttons
        .iter()
        .filter(|b| {
            let t = b.text.trim().to_lowercase();
            t != "back" && !t.starts_with("next") && !t.starts_with("prev") && !t.contains('/')
        })
        .map(|b| TvStepOption {
            label: b.text.trim().to_string(),
            callback_data: b.callback_data.clone(),
            url: b.url.clone(),
        })
        .collect();

    let step = if lower.contains("select the quality") || lower.contains("quality you need") {
        TvStepKind::Quality
    } else if lower.contains("select the season")
        || lower.contains("season you need")
        || (!options.is_empty() && options.iter().all(|o| SEASON_BTN_RE.is_match(&o.label)))
    {
        TvStepKind::Season
    } else if lower.contains("select the language") || lower.contains("language you need") {
        TvStepKind::Language
    } else if lower.contains("select the episode")
        || lower.contains("episode you need")
        || (!options.is_empty() && options.iter().all(|o| EPISODE_BTN_RE.is_match(&o.label)))
    {
        TvStepKind::Episodes
    } else if options.iter().any(|o| QUALITY_RE.is_match(&o.label)) {
        TvStepKind::Quality
    } else if lower.contains("choose the")
        || lower.contains("select the series")
        || lower.contains("select the movie")
        || lower.contains("select the show")
        || lower.contains("results for")
    {
        TvStepKind::ShowMatch
    } else {
        TvStepKind::Selection
    };

    ClassifiedStep {
        step,
        prompt: msg.text.clone(),
        options,
        pagination: Some(pagination),
        channel_requirement,
    }
}

pub(crate) fn classify_new_menu_message(
    msgs: &[BotChatMessage],
    after_msg_id: i64,
    bot_username: &str,
) -> Option<ClassifiedStep> {
    let candidate = msgs
        .iter()
        .filter(|m| !m.out && (m.id as i64) > after_msg_id && m.media_doc.is_none() && !m.buttons.is_empty())
        .max_by_key(|m| m.id)?;

    if detect_channel_requirement(&candidate.text, &candidate.buttons, Some(bot_username)).is_some() {
        return None;
    }

    let parsed = classify_step_message(candidate, bot_username);
    if parsed.options.is_empty() {
        return None;
    }
    Some(parsed)
}

/// Extracts (season, episode, episode_title) from a TV filename and Telegram caption.
pub(crate) fn extract_tv_episode_metadata(
    raw_name: &str,
    message_text: &str,
) -> (Option<u32>, Option<u32>, Option<String>) {
    let combined = format!("{} {}", raw_name, message_text);
    let mut season: Option<u32> = None;
    let mut episode: Option<u32> = None;
    let mut after_ep_offset: Option<usize> = None;

    if let Some(caps) = TV_SE_RE.captures(raw_name) {
        season = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        episode = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok());
        after_ep_offset = caps.get(2).map(|m| m.end());
    } else if let Some(caps) = TV_SEASON_EP_RE.captures(raw_name) {
        season = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        episode = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok());
        after_ep_offset = caps.get(2).map(|m| m.end());
    } else if let Some(caps) = TV_X_RE.captures(raw_name) {
        season = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        episode = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok());
        after_ep_offset = caps.get(2).map(|m| m.end());
    } else if let Some(caps) = TV_EP_ONLY_RE.captures(raw_name) {
        episode = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        after_ep_offset = caps.get(1).map(|m| m.end());
        if let Some(scaps) = TV_SEASON_ONLY_RE.captures(&combined) {
            season = scaps
                .get(1)
                .or_else(|| scaps.get(2))
                .and_then(|m| m.as_str().parse::<u32>().ok());
        }
    } else if let Some(caps) = TV_SE_RE
        .captures(&combined)
        .or_else(|| TV_SEASON_EP_RE.captures(&combined))
        .or_else(|| TV_X_RE.captures(&combined))
    {
        season = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        episode = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok());
    } else {
        if let Some(caps) = CAPTION_EP_NUM_RE.captures(message_text) {
            episode = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        } else if let Some(caps) = TV_EP_ONLY_RE.captures(&combined) {
            episode = caps.get(1).and_then(|m| m.as_str().parse::<u32>().ok());
        }
        if let Some(scaps) = TV_SEASON_ONLY_RE.captures(&combined) {
            season = scaps
                .get(1)
                .or_else(|| scaps.get(2))
                .and_then(|m| m.as_str().parse::<u32>().ok());
        }
    }

    let mut episode_title = CAPTION_EP_TITLE_RE
        .captures(message_text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty());

    if episode_title.is_none() {
        if let Some(start) = after_ep_offset {
            if let Some(tail) = raw_name.get(start..) {
                let end = FILENAME_TECH_TAIL_RE
                    .find(tail)
                    .map(|m| m.start())
                    .unwrap_or(tail.len());
                let candidate = tail[..end]
                    .replace(['_', '.'], " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .trim_matches(|c: char| c == '-' || c == ' ')
                    .to_string();
                if candidate.len() >= 2 {
                    episode_title = Some(candidate);
                }
            }
        }
    }

    (season, episode, episode_title)
}

pub(crate) fn collect_episodes_from_messages(
    msgs: &[BotChatMessage],
    after_msg_id: i64,
    bot_username: &str,
) -> (Vec<SearchCandidate>, i64, Option<SearchPaginationInfo>) {
    let mut ordered: Vec<&BotChatMessage> = msgs
        .iter()
        .filter(|m| !m.out && (m.id as i64) > after_msg_id)
        .collect();
    ordered.sort_by_key(|m| m.id);

    let mut episodes = Vec::new();
    let mut max_seen_id = after_msg_id;
    let mut pagination: Option<SearchPaginationInfo> = None;

    for m in ordered {
        max_seen_id = max_seen_id.max(m.id as i64);

        if let Some(ref doc) = m.media_doc {
            if is_genuine_media_doc(m, doc, bot_username) {
                let raw_name = if doc.file_name.trim().is_empty() {
                    m.text.lines().next().unwrap_or("Episode").to_string()
                } else {
                    doc.file_name.clone()
                };
                let (clean_title, _) = sanitize_movie_query(&raw_name);
                let (season, episode, episode_title) =
                    extract_tv_episode_metadata(&raw_name, &m.text);
                let quality = RESOLUTION_TAG_RE
                    .captures(&raw_name)
                    .or_else(|| RESOLUTION_TAG_RE.captures(&m.text))
                    .and_then(|c| c.get(1))
                    .map(|q| q.as_str().to_uppercase())
                    .unwrap_or_else(|| "HD".to_string());
                let lower_name = raw_name.to_lowercase();
                let is_mp4 = doc.mime_type.contains("mp4") || lower_name.ends_with(".mp4");
                let container = if is_mp4 { "mp4" } else { "mkv" }.to_string();

                let size_mb = doc.file_size as f64 / (1024.0 * 1024.0);
                let size = if size_mb >= 1024.0 {
                    Some(format!("{:.2} GB", size_mb / 1024.0))
                } else if doc.file_size > 0 {
                    Some(format!("{:.1} MB", size_mb))
                } else {
                    None
                };

                episodes.push(SearchCandidate {
                    candidate_id: format!("tv-{}-{}", bot_username, m.id),
                    source_bot: bot_username.to_string(),
                    source_message_id: m.id as i64,
                    start_payload: None,
                    callback_data: None,
                    display_text: raw_name.clone(),
                    title: clean_title,
                    size,
                    size_bytes: Some(doc.file_size),
                    quality,
                    language: detect_language(&format!("{} {}", raw_name, m.text)),
                    extension: Some(container.clone()),
                    container: Some(container),
                    browser_playable: is_mp4,
                    playback_mode: if is_mp4 { "browser" } else { "external" }.to_string(),
                    compatibility_reason: None,
                    page_number: 1,
                    media_type: Some("tv".to_string()),
                    original_filename: Some(raw_name),
                    season,
                    episode,
                    episode_title,
                });
            }
        } else if !m.buttons.is_empty() {
            let pag = extract_pagination(&m.text, &m.buttons, m.id as i64);
            if pag.has_next || pag.has_prev {
                pagination = Some(pag);
            }
        }
    }

    (episodes, max_seen_id, pagination)
}

fn prune_expired_sessions(sessions: &mut HashMap<String, TvSearchSession>, now: Instant) {
    sessions.retain(|_, s| now.saturating_duration_since(s.last_touched) < SESSION_TTL);
    if sessions.len() > MAX_SESSIONS {
        let mut keys_by_age: Vec<(String, Instant)> = sessions
            .iter()
            .map(|(k, v)| (k.clone(), v.last_touched))
            .collect();
        keys_by_age.sort_by_key(|(_, ts)| *ts);
        let remove_count = sessions.len() - MAX_SESSIONS;
        for (k, _) in keys_by_age.into_iter().take(remove_count) {
            sessions.remove(&k);
        }
    }
}

async fn resolve_bot_peer(
    client: &grammers_client::Client,
    bot_username: &str,
) -> Result<grammers_tl_types::enums::InputPeer, TelegramTvSearchError> {
    let resolved = client
        .invoke(&grammers_tl_types::functions::contacts::ResolveUsername {
            username: bot_username.to_string(),
            referer: None,
        })
        .await
        .map_err(|e| {
            TelegramTvSearchError::General(format!("Failed to resolve @{bot_username}: {e}"))
        })?;

    match resolved {
        grammers_tl_types::enums::contacts::ResolvedPeer::Peer(p) => match p.peer {
            grammers_tl_types::enums::Peer::User(u) => {
                let access_hash = p
                    .users
                    .iter()
                    .find_map(|user| {
                        if let grammers_tl_types::enums::User::User(real_u) = user {
                            if real_u.id == u.user_id {
                                return real_u.access_hash;
                            }
                        }
                        None
                    })
                    .unwrap_or(0);
                Ok(grammers_tl_types::enums::InputPeer::User(
                    grammers_tl_types::types::InputPeerUser {
                        user_id: u.user_id,
                        access_hash,
                    },
                ))
            }
            _ => Err(TelegramTvSearchError::General(
                "Resolved TV peer is not a bot".to_string(),
            )),
        },
    }
}

async fn fetch_latest_msg_id(
    client: &grammers_client::Client,
    bot_peer: &grammers_tl_types::enums::InputPeer,
) -> i64 {
    let req = grammers_tl_types::functions::messages::GetHistory {
        peer: bot_peer.clone(),
        offset_id: 0,
        offset_date: 0,
        add_offset: 0,
        limit: 1,
        max_id: 0,
        min_id: 0,
        hash: 0,
    };
    match client.invoke(&req).await {
        Ok(hist) => extract_tl_messages(hist)
            .iter()
            .filter_map(extract_bot_chat_message)
            .map(|m| m.id as i64)
            .max()
            .unwrap_or(0),
        Err(_) => 0,
    }
}

async fn fetch_history_messages(
    client: &grammers_client::Client,
    bot_peer: &grammers_tl_types::enums::InputPeer,
    limit: i32,
    min_id: i32,
) -> Vec<BotChatMessage> {
    let req = grammers_tl_types::functions::messages::GetHistory {
        peer: bot_peer.clone(),
        offset_id: 0,
        offset_date: 0,
        add_offset: 0,
        limit,
        max_id: 0,
        min_id,
        hash: 0,
    };
    match client.invoke(&req).await {
        Ok(hist) => extract_tl_messages(hist)
            .iter()
            .filter_map(extract_bot_chat_message)
            .collect(),
        Err(_) => Vec::new(),
    }
}

async fn fetch_exact_message_by_id(
    client: &grammers_client::Client,
    msg_id: i32,
) -> Option<BotChatMessage> {
    let req = grammers_tl_types::functions::messages::GetMessages {
        id: vec![grammers_tl_types::enums::InputMessage::Id(
            grammers_tl_types::types::InputMessageId { id: msg_id },
        )],
    };
    let hist = client.invoke(&req).await.ok()?;
    extract_tl_messages(hist)
        .iter()
        .filter_map(extract_bot_chat_message)
        .find(|m| m.id == msg_id)
}

async fn send_text_message(
    client: &grammers_client::Client,
    bot_peer: &grammers_tl_types::enums::InputPeer,
    text: &str,
) -> Result<Option<i64>, TelegramTvSearchError> {
    let random_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;

    let send_req = grammers_tl_types::functions::messages::SendMessage {
        no_webpage: true,
        silent: false,
        background: false,
        clear_draft: false,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        allow_paid_floodskip: false,
        peer: bot_peer.clone(),
        reply_to: None,
        message: text.to_string(),
        random_id,
        reply_markup: None,
        entities: None,
        schedule_date: None,
        schedule_repeat_period: None,
        send_as: None,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_stars: None,
        suggested_post: None,
        rich_message: None,
    };

    let updates = client
        .invoke(&send_req)
        .await
        .map_err(|e| TelegramTvSearchError::General(format!("Failed to send show query: {e}")))?;

    Ok(match updates {
        grammers_tl_types::enums::Updates::UpdateShortSentMessage(u) => Some(u.id as i64),
        _ => None,
    })
}

async fn click_callback_button(
    client: &grammers_client::Client,
    bot_peer: &grammers_tl_types::enums::InputPeer,
    msg_id: i32,
    callback_data: &str,
) -> Result<Option<String>, TelegramTvSearchError> {
    let req = grammers_tl_types::functions::messages::GetBotCallbackAnswer {
        game: false,
        peer: bot_peer.clone(),
        msg_id,
        data: Some(callback_data.as_bytes().to_vec()),
        password: None,
    };
    match client.invoke(&req).await {
        Ok(ans) => {
            let grammers_tl_types::enums::messages::BotCallbackAnswer::Answer(a) = ans;
            Ok(a.url)
        }
        Err(e) => {
            let msg = e.to_string();
            // Bots that edit the card in-place without calling answerCallbackQuery trigger
            // BOT_RESPONSE_TIMEOUT even though the click succeeded.
            if msg.contains("BOT_RESPONSE_TIMEOUT") {
                Ok(None)
            } else {
                Err(TelegramTvSearchError::General(format!(
                    "Failed to click TV button: {e}"
                )))
            }
        }
    }
}

async fn start_bot_with_payload(
    client: &grammers_client::Client,
    bot_peer: &grammers_tl_types::enums::InputPeer,
    payload: &str,
) -> Result<(), TelegramTvSearchError> {
    let random_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64;
    let bot_input_user = match bot_peer {
        grammers_tl_types::enums::InputPeer::User(u) => {
            grammers_tl_types::enums::InputUser::User(grammers_tl_types::types::InputUser {
                user_id: u.user_id,
                access_hash: u.access_hash,
            })
        }
        _ => return Ok(()),
    };
    let req = grammers_tl_types::functions::messages::StartBot {
        bot: bot_input_user,
        peer: bot_peer.clone(),
        random_id,
        start_param: payload.to_string(),
    };
    client
        .invoke(&req)
        .await
        .map_err(|e| TelegramTvSearchError::General(format!("Failed to /start TV bot: {e}")))?;
    Ok(())
}

fn normalize_show_title(s: &str) -> String {
    let lower = s.to_lowercase().replace('&', " and ");
    let cleaned: String = lower
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strictly selects an exact normalized title match from the bot's ShowMatch buttons,
/// using optional year and media_type as supporting checks. Never performs fuzzy matching.
pub(crate) fn select_exact_show_match(
    options: &[TvStepOption],
    target_title: &str,
    target_year: Option<i32>,
    target_media_type: Option<&str>,
) -> Option<TvStepOption> {
    static YEAR_TAG_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(19\d{2}|20\d{2})\b").unwrap());
    static TYPE_TAG_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[\[\(]\s*(movie|film|series|tv)\s*[\]\)]").unwrap());

    let target_norm = normalize_show_title(target_title);
    if target_norm.is_empty() {
        return None;
    }
    let want_tv = target_media_type
        .map(|t| t.eq_ignore_ascii_case("tv") || t.eq_ignore_ascii_case("series"))
        .unwrap_or(true);

    let mut exact_matches: Vec<(i32, &TvStepOption)> = Vec::new();

    for opt in options {
        if opt.callback_data.is_none() {
            continue;
        }
        let label = opt.label.trim();
        let lower_label = label.to_lowercase();

        // Reject explicit media-type mismatch if the button carries a [Movie]/[Series] tag
        if let Some(caps) = TYPE_TAG_RE.captures(&lower_label) {
            let tag = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let is_movie_tag = tag == "movie" || tag == "film";
            let is_tv_tag = tag == "series" || tag == "tv";
            if want_tv && is_movie_tag {
                continue;
            }
            if !want_tv && is_tv_tag {
                continue;
            }
        }

        let without_type = TYPE_TAG_RE.replace_all(label, " ");
        let btn_year = YEAR_TAG_RE
            .find(&without_type)
            .and_then(|m| m.as_str().parse::<i32>().ok());
        let without_year = YEAR_TAG_RE.replace_all(&without_type, " ");
        let clean_label = normalize_show_title(&without_year);
        let full_label = normalize_show_title(&without_type);

        let is_exact = clean_label == target_norm || full_label == target_norm;
        if !is_exact {
            continue;
        }

        let mut score = 0;
        if let (Some(ty), Some(by)) = (target_year, btn_year) {
            let diff = (ty - by).abs();
            if diff > 1 {
                continue;
            }
            score += if diff == 0 { 20 } else { 10 };
        }
        exact_matches.push((score, opt));
    }

    if exact_matches.is_empty() {
        return None;
    }

    exact_matches.sort_by(|a, b| b.0.cmp(&a.0));
    if exact_matches.len() > 1 && exact_matches[0].0 == exact_matches[1].0 {
        // Ambiguous duplicate exact titles with no year disambiguation
        return None;
    }

    Some(exact_matches[0].1.clone())
}

fn extract_tl_messages(
    hist: grammers_tl_types::enums::messages::Messages,
) -> Vec<grammers_tl_types::enums::Message> {
    match hist {
        grammers_tl_types::enums::messages::Messages::Messages(m) => m.messages,
        grammers_tl_types::enums::messages::Messages::Slice(s) => s.messages,
        grammers_tl_types::enums::messages::Messages::ChannelMessages(c) => c.messages,
        grammers_tl_types::enums::messages::Messages::NotModified(_) => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::telegram_delivery::BotMediaDoc;

    fn make_mock_tv_service() -> TelegramTvSearchService {
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = Arc::new(TelegramDeliveryService::new_with_mock(
            Arc::clone(&auth),
        ));
        TelegramTvSearchService::new(auth, delivery)
    }

    #[test]
    fn test_classify_step_progression_language_season_quality() {
        let lang_msg = BotChatMessage {
            id: 50,
            out: false,
            edit_date: None,
            text: "Title: Loki\nSelect the language you need...!".to_string(),
            buttons: vec![RawInlineButton {
                text: "English".to_string(),
                callback_data: Some("lang_en".to_string()),
                url: None,
            }],
            media_doc: None,
        };
        let c1 = classify_step_message(&lang_msg, "hosicocat3bot");
        assert_eq!(c1.step, TvStepKind::Language);
        assert_eq!(c1.options.len(), 1);

        let season_msg = BotChatMessage {
            id: 50,
            out: false,
            edit_date: Some(12345),
            text: "Language: English\nSelect the season you need...!".to_string(),
            buttons: vec![
                RawInlineButton {
                    text: "Season 1".to_string(),
                    callback_data: Some("s_1".to_string()),
                    url: None,
                },
                RawInlineButton {
                    text: "Season 2".to_string(),
                    callback_data: Some("s_2".to_string()),
                    url: None,
                },
            ],
            media_doc: None,
        };
        let c2 = classify_step_message(&season_msg, "hosicocat3bot");
        assert_eq!(c2.step, TvStepKind::Season);
        assert_eq!(c2.options.len(), 2);

        let quality_msg = BotChatMessage {
            id: 50,
            out: false,
            edit_date: Some(12346),
            text: "Season: Season 1\nSelect the quality you need...!".to_string(),
            buttons: vec![
                RawInlineButton {
                    text: "720p.H.264".to_string(),
                    callback_data: Some("q_720".to_string()),
                    url: None,
                },
                RawInlineButton {
                    text: "1080p.H.265".to_string(),
                    callback_data: Some("q_1080".to_string()),
                    url: None,
                },
                RawInlineButton {
                    text: "Back".to_string(),
                    callback_data: Some("back".to_string()),
                    url: None,
                },
            ],
            media_doc: None,
        };
        let c3 = classify_step_message(&quality_msg, "hosicocat3bot");
        assert_eq!(c3.step, TvStepKind::Quality);
        assert_eq!(c3.options.len(), 2); // Back button filtered out
    }

    #[test]
    fn test_collect_episodes_from_media_messages_and_skip_non_media() {
        let msgs = vec![
            BotChatMessage {
                id: 100,
                out: false,
                edit_date: None,
                text: "Season 1 [720p.H.264]".to_string(),
                buttons: vec![],
                media_doc: None,
            },
            BotChatMessage {
                id: 101,
                out: false,
                edit_date: None,
                text: "Series: Loki".to_string(),
                buttons: vec![],
                media_doc: Some(BotMediaDoc {
                    file_name: "Loki.S01E01.720p.DSNP.WEBRip.x264-GalaxyTV.mkv".to_string(),
                    mime_type: "video/x-matroska".to_string(),
                    file_size: 222_717_542,
                    is_sticker: false,
                }),
            },
            BotChatMessage {
                id: 102,
                out: false,
                edit_date: None,
                text: "Series: Loki".to_string(),
                buttons: vec![],
                media_doc: Some(BotMediaDoc {
                    file_name: "Loki.S01E02.720p.DSNP.WEBRip.x264-GalaxyTV.mkv".to_string(),
                    mime_type: "video/x-matroska".to_string(),
                    file_size: 254_382_899,
                    is_sticker: false,
                }),
            },
        ];

        let (eps, max_id, _) = collect_episodes_from_messages(&msgs, 99, "hosicocat3bot");
        assert_eq!(eps.len(), 2);
        assert_eq!(max_id, 102);
        assert_eq!(eps[0].source_bot, "hosicocat3bot");
        assert_eq!(eps[0].source_message_id, 101);
        assert_eq!(eps[1].source_message_id, 102);
        assert_eq!(eps[0].quality, "720P");
        assert_eq!(eps[0].container.as_deref(), Some("mkv"));
    }

    #[tokio::test]
    async fn test_session_isolation_rejects_superseded_and_unknown_candidates() {
        let tv = make_mock_tv_service();

        // Start session 1
        let s1 = tv.start_tv_search("Loki").await.expect("s1 start");
        // Start session 2 -> supersedes session 1
        let s2 = tv.start_tv_search("Breaking Bad").await.expect("s2 start");

        // Clicking a button on superseded session 1 must fail cleanly
        let err = tv
            .advance_tv_step(&TvStepRequest {
                tv_session_id: s1.tv_session_id.clone(),
                step_message_id: s1.step_message_id,
                callback_data: "mock_lang_en".to_string(),
            })
            .await
            .expect_err("Superseded session must be rejected");
        assert!(matches!(err, TelegramTvSearchError::SessionInvalid));

        // Walk session 2 through Language -> Season -> Quality -> Episodes
        let step_season = tv
            .advance_tv_step(&TvStepRequest {
                tv_session_id: s2.tv_session_id.clone(),
                step_message_id: s2.step_message_id,
                callback_data: "mock_lang_en".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(step_season.step, TvStepKind::Season);

        let step_quality = tv
            .advance_tv_step(&TvStepRequest {
                tv_session_id: s2.tv_session_id.clone(),
                step_message_id: step_season.step_message_id,
                callback_data: "mock_s1".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(step_quality.step, TvStepKind::Quality);

        let step_eps = tv
            .advance_tv_step(&TvStepRequest {
                tv_session_id: s2.tv_session_id.clone(),
                step_message_id: step_quality.step_message_id,
                callback_data: "mock_q_720p".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(step_eps.step, TvStepKind::Episodes);
        assert_eq!(step_eps.episodes.len(), 1);

        // Resolving an unknown candidate_id fails
        let miss = tv
            .resolve_saved_episode(&s2.tv_session_id, "arbitrary-id")
            .await
            .expect_err("Unknown candidate must fail");
        assert!(matches!(miss, TelegramTvSearchError::EpisodeNotFound));

        // Resolving the saved episode succeeds
        let saved = tv
            .resolve_saved_episode(&s2.tv_session_id, &step_eps.episodes[0].candidate_id)
            .await
            .expect("Saved episode should resolve");
        assert_eq!(saved.source_bot, "hosicocat3bot");
        assert_eq!(saved.source_message_id, 1001);
    }

    #[test]
    fn test_prune_expired_sessions_removes_old_entries() {
        let mut map = HashMap::new();
        let old = Instant::now() - Duration::from_secs(16 * 60);
        let fresh = Instant::now();

        map.insert(
            "expired".to_string(),
            TvSearchSession {
                tv_session_id: "expired".to_string(),
                generation: 1,
                bot_username: "hosicocat3bot".to_string(),
                step_message_id: 1,
                baseline_msg_id: 1,
                episode_cursor_id: 1,
                collecting_episodes: false,
                collection_started_at: None,
                last_episode_at: None,
                pagination: None,
                channel_requirement: None,
                saved_episodes: HashMap::new(),
                last_touched: old,
            },
        );
        map.insert(
            "active".to_string(),
            TvSearchSession {
                tv_session_id: "active".to_string(),
                generation: 2,
                bot_username: "hosicocat3bot".to_string(),
                step_message_id: 2,
                baseline_msg_id: 2,
                episode_cursor_id: 2,
                collecting_episodes: false,
                collection_started_at: None,
                last_episode_at: None,
                pagination: None,
                channel_requirement: None,
                saved_episodes: HashMap::new(),
                last_touched: fresh,
            },
        );

        prune_expired_sessions(&mut map, Instant::now());
        assert!(!map.contains_key("expired"));
        assert!(map.contains_key("active"));
    }

    #[test]
    fn test_select_exact_show_match_picks_from_and_rejects_similar_titles() {
        let opt = |label: &str, cb: &str| TvStepOption {
            label: label.to_string(),
            callback_data: Some(cb.to_string()),
            url: None,
        };

        let bot_choices = vec![
            opt("From", "cb_from"),
            opt("From Scratch", "cb_from_scratch"),
            opt("From Me to You: Kimi ni Todoke", "cb_from_me"),
            opt("Scenes from a Marriage", "cb_scenes"),
            opt("Girl From Nowhere", "cb_girl"),
        ];

        let picked = select_exact_show_match(&bot_choices, "From", Some(2022), Some("tv"))
            .expect("Should select exact 'From' match");
        assert_eq!(picked.label, "From");
        assert_eq!(picked.callback_data.as_deref(), Some("cb_from"));

        // Must never pick a fuzzy/partial match when exact title is absent
        let only_similar = vec![
            opt("From Scratch", "cb_from_scratch"),
            opt("From Me to You: Kimi ni Todoke", "cb_from_me"),
            opt("Girl From Nowhere", "cb_girl"),
        ];
        assert!(select_exact_show_match(&only_similar, "From", Some(2022), Some("tv")).is_none());

        // Year disambiguates duplicate exact titles and rejects wrong-year matches
        let with_years = vec![
            opt("From (2015)", "cb_2015"),
            opt("From (2022)", "cb_2022"),
        ];
        let picked_year = select_exact_show_match(&with_years, "From", Some(2022), Some("tv"))
            .expect("Should disambiguate by year");
        assert_eq!(picked_year.callback_data.as_deref(), Some("cb_2022"));
    }

    #[test]
    fn test_classify_new_menu_messages_and_ignore_old_messages() {
        let old_msg = BotChatMessage {
            id: 40,
            out: false,
            edit_date: None,
            text: "Language: English\nSelect the season you need...!".to_string(),
            buttons: vec![RawInlineButton {
                text: "Season 1".to_string(),
                callback_data: Some("old_s1".to_string()),
                url: None,
            }],
            media_doc: None,
        };
        let ep_menu_msg = BotChatMessage {
            id: 55,
            out: false,
            edit_date: None,
            text: "Select the episode you need".to_string(),
            buttons: vec![
                RawInlineButton {
                    text: "Episode 1".to_string(),
                    callback_data: Some("ep_1".to_string()),
                    url: None,
                },
                RawInlineButton {
                    text: "Episode 2".to_string(),
                    callback_data: Some("ep_2".to_string()),
                    url: None,
                },
            ],
            media_doc: None,
        };
        let unknown_menu_msg = BotChatMessage {
            id: 60,
            out: false,
            edit_date: None,
            text: "Choose a mirror server".to_string(),
            buttons: vec![RawInlineButton {
                text: "Mirror A".to_string(),
                callback_data: Some("mirror_a".to_string()),
                url: None,
            }],
            media_doc: None,
        };

        // Old messages (id <= after_msg_id) must be ignored
        assert!(classify_new_menu_message(&[old_msg.clone()], 40, "hosicocat3bot").is_none());

        // New-message episode menu classifies as Episodes with preserved buttons
        let ep_step = classify_new_menu_message(&[old_msg.clone(), ep_menu_msg], 45, "hosicocat3bot")
            .expect("Expected episode menu");
        assert_eq!(ep_step.step, TvStepKind::Episodes);
        assert_eq!(ep_step.options.len(), 2);

        // Unknown button menu must NOT default to ShowMatch
        let unknown_step = classify_new_menu_message(&[unknown_menu_msg], 45, "hosicocat3bot")
            .expect("Expected fallback Selection step");
        assert_eq!(unknown_step.step, TvStepKind::Selection);
        assert_eq!(unknown_step.options[0].callback_data.as_deref(), Some("mirror_a"));
    }

    #[test]
    fn test_fsub_gate_is_not_misclassified_as_menu_and_new_language_season_quality_classify() {
        let fsub_msg = BotChatMessage {
            id: 70,
            out: false,
            edit_date: None,
            text: "Please join our updates channel to continue".to_string(),
            buttons: vec![
                RawInlineButton {
                    text: "Join Channel".to_string(),
                    callback_data: None,
                    url: Some("https://t.me/test_channel".to_string()),
                },
                RawInlineButton {
                    text: "Try Again".to_string(),
                    callback_data: Some("retry_fsub".to_string()),
                    url: None,
                },
            ],
            media_doc: None,
        };
        assert!(classify_new_menu_message(&[fsub_msg], 60, "hosicocat3bot").is_none());

        let lang_msg = BotChatMessage {
            id: 71,
            out: false,
            edit_date: None,
            text: "Select the language you need".to_string(),
            buttons: vec![RawInlineButton {
                text: "English".to_string(),
                callback_data: Some("l_en".to_string()),
                url: None,
            }],
            media_doc: None,
        };
        assert_eq!(
            classify_new_menu_message(&[lang_msg], 60, "hosicocat3bot").unwrap().step,
            TvStepKind::Language
        );

        let season_msg = BotChatMessage {
            id: 72,
            out: false,
            edit_date: None,
            text: "Pick one".to_string(),
            buttons: vec![RawInlineButton {
                text: "Season 2".to_string(),
                callback_data: Some("s_2".to_string()),
                url: None,
            }],
            media_doc: None,
        };
        assert_eq!(
            classify_new_menu_message(&[season_msg], 60, "hosicocat3bot").unwrap().step,
            TvStepKind::Season
        );

        let quality_msg = BotChatMessage {
            id: 73,
            out: false,
            edit_date: None,
            text: "Pick quality".to_string(),
            buttons: vec![RawInlineButton {
                text: "1080p".to_string(),
                callback_data: Some("q_1080".to_string()),
                url: None,
            }],
            media_doc: None,
        };
        assert_eq!(
            classify_new_menu_message(&[quality_msg], 60, "hosicocat3bot").unwrap().step,
            TvStepKind::Quality
        );
    }

    #[tokio::test]
    async fn test_mock_poll_episodes_completes_immediately() {
        let tv = make_mock_tv_service();
        let s = tv.start_tv_search("Loki").await.unwrap();
        let poll = tv.poll_tv_episodes(&s.tv_session_id).await.unwrap();
        assert!(!poll.episodes_pending);
    }

    #[test]
    fn test_collect_episodes_preserves_tv_metadata_for_underscore_filenames() {
        use crate::services::telegram_delivery::BotMediaDoc;

        let msg = BotChatMessage {
            id: 201,
            out: false,
            edit_date: None,
            text: "○ Series: From\n○ Language: English\n○ Resolution: 720p 10bit\n○ Codec: H.265 10bit\n○ Episode Title: Broken Windows, Open Doors\n○ Episode Number: 8/10".to_string(),
            buttons: vec![],
            media_doc: Some(BotMediaDoc {
                file_name: "From_S01E08_Broken_Windows_Open_Door_720p_10bit_@spotyseries.mkv".to_string(),
                mime_type: "video/x-matroska".to_string(),
                file_size: 266_338_304,
                is_sticker: false,
            }),
        };

        let (episodes, _, _) = collect_episodes_from_messages(&[msg], 100, "hosicocat3bot");
        assert_eq!(episodes.len(), 1);
        let ep = &episodes[0];
        assert_eq!(ep.media_type.as_deref(), Some("tv"));
        assert_eq!(
            ep.original_filename.as_deref(),
            Some("From_S01E08_Broken_Windows_Open_Door_720p_10bit_@spotyseries.mkv")
        );
        assert_eq!(ep.season, Some(1));
        assert_eq!(ep.episode, Some(8));
        assert_eq!(
            ep.episode_title.as_deref(),
            Some("Broken Windows, Open Doors")
        );
        assert_eq!(ep.quality, "720P");
    }

    #[test]
    fn test_extract_tv_episode_metadata_supported_formats() {
        assert_eq!(
            extract_tv_episode_metadata("From_S01E08_Broken_Windows_Open_Door_720p.mkv", ""),
            (Some(1), Some(8), Some("Broken Windows Open Door".to_string()))
        );
        assert_eq!(
            extract_tv_episode_metadata("from.s1e8.webrip.mkv", ""),
            (Some(1), Some(8), None)
        );
        assert_eq!(
            extract_tv_episode_metadata("From.1x08.Into.the.Woods.720p.mkv", ""),
            (Some(1), Some(8), Some("Into the Woods".to_string()))
        );
        assert_eq!(
            extract_tv_episode_metadata("From Season 1 Episode 8 720p.mkv", ""),
            (Some(1), Some(8), None)
        );
        assert_eq!(
            extract_tv_episode_metadata("From Episode 8 720p.mkv", ""),
            (None, Some(8), None)
        );
    }
}
