use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;

use crate::services::library_db::{LibraryDbService, WatchHistoryItem, WatchlistItem};

#[derive(Debug, Deserialize)]
pub struct ProfileQuery {
    pub profile: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SaveHistoryPayload {
    pub profile: Option<String>,
    #[serde(flatten)]
    pub item: WatchHistoryItem,
}

#[derive(Debug, Deserialize)]
pub struct SaveWatchlistPayload {
    pub profile: Option<String>,
    #[serde(flatten)]
    pub item: WatchlistItem,
}

#[derive(Debug, Deserialize)]
pub struct MigrateLibraryPayload {
    pub profile: Option<String>,
    #[serde(default)]
    pub history: Vec<WatchHistoryItem>,
    #[serde(default)]
    pub watchlist: Vec<WatchlistItem>,
}

pub fn create_library_router(db: Arc<LibraryDbService>) -> Router {
    Router::new()
        .route("/history", get(get_history).post(save_history).delete(clear_history))
        .route("/history/{title}", delete(delete_history_item))
        .route("/history/migrate", post(migrate_library))
        .route("/watchlist", get(get_watchlist).post(save_watchlist))
        .route("/watchlist/{title}", delete(delete_watchlist_item))
        .with_state(db)
}

async fn get_history(
    State(db): State<Arc<LibraryDbService>>,
    Query(query): Query<ProfileQuery>,
) -> impl IntoResponse {
    match db.get_watch_history(query.profile.as_deref()) {
        Ok(history) => (StatusCode::OK, Json(serde_json::json!({ "history": history }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn save_history(
    State(db): State<Arc<LibraryDbService>>,
    Query(query): Query<ProfileQuery>,
    Json(payload): Json<SaveHistoryPayload>,
) -> impl IntoResponse {
    let profile = payload.profile.as_deref().or(query.profile.as_deref());
    match db.upsert_watch_history(profile, payload.item) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn delete_history_item(
    State(db): State<Arc<LibraryDbService>>,
    Path(title): Path<String>,
    Query(query): Query<ProfileQuery>,
) -> impl IntoResponse {
    match db.delete_watch_history(query.profile.as_deref(), &title) {
        Ok(deleted) => (StatusCode::OK, Json(serde_json::json!({ "deleted": deleted }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn clear_history(
    State(db): State<Arc<LibraryDbService>>,
    Query(query): Query<ProfileQuery>,
) -> impl IntoResponse {
    match db.clear_watch_history(query.profile.as_deref()) {
        Ok(cleared) => (StatusCode::OK, Json(serde_json::json!({ "cleared": cleared }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn get_watchlist(
    State(db): State<Arc<LibraryDbService>>,
    Query(query): Query<ProfileQuery>,
) -> impl IntoResponse {
    match db.get_watchlist(query.profile.as_deref()) {
        Ok(watchlist) => (StatusCode::OK, Json(serde_json::json!({ "watchlist": watchlist }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn save_watchlist(
    State(db): State<Arc<LibraryDbService>>,
    Query(query): Query<ProfileQuery>,
    Json(payload): Json<SaveWatchlistPayload>,
) -> impl IntoResponse {
    let profile = payload.profile.as_deref().or(query.profile.as_deref());
    match db.upsert_watchlist(profile, payload.item) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn delete_watchlist_item(
    State(db): State<Arc<LibraryDbService>>,
    Path(title): Path<String>,
    Query(query): Query<ProfileQuery>,
) -> impl IntoResponse {
    match db.delete_watchlist(query.profile.as_deref(), &title) {
        Ok(deleted) => (StatusCode::OK, Json(serde_json::json!({ "deleted": deleted }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}

async fn migrate_library(
    State(db): State<Arc<LibraryDbService>>,
    Query(query): Query<ProfileQuery>,
    Json(payload): Json<MigrateLibraryPayload>,
) -> impl IntoResponse {
    let profile = payload.profile.as_deref().or(query.profile.as_deref());
    match db.migrate_legacy_items(profile, payload.history, payload.watchlist) {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "detail": err })),
        )
            .into_response(),
    }
}
