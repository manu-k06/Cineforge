use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::models::delivery::{CandidateDeliveryRequest, CandidateDeliveryResponse};
use crate::models::search::{
    ChannelAccessStatus, ChannelGateResponse, SearchResponse, SearchSuggestionsResponse,
    SelectedResultRequest, SelectedResultResponse, TvBotStepResponse, TvDeliverRequest,
    TvEpisodesPollResponse, TvStepRequest,
};
use crate::services::channel_gate::RetryActionKind;
use crate::services::telegram_delivery::{
    JoinChannelOutcome, TelegramDeliveryError, TelegramDeliveryService,
};
use crate::services::telegram_search::{TelegramSearchError, TelegramSearchService};
use crate::services::telegram_tv_search::{TelegramTvSearchError, TelegramTvSearchService};

#[derive(Debug, Deserialize)]
pub struct SearchQueryParams {
    pub q: Option<String>,
    pub query: Option<String>,
    pub page: Option<i64>,
    pub max_pages: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct SuggestionQueryParams {
    pub q: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct VersionsQueryParams {
    pub title: String,
    pub max_pages: Option<i64>,
}

pub struct SearchApiState {
    pub search_service: Arc<TelegramSearchService>,
    pub tv_search_service: Arc<TelegramTvSearchService>,
    pub delivery_service: Arc<TelegramDeliveryService>,
    pub axum_port: u16,
}

fn map_tv_error(err: TelegramTvSearchError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        TelegramTvSearchError::NotConnected => (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "detail": "Your Telegram account is not connected. Please connect your account in Cineforge settings to search TV shows."
            })),
        ),
        TelegramTvSearchError::SessionInvalid => (
            StatusCode::CONFLICT,
            Json(json!({ "detail": err.to_string() })),
        ),
        TelegramTvSearchError::EpisodeNotFound | TelegramTvSearchError::ShowMatchNotFound(_, _) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "detail": err.to_string() })),
        ),
        TelegramTvSearchError::Timeout(_, _) => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({ "detail": err.to_string() })),
        ),
        TelegramTvSearchError::General(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": msg })),
        ),
    }
}

fn map_search_error(err: TelegramSearchError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        TelegramSearchError::NotConnected => (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "detail": "Your Telegram account is not connected. Please connect your account in Cineforge settings to search."
            })),
        ),
        TelegramSearchError::RateLimited(secs) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "detail": format!("Telegram rate limit reached. Please wait {} seconds before trying again.", secs)
            })),
        ),
        TelegramSearchError::Timeout(bot, secs) => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({
                "detail": format!("Telegram bot @{} did not respond within {} seconds. It may be offline or rate-limiting.", bot, secs)
            })),
        ),
        TelegramSearchError::General(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": msg })),
        ),
    }
}

fn map_delivery_error(err: TelegramDeliveryError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        TelegramDeliveryError::NotConnected => (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "detail": "Your Telegram account is not connected. Please connect your account in Cineforge settings to start streaming."
            })),
        ),
        TelegramDeliveryError::ChannelRequirement(req) => (
            StatusCode::FORBIDDEN,
            Json(json!({
                "detail": format!("Channel membership required: {}", req.message),
                "channel_requirement": req
            })),
        ),
        TelegramDeliveryError::ChannelAccess(gate) => (
            StatusCode::FORBIDDEN,
            Json(json!({
                "detail": gate.message,
                "status": gate.status,
                "channels": gate.channels,
                "retry_available": gate.retry_available,
                "approval_required": gate.approval_required,
                "message": gate.message,
                "flow_id": gate.flow_id,
                "retry_after_seconds": gate.retry_after_seconds,
                "channel_access": gate,
            })),
        ),
        TelegramDeliveryError::Timeout(bot, secs) => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({
                "detail": format!("Bot @{} did not deliver media within {} seconds. It may be offline or rate-limiting.", bot, secs)
            })),
        ),
        TelegramDeliveryError::RateLimited(secs) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "detail": format!("Telegram rate limit reached. Please wait {} seconds before trying again.", secs)
            })),
        ),
        TelegramDeliveryError::FileUnavailable(msg) => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "detail": msg,
                "code": "FILE_UNAVAILABLE"
            })),
        ),
        TelegramDeliveryError::General(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": msg })),
        ),
    }
}

async fn search_movies_handler(
    State(state): State<Arc<SearchApiState>>,
    Query(params): Query<SearchQueryParams>,
) -> Result<Json<SearchResponse>, (StatusCode, Json<serde_json::Value>)> {
    let q = params
        .q
        .or(params.query)
        .unwrap_or_default()
        .trim()
        .to_string();

    let page = params.page.unwrap_or(1).clamp(1, 10);
    let max_pages = params.max_pages.unwrap_or(2).clamp(1, 5);

    state
        .search_service
        .search_movies_with_gate(&q, page, max_pages, &state.delivery_service)
        .await
        .map(Json)
        .map_err(map_search_error)
}

async fn get_suggestions_handler(
    State(state): State<Arc<SearchApiState>>,
    Query(params): Query<SuggestionQueryParams>,
) -> Json<SearchSuggestionsResponse> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let limit = params.limit.unwrap_or(5).clamp(1, 10);

    Json(state.search_service.get_suggestions(&q, limit).await)
}

async fn select_candidate_handler(
    State(state): State<Arc<SearchApiState>>,
    Json(payload): Json<SelectedResultRequest>,
) -> Result<Json<SelectedResultResponse>, (StatusCode, Json<serde_json::Value>)> {
    state
        .search_service
        .select_candidate(&payload)
        .await
        .map(Json)
        .map_err(map_search_error)
}

async fn find_versions_handler(
    State(state): State<Arc<SearchApiState>>,
    Query(params): Query<VersionsQueryParams>,
) -> Result<Json<SearchResponse>, (StatusCode, Json<serde_json::Value>)> {
    let title = params.title.trim().to_string();
    let max_pages = params.max_pages.unwrap_or(3).clamp(1, 5);

    state
        .search_service
        .search_movies_with_gate(&title, 1, max_pages, &state.delivery_service)
        .await
        .map(Json)
        .map_err(map_search_error)
}

async fn deliver_candidate_handler(
    State(state): State<Arc<SearchApiState>>,
    Json(payload): Json<CandidateDeliveryRequest>,
) -> Result<Json<CandidateDeliveryResponse>, (StatusCode, Json<serde_json::Value>)> {
    state
        .delivery_service
        .deliver_candidate(&payload, state.axum_port)
        .await
        .map(Json)
        .map_err(map_delivery_error)
}

#[derive(Debug, serde::Deserialize)]
pub struct JoinChannelRequest {
    pub channel_url: String,
}

#[derive(Debug, serde::Serialize)]
pub struct JoinChannelResponse {
    pub success: bool,
    pub outcome: String,
    pub message: String,
}

async fn join_channel_handler(
    State(state): State<Arc<SearchApiState>>,
    Json(payload): Json<JoinChannelRequest>,
) -> Result<Json<JoinChannelResponse>, (StatusCode, Json<serde_json::Value>)> {
    match state.delivery_service.join_channel_from_url(&payload.channel_url).await {
        Ok(outcome) => {
            let (outcome_str, msg) = match outcome {
                JoinChannelOutcome::JoinedPublic(u) => ("joined_public", format!("Joined channel @{u}")),
                JoinChannelOutcome::JoinedPrivate(_) => ("joined_private", "Joined private channel via invite".to_string()),
                JoinChannelOutcome::AlreadyParticipant => ("already_participant", "Already a member of this channel".to_string()),
                JoinChannelOutcome::RequestSent => ("request_sent", "Join request sent (admin approval required)".to_string()),
            };
            Ok(Json(JoinChannelResponse {
                success: true,
                outcome: outcome_str.to_string(),
                message: msg,
            }))
        }
        Err(e) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": e })),
        )),
    }
}

#[derive(Debug, Deserialize)]
pub struct TvEpisodesQueryParams {
    pub session_id: String,
}

#[derive(Debug, Deserialize)]
pub struct TvSearchQueryParams {
    pub q: Option<String>,
    pub query: Option<String>,
    pub year: Option<i32>,
    #[serde(rename = "type")]
    pub media_type: Option<String>,
}

async fn tv_search_handler(
    State(state): State<Arc<SearchApiState>>,
    Query(params): Query<TvSearchQueryParams>,
) -> Result<Json<TvBotStepResponse>, (StatusCode, Json<serde_json::Value>)> {
    let query = params.q.or(params.query).unwrap_or_default();
    if query.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "Show query 'q' is required." })),
        ));
    }
    state
        .tv_search_service
        .start_tv_search_with_context(&query, params.year, params.media_type.as_deref())
        .await
        .map(Json)
        .map_err(map_tv_error)
}

async fn tv_step_handler(
    State(state): State<Arc<SearchApiState>>,
    Json(payload): Json<TvStepRequest>,
) -> Result<Json<TvBotStepResponse>, (StatusCode, Json<serde_json::Value>)> {
    state
        .tv_search_service
        .advance_tv_step(&payload)
        .await
        .map(Json)
        .map_err(map_tv_error)
}

async fn tv_episodes_handler(
    State(state): State<Arc<SearchApiState>>,
    Query(params): Query<TvEpisodesQueryParams>,
) -> Result<Json<TvEpisodesPollResponse>, (StatusCode, Json<serde_json::Value>)> {
    state
        .tv_search_service
        .poll_tv_episodes(&params.session_id)
        .await
        .map(Json)
        .map_err(map_tv_error)
}

async fn tv_deliver_handler(
    State(state): State<Arc<SearchApiState>>,
    Json(payload): Json<TvDeliverRequest>,
) -> Result<Json<CandidateDeliveryResponse>, (StatusCode, Json<serde_json::Value>)> {
    let saved = state
        .tv_search_service
        .resolve_saved_episode(&payload.tv_session_id, &payload.candidate_id)
        .await
        .map_err(map_tv_error)?;

    match state
        .delivery_service
        .deliver_verified_message(
            &saved.source_bot,
            saved.source_message_id,
            Some(&saved.title),
            state.axum_port,
        )
        .await
    {
        Ok(res) => Ok(Json(res)),
        Err(TelegramDeliveryError::ChannelAccess(mut gate)) => {
            if let Ok((expected_gen, scope)) =
                state.delivery_service.channel_gate().sync_account_scope().await
            {
                let flow_id = state
                    .delivery_service
                    .channel_gate()
                    .register_flow(
                        RetryActionKind::DeliverTvEpisode {
                            tv_session_id: payload.tv_session_id.clone(),
                            candidate_id: payload.candidate_id.clone(),
                        },
                        &scope,
                        expected_gen,
                    )
                    .await;
                gate.flow_id = Some(flow_id);
            }
            Err(map_delivery_error(TelegramDeliveryError::ChannelAccess(gate)))
        }
        Err(TelegramDeliveryError::NotConnected) => Err(map_delivery_error(
            TelegramDeliveryError::NotConnected,
        )),
        Err(err) => Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({ "detail": err.to_string() })),
        )),
    }
}

#[derive(Debug, Deserialize)]
pub struct ChannelGateRetryRequest {
    pub flow_id: String,
}

async fn channel_gate_retry_handler(
    State(state): State<Arc<SearchApiState>>,
    Json(payload): Json<ChannelGateRetryRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let flow = state
        .delivery_service
        .channel_gate()
        .get_flow(&payload.flow_id)
        .await
        .map_err(|err_kind| {
            let status = err_kind.to_status();
            let gate = ChannelGateResponse {
                status,
                channels: vec![],
                retry_available: status != ChannelAccessStatus::NotConnected,
                approval_required: false,
                message: err_kind.friendly_message(),
                flow_id: None,
                retry_after_seconds: err_kind.retry_after_seconds(),
            };
            (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "detail": gate.message,
                    "channel_access": gate,
                })),
            )
        })?;

    match flow.action {
        RetryActionKind::MovieSearch {
            query,
            page,
            max_pages,
        } => {
            let res = state
                .search_service
                .search_movies_with_gate(&query, page, max_pages, &state.delivery_service)
                .await
                .map_err(map_search_error)?;
            Ok(Json(json!({
                "stage": "movie_search",
                "result": res,
                "channel_access": res.channel_access,
            })))
        }
        RetryActionKind::TvSearch {
            query,
            year,
            media_type,
        } => {
            let res = state
                .tv_search_service
                .start_tv_search_with_context(&query, year, media_type.as_deref())
                .await
                .map_err(map_tv_error)?;
            Ok(Json(json!({
                "stage": "tv_search",
                "result": res,
                "channel_access": res.channel_access,
            })))
        }
        RetryActionKind::TvStep {
            tv_session_id,
            step_message_id,
            callback_data,
        } => {
            let req = TvStepRequest {
                tv_session_id,
                step_message_id,
                callback_data,
            };
            let res = state
                .tv_search_service
                .advance_tv_step(&req)
                .await
                .map_err(map_tv_error)?;
            Ok(Json(json!({
                "stage": "tv_step",
                "result": res,
                "channel_access": res.channel_access,
            })))
        }
        RetryActionKind::TvEpisodes { tv_session_id } => {
            let res = state
                .tv_search_service
                .poll_tv_episodes(&tv_session_id)
                .await
                .map_err(map_tv_error)?;
            Ok(Json(json!({
                "stage": "tv_episodes",
                "result": res,
                "channel_access": res.channel_access,
            })))
        }
        RetryActionKind::DeliverCandidate { request } => {
            let res = state
                .delivery_service
                .deliver_candidate(&request, state.axum_port)
                .await
                .map_err(map_delivery_error)?;
            Ok(Json(json!({
                "stage": "deliver_candidate",
                "result": res,
                "channel_access": serde_json::Value::Null,
            })))
        }
        RetryActionKind::DeliverTvEpisode {
            tv_session_id,
            candidate_id,
        } => {
            let saved = state
                .tv_search_service
                .resolve_saved_episode(&tv_session_id, &candidate_id)
                .await
                .map_err(map_tv_error)?;
            let res = state
                .delivery_service
                .deliver_verified_message(
                    &saved.source_bot,
                    saved.source_message_id,
                    Some(&saved.title),
                    state.axum_port,
                )
                .await
                .map_err(map_delivery_error)?;
            Ok(Json(json!({
                "stage": "deliver_tv_episode",
                "result": res,
                "channel_access": serde_json::Value::Null,
            })))
        }
    }
}

/// Creates the Axum router for search, candidate delivery, and result selection endpoints.
pub fn create_search_router(
    search_service: Arc<TelegramSearchService>,
    delivery_service: Arc<TelegramDeliveryService>,
    axum_port: u16,
) -> Router {
    let tv_search_service = Arc::new(TelegramTvSearchService::new(
        search_service.auth_service(),
        Arc::clone(&delivery_service),
    ));
    let state = Arc::new(SearchApiState {
        search_service,
        tv_search_service,
        delivery_service,
        axum_port,
    });

    Router::new()
        .route("/search", get(search_movies_handler))
        .route("/search/suggestions", get(get_suggestions_handler))
        .route("/search/select", post(select_candidate_handler))
        .route("/search/versions", get(find_versions_handler))
        .route("/search/deliver", post(deliver_candidate_handler))
        .route("/search/fsub/join", post(join_channel_handler))
        .route("/search/channel-gate/retry", post(channel_gate_retry_handler))
        .route("/tv/search", get(tv_search_handler))
        .route("/tv/step", post(tv_step_handler))
        .route("/tv/episodes", get(tv_episodes_handler))
        .route("/tv/deliver", post(tv_deliver_handler))
        .with_state(state)
}
