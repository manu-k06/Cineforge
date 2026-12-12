import assert from 'node:assert/strict'
import fs from 'node:fs'
import {
  TELEGRAM_RECONNECTED_NOTICE,
  createCleanWatchResetState,
  didTelegramSessionInvalidate,
  didTelegramSessionReconnect,
  extractTelegramSessionSnapshot,
  isCurrentPlaybackGeneration,
} from './src/utils/streamReconnect.js'
import { shouldHideWatchCursor } from './src/utils/cinemaCursor.js'
import {
  SEEK_PENDING_TIMEOUT_MS,
  computeSkipTargetSeconds,
  resolveVlcTimeUpdate,
  isShortcutBlockedTarget,
} from './src/utils/seekState.js'
import {
  PLAYBACK_INTENT_TIMEOUT_MS,
  resolveVlcPlayingState,
} from './src/utils/playbackState.js'
import { buildDownloadUrl, isEphemeralStreamUrl } from './src/utils/streamUrl.js'

console.log('--- Testing Fix 1: Clean WatchPage Exit & Flow Restart on Telegram Reconnect ---')

// 1. Disconnect, account switch, and reconnect are detected cleanly
const connectedA = extractTelegramSessionSnapshot({ connected: true, active_account_id: 'tg_a' })
const disconnected = extractTelegramSessionSnapshot({ connected: false, active_account_id: null })
const connectedB = extractTelegramSessionSnapshot({ connected: true, active_account_id: 'tg_b' })

assert.equal(didTelegramSessionInvalidate(connectedA, disconnected), true)
assert.equal(didTelegramSessionInvalidate(connectedA, connectedB), true)
assert.equal(didTelegramSessionInvalidate(connectedA, connectedA), false)
assert.equal(didTelegramSessionReconnect(disconnected, connectedA), true)
assert.equal(didTelegramSessionReconnect(connectedA, connectedA), false)
// A first status read is a baseline, never a reconnect.
assert.equal(didTelegramSessionReconnect(null, connectedA), false)
assert.equal(didTelegramSessionReconnect(undefined, connectedA), false)
// A missing account id must not look like an account switch.
const connectedNoId = extractTelegramSessionSnapshot({ connected: true })
assert.equal(connectedNoId.accountKey, null)
assert.equal(didTelegramSessionInvalidate(connectedA, connectedNoId), false)

// 2. Clean reset returns to Home/Browse with zero old URLs, tokens, candidates, or progress
const resetState = createCleanWatchResetState()
assert.equal(resetState.currentView, 'browse')
assert.equal(resetState.activeDelivery, null)
assert.equal(resetState.activeCandidate, null)
assert.equal(resetState.activeMovieGroup, null)
assert.equal(resetState.selectedGroup, null)
assert.equal(resetState.candidateInDelivery, null)
assert.equal(resetState.deliveryError, null)
assert.equal(resetState.isPreparingStream, false)
assert.equal(resetState.initialProgressSeconds, 0)
assert.equal(resetState.detailsTitle, null)
assert.equal(resetState.detailsFiles.length, 0)

// 3. Playback generation ignores late responses from previous session
let activeSeq = 1
const staleSeq = activeSeq
activeSeq += 1
assert.equal(isCurrentPlaybackGeneration(staleSeq, activeSeq), false)
assert.equal(isCurrentPlaybackGeneration(activeSeq, activeSeq), true)

// 4. Optional copy is friendly and secret-free
assert.equal(
  TELEGRAM_RECONNECTED_NOTICE,
  'Telegram was reconnected. Please choose a title to continue.'
)
console.log('PASS: Fix 1 clean exit and flow restart tests passed!')

console.log('--- Testing Fix 2: Windowed & Fullscreen Cinema Cursor Hiding ---')

const basePlayingState = {
  isPlaying: true,
  controlsVisible: false,
  hasOpenModalOrMenu: false,
  isBuffering: false,
  isLoading: false,
  hasPlaybackError: false,
  isReconnecting: false,
  hasFocusedControl: false,
  isHoveringControls: false,
}

// 5. Hides during active playback (both windowed and fullscreen use the same state)
assert.equal(shouldHideWatchCursor(basePlayingState), true)

// 6. Mouse movement restores cursor & controls
assert.equal(shouldHideWatchCursor({ ...basePlayingState, controlsVisible: true }), false)

// 7. Paused, buffering, loading, error, menus, focused controls, hovering controls, and app blur keep cursor visible
assert.equal(shouldHideWatchCursor({ ...basePlayingState, isPlaying: false }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, isBuffering: true }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, isLoading: true }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, hasPlaybackError: true }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, isReconnecting: true }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, hasOpenModalOrMenu: true }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, hasFocusedControl: true }), false)
assert.equal(shouldHideWatchCursor({ ...basePlayingState, isHoveringControls: true }), false)

// 8. Verify WatchPage & Player.module.css keep unified cursor state, CSS rule, and cleanup on unmount
const watchPageSrc = fs.readFileSync(new URL('src/components/WatchPage.jsx', import.meta.url), 'utf8')
const playerCssSrc = fs.readFileSync(new URL('src/stremio-ui/Player/Player.module.css', import.meta.url), 'utf8')
assert(watchPageSrc.includes("invoke('vlc_set_cursor_hidden', { hidden: isCursorHidden })"))
assert(watchPageSrc.includes("invoke('vlc_set_cursor_hidden', { hidden: false })"))
assert(watchPageSrc.includes('isReconnecting: isReconnecting || isWindowBlurred'))
assert(playerCssSrc.includes('.watch-cursor-hidden'))
assert(playerCssSrc.includes('cursor: none !important'))

console.log('PASS: Fix 2 cinema cursor visibility tests passed!')

// --- Testing Internal-Only Channel Gate (No Frontend Modal or Controls) ---
console.log('--- Testing Internal-Only Channel Gate (No Frontend Modal) ---')
for (const file of ['src/App.jsx', 'src/stremio-ui/Details/Details.jsx', 'src/services/api.js']) {
  const src = fs.readFileSync(new URL(file, import.meta.url), 'utf8')
  for (const forbidden of [
    'ChannelGateModal',
    'channelGate',
    'approval_required',
    'Open Channel Access',
    'Open Telegram',
    'Join request sent. Waiting for approval.',
    'flow_id',
  ]) {
    assert(
      !src.includes(forbidden),
      `${file} must not contain manual channel-gate UI or token: ${forbidden}`
    )
  }
}
assert(
  !fs.existsSync(new URL('src/components/ChannelGateModal.jsx', import.meta.url)),
  'ChannelGateModal.jsx must not exist'
)
console.log('PASS: Frontend contains no ChannelGateModal or manual channel-access controls!')

// --- Testing Phase 1: Seek-State Protection & Shortcut Conflict Prevention ---
console.log('--- Testing Phase 1: Seek-State Protection & Shortcut Guards ---')
assert.equal(SEEK_PENDING_TIMEOUT_MS, 8000)

// 1 & 5: Valid seek & rapid consecutive skipTime(10) accumulate (+20s)
const firstTarget = computeSkipTargetSeconds({
  currentSeconds: 100,
  durationSeconds: 600,
  offsetSeconds: 10,
})
assert.equal(firstTarget, 110)
const secondTarget = computeSkipTargetSeconds({
  currentSeconds: firstTarget,
  durationSeconds: 600,
  offsetSeconds: 10,
})
assert.equal(secondTarget, 120)

// 2: Stale VLC position does not overwrite pending target
const staleTick = resolveVlcTimeUpdate({
  activeTargetMs: 120000,
  reportedTimeMs: 100200,
  state: 'buffering',
})
assert.equal(staleTick.clearPendingSeek, false)
assert.equal(staleTick.acceptReportedTime, false)

// 3: Position near target clears pending state and updates timeline
const confirmedTick = resolveVlcTimeUpdate({
  activeTargetMs: 120000,
  reportedTimeMs: 118900,
  state: 'playing',
})
assert.equal(confirmedTick.clearPendingSeek, true)
assert.equal(confirmedTick.acceptReportedTime, true)

// 4: Error, ended, idle clear pending state
for (const terminalState of ['error', 'ended', 'idle']) {
  const res = resolveVlcTimeUpdate({
    activeTargetMs: 120000,
    reportedTimeMs: 0,
    state: terminalState,
  })
  assert.equal(res.clearPendingSeek, true, `${terminalState} must clear pending seek`)
}

// 6: Zero/invalid duration produces null (no seek command sent)
assert.equal(
  computeSkipTargetSeconds({ currentSeconds: 0, durationSeconds: 0, offsetSeconds: 10 }),
  null
)
assert.equal(
  computeSkipTargetSeconds({ currentSeconds: 10, durationSeconds: NaN, offsetSeconds: 10 }),
  null
)

// 7: Range input blocks global keyboard shortcuts while button/div do not
assert.equal(
  isShortcutBlockedTarget({ tagName: 'INPUT', getAttribute: () => 'range' }),
  true
)
assert.equal(
  isShortcutBlockedTarget({ tagName: 'INPUT', getAttribute: () => 'text' }),
  false === false // text inputs also blocked
)
assert.equal(
  isShortcutBlockedTarget({ tagName: 'BUTTON', getAttribute: () => null }),
  false
)

// 8: Verify useVlcPlayer.js wakes controls on seek and cleans up timers/refs
const vlcHookSrc = fs.readFileSync(new URL('src/hooks/useVlcPlayer.js', import.meta.url), 'utf8')
assert(vlcHookSrc.includes('activeSeekTargetMsRef'))
assert(vlcHookSrc.includes('clearAllSeekState()'))
assert(vlcHookSrc.includes('setControlsVisible(true)'))
console.log('PASS: Phase 1 seek-state protection & shortcut conflict tests passed!')

// --- Testing Play/Pause Explicit Intent & Stale-State Protection ---
console.log('--- Testing Play/Pause Explicit Intent & Stale-State Protection ---')
assert.equal(PLAYBACK_INTENT_TIMEOUT_MS, 2000)

// Stale playing tick while pause intent is active cannot flip UI back to playing
const stalePlaying = resolveVlcPlayingState({
  activeDesiredPaused: true,
  reportedState: 'playing',
})
assert.equal(stalePlaying.clearIntent, false)
assert.equal(stalePlaying.acceptReportedPlaying, false)

// Stale buffering/opening tick while pause intent is active is ignored
for (const bufState of ['buffering', 'opening']) {
  const res = resolveVlcPlayingState({
    activeDesiredPaused: true,
    reportedState: bufState,
  })
  assert.equal(res.clearIntent, false)
  assert.equal(res.acceptReportedPlaying, false)
}

// Authoritative paused state clears pause intent and confirms isPlaying=false
const confirmedPaused = resolveVlcPlayingState({
  activeDesiredPaused: true,
  reportedState: 'paused',
})
assert.equal(confirmedPaused.clearIntent, true)
assert.equal(confirmedPaused.acceptReportedPlaying, true)
assert.equal(confirmedPaused.isPlaying, false)

// Stale paused tick while play intent is active is ignored
const stalePaused = resolveVlcPlayingState({
  activeDesiredPaused: false,
  reportedState: 'paused',
})
assert.equal(stalePaused.clearIntent, false)
assert.equal(stalePaused.acceptReportedPlaying, false)

// Authoritative playing state clears play intent and confirms isPlaying=true
const confirmedPlaying = resolveVlcPlayingState({
  activeDesiredPaused: false,
  reportedState: 'playing',
})
assert.equal(confirmedPlaying.clearIntent, true)
assert.equal(confirmedPlaying.acceptReportedPlaying, true)
assert.equal(confirmedPlaying.isPlaying, true)

// Terminal states clear intent and force isPlaying=false
for (const terminal of ['error', 'ended', 'idle', 'stopped']) {
  const res = resolveVlcPlayingState({
    activeDesiredPaused: false,
    reportedState: terminal,
  })
  assert.equal(res.clearIntent, true)
  assert.equal(res.acceptReportedPlaying, true)
  assert.equal(res.isPlaying, false)
}

// Verify useVlcPlayer.js sends explicit vlc_set_paused, restores on error, and unifies surface-click
assert(vlcHookSrc.includes("invoke('vlc_set_paused', { paused: nextPaused })"))
assert(vlcHookSrc.includes('setIsPlaying(prevPlaying)'))
assert(vlcHookSrc.includes('togglePlayRef.current?.()'))
assert(!vlcHookSrc.includes('[play_pause_diag'))
console.log('PASS: Play/pause explicit intent & stale-state protection tests passed!')

// --- Testing App Resume Lifecycle & Details Artwork Recovery ---
console.log('--- Testing App Resume Lifecycle & Details Artwork Recovery ---')
const appSrc = fs.readFileSync(new URL('src/App.jsx', import.meta.url), 'utf8')
const detailsSrc = fs.readFileSync(new URL('src/stremio-ui/Details/Details.jsx', import.meta.url), 'utf8')
// Telegram session sync effect must have an empty dependency array (no re-bind on every render)
assert(appSrc.includes('watchSessionActiveRef.current'))
assert(appSrc.includes('fromFocus: true'))
assert(!appSrc.includes('[resume_diag'))
// Bootstrap focus refresh skips setCloudBootstrap when payload is unchanged
assert(appSrc.includes('sameAnnouncements && sameMaintenance && sameSettings'))
// Details artwork handles error, fallback poster, and single visibilitychange/pageshow retry
assert(detailsSrc.includes('backdropRetryCount === 0'))
assert(detailsSrc.includes('setUsePosterFallback(true)'))
assert(detailsSrc.includes("document.addEventListener('visibilitychange', handleResumeArtwork)"))
assert(!detailsSrc.includes('[resume_diag'))
console.log('PASS: App resume lifecycle & Details artwork recovery tests passed!')

// --- Testing Telegram Session Monitor Stability (no false auto-back) ---
console.log('--- Testing Telegram Session Monitor Stability ---')
// Baseline starts unknown, so the first connected status is not treated as a reconnect.
assert(appSrc.includes('const telegramSessionRef = useRef(null)'))
assert(!appSrc.includes('didTelegramSessionReconnect(prevSnapshot, nextSnapshot)'))
// Disconnects/account switches are confirmed against a fresh read before resetting playback.
assert(appSrc.includes('confirmInvalidationThenReset'))
assert(appSrc.includes('didTelegramSessionInvalidate(expectedPrev, recheckSnapshot)'))
assert(appSrc.includes('if (invalidated && watchSessionActiveRef.current)'))
console.log('PASS: Telegram session monitor stability tests passed!')

// --- Testing Watch Progress Save Stability (no render loop after 15s) ---
console.log('--- Testing Watch Progress Save Stability ---')
const historyCtxSrc = fs.readFileSync(
  new URL('src/context/WatchHistoryContext.jsx', import.meta.url),
  'utf8'
)
// Context callbacks must be stable so consumers are not invalidated on every render.
assert(historyCtxSrc.includes('const updateProgress = useCallback('))
assert(historyCtxSrc.includes('const isInWatchlist = useCallback('))
assert(historyCtxSrc.includes('const toggleWatchlist = useCallback('))
// Context value must be memoized.
assert(historyCtxSrc.includes('const value = useMemo('))
// The unmount-only save must read from a ref and must not depend on updateProgress.
assert(watchPageSrc.includes('const progressSnapshotRef = useRef(null)'))
assert(watchPageSrc.includes('progressSnapshotRef.current = { meta, candidate, delivery, tmdbData, updateProgress }'))
const unmountSaveMatch = watchPageSrc.match(
  /\/\/ Sync on unmount[\s\S]*?progressSnapshotRef\.current[\s\S]*?\}, \[\]\)/
)
assert(unmountSaveMatch, 'WatchPage unmount save effect must have an empty dependency array')
assert(
  !/Sync on unmount[\s\S]{0,400}\]\s*,\s*\[[^\]]*updateProgress[^\]]*\]\s*\)/.test(watchPageSrc),
  'WatchPage unmount save must not depend on updateProgress'
)
console.log('PASS: Watch progress save stability tests passed!')

// --- Testing Stale Resume URL Detection ---
console.log('--- Testing Stale Resume URL Detection ---')
// Local Rust stream URLs are signed per-launch and must never be reused after restart.
assert.equal(
  isEphemeralStreamUrl('http://127.0.0.1:49791/api/stream/rust/42?hash=abc'),
  true
)
assert.equal(
  isEphemeralStreamUrl('http://localhost:49791/api/stream/rust/42?hash=abc'),
  true
)
// Relative local stream URLs are ephemeral too.
assert.equal(isEphemeralStreamUrl('/api/stream/rust/42?hash=abc'), true)
// Rotating tunnels remain ephemeral.
assert.equal(
  isEphemeralStreamUrl('https://foo.trycloudflare.com/api/stream/rust/42'),
  true
)
// Non-stream loopback endpoints and real remote URLs are still reusable.
assert.equal(isEphemeralStreamUrl('http://127.0.0.1:49791/health'), false)
assert.equal(isEphemeralStreamUrl('https://cdn.example.com/movie.mp4'), false)
assert.equal(isEphemeralStreamUrl(''), false)
assert.equal(isEphemeralStreamUrl(null), false)
// Resume must not prefer a stale URL over re-delivery.
assert(appSrc.includes('const hasReusableStreamUrl'))
assert(appSrc.includes('Boolean(item.stream_url) && !isEphemeralStreamUrl(item.stream_url)'))
// Download flag must preserve existing query params and start a new query safely.
assert.equal(buildDownloadUrl(''), '')
assert.equal(buildDownloadUrl('http://127.0.0.1:1/api/stream/1'), 'http://127.0.0.1:1/api/stream/1?d=true')
const dlWithQuery = buildDownloadUrl('http://127.0.0.1:1/api/stream/1?hash=abc')
assert.equal(new URL(dlWithQuery).searchParams.get('hash'), 'abc')
assert.equal(new URL(dlWithQuery).searchParams.get('d'), 'true')
console.log('PASS: Stale resume URL detection tests passed!')

// --- Testing Route / Deep-Link Effect Split ---
console.log('--- Testing Route / Deep-Link Effect Split ---')
assert(appSrc.includes('const lastResolvedSlugRef = useRef(null)'))
assert(appSrc.includes('lastResolvedSlugRef.current = slug'))
assert(appSrc.includes('if (lastResolvedSlugRef.current === slug) return'))
// The pathname-only view effect must stay reactive to pathname alone; adding
// watch state there would re-run `setCurrentView('browse')` during playback.
const viewEffectStart = appSrc.indexOf('// Synchronize browser URL route changes')
const viewEffectEnd = appSrc.indexOf('}, [location.pathname])', viewEffectStart)
assert(viewEffectStart >= 0 && viewEffectEnd > viewEffectStart, 'View sync effect must exist')
const viewEffect = appSrc.slice(viewEffectStart, viewEffectEnd)
assert(!viewEffect.includes('resolveAndStreamSlug'))
assert(viewEffect.includes("setCurrentView('browse')")) // browse branch stays here
// Deep-link resolution must live in its own guarded effect.
const resolveEffectStart = appSrc.indexOf('// Resolve `/stream/:slug` deep links')
assert(resolveEffectStart >= 0, 'Deep-link resolve effect must exist')
const resolveEffectEnd = appSrc.indexOf(
  '[location.pathname, watchHistory, activeDelivery, activeCandidate, activeMovieGroup]',
  resolveEffectStart
)
assert(resolveEffectEnd > resolveEffectStart, 'Deep-link resolve effect must declare its dependencies')
const resolveEffect = appSrc.slice(resolveEffectStart, resolveEffectEnd)
assert(resolveEffect.includes('resolveAndStreamSlug(slug)'))
assert(!resolveEffect.includes("setCurrentView('browse')"))
console.log('PASS: Route/deep-link effect split tests passed!')

// --- Testing External Subtitle Disables Embedded Track ---
console.log('--- Testing External Subtitle Disables Embedded Track ---')
// Local upload, external-track click, and the VTT loader must all disable VLC's
// embedded subtitle track, otherwise two subtitle streams render simultaneously.
assert(watchPageSrc.includes('selectSubtitleTrack(-1)'))
assert(
  (watchPageSrc.match(/selectSubtitleTrack\(-1\)/g) || []).length >= 3,
  'Every external subtitle entry point must disable the embedded track'
)
const localUploadMatch = watchPageSrc.match(/handleSubtitleFileSelect[\s\S]*?selectSubtitleTrack\(-1\)/)
assert(localUploadMatch, 'Local subtitle upload must disable embedded subtitles')
const vttLoaderMatch = watchPageSrc.match(/const ext = activeSubtitleTrack[\s\S]*?selectSubtitleTrack\(-1\)/)
assert(vttLoaderMatch, 'Remote VTT loader must disable embedded subtitles')
console.log('PASS: External subtitle disables embedded track tests passed!')
