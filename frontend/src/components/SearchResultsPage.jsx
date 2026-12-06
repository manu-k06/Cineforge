import React from 'react'
import { ArrowLeft, Film, Tv, Star, Loader2, Search, RefreshCw } from 'lucide-react'

function TitleResultCard({ item, onSelect }) {
  const isTv = item.media_type === 'tv'
  return (
    <button
      type="button"
      className="title-result-card"
      onClick={() => onSelect(item)}
    >
      <div className="title-result-poster-wrap">
        {item.poster_url ? (
          <img
            src={item.poster_url}
            alt={item.title}
            className="title-result-poster"
            loading="lazy"
          />
        ) : (
          <div className="title-result-poster-fallback">
            {isTv ? <Tv size={34} opacity={0.45} /> : <Film size={34} opacity={0.45} />}
          </div>
        )}
        <span className="title-result-type-pill">
          {isTv ? 'TV Series' : 'Movie'}
        </span>
      </div>
      <div className="title-result-info">
        <span className="title-result-name" title={item.title}>
          {item.title}
        </span>
        <div className="title-result-meta">
          {item.year && <span>{item.year}</span>}
          {item.rating && Number(item.rating) > 0 && (
            <span className="title-result-rating">
              <Star size={11} fill="currentColor" /> {Number(item.rating).toFixed(1)}
            </span>
          )}
        </div>
      </div>
    </button>
  )
}

export default function SearchResultsPage({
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

  return (
    <div className="search-results-page">
      <div className="search-results-header">
        <button type="button" className="btn btn-secondary btn-back-ott" onClick={onBack}>
          <ArrowLeft size={18} />
          <span>Back to Home</span>
        </button>

        <div className="search-results-heading">
          <span className="search-results-eyebrow">Search Results</span>
          <h1 className="search-results-title">&ldquo;{query}&rdquo;</h1>
        </div>

        <button type="button" className="btn btn-secondary" onClick={onOpenSearch}>
          <Search size={16} />
          <span>New Search</span>
        </button>
      </div>

      {isLoading && (
        <div className="search-results-state">
          <Loader2 size={34} className="animate-spin text-ember" />
          <p>Searching movies and TV shows...</p>
        </div>
      )}

      {!isLoading && error && (
        <div className="search-results-state">
          <p>{error}</p>
          {onRetry && (
            <button type="button" className="btn btn-primary" onClick={onRetry}>
              <RefreshCw size={15} />
              <span>Retry</span>
            </button>
          )}
        </div>
      )}

      {!isLoading && !error && !hasAny && (
        <div className="search-results-state">
          <Film size={40} opacity={0.4} />
          <h3>No matching titles found</h3>
          <p className="text-muted">Try a different title or check your spelling.</p>
          <button type="button" className="btn btn-primary" onClick={onOpenSearch}>
            <Search size={15} />
            <span>Search Again</span>
          </button>
        </div>
      )}

      {!isLoading && !error && movies.length > 0 && (
        <section className="search-results-section">
          <div className="section-heading">
            <h2>
              <span />
              Movies ({movies.length})
            </h2>
          </div>
          <div className="title-results-row">
            {movies.map((item) => (
              <TitleResultCard
                key={`movie-${item.tmdb_id || item.title}`}
                item={item}
                onSelect={onSelectTitle}
              />
            ))}
          </div>
        </section>
      )}

      {!isLoading && !error && series.length > 0 && (
        <section className="search-results-section">
          <div className="section-heading">
            <h2>
              <span />
              TV Shows ({series.length})
            </h2>
          </div>
          <div className="title-results-row">
            {series.map((item) => (
              <TitleResultCard
                key={`tv-${item.tmdb_id || item.title}`}
                item={item}
                onSelect={onSelectTitle}
              />
            ))}
          </div>
        </section>
      )}
    </div>
  )
}
