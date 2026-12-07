# Rust Streamer Phase 2A — Isolated Prototype Documentation (Historical)

> Superseded by the Rust-only playback migration. References to the Go sidecar below describe the earlier intermediate design and are not part of the current release.

## Scope & Guardrails

This document describes the isolated Phase 2A Rust streamer prototype located in
`src-tauri/src/services/telegram_streamer/`.

During Phase 2A:
- Go `fsb.exe` (`TG-FileStreamBot`) remains untouched.
- Default playback, `frontend/`, `api/stream.rs`, `telegram_delivery.rs`, and `streamer_sidecar.rs` remain unchanged.
- Media is still assumed to be forwarded to the user's personal streamer bot, but the Rust prototype resolves the forwarded message directly without polling for an FSB-generated `/stream/...` text reply.

---

## 1. Exact `grammers` 0.12 APIs Confirmed

Inspected directly from the installed Cargo registry sources (`0.12.0`):

- **`grammers-client = 0.12`**
  - `grammers_client::Client::get_messages_by_id<C: Into<PeerRef>>(&self, peer: C, message_ids: &[i32]) -> Result<Vec<Option<Message>>, InvocationError>`
  - `grammers_client::Client::invoke<R: tl::RemoteCall>(&self, request: &R) -> Result<R::Return, InvocationError>`
  - `grammers_client::Client::invoke_in_dc<R: tl::RemoteCall>(&self, dc_id: i32, request: &R) -> Result<R::Return, InvocationError>`
  - `grammers_client::message::Message::id(&self) -> i32`, `Message::media(&self) -> Option<Media>`
  - `grammers_client::media::Media::Document(Document)` with `Document::raw: tl::types::MessageMediaDocument` and `Document::name(&self) -> Option<&str>`
  - `grammers_client::InvocationError` (re-exported from `grammers_mtsender::InvocationError`)
- **`grammers-session = 0.12`**
  - `grammers_session::types::PeerRef` (re-exported via `grammers_client::session::types::PeerRef`)
- **`grammers-tl-types = 0.12`** (re-exported via `grammers_client::tl`)
  - `tl::enums::Document::Document(tl::types::Document)` (`id`, `access_hash`, `file_reference`, `dc_id`, `size`, `mime_type`)
  - `tl::enums::InputFileLocation::InputDocumentFileLocation(tl::types::InputDocumentFileLocation { id, access_hash, file_reference, thumb_size })` (constructed via `.into()`)
  - `tl::functions::upload::GetFile { precise, cdn_supported, location, offset, limit }`
  - `tl::enums::upload::File::{File, CdnRedirect}`
  - `tl::functions::auth::{ExportAuthorization, ImportAuthorization}`
  - `tl::enums::auth::ExportedAuthorization::Authorization`

---

## 2. How the Forwarded Message Is Resolved

In `telegram_streamer::resolve_forwarded_document`:
1. Calls `client.get_messages_by_id(streamer_peer, &[forwarded_message_id])` (which issues `messages.getMessages` for private bot dialogs).
2. Extracts the `Media::Document` from the returned `Message` via `extract_forwarded_document_meta`.
3. Populates `ForwardedDocumentMeta` (`forwarded_message_id`, `document_id`, `access_hash`, `file_reference`, `dc_id`, `total_size`, `mime_type`, `filename`).

No `GetHistory` polling or regex parsing of `/stream/<id>?hash=...` replies is performed.

---

## 3. How Document Metadata Becomes a File Location

In `location::build_document_file_location`:
1. Validates `forwarded_message_id > 0`, `document_id != 0`, `access_hash != 0`, `dc_id > 0`, `total_size > 0`, and `!file_reference.is_empty()` (returning `StreamError::MissingFileReference` if empty).
2. Constructs:
   ```rust
   tl::types::InputDocumentFileLocation {
       id: meta.document_id,
       access_hash: meta.access_hash,
       file_reference: meta.file_reference.clone(),
       thumb_size: String::new(),
   }
   .into()
   ```

---

## 4. How `upload.getFile` Is Called

In `download::GrammersChunkFetcher::fetch_chunk`:
- Invokes `client.invoke_in_dc(dc_id, &tl::functions::upload::GetFile { precise: true, cdn_supported: false, location, offset, limit })`.
- `File::File(f)` returns `FetchOutcome::Bytes(f.bytes)`.
- `File::CdnRedirect(r)` returns `FetchOutcome::CdnRedirect { dc_id: r.dc_id }`, which the downloader surfaces cleanly as `StreamError::CdnRedirect { dc_id }` without panicking (unlike `grammers_client::Client::iter_download`, which panics on `CdnRedirect`).

---

## 5. How Ranges Are Aligned

In `range.rs`:
1. `parse_http_range` parses `None` (full file `0..=total_size - 1`), `bytes=start-end` (clamping `end` to `total_size - 1`), and `bytes=start-`, while rejecting invalid syntax, multi-ranges, suffix ranges, and out-of-bounds starts (`RangeNotSatisfiable`).
2. `select_block_size` picks a 4 KiB-aligned chunk size (`64 KiB`, `256 KiB`, or `512 KiB` max `MAX_TELEGRAM_CHUNK_SIZE`).
3. `plan_aligned_blocks` computes `aligned_offset = (pos / block_size) * block_size` and exact `trim_start..trim_end` bounds for each block so only the requested byte range is emitted.
4. `download::stream_range` fetches up to `concurrency` blocks in parallel, bounds total in-flight + buffered blocks to `max_buffered_blocks` (avoiding full-file buffering), and emits trimmed slices in strict sequential order through a bounded `tokio::sync::mpsc` channel.

---

## 6. How Telegram DC Migration Is Handled

- `InvocationError::Rpc(rpc)` with `code == 303` or `name == "FILE_MIGRATE"` is classified as `StreamError::DcMigration { target_dc }`.
- `fetch_block_with_retries` updates the shared `AtomicI32` `active_dc` to `target_dc` and retries immediately on the new DC.
- `AUTH_KEY_UNREGISTERED` on a non-home DC is classified as `StreamError::AuthKeyUnregistered { dc_id }`. `GrammersChunkFetcher::copy_auth_to_dc` exports authorization from the home DC via `auth::ExportAuthorization` and imports it into `target_dc` via `auth::ImportAuthorization` before retrying.

---

## 7. How Cancellation Works

- `CancelToken` wraps a `tokio::sync::watch<bool>` channel.
- If `cancel.is_cancelled()` is true before `stream_range` begins, it immediately returns `Err(StreamError::Cancelled)`.
- During active streaming, `tokio::select!` races `cancel.cancelled()` against `JoinSet::join_next()`, `fetch_chunk`, and retry/flood-wait sleeps.
- When triggered (or when the HTTP consumer drops the `mpsc::Receiver`), `join_set.abort_all()` cancels all in-flight tasks immediately.

---

## 8. How Errors Will Later Reach Axum

`StreamError::to_http_status_hint()` provides the mapping for future `api/stream.rs` integration:

| `StreamError` | HTTP Status |
| :--- | :--- |
| `InvalidRange` | `400 Bad Request` |
| `MissingFileReference`, `InvalidDocumentMetadata` | `404 Not Found` |
| `RangeNotSatisfiable` | `416 Range Not Satisfiable` |
| `FloodWait` | `429 Too Many Requests` |
| `Cancelled` | `499 Client Closed Request` |
| `Timeout` | `504 Gateway Timeout` |
| `CdnRedirect`, `DcMigration`, `AuthKeyUnregistered`, `TransientNetwork`, `FatalRpc` | `502 Bad Gateway` |

---

## 9. What Is Still Missing Before Production Integration

1. **In-process bot `Client` lifecycle & warmup:** Managing the personal streamer bot `grammers_client::Client` inside Rust (`Stopped` / `Starting` / `Ready` / `Failed` states) using `streamer_session.enc`.
2. **Metadata cache:** Bounded in-memory LRU/TTL cache keyed by `(forwarded_message_id, bot_id)` so seek requests avoid repeated `get_messages_by_id` calls.
3. **Stream token (`?hash=`) generation & validation:** Clean-room token verification for local HTTP endpoints.
4. **File-reference refresh:** Re-fetching the forwarded message if Telegram returns `FILE_REFERENCE_EXPIRED` during long playback sessions.
5. **Wiring `telegram_delivery.rs` and `api/stream.rs`:** Switching `api/stream.rs` behind a feature/path switch and retiring `streamer_sidecar.rs` + `fsb.exe`.

---

## 10. API Limitations Assessment

No `grammers` 0.12 API limitation blocks this design:
- `Client::copy_auth_to_dc` is `pub(crate)` inside `grammers-client`, but `Client::invoke`, `Client::invoke_in_dc`, `auth::ExportAuthorization`, and `auth::ImportAuthorization` are all public, so cross-DC authorization export/import is cleanly implemented in `GrammersChunkFetcher`.
- `upload.getFile` enforces a `512 KiB` per-request limit in `grammers-client` (`MAX_CHUNK_SIZE`), which fits the adaptive `64 KiB` / `256 KiB` / `512 KiB` chunker cleanly.
