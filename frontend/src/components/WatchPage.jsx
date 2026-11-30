import React, { useState, useRef, useEffect, useCallback } from 'react'
import { useVlcPlayer } from '../hooks/useVlcPlayer'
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
  Tv,
  Download,
  Copy,
  Check,
  HardDrive,
  Film,
  AlertCircle,
  Layers,
  Star,
  Calendar,
  Globe,
  Tag,
  User,
  ExternalLink,
  ChevronLeft,
  ChevronRight,
  ThumbsUp,
  MessageSquare,
  Sparkles,
  Captions,
  CaptionsOff,
  Bookmark,
  BookmarkCheck,
  Plus,
  RefreshCw,
  Loader2,
} from 'lucide-react'
import { formatBytes, parseMovieMetadata } from '../utils/helpers'
import { getMovieMetadata, getSubtitleTracks, getTrendingMovies } from '../services/api'
import { useWatchHistory } from '../context/WatchHistoryContext'


export default function WatchPage({
  delivery,
  candidate,
  group,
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

  const scrollCast = (direction) => {
    if (castCarouselRef.current) {
      const scrollAmount = direction === 'left' ? -350 : 350
      castCarouselRef.current.scrollBy({ left: scrollAmount, behavior: 'smooth' })
    }
  }

  const title = delivery.candidate_title || candidate?.title || delivery.file_name || 'Movie'
  const meta = parseMovieMetadata(title, candidate?.display_text || candidate?.details || '')

  const [tmdbData, setTmdbData] = useState(null)
  const [metadataError, setMetadataError] = useState(false)

  // Subtitle & Audio Menu state
  const [subtitleTracks, setSubtitleTracks] = useState([])
  const [selectedTrackId, setSelectedTrackId] = useState(null)
  const [isSubtitleMenuOpen, setIsSubtitleMenuOpen] = useState(false)
  const [isLoadingSubtitles, setIsLoadingSubtitles] = useState(false)
  const [subtitleOffset, setSubtitleOffset] = useState(0)
  const subtitleMenuRef = useRef(null)
  const subtitleButtonRef = useRef(null)

  const handleVideoEnded = useCallback(
    (dur) => {
      updateProgress({
        title: meta.cleanTitle || candidate?.title || delivery?.candidate_title,
        clean_title: meta.cleanTitle,
        year: meta.year || tmdbData?.year,
        poster_url: tmdbData?.poster_url || null,
        backdrop_url: tmdbData?.backdrop_url || null,
        stream_url: delivery.stream_url,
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
    isSubtitleMenuOpen,
  })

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
        stream_url: delivery.stream_url,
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

  // Sync on unmount if watched past 15s
  useEffect(() => {
    return () => {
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
          stream_url: delivery.stream_url,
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
  }, [meta.cleanTitle, candidate, delivery, tmdbData, updateProgress])

  const loadMovieMetadata = useCallback(() => {
    setMetadataError(false)
    getMovieMetadata(meta.cleanTitle, meta.year)
      .then((data) => {
        if (data && data.source !== 'fallback') {
          setTmdbData(data)
          setMetadataError(false)
        } else {
          setMetadataError(true)
        }
      })
      .catch(() => {
        setMetadataError(true)
      })
  }, [meta.cleanTitle, meta.year])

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
    if (!delivery.stream_url && !meta.cleanTitle) return
    setIsLoadingSubtitles(true)
    getSubtitleTracks(meta.cleanTitle, meta.year, tmdbData?.imdb_id, delivery.stream_url)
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
  }, [delivery.stream_url, meta.cleanTitle, meta.year, tmdbData?.imdb_id])

  // Close subtitle menu on outside click
  useEffect(() => {
    const handleClickOutside = (e) => {
      const inPanel = subtitleMenuRef.current && subtitleMenuRef.current.contains(e.target)
      const inBtn = subtitleButtonRef.current && subtitleButtonRef.current.contains(e.target)
      if (!inPanel && !inBtn) {
        setIsSubtitleMenuOpen(false)
      }
    }
    if (isSubtitleMenuOpen) {
      document.addEventListener('mousedown', handleClickOutside)
    }
    return () => {
      document.removeEventListener('mousedown', handleClickOutside)
    }
  }, [isSubtitleMenuOpen])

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
  }, [activeSubtitleTrack?.vtt_url, loadExternalSubtitle])

  const synopsis = tmdbData?.overview || ''
  const directors = tmdbData?.directors?.length > 0 ? tmdbData.directors.join(', ') : ''
  const genres = tmdbData?.genres?.length > 0 ? tmdbData.genres : []
  const rating = tmdbData?.rating && Number(tmdbData.rating) > 0 ? Number(tmdbData.rating).toFixed(1) : null
  const backdropUrl = tmdbData?.backdrop_url || null
  const castList =
    tmdbData?.cast?.length > 0
      ? tmdbData.cast.map((c) => ({
          name: c.name,
          role: c.character,
          img: c.profile_url || null,
        }))
      : []

  const effectiveDownloadUrl = delivery.download_url || `${delivery.stream_url}&d=true`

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
  const progressPercent = duration > 0 ? (currentTime / duration) * 100 : 0

  return (
    <div className="streamvibe-watch-container" style={{ position: 'relative' }}>
      {/* TMDb Ambient Backdrop Banner */}
      {backdropUrl && (
        <div
          style={{
            position: 'absolute',
            top: 0,
            left: 0,
            right: 0,
            height: '520px',
            backgroundImage: `url(${backdropUrl})`,
            backgroundSize: 'cover',
            backgroundPosition: 'center top',
            opacity: 0.18,
            filter: 'blur(20px)',
            pointerEvents: 'none',
            zIndex: 0,
            maskImage: 'linear-gradient(to bottom, rgba(0,0,0,1) 0%, rgba(0,0,0,0) 100%)',
            WebkitMaskImage: 'linear-gradient(to bottom, rgba(0,0,0,1) 0%, rgba(0,0,0,0) 100%)',
          }}
        />
      )}

      {/* Top Header & Breadcrumbs */}
      <div className="watch-nav-header" style={{ position: 'relative', zIndex: 1 }}>
        <button className="btn btn-secondary btn-back-ott" onClick={onBack}>
          <ArrowLeft size={18} />
          <span>Back to Browse</span>
        </button>

        <div className="watch-breadcrumbs-ott">
          <span className="crumb-link" onClick={onBack}>Movies & Shows</span>
          <span className="crumb-sep">/</span>
          <span className="crumb-active">{meta.cleanTitle}</span>
          {meta.year && <span className="crumb-year">({meta.year})</span>}
        </div>

        <button
          className={`btn ${isInWatchlist(meta.cleanTitle || candidate?.title || delivery?.candidate_title) ? 'btn-watchlist-active' : 'btn-secondary'} btn-watchlist-top`}
          onClick={() => {
            toggleWatchlist({
              title: meta.cleanTitle || candidate?.title || delivery?.candidate_title,
              clean_title: meta.cleanTitle,
              year: meta.year || tmdbData?.year,
              rating: rating,
              poster_url: tmdbData?.poster_url || null,
              backdrop_url: tmdbData?.backdrop_url || null,
              overview: synopsis,
              genres: genres,
            })
          }}
          style={{ marginLeft: 'auto', gap: '8px', padding: '9px 16px', fontSize: '13px', borderRadius: 'var(--radius-md)' }}
          title={isInWatchlist(meta.cleanTitle || candidate?.title || delivery?.candidate_title) ? 'Saved in My List' : 'Add to My List'}
        >
          {isInWatchlist(meta.cleanTitle || candidate?.title || delivery?.candidate_title) ? (
            <>
              <BookmarkCheck size={16} className="text-primary" />
              <span>In My List</span>
            </>
          ) : (
            <>
              <Plus size={16} />
              <span>Add to My List</span>
            </>
          )}
        </button>
      </div>

      {/* STREAMVIBE CUSTOM THEATER PLAYER (EMBEDDED LIBVLC) */}
      <div
        ref={playerContainerRef}
        className={`streamvibe-player-box ${isFullscreen ? 'fullscreen-mode' : ''}`}
        onMouseMove={handleMouseMove}
        onMouseLeave={() => isPlaying && setControlsVisible(false)}
      >
        {/* Ambient Red Glow */}
        <div className="player-ambient-glow" />

        {/* Native Win32 LibVLC Child HWND Viewport */}
        <div
          ref={videoViewportRef}
          className="libvlc-video-viewport"
          onClick={togglePlay}
          onDoubleClick={toggleFullscreen}
        >
          {isBuffering && !hasPlaybackError && !isReconnecting && (
            <div className="center-play-button-overlay" style={{ pointerEvents: 'none', background: 'transparent' }}>
              <Loader2 size={42} className="animate-spin text-primary" />
            </div>
          )}
        </div>

        {/* Custom StreamVibe Controls Bar */}
        <div className={`streamvibe-controls-bar ${controlsVisible ? 'visible' : 'hidden'}`}>
          {/* StreamVibe Red Scrub Progress Bar */}
          <div className="scrub-container">
            <input
              type="range"
              className="streamvibe-scrub"
              min="0"
              max={duration || 100}
              value={currentTime}
              onChange={handleSeek}
              style={{
                background: `linear-gradient(to right, #E50000 ${progressPercent}%, rgba(255,255,255,0.2) ${progressPercent}%)`,
              }}
            />
          </div>

          {/* Bottom Controls Row */}
          <div className="controls-row">
            {/* Left Controls: Play, Skip, Volume, Timestamps */}
            <div className="controls-left">
              <button className="ctrl-btn" onClick={togglePlay} title={isPlaying ? 'Pause' : 'Play'}>
                {isPlaying ? <Pause size={20} fill="#FFFFFF" /> : <Play size={20} fill="#FFFFFF" />}
              </button>

              <button className="ctrl-btn" onClick={() => skipTime(-10)} title="Rewind 10s">
                <RotateCcw size={18} />
              </button>

              <button className="ctrl-btn" onClick={() => skipTime(10)} title="Forward 10s">
                <RotateCw size={18} />
              </button>

              <div className="volume-group">
                <button className="ctrl-btn" onClick={toggleMute} title={isMuted ? 'Unmute' : 'Mute'}>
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
                  style={{
                    background: `linear-gradient(to right, #E50000 ${(isMuted ? 0 : volume) * 100}%, rgba(255,255,255,0.2) ${(isMuted ? 0 : volume) * 100}%)`,
                  }}
                />
              </div>

              <div className="time-display">
                <span className="time-current">{formatTime(currentTime)}</span>
                <span className="time-sep">/</span>
                <span className="time-duration">{formatTime(duration)}</span>
              </div>
            </div>

            {/* Right Controls: Quality, Audio & Subtitles, Fullscreen */}
            <div className="controls-right">
              <span className="badge badge-quality badge-ctrl">
                {meta.resolution || '1080P'}
              </span>

              <div className="subtitles-ctrl-wrapper" ref={subtitleButtonRef}>
                <button
                  className={`ctrl-btn ${selectedTrackId || selectedVlcSubId > 0 || isSubtitleMenuOpen ? 'active-red' : ''}`}
                  onClick={() => setIsSubtitleMenuOpen(!isSubtitleMenuOpen)}
                  title="Audio Tracks & Subtitles"
                >
                  {selectedTrackId || selectedVlcSubId > 0 ? <Captions size={19} /> : <CaptionsOff size={19} />}
                </button>
              </div>

              <button className="ctrl-btn" onClick={toggleFullscreen} title={isFullscreen ? 'Exit Fullscreen' : 'Fullscreen'}>
                {isFullscreen ? <Minimize size={20} /> : <Maximize size={20} />}
              </button>
            </div>
          </div>
        </div>

        {/* Docked Audio Tracks & Subtitles Panel (positioned below LibVLC HWND so never occluded) */}
        {isSubtitleMenuOpen && (
          <div className="subtitles-docked-panel" ref={subtitleMenuRef}>
            {/* Column 1: Audio Tracks */}
            <div className="subtitles-docked-col">
              <div className="subtitles-docked-col-title">
                <Volume2 size={14} className="text-primary" />
                <span>Audio</span>
              </div>
              <div className="subtitles-track-list">
                {vlcAudioTracks.length === 0 ? (
                  <div className="subtitles-loading-state">
                    <span>No extra audio tracks available</span>
                  </div>
                ) : (
                  vlcAudioTracks.map((trk, idx) => {
                    const isSelected = selectedAudioTrackId === trk.id
                    return (
                      <button
                        key={`aud-${trk.id}`}
                        type="button"
                        aria-pressed={isSelected}
                        className={`subtitle-track-item ${isSelected ? 'active' : ''}`}
                        onClick={() => selectAudioTrack(trk.id)}
                      >
                        <div className="track-info">
                          <span className="track-label">{trk.name || `Audio ${idx + 1}`}</span>
                          {isSelected && (
                            <div className="track-tags">
                              <span className="track-badge-source">Selected</span>
                            </div>
                          )}
                        </div>
                        {isSelected && <Check size={16} className="text-primary" />}
                      </button>
                    )
                  })
                )}
              </div>
            </div>

            {/* Column 2: Subtitles */}
            <div className="subtitles-docked-col">
              <div className="subtitles-docked-col-title">
                <Captions size={14} className="text-primary" />
                <span>Subtitles</span>
              </div>
              <div className="subtitles-track-list">
                <button
                  type="button"
                  aria-pressed={selectedTrackId === null && selectedVlcSubId <= 0}
                  className={`subtitle-track-item ${selectedTrackId === null && selectedVlcSubId <= 0 ? 'active' : ''}`}
                  onClick={() => {
                    setSelectedTrackId(null)
                    selectSubtitleTrack(-1)
                  }}
                >
                  <div className="track-info">
                    <span className="track-label">Off</span>
                    {selectedTrackId === null && selectedVlcSubId <= 0 && (
                      <div className="track-tags">
                        <span className="track-badge-source">Selected</span>
                      </div>
                    )}
                  </div>
                  {selectedTrackId === null && selectedVlcSubId <= 0 && <Check size={16} className="text-primary" />}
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
                        className={`subtitle-track-item ${isSelected ? 'active' : ''}`}
                        onClick={() => {
                          setSelectedTrackId(null)
                          selectSubtitleTrack(trk.id)
                        }}
                      >
                        <div className="track-info">
                          <span className="track-label">{trk.name || `Subtitle ${idx + 1}`}</span>
                          <div className="track-tags">
                            <span className="track-badge-source">Embedded</span>
                            {isSelected && <span className="track-badge-source">Selected</span>}
                          </div>
                        </div>
                        {isSelected && <Check size={16} className="text-primary" />}
                      </button>
                    )
                  })}

                {isLoadingSubtitles && (
                  <div className="subtitles-loading-state">
                    <Loader2 size={14} className="animate-spin text-primary" />
                    <span>Finding subtitles...</span>
                  </div>
                )}

                {isLoadingVtt && (
                  <div className="subtitles-loading-state">
                    <Loader2 size={14} className="animate-spin text-primary" />
                    <span>Loading subtitles...</span>
                  </div>
                )}

                {subtitleTracks.map((track) => {
                  const isSelected = selectedTrackId === track.id
                  const providerBadge =
                    track.provider === 'opensubtitles'
                      ? 'OpenSubtitles'
                      : track.provider === 'yify'
                      ? 'Community'
                      : 'External'
                  return (
                    <button
                      key={track.id}
                      type="button"
                      aria-pressed={isSelected}
                      className={`subtitle-track-item ${isSelected ? 'active' : ''}`}
                      onClick={() => {
                        setSelectedVlcSubId(-1)
                        setSelectedTrackId(track.id)
                      }}
                    >
                      <div className="track-info">
                        <span className="track-label">{track.label}</span>
                        <div className="track-tags">
                          <span className={`track-badge-source ${track.provider || track.type}`}>
                            {providerBadge}
                          </span>
                          {isSelected && <span className="track-badge-source">Selected</span>}
                        </div>
                      </div>
                      {isSelected && <Check size={16} className="text-primary" />}
                    </button>
                  )
                })}
              </div>
            </div>

            {/* Column 3: Subtitle Timing */}
            <div className="subtitles-docked-col">
              <div className="subtitles-docked-col-title">
                <span>Subtitle Timing</span>
              </div>
              <div className="subtitles-offset-section" style={{ borderTop: 'none', paddingTop: 0 }}>
                <div className="offset-label-row">
                  <span className="offset-title">Offset</span>
                  <span className={`offset-value ${subtitleOffset !== 0 ? 'active' : ''}`}>
                    {subtitleOffset === 0
                      ? '0.0s'
                      : `${subtitleOffset > 0 ? '+' : ''}${subtitleOffset.toFixed(1)}s`}
                  </span>
                </div>
                <div className="offset-buttons-row">
                  <button
                    type="button"
                    className="btn-offset"
                    onClick={(e) => {
                      e.stopPropagation()
                      handleOffsetChange(-0.5)
                    }}
                    title="Appear 0.5s earlier (-0.5s)"
                  >
                    -0.5s
                  </button>
                  <button
                    type="button"
                    className="btn-offset btn-offset-reset"
                    onClick={(e) => {
                      e.stopPropagation()
                      handleResetOffset()
                    }}
                    disabled={subtitleOffset === 0}
                    title="Reset offset to 0.0s"
                  >
                    Reset
                  </button>
                  <button
                    type="button"
                    className="btn-offset"
                    onClick={(e) => {
                      e.stopPropagation()
                      handleOffsetChange(0.5)
                    }}
                    title="Appear 0.5s later (+0.5s)"
                  >
                    +0.5s
                  </button>
                </div>
              </div>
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
                    setIsReconnecting(true)
                    setHasPlaybackError(false)
                    try {
                      if (onReconnectStream) {
                        await onReconnectStream(candidate, group, currentTimeRef.current || currentTime || initialProgressSeconds)
                      } else if (delivery?.stream_url && isTauri()) {
                        await invoke('vlc_load', {
                          url: delivery.stream_url,
                          startTimeMs: Math.round((currentTimeRef.current || 0) * 1000),
                        })
                      }
                    } finally {
                      setIsReconnecting(false)
                    }
                  }}
                  disabled={isReconnecting}
                >
                  <RefreshCw size={16} className={isReconnecting ? 'animate-spin' : ''} />
                  <span>{isReconnecting ? 'Reconnecting Stream...' : 'Reconnect & Resume'}</span>
                </button>
                {delivery.file_size && delivery.file_size > 0 ? (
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

      {/* 2-COLUMN MOVIE DETAILS SECTION */}
      <div className="streamvibe-details-grid">
        {/* Left Column: Description, Cast, Real Recommendations */}
        <div className="details-left-pane">
          {metadataError && !tmdbData && (
            <div className="ott-card" style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '16px' }}>
              <span className="ott-description-text" style={{ margin: 0 }}>
                Movie details couldn&apos;t be loaded.
              </span>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={loadMovieMetadata}
                style={{ display: 'inline-flex', alignItems: 'center', gap: '6px', flexShrink: 0 }}
              >
                <RefreshCw size={14} /> Retry
              </button>
            </div>
          )}

          {/* Description Section (only shown when real overview exists) */}
          {synopsis && (
            <div className="ott-card description-card">
              <h3 className="ott-section-title">Description</h3>
              <p className="ott-description-text">{synopsis}</p>
            </div>
          )}

          {/* Cast Carousel Section (only shown when real cast exists) */}
          {castList.length > 0 && (
            <div className="ott-card cast-card">
              <div className="ott-card-header">
                <h3 className="ott-section-title">Cast</h3>
                <div className="cast-nav-arrows">
                  <button
                    className="arrow-btn"
                    title="Previous Cast"
                    onClick={() => scrollCast('left')}
                    type="button"
                  >
                    <ChevronLeft size={16} />
                  </button>
                  <button
                    className="arrow-btn"
                    title="Next Cast"
                    onClick={() => scrollCast('right')}
                    type="button"
                  >
                    <ChevronRight size={16} />
                  </button>
                </div>
              </div>

              <div className="cast-carousel" ref={castCarouselRef}>
                {castList.map((actor, idx) => (
                  <div key={idx} className="cast-member-card">
                    {actor.img && (
                      <div className="actor-img-box">
                        <img src={actor.img} alt={actor.name} className="actor-img" />
                      </div>
                    )}
                    <span className="actor-name">{actor.name}</span>
                    {actor.role && <span className="actor-role">{actor.role}</span>}
                  </div>
                ))}
              </div>
            </div>
          )}

          {/* More Like This (only shown when real TMDb recommendations exist) */}
          {recommendedMovies.length > 0 && (
            <div className="ott-card recommendations-card">
              <div className="ott-card-header">
                <div>
                  <h3 className="ott-section-title">More Like This</h3>
                  <span className="reviews-sub">Trending on TMDb</span>
                </div>
              </div>

              <div className="watch-recommendations-grid">
                {recommendedMovies.map((item, idx) => (
                  <div
                    key={idx}
                    className="watch-rec-card"
                    onClick={() => onBack()}
                    title={`Search ${item.title}`}
                  >
                    <div className="watch-rec-poster-box">
                      <img src={item.poster} alt={item.title} className="watch-rec-poster" loading="lazy" />
                    </div>
                    <div className="watch-rec-meta">
                      <span className="watch-rec-title">{item.title}</span>
                      {(item.year || item.rating) && (
                        <div className="watch-rec-sub">
                          {item.year && <span className="watch-rec-year">{item.year}</span>}
                          {item.year && item.rating && <span className="stat-dot">•</span>}
                          {item.rating && <span className="watch-rec-rating">★ {item.rating}</span>}
                        </div>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>

        {/* Right Column: Metadata Cards & Quality Switcher */}
        <div className="details-right-pane">
          {/* Release Year */}
          {(tmdbData?.year || meta.year) && (
            <div className="ott-info-card">
              <div className="info-card-header">
                <Calendar size={16} className="text-muted" />
                <span>Released Year</span>
              </div>
              <h4 className="info-card-value">{tmdbData?.year || meta.year}</h4>
            </div>
          )}

          {/* TMDb Rating Card (only shown when real rating exists) */}
          {rating && (
            <div className="ott-info-card">
              <div className="info-card-header">
                <Star size={16} className="text-muted" />
                <span>TMDb Rating</span>
              </div>
              <div className="ratings-grid">
                <div className="rating-box">
                  <div className="rating-score">
                    <Star size={14} fill="#FFD700" color="#FFD700" />
                    <span>{rating}</span>
                  </div>
                </div>
              </div>
            </div>
          )}

          {/* Genres */}
          {genres.length > 0 && (
            <div className="ott-info-card">
              <div className="info-card-header">
                <Tag size={16} className="text-muted" />
                <span>Genres</span>
              </div>
              <div className="genres-pills">
                {genres.map((g) => (
                  <span key={g} className="badge badge-quality">
                    {g}
                  </span>
                ))}
              </div>
            </div>
          )}

          {/* Director */}
          {directors && (
            <div className="ott-info-card">
              <div className="info-card-header">
                <User size={16} className="text-muted" />
                <span>Director</span>
              </div>
              <h4 className="info-card-value text-sm">{directors}</h4>
            </div>
          )}


          {/* ON-THE-FLY RELEASES & QUALITY SWITCHER (Cineforge Power Feature) */}
          {versions.length > 1 && (
            <div className="ott-info-card versions-switcher-card">
              <div className="info-card-header">
                <Layers size={16} className="text-red" />
                <span>Available Releases ({versions.length})</span>
              </div>
              <p className="switcher-hint">
                Switch quality or audio tracks directly:
              </p>

              <div className="releases-list">
                {versions.map((ver, idx) => {
                  const verMeta = parseMovieMetadata(ver.title, ver.display_text || ver.size || '')
                  const currentId = candidate?.candidate_id || delivery?.candidate_id
                  const currentText = (candidate?.display_text || candidate?.file_name || delivery?.file_name || delivery?.candidate_title || '').trim().toLowerCase()
                  const verText = (ver.display_text || ver.file_name || ver.details || '').trim().toLowerCase()

                  const isCurrent = Boolean(
                    (currentId && ver.candidate_id && currentId === ver.candidate_id) ||
                    (currentText && verText && currentText === verText) ||
                    (candidate?.start_payload && ver.start_payload && candidate.start_payload === ver.start_payload)
                  )

                  return (
                    <div
                      key={ver.candidate_id || idx}
                      className={`release-item ${isCurrent ? 'active' : ''}`}
                      onClick={() => !isCurrent && onSwitchVersion(ver)}
                    >
                      <div className="release-left">
                        <div className="release-badges">
                          <span className="badge badge-quality">{ver.quality || verMeta.resolution}</span>
                          {(ver.size || verMeta.fileSize) && (
                            <span className="badge badge-sm">{ver.size || verMeta.fileSize}</span>
                          )}
                          {isCurrent && <span className="badge badge-red badge-sm">PLAYING</span>}
                        </div>
                        <span className="release-name" title={ver.display_text || ver.title}>
                          {ver.display_text || ver.title}
                        </span>
                      </div>
                      {!isCurrent && (
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm btn-switch"
                          onClick={(e) => {
                            e.stopPropagation()
                            onSwitchVersion(ver)
                          }}
                        >
                          <Play size={10} fill="#FFFFFF" /> Switch
                        </button>
                      )}
                    </div>
                  )
                })}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  )
}
