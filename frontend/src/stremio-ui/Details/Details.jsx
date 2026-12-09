// Copyright (C) 2017-2026 Smart code 203358507
// Adapted from Stremio Web src/routes/Details/ (Details.tsx, Background, Hero, Panel, Streams, Stream) for Cineforge.

import React, { useEffect, useMemo, useRef, useState } from 'react'
import {
  ArrowLeft,
  Play,
  Star,
  BookmarkCheck,
  Plus,
  Loader2,
  AlertTriangle,
  RefreshCw,
  Film,
  ChevronDown,
  Check,
} from 'lucide-react'
import {
  categorizeLanguage,
  extractEpisodeTitle,
  extractSeasonEpisodeInfo,
  getLanguageBadgeInfo,
  parseMovieMetadata,
  sanitizeStreamsError,
  sanitizeStreamsWarning,
} from '../../utils/helpers'
import { useWatchHistory } from '../../context/WatchHistoryContext'
import CustomSelect from '../../components/CustomSelect'
import styles from './Details.module.css'

function LanguageDropdown({ value, options, onChange }) {
  const [isOpen, setIsOpen] = useState(false)
  const [activeIndex, setActiveIndex] = useState(0)
  const containerRef = useRef(null)
  const triggerRef = useRef(null)
  const optionRefs = useRef([])

  const selectedIndex = Math.max(
    0,
    options.findIndex((o) => o.value === value)
  )
  const selectedOption = options[selectedIndex] || options[0]

  useEffect(() => {
    if (!isOpen) return
    const handleOutside = (e) => {
      if (containerRef.current && !containerRef.current.contains(e.target)) {
        setIsOpen(false)
      }
    }
    document.addEventListener('mousedown', handleOutside)
    return () => document.removeEventListener('mousedown', handleOutside)
  }, [isOpen])

  useEffect(() => {
    if (isOpen && optionRefs.current[activeIndex]) {
      optionRefs.current[activeIndex].scrollIntoView({ block: 'nearest' })
    }
  }, [isOpen, activeIndex])

  const openMenu = (startIdx = selectedIndex) => {
    setActiveIndex(Math.max(0, Math.min(options.length - 1, startIdx)))
    setIsOpen(true)
  }

  const selectOption = (opt) => {
    if (!opt) return
    onChange(opt.value)
    setIsOpen(false)
    triggerRef.current?.focus()
  }

  const handleKeyDown = (e) => {
    if (!isOpen) {
      if (e.key === 'Enter' || e.key === ' ' || e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault()
        openMenu(selectedIndex)
      }
      return
    }

    if (e.key === 'Escape') {
      e.preventDefault()
      setIsOpen(false)
      triggerRef.current?.focus()
    } else if (e.key === 'Tab') {
      setIsOpen(false)
    } else if (e.key === 'ArrowDown') {
      e.preventDefault()
      setActiveIndex((i) => (i + 1) % options.length)
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      setActiveIndex((i) => (i - 1 + options.length) % options.length)
    } else if (e.key === 'Home') {
      e.preventDefault()
      setActiveIndex(0)
    } else if (e.key === 'End') {
      e.preventDefault()
      setActiveIndex(options.length - 1)
    } else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      selectOption(options[activeIndex])
    }
  }

  return (
    <div ref={containerRef} className={styles['filter-dropdown']} onKeyDown={handleKeyDown}>
      <button
        ref={triggerRef}
        type="button"
        aria-label="Filter by language"
        aria-haspopup="listbox"
        aria-expanded={isOpen}
        className={styles['filter-trigger']}
        onClick={() => (isOpen ? setIsOpen(false) : openMenu(selectedIndex))}
      >
        <span>{selectedOption?.label}</span>
        <ChevronDown
          size={16}
          className={`${styles['filter-chevron']} ${isOpen ? styles['open'] : ''}`}
          aria-hidden="true"
        />
      </button>

      {isOpen && (
        <div role="listbox" aria-label="Language options" className={styles['filter-menu']}>
          {options.map((opt, idx) => {
            const isSelected = opt.value === value
            const isFocused = idx === activeIndex
            return (
              <button
                key={opt.value}
                ref={(el) => {
                  optionRefs.current[idx] = el
                }}
                type="button"
                role="option"
                aria-selected={isSelected}
                className={`${styles['filter-option']} ${isSelected ? styles['selected'] : ''} ${isFocused ? styles['focused'] : ''}`}
                onMouseEnter={() => setActiveIndex(idx)}
                onClick={() => selectOption(opt)}
              >
                <span>{opt.label}</span>
                {isSelected && <Check size={14} aria-hidden="true" />}
              </button>
            )
          })}
        </div>
      )}
    </div>
  )
}

export default function Details({
  selectedTitle,
  titleMetadata,
  files = [],
  isLoadingFiles = false,
  filesError = null,
  filesWarning = null,
  deliveryError = null,
  tvStep = null,
  onSelectTvOption,
  onPollMoreEpisodes,
  backLabel = 'Back',
  onBack,
  onRetryFiles,
  onConnectTelegram,
  onSelectFile,
  onDismissDeliveryError,
}) {
  const { isInWatchlist, toggleWatchlist } = useWatchHistory()
  const [selectedLang, setSelectedLang] = useState('all')
  const [selectedSeason, setSelectedSeason] = useState('all')

  const merged = useMemo(
    () => ({
      ...(selectedTitle || {}),
      ...(titleMetadata || {}),
    }),
    [selectedTitle, titleMetadata]
  )

  const title = merged.title || 'Title'
  const year = merged.year || null
  const runtime = merged.runtime ? `${merged.runtime} min` : null
  const rating =
    merged.rating && Number(merged.rating) > 0 ? Number(merged.rating).toFixed(1) : null
  const overview = merged.overview || ''
  const genres = Array.isArray(merged.genres) ? merged.genres : []
  const cast = Array.isArray(merged.cast) ? merged.cast.slice(0, 5) : []
  const directors = Array.isArray(merged.directors) ? merged.directors : []
  const primaryBackdropUrl = merged.backdrop_url || merged.poster_url || null
  const fallbackPosterUrl =
    merged.backdrop_url && merged.poster_url && merged.backdrop_url !== merged.poster_url
      ? merged.poster_url
      : null
  const logoUrl = merged.logo_url || null
  const isTv = merged.media_type === 'tv'
  // A live TV step is authoritative: metadata can be incomplete or incorrectly
  // labelled, but the backend response still contains the actual menu options.
  const hasTvStepOptions = Array.isArray(tvStep?.options) && tvStep.options.length > 0
  const [logoFailed, setLogoFailed] = useState(false)
  const [logoRetryCount, setLogoRetryCount] = useState(0)
  const [usePosterFallback, setUsePosterFallback] = useState(false)
  const [backdropFailed, setBackdropFailed] = useState(false)
  const [backdropRetryCount, setBackdropRetryCount] = useState(0)
  const backdropImgRef = useRef(null)

  const activeBackdropUrl = usePosterFallback ? fallbackPosterUrl : primaryBackdropUrl

  useEffect(() => {
    setLogoFailed(false)
    setLogoRetryCount(0)
  }, [logoUrl])

  useEffect(() => {
    setUsePosterFallback(false)
    setBackdropFailed(false)
    setBackdropRetryCount(0)
  }, [primaryBackdropUrl, fallbackPosterUrl])

  useEffect(() => {
    const handleResumeArtwork = () => {
      if (document.visibilityState === 'hidden') return
      if (backdropFailed && backdropRetryCount === 0) {
        setBackdropRetryCount(1)
        setBackdropFailed(false)
      } else if (
        backdropImgRef.current &&
        activeBackdropUrl &&
        backdropImgRef.current.complete &&
        backdropImgRef.current.naturalWidth === 0 &&
        backdropRetryCount === 0
      ) {
        setBackdropRetryCount(1)
      }
      if (logoFailed && logoRetryCount === 0 && logoUrl) {
        setLogoRetryCount(1)
        setLogoFailed(false)
      }
    }

    document.addEventListener('visibilitychange', handleResumeArtwork)
    window.addEventListener('pageshow', handleResumeArtwork)
    return () => {
      document.removeEventListener('visibilitychange', handleResumeArtwork)
      window.removeEventListener('pageshow', handleResumeArtwork)
    }
  }, [backdropFailed, backdropRetryCount, activeBackdropUrl, logoFailed, logoRetryCount, logoUrl])

  const { availableLangs, langCounts } = useMemo(() => {
    const counts = { all: files.length }
    files.forEach((f) => {
      const cat = categorizeLanguage(f)
      counts[cat] = (counts[cat] || 0) + 1
    })
    const order = [
      'English',
      'Multi Audio',
      'Tamil',
      'Telugu',
      'Hindi',
      'Malayalam',
      'Kannada',
      'Original / Other',
    ]
    return {
      availableLangs: order.filter((l) => (counts[l] || 0) > 0),
      langCounts: counts,
    }
  }, [files])

  const availableSeasons = useMemo(() => {
    if (!isTv) return []
    const seasons = new Set()
    files.forEach((f) => {
      const se = extractSeasonEpisodeInfo(f)
      if (se?.season) seasons.add(se.season)
    })
    return Array.from(seasons).sort((a, b) => a - b)
  }, [files, isTv])

  const filteredFiles = useMemo(() => {
    return files.filter((f) => {
      if (selectedLang !== 'all' && categorizeLanguage(f) !== selectedLang) {
        return false
      }
      if (isTv && availableSeasons.length > 0 && selectedSeason !== 'all') {
        const se = extractSeasonEpisodeInfo(f)
        if (!se || se.season !== Number(selectedSeason)) return false
      }
      return true
    })
  }, [files, selectedLang, isTv, availableSeasons.length, selectedSeason])

  const savedInList = isInWatchlist(title)

  return (
    <div className={styles['details']}>
      {activeBackdropUrl && !backdropFailed && (
        <div className={styles['background']}>
          <img
            ref={backdropImgRef}
            key={`${activeBackdropUrl}:${backdropRetryCount}`}
            src={activeBackdropUrl}
            alt=""
            className={styles['background-image']}
            onError={() => {
              if (!usePosterFallback && fallbackPosterUrl) {
                setUsePosterFallback(true)
              } else {
                setBackdropFailed(true)
              }
            }}
          />
          <div className={styles['background-tint']} />
        </div>
      )}

      <div className={styles['content']}>
        <button type="button" className={styles['back-floating']} onClick={onBack}>
          <ArrowLeft size={16} />
          <span>{backLabel}</span>
        </button>

        {/* Left Column: Stremio Hero */}
        <div className={styles['hero']}>
          {logoUrl && !logoFailed ? (
            <img
              src={logoUrl}
              alt={title}
              className={styles['logo']}
              onError={() => setLogoFailed(true)}
            />
          ) : (
            <h1 className={styles['title']}>{title}</h1>
          )}

          <div className={styles['facts']}>
            {year && <span>{year}</span>}
            {runtime && <span>{runtime}</span>}
            {rating && (
              <span className={styles['rating-pill']}>
                <Star size={14} fill="#FFD700" color="#FFD700" /> {rating}
              </span>
            )}
          </div>

          {overview && <p className={styles['description']}>{overview}</p>}

          {(genres.length > 0 || cast.length > 0 || directors.length > 0) && (
            <div className={styles['links']}>
              {genres.length > 0 && (
                <div className={styles['link-group']}>
                  <span className={styles['link-label']}>Genres</span>
                  <div className={styles['link-pills']}>
                    {genres.map((g) => (
                      <span key={g} className={styles['link-pill']}>{g}</span>
                    ))}
                  </div>
                </div>
              )}
              {cast.length > 0 && (
                <div className={styles['link-group']}>
                  <span className={styles['link-label']}>Cast</span>
                  <div className={styles['link-pills']}>
                    {cast.map((c) => (
                      <span key={c.name} className={styles['link-pill']}>{c.name}</span>
                    ))}
                  </div>
                </div>
              )}
              {directors.length > 0 && (
                <div className={styles['link-group']}>
                  <span className={styles['link-label']}>Directors</span>
                  <div className={styles['link-pills']}>
                    {directors.map((d) => (
                      <span key={d} className={styles['link-pill']}>{d}</span>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}

          <div className={styles['actions-toolbar']}>
            <button
              type="button"
              className={`${styles['action-btn']} ${savedInList ? styles['active'] : ''}`}
              onClick={() =>
                toggleWatchlist({
                  title,
                  clean_title: title,
                  year,
                  rating,
                  poster_url: merged.poster_url || null,
                  backdrop_url: merged.backdrop_url || null,
                  overview,
                  genres,
                  media_type: merged.media_type,
                  tmdb_id: merged.tmdb_id,
                })
              }
            >
              {savedInList ? (
                <>
                  <BookmarkCheck size={16} className="text-ember" />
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
        </div>

        {/* Right Column: Stremio Floating Streams Panel */}
        <aside className={styles['panel']}>
          <div className={styles['panel-header']}>
            <div className={styles['panel-title-row']}>
              <span className={styles['panel-title']}>Available Streams</span>
              {!isLoadingFiles && (
                <span className={styles['panel-count']}>{filteredFiles.length}</span>
              )}
            </div>

            {availableLangs.length > 1 && (
              <LanguageDropdown
                value={selectedLang}
                onChange={setSelectedLang}
                options={[
                  { value: 'all', label: `All (${langCounts.all})` },
                  ...availableLangs.map((lang) => ({
                    value: lang,
                    label: `${lang} (${langCounts[lang]})`,
                  })),
                ]}
              />
            )}

            {isTv && availableSeasons.length > 1 && (
              <CustomSelect
                ariaLabel="Filter by season"
                value={selectedSeason}
                onChange={setSelectedSeason}
                options={[
                  { value: 'all', label: 'All Seasons' },
                  ...availableSeasons.map((s) => ({
                    value: String(s),
                    label: `Season ${s}`,
                  })),
                ]}
                style={{ minWidth: 132 }}
              />
            )}

            <div className={`${styles['loading-line']} ${isLoadingFiles ? styles['active'] : ''}`} />
          </div>

          {deliveryError && (
            <div className={styles['error-banner']} role="alert">
              <AlertTriangle size={16} className="text-ember" style={{ flexShrink: 0, marginTop: 2 }} />
              <div>
                <strong>Stream generation failed</strong>
                <div>{deliveryError}</div>
              </div>
              {onDismissDeliveryError && (
                <button
                  type="button"
                  className={styles['error-close']}
                  onClick={onDismissDeliveryError}
                  aria-label="Dismiss error"
                >
                  ✕
                </button>
              )}
            </div>
          )}

          <div className={styles['panel-body']}>
            {isLoadingFiles && (
              <div className={styles['empty-streams']}>
                <Loader2 size={26} className="animate-spin text-ember" />
                <span>Finding available streams...</span>
              </div>
            )}

            {!isLoadingFiles && filesError === 'connect_telegram' && (
              <div className={styles['empty-streams']}>
                <span style={{ fontWeight: 600, color: '#f5f5f2' }}>Connect Telegram to watch</span>
                <span style={{ fontSize: '0.82rem', color: 'rgba(245, 245, 242, 0.68)' }}>
                  Cineforge uses Telegram to securely deliver your streams.
                </span>
                {onConnectTelegram && (
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    style={{ backgroundColor: '#9f3038', borderColor: 'rgba(159, 48, 56, 0.52)' }}
                    onClick={onConnectTelegram}
                  >
                    Connect Telegram
                  </button>
                )}
              </div>
            )}

            {!isLoadingFiles && filesError && filesError !== 'connect_telegram' && (
              <div className={styles['empty-streams']}>
                <AlertTriangle size={24} className="text-ember" />
                <span>{sanitizeStreamsError(filesError, title)}</span>
                {onRetryFiles && (
                  <button type="button" className="btn btn-secondary btn-sm" onClick={onRetryFiles}>
                    <RefreshCw size={14} />
                    <span>Retry</span>
                  </button>
                )}
              </div>
            )}

            {!isLoadingFiles &&
              !filesError &&
              filesWarning &&
              filteredFiles.length > 0 && (
                <div className={styles['tv-status-banner']} role="status">
                  <span>{sanitizeStreamsWarning(filesWarning)}</span>
                </div>
              )}

            {!isLoadingFiles &&
              !filesError &&
              tvStep &&
              hasTvStepOptions &&
              filteredFiles.length === 0 && (
                <div className={styles['tv-step-box']}>
                  <div className={styles['tv-step-heading']}>
                    {tvStep.step === 'language'
                      ? 'Select Language'
                      : tvStep.step === 'season'
                        ? 'Select Season'
                        : tvStep.step === 'quality'
                          ? 'Select Quality'
                          : tvStep.step === 'episodes'
                            ? 'Select Episode'
                            : tvStep.step === 'selection'
                              ? 'Select Option'
                              : 'Select Show'}
                  </div>
                  <div className={styles['tv-step-options']}>
                    {tvStep.options.map((opt, idx) => (
                      <button
                        key={`${opt.label}-${idx}`}
                        type="button"
                        className={`${styles['tv-step-btn']} ${opt.selected ? styles['is-selected'] : ''}`}
                        aria-pressed={Boolean(opt.selected)}
                        onClick={() => onSelectTvOption && onSelectTvOption(opt)}
                        disabled={!opt.callback_data}
                      >
                        {opt.label}
                      </button>
                    ))}
                  </div>
                </div>
              )}

            {!isLoadingFiles &&
              !filesError &&
              filesWarning &&
              filteredFiles.length > 0 && (
                <div className={styles['tv-status-banner']} role="status">
                  <span>{filesWarning}</span>
                </div>
              )}

            {!isLoadingFiles &&
              !filesError &&
              tvStep?.step === 'episodes' &&
              (tvStep.episodes_pending || tvStep.episodes_partial) && (
                <div className={styles['tv-status-banner']}>
                  <span>
                    {tvStep.episodes_pending
                      ? `Receiving episode files (${filteredFiles.length} so far)...`
                      : `Showing ${filteredFiles.length} episodes received so far; more may still be arriving.`}
                  </span>
                  {!tvStep.episodes_pending && tvStep.episodes_partial && onPollMoreEpisodes && (
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={onPollMoreEpisodes}
                    >
                      <RefreshCw size={13} />
                      <span>Check for more</span>
                    </button>
                  )}
                </div>
              )}

            {!isLoadingFiles &&
              !filesError &&
              filteredFiles.length === 0 &&
              !hasTvStepOptions && (
                <div className={styles['empty-streams']}>
                  <Film size={28} opacity={0.45} />
                  <span>No matching files found.</span>
                  {onRetryFiles && (
                    <button type="button" className="btn btn-secondary btn-sm" onClick={onRetryFiles}>
                      <RefreshCw size={14} />
                      <span>Refresh</span>
                    </button>
                  )}
                </div>
              )}

            {!isLoadingFiles &&
              !filesError &&
              filteredFiles.map((file, idx) => {
                const meta = parseMovieMetadata(
                  file.title || '',
                  file.original_filename || file.display_text || file.details || ''
                )
                const langCat = categorizeLanguage(file)
                const langInfo = getLanguageBadgeInfo(langCat)
                const isFileTv =
                  isTv ||
                  file.media_type === 'tv' ||
                  file.season != null ||
                  file.episode != null
                const se = isFileTv ? extractSeasonEpisodeInfo(file) : null
                const epCode = se
                  ? [
                      se.season != null ? `S${String(se.season).padStart(2, '0')}` : null,
                      se.episode != null ? `E${String(se.episode).padStart(2, '0')}` : null,
                    ]
                      .filter(Boolean)
                      .join('')
                  : null
                const epBadge = se
                  ? [
                      se.season != null ? `S${String(se.season).padStart(2, '0')}` : null,
                      se.episode != null ? `E${String(se.episode).padStart(2, '0')}` : null,
                    ]
                      .filter(Boolean)
                      .join(' · ')
                  : null
                const episodeTitle = isFileTv ? extractEpisodeTitle(file) : ''
                const qualityLabel = file.quality || meta.resolution || 'HD'
                const sizeLabel = file.size || meta.fileSize || null
                const showTvHeading = isFileTv && (epCode || episodeTitle)
                const headingText = showTvHeading
                  ? [epCode, episodeTitle].filter(Boolean).join(' · ')
                  : [qualityLabel, meta.codec, meta.source].filter(Boolean).join(' • ')
                const descriptionText = showTvHeading
                  ? [
                      qualityLabel,
                      meta.codec,
                      meta.source,
                      sizeLabel,
                      langInfo.label,
                      meta.cleanTitle || title,
                    ]
                      .filter(Boolean)
                      .join(' • ')
                  : [sizeLabel, langInfo.label, meta.cleanTitle || title]
                      .filter(Boolean)
                      .join(' • ')

                return (
                  <button
                    key={file.candidate_id || `${idx}-${qualityLabel}`}
                    type="button"
                    className={styles['stream']}
                    onClick={() => onSelectFile(file)}
                  >
                    <div className={styles['stream-info']}>
                      <div className={styles['stream-heading']}>
                        <span className={styles['stream-name']}>{headingText}</span>
                        {epBadge && (
                          <span className={styles['stream-flag']}>{epBadge}</span>
                        )}
                      </div>
                      <div className={styles['stream-description']}>{descriptionText}</div>
                    </div>
                    <span className={styles['play']} aria-hidden="true">
                      <Play size={14} fill="currentColor" />
                    </span>
                  </button>
                )
              })}
          </div>
        </aside>
      </div>
    </div>
  )
}
