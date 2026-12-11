//! Native Rust Telegram media streamer.
//!
//! Resolves forwarded Telegram documents through the personal streamer-bot
//! session and streams byte ranges directly via `grammers-client = 0.12`.

pub mod cache;
pub mod download;
pub mod error;
pub mod forward_resolve;
pub mod location;
pub mod range;
pub mod service;
pub mod token;

use grammers_client::media::Media;
use grammers_client::session::types::PeerRef;
use grammers_client::{tl, Client};

pub use cache::{
    block_cache_max_bytes, BlockCache, BlockCacheKey, DocumentCache, DEFAULT_BLOCK_CACHE_MAX_BYTES,
};
pub use download::{
    stream_range, stream_range_with_cache, BoxFuture, CancelToken, ChunkFetcher, DownloadConfig,
    FetchOutcome, GrammersChunkFetcher,
};
pub use error::{classify_invocation_error, classify_rpc_error, StreamError};
pub use forward_resolve::{
    extract_from_forward_updates, peer_ref_from_input_peer, resolve_forwarded_from_updates,
    ForwardedMessageLookup, GrammersMessageLookup, ResolutionSource, ResolvedForwardedStream,
    UpdateExtraction,
};
pub use location::{
    build_document_file_location, validate_forwarded_document_meta, ForwardedDocumentMeta,
};
pub use range::{
    plan_aligned_blocks, parse_http_range, select_block_size, select_block_size_for_range,
    AlignedBlock, ByteRange, MAX_TELEGRAM_CHUNK_SIZE, MEDIUM_PROBE_THRESHOLD_BYTES,
    SMALL_PROBE_THRESHOLD_BYTES, TELEGRAM_ALIGNMENT_BYTES,
};
pub use service::{
    OpenedRustStream, OwnedStreamerClient, StreamerAccountSession, StreamerBackend,
    StreamerLifecycleState, TelegramStreamerService,
};
pub use token::StreamTokenSigner;

/// Resolves a forwarded message in the personal streamer bot chat by exact message ID
/// and extracts its `ForwardedDocumentMeta` without polling for any bot text reply.
pub async fn resolve_forwarded_document(
    client: &Client,
    streamer_peer: PeerRef,
    forwarded_message_id: i32,
) -> Result<ForwardedDocumentMeta, StreamError> {
    let messages = client
        .get_messages_by_id(streamer_peer, &[forwarded_message_id])
        .await
        .map_err(|e| classify_invocation_error(&e, 0))?;

    let message = messages
        .into_iter()
        .flatten()
        .next()
        .ok_or_else(|| {
            StreamError::InvalidDocumentMetadata(format!(
                "forwarded message {forwarded_message_id} was not found"
            ))
        })?;

    extract_forwarded_document_meta(&message)
}

/// Extracts `ForwardedDocumentMeta` from a `grammers_client::message::Message`.
pub fn extract_forwarded_document_meta(
    message: &grammers_client::message::Message,
) -> Result<ForwardedDocumentMeta, StreamError> {
    let Some(Media::Document(doc)) = message.media() else {
        return Err(StreamError::InvalidDocumentMetadata(
            "forwarded message does not contain a document".to_string(),
        ));
    };

    let Some(tl::enums::Document::Document(raw_doc)) = doc.raw.document.as_ref() else {
        return Err(StreamError::InvalidDocumentMetadata(
            "document payload is empty".to_string(),
        ));
    };

    if raw_doc.file_reference.is_empty() {
        return Err(StreamError::MissingFileReference);
    }

    let total_size = u64::try_from(raw_doc.size).map_err(|_| {
        StreamError::InvalidDocumentMetadata("document size is negative".to_string())
    })?;

    Ok(ForwardedDocumentMeta {
        forwarded_message_id: message.id(),
        document_id: raw_doc.id,
        access_hash: raw_doc.access_hash,
        file_reference: raw_doc.file_reference.clone(),
        dc_id: raw_doc.dc_id,
        total_size,
        mime_type: raw_doc.mime_type.clone(),
        filename: doc.name().unwrap_or_default().to_string(),
    })
}
