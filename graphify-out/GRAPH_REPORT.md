# Graph Report - Cineforge  (2026-11-25)

## Corpus Check
- 119 files · ~153,598 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 17 file(s) not represented in the graph (top: (none) 6, .bat 3, .example 2)

## Summary
- 1603 nodes · 3639 edges · 81 communities (71 shown, 10 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 74 edges (avg confidence: 0.92)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `b06fe706`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- CacheService
- api/search.py
- api.js
- TmdbService
- AuthService
- TelegramService
- models/__init__.py
- MediaCompatibilityService
- frontend/package.json
- telethon_compat.py
- TestSubtitleServiceAndEndpoints
- TestAiService
- Cineforge Backend
- TestAuthEndpointsAndService
- Cineforge Master Architecture & Implementation Roadmap (TODO)
- Result
- Settings
- CineforgeTrayApp
- update_public_profile
- .oxlintrc.json
- React + Vite
- vercel.json
- rules/graphify.md
- workflows/graphify.md
- app/__init__.py
- models/search.py
- SearchCandidate
- tray_app.py
- main.py
- TestStreamerBotIntegration
- api/auth.py
- typing
- proxy_to_streamer
- TestCacheService
- config.py
- provisioner.rs
- StreamerSidecarService
- api/search.rs
- api/metadata.rs
- history.py
- TmdbService
- storage.rs
- BotProvisioningService
- telegram_delivery.rs
- ScriptedBotSession
- sanitize.rs
- server.rs
- App.jsx
- telegram_search_parser.rs
- App
- Render & Supabase Free-Tier Deployment Guide: Personal-Bot Provisioning Service
- parse_bot_response
- SubtitleService
- ChannelRequirement
- AuthContext.jsx
- Navbar.jsx
- tauri.conf.json
- Completed Milestones
- MovieGrid.jsx
- package.json
- create_router_with_services
- TelegramDeliveryService
- .start_all_services
- ServerConfig
- login_helper.py
- test_api_routing.mjs
- lib.rs
- BackendInfo
- start_server
- export_session.py
- default.json
- ._on_tunnel_established
- index.ts
- get_ai_status
- health_check
- cineforge

## God Nodes (most connected - your core abstractions)
1. `resolveApiBase()` - 35 edges
2. `StreamerSidecarService` - 33 edges
3. `TelegramService` - 29 edges
4. `TelegramAuthActionResponse` - 29 edges
5. `TelegramAuthService` - 29 edges
6. `BotProvisioningService` - 24 edges
7. `MtprotoTelegramBackend` - 24 edges
8. `react` - 23 edges
9. `SearchCandidate` - 21 edges
10. `resolve_and_capture_media()` - 21 edges

## Surprising Connections (you probably didn't know these)
- `Stage 4.3: Go Streamer Sidecar Packaging & Local Progressive Video Streaming` --references--> `deliverCandidate()`  [INFERRED]
  LEARNING_LOG.md → frontend/src/services/api.js
- `Stage 4.2: Telegram Media Search & Result Selection` --references--> `SearchCandidate`  [INFERRED]
  LEARNING_LOG.md → backend/app/models/search.py
- `Stage 4.2: Telegram Media Search & Result Selection` --references--> `selectCandidate()`  [INFERRED]
  LEARNING_LOG.md → frontend/src/services/api.js
- `Desktop Bug Fixes & Resiliency Hardening` --references--> `ConfirmModal()`  [INFERRED]
  LEARNING_LOG.md → frontend/src/components/ConfirmModal.jsx
- `📋 Phase 2: Metadata Enrichment (TMDb / IMDb API Integration)` --references--> `MovieCard()`  [INFERRED]
  docs/BACKEND_TODO.md → frontend/src/components/MovieCard.jsx

## Import Cycles
- None detected.

## Communities (81 total, 10 thin omitted)

### Community 0 - "CacheService"
Cohesion: 0.14
Nodes (12): CacheService, normalize_search_query(), Any, Persist newly discovered Telegram candidates into Supabase movies_cache., Check if CineAI already resolved this exact prompt/vague query., Normalize query for consistent database indexing (lowercase, stripped, single…, Persist a CineAI resolution in ai_query_cache to avoid future LLM tokens., Save generated stream & player URLs in movies_cache for instant replay. (+4 more)

### Community 1 - "api/search.py"
Cohesion: 0.13
Nodes (22): asyncio, deliver_candidate_file(), post, Request, Trigger bot delivery for a candidate button, forward document to 'me', verify…, Validate and resolve a selected search result reference for upcoming delivery., select_search_result(), CandidateDeliveryRequest (+14 more)

### Community 2 - "api.js"
Cohesion: 0.15
Nodes (32): cleanupLegacyStorage(), getStorageKeys(), isEphemeralStreamUrl(), LEGACY_STORAGE_KEYS, loadLocal(), sanitizeHistoryItem(), sanitizeHistoryItems(), saveLocal() (+24 more)

### Community 3 - "TmdbService"
Cohesion: 0.07
Nodes (28): CastMember, MovieMetadata, BaseModel, TrendingMoviesResponse, Any, Construct fallback metadata when TMDb is not configured or title is not found., Search TMDb for movie metadata, fetch full details, credits, and videos.…, Extract a clean movie title and optional release year from messy release… (+20 more)

### Community 4 - "AuthService"
Cohesion: 0.32
Nodes (4): AuthService, Any, Service for validating Supabase JWT tokens and retrieving user profiles., Verify Supabase JWT token and return authenticated user metadata.

### Community 5 - "TelegramService"
Cohesion: 0.07
Nodes (30): MediaWaiter, Any, Click pagination callback on an active search result message and accumulate…, Disconnect the Telegram client during application shutdown., Targeted title search refinement: discovers all versions (1080p, 720p, MP4,…, Trigger bot delivery for a chosen candidate button, handle FSub gates, forward…, Check connection and user authentication status., Extract stream_url, watch_url, and download_url from Streamer Bot response. (+22 more)

### Community 6 - "models/__init__.py"
Cohesion: 0.18
Nodes (20): get_telegram_status(), get, post, Check if the Telethon user client is connected and authenticated without…, Development-only endpoint: Sends query to bot in private chat and returns…, Development-only endpoint: Registers an isolated waiter and waits for the next…, Development-only endpoint: Initiates Telegram deep link interaction with target…, test_delivery_flow() (+12 more)

### Community 7 - "MediaCompatibilityService"
Cohesion: 0.07
Nodes (17): MediaCompatibilityService, Any, Detects container tokens in title or button text using bounded word boundaries., Determines whether a media file is natively browser-playable or requires an…, Convenience boolean check., Ranks a list of SearchResultItem objects. Prioritizes: 1. Browser-compatible…, Centralized service to evaluate browser media compatibility and rank search…, Extracts container extension strictly from file suffix to prevent substring… (+9 more)

### Community 8 - "frontend/package.json"
Cohesion: 0.06
Nodes (30): dependencies, lucide-react, react, react-dom, react-router-dom, @supabase/supabase-js, @tauri-apps/api, devDependencies (+22 more)

### Community 9 - "telethon_compat.py"
Cohesion: 0.11
Nodes (15): Any, Isolated compatibility module for unmapped Telegram MTProto constructors.…, Compatibility implementation for Telegram constructor user#b1b8cc83 (Layer…, Idempotently registers constructor 0xb1b8cc83 into Telethon's type registry., register_telethon_compat(), UserCompatB1B8CC83, Verifies that serialization matches deserialization., Deserializes the exact byte structure captured from the live @Spoty_xbot error. (+7 more)

### Community 10 - "TestSubtitleServiceAndEndpoints"
Cohesion: 0.09
Nodes (11): Verify direct UTF-8 SRT download from Stremio CDN and conversion to WebVTT., Verify OpenSubtitles gzip decompression, conversion, and in-memory caching., GET /api/subtitles/tracks returns 200 with track list and demo fallback., Verify SRT format is converted to compliant WebVTT format., GET /api/subtitles/vtt returns 200 with text/vtt media type., GET /api/subtitles/demo.vtt returns 200 with text/vtt content., Verify BOM stripping and empty content handling., Verify demo WebVTT contains movie title and valid cue blocks. (+3 more)

### Community 11 - "TestAiService"
Cohesion: 0.12
Nodes (10): patch, Verify POST /api/ai/recommend endpoint., Verify POST /api/ai/ask companion endpoint., Verify GET /api/ai/status returns status and model info., Verify GET /api/search response contains ai_interpretation field., When GEMINI_API_KEY is unset, refine_movie_query returns clean fallback., Queries with explicit year e.g. 'Inception 2010' should bypass LLM call., Verify parsing of Gemini JSON output for vague plot searches. (+2 more)

### Community 12 - "Cineforge Backend"
Cohesion: 0.11
Nodes (17): 1. Create a Streaming Session, 1. Navigate to the Backend Directory, 2. Create & Activate Virtual Environment, 2. View Real-Time Buffering Health & Viability Metrics, 3. Install Dependencies, 3. View Probed Metadata & Compatibility (B7), 4. Configure `.env`, 4. Stream Byte Range (B6 Regression) (+9 more)

### Community 13 - "TestAuthEndpointsAndService"
Cohesion: 0.17
Nodes (6): Verify GET /api/auth/status returns status., GET /api/auth/me should return 401 when no token is supplied., GET /api/auth/me should return 401 when token verification fails., GET /api/auth/me should return user profile with valid Bearer token., Verify auth_service parses Supabase GoTrue user response correctly., TestAuthEndpointsAndService

### Community 14 - "Cineforge Master Architecture & Implementation Roadmap (TODO)"
Cohesion: 0.20
Nodes (9): 🏗️ Architecture & Data Flow Overview, Cineforge Master Architecture & Implementation Roadmap (TODO), 📋 Phase 1: CineAI Intelligence & Query Refinement Engine, 📋 Phase 3: Supabase Persistence & Zero-Latency Stream Caching, 📋 Phase 4: User Authentication (Login & Sign Up), 📋 Phase 5: User Watch History & Watchlist ("Continue Watching"), 📋 Phase 6: Subtitle Extraction & WebVTT Streaming, 📋 Phase 7: Bot Channel & Multi-Source Search Fallback (+1 more)

### Community 15 - "Result"
Cohesion: 0.06
Nodes (57): BoxFuture, DcOption, From, grammers_session, JoinHandle, LoginToken, MutexGuard, PasswordToken (+49 more)

### Community 16 - "Settings"
Cohesion: 0.43
Nodes (3): Settings, BaseSettings, field_validator

### Community 17 - "CineforgeTrayApp"
Cohesion: 0.18
Nodes (7): Menu, CineforgeTrayApp, Gracefully stop all services and notify Supabase., Copy active tunnel URL to clipboard., Restart all services., Exit the tray app completely., Construct the context menu for the system tray icon.

### Community 18 - "update_public_profile"
Cohesion: 0.17
Nodes (13): get_auth_status(), get_my_profile(), get_public_profile(), ProfileUpdatePayload, Any, BaseModel, get, patch (+5 more)

### Community 19 - ".oxlintrc.json"
Cohesion: 0.33
Nodes (5): plugins, rules, react/only-export-components, react/rules-of-hooks, $schema

### Community 20 - "React + Vite"
Cohesion: 0.50
Nodes (3): Expanding the Oxlint configuration, React Compiler, React + Vite

### Community 25 - "models/search.py"
Cohesion: 0.15
Nodes (19): _consolidate_title_groups(), _enrich_groups_with_metadata(), find_title_versions(), get_search_suggestions(), get_search_ui(), Any, get, Send a search query to the Telegram bot, aggregate candidates across pages,… (+11 more)

### Community 26 - "SearchCandidate"
Cohesion: 0.14
Nodes (13): SearchCandidate, SearchPaginationInfo, Any, Convert a candidate button into a rich SearchCandidate model., Aggregates paginated Telegram search candidate files, normalizes metadata, and…, Extract all candidate files and pagination metadata from a bot message., Deduplicate candidates preserving first-seen high-quality entries., Cluster candidate versions under canonical title keys and sort by query… (+5 more)

### Community 27 - "tray_app.py"
Cohesion: 0.18
Nodes (10): atexit, ctypes, pathlib, pil, pystray, subprocess, threading, acquire_single_instance_lock() (+2 more)

### Community 28 - "main.py"
Cohesion: 0.11
Nodes (21): get_demo_vtt(), get_subtitle_tracks(), get_vtt_track(), get, Search and return clean, multi-language subtitle tracks via API providers…, Fetch subtitle payload from provider, convert to standard W3C WebVTT, and…, Return synchronized test WebVTT captions., health_check() (+13 more)

### Community 29 - "TestStreamerBotIntegration"
Cohesion: 0.33
Nodes (3): Verify _extract_streamer_links correctly extracts stream, watch, and download…, Verify POST /api/search/deliver returns valid stream and player URLs., TestStreamerBotIntegration

### Community 30 - "api/auth.py"
Cohesion: 0.14
Nodes (16): get_cache_status(), get, Returns whether Supabase caching is active, along with total cached movies and…, CachedCandidateRecord, CacheStatsResponse, BaseModel, Operational statistics for Cineforge Supabase cache., Database representation of a cached movie candidate in Supabase. (+8 more)

### Community 31 - "typing"
Cohesion: 0.11
Nodes (23): argparse, discover_movies(), get_metadata_status(), get_movie_metadata(), get_popular_movies(), get_top_rated_movies(), get_trending_movies(), get (+15 more)

### Community 32 - "proxy_to_streamer"
Cohesion: 0.29
Nodes (6): api_route, AsyncClient, get_streamer_client(), proxy_to_streamer(), Request, Proxy video streaming and download range requests to local Go FileStreamBot…

### Community 33 - "TestCacheService"
Cohesion: 0.14
Nodes (7): Verify GET /api/search returns is_cached=True on cache hit without calling…, Verify GET /api/cache/status returns status info., Verify search query normalization., When SUPABASE_URL is not set, cache operations must gracefully no-op., Verify conversion of Supabase database rows into SearchCandidate models., Verify caching of CineAI prompt interpretations., TestCacheService

### Community 34 - "config.py"
Cohesion: 0.11
Nodes (27): ask_companion(), get_recommendations(), post, Interprets vague descriptions, corrects typos, and outputs a canonical search…, Generate movie or show recommendations matching a theme, mood, or natural…, Ask trivia, plot questions, or lore about a specific movie/show., refine_query(), AiCompanionAskRequest (+19 more)

### Community 35 - "provisioner.rs"
Cohesion: 0.08
Nodes (55): Duration, extract, grammers_client, hashset, IntoResponse, memorysession, rand, routing (+47 more)

### Community 36 - "StreamerSidecarService"
Cohesion: 0.09
Nodes (43): Child, path, request, check_qr(), create_telegram_auth_router(), create_telegram_auth_router_with_services(), disconnect(), get_auth_status() (+35 more)

### Community 37 - "api/search.rs"
Cohesion: 0.10
Nodes (43): delivery, error, hashmap, search, create_search_router(), deliver_candidate_handler(), find_versions_handler(), get_suggestions_handler() (+35 more)

### Community 38 - "api/metadata.rs"
Cohesion: 0.08
Nodes (46): axum, AxumPath, deserialize, HeaderMap, Response, create_metadata_router(), default_language(), default_sort_by() (+38 more)

### Community 39 - "history.py"
Cohesion: 0.27
Nodes (17): add_to_watchlist(), BulkSyncPayload, clear_all_watch_history(), delete_watch_history(), _get_supabase_client(), get_watch_history(), get_watchlist(), Any (+9 more)

### Community 40 - "TmdbService"
Cohesion: 0.09
Nodes (33): metadata, sanitize_movie_query, CastMember, CrewMember, default_source(), MetadataStatusResponse, MovieMetadata, Option (+25 more)

### Community 41 - "storage.rs"
Cohesion: 0.16
Nodes (32): c_void, fs, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData(), CryptUnprotectData(), DataBlob, decrypt(), delete_encrypted_bot_mapping() (+24 more)

### Community 42 - "BotProvisioningService"
Cohesion: 0.12
Nodes (22): grammers_tl_types_as_tl, ChallengeRequest, ChallengeResponse, PersonalBotInfo, PersonalBotMapping, RegisterBotRequest, Option, String (+14 more)

### Community 43 - "telegram_delivery.rs"
Cohesion: 0.16
Nodes (25): ReplyMarkup, S, BotMediaDoc, CapturedMedia, extract_buttons_from_reply_markup(), FLOOD_WAIT_RE, is_genuine_media_doc(), resolve_and_capture_media() (+17 more)

### Community 44 - "ScriptedBotSession"
Cohesion: 0.18
Nodes (15): FnMut, Message, BotChatMessage, BotDeliverySession, extract_bot_chat_message(), extract_flood_wait_seconds(), JoinChannelOutcome, Box (+7 more)

### Community 45 - "sanitize.rs"
Cohesion: 0.18
Nodes (25): AMPERSAND_RE, BRACKET_SIZE_RE, BRACKETS_RE, EXT_END_RE, EXT_WORD_RE, get_current_year(), JUNK_PATTERN_RE, LazyLock (+17 more)

### Community 46 - "server.rs"
Cohesion: 0.13
Nodes (23): create_metadata_router, create_search_router, create_stream_router, create_telegram_auth_router_with_services, http, serviceext, socketaddr, create_test_router_with_services() (+15 more)

### Community 47 - "App.jsx"
Cohesion: 0.16
Nodes (16): ContinueWatchingRail(), DeliveryModal(), Footer(), QUICK_SUGGESTIONS, SearchBar(), FILTER_OPTIONS, QUICK_SUGGESTIONS, SearchModal() (+8 more)

### Community 48 - "telegram_search_parser.rs"
Cohesion: 0.19
Nodes (17): BUTTON_PAGE_RE, ENCODER_ENG_RE, ENCODER_RE, ENG_RE, EXTENSION_RE, HIN_RE, KAN_RE, MAL_RE (+9 more)

### Community 49 - "App"
Cohesion: 0.20
Nodes (17): 📋 Phase 2: Metadata Enrichment (TMDb / IMDb API Integration), App(), MovieCard(), PlayerModal(), categorizeLanguage(), getLanguageBadgeInfo(), VersionPickerModal(), getMovieExtras() (+9 more)

### Community 50 - "Render & Supabase Free-Tier Deployment Guide: Personal-Bot Provisioning Service"
Cohesion: 0.09
Nodes (21): 1. Architectural Boundaries & Principles, 1. Hybrid Free-Tier Architecture (Stateless Render + Durable Supabase), 2. Hosting Requirements, 2. Step 1: Apply Supabase Database Migration, 3. Server Secrets & Environment Variables, 3. Step 2: Retrieve Supabase Server Credentials, 4. How the Owner Enables Bot Management Mode in @BotFather, 4. Step 3: Deploy `cineforge-provisioner` on Render (+13 more)

### Community 51 - "parse_bot_response"
Cohesion: 0.17
Nodes (22): detect_channel_requirement(), detect_language(), extract_pagination(), normalize_button(), parse_bot_response(), parse_channel_link(), parse_deep_link(), parse_size_bytes() (+14 more)

### Community 52 - "SubtitleService"
Cohesion: 0.18
Nodes (12): BaseModel, SubtitleTrack, clean_movie_title(), Scrub messy release strings, telegram handles, bot prefixes, and rip tags to…, Service for discovering, downloading, and streaming multi-language WebVTT…, Generate high-quality synchronized sample WebVTT for playback testing…, Query Stremio OpenSubtitles v3 CDN API for verified movie subtitles. Bypasses…, Query OpenSubtitles REST API for verified movie subtitles. Supports lookup by… (+4 more)

### Community 53 - "ChannelRequirement"
Cohesion: 0.23
Nodes (17): ChannelRequirement, Display, Formatter, HashMap, MovieMetadata, Option, Result, String (+9 more)

### Community 54 - "AuthContext.jsx"
Cohesion: 0.16
Nodes (12): AuthModal(), ToastContainer(), AuthContext, AuthProvider(), useAuth(), DialogContext, DialogProvider(), frontend_src_index (+4 more)

### Community 55 - "Navbar.jsx"
Cohesion: 0.21
Nodes (15): AvatarPickerModal(), Navbar(), TelegramConnectModal(), useDialog(), checkTelegramQr(), disconnectTelegram(), getTelegramAuthStatus(), requestTelegramPhoneCode() (+7 more)

### Community 56 - "tauri.conf.json"
Cohesion: 0.11
Nodes (18): app, security, windows, build, beforeBuildCommand, beforeDevCommand, devUrl, frontendDist (+10 more)

### Community 57 - "Completed Milestones"
Cohesion: 0.12
Nodes (15): ConfirmModal(), Architectural Decisions & Concepts Learned, Cineforge Learning & Architectural Log, Completed Milestones, Desktop Bug Fixes & Resiliency Hardening, Next Steps, Project Goal, Stage 1: Tauri 2 Desktop Shell (+7 more)

### Community 58 - "MovieGrid.jsx"
Cohesion: 0.44
Nodes (12): HeroBanner(), FALLBACK_MALAYALAM_HITS, FALLBACK_TOP_RATED_CLASSICS, MovieGrid(), fetchAllRails(), getPopularMovies(), getRegionalMovies(), getTopRatedMovies() (+4 more)

### Community 59 - "package.json"
Cohesion: 0.14
Nodes (13): description, devDependencies, @tauri-apps/cli, name, private, scripts, build, dev (+5 more)

### Community 60 - "create_router_with_services"
Cohesion: 0.20
Nodes (12): CorsLayer, build_restricted_cors(), create_router(), create_router_with_services(), Arc, Router, TmdbService, test_api_health_endpoint() (+4 more)

### Community 61 - "TelegramDeliveryService"
Cohesion: 0.32
Nodes (5): Arc, CandidateDeliveryRequest, CandidateDeliveryResponse, Instant, TelegramDeliveryService

### Community 62 - ".start_all_services"
Cohesion: 0.20
Nodes (7): Image, create_tray_icon(), Launch fsb.exe, backend uvicorn, and cloudflared tunnel with NO console windows., Update the system tray icon image, title, and menu., Start services and enter the system tray event loop., Generate a dynamic high-DPI tray icon., Clean up existing port listeners and leftover processes.

### Community 63 - "ServerConfig"
Cohesion: 0.28
Nodes (7): Ipv4Addr, pathbuf, load_env_files(), Default, Self, String, ServerConfig

### Community 64 - "login_helper.py"
Cohesion: 0.29
Nodes (7): main(), update_qr_files(), qrcode, sys, telethon, telethon_errors, webbrowser

### Community 65 - "test_api_routing.mjs"
Cohesion: 0.25
Nodes (7): contentRange, expectedEndpoints, requestedEndpoints, searchEndpoints, testServer, tgEndpoints, ref_node_http

### Community 66 - "lib.rs"
Cohesion: 0.32
Nodes (7): manager, oneshot, Mutex, Option, Sender, run(), ShutdownState

### Community 67 - "BackendInfo"
Cohesion: 0.32
Nodes (7): get_backend_info(), State, BackendInfo, Option, Sender, String, RunningServer

### Community 68 - "start_server"
Cohesion: 0.29
Nodes (7): Box, Error, Result, Send, start_server(), test_start_server_ephemeral_port_and_shutdown(), Sync

### Community 69 - "export_session.py"
Cohesion: 0.33
Nodes (4): Utility to export existing cineforge_session.session into a…, os, telethon_sessions, telethon_sync

### Community 70 - "default.json"
Cohesion: 0.33
Nodes (5): description, identifier, permissions, $schema, windows

### Community 71 - "._on_tunnel_established"
Cohesion: 0.33
Nodes (3): Publish status to Supabase using publish_tunnel utility., Continuously check tunnel URL and ensure processes remain healthy., Invoked when Cloudflare tunnel URL is established.

### Community 72 - "index.ts"
Cohesion: 0.40
Nodes (3): ref_https, ALLOWED_ORIGINS, ALLOWED_PATH_PATTERNS

### Community 73 - "get_ai_status"
Cohesion: 0.67
Nodes (3): get_ai_status(), get, Returns the operational status and model configured for CineAI.

### Community 74 - "health_check"
Cohesion: 0.67
Nodes (3): health_check(), Json, Value

## Knowledge Gaps
- **141 isolated node(s):** `$schema`, `plugins`, `react/rules-of-hooks`, `react/only-export-components`, `name` (+136 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 525 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **10 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `SearchCandidate` connect `SearchCandidate` to `CacheService`, `api/search.py`, `config.py`, `TestCacheService`, `models/__init__.py`, `models/search.py`, `Completed Milestones`?**
  _High betweenness centrality (0.223) - this node is a cross-community bridge._
- **Why does `Stage 4.2: Telegram Media Search & Result Selection` connect `Completed Milestones` to `SearchCandidate`, `api.js`?**
  _High betweenness centrality (0.183) - this node is a cross-community bridge._
- **Why does `selectCandidate()` connect `api.js` to `App`, `Completed Milestones`, `App.jsx`?**
  _High betweenness centrality (0.174) - this node is a cross-community bridge._
- **Are the 4 inferred relationships involving `TelegramService` (e.g. with `CandidateDeliveryRequest` and `CandidateDeliveryResponse`) actually correct?**
  _`TelegramService` has 4 INFERRED edges - model-reasoned connections that need verification._
- **What connects `$schema`, `plugins`, `react/rules-of-hooks` to the rest of the system?**
  _141 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `CacheService` be split into smaller, more focused modules?**
  _Cohesion score 0.14285714285714285 - nodes in this community are weakly interconnected._
- **Should `api/search.py` be split into smaller, more focused modules?**
  _Cohesion score 0.12643678160919541 - nodes in this community are weakly interconnected._