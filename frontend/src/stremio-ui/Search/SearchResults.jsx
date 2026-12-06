// Copyright (C) 2017-2024 Smart code 203358507
// Adapted from Stremio Web src/routes/Search/Search.js & MetaItem for Cineforge.

import React, { useEffect, useState } from 'react'
import { ArrowLeft, Film, Tv, Star, Loader2, Search, RefreshCw } from 'lucide-react'
import styles from './SearchResults.module.css'

function MetaItemCard({ item, onSelect }) {
  const isTv = item.media_type === 'tv'
  const [posterFailed, setPosterFailed] = useState(false)
  useEffect(() => {
    setPosterFailed(false)
  }, [item.poster_url])
  return (
    <button
      type="button"
      className={styles['meta-item']}
      onClick={() => onSelect(item)}
    >
      <div className={styles['poster-container']}>
        {item.poster_url && !posterFailed ? (
          <img
            src={item.poster_url}
            alt={item.title}
            className={styles['poster-image']}
            loading="lazy"
            onError={() => setPosterFailed(true)}
          />
        ) : (
          <div className={styles['poster-placeholder']}>
            {isTv ? <Tv size={36} opacity={0.45} /> : <Film size={36} opacity={0.45} />}
          </div>
        )}
      </div>
      <div className={styles['title-bar-container']}>
        <span className={styles['title-label']} title={item.title}>
          {item.title}
        </span>
        <span className={styles['title-sub']}>
          {item.year && <span>{item.year}</span>}
          {item.rating && Number(item.rating) > 0 && (
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3, color: '#ffd700' }}>
              <Star size={11} fill="currentColor" /> {Number(item.rating).toFixed(1)}
            </span>
          )}
        </span>
      </div>
    </button>
  )
}

export default function SearchResults({
  query,
  movies = [],
  series = [],
  isLoading = false,
  error = null,
  onBack,
  onRetry,
  onOpenSearch,
  onSelectTitle,
}) {
  const hasAny = movies.length > 0 || series.length > 0
  const normalize = (value) => (value || '').toLocaleLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim()
  const normalizedQuery = normalize(query)
  const tvHasExactMatch = series.some((item) => normalize(item.title) === normalizedQuery)

  const renderMovies = () => movies.length > 0 && (
    <section className={styles['search-row']}>
      <div className={styles['row-header']}>
        <h2 className={styles['row-title']}>Movies ({movies.length})</h2>
      </div>
      <div className={styles['meta-items-container']}>
        {movies.map((item) => (
          <MetaItemCard key={item.id || `movie-${item.imdb_id || item.tmdb_id || item.title}`} item={item} onSelect={onSelectTitle} />
        ))}
      </div>
    </section>
  )

  const renderSeries = () => series.length > 0 && (
    <section className={styles['search-row']}>
      <div className={styles['row-header']}>
        <h2 className={styles['row-title']}>TV Shows ({series.length})</h2>
      </div>
      <div className={styles['meta-items-container']}>
        {series.map((item) => (
          <MetaItemCard key={item.id || `tv-${item.imdb_id || item.tmdb_id || item.title}`} item={item} onSelect={onSelectTitle} />
        ))}
      </div>
    </section>
  )

  return (
    <div className={styles['search-container']}>
      <div className={styles['search-topbar']}>
        <button type="button" className={styles['back-btn']} onClick={onBack}>
          <ArrowLeft size={16} />
          <span>Back</span>
        </button>

        <button type="button" className={styles['search-pill-trigger']} onClick={onOpenSearch}>
          <span>{query}</span>
          <Search size={17} opacity={0.75} />
        </button>
      </div>

      <div className={styles['search-content']}>
        {isLoading && (
          <div className={styles['message-container']}>
            <Loader2 size={34} className="animate-spin text-ember" />
            <span className={styles['message-label']}>Searching movies and TV shows...</span>
          </div>
        )}

        {!isLoading && error && (
          <div className={styles['message-container']}>
            <span className={styles['message-label']}>{error}</span>
            {onRetry && (
              <button type="button" className="btn btn-primary" onClick={onRetry}>
                <RefreshCw size={15} />
                <span>Retry</span>
              </button>
            )}
          </div>
        )}

        {!isLoading && !error && !hasAny && (
          <div className={styles['message-container']}>
            <Film size={42} opacity={0.4} />
            <span className={styles['message-label']}>No matching titles found for &ldquo;{query}&rdquo;</span>
          </div>
        )}

        {!isLoading && !error && tvHasExactMatch && renderSeries()}
        {!isLoading && !error && renderMovies()}
        {!isLoading && !error && !tvHasExactMatch && renderSeries()}
      </div>
    </div>
  )
}
