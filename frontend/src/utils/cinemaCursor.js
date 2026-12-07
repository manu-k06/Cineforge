/**
 * Determines whether the WatchPage mouse cursor should be hidden (`watch-cursor-hidden`).
 * Cursor is hidden ONLY during active, unobstructed playback after controls fade out.
 */
export function shouldHideWatchCursor({
  isPlaying,
  controlsVisible,
  hasOpenModalOrMenu,
  isBuffering,
  isLoading,
  hasPlaybackError,
  isReconnecting,
  hasFocusedControl,
  isHoveringControls,
}) {
  return Boolean(
    isPlaying &&
      !controlsVisible &&
      !hasOpenModalOrMenu &&
      !isBuffering &&
      !isLoading &&
      !hasPlaybackError &&
      !isReconnecting &&
      !hasFocusedControl &&
      !isHoveringControls
  )
}
