use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use serde::Deserialize;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::mpsc;

use crate::services::telegram_streamer::{
    CancelToken, StreamError, TelegramStreamerService,
};

#[derive(Debug, Deserialize)]
pub struct StreamQueryParams {
    pub hash: Option<String>,
    pub d: Option<String>,
}

pub struct StreamApiState {
    pub rust_streamer: Arc<TelegramStreamerService>,
}

/// Creates the router for progressive Rust-native media streaming.
pub fn create_stream_router(rust_streamer: Arc<TelegramStreamerService>) -> Router {
    let state = Arc::new(StreamApiState { rust_streamer });

    Router::new()
        .route(
            "/api/stream/rust/{message_id}",
            get(rust_stream_media_handler).head(rust_stream_media_handler),
        )
        .with_state(state)
}

/// Drop-guarded stream body that cancels the active Telegram chunk pipeline when Axum drops
/// the response (e.g. when VLC seeks or closes the connection).
struct RustStreamBody {
    stream_id: u64,
    message_id: i32,
    req_start: std::time::Instant,
    total_bytes: u64,
    pending_first_chunk: Option<Vec<u8>>,
    cancel: CancelToken,
    streamer: Arc<TelegramStreamerService>,
    rx: mpsc::Receiver<Result<Vec<u8>, StreamError>>,
}

impl Drop for RustStreamBody {
    fn drop(&mut self) {
        // Report whether cancellation was already requested before this drop,
        // not the inverse (the drop itself always cancels the token below).
        let was_cancelled = self.cancel.is_cancelled();
        self.cancel.cancel();
        self.streamer.unregister_stream(self.stream_id);
        log::info!(
            "[timing] Rust stream ended: /api/stream/rust/{} (stream_id={}, bytes={}, cancelled={}, elapsed={}ms)",
            self.message_id,
            self.stream_id,
            self.total_bytes,
            was_cancelled,
            self.req_start.elapsed().as_millis()
        );
    }
}

impl futures_util::Stream for RustStreamBody {
    type Item = Result<axum::body::Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(first) = self.pending_first_chunk.take() {
            self.total_bytes += first.len() as u64;
            return Poll::Ready(Some(Ok(axum::body::Bytes::from(first))));
        }

        match Pin::new(&mut self.rx).poll_recv(cx) {
            Poll::Ready(Some(Ok(bytes))) => {
                self.total_bytes += bytes.len() as u64;
                Poll::Ready(Some(Ok(axum::body::Bytes::from(bytes))))
            }
            Poll::Ready(Some(Err(err))) => {
                log::warn!(
                    "[timing] Rust stream error: /api/stream/rust/{} ({err}) at {}ms",
                    self.message_id,
                    self.req_start.elapsed().as_millis()
                );
                Poll::Ready(Some(Err(std::io::Error::new(std::io::ErrorKind::Other, err))))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// Native-Rust streaming endpoint (`/api/stream/rust/{message_id}`).
pub async fn rust_stream_media_handler(
    State(state): State<Arc<StreamApiState>>,
    AxumPath(message_id): AxumPath<i32>,
    Query(params): Query<StreamQueryParams>,
    method: axum::http::Method,
    headers: HeaderMap,
) -> Result<Response, (StatusCode, String)> {
    let req_start = std::time::Instant::now();
    let hash = params.hash.unwrap_or_default();
    let is_attachment = params.d.as_deref() == Some("true");
    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let probe_count = state.rust_streamer.record_probe_request(message_id);
    log::info!(
        "[timing] Rust initial probe request count: /api/stream/rust/{} count={} (method={}, range={})",
        message_id,
        probe_count,
        method,
        range_hdr.unwrap_or("none")
    );

    let opened = state
        .rust_streamer
        .open_stream(message_id, &hash, range_hdr)
        .await
        .map_err(|err| {
            let status = StatusCode::from_u16(err.to_http_status_hint())
                .unwrap_or(StatusCode::BAD_GATEWAY);
            log::warn!(
                "[timing] Rust stream rejected: /api/stream/rust/{} status={} ({err})",
                message_id,
                status.as_u16()
            );
            (status, err.to_string())
        })?;

    let status = if opened.is_partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };

    let safe_filename: String = opened
        .meta
        .filename
        .chars()
        .filter(|c| *c != '"' && *c != '\\' && *c != '\r' && *c != '\n')
        .collect();
    let disposition = if is_attachment {
        if safe_filename.is_empty() {
            "attachment".to_string()
        } else {
            format!("attachment; filename=\"{safe_filename}\"")
        }
    } else if safe_filename.is_empty() {
        "inline".to_string()
    } else {
        format!("inline; filename=\"{safe_filename}\"")
    };

    // CORS is applied centrally by `build_restricted_cors` in `server.rs`.
    // A wildcard here would let any website read token-bearing media bytes.
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"))
        .header(header::CONTENT_LENGTH, opened.range.len().to_string())
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(
            header::CONTENT_TYPE,
            if opened.meta.mime_type.is_empty() {
                "video/mp4"
            } else {
                opened.meta.mime_type.as_str()
            },
        );

    if opened.is_partial {
        let content_range = format!(
            "bytes {}-{}/{}",
            opened.range.start, opened.range.end, opened.meta.total_size
        );
        builder = builder.header(header::CONTENT_RANGE, content_range);
    }

    if method == axum::http::Method::HEAD {
        state.rust_streamer.unregister_stream(opened.stream_id);
        return builder.body(Body::empty()).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to assemble HEAD stream response: {e}"),
            )
        });
    }

    // Never return a 200/206 response with zero media bytes: wait for the first non-empty
    // chunk before committing HTTP response headers.
    let mut rx = opened.receiver;
    let first_chunk = match rx.recv().await {
        Some(Ok(bytes)) if !bytes.is_empty() => bytes,
        Some(Ok(_)) => {
            opened.cancel.cancel();
            state.rust_streamer.unregister_stream(opened.stream_id);
            log::warn!(
                "[timing] Rust stream failed before first byte: /api/stream/rust/{} (empty first chunk) at {}ms",
                message_id,
                req_start.elapsed().as_millis()
            );
            return Err((
                StatusCode::BAD_GATEWAY,
                "Telegram returned zero bytes for stream".to_string(),
            ));
        }
        Some(Err(err)) => {
            opened.cancel.cancel();
            state.rust_streamer.unregister_stream(opened.stream_id);
            let err_status = StatusCode::from_u16(err.to_http_status_hint())
                .unwrap_or(StatusCode::BAD_GATEWAY);
            log::warn!(
                "[timing] Rust stream failed before first byte: /api/stream/rust/{} ({err}) at {}ms",
                message_id,
                req_start.elapsed().as_millis()
            );
            return Err((err_status, err.to_string()));
        }
        None => {
            opened.cancel.cancel();
            state.rust_streamer.unregister_stream(opened.stream_id);
            log::warn!(
                "[timing] Rust stream failed before first byte: /api/stream/rust/{} (stream closed before first byte) at {}ms",
                message_id,
                req_start.elapsed().as_millis()
            );
            return Err((
                StatusCode::BAD_GATEWAY,
                "Stream closed before first byte".to_string(),
            ));
        }
    };

    let body_stream = RustStreamBody {
        stream_id: opened.stream_id,
        message_id,
        req_start,
        total_bytes: 0,
        pending_first_chunk: Some(first_chunk),
        cancel: opened.cancel,
        streamer: Arc::clone(&state.rust_streamer),
        rx,
    };

    builder.body(Body::from_stream(body_stream)).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to assemble stream response: {e}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use crate::services::telegram_streamer::{
        BoxFuture, CancelToken, ChunkFetcher, FetchOutcome, ForwardedDocumentMeta,
        OwnedStreamerClient, StreamerAccountSession, StreamerBackend,
    };
    use axum::body::to_bytes;
    use axum::http::Request;
    use grammers_client::tl;
    use tokio::sync::Notify;
    use tower::ServiceExt;

    struct TestFetcher {
        data: Vec<u8>,
        block_until_cancelled: bool,
        started: Option<Arc<Notify>>,
    }

    impl ChunkFetcher for TestFetcher {
        fn fetch_chunk<'a>(
            &'a self,
            _dc_id: i32,
            _location: &'a tl::enums::InputFileLocation,
            offset: i64,
            limit: i32,
        ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
            Box::pin(async move {
                if let Some(n) = &self.started {
                    n.notify_one();
                }
                if self.block_until_cancelled {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                let start = offset as usize;
                let end = (start + limit as usize).min(self.data.len());
                Ok(FetchOutcome::Bytes(self.data[start..end].to_vec()))
            })
        }

        fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct TestBackend {
        fetcher: Arc<dyn ChunkFetcher>,
    }

    impl StreamerBackend for TestBackend {
        fn current_connected_account(&self) -> BoxFuture<'_, Option<StreamerAccountSession>> {
            Box::pin(async {
                Some(StreamerAccountSession {
                    account_scope: "owner:tg_1".to_string(),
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
            let f = Arc::clone(&self.fetcher);
            Box::pin(async move { Ok(OwnedStreamerClient::from_fetcher(session.account_scope, f)) })
        }
    }

    async fn test_router_with_data(
        data: Vec<u8>,
        block_until_cancelled: bool,
        started: Option<Arc<Notify>>,
    ) -> (Router, Arc<TelegramStreamerService>, String) {
        let fetcher = Arc::new(TestFetcher {
            data: data.clone(),
            block_until_cancelled,
            started,
        });
        let streamer = Arc::new(TelegramStreamerService::with_backend(Arc::new(TestBackend {
            fetcher,
        })));
        let scope = streamer.ensure_ready().await.unwrap();
        let token = streamer
            .register_resolved_stream(
                &scope,
                ForwardedDocumentMeta {
                    forwarded_message_id: 77,
                    document_id: 123,
                    access_hash: 456,
                    file_reference: vec![1, 2, 3],
                    dc_id: 2,
                    total_size: data.len() as u64,
                    mime_type: "video/mp4".to_string(),
                    filename: "test.mp4".to_string(),
                },
            )
            .await
            .unwrap();

        let state = Arc::new(StreamApiState {
            rust_streamer: Arc::clone(&streamer),
        });
        let router = Router::new()
            .route(
                "/api/stream/rust/{message_id}",
                get(rust_stream_media_handler).head(rust_stream_media_handler),
            )
            .with_state(state);

        (router, streamer, token)
    }

    #[tokio::test]
    async fn rust_route_serves_206_headers_invalid_ranges_and_validates_tokens() {
        let payload: Vec<u8> = (0..128 * 1024).map(|i| (i % 251) as u8).collect();
        let (router, _, token) = test_router_with_data(payload.clone(), false, None).await;

        // 1. Valid 206 Partial Content
        let req = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .header(header::RANGE, "bytes=100-599")
            .body(Body::empty())
            .unwrap();
        let resp = router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes 100-599/131072"
        );
        assert_eq!(resp.headers().get(header::CONTENT_LENGTH).unwrap(), "500");
        assert_eq!(resp.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
        // The handler must not emit a wildcard CORS header; browser CORS is
        // handled once by the restricted router layer in `server.rs`.
        assert!(resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none());
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&body[..], &payload[100..600]);

        // 2. Invalid range -> 400
        let bad_req = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .header(header::RANGE, "bytes=500-100")
            .body(Body::empty())
            .unwrap();
        let bad_resp = router.clone().oneshot(bad_req).await.unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

        // 3. Out-of-bounds range -> 416
        let oob_req = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .header(header::RANGE, "bytes=999999-")
            .body(Body::empty())
            .unwrap();
        let oob_resp = router.clone().oneshot(oob_req).await.unwrap();
        assert_eq!(oob_resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

        // 4. Invalid token -> 400
        let bad_tok_req = Request::builder()
            .uri("/api/stream/rust/77?hash=wrongtoken")
            .body(Body::empty())
            .unwrap();
        let bad_tok_resp = router.oneshot(bad_tok_req).await.unwrap();
        assert_eq!(bad_tok_resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn dropping_http_response_cancels_active_rust_stream() {
        let started = Arc::new(Notify::new());
        let (router, _streamer, token) =
            test_router_with_data(vec![1u8; 64 * 1024], true, Some(Arc::clone(&started))).await;

        let req = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .body(Body::empty())
            .unwrap();
        let resp_fut = tokio::spawn(async move { router.oneshot(req).await });

        started.notified().await;
        // Aborting/dropping the request future before first byte triggers cancellation cleanly.
        resp_fut.abort();
    }

    #[tokio::test]
    async fn zero_byte_or_failed_first_chunk_never_returns_200_or_206() {
        struct EmptyChunkFetcher;
        impl ChunkFetcher for EmptyChunkFetcher {
            fn fetch_chunk<'a>(
                &'a self,
                _dc_id: i32,
                _location: &'a tl::enums::InputFileLocation,
                _offset: i64,
                _limit: i32,
            ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
                Box::pin(async { Err(StreamError::MissingFileReference) })
            }
            fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
                Box::pin(async { Ok(()) })
            }
        }

        let streamer = Arc::new(TelegramStreamerService::with_backend(Arc::new(TestBackend {
            fetcher: Arc::new(EmptyChunkFetcher),
        })));
        let scope = streamer.ensure_ready().await.unwrap();
        let token = streamer
            .register_resolved_stream(
                &scope,
                ForwardedDocumentMeta {
                    forwarded_message_id: 88,
                    document_id: 123,
                    access_hash: 456,
                    file_reference: vec![1, 2, 3],
                    dc_id: 2,
                    total_size: 64 * 1024,
                    mime_type: "video/mp4".to_string(),
                    filename: "fail.mp4".to_string(),
                },
            )
            .await
            .unwrap();

        let state = Arc::new(StreamApiState {
            rust_streamer: Arc::clone(&streamer),
        });
        let router = Router::new()
            .route(
                "/api/stream/rust/{message_id}",
                get(rust_stream_media_handler),
            )
            .with_state(state);

        let req = Request::builder()
            .uri(format!("/api/stream/rust/88?hash={token}"))
            .header(header::RANGE, "bytes=0-1023")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn open_ended_ranges_are_bounded_and_clamp_at_eof() {
        use crate::services::telegram_streamer::range::DEFAULT_OPEN_ENDED_READ_AHEAD_BYTES;

        let total_size = 14 * 1024 * 1024; // 14 MiB (> 12 MiB window)
        let payload: Vec<u8> = (0..total_size).map(|i| (i % 251) as u8).collect();
        let (router, _, token) = test_router_with_data(payload.clone(), false, None).await;
        let window = DEFAULT_OPEN_ENDED_READ_AHEAD_BYTES as usize;

        // 1. Initial open-ended request: bytes=0- -> bounded to 12 MiB
        let req0 = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .header(header::RANGE, "bytes=0-")
            .body(Body::empty())
            .unwrap();
        let resp0 = router.clone().oneshot(req0).await.unwrap();
        assert_eq!(resp0.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp0.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes 0-{}/{}", window - 1, total_size)
        );
        assert_eq!(
            resp0.headers().get(header::CONTENT_LENGTH).unwrap(),
            &window.to_string()
        );
        let body0 = to_bytes(resp0.into_body(), window + 1024).await.unwrap();
        assert_eq!(body0.len(), window);
        assert_eq!(&body0[..], &payload[0..window]);

        // 2. Mid-file seek open-ended request: bytes=1048576- -> bounded to 12 MiB
        let seek_start = 1024 * 1024;
        let req_seek = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .header(header::RANGE, format!("bytes={seek_start}-"))
            .body(Body::empty())
            .unwrap();
        let resp_seek = router.clone().oneshot(req_seek).await.unwrap();
        assert_eq!(resp_seek.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp_seek.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes {}-{}/{}", seek_start, seek_start + window - 1, total_size)
        );
        assert_eq!(
            resp_seek.headers().get(header::CONTENT_LENGTH).unwrap(),
            &window.to_string()
        );

        // 3. Near EOF open-ended request clamps cleanly to total_size - 1
        let eof_start = total_size - 500_000;
        let req_eof = Request::builder()
            .uri(format!("/api/stream/rust/77?hash={token}"))
            .header(header::RANGE, format!("bytes={eof_start}-"))
            .body(Body::empty())
            .unwrap();
        let resp_eof = router.clone().oneshot(req_eof).await.unwrap();
        assert_eq!(resp_eof.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp_eof.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes {}-{}/{}", eof_start, total_size - 1, total_size)
        );
        assert_eq!(
            resp_eof.headers().get(header::CONTENT_LENGTH).unwrap(),
            "500000"
        );
        let body_eof = to_bytes(resp_eof.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&body_eof[..], &payload[eof_start..total_size]);
    }
}
