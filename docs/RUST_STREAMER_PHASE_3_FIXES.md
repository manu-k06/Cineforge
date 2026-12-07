# Rust Streamer Phase 3 Fixes — Shared Ownership, Encrypted Session & Shutdown

## 1. Shared `TelegramStreamerService` Ownership

Every running Cineforge backend now creates **exactly one** `Arc<TelegramStreamerService>`:

- **Removed duplicate silent creations:**
  - `TelegramDeliveryService::new(...)` now requires `rust_streamer: Arc<TelegramStreamerService>` instead of creating its own instance.
  - `create_telegram_auth_router_with_services(...)` now requires `rust_streamer: Arc<TelegramStreamerService>` (removed the separate `create_telegram_auth_router_with_all_services` wrapper).
  - `create_router_with_services(...)` now requires `rust_streamer: Arc<TelegramStreamerService>` instead of creating a second instance internally.
- **Single creation point:**
  - `server.rs::create_router_with_warmup_handles` (and `create_test_router_with_services` for tests) creates one `Arc<TelegramStreamerService>` and passes clones of that same `Arc` to:
    - `TelegramDeliveryService`
    - `/api/telegram/auth` routes (`create_telegram_auth_router_with_services`)
    - `/api/stream/rust/{message_id}` (`create_stream_router`)
    - startup warmup (`TelegramStreamerService::spawn_warmup`)
    - Axum graceful shutdown & `RunningServer.rust_streamer`
- **Verified by test:** `server::tests::test_shared_telegram_streamer_across_delivery_and_routes` asserts `Arc::ptr_eq(delivery.rust_streamer(), &shared_streamer)` and verifies registering a stream token via `delivery.rust_streamer()` and opening/validating it via `shared_streamer.open_stream(...)`.

---

## 2. Encrypted Streamer Session Lifecycle

In `src-tauri/src/services/storage.rs` and `src-tauri/src/services/telegram_streamer/service.rs`:

- **Storage path:** `rust_streamer_session.enc` inside the active `(owner, account_id)` directory (`storage::get_rust_streamer_session_file_path()`), kept separate from Go FSB's `streamer_session.enc` SQLite file so falling back to Go FSB never clobbers SQLite data.
- **When read:** During `LiveStreamerBackend::connect_streamer_client` (startup warmup or `ensure_ready()`), `EncryptedDiskSessionStore::load(bot_token_fingerprint(token))` reads and DPAPI-decrypts `rust_streamer_session.enc`, validates the 64-bit FNV-1a token fingerprint, deserializes `PersistedSessionData`, restores it into `MemorySession::from(SessionData)` (via `RestorableMemorySession`), and verifies `client.is_authorized().await == Ok(true)`. If valid, the session is reused without calling `bot_sign_in`.
- **When written / rotated:** If no session exists, or if the stored file is corrupt, has a mismatched token fingerprint, or fails `is_authorized()`, the stale file is deleted, a fresh `RestorableMemorySession` signs in via `client.bot_sign_in(token, &api_hash)`, and the resulting `SessionData` is serialized and encrypted via `save_encrypted_rust_streamer_session(token_fp, &encoded)`. No plaintext session is ever written to disk.
- **When deleted:**
  - On explicit sign-out / active-account disconnect (`api/telegram.rs::disconnect`), `stop_for_disconnect()` cancels active streams, clears in-memory `DocumentCache`, rotates `StreamTokenSigner`, and `storage::delete_encrypted_rust_streamer_session()` deletes `rust_streamer_session.enc`.
  - On account switch (`switch_account` / `set_owner`) and normal app close (`stop()`), `rust_streamer_session.enc` is **preserved** per account scope on disk while in-memory cache/tokens/clients are torn down.

---

## 3. Unified Idempotent Shutdown Flow

- **Single normal shutdown path:** `server.rs` `with_graceful_shutdown` calls `rust_streamer_for_shutdown.stop().await` once when `ShutdownState`'s `oneshot` signal is sent by `lib.rs` `RunEvent::Exit`.
- **Defensive fallback:** `lib.rs` `RunEvent::Exit` only calls `rust_streamer.stop().await` if `ShutdownState`'s `oneshot` sender was already consumed (`!sent_server_shutdown`).
- **Idempotency:** `TelegramStreamerService::stop_internal` returns immediately without transitioning state or incrementing `stop_transitions` when already `Stopped` with no owned client, no startup cancellation token, and no active streams.

---

## 4. Fallback & Feature Flag

- `CINEFORGE_EXPERIMENTAL_RUST_STREAMER_PLAYBACK` must equal `"true"` (case-insensitive, trimmed) to enable experimental Rust playback; it is disabled by default and for any other value.
- Playback now uses `Forward media -> native Rust Telegram streamer -> /api/stream/rust/{id} -> VLC`.
- Any failure in Rust `ensure_ready()`, `resolve_forwarded_from_updates()`, `register_resolved_stream()`, session restore, or downloading automatically falls back to Go FSB.

---

## 5. Verification & Test Results

- `cargo check --manifest-path src-tauri/Cargo.toml`: **Passed** (exit code `0`).
- `cargo check --manifest-path src-tauri/Cargo.toml --tests`: **Passed** (exit code `0`; all Phase 3 tests in `service.rs`, `cache.rs`, `token.rs`, `forward_resolve.rs`, `api/stream.rs`, and `server.rs` typecheck cleanly).
- Full `cineforge_lib` Windows test linking (`cargo test --lib`): Blocked by a pre-existing `Cargo.toml` dependency conflict on Windows MSVC (`LNK1169` / `LNK2005`: `sqlite3_*` multiply defined between `libsqlite3_sys` from `rusqlite` and `liblibsql_ffi` from `grammers-session`).
- **Minimal SQLite-free test target (`streamer_unit_runner`)**: Executed `cargo test` directly against `cache.rs`, `download.rs`, `error.rs`, `forward_resolve.rs`, `location.rs`, `range.rs`, and `token.rs`:
  - **`23 passed; 0 failed; 0 ignored`** in `0.06s`.
  - *(Note: `service.rs`, `api/stream.rs`, and `server.rs` unit tests depend on `TelegramAuthService` / `LibraryDbService` / `axum` inside `cineforge_lib`, so they are verified via `cargo check --tests` until the pre-existing `rusqlite` vs `libsql-ffi` test-linking conflict is resolved or run on a non-MSVC target.)*
