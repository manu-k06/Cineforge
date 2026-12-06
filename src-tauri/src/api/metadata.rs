use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::models::metadata::{
    MetadataStatusResponse, MovieMetadata, TitleSearchResponse, TitleSearchResult,
    TmdbTitleSearchResponse, TrendingMoviesResponse,
};
use crate::services::cinemeta::CinemetaService;
use crate::services::tmdb::{TmdbService, TmdbTitleSearchError};

#[derive(Clone)]
pub struct MetadataState {
    pub tmdb: Arc<TmdbService>,
    pub cinemeta: Arc<CinemetaService>,
}

#[derive(Debug, Deserialize)]
pub struct MovieQuery {
    pub title: Option<String>,
    pub year: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct TrendingQuery {
    #[serde(default = "default_time_window")]
    pub time_window: String,
    #[serde(default = "default_page")]
    pub page: i64,
}

fn default_time_window() -> String {
    "week".to_string()
}

fn default_page() -> i64 {
    1
}

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    #[serde(default = "default_page")]
    pub page: i64,
}

#[derive(Debug, Deserialize)]
pub struct DiscoverQuery {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_sort_by")]
    pub sort_by: String,
    #[serde(default = "default_page")]
    pub page: i64,
}

fn default_language() -> String {
    "ml".to_string()
}

fn default_sort_by() -> String {
    "popularity.desc".to_string()
}

async fn get_status(State(state): State<MetadataState>) -> Json<MetadataStatusResponse> {
    Json(state.tmdb.get_status())
}

async fn get_movie(
    State(state): State<MetadataState>,
    Query(query): Query<MovieQuery>,
) -> Result<Json<MovieMetadata>, (StatusCode, Json<serde_json::Value>)> {
    let title = query.title.unwrap_or_default().trim().to_string();
    if title.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "Movie title parameter 'title' is required" })),
        ));
    }

    let meta = state.tmdb.search_and_get_metadata(&title, query.year).await;
    Ok(Json(meta))
}

async fn get_trending(
    State(state): State<MetadataState>,
    Query(query): Query<TrendingQuery>,
) -> Json<TrendingMoviesResponse> {
    let window = if query.time_window == "day" { "day" } else { "week" };
    let page = query.page.clamp(1, 10);
    Json(state.tmdb.get_trending_movies(window, page).await)
}

async fn get_popular(
    State(state): State<MetadataState>,
    Query(query): Query<PageQuery>,
) -> Json<TrendingMoviesResponse> {
    let page = query.page.clamp(1, 10);
    Json(state.tmdb.get_popular_movies(page).await)
}

async fn get_top_rated(
    State(state): State<MetadataState>,
    Query(query): Query<PageQuery>,
) -> Json<TrendingMoviesResponse> {
    let page = query.page.clamp(1, 10);
    Json(state.tmdb.get_top_rated_movies(page).await)
}

async fn get_discover(
    State(state): State<MetadataState>,
    Query(query): Query<DiscoverQuery>,
) -> Json<TrendingMoviesResponse> {
    let page = query.page.clamp(1, 10);
    Json(state.tmdb.discover_movies(&query.language, &query.sort_by, page).await)
}

#[derive(Debug, Deserialize)]
pub struct TitleSearchQuery {
    pub q: Option<String>,
    #[serde(rename = "type")]
    pub media_type: Option<String>,
    #[serde(default = "default_page")]
    pub page: i64,
}

async fn search_titles(
    State(state): State<MetadataState>,
    Query(query): Query<TitleSearchQuery>,
) -> Result<Json<TmdbTitleSearchResponse>, (StatusCode, Json<serde_json::Value>)> {
    let q = query.q.unwrap_or_default().trim().to_string();
    if q.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "Search query 'q' is required." })),
        ));
    }

    let page = query.page.clamp(1, 10);
    match state.tmdb.search_titles(&q, query.media_type.as_deref(), page).await {
        Ok(res) => Ok(Json(res)),
        Err(TmdbTitleSearchError::NotConfigured) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "detail": "TMDb title search is not configured. Add TMDB_API_KEY in your .env file."
            })),
        )),
        Err(TmdbTitleSearchError::RateLimited(secs)) => Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "detail": format!("TMDb rate limit reached. Please wait {} seconds and try again.", secs)
            })),
        )),
        Err(TmdbTitleSearchError::Upstream(msg)) => Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({ "detail": msg })),
        )),
    }
}

async fn search_catalog_titles(
    State(state): State<MetadataState>,
    Query(query): Query<TitleSearchQuery>,
) -> Result<Json<TitleSearchResponse>, (StatusCode, Json<serde_json::Value>)> {
    let q = query.q.unwrap_or_default().trim().to_string();
    if q.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "Search query 'q' is required." })),
        ));
    }

    let page = query.page.clamp(1, 10);
    if page == 1 {
        if let Ok(cinemeta_results) = state
            .cinemeta
            .search_titles(&q, query.media_type.as_deref())
            .await
        {
            if !cinemeta_results.is_empty() {
                return Ok(Json(TitleSearchResponse {
                    query: q,
                    results: cinemeta_results,
                    page: 1,
                    total_pages: 1,
                    source: "cinemeta".to_string(),
                }));
            }
        }
    }

    match state
        .tmdb
        .search_titles(&q, query.media_type.as_deref(), page)
        .await
    {
        Ok(res) => Ok(Json(TitleSearchResponse {
            query: res.query,
            results: res.results.into_iter().map(TitleSearchResult::from).collect(),
            page: res.page,
            total_pages: res.total_pages,
            source: "tmdb".to_string(),
        })),
        Err(TmdbTitleSearchError::NotConfigured) => Ok(Json(TitleSearchResponse {
            query: q,
            results: Vec::new(),
            page,
            total_pages: 1,
            source: "cinemeta".to_string(),
        })),
        Err(TmdbTitleSearchError::RateLimited(secs)) => Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "detail": format!("Metadata rate limit reached. Please wait {} seconds and try again.", secs)
            })),
        )),
        Err(TmdbTitleSearchError::Upstream(msg)) => Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({ "detail": msg })),
        )),
    }
}

#[derive(Debug, Deserialize)]
pub struct DetailsQuery {
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    #[serde(rename = "type")]
    pub media_type: Option<String>,
    pub title: Option<String>,
    pub year: Option<i32>,
}

async fn get_title_details(
    State(state): State<MetadataState>,
    Query(query): Query<DetailsQuery>,
) -> Result<Json<MovieMetadata>, (StatusCode, Json<serde_json::Value>)> {
    let imdb_id = query
        .imdb_id
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let title = query.title.unwrap_or_default().trim().to_string();
    let media_type = query
        .media_type
        .as_deref()
        .unwrap_or("movie");

    if imdb_id.is_none() && title.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "Either 'imdb_id' or 'title' is required." })),
        ));
    }

    if let Some(id) = imdb_id {
        if let Ok(Some(mut meta)) = state.cinemeta.get_meta(media_type, id).await {
            let effective_tmdb_id = meta.tmdb_id.or(query.tmdb_id);
            if let Some(tid) = effective_tmdb_id {
                meta.tmdb_id = Some(tid);
                if !meta.cast.is_empty() {
                    let tmdb_cast = state.tmdb.get_credits_by_tmdb_id(tid, media_type).await;
                    meta.cast = TmdbService::merge_cast_photos(meta.cast, &tmdb_cast);
                }
            }

            let needs_fallback_fields = meta.overview.is_none()
                || meta.poster_url.is_none()
                || meta.backdrop_url.is_none();
            if needs_fallback_fields && !title.is_empty() {
                let fallback_year = query
                    .year
                    .or_else(|| meta.year.as_deref().and_then(|y| y.parse::<i32>().ok()));
                let tmdb_meta = state
                    .tmdb
                    .search_and_get_metadata(&title, fallback_year)
                    .await;
                if meta.overview.is_none() {
                    meta.overview = tmdb_meta.overview;
                }
                if meta.poster_url.is_none() {
                    meta.poster_url = tmdb_meta.poster_url;
                }
                if meta.backdrop_url.is_none() {
                    meta.backdrop_url = tmdb_meta.backdrop_url;
                }
                if meta.cast.is_empty() && !tmdb_meta.cast.is_empty() {
                    meta.cast = tmdb_meta.cast;
                }
            }

            return Ok(Json(meta));
        }
    }

    let fallback_title = if !title.is_empty() {
        title
    } else {
        imdb_id.unwrap_or_default().to_string()
    };
    let fallback = state
        .tmdb
        .search_and_get_metadata(&fallback_title, query.year)
        .await;
    Ok(Json(fallback))
}

#[derive(Debug, Deserialize)]
pub struct CatalogDiscoveryQuery {
    #[serde(rename = "type", default = "default_catalog_type")]
    pub media_type: String,
    #[serde(default = "default_catalog_id")]
    pub catalog: String,
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default)]
    pub genre: Option<String>,
}

fn default_catalog_type() -> String {
    "movie".to_string()
}

fn default_catalog_id() -> String {
    "top".to_string()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CatalogDiscoveryResponse {
    pub page: i64,
    pub total_pages: i64,
    pub has_more: bool,
    pub next_page: Option<i64>,
    pub results: Vec<MovieMetadata>,
}

async fn get_catalog_discovery(
    State(state): State<MetadataState>,
    Query(query): Query<CatalogDiscoveryQuery>,
) -> Json<CatalogDiscoveryResponse> {
    const MAX_CATALOG_PAGE: i64 = 200;
    let page = query.page.clamp(1, MAX_CATALOG_PAGE);
    let media_type = if query.media_type.eq_ignore_ascii_case("tv")
        || query.media_type.eq_ignore_ascii_case("series")
    {
        "tv"
    } else {
        "movie"
    };
    let catalog = match query.catalog.trim() {
        "year" => "year",
        "imdbRating" => "imdbRating",
        _ => "top",
    };

    match state
        .cinemeta
        .get_catalog_page_with_genre(media_type, catalog, page, query.genre.as_deref())
        .await
    {
        Ok(results) if !results.is_empty() => {
            let has_more = page < MAX_CATALOG_PAGE;
            return Json(CatalogDiscoveryResponse {
                page,
                total_pages: if has_more { page + 1 } else { page },
                has_more,
                next_page: if has_more { Some(page + 1) } else { None },
                results,
            });
        }
        Ok(_) if page > 1 => {
            return Json(CatalogDiscoveryResponse {
                page,
                total_pages: page,
                has_more: false,
                next_page: None,
                results: Vec::new(),
            });
        }
        _ => {}
    }

    let fallback = match (media_type, catalog) {
        ("tv", "year") => state.tmdb.get_trending_tv("week", page).await,
        ("tv", "imdbRating") => state.tmdb.get_top_rated_tv(page).await,
        ("tv", _) => state.tmdb.get_popular_tv(page).await,
        (_, "year") => state.tmdb.get_trending_movies("week", page).await,
        (_, "imdbRating") => state.tmdb.get_top_rated_movies(page).await,
        _ => state.tmdb.get_popular_movies(page).await,
    };
    let has_more = !fallback.results.is_empty() && fallback.page < fallback.total_pages;
    Json(CatalogDiscoveryResponse {
        page: fallback.page,
        total_pages: fallback.total_pages,
        has_more,
        next_page: if has_more { Some(fallback.page + 1) } else { None },
        results: fallback.results,
    })
}

pub fn create_metadata_router(tmdb: Arc<TmdbService>) -> Router {
    let state = MetadataState {
        tmdb,
        cinemeta: Arc::new(CinemetaService::new()),
    };
    Router::new()
        .route("/status", get(get_status))
        .route("/search", get(search_titles))
        .route("/catalog", get(get_catalog_discovery))
        .route("/catalog/search", get(search_catalog_titles))
        .route("/movie", get(get_movie))
        .route("/details", get(get_title_details))
        .route("/trending", get(get_trending))
        .route("/popular", get(get_popular))
        .route("/top-rated", get(get_top_rated))
        .route("/discover", get(get_discover))
        .with_state(state)
}
