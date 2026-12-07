# Rust Streamer Phase 2B — Direct Forwarded Message Resolution (Historical)

> Superseded by the Rust-only playback migration. References to the Go sidecar below describe the earlier intermediate design and are not part of the current release.

## Scope & Guardrails

Phase 2B resolves the forwarded Telegram message directly from the `messages.ForwardMessages`
response so the future Rust streamer does not depend on `fsb.exe` generating or replying with
`/stream/<id>?hash=...`.

During Phase 2B:
- Go `fsb.exe` (`TG-FileStreamBot`) remains untouched and remains the **default** playback path.
- `frontend/`, `api/stream.rs`, `streamer_sidecar.rs`, auth UI, database/Supabase, and release
  configuration are unchanged.

---

## 1. Exact `ForwardMessages` Return Variants Found in `grammers 0.12`

In `grammers_tl_types = 0.12.0`, `tl::functions::messages::ForwardMessages` returns
`tl::enums::Updates`, which has **7** variants:

1. `Updates::Updates(tl::types::Updates)` — contains `updates: Vec<tl::enums::Update>`, `users`, `chats`, `date`, `seq`.
2. `Updates::Combined(tl::types::UpdatesCombined)` — contains `updates: Vec<tl::enums::Update>`, `users`, `chats`, `date`, `seq_start`, `seq`.
3. `Updates::UpdateShort(tl::types::UpdateShort)` — contains a single `update: tl::enums::Update` and `date`.
4. `Updates::UpdateShortSentMessage(tl::types::UpdateShortSentMessage)` — contains `id: i32`, `media: Option<tl::enums::MessageMedia>`, `out`, `pts`, `pts_count`, `date` (no `peer_id`).
5. `Updates::UpdateShortMessage(tl::types::UpdateShortMessage)` — contains `id: i32`, `user_id: i64`, text/flags (no `media`).
6. `Updates::UpdateShortChatMessage(tl::types::UpdateShortChatMessage)` — contains `id: i32`, `chat_id: i64`, text/flags (no `media`).
7. `Updates::TooLong` — empty signal indicating updates exceeded inline limits; no message ID or metadata.

Inside `Updates` / `Combined` / `UpdateShort`, the relevant `tl::enums::Update` constructors are:
- `Update::MessageId(tl::types::UpdateMessageId { id, random_id })`
- `Update::NewMessage(tl::types::UpdateNewMessage { message, .. })`
- `Update::NewChannelMessage(tl::types::UpdateNewChannelMessage { message, .. })`
- `Update::NewScheduledMessage(tl::types::UpdateNewScheduledMessage { message, .. })`

---

## 2. How the Destination Message ID Is Extracted

In `forward_resolve::extract_from_forward_updates`:
- For `Updates` / `Combined` / `UpdateShort`:
  1. Matches `Update::MessageId` where `random_id == fwd_random_id` to obtain the exact destination `id`.
  2. Inspects `NewMessage` / `NewChannelMessage` / `NewScheduledMessage` entries (matching `mapped_id` when present), validates that `msg.peer_id` matches the expected `destination_peer`, and rejects `id <= 0` or peer mismatches.
- For `UpdateShortSentMessage`: validates `sent.id > 0`.
- For `UpdateShortMessage` / `UpdateShortChatMessage`: validates `user_id` / `chat_id` against `destination_peer` and `id > 0`.
- For `TooLong`: returns `Err(StreamError::InvalidDocumentMetadata(...))`, triggering fallback.

---

## 3. Immediate Metadata Availability vs. Single Fallback Lookup

- **Immediately available (`ResolutionSource::DirectFromUpdate`)**:
  When `Updates`, `Combined`, `UpdateShort`, or `UpdateShortSentMessage` carries `MessageMedia::Document` with a valid `tl::types::Document` (`id != 0`, `access_hash != 0`, `dc_id > 0`, `size > 0`, and non-empty `file_reference`), `extract_meta_from_raw_media` builds `ForwardedDocumentMeta` directly with **0 extra Telegram RPCs**.
- **Single targeted fallback lookup (`ResolutionSource::SingleMessageLookup`)**:
  When a valid destination `message_id` is extracted (`Update::MessageId` without `NewMessage`, `UpdateShortMessage`, `UpdateShortChatMessage`, or a `MessageMedia` missing `file_reference`/document fields), `resolve_forwarded_from_updates` performs **exactly one** targeted `resolve_forwarded_document` call (`Client::get_messages_by_id`) using that destination message ID. It **never** polls `messages.GetHistory` for `/stream/...` text.

---

## 4. Feature Flag & Fallback to Go FSB

- **Feature flag:** `CINEFORGE_EXPERIMENTAL_RUST_STREAMER_RESOLVE` (checked by `is_experimental_direct_resolve_enabled()`).
  - Default is **disabled (`false`)**.
  - Enabled only when set to `"1"`, `"true"`, `"yes"`, or `"on"` (case-insensitive).
- **Fallback behavior:**
  - In `telegram_delivery.rs`, when the flag is enabled, `resolve_forwarded_from_updates` runs on the `ForwardMessages` response and logs only non-sensitive metadata (`forwarded_message_id`, `dc_id`, `total_size`, `resolution_source`).
  - If `Updates::TooLong`, peer mismatch, invalid ID, or lookup failure occurs, it logs a warning and continues into the existing Go FSB polling path automatically.
  - Because Phase 2B does not switch the playback route yet, default playback and FSB polling remain intact in all cases.

---

## 5. What Remains Before Replacing FSB

1. In-process personal streamer bot `Client` lifecycle (`Stopped` / `Starting` / `Ready` / `Failed`) backed by `streamer_session.enc`.
2. In-memory metadata LRU/TTL cache keyed by `(forwarded_message_id, bot_id)` + `FILE_REFERENCE_EXPIRED` refresh.
3. Clean-room local stream token (`?hash=`) generation/validation.
4. Switching `api/stream.rs` to stream from `telegram_streamer::stream_range` behind a playback route flag, followed by retiring `streamer_sidecar.rs` and `fsb.exe`.
