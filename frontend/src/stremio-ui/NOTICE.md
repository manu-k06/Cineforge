# Third-Party UI Code Notice & Distribution Considerations

## Adapted Stremio Web UI Modules
The components and stylesheets in `frontend/src/stremio-ui/` are adapted from [Stremio Web](https://github.com/Stremio/stremio-web):
- Copyright (C) 2017-2026 Smart code 203358507
- License: **GNU General Public License v2.0 (GPL-2.0)** (see `LICENSE.md` in this directory)

Adapted from:
- `src/components/NavBar/HorizontalNavBar/SearchBar/`
- `src/routes/Search/` and `src/components/MetaItem/`
- `src/routes/Details/` (`Details.tsx`, `Background/`, `Hero/`, `Panel/`, `Streams/`, `Stream.tsx`, `variables.less`)
- `src/routes/Player/` (`styles.less`, `Buffering/`, `ControlBar/`)

## Distribution & License Decision Required
1. **Cineforge Frontend / Tauri App (GPL-2.0):** Incorporating GPL-2.0 UI code from Stremio Web means any distributed build of Cineforge containing these modules must comply with GPL-2.0 (including providing complete corresponding source code and preserving GPL-2.0 notices).
2. **Bundled `TG-FileStreamBot` Sidecar (AGPL-3.0):** The bundled Go streamer (`TG-FileStreamBot/LICENSE`) is licensed under **AGPL-3.0**. Under GNU licensing, GPL-2.0-only is incompatible with AGPL-3.0 if both form a single combined work. Before distributing Cineforge binaries, you must decide/confirm with legal counsel whether executing `fsb` as a separate OS sidecar process over local HTTP keeps it a separate independent program (mere aggregation), or whether the streamer integration must be separated/replaced.
3. **Bundled LibVLC Binaries (LGPLv2.1+ / GPLv2+):** Compatible with GPL-2.0 (`src-tauri/resources/vlc/THIRD_PARTY_NOTICES.txt`).
