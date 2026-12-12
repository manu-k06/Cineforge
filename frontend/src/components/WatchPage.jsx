import React, { useState, useRef, useEffect, useCallback } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { useVlcPlayer } from '../hooks/useVlcPlayer'
import playerStyles from '../stremio-ui/Player/Player.module.css'
import {
  ArrowLeft,
  Play,
  Pause,
  RotateCcw,
  RotateCw,
  Volume2,
  Volume1,
  VolumeX,
  Maximize,
  Minimize,
  Download,
  Check,
  AlertCircle,
  Captions,
  CaptionsOff,
  RefreshCw,
  Loader2,
  AudioLines,
  Scaling,
  MoreHorizontal,
  Upload,
} from 'lucide-react'
import { formatBytes, parseMovieMetadata } from '../utils/helpers'
import { shouldHideWatchCursor } from '../utils/cinemaCursor'
import { buildDownloadUrl } from '../utils/streamUrl'
import { getTitleDetailsMetadata, getSubtitleTracks, getTrendingMovies } from '../services/api'
import { useWatchHistory } from '../context/WatchHistoryContext'

function validateLocalSubtitle(fileName, content) {
  const lower = String(fileName || '').toLowerCase()
  const ext = lower.endsWith('.vtt') ? 'vtt' : lower.endsWith('.srt') ? 'srt' : null
  if (!ext) {
    return { valid: false, error: 'Unsupported file type. Please choose a .srt or .vtt file.' }
  }
  const text = String(content || '').replace(/^\uFEFF/, '').trim()
  if (!text) {
    return { valid: false, error: 'The selected subtitle file is empty.' }
  }
  const hasValidCue =
    ext === 'vtt'
      ? /^WEBVTT\b/i.test(text) ||
        /\d{1,2}:\d{2}(?::\d{2})?\.\d{3}\s*-->\s*\d{1,2}:\d{2}(?::\d{2})?\.\d{3}/.test(text)
      : /\d{1,2}:\d{2}:\d{2}[,.]\d{3}\s*-->\s*\d{1,2}:\d{2}:\d{2}[,.]\d{3}/.test(text)
  if (!hasValidCue) {
    return {
      valid: false,
      error: `Invalid ${ext.toUpperCase()} subtitle file. No valid subtitle cues were found.`,
    }
  }
  return { valid: true, ext, text }
}


export default function WatchPage({
  delivery,
  candidate,
  group,
  initialMetadata = null,
  isPreparingStream = false,
  initialProgressSeconds = 0,
  onBack,
  onSwitchVersion,
  onReconnectStream,
}) {
  const { updateProgress, isInWatchlist, toggleWatchlist } = useWatchHistory()

  const videoViewportRef = useRef(null)
  const playerContainerRef = useRef(null)
  const lastSyncTimeRef = useRef(0)
  const castCarouselRef = useRef(null)
  const progressSnapshotRef = useRef(null)

  const scrollCast = (direction) => {
    if (castCarouselRef.current) {
      const scrollAmount = direction === 'left' ? -350 : 350
      castCarouselRef.current.scrollBy({ left: scrollAmount, behavior: 'smooth' })
    }
  }

  const title =
    initialMetadata?.title ||
    group?.metadata?.title ||
    delivery?.candidate_title ||
    candidate?.title ||
    delivery?.file_name ||
    'Movie'
  const meta = parseMovieMetadata(title, candidate?.display_text || candidate?.details || '')

  const [tmdbData, setTmdbData] = useState(() => initialMetadata || group?.metadata || null)
  const [metadataError, setMetadataError] = useState(false)
  const [logoFailed, setLogoFailed] = useState(false)
  const [hasFocusedControl, setHasFocusedControl] = useState(false)
  const [isHoveringControls, setIsHoveringControls] = useState(false)
  const [isWindowBlurred, setIsWindowBlurred] = useState(false)

  // Player Menus state ('subtitle' | 'audio' | 'ratio' | 'more' | null)
  const [subtitleTracks, setSubtitleTracks] = useState([])
  const [localSubtitles, setLocalSubtitles] = useState([])
  const [selectedTrackId, setSelectedTrackId] = useState(null)
  const [activeMenu, setActiveMenu] = useState(null)
  const [isLoadingSubtitles, setIsLoadingSubtitles] = useState(false)
  const [subtitleOffset, setSubtitleOffset] = useState(0)
  const [subtitleUploadError, setSubtitleUploadError] = useState(null)
  const popoverMenuRef = useRef(null)
  const controlsRightRef = useRef(null)
  const subtitleFileInputRef = useRef(null)

  const handleVideoEnded = useCallback(
    (dur) => {
      updateProgress({
        title: meta.cleanTitle || candidate?.title || delivery?.candidate_title,
        clean_title: meta.cleanTitle,
        year: meta.year || tmdbData?.year,
        poster_url: tmdbData?.poster_url || null,
        backdrop_url: tmdbData?.backdrop_url || null,
        stream_url: delivery?.stream_url,
        candidate_title: candidate?.title || delivery?.candidate_title,
        candidate_id: candidate?.candidate_id || delivery?.candidate_id,
        source_bot: candidate?.source_bot || delivery?.source_bot,
        start_payload: candidate?.start_payload || delivery?.start_payload,
        file_size: delivery?.file_size || null,
        quality: candidate?.quality || '1080P',
        progress_seconds: dur,
        duration_seconds: dur,
        completed: true,
      })
    },
    [meta.cleanTitle, meta.year, candidate, delivery, tmdbData, updateProgress]
  )

  const {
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
  } = useVlcPlayer({
    streamUrl: delivery?.stream_url,
    initialProgressSeconds,
    candidate,
    group,
    onReconnectStream,
    onVideoEnded: handleVideoEnded,
    videoViewportRef,
    isSubtitleMenuOpen: Boolean(activeMenu),
  })

  // Restore cursor immediately on app deactivation; recover cleanly on focus
  useEffect(() => {
    const onBlur = () => setIsWindowBlurred(true)
    const onFocus = () => setIsWindowBlurred(false)
    window.addEventListener('blur', onBlur)
    window.addEventListener('focus', onFocus)
    return () => {
      window.removeEventListener('blur', onBlur)
      window.removeEventListener('focus', onFocus)
    }
  }, [])

  // Periodic interval progress saving (every 10s during active playback)
  useEffect(() => {
    if (!isPlaying || currentTime < 15) return
    const now = Date.now()
    if (now - lastSyncTimeRef.current >= 10000) {
      lastSyncTimeRef.current = now
      const isCompleted = duration > 0 ? (currentTime / duration) >= 0.9 : false
      updateProgress({
        title: meta.cleanTitle || candidate?.title || delivery?.candidate_title,
        clean_title: meta.cleanTitle,
        year: meta.year || tmdbData?.year,
        poster_url: tmdbData?.poster_url || null,
        backdrop_url: tmdbData?.backdrop_url || null,
        stream_url: delivery?.stream_url,
        candidate_title: candidate?.title || delivery?.candidate_title,
        candidate_id: candidate?.candidate_id || delivery?.candidate_id,
        source_bot: candidate?.source_bot || delivery?.source_bot,
        start_payload: candidate?.start_payload || delivery?.start_payload,
        file_size: delivery?.file_size || null,
        quality: candidate?.quality || '1080P',
        progress_seconds: currentTime,
        duration_seconds: duration,
        completed: isCompleted,
      })
    }
  }, [currentTime, isPlaying, duration, meta.cleanTitle, candidate, delivery, tmdbData, updateProgress])

  // Keep the latest save payload available to the unmount-only effect below.
  // This effect has no dependency array on purpose: it only stores values in a ref.
  useEffect(() => {
    progressSnapshotRef.current = { meta, candidate, delivery, tmdbData, updateProgress }
  })

  // Sync on unmount if watched past 15s. Reads the latest values from a ref so the
  // cleanup runs exactly once on real unmount, not on every render/dependency change.
  useEffect(() => {
    return () => {
      const snapshot = progressSnapshotRef.current
      if (!snapshot) return
      const { meta, candidate, delivery, tmdbData, updateProgress } = snapshot
      const cur = currentTimeRef.current
      const dur = durationRef.current
      if (cur >= 15) {
        const isCompleted = dur > 0 ? (cur / dur) >= 0.9 : false
        updateProgress({
          title: meta.cleanTitle || candidate?.title || delivery?.candidate_title,
          clean_title: meta.cleanTitle,
          year: meta.year || tmdbData?.year,
          poster_url: tmdbData?.poster_url || null,
          backdrop_url: tmdbData?.backdrop_url || null,
          stream_url: delivery?.stream_url,
          candidate_title: candidate?.title || delivery?.candidate_title,
          candidate_id: candidate?.candidate_id || delivery?.candidate_id,
          source_bot: candidate?.source_bot || delivery?.source_bot,
          start_payload: candidate?.start_payload || delivery?.start_payload,
          file_size: delivery?.file_size || null,
          quality: candidate?.quality || '1080P',
          progress_seconds: cur,
          duration_seconds: dur,
          completed: isCompleted,
        })
      }
    }
  }, [])

  const loadMovieMetadata = useCallback(() => {
    setMetadataError(false)
    getTitleDetailsMetadata({
      title: meta.cleanTitle,
      year: meta.year || initialMetadata?.year || group?.metadata?.year || null,
      imdb_id: initialMetadata?.imdb_id || group?.metadata?.imdb_id || null,
      tmdb_id: initialMetadata?.tmdb_id || group?.metadata?.tmdb_id || null,
      media_type: initialMetadata?.media_type || group?.metadata?.media_type || 'movie',
    })
      .then((data) => {
        if (data && data.source !== 'fallback') {
          setTmdbData((prev) => ({
            ...(prev || {}),
            ...data,
            logo_url: data.logo_url || prev?.logo_url || initialMetadata?.logo_url || null,
            backdrop_url: data.backdrop_url || prev?.backdrop_url || initialMetadata?.backdrop_url || null,
            poster_url: data.poster_url || prev?.poster_url || initialMetadata?.poster_url || null,
          }))
          setMetadataError(false)
        } else {
          setMetadataError(true)
        }
      })
      .catch(() => {
        setMetadataError(true)
      })
  }, [meta.cleanTitle, meta.year, initialMetadata, group])

  useEffect(() => {
    loadMovieMetadata()
  }, [loadMovieMetadata])

  // Dynamic Recommendations State
  const [recommendedMovies, setRecommendedMovies] = useState([])

  useEffect(() => {
    getTrendingMovies('week', 1)
      .then((res) => {
        const results = res?.results || []
        const currentClean = (meta.cleanTitle || '').toLowerCase().trim()
        const filtered = results
          .filter((m) => m.title && m.title.toLowerCase().trim() !== currentClean && m.poster_url)
          .slice(0, 5)
          .map((m) => ({
            title: m.title,
            year: m.year || null,
            rating: m.rating ? Number(m.rating).toFixed(1) : null,
            poster: m.poster_url,
          }))
        if (filtered.length > 0) {
          setRecommendedMovies(filtered)
        }
      })
      .catch(() => {})
  }, [meta.cleanTitle])

  // Fetch available subtitle tracks
  useEffect(() => {
    if (!delivery?.stream_url && !meta.cleanTitle) return
    setIsLoadingSubtitles(true)
    getSubtitleTracks(meta.cleanTitle, meta.year, tmdbData?.imdb_id, delivery?.stream_url || '')
      .then((res) => {
        const tracks = res?.tracks || []
        setSubtitleTracks(tracks)
        const hasRealTracks = tracks.some((t) => t.type !== 'sync')
        const defaultTrack = tracks.find((t) => t.is_default && t.type !== 'sync')
        if (hasRealTracks && defaultTrack) {
          setSelectedTrackId(defaultTrack.id)
        } else {
          setSelectedTrackId(null)
        }
      })
      .catch(() => {
        setSubtitleTracks([])
      })
      .finally(() => {
        setIsLoadingSubtitles(false)
      })
  }, [delivery?.stream_url, meta.cleanTitle, meta.year, tmdbData?.imdb_id])

  // Close active player menu on outside click or Escape
  useEffect(() => {
    if (!activeMenu) return
    const handleClickOutside = (e) => {
      const inPanel = popoverMenuRef.current && popoverMenuRef.current.contains(e.target)
      const inTriggers = controlsRightRef.current && controlsRightRef.current.contains(e.target)
      if (!inPanel && !inTriggers) {
        setActiveMenu(null)
      }
    }
    const handleEscape = (e) => {
      if (e.key === 'Escape') {
        setActiveMenu(null)
      }
    }
    document.addEventListener('mousedown', handleClickOutside)
    document.addEventListener('keydown', handleEscape)
    return () => {
      document.removeEventListener('mousedown', handleClickOutside)
      document.removeEventListener('keydown', handleEscape)
    }
  }, [activeMenu])

  const handleSubtitleFileSelect = async (e) => {
    const file = e.target.files?.[0]
    e.target.value = ''
    if (!file) return
    setSubtitleUploadError(null)

    if (file.size > 5 * 1024 * 1024) {
      setSubtitleUploadError('Subtitle file is too large (max 5 MB).')
      return
    }

    try {
      const text = await file.text()
      const parsed = validateLocalSubtitle(file.name, text)
      if (!parsed.valid) {
        setSubtitleUploadError(parsed.error)
        return
      }
      const trackId = `local-${Date.now()}`
      const localTrack = {
        id: trackId,
        label: file.name,
        provider: 'local',
        ext: parsed.ext,
        content: parsed.text,
      }
      setLocalSubtitles((prev) => [localTrack, ...prev])
      setSelectedVlcSubId(-1)
      // Turn off any embedded VLC track so external and embedded subtitles
      // never render at the same time.
      selectSubtitleTrack(-1)
      setSelectedTrackId(trackId)
      await loadExternalSubtitle(parsed.text, parsed.ext)
    } catch {
      setSubtitleUploadError('Could not load the selected subtitle file.')
    }
  }

  const handleOffsetChange = (delta) => {
    const newOffset = Math.round((subtitleOffset + delta) * 10) / 10
    setSubtitleOffset(newOffset)
    setSubtitleDelayMs(Math.round(newOffset * 1000))
  }

  const handleResetOffset = () => {
    setSubtitleOffset(0)
    setSubtitleDelayMs(0)
  }

  const activeSubtitleTrack = subtitleTracks.find((t) => t.id === selectedTrackId) || null
  const [isLoadingVtt, setIsLoadingVtt] = useState(false)

  // Fetch external OpenSubtitles VTT/SRT and attach it to LibVLC
  useEffect(() => {
    if (!activeSubtitleTrack?.vtt_url) {
      return
    }

    let isMounted = true
    setIsLoadingVtt(true)

    fetch(activeSubtitleTrack.vtt_url)
      .then((res) => {
        if (!res.ok) throw new Error(`HTTP ${res.status}`)
        return res.text()
      })
      .then((vttText) => {
        if (!isMounted) return
        const ext = activeSubtitleTrack.vtt_url.toLowerCase().includes('.srt') ? 'srt' : 'vtt'
        // Disable the embedded track before attaching the external one.
        selectSubtitleTrack(-1)
        return loadExternalSubtitle(vttText, ext)
      })
      .catch((err) => {
        console.warn('Failed to load external subtitle into LibVLC:', err)
      })
      .finally(() => {
        if (isMounted) setIsLoadingVtt(false)
      })

    return () => {
      isMounted = false
    }
  }, [activeSubtitleTrack?.vtt_url, loadExternalSubtitle, selectSubtitleTrack])

  const synopsis = tmdbData?.overview || ''
  const directors = tmdbData?.directors?.length > 0 ? tmdbData.directors.join(', ') : ''
  const genres = tmdbData?.genres?.length > 0 ? tmdbData.genres : []
  const rating = tmdbData?.rating && Number(tmdbData.rating) > 0 ? Number(tmdbData.rating).toFixed(1) : null
  const backdropUrl = tmdbData?.backdrop_url || initialMetadata?.backdrop_url || initialMetadata?.poster_url || null
  const logoUrl = tmdbData?.logo_url || initialMetadata?.logo_url || group?.metadata?.logo_url || null

  useEffect(() => {
    setLogoFailed(false)
  }, [logoUrl])
  const castList =
    tmdbData?.cast?.length > 0
      ? tmdbData.cast.map((c) => ({
          name: c.name,
          role: c.character,
          img: c.profile_url || null,
        }))
      : []

  const effectiveDownloadUrl =
    delivery?.download_url || buildDownloadUrl(delivery?.stream_url)

  const formatTime = (secs) => {
    if (isNaN(secs) || secs < 0) return '00:00'
    const h = Math.floor(secs / 3600)
    const m = Math.floor((secs % 3600) / 60)
    const s = Math.floor(secs % 60)
    if (h > 0) {
      return `${h}:${m < 10 ? '0' : ''}${m}:${s < 10 ? '0' : ''}${s}`
    }
    return `${m < 10 ? '0' : ''}${m}:${s < 10 ? '0' : ''}${s}`
  }

  const versions = group?.candidates || []
  const releaseYear = tmdbData?.year || meta.year || null
  const availableLanguages = Array.from(
    new Set(
      [
        ...vlcAudioTracks.map((t) => t?.name).filter((n) => n && !/disable/i.test(n)),
        candidate?.language,
        ...versions.map((v) => v?.language),
      ].filter(Boolean)
    )
  )
  const progressPercent = duration > 0 ? (currentTime / duration) * 100 : 0

  const toggleMenu = (menuName) => {
    setActiveMenu((prev) => (prev === menuName ? null : menuName))
  }
  const showChrome = controlsVisible || Boolean(activeMenu) || isPreparingStream
  const isCursorHidden = shouldHideWatchCursor({
    isPlaying,
    controlsVisible,
    hasOpenModalOrMenu: Boolean(activeMenu),
    isBuffering,
    isLoading: isPreparingStream,
    hasPlaybackError,
    isReconnecting: isReconnecting || isWindowBlurred,
    hasFocusedControl,
    isHoveringControls,
  })

  // Synchronize cursor visibility with the native Win32 LibVLC host window (windowed & fullscreen)
  useEffect(() => {
    if (!isTauri()) return
    invoke('vlc_set_cursor_hidden', { hidden: isCursorHidden }).catch(() => {})
    return () => {
      invoke('vlc_set_cursor_hidden', { hidden: false }).catch(() => {})
    }
  }, [isCursorHidden])
  const allExternalSubtitles = [...localSubtitles, ...subtitleTracks]
  const hasActiveSubtitle = Boolean(selectedTrackId) || selectedVlcSubId > 0

  return (
    <div className={`streamvibe-watch-container watch-screen-root ${isFullscreen ? 'is-fullscreen' : ''}`}>
      {/* STREMIO-ADAPTED IMMERSIVE PLAYER OVERLAY (EMBEDDED LIBVLC) */}
      <div
        ref={playerContainerRef}
        className={`${playerStyles['player-container']} ${isFullscreen ? playerStyles['fullscreen'] : ''} ${
          isCursorHidden ? `watch-cursor-hidden ${playerStyles['watch-cursor-hidden']}` : ''
        }`}
        onMouseMove={handleMouseMove}
        onFocusCapture={(e) => {
          if (e.target && e.target !== e.currentTarget) {
            setHasFocusedControl(true)
          }
        }}
        onBlurCapture={() => {
          setTimeout(() => {
            const activeEl = document.activeElement
            const container = playerContainerRef.current
            if (!container || !activeEl || !container.contains(activeEl) || activeEl === container) {
              setHasFocusedControl(false)
            }
          }, 0)
        }}
      >
        {/* Top Overlay Bar: Back + Title + Year on left, Fullscreen on right */}
        <div
          className={`${playerStyles['nav-bar-layer']} ${showChrome ? '' : playerStyles['hidden']}`}
          onMouseEnter={() => setIsHoveringControls(true)}
          onMouseLeave={() => setIsHoveringControls(false)}
        >
          <div className={playerStyles['nav-left']}>
            <button type="button" className={playerStyles['control-bar-button']} onClick={onBack} title="Back">
              <ArrowLeft size={20} />
            </button>
            <span className={playerStyles['nav-title']}>{tmdbData?.title || meta.cleanTitle}</span>
            {(tmdbData?.year || meta.year) && (
              <span className="player-top-year">({tmdbData?.year || meta.year})</span>
            )}
          </div>
          <button
            type="button"
            className={playerStyles['control-bar-button']}
            onClick={toggleFullscreen}
            title={isFullscreen ? 'Exit Fullscreen' : 'Fullscreen'}
          >
            {isFullscreen ? <Minimize size={20} /> : <Maximize size={20} />}
          </button>
        </div>

        {/* Native Win32 LibVLC Child HWND Viewport */}
        <div
          ref={videoViewportRef}
          className={playerStyles['video-viewport']}
          onClick={() => {
            if (activeMenu) {
              setActiveMenu(null)
              return
            }
            togglePlay()
          }}
          onDoubleClick={toggleFullscreen}
        >
          {(isPreparingStream || isBuffering) && !hasPlaybackError && !isReconnecting && (
            <>
              {isPreparingStream && (
                <div className={playerStyles['background-layer']}>
                  {backdropUrl && (
                    <img src={backdropUrl} alt="" className={playerStyles['background-image']} />
                  )}
                  <div className={playerStyles['background-scrim']} />
                </div>
              )}
              <div className={playerStyles['buffering-layer']}>
                {logoUrl && !logoFailed ? (
                  <img
                    src={logoUrl}
                    alt={tmdbData?.title || meta.cleanTitle}
                    className={playerStyles['buffering-logo']}
                    onError={() => setLogoFailed(true)}
                  />
                ) : (
                  <span className={playerStyles['buffering-title']}>
                    {tmdbData?.title || meta.cleanTitle}
                  </span>
                )}
                <div className={playerStyles['buffering-bar']} aria-hidden="true" />
                <span className={playerStyles['buffering-label']}>
                  {isPreparingStream ? 'Preparing playback...' : 'Buffering...'}
                </span>
              </div>
            </>
          )}
        </div>

        {/* Stremio-inspired Bottom Control Bar */}
        <div
          className={`${playerStyles['control-bar-layer']} ${controlsVisible || activeMenu ? '' : playerStyles['hidden']}`}
          onMouseEnter={() => setIsHoveringControls(true)}
          onMouseLeave={() => setIsHoveringControls(false)}
        >
          {/* Cineforge Red Scrub Progress Bar */}
          <div className="scrub-container">
            <input
              type="range"
              className="streamvibe-scrub"
              min="0"
              max={duration || 100}
              value={currentTime}
              onChange={handleSeek}
              aria-label="Seek playback"
              style={{
                background: `linear-gradient(to right, #E50914 ${progressPercent}%, rgba(255,255,255,0.22) ${progressPercent}%)`,
              }}
            />
          </div>

          {/* Bottom Controls Row */}
          <div className={playerStyles['cinema-bottom-row']}>
            {/* Left Controls: Play/Pause, Seek Back/Forward, Volume, Time */}
            <div className={playerStyles['cinema-left-controls']}>
              <button
                type="button"
                className={`${playerStyles['cinema-icon-btn']} ${playerStyles['cinema-play-btn']}`}
                onClick={togglePlay}
                title={isPlaying ? 'Pause' : 'Play'}
                aria-label={isPlaying ? 'Pause' : 'Play'}
              >
                {isPlaying ? <Pause size={20} fill="currentColor" /> : <Play size={20} fill="currentColor" />}
              </button>

              <button
                type="button"
                className={playerStyles['cinema-icon-btn']}
                onClick={() => skipTime(-10)}
                title="Seek backward 10s"
                aria-label="Seek backward 10 seconds"
              >
                <RotateCcw size={18} />
              </button>

              <button
                type="button"
                className={playerStyles['cinema-icon-btn']}
                onClick={() => skipTime(10)}
                title="Seek forward 10s"
                aria-label="Seek forward 10 seconds"
              >
                <RotateCw size={18} />
              </button>

              <div className={playerStyles['cinema-volume-group']}>
                <button
                  type="button"
                  className={playerStyles['cinema-icon-btn']}
                  onClick={toggleMute}
                  title={isMuted ? 'Unmute' : 'Mute'}
                  aria-label={isMuted ? 'Unmute' : 'Mute'}
                >
                  {isMuted || volume === 0 ? <VolumeX size={18} /> : volume < 0.5 ? <Volume1 size={18} /> : <Volume2 size={18} />}
                </button>
                <input
                  type="range"
                  className="volume-slider"
                  min="0"
                  max="1"
                  step="0.05"
                  value={isMuted ? 0 : volume}
                  onChange={handleVolumeChange}
                  aria-label="Volume"
                  style={{
                    background: `linear-gradient(to right, #E50914 ${(isMuted ? 0 : volume) * 100}%, rgba(255,255,255,0.22) ${(isMuted ? 0 : volume) * 100}%)`,
                  }}
                />
              </div>

              <div className={playerStyles['cinema-time-display']}>
                <span className={playerStyles['cinema-time-current']}>{formatTime(currentTime)}</span>
                <span>/</span>
                <span>{formatTime(duration)}</span>
              </div>
            </div>

            {/* Right Controls: Subtitle, Audio, Screen Ratio, More Options */}
            <div className={playerStyles['cinema-right-controls']} ref={controlsRightRef}>
              <button
                type="button"
                className={`${playerStyles['cinema-icon-btn']} ${hasActiveSubtitle || activeMenu === 'subtitle' ? playerStyles['is-active'] : ''}`}
                onClick={() => toggleMenu('subtitle')}
                title="Subtitles"
                aria-label="Subtitles"
                aria-expanded={activeMenu === 'subtitle'}
              >
                {hasActiveSubtitle ? <Captions size={19} /> : <CaptionsOff size={19} />}
              </button>

              <button
                type="button"
                className={`${playerStyles['cinema-icon-btn']} ${activeMenu === 'audio' ? playerStyles['is-active'] : ''}`}
                onClick={() => toggleMenu('audio')}
                title="Audio tracks"
                aria-label="Audio tracks"
                aria-expanded={activeMenu === 'audio'}
              >
                <AudioLines size={18} />
              </button>

              <button
                type="button"
                className={`${playerStyles['cinema-icon-btn']} ${activeMenu === 'ratio' ? playerStyles['is-active'] : ''}`}
                onClick={() => toggleMenu('ratio')}
                title="Screen ratio"
                aria-label="Screen ratio"
                aria-expanded={activeMenu === 'ratio'}
              >
                <Scaling size={18} />
              </button>

              <button
                type="button"
                className={`${playerStyles['cinema-icon-btn']} ${activeMenu === 'more' ? playerStyles['is-active'] : ''}`}
                onClick={() => toggleMenu('more')}
                title="More options"
                aria-label="More options"
                aria-expanded={activeMenu === 'more'}
              >
                <MoreHorizontal size={18} />
              </button>
            </div>
          </div>
        </div>

        {/* Hidden local subtitle file input */}
        <input
          ref={subtitleFileInputRef}
          type="file"
          accept=".srt,.vtt"
          onChange={handleSubtitleFileSelect}
          style={{ display: 'none' }}
        />

        {/* Subtitle Menu Popover */}
        {activeMenu === 'subtitle' && (
          <div className={playerStyles['player-popover-menu']} ref={popoverMenuRef} role="dialog" aria-label="Subtitles">
            <div className={playerStyles['popover-header']}>
              <span className={playerStyles['popover-title']}>
                <Captions size={15} />
                <span>Subtitles</span>
              </span>
              <button
                type="button"
                className={playerStyles['popover-action-btn']}
                onClick={() => subtitleFileInputRef.current?.click()}
              >
                <Upload size={13} />
                <span>Upload subtitle</span>
              </button>
            </div>

            {subtitleUploadError && (
              <div className={playerStyles['popover-error']} role="alert">
                {subtitleUploadError}
              </div>
            )}

            <div className={playerStyles['popover-body']}>
              <button
                type="button"
                aria-pressed={selectedTrackId === null && selectedVlcSubId <= 0}
                className={`${playerStyles['popover-option']} ${selectedTrackId === null && selectedVlcSubId <= 0 ? playerStyles['is-active'] : ''}`}
                onClick={() => {
                  setSelectedTrackId(null)
                  selectSubtitleTrack(-1)
                }}
              >
                <span className={playerStyles['popover-option-meta']}>
                  <span className={playerStyles['popover-option-label']}>Off</span>
                </span>
                {selectedTrackId === null && selectedVlcSubId <= 0 && <Check size={15} />}
              </button>

              {vlcSubtitleTracks
                .filter((t) => t.id > 0)
                .map((trk, idx) => {
                  const isSelected = selectedVlcSubId === trk.id && selectedTrackId === null
                  return (
                    <button
                      key={`vsub-${trk.id}`}
                      type="button"
                      aria-pressed={isSelected}
                      className={`${playerStyles['popover-option']} ${isSelected ? playerStyles['is-active'] : ''}`}
                      onClick={() => {
                        setSelectedTrackId(null)
                        selectSubtitleTrack(trk.id)
                      }}
                    >
                      <span className={playerStyles['popover-option-meta']}>
                        <span className={playerStyles['popover-option-label']}>{trk.name || `Subtitle ${idx + 1}`}</span>
                        <span className={playerStyles['popover-badge']}>Embedded</span>
                      </span>
                      {isSelected && <Check size={15} />}
                    </button>
                  )
                })}

              {allExternalSubtitles.map((track) => {
                const isSelected = selectedTrackId === track.id
                const badgeLabel =
                  track.provider === 'local'
                    ? 'Local'
                    : track.provider === 'opensubtitles'
                      ? 'OpenSubtitles'
                      : track.provider === 'yify'
                        ? 'Community'
                        : 'External'
                return (
                  <button
                    key={track.id}
                    type="button"
                    aria-pressed={isSelected}
                    className={`${playerStyles['popover-option']} ${isSelected ? playerStyles['is-active'] : ''}`}
                    onClick={() => {
                      setSubtitleUploadError(null)
                      setSelectedVlcSubId(-1)
                      // Explicitly disable the embedded VLC track; updating React
                      // state alone leaves the native subtitle visible underneath.
                      selectSubtitleTrack(-1)
                      setSelectedTrackId(track.id)
                      if (track.content) {
                        loadExternalSubtitle(track.content, track.ext || 'srt').catch(() => {
                          setSubtitleUploadError('Could not load this subtitle track.')
                        })
                      }
                    }}
                  >
                    <span className={playerStyles['popover-option-meta']}>
                      <span className={playerStyles['popover-option-label']}>{track.label}</span>
                      <span className={playerStyles['popover-badge']}>{badgeLabel}</span>
                    </span>
                    {isSelected && <Check size={15} />}
                  </button>
                )
              })}

              {(isLoadingSubtitles || isLoadingVtt) && (
                <div className={playerStyles['popover-empty']}>
                  <Loader2 size={14} className="animate-spin" />
                  <span>{isLoadingVtt ? 'Loading subtitle...' : 'Finding subtitles...'}</span>
                </div>
              )}
            </div>

            <div className={playerStyles['popover-footer-section']}>
              <span style={{ fontSize: '0.78rem', color: 'rgba(255,255,255,0.68)' }}>
                Timing ({subtitleOffset === 0 ? '0.0s' : `${subtitleOffset > 0 ? '+' : ''}${subtitleOffset.toFixed(1)}s`})
              </span>
              <div className={playerStyles['popover-timing-controls']}>
                <button type="button" className={playerStyles['popover-timing-btn']} onClick={() => handleOffsetChange(-0.5)}>
                  -0.5s
                </button>
                <button
                  type="button"
                  className={playerStyles['popover-timing-btn']}
                  onClick={handleResetOffset}
                  disabled={subtitleOffset === 0}
                >
                  Reset
                </button>
                <button type="button" className={playerStyles['popover-timing-btn']} onClick={() => handleOffsetChange(0.5)}>
                  +0.5s
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Separate Audio Menu Popover */}
        {activeMenu === 'audio' && (
          <div className={playerStyles['player-popover-menu']} ref={popoverMenuRef} role="dialog" aria-label="Audio tracks">
            <div className={playerStyles['popover-header']}>
              <span className={playerStyles['popover-title']}>
                <AudioLines size={15} />
                <span>Audio</span>
              </span>
            </div>
            <div className={playerStyles['popover-body']}>
              {vlcAudioTracks.length === 0 ? (
                <div className={playerStyles['popover-empty']}>
                  <span>{candidate?.language ? `${candidate.language} (Default)` : 'Default audio track'}</span>
                </div>
              ) : (
                vlcAudioTracks.map((trk, idx) => {
                  const isSelected = selectedAudioTrackId === trk.id
                  return (
                    <button
                      key={`aud-${trk.id}`}
                      type="button"
                      aria-pressed={isSelected}
                      className={`${playerStyles['popover-option']} ${isSelected ? playerStyles['is-active'] : ''}`}
                      onClick={() => selectAudioTrack(trk.id)}
                    >
                      <span className={playerStyles['popover-option-meta']}>
                        <span className={playerStyles['popover-option-label']}>{trk.name || `Audio ${idx + 1}`}</span>
                      </span>
                      {isSelected && <Check size={15} />}
                    </button>
                  )
                })
              )}
            </div>
          </div>
        )}

        {/* Screen Ratio Menu Popover */}
        {activeMenu === 'ratio' && (
          <div className={playerStyles['player-popover-menu']} ref={popoverMenuRef} role="dialog" aria-label="Screen ratio">
            <div className={playerStyles['popover-header']}>
              <span className={playerStyles['popover-title']}>
                <Scaling size={15} />
                <span>Screen Ratio</span>
              </span>
            </div>
            <div className={playerStyles['popover-body']}>
              {[
                { id: 'fit', label: 'Fit' },
                { id: 'fill', label: 'Fill' },
                { id: 'stretch', label: 'Stretch' },
                { id: 'original', label: 'Original' },
              ].map((mode) => {
                const isSelected = displayMode === mode.id
                return (
                  <button
                    key={mode.id}
                    type="button"
                    aria-pressed={isSelected}
                    className={`${playerStyles['popover-option']} ${isSelected ? playerStyles['is-active'] : ''}`}
                    onClick={() => setDisplayMode(mode.id)}
                  >
                    <span className={playerStyles['popover-option-meta']}>
                      <span className={playerStyles['popover-option-label']}>{mode.label}</span>
                    </span>
                    {isSelected && <Check size={15} />}
                  </button>
                )
              })}
            </div>
          </div>
        )}

        {/* More Options Menu Popover */}
        {activeMenu === 'more' && (
          <div className={playerStyles['player-popover-menu']} ref={popoverMenuRef} role="dialog" aria-label="More options">
            <div className={playerStyles['popover-header']}>
              <span className={playerStyles['popover-title']}>
                <MoreHorizontal size={15} />
                <span>More Options</span>
              </span>
            </div>
            <div className={playerStyles['popover-body']}>
              <div className={playerStyles['popover-info-row']}>
                <span>Quality</span>
                <strong>{candidate?.quality || meta.resolution || '1080P'}</strong>
              </div>
              {delivery?.file_size > 0 && (
                <div className={playerStyles['popover-info-row']}>
                  <span>File Size</span>
                  <strong>{formatBytes(delivery.file_size)}</strong>
                </div>
              )}
              {onReconnectStream && (
                <button
                  type="button"
                  className={playerStyles['popover-option']}
                  onClick={() => {
                    setActiveMenu(null)
                    onReconnectStream(
                      candidate,
                      group,
                      currentTimeRef.current || currentTime || initialProgressSeconds
                    )
                  }}
                >
                  <span className={playerStyles['popover-option-meta']}>
                    <RefreshCw size={14} />
                    <span className={playerStyles['popover-option-label']}>Reconnect Stream</span>
                  </span>
                </button>
              )}
            </div>
          </div>
        )}

        {/* Silent Stream Reconnecting Overlay */}
        {isReconnecting && !hasPlaybackError && (
          <div className="streamvibe-player-error" style={{ background: 'rgba(10, 10, 12, 0.92)' }}>
            <div className="error-card">
              <Loader2 size={44} className="animate-spin text-primary mb-3" />
              <h3>Refreshing Stream Connection...</h3>
              <p>Reconnecting to active media host right where you left off</p>
            </div>
          </div>
        )}

        {/* Playback Error Overlay */}
        {hasPlaybackError && (
          <div className="streamvibe-player-error">
            <div className="error-card">
              <AlertCircle size={42} className="text-warning mb-2" />
              <h3>Playback Interrupted</h3>
              <p>
                {vlcErrorMessage || 'The embedded LibVLC player could not read this stream. Click below to reconnect or pick another release.'}
              </p>
              <div className="error-buttons">
                <button
                  className="btn btn-primary"
                  onClick={async () => {
                    try {
                      if (onReconnectStream) {
                        await onReconnectStream(candidate, group, currentTimeRef.current || currentTime || initialProgressSeconds)
                      }
                    } catch {
                      // Reconnect errors are surfaced via App state
                    }
                  }}
                  disabled={isReconnecting}
                >
                  <RefreshCw size={16} className={isReconnecting ? 'animate-spin' : ''} />
                  <span>{isReconnecting ? 'Reconnecting Stream...' : 'Reconnect & Resume'}</span>
                </button>
                {delivery?.file_size && delivery.file_size > 0 ? (
                  <a
                    href={effectiveDownloadUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="btn btn-secondary"
                  >
                    <Download size={16} /> Download Video ({formatBytes(delivery.file_size)})
                  </a>
                ) : null}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
