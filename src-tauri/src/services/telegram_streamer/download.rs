//! Concurrent, range-aligned, cancellable Telegram chunk downloader.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use grammers_client::{tl, Client};
use tokio::sync::{mpsc, watch, Mutex};
use tokio::task::JoinSet;

use super::cache::{BlockCache, BlockCacheKey};
use super::error::{classify_invocation_error, StreamError};
use super::location::{build_document_file_location, ForwardedDocumentMeta};
use super::range::{
    plan_aligned_blocks, select_block_size_for_range, AlignedBlock, ByteRange,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Lightweight cancellation token built on `tokio::sync::watch` (no extra crate dependency).
#[derive(Debug, Clone)]
pub struct CancelToken {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    /// Triggers cancellation for all clones of this token.
    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    /// Returns `true` if cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// Resolves when cancellation is requested.
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return;
            }
        }
    }
}

/// Result of a single `upload.getFile` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    Bytes(Vec<u8>),
    CdnRedirect { dc_id: i32 },
}

/// Abstraction over Telegram `upload.getFile` so unit tests can mock Telegram responses.
pub trait ChunkFetcher: Send + Sync + 'static {
    fn fetch_chunk<'a>(
        &'a self,
        dc_id: i32,
        location: &'a tl::enums::InputFileLocation,
        offset: i64,
        limit: i32,
    ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>>;

    fn copy_auth_to_dc(&self, target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>>;
}

/// Live `grammers_client::Client` implementation of `ChunkFetcher`.
pub struct GrammersChunkFetcher {
    client: Client,
    copied_dcs: Mutex<Vec<i32>>,
}

impl GrammersChunkFetcher {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            copied_dcs: Mutex::new(Vec::new()),
        }
    }
}

impl ChunkFetcher for GrammersChunkFetcher {
    fn fetch_chunk<'a>(
        &'a self,
        dc_id: i32,
        location: &'a tl::enums::InputFileLocation,
        offset: i64,
        limit: i32,
    ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
        Box::pin(async move {
            let request = tl::functions::upload::GetFile {
                precise: true,
                cdn_supported: false,
                location: location.clone(),
                offset,
                limit,
            };

            match self.client.invoke_in_dc(dc_id, &request).await {
                Ok(tl::enums::upload::File::File(file)) => Ok(FetchOutcome::Bytes(file.bytes)),
                Ok(tl::enums::upload::File::CdnRedirect(redirect)) => Ok(
                    FetchOutcome::CdnRedirect {
                        dc_id: redirect.dc_id,
                    },
                ),
                Err(err) => Err(classify_invocation_error(&err, dc_id)),
            }
        })
    }

    fn copy_auth_to_dc(&self, target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
        Box::pin(async move {
            let mut guard = self.copied_dcs.lock().await;
            if guard.contains(&target_dc) {
                return Ok(());
            }

            // Probe whether target_dc is already authorized (e.g. home DC) and warm the DC connection.
            match self
                .client
                .invoke_in_dc(target_dc, &tl::functions::updates::GetState {})
                .await
            {
                Ok(_) => {
                    guard.push(target_dc);
                    return Ok(());
                }
                Err(grammers_client::InvocationError::Rpc(rpc))
                    if rpc.name == "AUTH_KEY_UNREGISTERED" => {}
                Err(err) => return Err(classify_invocation_error(&err, target_dc)),
            }

            let exported = self
                .client
                .invoke(&tl::functions::auth::ExportAuthorization { dc_id: target_dc })
                .await
                .map_err(|e| classify_invocation_error(&e, target_dc))?;

            let tl::enums::auth::ExportedAuthorization::Authorization(auth) = exported;

            self.client
                .invoke_in_dc(
                    target_dc,
                    &tl::functions::auth::ImportAuthorization {
                        id: auth.id,
                        bytes: auth.bytes,
                    },
                )
                .await
                .map_err(|e| classify_invocation_error(&e, target_dc))?;

            guard.push(target_dc);
            Ok(())
        })
    }
}

/// Tuning parameters for range streaming.
#[derive(Debug, Clone)]
pub struct DownloadConfig {
    pub concurrency: usize,
    pub max_buffered_blocks: usize,
    pub max_retries: usize,
    pub request_timeout: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            concurrency: 4,
            max_buffered_blocks: 8,
            max_retries: 3,
            request_timeout: Duration::from_secs(30),
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(15),
        }
    }
}

/// Streams the requested `ByteRange` of `meta` as ordered byte chunks without buffering the full file.
pub fn stream_range<F: ChunkFetcher + ?Sized>(
    fetcher: Arc<F>,
    meta: &ForwardedDocumentMeta,
    range: ByteRange,
    config: DownloadConfig,
    cancel: CancelToken,
) -> Result<mpsc::Receiver<Result<Vec<u8>, StreamError>>, StreamError> {
    stream_range_with_cache(fetcher, meta, range, config, cancel, "", None)
}

/// Streams the requested `ByteRange` of `meta` using an optional bounded, account-scoped `BlockCache`.
pub fn stream_range_with_cache<F: ChunkFetcher + ?Sized>(
    fetcher: Arc<F>,
    meta: &ForwardedDocumentMeta,
    range: ByteRange,
    config: DownloadConfig,
    cancel: CancelToken,
    account_scope: &str,
    block_cache: Option<Arc<BlockCache>>,
) -> Result<mpsc::Receiver<Result<Vec<u8>, StreamError>>, StreamError> {
    if cancel.is_cancelled() {
        return Err(StreamError::Cancelled);
    }

    let location = Arc::new(build_document_file_location(meta)?);
    let block_size = select_block_size_for_range(meta.total_size, range);
    let blocks = plan_aligned_blocks(range, meta.total_size, block_size)?;

    let channel_cap = config.max_buffered_blocks.max(1);
    let (tx, rx) = mpsc::channel(channel_cap);
    let active_dc = Arc::new(AtomicI32::new(meta.dc_id));
    let concurrency = config.concurrency.max(1);
    let max_buffered = config.max_buffered_blocks.max(concurrency);
    let account_scope = account_scope.to_string();
    let document_id = meta.document_id;

    tokio::spawn(async move {
        let mut next_to_spawn = 0usize;
        let mut next_to_emit = 0usize;
        let mut reorder_buffer: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut join_set: JoinSet<(usize, Result<Vec<u8>, StreamError>)> = JoinSet::new();

        loop {
            if cancel.is_cancelled() {
                join_set.abort_all();
                let _ = tx.send(Err(StreamError::Cancelled)).await;
                return;
            }

            // Spawn up to concurrency while respecting total in-flight + buffered memory bound.
            while next_to_spawn < blocks.len()
                && (join_set.len() + reorder_buffer.len()) < max_buffered
            {
                let block = blocks[next_to_spawn];

                // Serve complete aligned blocks from cache immediately without waiting for network I/O.
                if let Some(ref cache) = block_cache {
                    let key = BlockCacheKey {
                        account_scope: account_scope.clone(),
                        document_id,
                        dc_id: active_dc.load(Ordering::Acquire),
                        aligned_offset: block.aligned_offset,
                        request_limit: block.request_limit,
                    };
                    if let Some(cached_raw) = cache.get(&key) {
                        if cached_raw.len() >= block.trim_end && block.trim_start <= block.trim_end {
                            next_to_spawn += 1;
                            reorder_buffer.insert(
                                block.index,
                                cached_raw[block.trim_start..block.trim_end].to_vec(),
                            );
                            while let Some(ordered_bytes) = reorder_buffer.remove(&next_to_emit) {
                                if tx.send(Ok(ordered_bytes)).await.is_err() {
                                    cancel.cancel();
                                    join_set.abort_all();
                                    return;
                                }
                                next_to_emit += 1;
                            }
                            continue;
                        }
                    }
                }

                if join_set.len() >= concurrency {
                    break;
                }

                next_to_spawn += 1;
                let fetcher = Arc::clone(&fetcher);
                let location = Arc::clone(&location);
                let active_dc = Arc::clone(&active_dc);
                let cancel = cancel.clone();
                let cfg = config.clone();
                let cache_ctx = block_cache
                    .as_ref()
                    .map(|c| (Arc::clone(c), account_scope.clone(), document_id));

                join_set.spawn(async move {
                    let res = fetch_block_with_retries(
                        fetcher.as_ref(),
                        location.as_ref(),
                        &active_dc,
                        block,
                        &cfg,
                        &cancel,
                        cache_ctx.as_ref().map(|(c, s, d)| (c.as_ref(), s.as_str(), *d)),
                    )
                    .await;
                    (block.index, res)
                });
            }

            if next_to_emit >= blocks.len() {
                return;
            }

            tokio::select! {
                _ = cancel.cancelled() => {
                    join_set.abort_all();
                    let _ = tx.send(Err(StreamError::Cancelled)).await;
                    return;
                }
                maybe_res = join_set.join_next() => {
                    let Some(joined) = maybe_res else {
                        return;
                    };

                    let (idx, block_res) = match joined {
                        Ok(pair) => pair,
                        Err(join_err) if join_err.is_cancelled() => {
                            let _ = tx.send(Err(StreamError::Cancelled)).await;
                            return;
                        }
                        Err(join_err) => {
                            join_set.abort_all();
                            let _ = tx.send(Err(StreamError::TransientNetwork(format!("worker panic: {join_err}")))).await;
                            return;
                        }
                    };

                    match block_res {
                        Ok(bytes) => {
                            reorder_buffer.insert(idx, bytes);
                            while let Some(ordered_bytes) = reorder_buffer.remove(&next_to_emit) {
                                if tx.send(Ok(ordered_bytes)).await.is_err() {
                                    // Receiver dropped (client closed / seeked).
                                    cancel.cancel();
                                    join_set.abort_all();
                                    return;
                                }
                                next_to_emit += 1;
                            }
                        }
                        Err(err) => {
                            join_set.abort_all();
                            let _ = tx.send(Err(err)).await;
                            return;
                        }
                    }
                }
            }
        }
    });

    Ok(rx)
}

async fn fetch_block_with_retries<F: ChunkFetcher + ?Sized>(
    fetcher: &F,
    location: &tl::enums::InputFileLocation,
    active_dc: &AtomicI32,
    block: AlignedBlock,
    config: &DownloadConfig,
    cancel: &CancelToken,
    cache_ctx: Option<(&BlockCache, &str, i64)>,
) -> Result<Vec<u8>, StreamError> {
    let mut attempt = 0usize;
    let mut migration_attempts = 0usize;
    let mut auth_attempts = 0usize;
    let mut backoff = config.initial_backoff;

    loop {
        if cancel.is_cancelled() {
            return Err(StreamError::Cancelled);
        }

        let dc_id = active_dc.load(Ordering::Acquire);
        let fut = fetcher.fetch_chunk(
            dc_id,
            location,
            block.aligned_offset as i64,
            block.request_limit,
        );

        let step_res = tokio::select! {
            _ = cancel.cancelled() => return Err(StreamError::Cancelled),
            timed = tokio::time::timeout(config.request_timeout, fut) => {
                match timed {
                    Ok(inner) => inner,
                    Err(_) => Err(StreamError::Timeout),
                }
            }
        };

        match step_res {
            Ok(FetchOutcome::Bytes(raw)) => {
                if raw.len() < block.trim_end || block.trim_start > block.trim_end {
                    return Err(StreamError::TransientNetwork(format!(
                        "short chunk at offset {}: got {} bytes, need {}",
                        block.aligned_offset,
                        raw.len(),
                        block.trim_end
                    )));
                }
                let trimmed = raw[block.trim_start..block.trim_end].to_vec();
                if !cancel.is_cancelled() {
                    if let Some((cache, scope, doc_id)) = cache_ctx {
                        cache.insert(
                            BlockCacheKey {
                                account_scope: scope.to_string(),
                                document_id: doc_id,
                                dc_id,
                                aligned_offset: block.aligned_offset,
                                request_limit: block.request_limit,
                            },
                            raw,
                        );
                    }
                }
                return Ok(trimmed);
            }
            Ok(FetchOutcome::CdnRedirect { dc_id }) => {
                return Err(StreamError::CdnRedirect { dc_id });
            }
            Err(StreamError::DcMigration { target_dc }) => {
                // Bound migration hops separately: a server that keeps answering
                // with a migration (e.g. a DC loop) must not spin forever, but
                // this must not consume the normal transient-retry budget either.
                migration_attempts += 1;
                if migration_attempts > config.max_retries {
                    return Err(StreamError::DcMigration { target_dc });
                }
                if active_dc.load(Ordering::Acquire) == target_dc {
                    // Already on the target DC: retrying would spin with no progress.
                    return Err(StreamError::DcMigration { target_dc });
                }
                active_dc.store(target_dc, Ordering::Release);
                continue;
            }
            Err(StreamError::AuthKeyUnregistered { dc_id: failed_dc }) => {
                // Cap re-auth attempts for the same reason as DC migration above.
                auth_attempts += 1;
                if auth_attempts > config.max_retries {
                    return Err(StreamError::AuthKeyUnregistered { dc_id: failed_dc });
                }
                fetcher.copy_auth_to_dc(failed_dc).await?;
                continue;
            }
            Err(StreamError::FloodWait { seconds }) => {
                attempt += 1;
                if attempt > config.max_retries {
                    return Err(StreamError::FloodWait { seconds });
                }
                if !sleep_cancellable(Duration::from_secs(seconds), cancel).await {
                    return Err(StreamError::Cancelled);
                }
            }
            Err(err) if err.is_retryable() => {
                attempt += 1;
                if attempt > config.max_retries {
                    return Err(err);
                }
                if !sleep_cancellable(backoff, cancel).await {
                    return Err(StreamError::Cancelled);
                }
                backoff = (backoff * 2).min(config.max_backoff);
            }
            Err(err) => return Err(err),
        }
    }
}

async fn sleep_cancellable(duration: Duration, cancel: &CancelToken) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = tokio::time::sleep(duration) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Notify;

    struct MockFetcher {
        data: Vec<u8>,
        delay_first_chunk_ms: u64,
        fail_first_with_migrate_dc: Option<i32>,
        fail_with_cdn_redirect: bool,
        transient_failures_remaining: AtomicUsize,
        flood_wait_remaining: AtomicUsize,
        started_notify: Option<Arc<Notify>>,
        block_until_cancelled: bool,
    }

    impl MockFetcher {
        fn new(data: Vec<u8>) -> Self {
            Self {
                data,
                delay_first_chunk_ms: 0,
                fail_first_with_migrate_dc: None,
                fail_with_cdn_redirect: false,
                transient_failures_remaining: AtomicUsize::new(0),
                flood_wait_remaining: AtomicUsize::new(0),
                started_notify: None,
                block_until_cancelled: false,
            }
        }
    }

    impl ChunkFetcher for MockFetcher {
        fn fetch_chunk<'a>(
            &'a self,
            dc_id: i32,
            _location: &'a tl::enums::InputFileLocation,
            offset: i64,
            limit: i32,
        ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
            Box::pin(async move {
                if let Some(notify) = &self.started_notify {
                    notify.notify_one();
                }
                if self.block_until_cancelled {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                if self.fail_with_cdn_redirect {
                    return Ok(FetchOutcome::CdnRedirect { dc_id: 203 });
                }
                if let Some(target_dc) = self.fail_first_with_migrate_dc {
                    if dc_id != target_dc {
                        return Err(StreamError::DcMigration { target_dc });
                    }
                }
                if self
                    .flood_wait_remaining
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                        v.checked_sub(1)
                    })
                    .is_ok()
                {
                    return Err(StreamError::FloodWait { seconds: 0 });
                }
                if self
                    .transient_failures_remaining
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                        v.checked_sub(1)
                    })
                    .is_ok()
                {
                    return Err(StreamError::TransientNetwork("simulated drop".to_string()));
                }
                // Deliberately delay block 0 so concurrent block 1 finishes first,
                // verifying strict sequential reordering.
                if offset == 0 && self.delay_first_chunk_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(self.delay_first_chunk_ms)).await;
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

    fn sample_meta(total_size: u64) -> ForwardedDocumentMeta {
        ForwardedDocumentMeta {
            forwarded_message_id: 101,
            document_id: 555_666,
            access_hash: 777_888,
            file_reference: vec![9, 8, 7, 6],
            dc_id: 2,
            total_size,
            mime_type: "video/mp4".to_string(),
            filename: "movie.mp4".to_string(),
        }
    }

    #[tokio::test]
    async fn returns_ordered_bytes_from_concurrent_out_of_order_blocks() {
        let size = 160 * 1024; // 3 x 64 KiB blocks (last partial)
        let payload: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let mut fetcher = MockFetcher::new(payload.clone());
        fetcher.delay_first_chunk_ms = 40;

        let meta = sample_meta(size as u64);
        let range = ByteRange {
            start: 1000,
            end: (size - 500) as u64,
        };
        let mut rx = stream_range(
            Arc::new(fetcher),
            &meta,
            range,
            DownloadConfig::default(),
            CancelToken::new(),
        )
        .unwrap();

        let mut collected = Vec::new();
        while let Some(chunk) = rx.recv().await {
            collected.extend_from_slice(&chunk.unwrap());
        }

        assert_eq!(
            collected,
            payload[range.start as usize..=range.end as usize]
        );
    }

    #[tokio::test]
    async fn cancels_before_download_starts() {
        let meta = sample_meta(64 * 1024);
        let fetcher = Arc::new(MockFetcher::new(vec![1u8; 64 * 1024]));
        let cancel = CancelToken::new();
        cancel.cancel();

        let res = stream_range(
            fetcher,
            &meta,
            ByteRange { start: 0, end: 1023 },
            DownloadConfig::default(),
            cancel,
        );
        assert!(matches!(res, Err(StreamError::Cancelled)));
    }

    #[tokio::test]
    async fn cancels_during_active_download() {
        let meta = sample_meta(64 * 1024);
        let notify = Arc::new(Notify::new());
        let mut fetcher = MockFetcher::new(vec![1u8; 64 * 1024]);
        fetcher.started_notify = Some(Arc::clone(&notify));
        fetcher.block_until_cancelled = true;

        let cancel = CancelToken::new();
        let mut rx = stream_range(
            Arc::new(fetcher),
            &meta,
            ByteRange { start: 0, end: 1023 },
            DownloadConfig::default(),
            cancel.clone(),
        )
        .unwrap();

        notify.notified().await;
        cancel.cancel();

        let next = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("cancellation should wake receiver immediately");
        assert!(matches!(next, Some(Err(StreamError::Cancelled)) | None));
    }

    #[tokio::test]
    async fn handles_dc_migration_and_retries_transient_errors() {
        let size = 64 * 1024;
        let payload = vec![42u8; size];
        let mut fetcher = MockFetcher::new(payload.clone());
        fetcher.fail_first_with_migrate_dc = Some(4);
        fetcher.transient_failures_remaining = AtomicUsize::new(2);
        fetcher.flood_wait_remaining = AtomicUsize::new(1);

        let mut cfg = DownloadConfig::default();
        cfg.initial_backoff = Duration::from_millis(1);

        let mut rx = stream_range(
            Arc::new(fetcher),
            &sample_meta(size as u64),
            ByteRange { start: 0, end: 127 },
            cfg,
            CancelToken::new(),
        )
        .unwrap();

        let chunk = rx.recv().await.unwrap().unwrap();
        assert_eq!(chunk, vec![42u8; 128]);
    }

    struct AlwaysAuthErrorFetcher;

    impl ChunkFetcher for AlwaysAuthErrorFetcher {
        fn fetch_chunk<'a>(
            &'a self,
            _dc_id: i32,
            _location: &'a tl::enums::InputFileLocation,
            _offset: i64,
            _limit: i32,
        ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
            Box::pin(async {
                Err(StreamError::AuthKeyUnregistered { dc_id: 2 })
            })
        }

        fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn auth_key_unregistered_retries_are_bounded() {
        let mut cfg = DownloadConfig::default();
        cfg.max_retries = 2;

        let mut rx = stream_range(
            Arc::new(AlwaysAuthErrorFetcher),
            &sample_meta(64 * 1024),
            ByteRange { start: 0, end: 127 },
            cfg,
            CancelToken::new(),
        )
        .unwrap();

        let err = rx.recv().await.unwrap().unwrap_err();
        assert!(matches!(err, StreamError::AuthKeyUnregistered { .. }));
    }

    struct AlwaysMigratingFetcher;

    impl ChunkFetcher for AlwaysMigratingFetcher {
        fn fetch_chunk<'a>(
            &'a self,
            dc_id: i32,
            _location: &'a tl::enums::InputFileLocation,
            _offset: i64,
            _limit: i32,
        ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
            Box::pin(async move {
                // Bounce between DCs so the migration never settles.
                let target_dc = if dc_id == 2 { 4 } else { 2 };
                Err(StreamError::DcMigration { target_dc })
            })
        }

        fn copy_auth_to_dc(&self, _target_dc: i32) -> BoxFuture<'_, Result<(), StreamError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn dc_migration_retries_are_bounded() {
        let mut cfg = DownloadConfig::default();
        cfg.max_retries = 2;

        let mut rx = stream_range(
            Arc::new(AlwaysMigratingFetcher),
            &sample_meta(64 * 1024),
            ByteRange { start: 0, end: 127 },
            cfg,
            CancelToken::new(),
        )
        .unwrap();

        let err = rx.recv().await.unwrap().unwrap_err();
        assert!(matches!(err, StreamError::DcMigration { .. }));
    }

    #[tokio::test]
    async fn surfaces_cdn_redirect_without_panicking() {
        let size = 64 * 1024;
        let mut fetcher = MockFetcher::new(vec![0u8; size]);
        fetcher.fail_with_cdn_redirect = true;

        let mut rx = stream_range(
            Arc::new(fetcher),
            &sample_meta(size as u64),
            ByteRange { start: 0, end: 127 },
            DownloadConfig::default(),
            CancelToken::new(),
        )
        .unwrap();

        let err = rx.recv().await.unwrap().unwrap_err();
        assert_eq!(err, StreamError::CdnRedirect { dc_id: 203 });
    }

    struct CountingFetcher {
        data: Vec<u8>,
        calls: AtomicUsize,
        fail: bool,
        block_until_cancelled: bool,
        started: Option<Arc<Notify>>,
    }

    impl ChunkFetcher for CountingFetcher {
        fn fetch_chunk<'a>(
            &'a self,
            _dc_id: i32,
            _location: &'a tl::enums::InputFileLocation,
            offset: i64,
            limit: i32,
        ) -> BoxFuture<'a, Result<FetchOutcome, StreamError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if let Some(n) = &self.started {
                    n.notify_one();
                }
                if self.block_until_cancelled {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                if self.fail {
                    return Err(StreamError::MissingFileReference);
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

    #[tokio::test]
    async fn block_cache_reuses_overlapping_ranges_and_isolates_keys() {
        let size = 128 * 1024;
        let payload: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let fetcher = Arc::new(CountingFetcher {
            data: payload.clone(),
            calls: AtomicUsize::new(0),
            fail: false,
            block_until_cancelled: false,
            started: None,
        });
        let cache = Arc::new(BlockCache::new(4 * 1024 * 1024));
        let meta = sample_meta(size as u64);

        // 1. Initial range 0..65535 -> 1 fetch (64 KiB block)
        let mut rx1 = stream_range_with_cache(
            Arc::clone(&fetcher),
            &meta,
            ByteRange { start: 0, end: 65_535 },
            DownloadConfig::default(),
            CancelToken::new(),
            "acct_1",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        let out1 = rx1.recv().await.unwrap().unwrap();
        assert_eq!(out1, payload[0..65_536]);
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);

        // 2. Overlapping VLC-style probe 107..65535 -> 0 new fetches (cache hit + exact trim)
        let mut rx2 = stream_range_with_cache(
            Arc::clone(&fetcher),
            &meta,
            ByteRange {
                start: 107,
                end: 65_535,
            },
            DownloadConfig::default(),
            CancelToken::new(),
            "acct_1",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        let out2 = rx2.recv().await.unwrap().unwrap();
        assert_eq!(out2, payload[107..65_536]);
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);

        // 3. Different account, document, or DC ID must miss cache
        let mut rx_other_acct = stream_range_with_cache(
            Arc::clone(&fetcher),
            &meta,
            ByteRange { start: 0, end: 65_535 },
            DownloadConfig::default(),
            CancelToken::new(),
            "acct_2",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        let _ = rx_other_acct.recv().await.unwrap().unwrap();
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 2);

        let mut other_doc = meta.clone();
        other_doc.document_id = 999_999;
        let mut rx_other_doc = stream_range_with_cache(
            Arc::clone(&fetcher),
            &other_doc,
            ByteRange { start: 0, end: 65_535 },
            DownloadConfig::default(),
            CancelToken::new(),
            "acct_1",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        let _ = rx_other_doc.recv().await.unwrap().unwrap();
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 3);

        let mut other_dc = meta.clone();
        other_dc.dc_id = 5;
        let mut rx_other_dc = stream_range_with_cache(
            Arc::clone(&fetcher),
            &other_dc,
            ByteRange { start: 0, end: 65_535 },
            DownloadConfig::default(),
            CancelToken::new(),
            "acct_1",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        let _ = rx_other_dc.recv().await.unwrap().unwrap();
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn failed_and_cancelled_fetches_do_not_populate_block_cache() {
        let size = 64 * 1024;
        let cache = Arc::new(BlockCache::new(1024 * 1024));
        let meta = sample_meta(size as u64);

        // Failed fetch is not cached
        let failing_fetcher = Arc::new(CountingFetcher {
            data: vec![7u8; size],
            calls: AtomicUsize::new(0),
            fail: true,
            block_until_cancelled: false,
            started: None,
        });
        let mut rx_fail = stream_range_with_cache(
            failing_fetcher,
            &meta,
            ByteRange { start: 0, end: 1023 },
            DownloadConfig::default(),
            CancelToken::new(),
            "acct_1",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        assert!(rx_fail.recv().await.unwrap().is_err());
        assert_eq!(cache.len(), 0);

        // Cancelled fetch is not cached
        let notify = Arc::new(Notify::new());
        let slow_fetcher = Arc::new(CountingFetcher {
            data: vec![7u8; size],
            calls: AtomicUsize::new(0),
            fail: false,
            block_until_cancelled: true,
            started: Some(Arc::clone(&notify)),
        });
        let cancel = CancelToken::new();
        let mut rx_cancel = stream_range_with_cache(
            slow_fetcher,
            &meta,
            ByteRange { start: 0, end: 1023 },
            DownloadConfig::default(),
            cancel.clone(),
            "acct_1",
            Some(Arc::clone(&cache)),
        )
        .unwrap();
        notify.notified().await;
        cancel.cancel();
        let _ = rx_cancel.recv().await;
        assert_eq!(cache.len(), 0);
    }
}
