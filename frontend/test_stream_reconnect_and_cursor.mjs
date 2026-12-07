import assert from 'node:assert/strict'
import {
  TELEGRAM_RECONNECTED_NOTICE,
  createCleanWatchResetState,
  didTelegramSessionInvalidate,
  didTelegramSessionReconnect,
  extractTelegramSessionSnapshot,
  isCurrentPlaybackGeneration,
} from './src/utils/streamReconnect.js'
import { shouldHideWatchCursor } from './src/utils/cinemaCursor.js'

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

console.log('PASS: Fix 2 cinema cursor visibility tests passed!')
