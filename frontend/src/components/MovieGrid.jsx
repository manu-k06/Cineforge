import React, { useRef, useState, useEffect, useCallback } from 'react'
import { Film, AlertCircle, ChevronLeft, ChevronRight, Loader2, Sparkles, TrendingUp, Star, Play, Flame, RefreshCw } from 'lucide-react'
import MovieCard from './MovieCard'
import { getTrendingMovies, getPopularMovies, getTopRatedMovies, getRegionalMovies } from '../services/api'
import { isOttReleased } from '../utils/helpers'

// Cineby Content Section Rail Component
function HorizontalRail({ category, onSelectMovie, onQuickSearch }) {
  const rowRef = useRef(null)

  const handleScroll = (direction) => {
    if (rowRef.current) {
      const scrollAmount = direction === 'left' ? -650 : 650
      rowRef.current.scrollBy({ left: scrollAmount, behavior: 'smooth' })
    }
  }

  return (
    <section className="content-section">
      <div className="section-heading">
        <h2>
          <span />
          {category.title}
        </h2>
        <div className="section-actions">
          <button type="button" onClick={() => onQuickSearch(category.title)}>
            See all
          </button>
        </div>
      </div>

      <div className="rail-wrap">
        <button
          className="rail-control prev"
          type="button"
          onClick={() => handleScroll('left')}
          title="Previous titles"
          aria-label="Previous titles"
        >
          ‹
        </button>

        <div className="media-rail" ref={rowRef}>
          {category.movies.map((m, idx) => (
            <MovieCard
              key={m.tmdb_id || `${m.title}-${idx}`}
              group={{
                title: m.title,
                candidates: [
                  {
                    title: m.title,
                    details: `${m.year || '2025'} • ★ ${m.rating ? Number(m.rating).toFixed(1) : '7.8'}`,
                    quality: '1080p',
                    language: 'Multi-Audio',
                  },
                ],
                metadata: {
                  poster_url: m.poster_url,
                  backdrop_url: m.backdrop_url,
                  rating: m.rating ? Number(m.rating).toFixed(1) : null,
                  year: m.year,
                  overview: m.overview,
                  media_type: m.media_type,
                },
              }}
              metadata={{
                poster_url: m.poster_url,
                backdrop_url: m.backdrop_url,
                rating: m.rating ? Number(m.rating).toFixed(1) : null,
                year: m.year,
                overview: m.overview,
                media_type: m.media_type,
              }}
              rank={category.isTop10 ? idx + 1 : null}
              onSelect={() => onQuickSearch(m)}
            />
          ))}
        </div>

        <button
          className="rail-control next"
          type="button"
          onClick={() => handleScroll('right')}
          title="Next titles"
          aria-label="Next titles"
        >
          ›
        </button>
      </div>
    </section>
  )
}

export default function MovieGrid({
  items,
  groupedItems,
  metadataEnrichment = {},
  isLoading,
  searchQuery,
  selectedTitleMatch = null,
  searchError = null,
  page,
  totalPages,
  hasNextPage,
  onPageChange,
  onSelectMovie,
  onQuickSearch,
  onChooseAnotherTitle,
}) {
  const [rails, setRails] = useState([])
  const [isLoadingRails, setIsLoadingRails] = useState(true)
  const [railsError, setRailsError] = useState(false)

  const fetchAllRails = useCallback(async () => {
    try {
      setIsLoadingRails(true)
      setRailsError(false)

      // Request live data across distinct categories
      const [trendingRes, trendingWeekRes, popularRes, topRatedRes, regionalRes] = await Promise.allSettled([
        getTrendingMovies('day', 1),
        getTrendingMovies('week', 1),
        getPopularMovies(1),
        getTopRatedMovies(1),
        getRegionalMovies('ml', 1),
      ])

        const rawTrending =
          trendingRes.status === 'fulfilled' && trendingRes.value?.results?.length
            ? trendingRes.value.results.filter((m) => isOttReleased(m))
            : []

        const rawTrendingWeek =
          trendingWeekRes.status === 'fulfilled' && trendingWeekRes.value?.results?.length
            ? trendingWeekRes.value.results.filter((m) => isOttReleased(m))
            : []

        const rawPopular =
          popularRes.status === 'fulfilled' && popularRes.value?.results?.length
            ? popularRes.value.results.filter((m) => isOttReleased(m))
            : []

        const rawTopRated =
          topRatedRes.status === 'fulfilled' && topRatedRes.value?.results?.length
            ? topRatedRes.value.results.filter((m) => isOttReleased(m))
            : []

        const rawRegional =
          regionalRes.status === 'fulfilled' && regionalRes.value?.results?.length
            ? regionalRes.value.results.filter((m) => isOttReleased(m, { isRegional: true }))
            : []

        // STRICT DEDUPLICATION: Track seen movie titles across all rails so NO movie repeats
        const seenTitles = new Set()

        const dedupe = (list, count = 18) => {
          const res = []
          for (const m of list) {
            const key = m.title.toLowerCase().trim()
            if (seenTitles.has(key)) continue
            seenTitles.add(key)
            res.push(m)
            if (res.length >= count) break
          }
          return res
        }

        // 1. Rail 1: TOP 10 Today (Top 10 daily trending)
        const top10Movies = dedupe(rawTrending, 10)

        // 2. Rail 2: Trending today (Deduplicated weekly trending hits)
        const trendingMovies = dedupe(rawTrendingWeek, 18)

        // 3. Rail 3: Popular Cinema (Deduplicated against trending)
        const popularMovies = dedupe(rawPopular, 18)

        // 4. Rail 4: Regional Spotlight
        const regionalMovies = dedupe(rawRegional, 18)

        // 5. Rail 5: Top Rated Masterpieces
        const topRatedMovies = dedupe(rawTopRated, 18)

        // Assemble Cineforge's live TMDb rails
        const dynamicRails = [
          {
            id: 'top-10',
            title: 'TOP 10 Today',
            isTop10: true,
            movies: top10Movies,
          },
          {
            id: 'trending-today',
            title: 'Trending today',
            isTop10: false,
            movies: trendingMovies,
          },
          {
            id: 'popular-theatres',
            title: 'Popular Cinema',
            isTop10: false,
            movies: popularMovies,
          },
          {
            id: 'regional-spotlight',
            title: 'Regional Spotlight',
            isTop10: false,
            movies: regionalMovies,
          },
          {
            id: 'top-rated-masterpieces',
            title: 'Top Rated Masterpieces',
            isTop10: false,
            movies: topRatedMovies,
          },
        ].filter((r) => r.movies && r.movies.length > 0)

        setRails(dynamicRails)
        if (dynamicRails.length === 0) {
          setRailsError(true)
        }
      } catch (err) {
        console.error('Failed to load discovery rails:', err)
        setRailsError(true)
      } finally {
        setIsLoadingRails(false)
      }
  }, [])

  useEffect(() => {
    fetchAllRails()
  }, [fetchAllRails])

  // Loading State during search
  if (isLoading) {
    return (
      <div className="search-loading-container">
        <div className="section-header">
          <div>
            <h2 className="section-title">Searching...</h2>
            <p className="section-subtitle">Looking for available releases</p>
          </div>
          <span className="badge badge-red animate-pulse">
            <Loader2 size={13} className="animate-spin" /> Searching
          </span>
        </div>
        <div className="browse-grid">
          {[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((i) => (
            <div key={i} className="poster-card skeleton-card">
              <div className="skeleton-details">
                <div className="skeleton-line skeleton-title-line" />
                <div className="skeleton-line skeleton-subtitle-line" />
              </div>
            </div>
          ))}
        </div>
      </div>
    )
  }

  // Active search with results
  if (searchQuery && items && items.length > 0) {
    return (
      <>
        <div className="search-results-container">
          {/* Search stream count & pagination */}
          <div className="section-header" style={{ marginBottom: '16px' }}>
            <div>
              <p className="section-subtitle" style={{ margin: 0 }}>
                Found {items.length} verified streams across {groupedItems.length} title releases
              </p>
            </div>

            {/* Pagination controls if multiple pages */}
            {totalPages > 1 && (
              <div className="pagination-controls">
                <button
                  className="btn btn-secondary btn-sm"
                  disabled={page <= 1}
                  onClick={() => onPageChange(page - 1)}
                >
                  <ChevronLeft size={16} /> Prev
                </button>
                <span className="page-indicator">
                  Page {page} of {totalPages}
                </span>
                <button
                  className="btn btn-secondary btn-sm"
                  disabled={!hasNextPage}
                  onClick={() => onPageChange(page + 1)}
                >
                  Next <ChevronRight size={16} />
                </button>
              </div>
            )}
          </div>

          {/* Clean Unified Cineby-Style Movie Grid */}
          <div className="browse-grid">
            {groupedItems.map((group, idx) => (
              <MovieCard
                key={group.title || idx}
                group={group}
                metadata={metadataEnrichment?.[group.title]}
                onSelect={onSelectMovie}
              />
            ))}
          </div>
        </div>

        {/* Dynamic Recommended Rails when few matches */}
        {groupedItems.length <= 3 && rails.length > 0 && (
          <div className="related-discovery-section">
            <HorizontalRail
              category={rails[0]}
              onSelectMovie={onSelectMovie}
              onQuickSearch={onQuickSearch}
            />
          </div>
        )}
      </>
    )
  }

  // Active search with no results
  if (searchQuery && items && items.length === 0) {
    const popularSuggestions = ['The Wild Robot', 'Deadpool & Wolverine', 'Interstellar', 'Dune: Part Two', 'Aavesham']
    return (
      <div className="empty-state">
        <div className="empty-icon-wrapper">
          <AlertCircle size={36} color="var(--ember)" />
        </div>
        <h3 className="empty-title">
          {searchError
            ? 'Telegram search could not be completed'
            : selectedTitleMatch
            ? `No files found for "${selectedTitleMatch.title}"`
            : `No files found for "${searchQuery}"`}
        </h3>
        <p className="empty-description">
          {searchError
            ? searchError
            : 'Spoty Bot did not return any playable release files for this title. You can choose a different title or search again.'}
        </p>
        <div style={{ display: 'flex', gap: '10px', justifyContent: 'center', marginTop: '16px', flexWrap: 'wrap' }}>
          {onChooseAnotherTitle && (
            <button
              type="button"
              className="button button-primary"
              onClick={onChooseAnotherTitle}
            >
              Choose Different Title
            </button>
          )}
          <button
            type="button"
            className="button button-secondary"
            onClick={() => onQuickSearch && onQuickSearch(selectedTitleMatch || searchQuery)}
          >
            Search Again
          </button>
        </div>
      </div>
    )
  }

  // Loading state for rails on initial load
  if (isLoadingRails && rails.length === 0) {
    return (
      <div className="curated-discovery-rails">
        {[1, 2].map((railIdx) => (
          <div key={railIdx} className="content-rail-section">
            <div className="rail-header">
              <div
                style={{
                  width: '240px',
                  height: '28px',
                  background: 'rgba(255,255,255,0.08)',
                  borderRadius: '6px',
                }}
                className="skeleton"
              />
            </div>
            <div className="rail-scroll-track" style={{ overflow: 'hidden' }}>
              {[1, 2, 3, 4, 5, 6].map((i) => (
                <div key={i} className="rail-movie-item">
                  <div className="poster-card skeleton-card">
                    <div className="skeleton-details">
                      <div className="skeleton-line skeleton-title-line" />
                      <div className="skeleton-line skeleton-subtitle-line" />
                    </div>
                  </div>
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
    )
  }

  // Plain-language error state with Retry if discovery rails failed to load
  if (railsError && rails.length === 0) {
    return (
      <div className="home-hero-fallback" style={{ margin: '24px 0' }}>
        <div className="hero-fallback-content">
          <h2>Movies couldn&apos;t be loaded</h2>
          <p>Check your internet connection and try again.</p>
        </div>
        <div className="hero-fallback-actions">
          <button
            type="button"
            className="button button-primary"
            onClick={fetchAllRails}
            style={{ display: 'inline-flex', alignItems: 'center', gap: '8px' }}
          >
            <RefreshCw size={15} /> Retry
          </button>
        </div>
      </div>
    )
  }

  // Default Home State: Fully Dynamic, Non-repeating, Released TMDb Discovery Rails
  return (
    <div className="curated-discovery-rails">
      {rails.map((cat) => (
        <HorizontalRail
          key={cat.id}
          category={cat}
          onSelectMovie={onSelectMovie}
          onQuickSearch={onQuickSearch}
        />
      ))}
    </div>
  )
}
