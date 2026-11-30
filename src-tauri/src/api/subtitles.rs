use axum::{
    extract::{Query, State},
    http::{header, HeaderValue, StatusCode},
    response::Response,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;

use crate::services::subtitles::{
    generate_demo_vtt, SubtitleService, SubtitleTrackListResponse,
};

#[derive(Debug, Deserialize)]
pub struct SubtitleTracksQuery {
    pub title: Option<String>,
    pub year: Option<String>,
    pub imdb_id: Option<String>,
    pub stream_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SubtitleVttQuery {
    pub source: String,
    pub download_url: Option<String>,
    pub title: Option<String>,
    pub lang: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DemoVttQuery {
    pub title: Option<String>,
}

async fn get_tracks_handler(
    State(service): State<Arc<SubtitleService>>,
    Query(params): Query<SubtitleTracksQuery>,
) -> Json<SubtitleTrackListResponse> {
    let parsed_year = params
        .year
        .as_deref()
        .and_then(|y| y.trim().parse::<i64>().ok());

    let tracks = service
        .get_all_tracks(params.title.as_deref(), params.imdb_id.as_deref())
        .await;

    Json(SubtitleTrackListResponse {
        title: params.title,
        year: parsed_year,
        imdb_id: params.imdb_id,
        stream_url: params.stream_url,
        tracks,
    })
}

async fn get_vtt_handler(
    State(service): State<Arc<SubtitleService>>,
    Query(params): Query<SubtitleVttQuery>,
) -> Result<Response, (StatusCode, String)> {
    let vtt = service
        .download_and_convert_vtt(
            &params.source,
            params.download_url.as_deref(),
            params.title.as_deref(),
        )
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;

    let lang = params.lang.as_deref().unwrap_or("track");
    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/vtt; charset=utf-8"),
        )
        .header(
            header::CONTENT_DISPOSITION,
            format!("inline; filename=\"sub_{lang}.vtt\""),
        )
        .body(axum::body::Body::from(vtt))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn get_demo_vtt_handler(Query(params): Query<DemoVttQuery>) -> Response {
    let vtt = generate_demo_vtt(params.title.as_deref());
    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/vtt; charset=utf-8"),
        )
        .body(axum::body::Body::from(vtt))
        .unwrap()
}

pub fn create_subtitles_router() -> Router {
    let service = Arc::new(SubtitleService::new());
    Router::new()
        .route("/tracks", get(get_tracks_handler))
        .route("/vtt", get(get_vtt_handler))
        .route("/demo.vtt", get(get_demo_vtt_handler))
        .with_state(service)
}
