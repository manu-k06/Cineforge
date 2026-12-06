import React, { useMemo, useState } from 'react'
import {
  ArrowLeft,
  Play,
  Star,
  Clock,
  Calendar,
  Bookmark,
  BookmarkCheck,
  Plus,
  Loader2,
  AlertTriangle,
  RefreshCw,
  Layers,
  Film,
} from 'lucide-react'
import {
  categorizeLanguage,
  extractSeasonEpisodeInfo,
  getLanguageBadgeInfo,
  parseMovieMetadata,
} from '../utils/helpers'
import { useWatchHistory } from '../context/WatchHistoryContext'

export default function TitleDetailsPage({
  selectedTitle,
  titleMetadata,
  files = [],
  isLoadingFiles = false,
  filesError = null,
  deliveryError = null,
  backLabel = 'Back',
  onBack,
  onRetryFiles,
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
  const cast = Array.isArray(merged.cast) ? merged.cast.slice(0, 6) : []
  const directors = Array.isArray(merged.directors) ? merged.directors : []
  const backdropUrl = merged.backdrop_url || merged.poster_url || null
  const isTv = merged.media_type === 'tv'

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
    <div className="title-details-page">
      {backdropUrl && (
        <div
          className="title-details-backdrop"
          style={{ backgroundImage: `url(${backdropUrl})` }}
        />
      )}
      <div className="title-details-scrim" />

      <div className="title-details-inner">
        <div className="title-details-topbar">
          <button type="button" className="btn btn-secondary btn-back-ott" onClick={onBack}>
            <ArrowLeft size={18} />
            <span>{backLabel}</span>
          </button>
        </div>

        <div className="title-details-split">
          {/* Left: Selected Title Artwork & Real Metadata */}
          <div className="title-details-left">
            <div className="title-details-type-row">
              <span className="badge badge-quality">
                {isTv ? 'TV Series' : 'Movie'}
              </span>
            </div>

            <h1 className="title-details-name">{title}</h1>

            <div className="title-details-stats">
              {year && (
                <span className="title-stat-item">
                  <Calendar size={14} /> {year}
                </span>
              )}
              {runtime && (
                <span className="title-stat-item">
                  <Clock size={14} /> {runtime}
                </span>
              )}
              {rating && (
                <span className="title-stat-item title-stat-rating">
                  <Star size={14} fill="#FFD700" color="#FFD700" /> {rating}
                </span>
              )}
            </div>

            {overview && <p className="title-details-overview">{overview}</p>}

            {genres.length > 0 && (
              <div className="title-details-meta-row">
                <span className="title-meta-label">Genres</span>
                <div className="title-meta-pills">
                  {genres.map((g) => (
                    <span key={g} className="title-meta-pill">
                      {g}
                    </span>
                  ))}
                </div>
              </div>
            )}

            {cast.length > 0 && (
              <div className="title-details-meta-row">
                <span className="title-meta-label">Cast</span>
                <div className="title-meta-pills">
                  {cast.map((c) => (
                    <span key={c.name} className="title-meta-pill">
                      {c.name}
                    </span>
                  ))}
                </div>
              </div>
            )}

            {directors.length > 0 && (
              <div className="title-details-meta-row">
                <span className="title-meta-label">Director</span>
                <div className="title-meta-pills">
                  {directors.map((d) => (
                    <span key={d} className="title-meta-pill">
                      {d}
                    </span>
                  ))}
                </div>
              </div>
            )}

            <div className="title-details-actions">
              <button
                type="button"
                className={`btn ${savedInList ? 'btn-watchlist-active' : 'btn-secondary'}`}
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

          {/* Right: Scrollable Matching Files Panel */}
          <aside className="title-files-panel">
            <div className="title-files-panel-header">
              <div className="title-files-heading">
                <Layers size={16} className="text-ember" />
                <span>Available Streams</span>
                {!isLoadingFiles && (
                  <span className="title-files-count">{filteredFiles.length}</span>
                )}
              </div>

              {availableLangs.length > 1 && (
                <div className="title-files-filters">
                  <button
                    type="button"
                    className={`title-filter-pill ${selectedLang === 'all' ? 'active' : ''}`}
                    onClick={() => setSelectedLang('all')}
                  >
                    All ({langCounts.all})
                  </button>
                  {availableLangs.map((lang) => (
                    <button
                      key={lang}
                      type="button"
                      className={`title-filter-pill ${selectedLang === lang ? 'active' : ''}`}
                      onClick={() => setSelectedLang(lang)}
                    >
                      {lang} ({langCounts[lang]})
                    </button>
                  ))}
                </div>
              )}

              {isTv && availableSeasons.length > 1 && (
                <div className="title-files-filters" style={{ marginTop: 6 }}>
                  <button
                    type="button"
                    className={`title-filter-pill ${selectedSeason === 'all' ? 'active' : ''}`}
                    onClick={() => setSelectedSeason('all')}
                  >
                    All Seasons
                  </button>
                  {availableSeasons.map((s) => (
                    <button
                      key={s}
                      type="button"
                      className={`title-filter-pill ${selectedSeason === String(s) ? 'active' : ''}`}
                      onClick={() => setSelectedSeason(String(s))}
                    >
                      Season {s}
                    </button>
                  ))}
                </div>
              )}
            </div>

            {deliveryError && (
              <div className="title-delivery-error" role="alert">
                <AlertTriangle size={16} className="text-ember" />
                <div className="title-delivery-error-text">
                  <strong>Stream generation failed</strong>
                  <span>{deliveryError}</span>
                </div>
                {onDismissDeliveryError && (
                  <button
                    type="button"
                    className="title-delivery-error-close"
                    onClick={onDismissDeliveryError}
                    aria-label="Dismiss error"
                  >
                    ✕
                  </button>
                )}
              </div>
            )}

            <div className="title-files-list">
              {isLoadingFiles && (
                <div className="title-files-empty">
                  <Loader2 size={28} className="animate-spin text-ember" />
                  <span>Finding available streams...</span>
                </div>
              )}

              {!isLoadingFiles && filesError && (
                <div className="title-files-empty">
                  <AlertTriangle size={26} className="text-ember" />
                  <span>{filesError}</span>
                  {onRetryFiles && (
                    <button type="button" className="btn btn-secondary btn-sm" onClick={onRetryFiles}>
                      <RefreshCw size={14} />
                      <span>Retry</span>
                    </button>
                  )}
                </div>
              )}

              {!isLoadingFiles && !filesError && filteredFiles.length === 0 && (
                <div className="title-files-empty">
                  <Film size={28} opacity={0.45} />
                  <span>No matching streams found for this title.</span>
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
                    file.display_text || file.details || ''
                  )
                  const langCat = categorizeLanguage(file)
                  const langInfo = getLanguageBadgeInfo(langCat)
                  const se = isTv ? extractSeasonEpisodeInfo(file) : null
                  const qualityLabel = file.quality || meta.resolution || 'HD'
                  const sizeLabel = file.size || meta.fileSize || null

                  return (
                    <button
                      key={file.candidate_id || `${idx}-${qualityLabel}`}
                      type="button"
                      className="title-file-item"
                      onClick={() => onSelectFile(file)}
                    >
                      <div className="title-file-item-body">
                        <div className="title-file-badges">
                          <span className="badge badge-quality">{qualityLabel}</span>
                          {sizeLabel && <span className="badge badge-sm">{sizeLabel}</span>}
                          <span className={`badge badge-sm ${langInfo.cls}`}>{langInfo.label}</span>
                          {se && (
                            <span className="badge badge-sm">
                              S{String(se.season).padStart(2, '0')}
                              {se.episode ? `E${String(se.episode).padStart(2, '0')}` : ''}
                            </span>
                          )}
                        </div>
                        <span className="title-file-label">
                          {meta.cleanTitle || title}
                          {meta.codec ? ` • ${meta.codec}` : ''}
                          {meta.source ? ` • ${meta.source}` : ''}
                        </span>
                      </div>
                      <span className="title-file-play-icon" aria-hidden="true">
                        <Play size={16} fill="currentColor" />
                      </span>
                    </button>
                  )
                })}
            </div>
          </aside>
        </div>
      </div>
    </div>
  )
}
