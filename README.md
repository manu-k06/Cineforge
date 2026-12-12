# Cineforge

![Cineforge](frontend/public/assets/images/cineforge-wordmark.png)

Cineforge is a Windows desktop movie discovery and streaming application built with React, Tauri, and Rust. It lets users discover titles, connect a Telegram account, browse available media files, and play selected streams through an embedded LibVLC player.

The current desktop release is **1.2.4**.

## Features

- Movie discovery, search, title details, metadata, posters, and backdrops
- Stream/file selection with language and quality information
- Telegram account connection and account switching
- Native Rust Telegram range streaming
- Embedded LibVLC playback on Windows
- Keyboard and mouse playback controls
- Seeking with bounded range read-ahead
- Subtitles, audio-track selection, volume, fullscreen, and display modes
- Watch history and watchlist support
- Account, feedback, donation, and notification interfaces
- Windows installers distributed through GitHub Releases

## Download

Download the latest Windows installer from:

<https://github.com/manu-k06/Cineforge/releases/latest>

For Cineforge 1.2.4, both NSIS and MSI installers are available on the [v1.2.4 release page](https://github.com/manu-k06/Cineforge/releases/tag/v1.2.4).

## Requirements

### End users

- Windows 10 or Windows 11, 64-bit
- An active internet connection
- A Telegram account for stream access

### Development

- Node.js and npm
- Rust toolchain with the MSVC Windows target
- Tauri CLI 2.x
- Visual Studio C++ build tools for Windows
- WebView2 Runtime
- Supabase and Cloudflare credentials for cloud features

## Project layout

```text
frontend/                 React application and styling
src-tauri/                Tauri shell, Rust backend, LibVLC host, and streaming
src-tauri/resources/vlc/  Bundled LibVLC runtime files
cloud/                    Cloudflare Worker and admin web application
supabase/                 Canonical Supabase migrations and email templates
docs/                     Architecture, release, and operational documentation
```

Playback uses the native Rust Telegram streamer and the local Rust HTTP range-streaming API. The Windows player embeds the bundled LibVLC runtime through a native Windows host window.

## Local development

Install dependencies from the repository root and each frontend/cloud package as needed:

```powershell
npm install
npm --prefix frontend install
npm --prefix cloud/worker install
npm --prefix cloud/admin-web install
```

Create local environment files from the provided examples where applicable. Never commit `.env`, Telegram session files, service-role keys, bot tokens, or other credentials.

Run the desktop development app:

```powershell
npm run tauri:dev
```

Run the frontend in browser development mode:

```powershell
npm run dev
```

## Verification

```powershell
npm --prefix frontend run lint -- --quiet
npm --prefix frontend test
npm run build --prefix frontend
cargo check --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path src-tauri/Cargo.toml --tests
```

Build the Windows installers:

```powershell
npm run tauri:build
```

The generated installers are written under `src-tauri/target/release/bundle/`.

## Cloud services

The optional cloud components live under `cloud/`:

- `cloud/worker/` — Cloudflare Worker API
- `cloud/admin-web/` — administrative web interface
- `cloud/supabase/migrations/` — unique admin/usage migrations
- `supabase/migrations/` — canonical application migrations

Production secrets must be configured through the relevant provider secret stores. Do not place production credentials in the desktop bundle or repository.

## Security notes

- Telegram sessions are stored using the desktop storage protection implemented by the Rust backend.
- Service-role keys and worker secrets must remain server-side.
- Update download URLs are validated as HTTPS URLs.
- Do not commit `.env` files, session databases, logs, installers, or build directories.
- Verify installer hashes from the GitHub release page before distributing binaries.

## License

Cineforge source code is licensed under the [MIT License](LICENSE).

Third-party components retain their original licenses. In particular, the
bundled LibVLC runtime is distributed under its applicable LGPL/GPL terms;
see `src-tauri/resources/vlc/THIRD_PARTY_NOTICES.txt` and the accompanying
license files.

## Contributing

Before opening a pull request:

1. Keep secrets and generated files out of Git.
2. Run the frontend and Rust verification commands above.
3. Explain behavior changes and include reproduction steps for bug fixes.
4. Preserve the canonical Supabase migration policy.
