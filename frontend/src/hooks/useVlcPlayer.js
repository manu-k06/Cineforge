import { useState, useRef, useEffect, useCallback } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import {
  SEEK_PENDING_TIMEOUT_MS,
  computeSkipTargetSeconds,
  resolveVlcTimeUpdate,
  isShortcutBlockedTarget,
} from '../utils/seekState'
import {
  PLAYBACK_INTENT_TIMEOUT_MS,
  resolveVlcPlayingState,
} from '../utils/playbackState'

/**
 * Manages embedded LibVLC playback, native viewport bounds synchronization,
 * race-safe Tauri event subscriptions, and single-owner window fullscreen state.
 */
export function useVlcPlayer({
  streamUrl,
  initialProgressSeconds = 0,
  candidate,
  group,
  onReconnectStream,
  onVideoEnded,
  videoViewportRef,
  isSubtitleMenuOpen,
}) {
  const [isPlaying, setIsPlaying] = useState(false)
  const [isBuffering, setIsBuffering] = useState(true)
  const [currentTime, setCurrentTime] = useState(0)
  const [duration, setDuration] = useState(0)
  const [volume, setVolume] = useState(1)
  const [isMuted, setIsMuted] = useState(false)
  const [isFullscreen, setIsFullscreen] = useState(false)
  const [controlsVisible, setControlsVisible] = useState(true)
  const [hasPlaybackError, setHasPlaybackError] = useState(false)
  const [vlcErrorMessage, setVlcErrorMessage] = useState('')
  const [isReconnecting, setIsReconnecting] = useState(false)

  const [vlcAudioTracks, setVlcAudioTracks] = useState([])
  const [vlcSubtitleTracks, setVlcSubtitleTracks] = useState([])
  const [selectedAudioTrackId, setSelectedAudioTrackId] = useState(null)
  const [selectedVlcSubId, setSelectedVlcSubId] = useState(-1)
  const [displayMode, setDisplayMode] = useState('fit') // 'fit' | 'fill' | 'stretch'

  const currentTimeRef = useRef(0)
  const durationRef = useRef(0)
  const endedTriggeredRef = useRef(false)
  const hasAutoReconnectedRef = useRef(false)
  const hideTimeoutRef = useRef(null)
  const isFullscreenRef = useRef(false)
  const seekTimerRef = useRef(null)
  const pendingSeekMsRef = useRef(null)
  const activeSeekTargetMsRef = useRef(null)
  const activeSeekTimeoutRef = useRef(null)
  const seekSeqRef = useRef(0)
  const isPlayingRef = useRef(false)
  const activePauseIntentRef = useRef(null)
  const activePauseIntentTimeoutRef = useRef(null)
  const pauseSeqRef = useRef(0)
  const togglePlayRef = useRef(null)

  const clearPauseIntent = useCallback(() => {
    activePauseIntentRef.current = null
    if (activePauseIntentTimeoutRef.current) {
      clearTimeout(activePauseIntentTimeoutRef.current)
      activePauseIntentTimeoutRef.current = null
    }
  }, [])

  const markPauseIntent = useCallback((paused) => {
    activePauseIntentRef.current = paused
    if (activePauseIntentTimeoutRef.current) {
      clearTimeout(activePauseIntentTimeoutRef.current)
    }
    activePauseIntentTimeoutRef.current = setTimeout(() => {
      activePauseIntentTimeoutRef.current = null
      activePauseIntentRef.current = null
    }, PLAYBACK_INTENT_TIMEOUT_MS)
  }, [])

  const clearPendingSeek = useCallback(() => {
    activeSeekTargetMsRef.current = null
    if (activeSeekTimeoutRef.current) {
      clearTimeout(activeSeekTimeoutRef.current)
      activeSeekTimeoutRef.current = null
    }
  }, [])

  const clearAllSeekState = useCallback(() => {
    if (seekTimerRef.current) {
      clearTimeout(seekTimerRef.current)
      seekTimerRef.current = null
    }
    pendingSeekMsRef.current = null
    clearPendingSeek()
    clearPauseIntent()
  }, [clearPendingSeek, clearPauseIntent])

  const markPendingSeek = useCallback((targetMs) => {
    activeSeekTargetMsRef.current = targetMs
    if (activeSeekTimeoutRef.current) {
      clearTimeout(activeSeekTimeoutRef.current)
    }
    activeSeekTimeoutRef.current = setTimeout(() => {
      activeSeekTimeoutRef.current = null
      activeSeekTargetMsRef.current = null
    }, SEEK_PENDING_TIMEOUT_MS)
  }, [])

  useEffect(() => {
    currentTimeRef.current = currentTime
  }, [currentTime])

  useEffect(() => {
    durationRef.current = duration
  }, [duration])

  useEffect(() => {
    isFullscreenRef.current = isFullscreen
  }, [isFullscreen])

  // Auto-hide controls after 3.5s of inactivity while playing
  const scheduleHideControls = useCallback(() => {
    if (hideTimeoutRef.current) clearTimeout(hideTimeoutRef.current)
    if (isPlaying) {
      hideTimeoutRef.current = setTimeout(() => {
        setControlsVisible(false)
      }, 3500)
    }
  }, [isPlaying])

  const handleMouseMove = useCallback(() => {
    setControlsVisible(true)
    scheduleHideControls()
  }, [scheduleHideControls])

  useEffect(() => {
    if (isPlaying) {
      scheduleHideControls()
    } else {
      if (hideTimeoutRef.current) clearTimeout(hideTimeoutRef.current)
      setControlsVisible(true)
    }
    return () => {
      if (hideTimeoutRef.current) clearTimeout(hideTimeoutRef.current)
    }
  }, [isPlaying, scheduleHideControls])

  // Single authoritative fullscreen owner: Tauri main window
  const setFullscreenState = useCallback(async (nextFs) => {
    setControlsVisible(true)
    if (!isTauri()) {
      setIsFullscreen(Boolean(nextFs))
      return
    }
    try {
      const actualFs = await invoke('vlc_set_fullscreen', { fullscreen: Boolean(nextFs) })
      setIsFullscreen(Boolean(actualFs))
    } catch (err) {
      console.warn('Failed to update window fullscreen state:', err)
      try {
        const currentFs = await invoke('vlc_get_fullscreen')
        setIsFullscreen(Boolean(currentFs))
      } catch {
        // Keep existing state if query also fails
      }
      setVlcErrorMessage(
        typeof err === 'string' ? err : err?.message || 'Could not change fullscreen state.'
      )
    }
  }, [])

  const toggleFullscreen = useCallback(() => {
    setFullscreenState(!isFullscreenRef.current)
  }, [setFullscreenState])

  // Sync React fullscreen state with OS window on mount & resize (e.g. OS un-fullscreen)
  useEffect(() => {
    if (!isTauri()) return
    const syncOsFullscreen = () => {
      invoke('vlc_get_fullscreen')
        .then((actual) => {
          setIsFullscreen(Boolean(actual))
        })
        .catch(() => {})
    }
    syncOsFullscreen()
    window.addEventListener('resize', syncOsFullscreen)
    return () => {
      window.removeEventListener('resize', syncOsFullscreen)
    }
  }, [])

  // Exit OS fullscreen when leaving WatchPage only if actually in fullscreen
  useEffect(() => {
    return () => {
      if (isFullscreenRef.current && isTauri()) {
        invoke('vlc_set_fullscreen', { fullscreen: false }).catch((err) => {
          console.warn('Failed to exit fullscreen on player unmount:', err)
        })
      }
    }
  }, [])

  const handleMouseMoveRef = useRef(handleMouseMove)
  useEffect(() => {
    handleMouseMoveRef.current = handleMouseMove
  }, [handleMouseMove])

  const latestEventDepsRef = useRef({
    candidate,
    group,
    initialProgressSeconds,
    onReconnectStream,
    onVideoEnded,
  })
  useEffect(() => {
    latestEventDepsRef.current = {
      candidate,
      group,
      initialProgressSeconds,
      onReconnectStream,
      onVideoEnded,
    }
  }, [candidate, group, initialProgressSeconds, onReconnectStream, onVideoEnded])

  // Race-safe Tauri event listener subscription
  useEffect(() => {
    if (!isTauri()) return
    let disposed = false
    const unlisteners = []

    const register = async (eventName, handler) => {
      const unlisten = await listen(eventName, handler)
      if (disposed) {
        unlisten()
      } else {
        unlisteners.push(unlisten)
      }
    }

    const setup = async () => {
      await register('vlc://state', async (event) => {
        const p = event.payload || {}
        const st = p.state || 'idle'
        const playDecision = resolveVlcPlayingState({
          activeDesiredPaused: activePauseIntentRef.current,
          reportedState: st,
        })
        if (playDecision.clearIntent) {
          clearPauseIntent()
        }
        if (playDecision.acceptReportedPlaying) {
          isPlayingRef.current = playDecision.isPlaying
          setIsPlaying(playDecision.isPlaying)
        }
        setIsBuffering(st === 'opening' || st === 'buffering')
        const timeDecision = resolveVlcTimeUpdate({
          activeTargetMs: activeSeekTargetMsRef.current,
          reportedTimeMs: p.timeMs,
          state: st,
        })
        if (timeDecision.clearPendingSeek) {
          clearPendingSeek()
        }
        if (timeDecision.acceptReportedTime) {
          const nextSec = p.timeMs / 1000
          currentTimeRef.current = nextSec
          setCurrentTime(nextSec)
        }
        if (typeof p.durationMs === 'number' && p.durationMs > 0) {
          durationRef.current = p.durationMs / 1000
          setDuration(p.durationMs / 1000)
        }
        if (typeof p.volume === 'number' && p.volume >= 0) setVolume(p.volume / 100)
        if (typeof p.muted === 'boolean') setIsMuted(p.muted)

        if (st === 'ended' && !endedTriggeredRef.current) {
          endedTriggeredRef.current = true
          clearAllSeekState()
          latestEventDepsRef.current.onVideoEnded?.(durationRef.current)
        } else if (st === 'error') {
          clearAllSeekState()
          const {
            onReconnectStream: reconnectFn,
            candidate: curCand,
            group: curGrp,
            initialProgressSeconds: initSecs,
          } = latestEventDepsRef.current
          if (reconnectFn && !hasAutoReconnectedRef.current) {
            hasAutoReconnectedRef.current = true
            setIsReconnecting(true)
            try {
              await reconnectFn(curCand, curGrp, currentTimeRef.current || initSecs)
              return
            } catch (recErr) {
              console.warn('Auto-reconnect after LibVLC error failed:', recErr)
            } finally {
              setIsReconnecting(false)
            }
          }
          setVlcErrorMessage(p.error || 'Embedded LibVLC could not play this stream.')
          setHasPlaybackError(true)
        }
      })

      await register('vlc://tracks', (event) => {
        const p = event.payload || {}
        setVlcAudioTracks(Array.isArray(p.audioTracks) ? p.audioTracks : [])
        setVlcSubtitleTracks(Array.isArray(p.subtitleTracks) ? p.subtitleTracks : [])
        if (typeof p.currentAudioTrack === 'number') setSelectedAudioTrackId(p.currentAudioTrack)
        if (typeof p.currentSubtitleTrack === 'number') setSelectedVlcSubId(p.currentSubtitleTrack)
      })

      await register('vlc://surface-click', () => {
        togglePlayRef.current?.()
      })

      await register('vlc://surface-dblclick', () => {
        setFullscreenState(!isFullscreenRef.current)
      })

      await register('vlc://surface-mousemove', () => {
        handleMouseMoveRef.current?.()
      })
    }

    setup()
    return () => {
      disposed = true
      while (unlisteners.length > 0) {
        const u = unlisteners.pop()
        if (u) u()
      }
    }
  }, [setFullscreenState])

  // Load stream into embedded LibVLC and stop cleanly on real unmount (idempotent under StrictMode)
  const activeLoadedStreamRef = useRef(null)
  const pendingStopTimerRef = useRef(null)

  useEffect(() => {
    if (!isTauri()) return
    if (!streamUrl) {
      clearAllSeekState()
      if (pendingStopTimerRef.current) {
        clearTimeout(pendingStopTimerRef.current)
        pendingStopTimerRef.current = null
      }
      if (activeLoadedStreamRef.current) {
        activeLoadedStreamRef.current = null
        invoke('vlc_stop').catch(() => {})
      }
      return
    }
    const startMs =
      initialProgressSeconds && initialProgressSeconds > 0
        ? Math.round(initialProgressSeconds * 1000)
        : null
    const streamKey = `${streamUrl}|${startMs ?? ''}`

    if (pendingStopTimerRef.current) {
      clearTimeout(pendingStopTimerRef.current)
      pendingStopTimerRef.current = null
    }

    if (activeLoadedStreamRef.current !== streamKey) {
      clearAllSeekState()
      endedTriggeredRef.current = false
      hasAutoReconnectedRef.current = false
      setHasPlaybackError(false)
      setVlcErrorMessage('')
      activeLoadedStreamRef.current = streamKey
      invoke('vlc_load', { url: streamUrl, startTimeMs: startMs }).catch((err) => {
        activeLoadedStreamRef.current = null
        setVlcErrorMessage(typeof err === 'string' ? err : err?.message || 'Failed to load stream in LibVLC.')
        setHasPlaybackError(true)
      })
    }

    return () => {
      clearAllSeekState()
      pendingStopTimerRef.current = setTimeout(() => {
        pendingStopTimerRef.current = null
        activeLoadedStreamRef.current = null
        invoke('vlc_stop').catch(() => {})
      }, 60)
    }
  }, [streamUrl, initialProgressSeconds, clearAllSeekState])

  // Keep native Win32 LibVLC child HWND aligned with videoViewportRef (deduplicated)
  const lastVlcBoundsRef = useRef(null)
  const syncVlcBounds = useCallback(() => {
    if (!isTauri() || !videoViewportRef.current) return
    const rect = videoViewportRef.current.getBoundingClientRect()
    const dpr = window.devicePixelRatio || 1
    const width = Math.max(1, Math.round(rect.width * dpr))
    const height = Math.max(1, Math.round(rect.height * dpr))
    const clipTop = Math.max(0, Math.min(height, Math.round((0 - rect.top) * dpr)))
    const clipBottom = Math.max(
      clipTop,
      Math.min(height, Math.round((window.innerHeight - rect.top) * dpr))
    )
    const isInViewport = rect.bottom > 0 && rect.top < window.innerHeight && clipBottom > clipTop
    const shouldShow =
      !hasPlaybackError &&
      !isReconnecting &&
      Boolean(streamUrl) &&
      rect.width > 2 &&
      rect.height > 2 &&
      isInViewport
    const next = {
      x: Math.round(rect.left * dpr),
      y: Math.round(rect.top * dpr),
      width,
      height,
      visible: shouldShow,
      clipTop,
      clipBottom,
    }
    const prev = lastVlcBoundsRef.current
    if (
      prev &&
      prev.x === next.x &&
      prev.y === next.y &&
      prev.width === next.width &&
      prev.height === next.height &&
      prev.visible === next.visible &&
      prev.clipTop === next.clipTop &&
      prev.clipBottom === next.clipBottom
    ) {
      return
    }
    lastVlcBoundsRef.current = next
    invoke('vlc_set_bounds', next).catch(() => {})
    if (displayMode !== 'fit') {
      invoke('vlc_set_display_mode', {
        mode: displayMode,
        viewportWidth: next.width,
        viewportHeight: next.height,
      }).catch(() => {})
    }
  }, [hasPlaybackError, isReconnecting, streamUrl, videoViewportRef, displayMode])

  useEffect(() => {
    if (!isTauri() || !videoViewportRef.current) return
    const rect = videoViewportRef.current.getBoundingClientRect()
    const dpr = window.devicePixelRatio || 1
    invoke('vlc_set_display_mode', {
      mode: displayMode,
      viewportWidth: Math.max(1, Math.round(rect.width * dpr)),
      viewportHeight: Math.max(1, Math.round(rect.height * dpr)),
    }).catch(() => {})
  }, [displayMode, streamUrl, videoViewportRef])

  useEffect(() => {
    syncVlcBounds()
    const raf = requestAnimationFrame(syncVlcBounds)
    let scrollRaf = 0
    const handleScroll = () => {
      syncVlcBounds()
      if (scrollRaf) cancelAnimationFrame(scrollRaf)
      scrollRaf = requestAnimationFrame(syncVlcBounds)
    }
    const el = videoViewportRef.current
    const ro = el && typeof ResizeObserver !== 'undefined' ? new ResizeObserver(syncVlcBounds) : null
    if (ro && el) ro.observe(el)
    window.addEventListener('resize', syncVlcBounds)
    window.addEventListener('scroll', handleScroll, true)
    return () => {
      cancelAnimationFrame(raf)
      if (scrollRaf) cancelAnimationFrame(scrollRaf)
      if (ro) ro.disconnect()
      window.removeEventListener('resize', syncVlcBounds)
      window.removeEventListener('scroll', handleScroll, true)
    }
  }, [syncVlcBounds, isFullscreen, isSubtitleMenuOpen, videoViewportRef])

  // Transport controls: update UI immediately and send explicit pause/play intent
  const togglePlay = useCallback(() => {
    if (!isTauri()) return
    const prevPlaying = isPlayingRef.current
    const nextPaused = prevPlaying
    const nextPlaying = !nextPaused
    const mySeq = ++pauseSeqRef.current

    isPlayingRef.current = nextPlaying
    setIsPlaying(nextPlaying)
    setControlsVisible(true)
    markPauseIntent(nextPaused)

    invoke('vlc_set_paused', { paused: nextPaused }).catch((err) => {
      if (pauseSeqRef.current === mySeq) {
        clearPauseIntent()
        isPlayingRef.current = prevPlaying
        setIsPlaying(prevPlaying)
      }
      console.warn('Failed to toggle playback:', err)
    })
  }, [markPauseIntent, clearPauseIntent])

  useEffect(() => {
    togglePlayRef.current = togglePlay
  }, [togglePlay])

  const handleSeek = useCallback(
    (e) => {
      const time = parseFloat(e.target.value)
      if (!Number.isFinite(time) || !Number.isFinite(durationRef.current) || durationRef.current <= 0) {
        return
      }
      const clamped = Math.max(0, Math.min(durationRef.current, time))
      const targetMs = Math.round(clamped * 1000)
      currentTimeRef.current = clamped
      setCurrentTime(clamped)
      setControlsVisible(true)
      markPendingSeek(targetMs)
      if (isTauri()) {
        pendingSeekMsRef.current = targetMs
        if (!seekTimerRef.current) {
          seekTimerRef.current = setTimeout(() => {
            seekTimerRef.current = null
            const flushMs = pendingSeekMsRef.current
            if (typeof flushMs === 'number') {
              pendingSeekMsRef.current = null
              const mySeq = ++seekSeqRef.current
              markPendingSeek(flushMs)
              invoke('vlc_seek', { timeMs: flushMs }).catch(() => {
                if (seekSeqRef.current === mySeq) {
                  clearPendingSeek()
                }
              })
            }
          }, 90)
        }
      }
    },
    [markPendingSeek, clearPendingSeek]
  )

  const skipTime = useCallback(
    (seconds) => {
      const baseSeconds =
        activeSeekTargetMsRef.current != null
          ? activeSeekTargetMsRef.current / 1000
          : currentTimeRef.current
      const target = computeSkipTargetSeconds({
        currentSeconds: baseSeconds,
        durationSeconds: durationRef.current,
        offsetSeconds: seconds,
      })
      if (target === null) {
        return
      }
      if (seekTimerRef.current) {
        clearTimeout(seekTimerRef.current)
        seekTimerRef.current = null
        pendingSeekMsRef.current = null
      }
      const targetMs = Math.round(target * 1000)
      const mySeq = ++seekSeqRef.current
      currentTimeRef.current = target
      setCurrentTime(target)
      setControlsVisible(true)
      markPendingSeek(targetMs)
      if (isTauri()) {
        invoke('vlc_seek', { timeMs: targetMs }).catch(() => {
          if (seekSeqRef.current === mySeq) {
            clearPendingSeek()
          }
        })
      }
    },
    [markPendingSeek, clearPendingSeek]
  )

  // Watch screen keyboard shortcuts; cleaned up on unmount
  useEffect(() => {
    const handleKeyDown = (e) => {
      if (e.defaultPrevented || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return
      if (isShortcutBlockedTarget(e.target)) return

      if (e.code === 'Space' || e.key === ' ') {
        e.preventDefault()
        togglePlay()
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault()
        skipTime(-10)
      } else if (e.key === 'ArrowRight') {
        e.preventDefault()
        skipTime(10)
      } else if (e.key === 'Escape' && isFullscreenRef.current) {
        e.preventDefault()
        setFullscreenState(false)
      }
    }

    window.addEventListener('keydown', handleKeyDown)
    return () => {
      window.removeEventListener('keydown', handleKeyDown)
    }
  }, [togglePlay, skipTime, setFullscreenState])

  const handleVolumeChange = useCallback((e) => {
    const val = parseFloat(e.target.value)
    setVolume(val)
    const muted = val === 0
    setIsMuted(muted)
    if (isTauri()) {
      invoke('vlc_set_volume', { volume: Math.round(val * 100) }).catch(() => {})
      invoke('vlc_set_mute', { muted }).catch(() => {})
    }
  }, [])

  const toggleMute = useCallback(() => {
    const nextMuted = !isMuted
    setIsMuted(nextMuted)
    if (isTauri()) {
      invoke('vlc_set_mute', { muted: nextMuted }).catch(() => {})
      if (!nextMuted && volume === 0) {
        setVolume(0.5)
        invoke('vlc_set_volume', { volume: 50 }).catch(() => {})
      }
    }
  }, [isMuted, volume])

  const selectAudioTrack = useCallback((trackId) => {
    setSelectedAudioTrackId(trackId)
    if (isTauri()) {
      invoke('vlc_set_audio_track', { trackId }).catch(() => {})
    }
  }, [])

  const selectSubtitleTrack = useCallback((trackId) => {
    setSelectedVlcSubId(trackId)
    if (isTauri()) {
      invoke('vlc_set_subtitle_track', { trackId }).catch(() => {})
    }
  }, [])

  const loadExternalSubtitle = useCallback((content, extension) => {
    if (isTauri()) {
      return invoke('vlc_load_subtitle_content', { content, extension })
    }
    return Promise.resolve()
  }, [])

  const setSubtitleDelayMs = useCallback((delayMs) => {
    if (isTauri()) {
      invoke('vlc_set_subtitle_delay', { delayMs }).catch(() => {})
    }
  }, [])

  return {
    isPlaying,
    isBuffering,
    currentTime,
    duration,
    currentTimeRef,
    durationRef,
    volume,
    isMuted,
    isFullscreen,
    controlsVisible,
    hasPlaybackError,
    vlcErrorMessage,
    isReconnecting,
    vlcAudioTracks,
    vlcSubtitleTracks,
    selectedAudioTrackId,
    selectedVlcSubId,
    setSelectedVlcSubId,
    displayMode,
    setDisplayMode,
    handleMouseMove,
    togglePlay,
    toggleFullscreen,
    handleSeek,
    skipTime,
    handleVolumeChange,
    toggleMute,
    selectAudioTrack,
    selectSubtitleTrack,
    loadExternalSubtitle,
    setSubtitleDelayMs,
  }
}
