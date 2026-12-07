use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::models::metadata::MovieMetadata;

/// Structured channel-access state returned consistently across search, TV, and delivery.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChannelAccessStatus {
    ChannelAccessRequired,
    Joining,
    JoinedChecking,
    ApprovalRequired,
    AlreadyMember,
    RateLimited,
    InvalidChannel,
    NotConnected,
    Failed,
}

/// Safe public view of a required Telegram channel (never exposes invite hashes or bot internals).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChannelTargetView {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telegram_url: Option<String>,
    pub state: ChannelAccessStatus,
    #[serde(default)]
    pub approval_required: bool,
}

/// Unified structured channel-access response returned by `/api/search`, `/api/tv/*`, and delivery.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelGateResponse {
    pub status: ChannelAccessStatus,
    #[serde(default)]
    pub channels: Vec<ChannelTargetView>,
    pub retry_available: bool,
    pub approval_required: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

/// Channel membership or access requirement imposed by the bot or Telegram.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ChannelRequirement {
    pub required: bool,
    pub channel_title: Option<String>,
    pub channel_username: Option<String>,
    pub invite_url: Option<String>,
    #[serde(default)]
    pub channel_urls: Vec<String>,
    pub message: String,
    pub retry_callback: Option<String>,
    pub retry_start_payload: Option<String>,
}

impl ChannelRequirement {
    /// Returns all unique channel URLs extracted from the gate message.
    pub fn all_channel_urls(&self) -> Vec<String> {
        if !self.channel_urls.is_empty() {
            return self.channel_urls.clone();
        }
        if let Some(ref url) = self.invite_url {
            return vec![url.clone()];
        }
        if let Some(ref u) = self.channel_username {
            return vec![format!("https://t.me/{}", u.trim_start_matches('@'))];
        }
        Vec::new()
    }
}

impl std::fmt::Display for ChannelRequirement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(ref title) = self.channel_title {
            write!(f, "{}: {}", title, self.message)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

/// A parsed, normalized media stream candidate discovered from the Telegram bot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchCandidate {
    pub candidate_id: String,
    pub source_bot: String,
    pub source_message_id: i64,
    pub start_payload: Option<String>,
    pub callback_data: Option<String>,
    pub display_text: String,
    pub title: String,
    pub size: Option<String>,
    pub size_bytes: Option<i64>,
    pub quality: String,
    pub language: Option<String>,
    pub extension: Option<String>,
    pub container: Option<String>,
    pub browser_playable: bool,
    pub playback_mode: String,
    pub compatibility_reason: Option<String>,
    pub page_number: i64,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub original_filename: Option<String>,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    #[serde(default)]
    pub episode_title: Option<String>,
}

/// Pagination information extracted from bot responses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SearchPaginationInfo {
    pub current_page: i64,
    pub total_pages: i64,
    pub total_results: i64,
    pub has_next: bool,
    pub has_prev: bool,
    pub next_callback_data: Option<String>,
    pub prev_callback_data: Option<String>,
    pub source_message_id: Option<i64>,
}

/// Unified response model for search requests returned to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SearchResponse {
    pub query: String,
    pub candidates: Vec<SearchCandidate>,
    pub title_groups: HashMap<String, Vec<SearchCandidate>>,
    pub pagination: Option<SearchPaginationInfo>,
    pub channel_requirement: Option<ChannelRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_access: Option<ChannelGateResponse>,
    pub metadata_enrichment: HashMap<String, MovieMetadata>,
    pub is_cached: bool,
    pub error: Option<String>,
}

/// Request to validate and select a candidate for upcoming playback / delivery.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SelectedResultRequest {
    pub candidate_id: String,
    pub source_bot: Option<String>,
    pub source_message_id: Option<i64>,
    pub start_payload: Option<String>,
    pub callback_data: Option<String>,
    pub source_url: Option<String>,
    #[serde(rename = "type")]
    pub selection_type: Option<String>,
}

/// Response returned after resolving and validating candidate selection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SelectedResultResponse {
    pub status: String, // "resolved", "action_required", "error"
    pub resolved_type: String, // "callback", "telegram_deep_link", "url"
    pub target_bot: String,
    pub action_summary: String,
    pub details: serde_json::Value,
    pub channel_requirement: Option<ChannelRequirement>,
}

/// Search autocomplete suggestion item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchSuggestionItem {
    pub id: i64,
    pub title: String,
    pub year: Option<String>,
    pub rating: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub media_type: String,
    pub overview: String,
}

/// Search autocomplete response model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchSuggestionsResponse {
    pub query: String,
    pub suggestions: Vec<SearchSuggestionItem>,
}

/// Interactive step stage for the `@hosicocat3bot` TV bot flow.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TvStepKind {
    ShowMatch,
    Language,
    Season,
    Quality,
    Selection,
    Episodes,
}

/// Selectable inline option returned by the TV bot for the current step.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TvStepOption {
    pub label: String,
    pub callback_data: Option<String>,
    pub url: Option<String>,
}

/// Request to advance the active TV bot session by clicking one inline button.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TvStepRequest {
    pub tv_session_id: String,
    pub step_message_id: i64,
    pub callback_data: String,
}

/// Request to deliver a specific episode from a saved TV search session.
/// Intentionally omits `source_bot` / `source_message_id` so the frontend cannot
/// supply arbitrary Telegram targets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TvDeliverRequest {
    pub tv_session_id: String,
    pub candidate_id: String,
}

/// Unified response for `/api/tv/search` and `/api/tv/step`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TvBotStepResponse {
    pub tv_session_id: String,
    pub step: TvStepKind,
    pub step_message_id: i64,
    pub prompt: String,
    #[serde(default)]
    pub options: Vec<TvStepOption>,
    #[serde(default)]
    pub episodes: Vec<SearchCandidate>,
    #[serde(default)]
    pub episodes_pending: bool,
    #[serde(default)]
    pub episodes_partial: bool,
    #[serde(default)]
    pub cursor_msg_id: i64,
    pub pagination: Option<SearchPaginationInfo>,
    pub channel_requirement: Option<ChannelRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_access: Option<ChannelGateResponse>,
}

/// Incremental episode polling response for `/api/tv/episodes`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TvEpisodesPollResponse {
    pub tv_session_id: String,
    #[serde(default)]
    pub episodes: Vec<SearchCandidate>,
    #[serde(default)]
    pub episodes_pending: bool,
    #[serde(default)]
    pub episodes_partial: bool,
    #[serde(default)]
    pub cursor_msg_id: i64,
    pub pagination: Option<SearchPaginationInfo>,
    pub channel_requirement: Option<ChannelRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_access: Option<ChannelGateResponse>,
}
