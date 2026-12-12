use axum::{
    http::{header, HeaderValue, Method},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tower_http::cors::CorsLayer;

use crate::api::library::create_library_router;
use crate::api::metadata::create_metadata_router;
use crate::api::search::create_search_router;
use crate::api::stream::create_stream_router;
use crate::api::telegram::create_telegram_auth_router_with_services;
use crate::config::ServerConfig;
use crate::services::bot_provisioning::BotProvisioningService;
use crate::services::library_db::LibraryDbService;
use crate::services::telegram_auth::TelegramAuthService;
use crate::services::telegram_delivery::TelegramDeliveryService;
use crate::services::telegram_search::TelegramSearchService;
use crate::services::tmdb::{TmdbConfig, TmdbService};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendInfo {
    pub status: String,
    pub host: String,
    pub port: u16,
    pub api_url: String,
    pub version: String,
    pub engine: String,
}

pub struct RunningServer {
    pub info: BackendInfo,
    pub shutdown_tx: Option<oneshot::Sender<()>>,
    pub rust_streamer: Arc<crate::services::telegram_streamer::TelegramStreamerService>,
}

/// Handler for GET /health and GET /api/health
async fn health_check() -> Json<Value> {
    Json(serde_json::json!({
        "status": "ok",
        "service": "cineforge-backend",
        "engine": "rust-axum",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

/// Builds the restricted CORS layer for desktop and local dev access.
fn build_restricted_cors() -> CorsLayer {
    let allowed_origins = [
        "tauri://localhost".parse::<HeaderValue>().unwrap(),
        "http://tauri.localhost".parse::<HeaderValue>().unwrap(),
        "https://tauri.localhost".parse::<HeaderValue>().unwrap(),
        "http://localhost:5173".parse::<HeaderValue>().unwrap(),
        "http://127.0.0.1:5173".parse::<HeaderValue>().unwrap(),
        "http://localhost:3000".parse::<HeaderValue>().unwrap(),
        "http://127.0.0.1:3000".parse::<HeaderValue>().unwrap(),
    ];

    CorsLayer::new()
        .allow_origin(allowed_origins)
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers(tower_http::cors::Any)
        .expose_headers([
            header::CONTENT_RANGE,
            header::CONTENT_LENGTH,
            header::ACCEPT_RANGES,
            header::CONTENT_TYPE,
            header::CONTENT_DISPOSITION,
        ])
}

/// Builds the Axum router with provided services and a single shared `TelegramStreamerService`.
pub fn create_router_with_services(
    tmdb_service: Arc<TmdbService>,
    telegram_auth_service: Arc<TelegramAuthService>,
    telegram_search_service: Arc<TelegramSearchService>,
    telegram_delivery_service: Arc<TelegramDeliveryService>,
    bot_provisioning_service: Arc<BotProvisioningService>,
    rust_streamer: Arc<crate::services::telegram_streamer::TelegramStreamerService>,
    library_db_service: Arc<LibraryDbService>,
    axum_port: u16,
) -> Router {
    Router::new()
        .route("/health", get(health_check))
        .route("/api/health", get(health_check))
        .nest("/api/metadata", create_metadata_router(tmdb_service))
        .nest(
            "/api/telegram/auth",
            create_telegram_auth_router_with_services(
                telegram_auth_service,
                bot_provisioning_service,
                Arc::clone(&rust_streamer),
            ),
        )
        .nest(
            "/api",
            create_search_router(telegram_search_service, telegram_delivery_service, axum_port)
                .merge(create_library_router(library_db_service)),
        )
        .nest(
            "/api/subtitles",
            crate::api::subtitles::create_subtitles_router(),
        )
        .merge(create_stream_router(rust_streamer))
        .layer(build_restricted_cors())
}

/// Helper for tests to build a router with mock provisioning, delivery, and Rust streamer services.
pub fn create_test_router_with_services(
    tmdb_service: Arc<TmdbService>,
    telegram_auth_service: Arc<TelegramAuthService>,
    telegram_search_service: Arc<TelegramSearchService>,
) -> Router {
    let provisioning = Arc::new(BotProvisioningService::new_mock(
        88888888,
        "cf_mock_streamer_bot",
        "mock_token",
    ));
    let rust_streamer = Arc::new(
        crate::services::telegram_streamer::TelegramStreamerService::new(
            Arc::clone(&telegram_auth_service),
            Arc::clone(&provisioning),
        ),
    );
    let delivery = Arc::new(TelegramDeliveryService::new(
        Arc::clone(&telegram_auth_service),
        Arc::clone(&provisioning),
        Arc::clone(&rust_streamer),
    ));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let library_db = Arc::new(
        LibraryDbService::new_with_path(
            std::env::temp_dir().join(format!("cineforge_router_test_{nanos}.db")),
        )
        .expect("Failed to initialize test LibraryDbService"),
    );
    create_router_with_services(
        tmdb_service,
        telegram_auth_service,
        telegram_search_service,
        delivery,
        provisioning,
        rust_streamer,
        library_db,
        59199,
    )
}

/// Builds the Axum router with health, metadata, telegram auth, search, delivery, and streaming endpoints.
pub fn create_router(
    bound_port: u16,
) -> (
    Router,
    Arc<crate::services::telegram_streamer::TelegramStreamerService>,
) {
    let (router, rust_streamer) = create_router_with_warmup_handles(bound_port);
    (router, rust_streamer)
}

fn create_router_with_warmup_handles(
    bound_port: u16,
) -> (
    Router,
    Arc<crate::services::telegram_streamer::TelegramStreamerService>,
) {
    crate::config::load_env_files();
    let tmdb_config = TmdbConfig::default();
    let tmdb_service = Arc::new(TmdbService::new(tmdb_config));
    let telegram_auth_service = Arc::new(TelegramAuthService::new());
    let telegram_search_service = Arc::new(TelegramSearchService::new(Arc::clone(&telegram_auth_service)));
    let bot_provisioning_service = Arc::new(BotProvisioningService::new());
    let rust_streamer = Arc::new(
        crate::services::telegram_streamer::TelegramStreamerService::new(
            Arc::clone(&telegram_auth_service),
            Arc::clone(&bot_provisioning_service),
        ),
    );
    let telegram_delivery_service = Arc::new(TelegramDeliveryService::new(
        Arc::clone(&telegram_auth_service),
        Arc::clone(&bot_provisioning_service),
        Arc::clone(&rust_streamer),
    ));
    let library_db_service = Arc::new(
        LibraryDbService::new().expect("Failed to initialize local SQLite library database"),
    );

    let router = create_router_with_services(
        tmdb_service,
        Arc::clone(&telegram_auth_service),
        telegram_search_service,
        telegram_delivery_service,
        Arc::clone(&bot_provisioning_service),
        Arc::clone(&rust_streamer),
        library_db_service,
        bound_port,
    );

    (router, rust_streamer)
}

/// Starts the embedded Axum HTTP service bound strictly to loopback (127.0.0.1).
/// Uses an ephemeral port if port 0 is specified in config.
pub async fn start_server(config: ServerConfig) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    let bind_addr = SocketAddr::from((config.host, config.port));
    let listener = TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;
    let bound_port = local_addr.port();

    let info = BackendInfo {
        status: "online".to_string(),
        host: config.host.to_string(),
        port: bound_port,
        api_url: format!("http://{}:{}", config.host, bound_port),
        version: env!("CARGO_PKG_VERSION").to_string(),
        engine: "rust-axum".to_string(),
    };

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let (router, rust_streamer) = create_router_with_warmup_handles(bound_port);

    // Warm up the Rust streamer in the background if Telegram is already connected (non-blocking for UI).
    crate::services::telegram_streamer::TelegramStreamerService::spawn_warmup(Arc::clone(
        &rust_streamer,
    ));
    let rust_streamer_for_shutdown = Arc::clone(&rust_streamer);

    // Spawn server in a background Tokio task with graceful shutdown
    tokio::spawn(async move {
        log::info!("Local Axum API server listening on {}", local_addr);
        if let Err(err) = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
                log::info!("Local Axum API server received shutdown signal.");
                rust_streamer_for_shutdown.stop().await;
            })
            .await
        {
            log::error!("Local Axum API server error: {}", err);
        }
    });

    Ok(RunningServer {
        info,
        shutdown_tx: Some(shutdown_tx),
        rust_streamer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn test_health_check_endpoint() {
        let (app, _) = create_router(8080);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["engine"], "rust-axum");
    }

    #[tokio::test]
    async fn test_api_health_endpoint() {
        let (app, _) = create_router(8080);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_metadata_trending_endpoint_returns_real_or_fallback_movies() {
        let (app, _) = create_router(8080);
        let res_trending = app
            .oneshot(
                Request::builder()
                    .uri("/api/metadata/trending?page=1")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res_trending.status(), StatusCode::OK);
        let body_t = to_bytes(res_trending.into_body(), 1024 * 64).await.unwrap();
        let trending_json: serde_json::Value = serde_json::from_slice(&body_t).unwrap();
        assert_eq!(trending_json["page"], 1);
        let _results = trending_json["results"].as_array().expect("results array");
    }

    #[tokio::test]
    async fn test_metadata_status_endpoint() {
        let (app, _) = create_router(8080);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/metadata/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json.get("status").is_some());
        assert!(json.get("configured").is_some());
    }

    #[tokio::test]
    async fn test_metadata_movie_fallback_when_unconfigured() {
        let tmdb_config = TmdbConfig {
            proxy_url: None,
            supabase_anon_key: None,
            direct_tmdb_key: None,
        };
        let tmdb_service = Arc::new(TmdbService::new(tmdb_config));
        let telegram_auth_service = Arc::new(TelegramAuthService::new());
        let telegram_search_service = Arc::new(TelegramSearchService::new(Arc::clone(&telegram_auth_service)));
        let app = create_test_router_with_services(tmdb_service, telegram_auth_service, telegram_search_service);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/metadata/movie?title=Inception%202010%201080p")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["title"], "Inception");
        assert_eq!(json["year"], "2010");
        assert_eq!(json["source"], "fallback");
    }

    #[tokio::test]
    async fn test_metadata_movie_missing_title() {
        let (app, _) = create_router(8080);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/metadata/movie")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_metadata_trending_fallback_when_unconfigured() {
        let tmdb_config = TmdbConfig {
            proxy_url: None,
            supabase_anon_key: None,
            direct_tmdb_key: None,
        };
        let tmdb_service = Arc::new(TmdbService::new(tmdb_config));
        let telegram_auth_service = Arc::new(TelegramAuthService::new());
        let telegram_search_service = Arc::new(TelegramSearchService::new(Arc::clone(&telegram_auth_service)));
        let app = create_test_router_with_services(tmdb_service, telegram_auth_service, telegram_search_service);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/metadata/trending?page=1")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024 * 32).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["page"], 1);
        let results = json["results"].as_array().unwrap();
        // No hardcoded sample titles when TMDb is unconfigured
        assert!(results.is_empty());
    }

    #[tokio::test]
    async fn test_start_server_ephemeral_port_and_shutdown() {
        let config = ServerConfig {
            host: std::net::Ipv4Addr::new(127, 0, 0, 1),
            port: 0,
            app_name: "Test Server".to_string(),
            environment: "test".to_string(),
        };

        let running = start_server(config).await.expect("server failed to start");
        assert_eq!(running.info.host, "127.0.0.1");
        assert!(running.info.port > 0);
        assert!(running.info.api_url.starts_with("http://127.0.0.1:"));

        // Trigger shutdown cleanly
        if let Some(tx) = running.shutdown_tx {
            let _ = tx.send(());
        }
    }

    #[tokio::test]
    async fn test_server_telegram_auth_endpoints() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let telegram = Arc::new(TelegramAuthService::new_mock());
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        // GET /api/telegram/auth/status
        let res_status = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/telegram/auth/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_status.status(), StatusCode::OK);
        let body = to_bytes(res_status.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["connected"], false);
        assert_eq!(json["status"], "disconnected");

        // POST /api/telegram/auth/qr/start
        let res_qr = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/telegram/auth/qr/start")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_qr.status(), StatusCode::OK);
        let qr_body = to_bytes(res_qr.into_body(), 1024 * 16).await.unwrap();
        let qr_json: serde_json::Value = serde_json::from_slice(&qr_body).unwrap();
        assert!(qr_json["qr_uri"].as_str().unwrap().starts_with("tg://login?token="));

        // GET /api/telegram/auth/qr/check
        let res_check = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/telegram/auth/qr/check")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_check.status(), StatusCode::OK);
        let check_body = to_bytes(res_check.into_body(), 1024 * 16).await.unwrap();
        let check_json: serde_json::Value = serde_json::from_slice(&check_body).unwrap();
        assert_eq!(check_json["status"], "connected");
        assert_eq!(check_json["user"]["first_name"], "MockUser");

        // POST /api/telegram/auth/disconnect
        let res_disc = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/telegram/auth/disconnect")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_disc.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_search_endpoint_when_disconnected_returns_401() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let telegram = Arc::new(TelegramAuthService::new_mock()); // disconnected by default
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=Inception")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let body = to_bytes(res.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["detail"].as_str().unwrap().contains("not connected"));
    }

    #[tokio::test]
    async fn test_search_endpoint_when_connected_returns_candidates_and_title_groups() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=Inception&page=1&max_pages=2")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = to_bytes(res.into_body(), 1024 * 64).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let candidates = json["candidates"].as_array().expect("candidates array");
        assert!(!candidates.is_empty(), "candidates must not be empty");
        assert_eq!(json["query"], "Inception");

        // Verify title groups
        let title_groups = json["title_groups"].as_object().expect("title groups object");
        assert!(!title_groups.is_empty());

        // Verify pagination
        let pagination = &json["pagination"];
        assert_eq!(pagination["current_page"], 2); // aggregated 2 pages
        assert_eq!(pagination["total_pages"], 3);
        assert_eq!(pagination["total_results"], 15);
    }

    #[tokio::test]
    async fn test_search_endpoint_timeout_and_rate_limit_handling() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        // 1. Timeout query
        let res_timeout = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=test_timeout")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_timeout.status(), StatusCode::GATEWAY_TIMEOUT);

        // 2. Rate limited query
        let res_rate = app
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=test_rate_limit")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_rate.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn test_search_endpoint_fsub_channel_requirement() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/search?q=test_fsub")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = to_bytes(res.into_body(), 1024 * 32).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let req = &json["channel_requirement"];
        assert_eq!(req["required"], true);
        assert!(req["invite_url"].as_str().unwrap().contains("join_cineforge_channel"));
    }

    #[tokio::test]
    async fn test_search_select_endpoint_resolves_selection() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let payload = serde_json::json!({
            "candidate_id": "cand-1234567890abcdef",
            "source_bot": "Spoty_xbot",
            "source_message_id": 105,
            "callback_data": "dl_cand_1080p",
            "type": "callback"
        });

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search/select")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = to_bytes(res.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["status"], "resolved");
        assert_eq!(json["resolved_type"], "callback");
        assert_eq!(json["target_bot"], "Spoty_xbot");
    }

    #[tokio::test]
    async fn test_search_suggestions_endpoint() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let telegram = Arc::new(TelegramAuthService::new_mock());
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/search/suggestions?q=Incep")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = to_bytes(res.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let suggestions = json["suggestions"].as_array().expect("suggestions array");
        assert!(!suggestions.is_empty());
        assert_eq!(suggestions[0]["title"], "Inception");
    }

    #[tokio::test]
    async fn test_candidate_delivery_unauthorized_when_not_connected() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let telegram = Arc::new(TelegramAuthService::new_mock()); // disconnected
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let payload = serde_json::json!({
            "candidate_id": "cand_1",
            "source_bot": "Spoty_xbot",
            "source_message_id": 105,
            "candidate_title": "Inception (2010)",
            "callback_data": "dl_1080p"
        });

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search/deliver")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let body = to_bytes(res.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["detail"].as_str().unwrap().contains("not connected"));
    }

    #[tokio::test]
    async fn test_candidate_delivery_success_returns_local_streaming_url() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let payload = serde_json::json!({
            "candidate_id": "cand_1080p_mp4",
            "source_bot": "Spoty_xbot",
            "source_message_id": 105,
            "candidate_title": "Inception (2010)",
            "callback_data": "dl_1080p"
        });

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search/deliver")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = to_bytes(res.into_body(), 1024 * 32).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["success"], true);
        assert_eq!(json["container"], "mp4");
        assert_eq!(json["browser_playable"], true);
        assert_eq!(json["playback_mode"], "browser");
        let stream_url = json["stream_url"].as_str().expect("stream_url string");
        assert!(stream_url.starts_with("http://127.0.0.1:"));
        assert!(stream_url.contains("/api/stream/rust/"));
        assert!(stream_url.contains("hash="));
    }

    #[tokio::test]
    async fn test_candidate_delivery_fsub_channel_requirement() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: None,
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let payload = serde_json::json!({
            "candidate_id": "cand_fsub_locked",
            "source_bot": "Spoty_xbot",
            "source_message_id": 106,
            "candidate_title": "Locked Movie",
            "callback_data": "dl_locked"
        });

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search/deliver")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let body = to_bytes(res.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["channel_requirement"].is_object());
        assert_eq!(json["channel_requirement"]["required"], true);
    }

    #[tokio::test]
    async fn test_subtitles_demo_vtt_endpoint() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let telegram = Arc::new(TelegramAuthService::new_mock());
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/subtitles/demo.vtt?title=Inception&lang=en")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("text/vtt; charset=utf-8")
        );
        let body = to_bytes(res.into_body(), 1024 * 16).await.unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with("WEBVTT"));
        assert!(text.contains("Inception"));
    }

    #[tokio::test]
    async fn test_library_sqlite_history_and_watchlist_endpoints() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let telegram = Arc::new(TelegramAuthService::new_mock());
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        // Save history item
        let save_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/history?profile=local")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::json!({
                            "title": "Inception",
                            "year": "2010",
                            "progress_seconds": 95.0,
                            "duration_seconds": 1000.0
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(save_res.status(), StatusCode::OK);

        // Fetch history
        let get_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/history?profile=local")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_res.status(), StatusCode::OK);
        let body = to_bytes(get_res.into_body(), 1024 * 16).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["history"].as_array().unwrap().len(), 1);
        assert_eq!(json["history"][0]["title"], "Inception");

        // Migrate legacy watchlist item
        let mig_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/history/migrate?profile=local")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::json!({
                            "history": [],
                            "watchlist": [{ "title": "Interstellar", "year": "2014", "genres": ["Sci-Fi"] }]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mig_res.status(), StatusCode::OK);
        let mig_body = to_bytes(mig_res.into_body(), 1024 * 16).await.unwrap();
        let mig_json: serde_json::Value = serde_json::from_slice(&mig_body).unwrap();
        assert_eq!(mig_json["watchlist_migrated"], 1);
    }

    #[tokio::test]
    async fn test_tv_bot_endpoints_step_flow_and_delivery_routing() {
        let tmdb = Arc::new(TmdbService::new(TmdbConfig::default()));
        let user = crate::models::telegram::TelegramUserInfo {
            id: 12345,
            first_name: "Tester".to_string(),
            last_name: None,
            username: Some("tester".to_string()),
            phone: None,
            is_premium: false,
        };
        let telegram = Arc::new(TelegramAuthService::new_mock_connected(user));
        let search = Arc::new(TelegramSearchService::new(Arc::clone(&telegram)));
        let app = create_test_router_with_services(tmdb, telegram, search);

        // 1. Start TV search
        let res1 = app
            .clone()
            .oneshot(Request::builder().uri("/api/tv/search?q=Loki").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res1.status(), StatusCode::OK);
        let j1: serde_json::Value = serde_json::from_slice(&to_bytes(res1.into_body(), 1024 * 16).await.unwrap()).unwrap();
        let sess_id = j1["tv_session_id"].as_str().unwrap().to_string();
        let msg_id = j1["step_message_id"].as_i64().unwrap();
        assert_eq!(j1["step"], "language");

        // 2. Language -> Season -> Quality -> Episodes
        let mut cur_msg_id = msg_id;
        let mut last_json = j1;
        for cb in ["mock_lang_en", "mock_s1", "mock_q_720p"] {
            let step_res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/tv/step")
                        .header("Content-Type", "application/json")
                        .body(axum::body::Body::from(
                            serde_json::json!({
                                "tv_session_id": sess_id,
                                "step_message_id": cur_msg_id,
                                "callback_data": cb,
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(step_res.status(), StatusCode::OK);
            last_json = serde_json::from_slice(&to_bytes(step_res.into_body(), 1024 * 16).await.unwrap()).unwrap();
            cur_msg_id = last_json["step_message_id"].as_i64().unwrap();
        }
        assert_eq!(last_json["step"], "episodes");
        let cand_id = last_json["episodes"][0]["candidate_id"].as_str().unwrap().to_string();

        // 3. Delivering an unknown candidate_id must be rejected (404)
        let bad_deliver = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/tv/deliver")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::json!({
                            "tv_session_id": sess_id,
                            "candidate_id": "forged-candidate-id"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_deliver.status(), StatusCode::NOT_FOUND);

        // 4. Delivering the saved episode succeeds using only (tv_session_id, candidate_id)
        let ok_deliver = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/tv/deliver")
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::json!({
                            "tv_session_id": sess_id,
                            "candidate_id": cand_id
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_deliver.status(), StatusCode::OK);
        let del_json: serde_json::Value = serde_json::from_slice(&to_bytes(ok_deliver.into_body(), 1024 * 16).await.unwrap()).unwrap();
        assert_eq!(del_json["success"], true);
        assert!(del_json["stream_url"].as_str().unwrap().contains("/api/stream/rust/1001"));
    }

    #[tokio::test]
    async fn test_shared_telegram_streamer_across_delivery_and_routes() {
        use crate::services::telegram_streamer::{
            BoxFuture, CancelToken, ChunkFetcher, FetchOutcome, ForwardedDocumentMeta,
            OwnedStreamerClient, StreamError, StreamerAccountSession, StreamerBackend,
            TelegramStreamerService,
        };
        use grammers_client::tl;

        struct NoopFetcher;
        impl ChunkFetcher for NoopFetcher {
            fn fetch_chunk<'a>(
                &'a self,
                _dc_id: i32,
                _location: &'a tl::enums::InputFileLocation,
                _offset: i64,
                _limit: i32,
            ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
                Box::pin(async { Ok(FetchOutcome::Bytes(vec![0u8; 64])) })
            }
            fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
                Box::pin(async { Ok(()) })
            }
        }
        struct SingleBackend;
        impl StreamerBackend for SingleBackend {
            fn current_connected_account(&self) -> BoxFuture<'_, Option<StreamerAccountSession>> {
                Box::pin(async {
                    Some(StreamerAccountSession {
                        account_scope: "owner:shared".to_string(),
                        bot_token: Some("tok".to_string()),
                        api_id: 1,
                        api_hash: "h".to_string(),
                    })
                })
            }
            fn connect_streamer_client(
                &self,
                session: StreamerAccountSession,
                _cancel: CancelToken,
            ) -> BoxFuture<'_, Result<OwnedStreamerClient, StreamError>> {
                Box::pin(async move {
                    Ok(OwnedStreamerClient::from_fetcher(
                        session.account_scope,
                        Arc::new(NoopFetcher),
                    ))
                })
            }
        }

        let shared_streamer = Arc::new(TelegramStreamerService::with_backend(Arc::new(SingleBackend)));
        let auth = Arc::new(TelegramAuthService::new_mock());
        let provisioning = Arc::new(BotProvisioningService::new_mock(
            88888888,
            "cf_mock_streamer_bot",
            "mock_token",
        ));
        let delivery = Arc::new(TelegramDeliveryService::new(
            Arc::clone(&auth),
            Arc::clone(&provisioning),
            Arc::clone(&shared_streamer),
        ));

        // Prove delivery holds the exact same Arc<TelegramStreamerService>.
        assert!(Arc::ptr_eq(delivery.rust_streamer(), &shared_streamer));

        // Register a stream token via delivery's shared service and validate it through the
        // HTTP route handler using the same shared service.
        let scope = delivery.rust_streamer().ensure_ready().await.unwrap();
        let token = delivery
            .rust_streamer()
            .register_resolved_stream(
                &scope,
                ForwardedDocumentMeta {
                    forwarded_message_id: 321,
                    document_id: 777,
                    access_hash: 888,
                    file_reference: vec![1, 2, 3],
                    dc_id: 2,
                    total_size: 64,
                    mime_type: "video/mp4".to_string(),
                    filename: "shared.mp4".to_string(),
                },
            )
            .await
            .unwrap();

        let opened = shared_streamer
            .open_stream(321, &token, Some("bytes=0-15"))
            .await
            .unwrap();
        assert_eq!(opened.meta.forwarded_message_id, 321);
        assert_eq!(opened.range.start, 0);
        assert_eq!(opened.range.end, 15);
        shared_streamer.unregister_stream(opened.stream_id);
    }
}
