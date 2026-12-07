use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

use crate::models::search::{
    ChannelAccessStatus, ChannelGateResponse, ChannelRequirement, SearchPaginationInfo,
    SearchResponse, SearchSuggestionItem, SearchSuggestionsResponse, SelectedResultRequest,
    SelectedResultResponse,
};
use crate::services::channel_gate::{
    build_safe_channels_from_req, ChannelJoinErrorKind, ChannelJoiner, GateBoxFuture,
    GateResolution, JoinChannelOutcome, RetryActionKind, MAX_GATE_RETRIES,
};
use crate::services::telegram_auth::{TelegramAuthService, TelegramBackendKind};
use crate::services::telegram_delivery::TelegramDeliveryService;
use crate::services::telegram_search_parser::{
    parse_bot_response, parse_deep_link, RawBotMessage, RawInlineButton,
};

#[derive(Debug, Error)]
pub enum TelegramSearchError {
    #[error("Your Telegram account is not connected. Please connect your account in settings to search for cinema.")]
    NotConnected,
    #[error("Telegram bot @{0} did not respond within {1} seconds. The bot may be busy or experiencing downtime.")]
    Timeout(String, u64),
    #[error("Telegram rate limit reached. Please wait {0} seconds before making another search request.")]
    RateLimited(u64),
    #[error("Search failed: {0}")]
    General(String),
}

const SECONDARY_MOVIE_BOT_USERNAME: &str = "MagicMovies1Bot";

/// Unified Telegram Search Service reusing the authenticated user's session.
pub struct TelegramSearchService {
    auth_service: Arc<TelegramAuthService>,
    default_bot_username: String,
    movie_bots: Vec<String>,
    search_seq: AtomicU64,
}

impl TelegramSearchService {
    pub fn new(auth_service: Arc<TelegramAuthService>) -> Self {
        let default_bot_username = std::env::var("TELEGRAM_BOT_USERNAME")
            .or_else(|_| std::env::var("CINEFORGE_TELEGRAM_BOT_USERNAME"))
            .unwrap_or_else(|_| "Spoty_xbot".to_string())
            .trim_start_matches('@')
            .to_string();

        let secondary = std::env::var("TELEGRAM_SECONDARY_MOVIE_BOT")
            .unwrap_or_else(|_| SECONDARY_MOVIE_BOT_USERNAME.to_string())
            .trim_start_matches('@')
            .to_string();

        let mut movie_bots = vec![default_bot_username.clone()];
        if !secondary.is_empty()
            && !movie_bots
                .iter()
                .any(|b| b.eq_ignore_ascii_case(&secondary))
        {
            movie_bots.push(secondary);
        }

        Self {
            auth_service,
            default_bot_username,
            movie_bots,
            search_seq: AtomicU64::new(0),
        }
    }

    pub fn default_bot_username(&self) -> &str {
        &self.default_bot_username
    }

    pub fn auth_service(&self) -> Arc<TelegramAuthService> {
        Arc::clone(&self.auth_service)
    }

    /// Primary search executor with centralized FSub auto-join & bounded retry.
    pub async fn search_movies_with_gate(
        &self,
        query: &str,
        page: i64,
        max_pages: i64,
        delivery_service: &TelegramDeliveryService,
    ) -> Result<SearchResponse, TelegramSearchError> {
        self.search_movies_internal(query, page, max_pages, Some(delivery_service))
            .await
    }

    /// Primary search executor: sends query to the configured bot and parses candidates.
    pub async fn search_movies(
        &self,
        query: &str,
        page: i64,
        max_pages: i64,
    ) -> Result<SearchResponse, TelegramSearchError> {
        self.search_movies_internal(query, page, max_pages, None)
            .await
    }

    async fn search_movies_internal(
        &self,
        query: &str,
        page: i64,
        max_pages: i64,
        delivery_service: Option<&TelegramDeliveryService>,
    ) -> Result<SearchResponse, TelegramSearchError> {
        let clean_query = query.trim();
        if clean_query.is_empty() {
            return Ok(SearchResponse {
                query: "".to_string(),
                candidates: Vec::new(),
                title_groups: HashMap::new(),
                pagination: Some(SearchPaginationInfo::default()),
                channel_requirement: None,
                channel_access: None,
                metadata_enrichment: HashMap::new(),
                is_cached: false,
                error: None,
            });
        }

        // 1. Check account connection status
        let status = self.auth_service.get_status().await.map_err(TelegramSearchError::General)?;
        if !status.connected {
            return Err(TelegramSearchError::NotConnected);
        }

        // 2. Dispatch to underlying backend
        match self.auth_service.backend().as_ref() {
            TelegramBackendKind::Mock(mock) => {
                self.mock_search_movies(mock, clean_query, page, max_pages).await
            }
            TelegramBackendKind::Mtproto(mtproto) => {
                self.mtproto_search_movies(mtproto, clean_query, page, max_pages, delivery_service)
                    .await
            }
        }
    }

    /// Resolves and validates a selected candidate for upcoming delivery.
    pub async fn select_candidate(
        &self,
        request: &SelectedResultRequest,
    ) -> Result<SelectedResultResponse, TelegramSearchError> {
        let status = self.auth_service.get_status().await.map_err(TelegramSearchError::General)?;
        if !status.connected {
            return Err(TelegramSearchError::NotConnected);
        }

        let target_bot = request
            .source_bot
            .clone()
            .unwrap_or_else(|| self.default_bot_username.clone());

        // Validate selection type
        if let Some(ref payload) = request.start_payload {
            let details = serde_json::json!({
                "bot_username": target_bot,
                "start_payload": payload,
                "command": format!("/start {}", payload),
                "source_message_id": request.source_message_id,
            });

            return Ok(SelectedResultResponse {
                status: "resolved".to_string(),
                resolved_type: "telegram_deep_link".to_string(),
                target_bot: target_bot.clone(),
                action_summary: format!("Resolved Telegram deep link for delivery bot @{target_bot}"),
                details,
                channel_requirement: None,
            });
        }

        if let Some(ref cb_data) = request.callback_data {
            let details = serde_json::json!({
                "source_bot": target_bot,
                "callback_data": cb_data,
                "source_message_id": request.source_message_id,
            });

            return Ok(SelectedResultResponse {
                status: "resolved".to_string(),
                resolved_type: "callback".to_string(),
                target_bot: target_bot.clone(),
                action_summary: format!("Resolved inline button callback action for bot @{target_bot}"),
                details,
                channel_requirement: None,
            });
        }

        if let Some(ref url) = request.source_url {
            if let Some((b, p)) = parse_deep_link(url) {
                let effective_bot = if b.is_empty() { target_bot } else { b };
                let details = serde_json::json!({
                    "bot_username": effective_bot,
                    "start_payload": p,
                    "source_url": url,
                    "command": format!("/start {}", p),
                });
                return Ok(SelectedResultResponse {
                    status: "resolved".to_string(),
                    resolved_type: "telegram_deep_link".to_string(),
                    target_bot: effective_bot,
                    action_summary: format!("Resolved Telegram deep link from URL for bot"),
                    details,
                    channel_requirement: None,
                });
            }

            let details = serde_json::json!({ "source_url": url });
            return Ok(SelectedResultResponse {
                status: "resolved".to_string(),
                resolved_type: "url".to_string(),
                target_bot,
                action_summary: format!("External URL reference: {url}"),
                details,
                channel_requirement: None,
            });
        }

        Err(TelegramSearchError::General(
            "Invalid candidate selection: candidate must have either start_payload, callback_data, or source_url.".to_string(),
        ))
    }

    /// Provides live search autocomplete suggestions.
    pub async fn get_suggestions(&self, query: &str, limit: usize) -> SearchSuggestionsResponse {
        let clean = query.trim().to_lowercase();
        if clean.is_empty() || clean.len() < 2 {
            return SearchSuggestionsResponse {
                query: query.to_string(),
                suggestions: Vec::new(),
            };
        }

        // Suggestions based on popular verified media catalog
        let catalog = [
            (1726, "Iron Man", "2008", "7.6", "After being held captive, Tony Stark creates a weaponized suit of armor."),
            (299536, "Avengers: Infinity War", "2018", "8.3", "The Avengers unite to battle the powerful Thanos."),
            (299534, "Avengers: Endgame", "2019", "8.3", "The remaining Avengers assemble once more to reverse Thanos' actions."),
            (27205, "Inception", "2010", "8.8", "A thief who steals corporate secrets through dream-sharing technology."),
            (157336, "Interstellar", "2014", "8.6", "A team of explorers travel through a wormhole in search of a new home."),
            (693134, "Dune: Part Two", "2024", "8.2", "Paul Atreides unites with Chani and the Fremen while seeking revenge."),
            (155, "The Dark Knight", "2008", "9.0", "Batman raises the stakes in his war on crime with the Joker."),
            (872585, "Oppenheimer", "2023", "8.1", "The story of American scientist J. Robert Oppenheimer and the Manhattan Project."),
            (438631, "Dune", "2021", "7.9", "Paul Atreides leads nomadic tribes in a battle for the desert planet Arrakis."),
            (19995, "Avatar", "2009", "7.9", "A paraplegic Marine dispatched to the moon Pandora on a unique mission."),
        ];

        let mut suggestions = Vec::new();
        for (id, title, year, rating, overview) in catalog {
            if title.to_lowercase().contains(&clean) {
                suggestions.push(SearchSuggestionItem {
                    id,
                    title: title.to_string(),
                    year: Some(year.to_string()),
                    rating: Some(rating.to_string()),
                    poster_url: None,
                    backdrop_url: None,
                    media_type: "movie".to_string(),
                    overview: overview.to_string(),
                });
                if suggestions.len() >= limit {
                    break;
                }
            }
        }

        SearchSuggestionsResponse {
            query: query.to_string(),
            suggestions,
        }
    }

    /// Simulated search execution for deterministic tests.
    async fn mock_search_movies(
        &self,
        _mock: &crate::services::telegram_auth::MockTelegramBackend,
        query: &str,
        page: i64,
        max_pages: i64,
    ) -> Result<SearchResponse, TelegramSearchError> {
        let lower = query.to_lowercase();

        // 1. Test simulated error conditions
        if lower.contains("test_timeout") {
            return Err(TelegramSearchError::Timeout(self.default_bot_username.clone(), 15));
        }
        if lower.contains("test_rate_limit") {
            return Err(TelegramSearchError::RateLimited(45));
        }
        if lower.contains("test_empty") {
            return Ok(SearchResponse {
                query: query.to_string(),
                candidates: Vec::new(),
                title_groups: HashMap::new(),
                pagination: Some(SearchPaginationInfo {
                    current_page: 1,
                    total_pages: 1,
                    total_results: 0,
                    has_next: false,
                    has_prev: false,
                    next_callback_data: None,
                    prev_callback_data: None,
                    source_message_id: Some(100),
                }),
                channel_requirement: None,
                channel_access: None,
                metadata_enrichment: HashMap::new(),
                is_cached: false,
                error: None,
            });
        }
        if lower.contains("test_fsub") {
            let req = ChannelRequirement {
                required: true,
                channel_title: Some("Cineforge Updates".to_string()),
                channel_username: Some("cineforge_updates".to_string()),
                invite_url: Some("https://t.me/+join_cineforge_channel".to_string()),
                channel_urls: vec!["https://t.me/+join_cineforge_channel".to_string()],
                message: "You must join our Telegram channel @cineforge_updates to search and stream media.".to_string(),
                retry_callback: None,
                retry_start_payload: None,
            };
            let gate_resp = ChannelGateResponse {
                status: ChannelAccessStatus::ChannelAccessRequired,
                channels: build_safe_channels_from_req(
                    &req,
                    ChannelAccessStatus::ChannelAccessRequired,
                    false,
                ),
                retry_available: true,
                approval_required: false,
                message: "Join the required Telegram channel to continue.".to_string(),
                flow_id: None,
                retry_after_seconds: None,
            };
            return Ok(SearchResponse {
                query: query.to_string(),
                candidates: Vec::new(),
                title_groups: HashMap::new(),
                pagination: None,
                channel_requirement: Some(req),
                channel_access: Some(gate_resp),
                metadata_enrichment: HashMap::new(),
                is_cached: false,
                error: None,
            });
        }

        // 2. Generate simulated multi-quality search results for standard queries
        let display_title = if lower.contains("inception") {
            "Inception (2010)"
        } else if lower.contains("interstellar") {
            "Interstellar (2014)"
        } else if lower.contains("dune") {
            "Dune: Part Two (2024)"
        } else {
            query
        };

        let raw_buttons = vec![
            RawInlineButton {
                text: format!("🎬 {} [2160p 4K UHD HDR Atmos] (8.4 GB) mkv", display_title),
                callback_data: Some(format!("cand_{}_4k", page)),
                url: None,
            },
            RawInlineButton {
                text: format!("🎬 {} [1080p Web-DL Multi-Audio] (2.8 GB) mp4", display_title),
                callback_data: Some(format!("cand_{}_1080p", page)),
                url: None,
            },
            RawInlineButton {
                text: format!("🎬 {} [720p Mobile Fast Stream] (980 MB) mp4", display_title),
                callback_data: Some(format!("cand_{}_720p", page)),
                url: None,
            },
            RawInlineButton {
                text: format!("{}/3", page),
                callback_data: None,
                url: None,
            },
            RawInlineButton {
                text: "Next >>".to_string(),
                callback_data: if page < 3 { Some(format!("page_{}", page + 1)) } else { None },
                url: None,
            },
        ];

        let msg = RawBotMessage {
            message_id: 1000 + page,
            text: format!("Results for '{}'\nTotal Results: 15\nPage: {}/3", query, page),
            buttons: raw_buttons,
        };

        let (mut candidates, mut title_groups, mut pagination, channel_req) =
            parse_bot_response(&msg, &self.default_bot_username, page);

        // Progressive page aggregation simulation
        if max_pages > 1 && page == 1 && pagination.has_next {
            let page2_buttons = vec![
                RawInlineButton {
                    text: format!("🎬 {} [1080p HEVC BluRay x265] (1.6 GB) mkv", display_title),
                    callback_data: Some("cand_2_1080p_hevc".to_string()),
                    url: None,
                },
                RawInlineButton {
                    text: format!("🎬 {} [480p SD Mobile Stream] (450 MB) mp4", display_title),
                    callback_data: Some("cand_2_480p".to_string()),
                    url: None,
                },
            ];

            let msg_page2 = RawBotMessage {
                message_id: 1002,
                text: format!("Results for '{}'\nTotal Results: 15\nPage: 2/3", query),
                buttons: page2_buttons,
            };

            let (p2_candidates, _, _, _) =
                parse_bot_response(&msg_page2, &self.default_bot_username, 2);

            for cand in p2_candidates {
                title_groups
                    .entry(cand.title.clone())
                    .or_default()
                    .push(cand.clone());
                candidates.push(cand);
            }
            pagination.current_page = 2;
        }

        Ok(SearchResponse {
            query: query.to_string(),
            candidates,
            title_groups,
            pagination: Some(pagination),
            channel_requirement: channel_req,
            channel_access: None,
            metadata_enrichment: HashMap::new(),
            is_cached: false,
            error: None,
        })
    }

    /// Real MTProto multi-bot movie search using authenticated Telegram client.
    async fn mtproto_search_movies(
        &self,
        mtproto: &crate::services::telegram_auth::MtprotoTelegramBackend,
        query: &str,
        page: i64,
        max_pages: i64,
        delivery_service: Option<&TelegramDeliveryService>,
    ) -> Result<SearchResponse, TelegramSearchError> {
        let my_seq = self.search_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let client = mtproto.get_client().await.map_err(TelegramSearchError::General)?;
        let is_authed = client
            .is_authorized()
            .await
            .map_err(|e| TelegramSearchError::General(e.to_string()))?;
        if !is_authed {
            return Err(TelegramSearchError::NotConnected);
        }

        let futs = self.movie_bots.iter().map(|bot_name| {
            let client_ref = &client;
            async move {
                let res = self
                    .mtproto_search_single_bot(
                        client_ref,
                        bot_name,
                        query,
                        page,
                        my_seq,
                        delivery_service,
                    )
                    .await;
                (bot_name.as_str(), res)
            }
        });

        let bot_results = futures_util::future::join_all(futs).await;
        let shuffle_seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64 ^ my_seq)
            .unwrap_or(my_seq);

        let mut combined = combine_bot_search_results(query, bot_results, shuffle_seed)?;
        if combined.candidates.is_empty() {
            if let (Some(delivery), Some(ref mut gate_resp)) =
                (delivery_service, combined.channel_access.as_mut())
            {
                if gate_resp.flow_id.is_none() {
                    if let Ok((expected_gen, scope)) =
                        delivery.channel_gate().sync_account_scope().await
                    {
                        let flow_id = delivery
                            .channel_gate()
                            .register_flow(
                                RetryActionKind::MovieSearch {
                                    query: query.to_string(),
                                    page,
                                    max_pages,
                                },
                                &scope,
                                expected_gen,
                            )
                            .await;
                        gate_resp.flow_id = Some(flow_id);
                    }
                }
            }
        }
        Ok(combined)
    }

    async fn mtproto_search_single_bot(
        &self,
        client: &grammers_client::Client,
        bot_username: &str,
        query: &str,
        page: i64,
        my_seq: u64,
        delivery_service: Option<&TelegramDeliveryService>,
    ) -> Result<SearchResponse, TelegramSearchError> {
        let bot_username = bot_username.to_string();
        log::info!(
            "Initiating Telegram search for query '{}' via bot @{}",
            query,
            bot_username
        );

        // 1. Resolve bot peer
        let resolved = client
            .invoke(&grammers_tl_types::functions::contacts::ResolveUsername {
                username: bot_username.clone(),
                referer: None,
            })
            .await
            .map_err(|e| {
                TelegramSearchError::General(format!("Failed to resolve bot @{bot_username}: {e}"))
            })?;

        let bot_peer = match resolved {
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
                _ => return Err(TelegramSearchError::General("Resolved peer is not a user or bot".to_string())),
            },
        };

        // 2. Capture latest message id baseline before sending so stale messages are ignored
        let pre_send_max_id: i64 = {
            let pre_hist_req = grammers_tl_types::functions::messages::GetHistory {
                peer: bot_peer.clone(),
                offset_id: 0,
                offset_date: 0,
                add_offset: 0,
                limit: 1,
                max_id: 0,
                min_id: 0,
                hash: 0,
            };
            match client.invoke(&pre_hist_req).await {
                Ok(hist) => extract_messages_from_history(hist)
                    .into_iter()
                    .filter_map(|m| match m {
                        grammers_tl_types::enums::Message::Message(msg) => Some(msg.id as i64),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0),
                Err(_) => 0,
            }
        };

        // Send search query message to bot in private chat
        let random_id = {
            use std::time::SystemTime;
            let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
            nanos as i64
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
            peer: bot_peer.clone(),
            reply_to: None,
            message: query.to_string(),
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

        let send_updates = client.invoke(&send_req).await.map_err(|e| {
            TelegramSearchError::General(format!("Failed to send search query to bot: {e}"))
        })?;
        let sent_msg_id = extract_sent_message_id(&send_updates);
        let min_msg_id = sent_msg_id.unwrap_or(0).max(pre_send_max_id);
        log::info!(
            "[TelegramSearch] stage=query_sent min_msg_id={} has_sent_id={}",
            min_msg_id,
            sent_msg_id.is_some()
        );

        // 3. Poll for the bot's response message with timeout and bounded gate/status grace window
        let poll_start = std::time::Instant::now();
        let timeout_limit = Duration::from_secs(12);
        let gate_grace_window = Duration::from_secs(6);
        let mut poll_state = SearchPollState::new(gate_grace_window);
        let mut final_outcome: Option<ParsedBotOutcome> = None;

        while poll_start.elapsed() < timeout_limit {
            if self.search_seq.load(Ordering::SeqCst) != my_seq {
                log::info!("[TelegramSearch] stage=superseded seq={}", my_seq);
                return Err(TelegramSearchError::General(
                    "Search superseded by a newer request".to_string(),
                ));
            }

            tokio::time::sleep(Duration::from_millis(800)).await;

            if self.search_seq.load(Ordering::SeqCst) != my_seq {
                log::info!("[TelegramSearch] stage=superseded seq={}", my_seq);
                return Err(TelegramSearchError::General(
                    "Search superseded by a newer request".to_string(),
                ));
            }

            let history_req = grammers_tl_types::functions::messages::GetHistory {
                peer: bot_peer.clone(),
                offset_id: 0,
                offset_date: 0,
                add_offset: 0,
                limit: 8,
                max_id: 0,
                min_id: 0,
                hash: 0,
            };

            if let Ok(hist) = client.invoke(&history_req).await {
                let raw_incoming: Vec<IncomingBotMessage> = extract_messages_from_history(hist)
                    .into_iter()
                    .filter_map(|m| match m {
                        grammers_tl_types::enums::Message::Message(msg) if !msg.out => {
                            Some(raw_message_from_tl(msg))
                        }
                        _ => None,
                    })
                    .collect();

                let eval = evaluate_incoming_messages(
                    &raw_incoming,
                    min_msg_id,
                    sent_msg_id,
                    &bot_username,
                    page,
                );
                let elapsed = poll_start.elapsed();

                match poll_state.on_poll(eval, elapsed) {
                    PollDecision::ReturnCandidates(outcome) => {
                        log::info!(
                            "[TelegramSearch] stage=candidates_received msg_id={} candidates_count={} has_channel_req={}",
                            outcome.message_id,
                            outcome.candidates.len(),
                            outcome.channel_requirement.is_some()
                        );
                        final_outcome = Some(outcome);
                        break;
                    }
                    PollDecision::ReturnFallback(outcome) => {
                        log::info!(
                            "[TelegramSearch] stage=gate_or_status_timeout msg_id={} candidates_count=0 has_channel_req={}",
                            outcome.message_id,
                            outcome.channel_requirement.is_some()
                        );
                        final_outcome = Some(outcome);
                        break;
                    }
                    PollDecision::WaitMore => {}
                }
            }
        }

        if final_outcome.is_none() {
            if let Some(fallback) = poll_state.take_fallback() {
                log::info!(
                    "[TelegramSearch] stage=overall_timeout_with_fallback msg_id={} candidates_count=0 has_channel_req={}",
                    fallback.message_id,
                    fallback.channel_requirement.is_some()
                );
                final_outcome = Some(fallback);
            }
        }

        let mut outcome = match final_outcome {
            Some(o) => o,
            None => {
                log::warn!(
                    "[TelegramSearch] stage=timeout min_msg_id={} timeout_secs=12",
                    min_msg_id
                );
                return Err(TelegramSearchError::Timeout(bot_username, 12));
            }
        };

        let mut channel_access: Option<ChannelGateResponse> = None;

        // 4. Centralized FSub auto-join & bounded retry if search returned a channel gate
        if outcome.candidates.is_empty() {
            if let (Some(gate), Some(delivery)) = (outcome.channel_requirement.clone(), delivery_service) {
                let gate_svc = delivery.channel_gate();
                if let Ok((expected_gen, account_scope)) = gate_svc.sync_account_scope().await {
                    let action_lock = gate_svc
                        .acquire_action_lock(&format!(
                            "movie_search:{}:{}:{}",
                            bot_username,
                            query.to_ascii_lowercase(),
                            account_scope
                        ))
                        .await;
                    let _action_guard = action_lock.lock().await;

                    struct DeliveryJoiner<'a>(&'a TelegramDeliveryService);
                    impl ChannelJoiner for DeliveryJoiner<'_> {
                        fn join_channel<'a>(
                            &'a mut self,
                            url: &'a str,
                        ) -> GateBoxFuture<'a, Result<JoinChannelOutcome, ChannelJoinErrorKind>> {
                            Box::pin(async move { self.0.join_channel_kind(url).await })
                        }
                        fn sleep_ms<'a>(&'a mut self, ms: u64) -> GateBoxFuture<'a, ()> {
                            Box::pin(async move {
                                tokio::time::sleep(Duration::from_millis(ms)).await;
                            })
                        }
                    }

                    let mut handled_gates: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    let mut current_gate = gate;
                    let mut current_msg_id = outcome.message_id;

                    for attempt in 1..=MAX_GATE_RETRIES {
                        let gate_sig = format!(
                            "{:?}|{:?}|{:?}",
                            current_gate.all_channel_urls(),
                            current_gate.retry_callback,
                            current_gate.retry_start_payload
                        );
                        if !handled_gates.insert(gate_sig) {
                            channel_access =
                                Some(gate_svc.build_exhausted_gate_response(&current_gate, None));
                            break;
                        }

                        let mut joiner = DeliveryJoiner(delivery);
                        match gate_svc
                            .resolve_gate_targets(&current_gate, &mut joiner, expected_gen)
                            .await
                        {
                            GateResolution::GateBlocked(blocked) => {
                                channel_access = Some(blocked);
                                break;
                            }
                            GateResolution::ReadyToRetry { .. } => {}
                        }

                        // Retry using callback button, /start payload, or re-sending the search query
                        let retry_min_id = current_msg_id.max(min_msg_id);
                        let mut retry_sent_id = None;
                        if let Some(ref cb) = current_gate.retry_callback {
                            let cb_req = grammers_tl_types::functions::messages::GetBotCallbackAnswer {
                                game: false,
                                peer: bot_peer.clone(),
                                msg_id: current_msg_id as i32,
                                data: Some(cb.as_bytes().to_vec()),
                                password: None,
                            };
                            let _ = client.invoke(&cb_req).await;
                        } else if let Some(ref payload) = current_gate.retry_start_payload {
                            let rand_id = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap()
                                .as_nanos() as i64;
                            let start_req = grammers_tl_types::functions::messages::StartBot {
                                bot: match &bot_peer {
                                    grammers_tl_types::enums::InputPeer::User(u) => {
                                        grammers_tl_types::enums::InputUser::User(
                                            grammers_tl_types::types::InputUser {
                                                user_id: u.user_id,
                                                access_hash: u.access_hash,
                                            },
                                        )
                                    }
                                    _ => grammers_tl_types::enums::InputUser::Empty,
                                },
                                peer: bot_peer.clone(),
                                random_id: rand_id,
                                start_param: payload.clone(),
                            };
                            if let Ok(up) = client.invoke(&start_req).await {
                                retry_sent_id = extract_sent_message_id(&up);
                            }
                        } else {
                            let rand_id = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap()
                                .as_nanos() as i64;
                            let resend_req = grammers_tl_types::functions::messages::SendMessage {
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
                                message: query.to_string(),
                                random_id: rand_id,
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
                            if let Ok(up) = client.invoke(&resend_req).await {
                                retry_sent_id = extract_sent_message_id(&up);
                            }
                        }

                        // Poll briefly for updated search results after joining
                        let retry_poll_start = std::time::Instant::now();
                        let mut retry_poll_state = SearchPollState::new(Duration::from_secs(4));
                        let mut retry_outcome: Option<ParsedBotOutcome> = None;
                        while retry_poll_start.elapsed() < Duration::from_secs(10) {
                            if self.search_seq.load(Ordering::SeqCst) != my_seq
                                || gate_svc.current_generation() != expected_gen
                            {
                                return Err(TelegramSearchError::General(
                                    "Search superseded or session changed".to_string(),
                                ));
                            }
                            tokio::time::sleep(Duration::from_millis(800)).await;
                            let hist_req = grammers_tl_types::functions::messages::GetHistory {
                                peer: bot_peer.clone(),
                                offset_id: 0,
                                offset_date: 0,
                                add_offset: 0,
                                limit: 8,
                                max_id: 0,
                                min_id: 0,
                                hash: 0,
                            };
                            if let Ok(hist) = client.invoke(&hist_req).await {
                                let raw_incoming: Vec<IncomingBotMessage> =
                                    extract_messages_from_history(hist)
                                        .into_iter()
                                        .filter_map(|m| match m {
                                            grammers_tl_types::enums::Message::Message(msg)
                                                if !msg.out =>
                                            {
                                                Some(raw_message_from_tl(msg))
                                            }
                                            _ => None,
                                        })
                                        .collect();
                                let eval = evaluate_incoming_messages(
                                    &raw_incoming,
                                    retry_min_id,
                                    retry_sent_id,
                                    &bot_username,
                                    page,
                                );
                                match retry_poll_state.on_poll(eval, retry_poll_start.elapsed()) {
                                    PollDecision::ReturnCandidates(o) => {
                                        retry_outcome = Some(o);
                                        break;
                                    }
                                    PollDecision::ReturnFallback(o) => {
                                        retry_outcome = Some(o);
                                        break;
                                    }
                                    PollDecision::WaitMore => {}
                                }
                            }
                        }

                        if let Some(next_o) = retry_outcome {
                            let has_cands = !next_o.candidates.is_empty();
                            outcome = next_o;
                            if has_cands {
                                channel_access = None;
                                break;
                            }
                            if let Some(next_gate) = outcome.channel_requirement.clone() {
                                current_gate = next_gate;
                                current_msg_id = outcome.message_id;
                                if attempt >= MAX_GATE_RETRIES {
                                    channel_access = Some(
                                        gate_svc.build_exhausted_gate_response(&current_gate, None),
                                    );
                                }
                            } else {
                                break;
                            }
                        } else if attempt >= MAX_GATE_RETRIES {
                            channel_access =
                                Some(gate_svc.build_exhausted_gate_response(&current_gate, None));
                        }
                    }
                }
            }
        }

        Ok(SearchResponse {
            query: query.to_string(),
            candidates: outcome.candidates,
            title_groups: outcome.title_groups,
            pagination: Some(outcome.pagination),
            channel_requirement: outcome.channel_requirement,
            channel_access,
            metadata_enrichment: HashMap::new(),
            is_cached: false,
            error: None,
        })
    }
}

fn normalize_dedup_key(c: &crate::models::search::SearchCandidate) -> String {
    let clean_name: String = c
        .display_text
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let size_part = c
        .size_bytes
        .map(|b| b.to_string())
        .or_else(|| c.size.as_ref().map(|s| s.trim().to_lowercase()))
        .unwrap_or_default();
    let container_part = c
        .container
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    format!("{}|{}|{}|{}", clean_name, c.quality.to_lowercase(), size_part, container_part)
}

pub(crate) fn deduplicate_and_shuffle_candidates(
    candidates: Vec<crate::models::search::SearchCandidate>,
    shuffle_seed: u64,
) -> Vec<crate::models::search::SearchCandidate> {
    let mut seen = std::collections::HashSet::new();
    let mut deduped = Vec::with_capacity(candidates.len());
    for c in candidates {
        let key = normalize_dedup_key(&c);
        if seen.insert(key) {
            deduped.push(c);
        }
    }

    // Deterministic-per-search Fisher-Yates shuffle (runs once per search)
    let len = deduped.len();
    if len > 1 {
        let mut state = if shuffle_seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { shuffle_seed };
        for i in (1..len).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = (state as usize) % (i + 1);
            deduped.swap(i, j);
        }
    }

    deduped
}

pub(crate) fn combine_bot_search_results(
    query: &str,
    bot_results: Vec<(&str, Result<SearchResponse, TelegramSearchError>)>,
    shuffle_seed: u64,
) -> Result<SearchResponse, TelegramSearchError> {
    let mut all_candidates = Vec::new();
    let mut any_succeeded = false;
    let mut first_error: Option<TelegramSearchError> = None;
    let mut partial_failures: Vec<String> = Vec::new();
    let mut fallback_channel_req: Option<ChannelRequirement> = None;
    let mut fallback_channel_access: Option<ChannelGateResponse> = None;
    let mut pagination: Option<SearchPaginationInfo> = None;

    for (bot_name, res) in bot_results {
        match res {
            Ok(resp) => {
                any_succeeded = true;
                if pagination.is_none() {
                    pagination = resp.pagination;
                }
                if fallback_channel_req.is_none() && resp.channel_requirement.is_some() {
                    fallback_channel_req = resp.channel_requirement;
                }
                if fallback_channel_access.is_none() && resp.channel_access.is_some() {
                    fallback_channel_access = resp.channel_access;
                }
                all_candidates.extend(resp.candidates);
            }
            Err(err) => {
                partial_failures.push(format!("@{}: {}", bot_name, err));
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
    }

    if !any_succeeded {
        return Err(first_error.unwrap_or_else(|| {
            TelegramSearchError::General("All movie search bots failed.".to_string())
        }));
    }

    let combined = deduplicate_and_shuffle_candidates(all_candidates, shuffle_seed);
    let mut title_groups: HashMap<String, Vec<crate::models::search::SearchCandidate>> =
        HashMap::new();
    for c in &combined {
        title_groups
            .entry(c.title.clone())
            .or_default()
            .push(c.clone());
    }

    let (channel_requirement, channel_access) = if combined.is_empty() {
        (fallback_channel_req, fallback_channel_access)
    } else {
        (None, None)
    };

    let partial_error = if !partial_failures.is_empty() {
        Some(format!(
            "Some sources were unavailable ({}); showing available results.",
            partial_failures.join("; ")
        ))
    } else {
        None
    };

    Ok(SearchResponse {
        query: query.to_string(),
        candidates: combined,
        title_groups,
        pagination: pagination.or_else(|| Some(SearchPaginationInfo::default())),
        channel_requirement,
        channel_access,
        metadata_enrichment: HashMap::new(),
        is_cached: false,
        error: partial_error,
    })
}

fn extract_messages_from_history(
    hist: grammers_tl_types::enums::messages::Messages,
) -> Vec<grammers_tl_types::enums::Message> {
    match hist {
        grammers_tl_types::enums::messages::Messages::Messages(m) => m.messages,
        grammers_tl_types::enums::messages::Messages::Slice(s) => s.messages,
        grammers_tl_types::enums::messages::Messages::ChannelMessages(c) => c.messages,
        grammers_tl_types::enums::messages::Messages::NotModified(_) => vec![],
    }
}

fn extract_sent_message_id(updates: &grammers_tl_types::enums::Updates) -> Option<i64> {
    use grammers_tl_types::enums::{Message, Update, Updates};
    match updates {
        Updates::UpdateShortSentMessage(u) => Some(u.id as i64),
        Updates::UpdateShort(u) => match &u.update {
            Update::MessageId(m) => Some(m.id as i64),
            Update::NewMessage(m) => match &m.message {
                Message::Message(msg) => Some(msg.id as i64),
                _ => None,
            },
            _ => None,
        },
        Updates::Updates(u) => u.updates.iter().find_map(|upd| match upd {
            Update::MessageId(m) => Some(m.id as i64),
            Update::NewMessage(m) => match &m.message {
                Message::Message(msg) => Some(msg.id as i64),
                _ => None,
            },
            _ => None,
        }),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct IncomingBotMessage {
    pub raw: RawBotMessage,
    pub reply_to_msg_id: Option<i64>,
}

fn raw_message_from_tl(msg: grammers_tl_types::types::Message) -> IncomingBotMessage {
    let reply_to_msg_id = msg.reply_to.and_then(|r| match r {
        grammers_tl_types::enums::MessageReplyHeader::Header(h) => {
            h.reply_to_msg_id.map(|id| id as i64)
        }
        _ => None,
    });
    let text = msg.message;
    let mut raw_buttons = Vec::new();

    if let Some(grammers_tl_types::enums::ReplyMarkup::ReplyInlineMarkup(inline)) = msg.reply_markup {
        for row in inline.rows {
            let grammers_tl_types::enums::KeyboardInlineButtonRow::Row(r) = row;
            for btn in r.buttons {
                let grammers_tl_types::enums::KeyboardInlineButton::Button(b) = btn;
                match b.r#type {
                    grammers_tl_types::enums::InlineButtonType::Callback(cb) => {
                        let cb_str = String::from_utf8_lossy(&cb.data).to_string();
                        raw_buttons.push(RawInlineButton {
                            text: b.text,
                            callback_data: Some(cb_str),
                            url: None,
                        });
                    }
                    grammers_tl_types::enums::InlineButtonType::Url(u) => {
                        raw_buttons.push(RawInlineButton {
                            text: b.text,
                            callback_data: None,
                            url: Some(u.url),
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    IncomingBotMessage {
        raw: RawBotMessage {
            message_id: msg.id as i64,
            text,
            buttons: raw_buttons,
        },
        reply_to_msg_id,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedBotOutcome {
    pub message_id: i64,
    pub candidates: Vec<crate::models::search::SearchCandidate>,
    pub title_groups: HashMap<String, Vec<crate::models::search::SearchCandidate>>,
    pub pagination: SearchPaginationInfo,
    pub channel_requirement: Option<ChannelRequirement>,
}

#[derive(Debug, Clone)]
pub(crate) struct EvaluatedPoll {
    pub best_with_candidates: Option<ParsedBotOutcome>,
    pub latest_non_candidate: Option<ParsedBotOutcome>,
}

#[derive(Debug, Clone)]
pub(crate) enum PollDecision {
    ReturnCandidates(ParsedBotOutcome),
    WaitMore,
    ReturnFallback(ParsedBotOutcome),
}

pub(crate) struct SearchPollState {
    first_non_candidate_at: Option<Duration>,
    gate_grace_window: Duration,
    last_fallback: Option<ParsedBotOutcome>,
    logged_waiting_stage: bool,
}

impl SearchPollState {
    pub(crate) fn new(gate_grace_window: Duration) -> Self {
        Self {
            first_non_candidate_at: None,
            gate_grace_window,
            last_fallback: None,
            logged_waiting_stage: false,
        }
    }

    pub(crate) fn on_poll(&mut self, eval: EvaluatedPoll, elapsed: Duration) -> PollDecision {
        if let Some(best) = eval.best_with_candidates {
            return PollDecision::ReturnCandidates(best);
        }

        if let Some(fallback) = eval.latest_non_candidate {
            let first_seen = *self.first_non_candidate_at.get_or_insert(elapsed);
            if !self.logged_waiting_stage {
                log::info!(
                    "[TelegramSearch] stage=gate_or_status_waiting msg_id={} has_channel_req={} grace_ms={}",
                    fallback.message_id,
                    fallback.channel_requirement.is_some(),
                    self.gate_grace_window.as_millis()
                );
                self.logged_waiting_stage = true;
            }
            self.last_fallback = Some(fallback.clone());

            if elapsed.saturating_sub(first_seen) >= self.gate_grace_window {
                return PollDecision::ReturnFallback(fallback);
            }
        }

        PollDecision::WaitMore
    }

    pub(crate) fn take_fallback(self) -> Option<ParsedBotOutcome> {
        self.last_fallback
    }
}

pub(crate) fn evaluate_incoming_messages(
    incoming: &[IncomingBotMessage],
    min_msg_id: i64,
    sent_msg_id: Option<i64>,
    bot_username: &str,
    page: i64,
) -> EvaluatedPoll {
    let mut fresh: Vec<&IncomingBotMessage> = incoming
        .iter()
        .filter(|m| {
            if m.raw.message_id <= min_msg_id {
                return false;
            }
            if let (Some(expected), Some(actual)) = (sent_msg_id, m.reply_to_msg_id) {
                if actual != expected {
                    return false;
                }
            }
            true
        })
        .collect();
    // Evaluate newest messages first
    fresh.sort_by(|a, b| b.raw.message_id.cmp(&a.raw.message_id));

    let mut best_with_candidates: Option<ParsedBotOutcome> = None;
    let mut latest_non_candidate: Option<ParsedBotOutcome> = None;

    for msg in fresh {
        let (candidates, title_groups, pagination, channel_requirement) =
            parse_bot_response(&msg.raw, bot_username, page);
        let outcome = ParsedBotOutcome {
            message_id: msg.raw.message_id,
            candidates,
            title_groups,
            pagination,
            channel_requirement,
        };

        if !outcome.candidates.is_empty() {
            best_with_candidates = Some(outcome);
            break;
        } else if latest_non_candidate.is_none()
            || (latest_non_candidate
                .as_ref()
                .is_some_and(|prev| prev.channel_requirement.is_none())
                && outcome.channel_requirement.is_some())
        {
            latest_non_candidate = Some(outcome);
        }
    }

    EvaluatedPoll {
        best_with_candidates,
        latest_non_candidate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_button(name: &str, cb: &str) -> RawInlineButton {
        RawInlineButton {
            text: name.to_string(),
            callback_data: Some(cb.to_string()),
            url: None,
        }
    }

    fn url_button(name: &str, url: &str) -> RawInlineButton {
        RawInlineButton {
            text: name.to_string(),
            callback_data: None,
            url: Some(url.to_string()),
        }
    }

    fn incoming_msg(
        message_id: i64,
        text: &str,
        buttons: Vec<RawInlineButton>,
        reply_to_msg_id: Option<i64>,
    ) -> IncomingBotMessage {
        IncomingBotMessage {
            raw: RawBotMessage {
                message_id,
                text: text.to_string(),
                buttons,
            },
            reply_to_msg_id,
        }
    }

    #[test]
    fn test_ignores_stale_messages_from_earlier_searches() {
        let min_msg_id = 100;
        let stale_msg = incoming_msg(
            99,
            "Old search results",
            vec![file_button("Old Movie 2020 1080p (1.5 GB)", "old_1")],
            None,
        );

        let eval = evaluate_incoming_messages(&[stale_msg], min_msg_id, Some(100), "Spoty_xbot", 1);
        assert!(eval.best_with_candidates.is_none());
        assert!(eval.latest_non_candidate.is_none());

        let mut state = SearchPollState::new(Duration::from_secs(6));
        assert!(matches!(
            state.on_poll(eval, Duration::from_millis(800)),
            PollDecision::WaitMore
        ));
    }

    #[test]
    fn test_ignores_reply_to_different_search_message() {
        let min_msg_id = 150;
        let sent_msg_id = Some(150);
        // Arrives after min_msg_id=150, but explicitly replies to an earlier search (145)
        let other_search_reply = incoming_msg(
            151,
            "Search Results: Other Movie",
            vec![file_button("Other Movie (2022) 1080p (2.0 GB) mkv", "other_1")],
            Some(145),
        );

        let eval = evaluate_incoming_messages(
            &[other_search_reply],
            min_msg_id,
            sent_msg_id,
            "Spoty_xbot",
            1,
        );
        assert!(eval.best_with_candidates.is_none());
        assert!(eval.latest_non_candidate.is_none());
    }

    #[test]
    fn test_gate_message_followed_by_file_list_message() {
        let min_msg_id = 200;
        let mut state = SearchPollState::new(Duration::from_secs(6));

        // Poll 1: Bot sends a gate/status message first
        let gate_msg = incoming_msg(
            201,
            "Please join our updates channel @spoty_updates to continue",
            vec![url_button("Join Channel", "https://t.me/spoty_updates")],
            Some(200),
        );
        let eval1 = evaluate_incoming_messages(
            &[gate_msg.clone()],
            min_msg_id,
            Some(200),
            "Spoty_xbot",
            1,
        );
        assert!(eval1.best_with_candidates.is_none());
        assert!(eval1.latest_non_candidate.is_some());
        assert!(matches!(
            state.on_poll(eval1, Duration::from_millis(800)),
            PollDecision::WaitMore
        ));

        // Poll 2: Bot sends the actual file list right after
        let files_msg = incoming_msg(
            202,
            "Search Results: Interstellar\nPage: 1/1",
            vec![
                file_button("Interstellar (2014) 1080p BluRay (2.4 GB) mkv", "dl_1"),
                file_button("Interstellar (2014) 720p Web-DL (1.1 GB) mp4", "dl_2"),
            ],
            Some(200),
        );
        let eval2 = evaluate_incoming_messages(
            &[files_msg, gate_msg],
            min_msg_id,
            Some(200),
            "Spoty_xbot",
            1,
        );
        match state.on_poll(eval2, Duration::from_millis(1600)) {
            PollDecision::ReturnCandidates(outcome) => {
                assert_eq!(outcome.message_id, 202);
                assert_eq!(outcome.candidates.len(), 2);
            }
            other => panic!("Expected ReturnCandidates, got {:?}", other),
        }
    }

    #[test]
    fn test_gate_message_returns_channel_requirement_after_grace_window() {
        let min_msg_id = 300;
        let mut state = SearchPollState::new(Duration::from_secs(6));

        let gate_msg = incoming_msg(
            301,
            "Join @spoty_updates before searching",
            vec![url_button("Join Channel", "https://t.me/spoty_updates")],
            None,
        );

        let eval1 = evaluate_incoming_messages(
            &[gate_msg.clone()],
            min_msg_id,
            Some(300),
            "Spoty_xbot",
            1,
        );
        assert!(matches!(
            state.on_poll(eval1, Duration::from_millis(800)),
            PollDecision::WaitMore
        ));

        let eval2 = evaluate_incoming_messages(&[gate_msg], min_msg_id, Some(300), "Spoty_xbot", 1);
        match state.on_poll(eval2, Duration::from_millis(6900)) {
            PollDecision::ReturnFallback(outcome) => {
                assert_eq!(outcome.message_id, 301);
                assert!(outcome.candidates.is_empty());
                assert!(outcome.channel_requirement.is_some());
            }
            other => panic!("Expected ReturnFallback, got {:?}", other),
        }
    }

    fn make_cand(
        id: &str,
        bot: &str,
        msg_id: i64,
        display_text: &str,
        quality: &str,
        size_bytes: i64,
        cb: Option<&str>,
        start: Option<&str>,
    ) -> crate::models::search::SearchCandidate {
        crate::models::search::SearchCandidate {
            candidate_id: id.to_string(),
            source_bot: bot.to_string(),
            source_message_id: msg_id,
            start_payload: start.map(|s| s.to_string()),
            callback_data: cb.map(|s| s.to_string()),
            display_text: display_text.to_string(),
            title: "Inception".to_string(),
            size: Some(format!("{:.2} GB", size_bytes as f64 / (1024.0 * 1024.0 * 1024.0))),
            size_bytes: Some(size_bytes),
            quality: quality.to_string(),
            language: Some("English".to_string()),
            extension: Some("mkv".to_string()),
            container: Some("mkv".to_string()),
            browser_playable: false,
            playback_mode: "external".to_string(),
            compatibility_reason: None,
            page_number: 1,
            media_type: None,
            original_filename: None,
            season: None,
            episode: None,
            episode_title: None,
        }
    }

    #[test]
    fn test_combines_both_bots_deduplicates_and_preserves_source_bot_data() {
        let spoty_resp = SearchResponse {
            query: "Inception".to_string(),
            candidates: vec![
                make_cand(
                    "spoty-1",
                    "Spoty_xbot",
                    10,
                    "Inception (2010) 1080p BluRay.mkv",
                    "1080P",
                    2_400_000_000,
                    Some("cb_spoty_1"),
                    None,
                ),
                make_cand(
                    "spoty-2",
                    "Spoty_xbot",
                    10,
                    "Inception (2010) 720p WebRip.mkv",
                    "720P",
                    1_100_000_000,
                    None,
                    Some("start_spoty_2"),
                ),
            ],
            ..Default::default()
        };

        let magic_resp = SearchResponse {
            query: "Inception".to_string(),
            candidates: vec![
                // Duplicate of spoty-1 -> should be deduplicated
                make_cand(
                    "magic-dup",
                    "MagicMovies1Bot",
                    25,
                    "Inception (2010) 1080p BluRay.mkv",
                    "1080P",
                    2_400_000_000,
                    Some("cb_magic_dup"),
                    None,
                ),
                // Unique MagicMovies1Bot release -> must keep MagicMovies1Bot source & payload
                make_cand(
                    "magic-uniq",
                    "MagicMovies1Bot",
                    25,
                    "Inception (2010) 2160p 4K Remux.mkv",
                    "2160P",
                    18_000_000_000,
                    Some("cb_magic_4k"),
                    None,
                ),
            ],
            ..Default::default()
        };

        let combined = combine_bot_search_results(
            "Inception",
            vec![("Spoty_xbot", Ok(spoty_resp)), ("MagicMovies1Bot", Ok(magic_resp))],
            42,
        )
        .expect("Combined search should succeed");

        assert_eq!(combined.error, None);
        assert_eq!(combined.candidates.len(), 3);

        let magic_item = combined
            .candidates
            .iter()
            .find(|c| c.candidate_id == "magic-uniq")
            .expect("MagicMovies1Bot candidate should be present");
        assert_eq!(magic_item.source_bot, "MagicMovies1Bot");
        assert_eq!(magic_item.source_message_id, 25);
        assert_eq!(magic_item.callback_data.as_deref(), Some("cb_magic_4k"));
    }

    #[test]
    fn test_partial_failure_returns_other_bots_files_with_warning() {
        let magic_resp = SearchResponse {
            query: "Inception".to_string(),
            candidates: vec![make_cand(
                "magic-1",
                "MagicMovies1Bot",
                33,
                "Inception (2010) 1080p BluRay.mkv",
                "1080P",
                2_400_000_000,
                None,
                Some("magic_start_1"),
            )],
            ..Default::default()
        };

        let res = combine_bot_search_results(
            "Inception",
            vec![
                ("Spoty_xbot", Err(TelegramSearchError::Timeout("Spoty_xbot".to_string(), 12))),
                ("MagicMovies1Bot", Ok(magic_resp)),
            ],
            7,
        )
        .expect("Partial failure must still return usable files");

        assert_eq!(res.candidates.len(), 1);
        assert_eq!(res.candidates[0].source_bot, "MagicMovies1Bot");
        assert!(res.error.as_deref().unwrap_or("").contains("Spoty_xbot"));
    }
}
