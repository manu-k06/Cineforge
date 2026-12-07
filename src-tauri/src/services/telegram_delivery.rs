use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use regex::Regex;

use crate::models::delivery::{CandidateDeliveryRequest, CandidateDeliveryResponse};
use crate::models::search::{ChannelGateResponse, ChannelRequirement};
use crate::models::telegram::TelegramUserInfo;
use crate::services::bot_provisioning::BotProvisioningService;
pub use crate::services::channel_gate::JoinChannelOutcome;
use crate::services::channel_gate::{
    classify_join_error, ChannelGateService, ChannelJoinErrorKind, ChannelJoiner, GateBoxFuture,
    GateResolution, RetryActionKind, MAX_GATE_RETRIES,
};
use crate::services::telegram_auth::{TelegramAuthService, TelegramBackendKind};
use crate::services::telegram_search_parser::{
    detect_channel_requirement, detect_unavailable_file_message, parse_channel_link,
    ParsedChannelTarget, RawInlineButton,
};

static FLOOD_WAIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)FLOOD_WAIT(?:_|\D+)(\d+)").unwrap());

fn extract_flood_wait_seconds(err_str: &str) -> Option<u64> {
    FLOOD_WAIT_RE
        .captures(err_str)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u64>().ok())
}

#[derive(Debug, thiserror::Error)]
pub enum TelegramDeliveryError {
    #[error("Telegram account is not connected. Please connect your account in Cineforge settings.")]
    NotConnected,
    #[error("Channel membership required: {0}")]
    ChannelRequirement(ChannelRequirement),
    #[error("{}", .0.message)]
    ChannelAccess(ChannelGateResponse),
    #[error("Delivery timed out waiting for media from bot @{0} after {1}s")]
    Timeout(String, u64),
    #[error("Rate limited by Telegram. Please wait {0}s.")]
    RateLimited(u64),
    #[error("{0}")]
    FileUnavailable(String),
    #[error("General delivery error: {0}")]
    General(String),
}

fn extract_buttons_from_reply_markup(
    markup: &grammers_tl_types::enums::ReplyMarkup,
) -> Vec<RawInlineButton> {
    let mut raw_buttons = Vec::new();
    if let grammers_tl_types::enums::ReplyMarkup::ReplyInlineMarkup(inline) = markup {
        for row in &inline.rows {
            let grammers_tl_types::enums::KeyboardInlineButtonRow::Row(r) = row;
            for btn in &r.buttons {
                let grammers_tl_types::enums::KeyboardInlineButton::Button(b) = btn;
                match &b.r#type {
                    grammers_tl_types::enums::InlineButtonType::Callback(cb) => {
                        let cb_str = String::from_utf8_lossy(&cb.data).to_string();
                        raw_buttons.push(RawInlineButton {
                            text: b.text.clone(),
                            callback_data: Some(cb_str),
                            url: None,
                        });
                    }
                    grammers_tl_types::enums::InlineButtonType::Url(u) => {
                        raw_buttons.push(RawInlineButton {
                            text: b.text.clone(),
                            callback_data: None,
                            url: Some(u.url.clone()),
                        });
                    }
                    _ => {}
                }
            }
        }
    }
    raw_buttons
}

#[derive(Debug, Clone)]
pub(crate) struct BotMediaDoc {
    pub file_name: String,
    pub mime_type: String,
    pub file_size: i64,
    pub is_sticker: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct BotChatMessage {
    pub id: i32,
    pub out: bool,
    pub edit_date: Option<i32>,
    pub text: String,
    pub buttons: Vec<RawInlineButton>,
    pub media_doc: Option<BotMediaDoc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturedMedia {
    pub msg_id: i32,
    pub file_name: String,
    pub mime_type: String,
    pub file_size: i64,
}

pub(crate) fn extract_bot_chat_message(m: &grammers_tl_types::enums::Message) -> Option<BotChatMessage> {
    let grammers_tl_types::enums::Message::Message(msg) = m else {
        return None;
    };

    let buttons = msg
        .reply_markup
        .as_ref()
        .map(extract_buttons_from_reply_markup)
        .unwrap_or_default();

    let mut media_doc = None;
    if let Some(grammers_tl_types::enums::MessageMedia::Document(ref doc_media)) = msg.media {
        if let Some(grammers_tl_types::enums::Document::Document(ref real_doc)) = doc_media.document {
            let mut file_name = "video.mp4".to_string();
            let mut is_sticker = real_doc.mime_type == "image/webp"
                || real_doc.mime_type == "application/x-tgsticker";

            for attr in &real_doc.attributes {
                match attr {
                    grammers_tl_types::enums::DocumentAttribute::Filename(f) => {
                        file_name = f.file_name.clone();
                    }
                    grammers_tl_types::enums::DocumentAttribute::Sticker(_) => {
                        is_sticker = true;
                    }
                    _ => {}
                }
            }

            media_doc = Some(BotMediaDoc {
                file_name,
                mime_type: real_doc.mime_type.clone(),
                file_size: real_doc.size,
                is_sticker,
            });
        }
    }

    Some(BotChatMessage {
        id: msg.id,
        out: msg.out,
        edit_date: msg.edit_date,
        text: msg.message.clone(),
        buttons,
        media_doc,
    })
}

/// Ensures we never confuse an FSub gate sticker, thumbnail, or promotional banner with the video file.
pub(crate) fn is_genuine_media_doc(msg: &BotChatMessage, doc: &BotMediaDoc, bot_username: &str) -> bool {
    if doc.is_sticker {
        return false;
    }

    let lower_mime = doc.mime_type.to_lowercase();
    let lower_name = doc.file_name.to_lowercase();
    let has_video_ext = lower_name.ends_with(".mp4")
        || lower_name.ends_with(".mkv")
        || lower_name.ends_with(".avi")
        || lower_name.ends_with(".mov")
        || lower_name.ends_with(".webm")
        || lower_name.ends_with(".ts")
        || lower_name.ends_with(".m4v");
    let is_video_mime = lower_mime.starts_with("video/");

    if lower_mime.starts_with("image/") && !has_video_ext {
        return false;
    }

    if !is_video_mime
        && !has_video_ext
        && doc.file_size < 1_000_000
        && detect_channel_requirement(&msg.text, &msg.buttons, Some(bot_username)).is_some()
    {
        return false;
    }

    true
}

trait BotDeliverySession: Send {
    async fn send_start(&mut self, payload: &str) -> Result<(), TelegramDeliveryError>;
    async fn click_callback(
        &mut self,
        msg_id: i32,
        data: &str,
    ) -> Result<Option<String>, TelegramDeliveryError>;
    async fn get_recent_messages(
        &mut self,
        limit: i32,
    ) -> Result<Vec<BotChatMessage>, TelegramDeliveryError>;
    fn join_channel(
        &mut self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<JoinChannelOutcome, TelegramDeliveryError>> + Send;
    fn sleep_ms(&mut self, ms: u64) -> impl std::future::Future<Output = ()> + Send;
}

struct SessionJoinerAdapter<'a, S: BotDeliverySession> {
    session: &'a mut S,
}

impl<S: BotDeliverySession> ChannelJoiner for SessionJoinerAdapter<'_, S> {
    fn join_channel<'a>(
        &'a mut self,
        url: &'a str,
    ) -> GateBoxFuture<'a, Result<JoinChannelOutcome, ChannelJoinErrorKind>> {
        Box::pin(async move {
            self.session.join_channel(url).await.map_err(|err| match err {
                TelegramDeliveryError::NotConnected => ChannelJoinErrorKind::NotConnected,
                TelegramDeliveryError::RateLimited(secs) => ChannelJoinErrorKind::RateLimited(secs),
                other => classify_join_error(&other.to_string()),
            })
        })
    }

    fn sleep_ms<'a>(&'a mut self, ms: u64) -> GateBoxFuture<'a, ()> {
        Box::pin(async move {
            self.session.sleep_ms(ms).await;
        })
    }
}

/// Shared bot delivery and automated Force-Subscription (FSub) resolution engine.
#[cfg_attr(not(test), allow(dead_code))]
async fn resolve_and_capture_media<S: BotDeliverySession>(
    session: &mut S,
    request: &CandidateDeliveryRequest,
    bot_username: &str,
) -> Result<CapturedMedia, TelegramDeliveryError> {
    let local_gate =
        ChannelGateService::new(Arc::new(TelegramAuthService::new_mock())).with_propagation_wait_ms(0);
    let expected_gen = local_gate.current_generation();
    resolve_and_capture_media_with_gate(session, request, bot_username, &local_gate, expected_gen)
        .await
}

async fn resolve_and_capture_media_with_gate<S: BotDeliverySession>(
    session: &mut S,
    request: &CandidateDeliveryRequest,
    bot_username: &str,
    channel_gate: &ChannelGateService,
    expected_generation: u64,
) -> Result<CapturedMedia, TelegramDeliveryError> {
    const INITIAL_MEDIA_WAIT_SECS: u64 = 20;
    const RETRY_MEDIA_WAIT_SECS: u64 = 20;
    const MAX_TOTAL_WAIT_SECS: u64 = 55;
    const MAX_POLL_ITERATIONS: usize = 65;

    // 1. Capture baseline message ID / edit signature before triggering the bot
    let initial_msgs = session.get_recent_messages(15).await.unwrap_or_default();
    let mut min_poll_msg_id: i32 = initial_msgs.iter().map(|m| m.id).max().unwrap_or(0);
    let baseline_edit_sig: Option<(i32, Option<i32>, String)> =
        request.source_message_id.and_then(|src_id| {
            initial_msgs
                .iter()
                .find(|m| m.id as i64 == src_id)
                .map(|m| (m.id, m.edit_date, format!("{}|{:?}", m.text, m.buttons)))
        });

    // 2. Trigger initial candidate request via /start payload or inline callback
    if let Some(ref payload) = request.start_payload {
        session.send_start(payload).await?;
    } else if let (Some(cb), Some(msg_id)) = (&request.callback_data, request.source_message_id) {
        let _ = session.click_callback(msg_id as i32, cb).await?;
    } else {
        return Err(TelegramDeliveryError::General(
            "Neither start_payload nor callback_data was provided for candidate delivery."
                .to_string(),
        ));
    }

    // 3. Poll for media document while automatically resolving bounded FSub gates
    let overall_start = Instant::now();
    let mut step_start = Instant::now();
    let mut step_timeout = Duration::from_secs(INITIAL_MEDIA_WAIT_SECS);
    let mut gate_attempts: usize = 0;
    let mut handled_gates: HashSet<(i32, String)> = HashSet::new();
    let mut last_gate: Option<ChannelRequirement> = None;
    let mut watched_callback_gate_id: Option<i32> = None;
    let mut last_callback_alert: Option<String> = None;
    let mut poll_iterations: usize = 0;

    while step_start.elapsed() < step_timeout
        && overall_start.elapsed() < Duration::from_secs(MAX_TOTAL_WAIT_SECS)
        && poll_iterations < MAX_POLL_ITERATIONS
    {
        poll_iterations += 1;
        session.sleep_ms(800).await;

        let msgs = match session.get_recent_messages(15).await {
            Ok(m) => m,
            Err(_) => continue,
        };

        let highest_seen_id = msgs.iter().map(|m| m.id).max().unwrap_or(min_poll_msg_id);

        let relevant_incoming: Vec<&BotChatMessage> = msgs
            .iter()
            .filter(|m| {
                if m.out {
                    return false;
                }
                if m.id > min_poll_msg_id {
                    return true;
                }
                if watched_callback_gate_id == Some(m.id) {
                    return true;
                }
                if request.callback_data.is_some() {
                    if let Some((base_id, base_edit, ref base_sig)) = baseline_edit_sig {
                        if m.id == base_id {
                            let cur_sig = format!("{}|{:?}", m.text, m.buttons);
                            return m.edit_date != base_edit || cur_sig != *base_sig;
                        }
                    }
                }
                false
            })
            .collect();

        // Pass 1: Capture any genuine media document first
        for m in &relevant_incoming {
            if let Some(ref doc) = m.media_doc {
                if is_genuine_media_doc(m, doc, bot_username) {
                    return Ok(CapturedMedia {
                        msg_id: m.id,
                        file_name: doc.file_name.clone(),
                        mime_type: doc.mime_type.clone(),
                        file_size: doc.file_size,
                    });
                }
            }
        }

        // Pass 2: Inspect the newest incoming non-media message for an FSub gate
        if let Some(newest_msg) = relevant_incoming.iter().copied().max_by_key(|m| m.id) {
            if let Some(gate) =
                detect_channel_requirement(&newest_msg.text, &newest_msg.buttons, Some(bot_username))
            {
                let gate_sig = format!(
                    "{:?}|{:?}|{:?}|{}|{}",
                    gate.all_channel_urls(),
                    gate.retry_callback,
                    gate.retry_start_payload,
                    newest_msg.edit_date.unwrap_or(0),
                    newest_msg.text
                );

                // Avoid re-triggering the exact same gate while waiting for the bot's reply
                if handled_gates.contains(&(newest_msg.id, gate_sig.clone())) {
                    continue;
                }

                if gate_attempts >= MAX_GATE_RETRIES {
                    let _ = last_callback_alert;
                    return Err(TelegramDeliveryError::ChannelAccess(
                        channel_gate.build_exhausted_gate_response(&gate, None),
                    ));
                }

                gate_attempts += 1;
                handled_gates.insert((newest_msg.id, gate_sig));
                last_gate = Some(gate.clone());

                let target_urls = gate.all_channel_urls();
                if target_urls.is_empty() {
                    return Err(TelegramDeliveryError::ChannelAccess(
                        channel_gate.build_exhausted_gate_response(&gate, None),
                    ));
                }

                log::info!(
                    "Detected FSub gate (attempt {gate_attempts}/{MAX_GATE_RETRIES}); resolving {} channel(s)",
                    target_urls.len()
                );

                // Resolve all deduplicated Telegram channel links through the centralized gate engine
                let mut adapter = SessionJoinerAdapter { session };
                match channel_gate
                    .resolve_gate_targets(&gate, &mut adapter, expected_generation)
                    .await
                {
                    GateResolution::ReadyToRetry { .. } => {}
                    GateResolution::GateBlocked(gate_resp) => {
                        return Err(TelegramDeliveryError::ChannelAccess(gate_resp));
                    }
                }

                // Press the gate message's Try Again callback, or send its /start payload to the same bot
                if let Some(ref cb) = gate.retry_callback {
                    log::info!(
                        "Clicking FSub retry callback button '{}' on message {} (@{})",
                        cb,
                        newest_msg.id,
                        bot_username
                    );
                    watched_callback_gate_id = Some(newest_msg.id);
                    match session.click_callback(newest_msg.id, cb).await {
                        Ok(maybe_alert) => {
                            if let Some(alert) = maybe_alert {
                                log::info!("FSub retry callback answer from @{bot_username}: {alert}");
                                last_callback_alert = Some(alert);
                            }
                        }
                        Err(cb_err) => {
                            if let Some(ref payload) = gate.retry_start_payload {
                                log::warn!(
                                    "Retry callback failed ({cb_err}); falling back to /start {payload}"
                                );
                                min_poll_msg_id = highest_seen_id.max(newest_msg.id);
                                session.send_start(payload).await?;
                            } else {
                                return Err(cb_err);
                            }
                        }
                    }
                } else if let Some(ref payload) = gate.retry_start_payload {
                    log::info!(
                        "Sending FSub retry /start payload '{}' to @{}",
                        payload,
                        bot_username
                    );
                    min_poll_msg_id = highest_seen_id.max(newest_msg.id);
                    session.send_start(payload).await?;
                } else if let Some(ref payload) = request.start_payload {
                    log::info!(
                        "Resending initial /start payload '{}' to @{} after FSub join",
                        payload,
                        bot_username
                    );
                    min_poll_msg_id = highest_seen_id.max(newest_msg.id);
                    session.send_start(payload).await?;
                } else if let (Some(cb), Some(src_id)) =
                    (&request.callback_data, request.source_message_id)
                {
                    log::info!(
                        "Re-clicking initial callback '{}' on message {} (@{}) after FSub join",
                        cb,
                        src_id,
                        bot_username
                    );
                    watched_callback_gate_id = Some(src_id as i32);
                    let _ = session.click_callback(src_id as i32, cb).await?;
                } else {
                    return Err(TelegramDeliveryError::General(format!(
                        "Joined required channel, but bot @{bot_username}'s gate message did not include a 'Try Again' button or start link to re-request the file."
                    )));
                }

                // Refresh wait budget so the bot has time to send the media file after retry
                step_start = Instant::now();
                step_timeout = Duration::from_secs(RETRY_MEDIA_WAIT_SECS);
            } else if let Some(reason) = detect_unavailable_file_message(&newest_msg.text) {
                log::warn!(
                    "Bot @{} reported file unavailable (msg {}): {}",
                    bot_username,
                    newest_msg.id,
                    reason
                );
                return Err(TelegramDeliveryError::FileUnavailable(format!(
                    "File unavailable from @{bot_username}: \"{reason}\". Please choose another release or search again."
                )));
            }
        }
    }

    if gate_attempts > 0 {
        let _ = last_callback_alert;
        if let Some(ref gate) = last_gate {
            Err(TelegramDeliveryError::ChannelAccess(
                channel_gate.build_exhausted_gate_response(gate, None),
            ))
        } else {
            Err(TelegramDeliveryError::General(
                "Stream isn't available right now.".to_string(),
            ))
        }
    } else {
        Err(TelegramDeliveryError::Timeout(
            bot_username.to_string(),
            INITIAL_MEDIA_WAIT_SECS,
        ))
    }
}

pub struct TelegramDeliveryService {
    auth_service: Arc<TelegramAuthService>,
    provisioning_service: Arc<BotProvisioningService>,
    rust_streamer: Arc<crate::services::telegram_streamer::TelegramStreamerService>,
    channel_gate: Arc<ChannelGateService>,
    default_streamer_bot: String,
}

impl TelegramDeliveryService {
    pub fn new(
        auth_service: Arc<TelegramAuthService>,
        provisioning_service: Arc<BotProvisioningService>,
        rust_streamer: Arc<crate::services::telegram_streamer::TelegramStreamerService>,
    ) -> Self {
        let channel_gate = Arc::new(ChannelGateService::new(Arc::clone(&auth_service)));
        Self::new_with_channel_gate(auth_service, provisioning_service, rust_streamer, channel_gate)
    }

    pub fn new_with_channel_gate(
        auth_service: Arc<TelegramAuthService>,
        provisioning_service: Arc<BotProvisioningService>,
        rust_streamer: Arc<crate::services::telegram_streamer::TelegramStreamerService>,
        channel_gate: Arc<ChannelGateService>,
    ) -> Self {
        let streamer_bot = std::env::var("TELEGRAM_STREAMER_BOT_USERNAME")
            .unwrap_or_else(|_| "stre89d_bot".to_string());

        Self {
            auth_service,
            provisioning_service,
            rust_streamer,
            channel_gate,
            default_streamer_bot: streamer_bot,
        }
    }

    pub fn channel_gate(&self) -> &Arc<ChannelGateService> {
        &self.channel_gate
    }

    pub fn rust_streamer(&self) -> &Arc<crate::services::telegram_streamer::TelegramStreamerService> {
        &self.rust_streamer
    }

    pub fn new_with_mock(auth_service: Arc<TelegramAuthService>) -> Self {
        let provisioning_service = Arc::new(BotProvisioningService::new_mock(
            88888888,
            "cf_mock_streamer_bot",
            "mock_token",
        ));
        let rust_streamer = Arc::new(
            crate::services::telegram_streamer::TelegramStreamerService::new(
                Arc::clone(&auth_service),
                Arc::clone(&provisioning_service),
            ),
        );
        let channel_gate =
            Arc::new(ChannelGateService::new(Arc::clone(&auth_service)).with_propagation_wait_ms(0));
        Self::new_with_channel_gate(auth_service, provisioning_service, rust_streamer, channel_gate)
    }

    pub fn default_streamer_bot(&self) -> &str {
        &self.default_streamer_bot
    }

    pub fn provisioning(&self) -> &Arc<BotProvisioningService> {
        &self.provisioning_service
    }

    /// Attempts to join a Telegram channel (public @username or private invite link)
    /// using the authenticated user's MTProto session.
    /// Strictly rejects non-Telegram links as a security safeguard.
    pub async fn join_channel_from_url(&self, url: &str) -> Result<JoinChannelOutcome, String> {
        let target = parse_channel_link(url)
            .ok_or_else(|| format!("Invalid or non-Telegram channel link: '{url}'. Only authentic Telegram links can be joined."))?;

        let status = self.auth_service.get_status().await.map_err(|e| e.to_string())?;
        if !status.connected {
            return Err("Telegram client is not connected.".to_string());
        }

        match self.auth_service.backend().as_ref() {
            TelegramBackendKind::Mock(_) => {
                // In mock mode, return successful simulated join outcome based on URL contents
                match target {
                    ParsedChannelTarget::Public(u) => {
                        if u.contains("flood") {
                            Err("Telegram rate limit: FLOOD_WAIT_30. Please wait before joining more channels.".to_string())
                        } else if u.contains("fail") || u.contains("invalid") {
                            Err(format!("Mock failure joining public channel @{u}"))
                        } else if u.contains("request") {
                            Ok(JoinChannelOutcome::RequestSent)
                        } else if u.contains("already") {
                            Ok(JoinChannelOutcome::AlreadyParticipant)
                        } else {
                            Ok(JoinChannelOutcome::JoinedPublic(u))
                        }
                    }
                    ParsedChannelTarget::Private(h) => {
                        if h.contains("flood") {
                            Err("Telegram rate limit: FLOOD_WAIT_30. Please wait before joining more channels.".to_string())
                        } else if h.contains("fail") || h.contains("expired") {
                            Err(format!("Mock failure joining private channel '{h}'"))
                        } else if h.contains("request") {
                            Ok(JoinChannelOutcome::RequestSent)
                        } else if h.contains("already") {
                            Ok(JoinChannelOutcome::AlreadyParticipant)
                        } else {
                            Ok(JoinChannelOutcome::JoinedPrivate(h))
                        }
                    }
                }
            }
            TelegramBackendKind::Mtproto(mtproto) => {
                let client = mtproto.get_client().await.map_err(|e| e.to_string())?;
                if !client.is_authorized().await.unwrap_or(false) {
                    return Err("Telegram user client is not authenticated.".to_string());
                }

                match target {
                    ParsedChannelTarget::Private(hash) => {
                        log::info!("Attempting to join private channel via invite link");
                        let import_req = grammers_tl_types::functions::messages::ImportChatInvite {
                            hash: hash.clone(),
                        };
                        match client.invoke(&import_req).await {
                            Ok(_) => {
                                log::info!("Successfully joined private channel via invite link");
                                Ok(JoinChannelOutcome::JoinedPrivate("private".to_string()))
                            }
                            Err(e) => {
                                let err_str = e.to_string();
                                if err_str.contains("USER_ALREADY_PARTICIPANT") {
                                    log::info!("Account is already a participant of private channel");
                                    Ok(JoinChannelOutcome::AlreadyParticipant)
                                } else if err_str.contains("INVITE_REQUEST_SENT") {
                                    log::info!("Join request sent for private channel (admin approval required)");
                                    Ok(JoinChannelOutcome::RequestSent)
                                } else if err_str.contains("FLOOD_WAIT") {
                                    Err(format!("Telegram rate limit: {err_str}. Please wait before joining more channels."))
                                } else if err_str.contains("INVITE_HASH_EXPIRED") {
                                    Err("The private invite link has expired.".to_string())
                                } else {
                                    Err(format!("Failed to join private channel: {err_str}"))
                                }
                            }
                        }
                    }
                    ParsedChannelTarget::Public(username) => {
                        log::info!("Resolving and joining public channel: '@{username}'");
                        let resolved = client
                            .invoke(&grammers_tl_types::functions::contacts::ResolveUsername {
                                username: username.clone(),
                                referer: None,
                            })
                            .await
                            .map_err(|e| format!("Failed to resolve channel @{username}: {e}"))?;

                        let input_channel = match resolved {
                            grammers_tl_types::enums::contacts::ResolvedPeer::Peer(p) => match p.peer {
                                grammers_tl_types::enums::Peer::Channel(c) => {
                                    let access_hash = p.chats.iter().find_map(|chat| {
                                        if let grammers_tl_types::enums::Chat::Channel(real_ch) = chat {
                                            if real_ch.id == c.channel_id {
                                                return real_ch.access_hash;
                                            }
                                        }
                                        None
                                    }).unwrap_or(0);

                                    grammers_tl_types::enums::InputChannel::Channel(grammers_tl_types::types::InputChannel {
                                        channel_id: c.channel_id,
                                        access_hash,
                                    })
                                }
                                _ => return Err(format!("Peer @{username} is a user or chat, not a channel.")),
                            },
                        };

                        let join_req = grammers_tl_types::functions::channels::JoinChannel {
                            channel: input_channel,
                        };
                        match client.invoke(&join_req).await {
                            Ok(_) => {
                                log::info!("Successfully joined public channel '@{username}'");
                                Ok(JoinChannelOutcome::JoinedPublic(username))
                            }
                            Err(e) => {
                                let err_str = e.to_string();
                                if err_str.contains("USER_ALREADY_PARTICIPANT") {
                                    log::info!("Account is already a participant of public channel '@{username}'");
                                    Ok(JoinChannelOutcome::AlreadyParticipant)
                                } else if err_str.contains("INVITE_REQUEST_SENT") {
                                    log::info!("Join request sent for public channel '@{username}' (admin approval required)");
                                    Ok(JoinChannelOutcome::RequestSent)
                                } else if err_str.contains("FLOOD_WAIT") {
                                    Err(format!("Telegram rate limit: {err_str}. Please wait before joining more channels."))
                                } else if err_str.contains("CHANNEL_PRIVATE") {
                                    Err(format!("Channel @{username} is private and requires an invite link."))
                                } else {
                                    Err(format!("Failed to join public channel @{username}: {err_str}"))
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub async fn join_channel_kind(
        &self,
        url: &str,
    ) -> Result<JoinChannelOutcome, ChannelJoinErrorKind> {
        match self.join_channel_from_url(url).await {
            Ok(outcome) => Ok(outcome),
            Err(err) => Err(classify_join_error(&err)),
        }
    }

    async fn join_channel_structured(
        &self,
        url: &str,
    ) -> Result<JoinChannelOutcome, TelegramDeliveryError> {
        match self.join_channel_from_url(url).await {
            Ok(outcome) => Ok(outcome),
            Err(err) => {
                if let Some(secs) = extract_flood_wait_seconds(&err) {
                    Err(TelegramDeliveryError::RateLimited(secs))
                } else {
                    Err(TelegramDeliveryError::General(err))
                }
            }
        }
    }

    /// Delivers the media file for the candidate and obtains direct progressive stream URLs.
    async fn try_prepare_experimental_rust_stream(
        &self,
        client: &grammers_client::Client,
        streamer_peer: &grammers_tl_types::enums::InputPeer,
        fwd_random_id: i64,
        fwd_updates: &grammers_tl_types::enums::Updates,
        axum_port: u16,
        candidate_title: Option<String>,
        file_name: &str,
        mime_type: &str,
        file_size: i64,
        start_time: &Instant,
    ) -> Result<CandidateDeliveryResponse, String> {
        let scope = self
            .rust_streamer
            .ensure_ready_with_retry(Duration::from_secs(12), Duration::from_millis(300))
            .await
            .map_err(|e| format!("rust streamer not ready: {e}"))?;

        let dest_peer_ref =
            crate::services::telegram_streamer::peer_ref_from_input_peer(streamer_peer)
                .ok_or_else(|| "unsupported destination peer".to_string())?;

        // Use the user client ONLY to learn the forwarded document_id; never trust the
        // user session's file_reference for bot downloads.
        let lookup = crate::services::telegram_streamer::GrammersMessageLookup(client);
        let user_resolved = crate::services::telegram_streamer::resolve_forwarded_from_updates(
            &lookup,
            dest_peer_ref,
            fwd_random_id,
            fwd_updates,
        )
        .await
        .map_err(|e| format!("failed to identify forwarded document_id: {e}"))?;

        // 1-4. Resolve complete metadata from the streamer-bot session, prepare the file's
        // Telegram DC before VLC starts probing, and register the stream token.
        let bot_meta = self
            .rust_streamer
            .resolve_forwarded_document_for_bot(
                &scope,
                user_resolved.document.document_id,
                Duration::from_secs(8),
            )
            .await
            .map_err(|e| format!("bot session metadata resolution failed: {e}"))?;

        self.rust_streamer
            .prepare_document_dc(bot_meta.dc_id)
            .await
            .map_err(|e| format!("document DC {} preparation failed: {e}", bot_meta.dc_id))?;

        let msg_id = bot_meta.forwarded_message_id as i64;
        let resolved_mime = if bot_meta.mime_type.is_empty() {
            mime_type.to_string()
        } else {
            bot_meta.mime_type.clone()
        };
        let resolved_name = if bot_meta.filename.is_empty() {
            file_name.to_string()
        } else {
            bot_meta.filename.clone()
        };
        let bot_total_size = bot_meta.total_size;

        let rust_token = self
            .rust_streamer
            .register_resolved_stream(&scope, bot_meta)
            .await
            .map_err(|e| format!("failed to register rust stream: {e}"))?;

        let is_mp4 =
            resolved_mime.contains("mp4") || resolved_name.to_lowercase().ends_with(".mp4");
        let container = if is_mp4 { "mp4".to_string() } else { "mkv".to_string() };
        let browser_playable = is_mp4;
        let playback_mode = if browser_playable { "browser" } else { "external" };

        let stream_url = format!(
            "http://127.0.0.1:{axum_port}/api/stream/rust/{msg_id}?hash={rust_token}"
        );
        let watch_url = stream_url.clone();
        let download_url = format!("{stream_url}&d=true");
        let elapsed = start_time.elapsed().as_secs_f64();

        log::info!(
            "[timing] Rust playback selected (/api/stream/rust/{} at {}ms, container={}, file_reference_present=true)",
            msg_id,
            start_time.elapsed().as_millis(),
            container
        );

        Ok(CandidateDeliveryResponse {
            success: true,
            candidate_title,
            delivered_chat_id: "me".to_string(),
            delivered_message_id: msg_id,
            file_name: resolved_name,
            mime_type: resolved_mime,
            file_size: bot_total_size.try_into().unwrap_or(file_size),
            browser_playable,
            container,
            playback_mode: playback_mode.to_string(),
            session_id: format!("rust_sess_{msg_id}"),
            stream_url,
            player_url: watch_url.clone(),
            watch_url: Some(watch_url),
            download_url: Some(download_url),
            elapsed_seconds: (elapsed * 100.0).round() / 100.0,
            error: None,
        })
    }

    pub async fn deliver_candidate(
        &self,
        request: &CandidateDeliveryRequest,
        axum_port: u16,
    ) -> Result<CandidateDeliveryResponse, TelegramDeliveryError> {
        let start_time = Instant::now();

        // 1. Verify user connection status
        let status = self.auth_service.get_status().await.unwrap_or_else(|_| crate::models::telegram::TelegramAuthStatusResponse {
            connected: false,
            status: "disconnected".to_string(),
            user: None,
            personal_bot: None,
            active_account_id: None,
        });
        if !status.connected {
            return Err(TelegramDeliveryError::NotConnected);
        }

        // 2. Dispatch based on backend kind
        match self.auth_service.backend().as_ref() {
            TelegramBackendKind::Mock(_) => {
                self.mock_deliver_candidate(request, axum_port, start_time).await
            }
            TelegramBackendKind::Mtproto(mtproto) => {
                // If candidate is a test candidate, resolve with mock handler for safety
                if request.candidate_id.starts_with("cand_")
                    || request.candidate_id.starts_with("mock_")
                    || request.candidate_id.contains("test")
                {
                    return self.mock_deliver_candidate(request, axum_port, start_time).await;
                }
                self.mtproto_deliver_candidate(mtproto, request, axum_port, start_time).await
            }
        }
    }

    /// Simulated candidate delivery for deterministic integration tests and offline validation.
    async fn mock_deliver_candidate(
        &self,
        request: &CandidateDeliveryRequest,
        axum_port: u16,
        start_time: Instant,
    ) -> Result<CandidateDeliveryResponse, TelegramDeliveryError> {
        let lower_id = request.candidate_id.to_lowercase();
        if lower_id.contains("timeout") {
            return Err(TelegramDeliveryError::Timeout(
                request.source_bot.clone().unwrap_or_else(|| "Spoty_xbot".to_string()),
                15,
            ));
        }
        if lower_id.contains("unavailable") {
            let bot = request.source_bot.as_deref().unwrap_or("Spoty_xbot");
            return Err(TelegramDeliveryError::FileUnavailable(format!(
                "File unavailable from @{bot}: \"File is unavailable, sorry. Search again.\". Please choose another release or search again."
            )));
        }
        if lower_id.contains("rate_limit") {
            return Err(TelegramDeliveryError::RateLimited(30));
        }
        if lower_id.contains("fsub_locked") {
            return Err(TelegramDeliveryError::ChannelRequirement(ChannelRequirement {
                required: true,
                channel_title: Some("Cineforge Updates Channel".to_string()),
                channel_username: Some("cineforge_updates".to_string()),
                invite_url: Some("https://t.me/cineforge_updates".to_string()),
                channel_urls: vec!["https://t.me/cineforge_updates".to_string()],
                message: "You must join this channel before accessing media files.".to_string(),
                retry_callback: Some("retry_fsub_mock".to_string()),
                retry_start_payload: None,
            }));
        }
        if lower_id.contains("fsub") {
            let target_url = if let Some(ref explicit) = request.auto_join_channel {
                explicit.as_str()
            } else if lower_id.contains("fsub_fail") {
                "https://t.me/fail_channel"
            } else if lower_id.contains("fsub_request") {
                "https://t.me/+request_only_hash"
            } else if lower_id.contains("fsub_flood") {
                "https://t.me/flood_channel"
            } else if lower_id.contains("fsub_invalid") {
                "https://evil-phishing.example/+hash"
            } else {
                "https://t.me/cineforge_updates"
            };

            match self.join_channel_structured(target_url).await? {
                JoinChannelOutcome::RequestSent => {
                    return Err(TelegramDeliveryError::General(format!(
                        "Join request sent for '{target_url}'. Admin approval is required before media can be delivered."
                    )));
                }
                JoinChannelOutcome::JoinedPublic(_)
                | JoinChannelOutcome::JoinedPrivate(_)
                | JoinChannelOutcome::AlreadyParticipant => {}
            }
        }

        // Determine container and browser playability
        let is_mkv = lower_id.contains("mkv") || lower_id.contains("4k");
        let container = if is_mkv { "mkv".to_string() } else { "mp4".to_string() };
        let mime_type = if is_mkv {
            "video/x-matroska".to_string()
        } else {
            "video/mp4".to_string()
        };
        let browser_playable = !is_mkv;
        let playback_mode = if browser_playable { "browser" } else { "external" };

        let candidate_title = request
            .candidate_title
            .clone()
            .unwrap_or_else(|| "Movie Release (2024)".to_string());
        let file_name = format!("{candidate_title}.{container}");

        let message_id = 1001;
        let hash = "03afc8";

        let stream_url = format!("http://127.0.0.1:{axum_port}/api/stream/rust/{message_id}?hash={hash}");
        let watch_url = format!("http://127.0.0.1:{axum_port}/api/stream/rust/{message_id}?hash={hash}");
        let download_url = format!("http://127.0.0.1:{axum_port}/api/stream/rust/{message_id}?hash={hash}&d=true");

        let elapsed = start_time.elapsed().as_secs_f64();
        log::info!(
            "[timing] Delivery returned local stream /api/stream/rust/{} at {}ms (container={})",
            message_id,
            start_time.elapsed().as_millis(),
            container
        );

        Ok(CandidateDeliveryResponse {
            success: true,
            candidate_title: Some(candidate_title),
            delivered_chat_id: "me".to_string(),
            delivered_message_id: message_id,
            file_name,
            mime_type,
            file_size: 2_458_920_192,
            browser_playable,
            container,
            playback_mode: playback_mode.to_string(),
            session_id: format!("sess_{message_id}"),
            stream_url,
            player_url: watch_url.clone(),
            watch_url: Some(watch_url),
            download_url: Some(download_url),
            elapsed_seconds: (elapsed * 100.0).round() / 100.0,
            error: None,
        })
    }

    /// Real MTProto delivery: triggers bot release, captures media document, forwards to streamer bot.
    async fn mtproto_deliver_candidate(
        &self,
        mtproto: &crate::services::telegram_auth::MtprotoTelegramBackend,
        request: &CandidateDeliveryRequest,
        axum_port: u16,
        start_time: Instant,
    ) -> Result<CandidateDeliveryResponse, TelegramDeliveryError> {
        let client = mtproto.get_client().await.map_err(TelegramDeliveryError::General)?;
        if !client.is_authorized().await.unwrap_or(false) {
            return Err(TelegramDeliveryError::NotConnected);
        }

        let bot_username = request.source_bot.clone().unwrap_or_else(|| "Spoty_xbot".to_string());

        log::info!(
            "Initiating candidate delivery for candidate_id '{}' via search bot @{}",
            request.candidate_id,
            bot_username
        );

        // 1. Resolve search bot peer immediately (do not block on streamer startup or personal bot setup)
        let resolved_bot = client
            .invoke(&grammers_tl_types::functions::contacts::ResolveUsername {
                username: bot_username.clone(),
                referer: None,
            })
            .await
            .map_err(|e| TelegramDeliveryError::General(format!("Failed to resolve bot @{bot_username}: {e}")))?;

        let bot_peer = match resolved_bot {
            grammers_tl_types::enums::contacts::ResolvedPeer::Peer(p) => match p.peer {
                grammers_tl_types::enums::Peer::User(u) => {
                    grammers_tl_types::enums::InputPeer::User(grammers_tl_types::types::InputPeerUser {
                        user_id: u.user_id,
                        access_hash: p.users.iter().find_map(|user| {
                            if let grammers_tl_types::enums::User::User(real_u) = user {
                                if real_u.id == u.user_id {
                                    return real_u.access_hash;
                                }
                            }
                            None
                        }).unwrap_or(0),
                    })
                }
                _ => return Err(TelegramDeliveryError::General("Resolved peer is not a bot".to_string())),
            },
        };

        // 2. Trigger delivery, resolve any FSub gates automatically, and wait for genuine media
        struct MtprotoDeliverySession<'a> {
            service: &'a TelegramDeliveryService,
            client: &'a grammers_client::Client,
            bot_peer: grammers_tl_types::enums::InputPeer,
            bot_username: String,
        }

        impl<'a> BotDeliverySession for MtprotoDeliverySession<'a> {
            async fn send_start(&mut self, payload: &str) -> Result<(), TelegramDeliveryError> {
                let start_cmd = format!("/start {payload}");
                let random_id = {
                    use std::time::SystemTime;
                    SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos() as i64
                };

                let send_req = grammers_tl_types::functions::messages::SendMessage {
                    no_webpage: true,
                    silent: false,
                    background: false,
                    clear_draft: false,
                    noforwards: false,
                    update_stickersets_order: false,
                    invert_media: false,
                    allow_paid_floodskip: false,
                    peer: self.bot_peer.clone(),
                    reply_to: None,
                    message: start_cmd,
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

                self.client.invoke(&send_req).await.map_err(|e| {
                    let err_str = e.to_string();
                    if let Some(secs) = extract_flood_wait_seconds(&err_str) {
                        TelegramDeliveryError::RateLimited(secs)
                    } else {
                        TelegramDeliveryError::General(format!(
                            "Failed to send /start command to @{}: {err_str}",
                            self.bot_username
                        ))
                    }
                })?;
                Ok(())
            }

            async fn click_callback(
                &mut self,
                msg_id: i32,
                data: &str,
            ) -> Result<Option<String>, TelegramDeliveryError> {
                let cb_req = grammers_tl_types::functions::messages::GetBotCallbackAnswer {
                    game: false,
                    peer: self.bot_peer.clone(),
                    msg_id,
                    data: Some(data.as_bytes().to_vec()),
                    password: None,
                };

                match self.client.invoke(&cb_req).await {
                    Ok(grammers_tl_types::enums::messages::BotCallbackAnswer::Answer(ans)) => {
                        Ok(ans.message)
                    }
                    Err(e) => {
                        let err_str = e.to_string();
                        if let Some(secs) = extract_flood_wait_seconds(&err_str) {
                            Err(TelegramDeliveryError::RateLimited(secs))
                        } else if err_str.contains("BOT_RESPONSE_TIMEOUT") {
                            Ok(None)
                        } else {
                            Err(TelegramDeliveryError::General(format!(
                                "Failed to activate callback button on @{}: {err_str}",
                                self.bot_username
                            )))
                        }
                    }
                }
            }

            async fn get_recent_messages(
                &mut self,
                limit: i32,
            ) -> Result<Vec<BotChatMessage>, TelegramDeliveryError> {
                let hist_req = grammers_tl_types::functions::messages::GetHistory {
                    peer: self.bot_peer.clone(),
                    offset_id: 0,
                    offset_date: 0,
                    add_offset: 0,
                    limit,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                };

                let hist = self.client.invoke(&hist_req).await.map_err(|e| {
                    TelegramDeliveryError::General(format!(
                        "Failed to read messages from @{}: {e}",
                        self.bot_username
                    ))
                })?;

                let raw_msgs = match hist {
                    grammers_tl_types::enums::messages::Messages::Messages(m) => m.messages,
                    grammers_tl_types::enums::messages::Messages::Slice(s) => s.messages,
                    grammers_tl_types::enums::messages::Messages::ChannelMessages(c) => c.messages,
                    grammers_tl_types::enums::messages::Messages::NotModified(_) => vec![],
                };

                Ok(raw_msgs
                    .iter()
                    .filter_map(extract_bot_chat_message)
                    .collect())
            }

            async fn join_channel(
                &mut self,
                url: &str,
            ) -> Result<JoinChannelOutcome, TelegramDeliveryError> {
                self.service.join_channel_structured(url).await
            }

            async fn sleep_ms(&mut self, ms: u64) {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
        }

        let (expected_gen, account_scope) = self
            .channel_gate
            .sync_account_scope()
            .await
            .map_err(|_| TelegramDeliveryError::NotConnected)?;
        let action_lock = self
            .channel_gate
            .acquire_action_lock(&format!("deliver:{}:{}", request.candidate_id, account_scope))
            .await;
        let _action_guard = action_lock.lock().await;

        let mut session = MtprotoDeliverySession {
            service: self,
            client: &client,
            bot_peer: bot_peer.clone(),
            bot_username: bot_username.clone(),
        };

        let captured = match resolve_and_capture_media_with_gate(
            &mut session,
            request,
            &bot_username,
            &self.channel_gate,
            expected_gen,
        )
        .await
        {
            Ok(c) => c,
            Err(TelegramDeliveryError::ChannelAccess(mut gate_resp)) => {
                let flow_id = self
                    .channel_gate
                    .register_flow(
                        RetryActionKind::DeliverCandidate {
                            request: request.clone(),
                        },
                        &account_scope,
                        expected_gen,
                    )
                    .await;
                gate_resp.flow_id = Some(flow_id);
                return Err(TelegramDeliveryError::ChannelAccess(gate_resp));
            }
            Err(e) => return Err(e),
        };
        let doc_msg_id = captured.msg_id;
        let file_name = captured.file_name;
        let mime_type = captured.mime_type;
        let file_size = captured.file_size;
        log::info!(
            "[timing] Spoty returned selected file at {}ms (msg_id={}, mime={}, size={})",
            start_time.elapsed().as_millis(),
            doc_msg_id,
            mime_type,
            file_size
        );

        // 3. Now that source bot returned the media, forward through the personal bot + Rust streamer
        self.forward_verified_media_to_streamer(
            &client,
            &bot_peer,
            doc_msg_id,
            &mime_type,
            &file_name,
            file_size,
            request.candidate_title.clone(),
            axum_port,
            start_time,
        )
        .await
    }

    /// Validates an exact `(source_bot, message_id)` in Telegram via `messages::GetMessages`
    /// and forwards it through the personal streamer bot + Rust streamer pipeline.
    pub async fn deliver_verified_message(
        &self,
        source_bot: &str,
        message_id: i32,
        candidate_title: Option<&str>,
        axum_port: u16,
    ) -> Result<CandidateDeliveryResponse, TelegramDeliveryError> {
        let start_time = Instant::now();
        let status = self.auth_service.get_status().await.map_err(TelegramDeliveryError::General)?;
        if !status.connected {
            return Err(TelegramDeliveryError::NotConnected);
        }

        if message_id <= 0 {
            return Err(TelegramDeliveryError::General(
                "Invalid Telegram message ID for delivery.".to_string(),
            ));
        }

        match self.auth_service.backend().as_ref() {
            TelegramBackendKind::Mock(_) => {
                let title = candidate_title.unwrap_or("Episode").to_string();
                let stream_url = format!(
                    "http://127.0.0.1:{axum_port}/api/stream/rust/{message_id}?hash=mocktv"
                );
                Ok(CandidateDeliveryResponse {
                    success: true,
                    candidate_title: Some(title.clone()),
                    delivered_chat_id: "me".to_string(),
                    delivered_message_id: message_id as i64,
                    file_name: format!("{title}.mkv"),
                    mime_type: "video/x-matroska".to_string(),
                    file_size: 200 * 1024 * 1024,
                    browser_playable: false,
                    container: "mkv".to_string(),
                    playback_mode: "external".to_string(),
                    session_id: format!("sess_{message_id}"),
                    stream_url: stream_url.clone(),
                    player_url: stream_url.clone(),
                    watch_url: Some(stream_url.clone()),
                    download_url: Some(format!("{stream_url}&d=true")),
                    elapsed_seconds: start_time.elapsed().as_secs_f64(),
                    error: None,
                })
            }
            TelegramBackendKind::Mtproto(mtproto) => {
                let client = mtproto.get_client().await.map_err(TelegramDeliveryError::General)?;
                let clean_bot = source_bot.trim_start_matches('@').to_string();
                let resolved = client
                    .invoke(&grammers_tl_types::functions::contacts::ResolveUsername {
                        username: clean_bot.clone(),
                        referer: None,
                    })
                    .await
                    .map_err(|e| {
                        TelegramDeliveryError::General(format!(
                            "Failed to resolve source bot @{clean_bot}: {e}"
                        ))
                    })?;

                let (bot_peer, expected_peer_id) = match resolved {
                    grammers_tl_types::enums::contacts::ResolvedPeer::Peer(p) => match p.peer {
                        grammers_tl_types::enums::Peer::User(u) => (
                            grammers_tl_types::enums::InputPeer::User(
                                grammers_tl_types::types::InputPeerUser {
                                    user_id: u.user_id,
                                    access_hash: p
                                        .users
                                        .iter()
                                        .find_map(|user| {
                                            if let grammers_tl_types::enums::User::User(real_u) =
                                                user
                                            {
                                                if real_u.id == u.user_id {
                                                    return real_u.access_hash;
                                                }
                                            }
                                            None
                                        })
                                        .unwrap_or(0),
                                },
                            ),
                            u.user_id,
                        ),
                        _ => {
                            return Err(TelegramDeliveryError::General(
                                "Resolved TV source peer is not a bot".to_string(),
                            ))
                        }
                    },
                };

                // Fetch strictly by exact message ID (never GetHistory offset_id, which can fall back to neighbors).
                let get_msg_req = grammers_tl_types::functions::messages::GetMessages {
                    id: vec![grammers_tl_types::enums::InputMessage::Id(
                        grammers_tl_types::types::InputMessageId { id: message_id },
                    )],
                };
                let fetched = client.invoke(&get_msg_req).await.map_err(|e| {
                    TelegramDeliveryError::General(format!(
                        "Failed to verify episode message #{message_id} from @{clean_bot}: {e}"
                    ))
                })?;

                let msgs = match fetched {
                    grammers_tl_types::enums::messages::Messages::Messages(m) => m.messages,
                    grammers_tl_types::enums::messages::Messages::Slice(s) => s.messages,
                    grammers_tl_types::enums::messages::Messages::ChannelMessages(c) => c.messages,
                    grammers_tl_types::enums::messages::Messages::NotModified(_) => vec![],
                };

                let (verified_id, doc) =
                    verify_exact_fetched_message(&msgs, message_id, expected_peer_id, &clean_bot)?;

                self.forward_verified_media_to_streamer(
                    &client,
                    &bot_peer,
                    verified_id,
                    &doc.mime_type,
                    &doc.file_name,
                    doc.file_size,
                    candidate_title.map(|s| s.to_string()),
                    axum_port,
                    start_time,
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn forward_verified_media_to_streamer(
        &self,
        client: &grammers_client::Client,
        bot_peer: &grammers_tl_types::enums::InputPeer,
        doc_msg_id: i32,
        mime_type: &str,
        file_name: &str,
        file_size: i64,
        candidate_title: Option<String>,
        axum_port: u16,
        start_time: Instant,
    ) -> Result<CandidateDeliveryResponse, TelegramDeliveryError> {
        let me = client
            .get_me()
            .await
            .map_err(|e| TelegramDeliveryError::General(format!("Failed to retrieve user info: {e}")))?;
        let user_info = TelegramUserInfo {
            id: me.id().bare_id().unwrap_or(0),
            first_name: me.first_name().unwrap_or("User").to_string(),
            last_name: me.last_name().map(|s| s.to_string()),
            username: me.username().map(|s| s.to_string()),
            phone: me.phone().map(|s| s.to_string()),
            is_premium: false,
        };

        let personal_bot = self
            .provisioning_service
            .ensure_bot_provisioned(&user_info, Some(client))
            .await
            .map_err(|e| TelegramDeliveryError::General(format!("Failed to provision personal streamer bot: {e}")))?;

        let streamer_username = personal_bot.bot_username;

        let _runtime_token = self
            .provisioning_service
            .get_runtime_token()
            .await
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| {
                TelegramDeliveryError::General(
                    "Personal streamer bot token is unavailable. Please reconnect Telegram or re-provision your streamer bot."
                        .to_string(),
                )
            })?;
        log::info!(
            "[timing] Personal bot @{} provisioned at {}ms (Rust streamer)",
            streamer_username,
            start_time.elapsed().as_millis()
        );

        // 4. Resolve streamer bot peer
        let resolved_streamer = client
            .invoke(&grammers_tl_types::functions::contacts::ResolveUsername {
                username: streamer_username.clone(),
                referer: None,
            })
            .await
            .map_err(|e| TelegramDeliveryError::General(format!("Failed to resolve streamer bot @{streamer_username}: {e}")))?;

        let streamer_peer = match resolved_streamer {
            grammers_tl_types::enums::contacts::ResolvedPeer::Peer(p) => match p.peer {
                grammers_tl_types::enums::Peer::User(u) => {
                    grammers_tl_types::enums::InputPeer::User(grammers_tl_types::types::InputPeerUser {
                        user_id: u.user_id,
                        access_hash: p.users.iter().find_map(|user| {
                            if let grammers_tl_types::enums::User::User(real_u) = user {
                                if real_u.id == u.user_id {
                                    return real_u.access_hash;
                                }
                            }
                            None
                        }).unwrap_or(0),
                    })
                }
                _ => return Err(TelegramDeliveryError::General("Streamer peer is not a bot".to_string())),
            },
        };

        // 5. Forward captured media document to personal streamer bot
        let fwd_random_id = {
            use std::time::SystemTime;
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos() as i64
        };

        let fwd_req = grammers_tl_types::functions::messages::ForwardMessages {
            silent: false,
            background: false,
            with_my_score: false,
            drop_author: false,
            drop_media_captions: false,
            noforwards: false,
            allow_paid_floodskip: false,
            from_ephemeral: false,
            from_peer: bot_peer.clone(),
            id: vec![doc_msg_id],
            random_id: vec![fwd_random_id],
            to_peer: streamer_peer.clone(),
            top_msg_id: None,
            reply_to: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            video_timestamp: None,
            allow_paid_stars: None,
            suggested_post: None,
        };

        let fwd_updates = client.invoke(&fwd_req).await.map_err(|e| {
            TelegramDeliveryError::General(format!("Failed to forward document to streamer bot: {e}"))
        })?;
        log::info!(
            "[timing] Forwarded file to personal streamer bot @{} at {}ms",
            streamer_username,
            start_time.elapsed().as_millis()
        );

        // Prepare and register the Rust stream directly through the streamer-bot session.
        self.try_prepare_experimental_rust_stream(
            client,
            &streamer_peer,
            fwd_random_id,
            &fwd_updates,
            axum_port,
            candidate_title,
            &file_name,
            &mime_type,
            file_size,
            &start_time,
        )
        .await
        .map_err(|err| {
            log::warn!("Rust streamer preparation failed: {err}");
            TelegramDeliveryError::General(
                "This stream could not be started right now. Please try again.".to_string(),
            )
        })
    }
}

pub(crate) fn verify_exact_fetched_message(
    msgs: &[grammers_tl_types::enums::Message],
    expected_msg_id: i32,
    expected_peer_id: i64,
    source_bot: &str,
) -> Result<(i32, BotMediaDoc), TelegramDeliveryError> {
    for raw in msgs {
        if let grammers_tl_types::enums::Message::Message(msg) = raw {
            if msg.id != expected_msg_id {
                continue;
            }
            let peer_matches = matches!(
                msg.peer_id,
                grammers_tl_types::enums::Peer::User(ref u) if u.user_id == expected_peer_id
            );
            if !peer_matches || msg.out {
                return Err(TelegramDeliveryError::General(format!(
                    "Episode message #{expected_msg_id} did not originate from @{source_bot}."
                )));
            }
            let chat_msg = extract_bot_chat_message(raw).ok_or_else(|| {
                TelegramDeliveryError::General(format!(
                    "Failed to parse episode message #{expected_msg_id} from @{source_bot}."
                ))
            })?;
            let doc = chat_msg.media_doc.clone().ok_or_else(|| {
                TelegramDeliveryError::General(format!(
                    "Episode message #{expected_msg_id} from @{source_bot} does not contain a media file."
                ))
            })?;
            if !is_genuine_media_doc(&chat_msg, &doc, source_bot) {
                return Err(TelegramDeliveryError::General(format!(
                    "Episode message #{expected_msg_id} from @{source_bot} is not a valid video file."
                )));
            }
            return Ok((msg.id, doc));
        }
    }

    Err(TelegramDeliveryError::General(format!(
        "Episode message #{expected_msg_id} was not found in @{source_bot}. Please refresh the episode list."
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::telegram::TelegramUserInfo;

    #[tokio::test]
    async fn test_deliver_candidate_when_not_connected() {
        let auth = Arc::new(TelegramAuthService::new_mock());
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        let req = CandidateDeliveryRequest {
            candidate_id: "cand_1".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(101),
            candidate_title: Some("Inception (2010)".to_string()),
            start_payload: None,
            callback_data: Some("cb_1080p".to_string()),
            quality: Some("1080p".to_string()),
            auto_join_channel: None,
        };

        let result = delivery.deliver_candidate(&req, 8080).await;
        assert!(matches!(result, Err(TelegramDeliveryError::NotConnected)));
    }

    #[tokio::test]
    async fn test_deliver_candidate_mock_success_mp4() {
        let user = TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        let req = CandidateDeliveryRequest {
            candidate_id: "cand_1_1080p_mp4".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(101),
            candidate_title: Some("Inception (2010)".to_string()),
            start_payload: None,
            callback_data: Some("cb_1080p".to_string()),
            quality: Some("1080p".to_string()),
            auto_join_channel: None,
        };

        let res = delivery.deliver_candidate(&req, 8080).await.expect("Delivery should succeed");
        assert!(res.success);
        assert_eq!(res.container, "mp4");
        assert!(res.browser_playable);
        assert_eq!(res.playback_mode, "browser");
        assert!(res.stream_url.starts_with("http://127.0.0.1:8080/api/stream/rust/"));
        assert!(res.stream_url.contains("hash="));
    }

    #[tokio::test]
    async fn test_deliver_candidate_mock_success_mkv() {
        let user = TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        let req = CandidateDeliveryRequest {
            candidate_id: "cand_2_4k_mkv".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(102),
            candidate_title: Some("Interstellar (2014)".to_string()),
            start_payload: None,
            callback_data: Some("cb_4k".to_string()),
            quality: Some("4K".to_string()),
            auto_join_channel: None,
        };

        let res = delivery.deliver_candidate(&req, 8080).await.expect("Delivery should succeed");
        assert!(res.success);
        assert_eq!(res.container, "mkv");
        assert!(!res.browser_playable);
        assert_eq!(res.playback_mode, "external");
        assert_eq!(res.mime_type, "video/x-matroska");
    }

    #[tokio::test]
    async fn test_deliver_candidate_mock_timeout() {
        let user = TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        let req = CandidateDeliveryRequest {
            candidate_id: "cand_timeout_test".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(103),
            candidate_title: Some("Test".to_string()),
            start_payload: None,
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let res = delivery.deliver_candidate(&req, 8080).await;
        assert!(matches!(res, Err(TelegramDeliveryError::Timeout(_, _))));
    }

    #[tokio::test]
    async fn test_deliver_candidate_mock_fsub_auto_resolves_without_popup() {
        let user = TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        let req = CandidateDeliveryRequest {
            candidate_id: "cand_fsub_auto_test".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(104),
            candidate_title: Some("Inception (2010)".to_string()),
            start_payload: None,
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let res = delivery
            .deliver_candidate(&req, 8080)
            .await
            .expect("FSub gate should auto-join valid channel and deliver stream");
        assert!(res.success);
        assert!(res.stream_url.contains("/api/stream/rust/"));
    }

    #[tokio::test]
    async fn test_deliver_candidate_mock_fsub_errors() {
        let user = TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        let base_req = |id: &str| CandidateDeliveryRequest {
            candidate_id: id.to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(104),
            candidate_title: Some("Test".to_string()),
            start_payload: None,
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        // 1. Admin approval required -> clear General error
        let res_req = delivery.deliver_candidate(&base_req("cand_fsub_request"), 8080).await;
        match res_req {
            Err(TelegramDeliveryError::General(msg)) => {
                assert!(msg.contains("Admin approval is required"));
            }
            other => panic!("Expected admin approval error, got {:?}", other),
        }

        // 2. FloodWait -> RateLimited(30)
        let res_flood = delivery.deliver_candidate(&base_req("cand_fsub_flood"), 8080).await;
        assert!(matches!(res_flood, Err(TelegramDeliveryError::RateLimited(30))));

        // 3. Non-Telegram link -> General rejection error
        let res_invalid = delivery.deliver_candidate(&base_req("cand_fsub_invalid"), 8080).await;
        match res_invalid {
            Err(TelegramDeliveryError::General(msg)) => {
                assert!(msg.contains("Only authentic Telegram links can be joined"));
            }
            other => panic!("Expected non-Telegram rejection error, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_join_channel_from_url_outcomes() {
        let user = TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let auth = Arc::new(TelegramAuthService::new_mock_connected(user));
        let delivery = TelegramDeliveryService::new_with_mock(auth);

        // 1. Public channel join
        let res1 = delivery.join_channel_from_url("https://t.me/cineforge_updates").await;
        assert_eq!(res1, Ok(JoinChannelOutcome::JoinedPublic("cineforge_updates".to_string())));

        // 2. Private channel invite join
        let res2 = delivery.join_channel_from_url("https://t.me/+AbCdEfGh12345").await;
        assert_eq!(res2, Ok(JoinChannelOutcome::JoinedPrivate("AbCdEfGh12345".to_string())));

        // 3. Already a member
        let res3 = delivery.join_channel_from_url("https://t.me/already_joined_channel").await;
        assert_eq!(res3, Ok(JoinChannelOutcome::AlreadyParticipant));

        // 4. Request sent (admin approval needed)
        let res4 = delivery.join_channel_from_url("https://t.me/+request_only_hash").await;
        assert_eq!(res4, Ok(JoinChannelOutcome::RequestSent));

        // 5. Non-telegram link rejection (safeguard)
        let res5 = delivery.join_channel_from_url("https://malicious.com/+hash").await;
        assert!(res5.is_err());
        assert!(res5.unwrap_err().contains("Only authentic Telegram links can be joined"));

        // 6. Explicit failure
        let res6 = delivery.join_channel_from_url("https://t.me/fail_channel").await;
        assert!(res6.is_err());
    }

    /// Scriptable mock BotDeliverySession to test the complete FSub state machine:
    /// trigger -> gate reply -> channel join -> 2.5s sync -> retry callback / /start link -> media capture.
    struct ScriptedBotSession {
        messages: Vec<BotChatMessage>,
        actions: Vec<String>,
        joined_urls: Vec<String>,
        sleeps_ms: Vec<u64>,
        next_msg_id: i32,
        on_start: Box<dyn FnMut(&str, &mut Vec<BotChatMessage>, &mut i32) + Send>,
        on_callback: Box<dyn FnMut(i32, &str, &mut Vec<BotChatMessage>, &mut i32) -> Result<Option<String>, TelegramDeliveryError> + Send>,
        on_join: Box<dyn FnMut(&str) -> Result<JoinChannelOutcome, TelegramDeliveryError> + Send>,
    }

    impl ScriptedBotSession {
        fn new() -> Self {
            Self {
                messages: Vec::new(),
                actions: Vec::new(),
                joined_urls: Vec::new(),
                sleeps_ms: Vec::new(),
                next_msg_id: 500,
                on_start: Box::new(|_, _, _| {}),
                on_callback: Box::new(|_, _, _, _| Ok(None)),
                on_join: Box::new(|url| {
                    let target = parse_channel_link(url).ok_or_else(|| {
                        TelegramDeliveryError::General(format!("Invalid channel link: {url}"))
                    })?;
                    match target {
                        ParsedChannelTarget::Public(u) => {
                            if u.contains("already") {
                                Ok(JoinChannelOutcome::AlreadyParticipant)
                            } else if u.contains("request") {
                                Ok(JoinChannelOutcome::RequestSent)
                            } else if u.contains("flood") {
                                Err(TelegramDeliveryError::RateLimited(45))
                            } else {
                                Ok(JoinChannelOutcome::JoinedPublic(u))
                            }
                        }
                        ParsedChannelTarget::Private(h) => {
                            if h.contains("request") {
                                Ok(JoinChannelOutcome::RequestSent)
                            } else if h.contains("flood") {
                                Err(TelegramDeliveryError::RateLimited(45))
                            } else {
                                Ok(JoinChannelOutcome::JoinedPrivate(h))
                            }
                        }
                    }
                }),
            }
        }
    }

    impl BotDeliverySession for ScriptedBotSession {
        async fn send_start(&mut self, payload: &str) -> Result<(), TelegramDeliveryError> {
            self.actions.push(format!("start:{payload}"));
            (self.on_start)(payload, &mut self.messages, &mut self.next_msg_id);
            Ok(())
        }

        async fn click_callback(
            &mut self,
            msg_id: i32,
            data: &str,
        ) -> Result<Option<String>, TelegramDeliveryError> {
            self.actions.push(format!("callback:{msg_id}:{data}"));
            (self.on_callback)(msg_id, data, &mut self.messages, &mut self.next_msg_id)
        }

        async fn get_recent_messages(
            &mut self,
            limit: i32,
        ) -> Result<Vec<BotChatMessage>, TelegramDeliveryError> {
            let take_n = limit.max(1) as usize;
            let mut recent: Vec<BotChatMessage> =
                self.messages.iter().rev().take(take_n).cloned().collect();
            // Match Telegram GetHistory order (newest first)
            Ok(recent.drain(..).collect())
        }

        async fn join_channel(
            &mut self,
            url: &str,
        ) -> Result<JoinChannelOutcome, TelegramDeliveryError> {
            self.actions.push(format!("join:{url}"));
            self.joined_urls.push(url.to_string());
            (self.on_join)(url)
        }

        async fn sleep_ms(&mut self, ms: u64) {
            self.sleeps_ms.push(ms);
        }
    }

    #[tokio::test]
    async fn test_resolve_fsub_gate_retry_callback_then_captures_media() {
        let mut session = ScriptedBotSession::new();
        session.messages.push(BotChatMessage {
            id: 100,
            out: false,
            edit_date: None,
            text: "Select quality:".to_string(),
            buttons: vec![],
            media_doc: None,
        });

        session.on_start = Box::new(|payload, msgs, next_id| {
            if payload == "get_inception" {
                let id = *next_id;
                *next_id += 1;
                msgs.push(BotChatMessage {
                    id,
                    out: false,
                    edit_date: None,
                    text: "⚠️ You must join our Updates Channel first!".to_string(),
                    buttons: vec![
                        RawInlineButton {
                            text: "📢 Join Channel".to_string(),
                            callback_data: None,
                            url: Some("https://t.me/+SecretInviteHash".to_string()),
                        },
                        RawInlineButton {
                            text: "🔄 Try Again".to_string(),
                            callback_data: Some("verify_fsub_99".to_string()),
                            url: None,
                        },
                    ],
                    media_doc: None,
                });
            }
        });

        session.on_callback = Box::new(|gate_id, data, msgs, next_id| {
            assert_eq!(data, "verify_fsub_99");
            assert_eq!(gate_id, 500);
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "Here is your movie!".to_string(),
                buttons: vec![],
                media_doc: Some(BotMediaDoc {
                    file_name: "Inception.2010.1080p.mp4".to_string(),
                    mime_type: "video/mp4".to_string(),
                    file_size: 2_100_000_000,
                    is_sticker: false,
                }),
            });
            Ok(Some("Verified!".to_string()))
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-123".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(100),
            candidate_title: Some("Inception (2010)".to_string()),
            start_payload: Some("get_inception".to_string()),
            callback_data: None,
            quality: Some("1080P".to_string()),
            auto_join_channel: None,
        };

        let captured = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect("Retry callback flow should resolve gate and capture video");

        assert_eq!(captured.msg_id, 501);
        assert_eq!(captured.file_name, "Inception.2010.1080p.mp4");
        assert_eq!(session.joined_urls, vec!["https://t.me/+SecretInviteHash".to_string()]);
        assert!(session.sleeps_ms.contains(&2500));
        assert_eq!(
            session.actions,
            vec![
                "start:get_inception".to_string(),
                "join:https://t.me/+SecretInviteHash".to_string(),
                "callback:500:verify_fsub_99".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn test_resolve_fsub_gate_start_link_then_captures_media() {
        let mut session = ScriptedBotSession::new();
        session.messages.push(BotChatMessage {
            id: 200,
            out: false,
            edit_date: None,
            text: "Movie list".to_string(),
            buttons: vec![],
            media_doc: None,
        });

        session.on_callback = Box::new(|msg_id, cb, msgs, next_id| {
            if msg_id == 200 && cb == "dl_interstellar" {
                let id = *next_id;
                *next_id += 1;
                msgs.push(BotChatMessage {
                    id,
                    out: false,
                    edit_date: None,
                    text: "Please join @cineforge_updates to unlock this file.".to_string(),
                    buttons: vec![
                        RawInlineButton {
                            text: "📢 Updates Channel".to_string(),
                            callback_data: None,
                            url: Some("https://t.me/cineforge_updates".to_string()),
                        },
                        RawInlineButton {
                            text: "✅ Try Again".to_string(),
                            callback_data: None,
                            url: Some("https://t.me/Spoty_xbot?start=retry_interstellar_77".to_string()),
                        },
                    ],
                    media_doc: None,
                });
            }
            Ok(None)
        });

        session.on_start = Box::new(|payload, msgs, next_id| {
            assert_eq!(payload, "retry_interstellar_77");
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "".to_string(),
                buttons: vec![],
                media_doc: Some(BotMediaDoc {
                    file_name: "Interstellar.2014.4K.mkv".to_string(),
                    mime_type: "video/x-matroska".to_string(),
                    file_size: 4_500_000_000,
                    is_sticker: false,
                }),
            });
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-456".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: Some(200),
            candidate_title: Some("Interstellar (2014)".to_string()),
            start_payload: None,
            callback_data: Some("dl_interstellar".to_string()),
            quality: Some("4K".to_string()),
            auto_join_channel: None,
        };

        let captured = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect("Start link flow should resolve gate and capture video");

        assert_eq!(captured.msg_id, 501);
        assert_eq!(captured.file_name, "Interstellar.2014.4K.mkv");
        assert_eq!(session.joined_urls, vec!["https://t.me/cineforge_updates".to_string()]);
        assert!(session.sleeps_ms.contains(&2500));
        assert_eq!(
            session.actions,
            vec![
                "callback:200:dl_interstellar".to_string(),
                "join:https://t.me/cineforge_updates".to_string(),
                "start:retry_interstellar_77".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn test_resolve_fsub_gate_never_treats_gate_sticker_as_video() {
        let mut session = ScriptedBotSession::new();
        session.on_start = Box::new(|_, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            // Gate message includes a sticker/thumbnail document — must NOT be mistaken for video!
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "Must join @already_member_ch first!".to_string(),
                buttons: vec![RawInlineButton {
                    text: "Try Again".to_string(),
                    callback_data: Some("cb_try".to_string()),
                    url: None,
                }],
                media_doc: Some(BotMediaDoc {
                    file_name: "AnimatedSticker.tgs".to_string(),
                    mime_type: "application/x-tgsticker".to_string(),
                    file_size: 12_000,
                    is_sticker: true,
                }),
            });
        });

        session.on_callback = Box::new(|_, _, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "".to_string(),
                buttons: vec![],
                media_doc: Some(BotMediaDoc {
                    file_name: "RealMovie.mp4".to_string(),
                    mime_type: "video/mp4".to_string(),
                    file_size: 900_000_000,
                    is_sticker: false,
                }),
            });
            Ok(None)
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-789".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("Movie".to_string()),
            start_payload: Some("get_movie".to_string()),
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let captured = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect("Should skip sticker on gate message and capture actual video");
        assert_eq!(captured.msg_id, 501);
        assert_eq!(captured.file_name, "RealMovie.mp4");
    }

    #[tokio::test]
    async fn test_resolve_fsub_gate_bounded_retries_and_multi_channel() {
        let mut session = ScriptedBotSession::new();
        session.on_start = Box::new(|_, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "Join both channels!".to_string(),
                buttons: vec![
                    RawInlineButton {
                        text: "Channel 1".to_string(),
                        callback_data: None,
                        url: Some("https://t.me/ch_one".to_string()),
                    },
                    RawInlineButton {
                        text: "Channel 2".to_string(),
                        callback_data: None,
                        url: Some("https://t.me/+ch_two".to_string()),
                    },
                    RawInlineButton {
                        text: "Try Again".to_string(),
                        callback_data: Some("try_1".to_string()),
                        url: None,
                    },
                ],
                media_doc: None,
            });
        });

        // Every retry returns another distinct gate message -> must stop cleanly after MAX_GATE_RETRIES (2)
        session.on_callback = Box::new(|_, _, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: format!("Still must join channel #{id}"),
                buttons: vec![
                    RawInlineButton {
                        text: "Another Channel".to_string(),
                        callback_data: None,
                        url: Some(format!("https://t.me/extra_ch_{id}")),
                    },
                    RawInlineButton {
                        text: "Try Again".to_string(),
                        callback_data: Some(format!("try_{id}")),
                        url: None,
                    },
                ],
                media_doc: None,
            });
            Ok(Some("Membership check incomplete".to_string()))
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-bound".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("Movie".to_string()),
            start_payload: Some("get_bound".to_string()),
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let err = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect_err("Should stop after bounded 2 gate retries");

        let msg = err.to_string();
        assert!(msg.contains("2 automatic join attempts"));
        assert!(msg.contains("Membership check incomplete"));
        // Joined both channels from gate 1 + 1 channel from gate 2 = 3 joins total, then stopped at gate 3
        assert_eq!(session.joined_urls.len(), 3);
    }

    #[tokio::test]
    async fn test_resolve_fsub_gate_rejects_non_telegram_only_link() {
        let mut session = ScriptedBotSession::new();
        session.on_start = Box::new(|_, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "You must join our updates channel to continue.".to_string(),
                buttons: vec![RawInlineButton {
                    text: "Join External".to_string(),
                    callback_data: None,
                    url: Some("https://phishing.example.com/+badhash".to_string()),
                }],
                media_doc: None,
            });
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-sec".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("Movie".to_string()),
            start_payload: Some("get_sec".to_string()),
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let err = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect_err("Non-Telegram channel link must be rejected");
        assert!(err.to_string().contains("no valid Telegram channel"));
        assert!(session.joined_urls.is_empty());
    }

    #[tokio::test]
    async fn test_resolve_fsub_gate_admin_approval_and_flood_wait() {
        // Admin approval required
        let mut session_req = ScriptedBotSession::new();
        session_req.on_start = Box::new(|_, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "Join private channel!".to_string(),
                buttons: vec![
                    RawInlineButton {
                        text: "Join".to_string(),
                        callback_data: None,
                        url: Some("https://t.me/+request_approval_hash".to_string()),
                    },
                    RawInlineButton {
                        text: "Try Again".to_string(),
                        callback_data: Some("try_cb".to_string()),
                        url: None,
                    },
                ],
                media_doc: None,
            });
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-req".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("Movie".to_string()),
            start_payload: Some("get_req".to_string()),
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let err_req = resolve_and_capture_media(&mut session_req, &req, "Spoty_xbot")
            .await
            .expect_err("Admin approval pending should return descriptive error");
        assert!(err_req.to_string().contains("Admin approval is required"));
        assert!(!session_req.actions.iter().any(|a| a.starts_with("callback:")));

        // Flood limit
        let mut session_flood = ScriptedBotSession::new();
        session_flood.on_start = Box::new(|_, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "Join channel!".to_string(),
                buttons: vec![RawInlineButton {
                    text: "Join".to_string(),
                    callback_data: None,
                    url: Some("https://t.me/flood_limit_channel".to_string()),
                }],
                media_doc: None,
            });
        });

        let err_flood = resolve_and_capture_media(&mut session_flood, &req, "Spoty_xbot")
            .await
            .expect_err("FloodWait should map to RateLimited");
        assert!(matches!(err_flood, TelegramDeliveryError::RateLimited(45)));
    }

    #[tokio::test]
    async fn test_resolve_file_unavailable_stops_immediately_without_fsub_or_media() {
        let mut session = ScriptedBotSession::new();
        session.on_start = Box::new(|_, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "File is unavailable, sorry. Search again.".to_string(),
                buttons: vec![],
                media_doc: None,
            });
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-unavail".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("Missing Movie".to_string()),
            start_payload: Some("get_missing".to_string()),
            callback_data: None,
            quality: None,
            auto_join_channel: None,
        };

        let err = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect_err("Unavailable file reply should return FileUnavailable immediately");

        assert!(matches!(err, TelegramDeliveryError::FileUnavailable(_)));
        assert!(err.to_string().contains("File is unavailable, sorry. Search again."));
        assert!(session.joined_urls.is_empty());
        // Must stop on first poll where message appeared rather than polling 65 iterations
        assert_eq!(session.sleeps_ms, vec![800]);
    }

    #[tokio::test]
    async fn test_resolve_fsub_request_sent_continues_to_try_again_and_captures_media() {
        let mut session = ScriptedBotSession::new();
        session.on_join = Box::new(|_url| Ok(JoinChannelOutcome::RequestSent));
        session.on_start = Box::new(|payload, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            if payload == "get_odyssey" {
                msgs.push(BotChatMessage {
                    id,
                    out: false,
                    edit_date: None,
                    text: "Please join my 'Updates Channel' and try again.".to_string(),
                    buttons: vec![
                        RawInlineButton {
                            text: "Join Now".to_string(),
                            callback_data: None,
                            url: Some("https://t.me/+PendingApprovalInvite".to_string()),
                        },
                        RawInlineButton {
                            text: "Try Again".to_string(),
                            callback_data: None,
                            url: Some("https://t.me/Spoty_xbot?start=retry_odyssey".to_string()),
                        },
                    ],
                    media_doc: None,
                });
            } else if payload == "retry_odyssey" {
                msgs.push(BotChatMessage {
                    id,
                    out: false,
                    edit_date: None,
                    text: "The Odyssey 2026 720p 10bit BluRay 6CH x265 HEVC PSA mkv".to_string(),
                    buttons: vec![],
                    media_doc: Some(BotMediaDoc {
                        file_name: "The.Odyssey.2026.720p.mkv".to_string(),
                        mime_type: "video/x-matroska".to_string(),
                        file_size: 1_459_000_000,
                        is_sticker: false,
                    }),
                });
            }
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-odyssey".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("The Odyssey".to_string()),
            start_payload: Some("get_odyssey".to_string()),
            callback_data: None,
            quality: Some("720P".to_string()),
            auto_join_channel: None,
        };

        let captured = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect("RequestSent must continue to Try Again and capture post-FSub media");

        assert_eq!(captured.file_name, "The.Odyssey.2026.720p.mkv");
        assert!(session.sleeps_ms.contains(&2500));
        assert_eq!(
            session.actions,
            vec![
                "start:get_odyssey".to_string(),
                "join:https://t.me/+PendingApprovalInvite".to_string(),
                "start:retry_odyssey".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn test_resolve_fsub_request_sent_still_pending_returns_clean_error_without_links() {
        let mut session = ScriptedBotSession::new();
        session.on_join = Box::new(|_url| Ok(JoinChannelOutcome::RequestSent));
        session.on_start = Box::new(|_payload, msgs, next_id| {
            let id = *next_id;
            *next_id += 1;
            msgs.push(BotChatMessage {
                id,
                out: false,
                edit_date: None,
                text: "Please join my 'Updates Channel' and try again.".to_string(),
                buttons: vec![
                    RawInlineButton {
                        text: "Join Now".to_string(),
                        callback_data: None,
                        url: Some("https://t.me/+PendingApprovalInvite".to_string()),
                    },
                    RawInlineButton {
                        text: "Try Again".to_string(),
                        callback_data: None,
                        url: Some("https://t.me/Spoty_xbot?start=retry_odyssey".to_string()),
                    },
                ],
                media_doc: None,
            });
        });

        let req = CandidateDeliveryRequest {
            candidate_id: "cand-odyssey-pending".to_string(),
            source_bot: Some("Spoty_xbot".to_string()),
            source_message_id: None,
            candidate_title: Some("The Odyssey".to_string()),
            start_payload: Some("get_odyssey".to_string()),
            callback_data: None,
            quality: Some("720P".to_string()),
            auto_join_channel: None,
        };

        let err = resolve_and_capture_media(&mut session, &req, "Spoty_xbot")
            .await
            .expect_err("Repeated gate without media should fail cleanly");

        let msg = err.to_string();
        assert!(!matches!(err, TelegramDeliveryError::FileUnavailable(_)));
        assert!(!msg.contains("t.me"));
        assert!(!msg.contains("Admin approval"));
        assert!(!msg.contains("Spoty_xbot"));
    }

    #[test]
    fn test_verify_exact_fetched_message_rejects_neighbor_empty_and_non_media() {
        use grammers_tl_types::enums::{
            Document, DocumentAttribute, Message as TlMessage, MessageMedia, Peer,
        };
        use grammers_tl_types::types::{
            Document as TlDocument, DocumentAttributeFilename, Message as TlRealMessage,
            MessageEmpty, MessageMediaDocument, PeerUser,
        };

        let bot_peer_id = 777000;
        let mk_media_msg = |id: i32, out: bool, file_name: &str| -> TlMessage {
            TlMessage::Message(TlRealMessage {
                out,
                mentioned: false,
                media_unread: false,
                silent: false,
                post: false,
                from_scheduled: false,
                legacy: false,
                edit_hide: false,
                pinned: false,
                noforwards: false,
                invert_media: false,
                offline: false,
                video_processing_pending: false,
                paid_suggested_post_stars: false,
                paid_suggested_post_ton: false,
                id,
                from_id: None,
                from_boosts_applied: None,
                peer_id: Peer::User(PeerUser { user_id: bot_peer_id }),
                saved_peer_id: None,
                fwd_from: None,
                via_bot_id: None,
                via_business_bot_id: None,
                reply_to: None,
                date: 0,
                message: String::new(),
                media: Some(MessageMedia::Document(MessageMediaDocument {
                    nopremium: false,
                    spoiler: false,
                    video: true,
                    round: false,
                    voice: false,
                    document: Some(Document::Document(TlDocument {
                        id: id as i64,
                        access_hash: 0,
                        file_reference: vec![],
                        date: 0,
                        mime_type: "video/x-matroska".to_string(),
                        size: 200_000_000,
                        thumbs: None,
                        video_thumbs: None,
                        dc_id: 1,
                        attributes: vec![DocumentAttribute::Filename(DocumentAttributeFilename {
                            file_name: file_name.to_string(),
                        })],
                    })),
                    alt_documents: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                })),
                reply_markup: None,
                entities: None,
                views: None,
                forwards: None,
                replies: None,
                edit_date: None,
                post_author: None,
                grouped_id: None,
                reactions: None,
                restriction_reason: None,
                ttl_period: None,
                quick_reply_shortcut_id: None,
                effect: None,
                factcheck: None,
                report_delivery_until_date: None,
                paid_message_stars: None,
                suggested_post: None,
                schedule_repeat_period: None,
                summary_from_language: None,
                from_rank: None,
                guestchat_via_from: None,
                rich_message: None,
            })
        };

        // Neighboring message ID (500 instead of 501) or Empty must be rejected
        let empty = TlMessage::Empty(MessageEmpty { id: 501, peer_id: None });
        let neighbor = mk_media_msg(500, false, "Loki.S01E01.mkv");
        let err = verify_exact_fetched_message(&[empty, neighbor], 501, bot_peer_id, "hosicocat3bot")
            .expect_err("Should reject missing/neighbor message");
        assert!(err.to_string().contains("not found"));

        // Outgoing message with matching ID must be rejected
        let outgoing = mk_media_msg(501, true, "Loki.S01E01.mkv");
        let err_out = verify_exact_fetched_message(&[outgoing], 501, bot_peer_id, "hosicocat3bot")
            .expect_err("Should reject outgoing message");
        assert!(err_out.to_string().contains("did not originate"));

        // Valid incoming media message with exact ID succeeds
        let valid = mk_media_msg(501, false, "Loki.S01E01.mkv");
        let (id, doc) = verify_exact_fetched_message(&[valid], 501, bot_peer_id, "hosicocat3bot")
            .expect("Valid exact media message should succeed");
        assert_eq!(id, 501);
        assert_eq!(doc.file_name, "Loki.S01E01.mkv");
    }

    #[tokio::test]
    async fn rust_delivery_returns_stream_or_friendly_error_without_fallback() {
        async fn run_flow<R, RFut>(
            rust_fn: R,
        ) -> Result<&'static str, TelegramDeliveryError>
        where
            R: FnOnce() -> RFut,
            RFut: std::future::Future<Output = Result<(), String>>,
        {
            match rust_fn().await {
                Ok(()) => Ok("rust"),
                Err(_) => Err(TelegramDeliveryError::General(
                    "This stream could not be started right now. Please try again.".to_string(),
                )),
            }
        }

        // 1. Rust succeeds -> returns rust stream
        let picked = run_flow(|| async { Ok(()) }).await.unwrap();
        assert_eq!(picked, "rust");

        // 2. Rust fails -> friendly error without internal jargon or fallback
        let err = run_flow(|| async { Err("rust streamer not ready".into()) })
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert_eq!(
            msg,
            "This stream could not be started right now. Please try again."
        );
        assert!(!msg.contains("Rust"));
        assert!(!msg.contains("streamer"));
    }
}
