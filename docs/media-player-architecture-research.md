# Cineforge media player architecture review

Date: 2026-11-28

## Goal

Find a modern desktop-player architecture to use as a reference for a planned Cineforge player and controls redesign. The user reports that video playback itself is acceptable; the current window/fullscreen/control experience is the main concern.

## Current Cineforge structure

- The UI is React inside a Tauri WebView. `frontend/src/components/WatchPage.jsx` owns playback state, fullscreen state, input handling, track selection, and the player controls.
- Rust wraps the bundled LibVLC runtime in `src-tauri/src/services/vlc_player.rs`. On Windows it creates a native child HWND for video (`WS_CHILD`) and adjusts its position and size through `SetWindowPos`.
- The frontend measures `.libvlc-video-viewport` and sends its bounds to Rust. This synchronization is connected to resize, scroll, fullscreen, control visibility, and subtitle-panel changes.
- The visible controls are ordinary React/HTML controls in the WebView. They are currently docked below the native video surface, with a comment explaining this avoids the native surface covering them.
- Fullscreen is coordinated across the Tauri top-level window and the player’s CSS fullscreen class. This creates two separate window/layout states that need to stay synchronized.

Relevant files: `frontend/src/components/WatchPage.jsx`, `frontend/src/index.css`, `src-tauri/src/services/vlc_player.rs`, `src-tauri/src/commands.rs`, and `src-tauri/tauri.conf.json`.

## Primary-source references

| Reference | What the project/source documents | Relevance to Cineforge |
| --- | --- | --- |
| [Jellyfin Desktop](https://github.com/jellyfin/jellyfin-desktop) and its [releases](https://github.com/jellyfin/jellyfin-desktop/releases) | A maintained cross-platform desktop client. Recent releases describe a Qt 6 UI with an MpvQt dependency and include fixes for window geometry, maximize/fullscreen, Escape behavior, and fullscreen cursor handling. | Useful production reference for a complete desktop playback experience and the breadth of window/fullscreen edge cases. Its Qt UI is not a drop-in component for Cineforge’s React/Tauri frontend. |
| [mpv.net](https://github.com/mpvnet-player/mpv.net) | A Windows desktop player built around mpv, with a modern customizable GUI, on-screen controls, and Windows video acceleration. Its repository is GPL-2.0. | Strong Windows-only reference for control behavior, shortcuts, and fullscreen interaction. Use it as a visual/behavior reference; review its license before reusing code. |
| [IINA MPVController](https://github.com/iina/iina/blob/develop/iina/MPVController.swift) | IINA initializes libmpv through its render API and attaches frame-update notifications to its native video layer. Its controller observes media properties such as tracks and playback state. | Useful example of keeping the engine/controller separate from the native video view and UI state. It is macOS-specific, so use the separation pattern, not its Cocoa implementation. |
| [mpv libmpv examples](https://github.com/mpv-player/mpv-examples/blob/master/libmpv/README.md) | Describes native-window embedding (`wid`) and a render API that draws frames into an app-managed OpenGL target. The render path offers more overlay flexibility but requires the application to manage rendering and input forwarding; the project recommends it for many embedding cases while noting the complexity. | Directly explains the architectural tradeoff behind Cineforge’s current native child window versus a composited video surface. |
| [mpv render_gl.h](https://github.com/mpv-player/mpv/blob/master/include/mpv/render_gl.h) | Documents that the libmpv render API uses the host app’s graphics context; its Windows hardware-decoding interop has requirements including ANGLE for the documented OpenGL route. | A reminder that render-API integration may improve composition but adds significant graphics/GPU integration work on Windows. |
| [VLC’s Qt LibVLC player example](https://github.com/videolan/vlc/blob/master/doc/libvlc/QtPlayer/player.cpp) | Embeds LibVLC video into a GUI video widget placed in the main window’s layouts, with playback controls in that same GUI. Fullscreen toggles the application window and adjusts surrounding menu UI. | The closest reference if Cineforge keeps LibVLC: it demonstrates treating the host application window/layout as the owner of playback and fullscreen rather than making the engine’s child window independently fullscreen. The example is intentionally small, not a modern visual design system. |
| [Tauri `setFullscreen` API](https://v2.tauri.app/reference/javascript/api/namespacewindow/) | Tauri’s window API exposes a promise-based top-level fullscreen operation and documents its permission requirement. | Reinforces that app fullscreen should have one authoritative owner: Tauri’s top-level window state, reflected back into the player layout. |

## Findings and recommendations

### Findings

1. Cineforge’s video engine and UI do not share one rendering/composition surface. LibVLC paints into a native child window while the controls are DOM elements in a WebView. That is the central architectural constraint behind control overlay and sizing behavior.
2. The current approach makes the frontend responsible for continuously keeping the native video window aligned with a changing HTML rectangle. Fullscreen and controls visibility can therefore affect native child-window geometry.
3. A complete visual redesign does not automatically require replacing LibVLC. VLC’s own integration example confirms that LibVLC can be hosted in a normal application layout and controlled by that host window.
4. A render-API-based engine can give the host app more say over video composition, but mpv’s own examples show that it adds graphics-context, frame-loop, and input-forwarding complexity. It is an architectural option, not a low-risk UI-only fix.

### Recommended reference direction

For the first redesign, use **Jellyfin Desktop as the whole-player behavior reference** (window lifecycle, fullscreen, control visibility, and mature player states), **mpv.net as a Windows controls/interaction reference**, and **VLC’s Qt LibVLC example as the engine-hosting reference**. Keep LibVLC while redesigning Cineforge’s player shell around a single window/fullscreen owner and stable video geometry.

If Cineforge later requires controls drawn directly over the moving picture, make a separate prototype of a render-API/composited surface before committing to an engine migration. Compare it against the existing LibVLC child-window approach on the actual Windows build, including hardware decoding and subtitle/audio selection.

Do not copy another product’s full UI or adopt Qt just to solve this issue. Qt/QML is part of Jellyfin/Haruna’s native composition stack; Cineforge’s React controls cannot be dropped into those apps without a substantial frontend rewrite.

## Suggested redesign stages (planning only)

1. Split the current WatchPage responsibilities into a playback coordinator, video viewport, control overlay/panel, and track/subtitle panel, without changing the engine.
2. Define one player/window state model for playback, loading, errors, control visibility, and fullscreen. The Tauri window is the fullscreen authority.
3. Keep the viewport’s dimensions stable when controls appear/disappear; animate controls over a reserved/overlay layer where the chosen native-window composition permits it.
4. Prototype the desired video/control composition in the Windows Tauri build before implementing the full visual redesign.
5. Only consider replacing LibVLC if the prototype proves the current native child HWND cannot provide the required composition reliably.

## Limitations

This is an architecture/reference review, not a recommendation to migrate engines today. The external projects use different GUI frameworks and operating-system APIs; their UI widgets are not directly reusable in Cineforge. Verify licenses and platform support before copying any source code. Use these projects as design and integration references first.
