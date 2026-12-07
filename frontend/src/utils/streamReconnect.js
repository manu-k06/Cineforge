/**
 * Pure state-transition helpers for resetting WatchPage cleanly back to Home/Browse
 * when Telegram disconnects, switches accounts, or reconnects during playback.
 */

export const TELEGRAM_RECONNECTED_NOTICE =
  'Telegram was reconnected. Please choose a title to continue.'

/**
 * Extracts a normalized Telegram session identity (`{ connected, accountKey }`)
 * from any Telegram auth status payload.
 */
export function extractTelegramSessionSnapshot(status) {
  const connected = Boolean(status?.connected)
  const accountKey = connected
    ? String(status?.active_account_id || status?.user?.id || 'connected')
    : null
  return { connected, accountKey }
}

/**
 * Detects whether Telegram disconnected or switched to a different account
 * relative to the previously observed snapshot.
 */
export function didTelegramSessionInvalidate(prevSnapshot, nextSnapshot) {
  if (!prevSnapshot?.connected) return false
  if (!nextSnapshot?.connected) return true
  return Boolean(
    prevSnapshot.accountKey &&
      nextSnapshot.accountKey &&
      prevSnapshot.accountKey !== nextSnapshot.accountKey
  )
}

/**
 * Detects whether Telegram transitioned from disconnected -> connected.
 */
export function didTelegramSessionReconnect(prevSnapshot, nextSnapshot) {
  return Boolean(!prevSnapshot?.connected && nextSnapshot?.connected)
}

/**
 * Guards async delivery completion against stale playback generations.
 */
export function isCurrentPlaybackGeneration(requestSeq, activeSeq) {
  return requestSeq === activeSeq
}

/**
 * Returns the clean Home/Browse reset state with zero preserved stream URLs,
 * tokens, candidates, or playback positions.
 */
export function createCleanWatchResetState() {
  return {
    activeDelivery: null,
    activeCandidate: null,
    activeMovieGroup: null,
    selectedGroup: null,
    candidateInDelivery: null,
    deliveryError: null,
    isPreparingStream: false,
    initialProgressSeconds: 0,
    detailsTitle: null,
    detailsMetadata: null,
    detailsFiles: [],
    tvStepState: null,
    currentView: 'browse',
  }
}
