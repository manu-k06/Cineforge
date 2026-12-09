export const PLAYBACK_INTENT_TIMEOUT_MS = 2000

/**
 * Reconciles a `vlc://state` update against any pending explicit pause/play intent.
 * Prevents stale `vlc://state` polls from reverting immediate optimistic UI updates.
 */
export function resolveVlcPlayingState({ activeDesiredPaused, reportedState }) {
  const reportedPlaying = reportedState === 'playing'

  if (
    reportedState === 'error' ||
    reportedState === 'ended' ||
    reportedState === 'idle' ||
    reportedState === 'stopped'
  ) {
    return {
      clearIntent: true,
      acceptReportedPlaying: true,
      isPlaying: false,
    }
  }

  if (activeDesiredPaused === null || activeDesiredPaused === undefined) {
    return {
      clearIntent: false,
      acceptReportedPlaying: true,
      isPlaying: reportedPlaying,
    }
  }

  if (activeDesiredPaused === true) {
    if (reportedState === 'paused') {
      return {
        clearIntent: true,
        acceptReportedPlaying: true,
        isPlaying: false,
      }
    }
    return {
      clearIntent: false,
      acceptReportedPlaying: false,
      isPlaying: false,
    }
  }

  // activeDesiredPaused === false (play requested)
  if (reportedState === 'playing') {
    return {
      clearIntent: true,
      acceptReportedPlaying: true,
      isPlaying: true,
    }
  }

  return {
    clearIntent: false,
    acceptReportedPlaying: false,
    isPlaying: true,
  }
}
