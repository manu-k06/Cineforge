# Rust Streamer Phase 3 — `TelegramStreamerService`, Lifecycle & Experimental Route (Historical)

> Superseded by the Rust-only playback migration. References to the Go sidecar below describe the earlier intermediate design and are not part of the current release.

## Scope & Guardrails

Phase 3 introduces `TelegramStreamerService`, an in-process Rust MTProto streamer service
with an explicit lifecycle state machine, single-flight startup, account isolation, and an
opt-in experimental Axum streaming route (`/api/stream/rust/{message_id}`).

- **Default playback remains unchanged:**
  `Forward media -> Go fsb.exe -> local Axum proxy (/api/stream/{id}) -> VLC`.
- Go `fsb.exe` (`TG-FileStreamBot/`), `streamer_sidecar.rs`, `frontend/`, database/Supabase,
  and release build configuration remain intact.

---

## 1. Client Ownership Model

In `src-tauri/src/services/telegram_streamer/service.rs`:

- **Who creates it:** `StreamerBackend::connect_streamer_client` (`LiveStreamerBackend` in
  production, `MockBackend` in tests). `LiveStreamerBackend` creates a `MemorySession`, a
  `SenderPool::new(mem_session, api_id)`, spawns `pool.runner.run()` as an owned `JoinHandle<()>`,
  and signs in the `grammers_client::Client` via `client.bot_sign_in(token, &api_hash)` +
  `client.is_authorized()`.
- **Who owns it:** `TelegramStreamerService` owns `Arc<RwLock<Option<OwnedStreamerClient>>>`,
  which holds `account_scope`, `Arc<dyn ChunkFetcher>` (wrapping the `Client`), a `disconnect`
  callback, and the `SenderPool` runner `JoinHandle<()>`. No borrowed `Client` references are
  held across long-lived tasks.
- **How it is shared with stream requests:** `open_stream()` verifies `is_ready()`, clones the
  `Arc<dyn ChunkFetcher>` out of `owned_client`, and registers a per-stream `CancelToken` in
  `active_streams`.
- **How it is disconnected / invalidated:** `stop()`, `stop_for_disconnect()`, and
  `reset_for_account_switch()` increment `generation`, cancel any in-flight `startup_cancel`,
  cancel all `active_streams`, take `OwnedStreamerClient` and call `shutdown()` (`client.disconnect()`
  + `runner_handle.abort()`). On disconnect or account switch (`clear_metadata = true`), the
  in-memory `DocumentCache` is cleared and `StreamTokenSigner` rotates to a new random HMAC key.
- **Single-flight startup:** `ensure_ready()` acquires `startup_mutex: tokio::sync::Mutex<()>`.
  Concurrent `ensure_ready()` calls serialize on `startup_mutex` and reuse the already-`Ready`
  client when `account_scope` matches, preventing duplicate client creation.

---

## 2. Lifecycle State Machine

States: `Stopped`, `Starting`, `Ready`, `Failed(String)`, `Stopping`.

1. **App starts disconnected:** `start_if_telegram_connected()` sees `current_connected_account() == None`,
   stays `Stopped`, and spawns no client.
2. **App starts connected:** `server.rs` spawns `TelegramStreamerService::spawn_warmup` in the
   background (non-blocking for UI). Transitions `Stopped -> Starting -> Ready` once `bot_sign_in`
   and `is_authorized()` succeed.
3. **Telegram connects while open:** `api/telegram.rs` (`check_qr`, `submit_code`, `submit_password`)
   triggers `TelegramStreamerService::spawn_warmup`.
4. **Telegram disconnects / signs out:** `api/telegram.rs` (`disconnect`) calls
   `stop_for_disconnect()`, cancelling active streams, stopping the client, and clearing the
   in-memory metadata cache and HMAC key.
5. **Telegram account switch / owner switch:** `api/telegram.rs` (`switch_account`, `set_owner`)
   calls `reset_for_account_switch()` *before* switching, tearing down the old account's client
   and state, and warms up the new account only if it is connected.
6. **App close:** `server.rs` graceful shutdown and `lib.rs` `RunEvent::Exit` call `stop()`,
   cancelling active streams and stopping the client while preserving encrypted disk sessions.

---

## 3. Experimental Route & Fallback Behavior

- **Feature flag:** `CINEFORGE_EXPERIMENTAL_RUST_STREAMER_PLAYBACK` (default **disabled**).
- **Route:** `/api/stream/rust/{message_id}` (GET and HEAD) in `src-tauri/src/api/stream.rs`,
  bound strictly to `127.0.0.1`.
  - Preserves `200 OK` / `206 Partial Content`, `Content-Range`, `Content-Length`, `Accept-Ranges: bytes`,
    and `Content-Type`.
  - Wraps the chunk receiver in `RustStreamBody`, whose `Drop` implementation cancels the active
    `CancelToken` and unregisters the stream immediately when VLC seeks or closes.
- **Delivery selection (`telegram_delivery.rs`):**
  - When `CINEFORGE_EXPERIMENTAL_RUST_STREAMER_PLAYBACK` is enabled, `deliver_candidate` calls
    `try_prepare_experimental_rust_stream` (`ensure_ready()` -> `resolve_forwarded_from_updates()`
    -> `register_resolved_stream()`), returning `/api/stream/rust/{msg_id}?hash={rust_token}` only
    when all steps succeed.
  - If disabled or if any step fails, it logs a warning and falls back to the existing Go FSB
    polling and `/api/stream/{channel_msg_id}?hash={hash}` path.

---

## 4. Verification & Test Results

- `cargo check --manifest-path src-tauri/Cargo.toml`: **Passed** (run after final edit).
- `cargo test --manifest-path src-tauri/Cargo.toml --no-run`: **Passed** (all unit tests in
  `telegram_streamer::service`, `telegram_streamer::cache`, `telegram_streamer::token`,
  `telegram_streamer::forward_resolve`, `telegram_streamer::download`, `telegram_streamer::range`,
  `telegram_streamer::location`, `telegram_streamer::error`, and `api::stream` compiled cleanly).
  *(Note: executing `cineforge_lib-*.exe` directly on Windows in this environment exits with
  `0xc0000139` `STATUS_ENTRYPOINT_NOT_FOUND` due to the Windows Tauri test harness DLL layout,
  so runtime execution of the compiled test binary requires running on a configured Windows
  test environment or Linux/CI runner.)*

---

## 5. Manual Test Plan (Before Switching Default Playback)

1. Start app with Telegram disconnected -> verify Rust streamer stays `Stopped`.
2. Connect Telegram -> confirm Rust streamer transitions to `Ready` in background.
3. Enable `CINEFORGE_EXPERIMENTAL_RUST_STREAMER_PLAYBACK=1` and play one movie -> confirm `/api/stream/rust/{id}` serves `206`/`200` to VLC.
4. Seek forward and backward -> confirm responsive `Content-Range` responses and cancellation of prior chunks.
5. Close the player during buffering -> confirm `RustStreamBody::drop` cancels active `upload.getFile` tasks.
6. Disconnect Telegram during playback -> confirm active stream cancels immediately.
7. Switch Telegram account -> confirm old account stream/cache invalidates and new account initializes cleanly.
8. Restart the app -> confirm connected warmup and preserved disk sessions.
9. Disable flag (or force Rust failure) -> confirm Go FSB fallback works seamlessly.
