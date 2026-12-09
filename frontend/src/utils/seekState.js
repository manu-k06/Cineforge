export const SEEK_PENDING_TIMEOUT_MS = 8000
export const SEEK_CONFIRM_TOLERANCE_MS = 2500

/**
 * Computes a clamped target position in seconds for a relative skip,
 * or returns null if duration is missing/zero/invalid.
 */
export function computeSkipTargetSeconds({ currentSeconds, durationSeconds, offsetSeconds }) {
  if (!Number.isFinite(durationSeconds) || durationSeconds <= 0) {
    return null
  }
  if (!Number.isFinite(offsetSeconds)) {
    return null
  }
  const base = Number.isFinite(currentSeconds) ? Math.max(0, currentSeconds) : 0
  return Math.max(0, Math.min(durationSeconds, base + offsetSeconds))
}

/**
 * Evaluates a `vlc://state` update against any active pending seek target.
 * Filters stale pre-seek positions while clearing pending state on confirmation
 * or terminal/stop/idle states.
 */
export function resolveVlcTimeUpdate({
  activeTargetMs,
  reportedTimeMs,
  state,
  toleranceMs = SEEK_CONFIRM_TOLERANCE_MS,
}) {
  if (state === 'error' || state === 'ended' || state === 'idle') {
    return {
      clearPendingSeek: true,
      acceptReportedTime: typeof reportedTimeMs === 'number' && Number.isFinite(reportedTimeMs),
    }
  }

  if (typeof activeTargetMs !== 'number' || !Number.isFinite(activeTargetMs)) {
    return {
      clearPendingSeek: false,
      acceptReportedTime: typeof reportedTimeMs === 'number' && Number.isFinite(reportedTimeMs),
    }
  }

  if (typeof reportedTimeMs !== 'number' || !Number.isFinite(reportedTimeMs)) {
    return {
      clearPendingSeek: false,
      acceptReportedTime: false,
    }
  }

  if (Math.abs(reportedTimeMs - activeTargetMs) <= toleranceMs) {
    return {
      clearPendingSeek: true,
      acceptReportedTime: true,
    }
  }

  return {
    clearPendingSeek: false,
    acceptReportedTime: false,
  }
}

/**
 * Returns true if global player keyboard shortcuts should be ignored for `target`
 * (text inputs, textareas, selects, contenteditable elements, and range sliders).
 */
export function isShortcutBlockedTarget(target) {
  if (!target || typeof target !== 'object') return false
  const tag = typeof target.tagName === 'string' ? target.tagName.toUpperCase() : ''
  if (tag === 'TEXTAREA' || tag === 'SELECT') return true
  if (tag === 'INPUT') {
    const rawType =
      typeof target.getAttribute === 'function'
        ? target.getAttribute('type')
        : target.type
    const type = (rawType || 'text').toLowerCase()
    return !['button', 'submit', 'reset', 'checkbox', 'radio'].includes(type)
  }
  if (target.isContentEditable) return true
  if (typeof target.closest === 'function' && target.closest('[contenteditable="true"]')) {
    return true
  }
  return false
}
