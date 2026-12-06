import React, { useRef, useState, useEffect, useCallback } from 'react'
import { Film, AlertCircle, ArrowLeft, ChevronLeft, ChevronRight, Loader2, Sparkles, TrendingUp, Star, Play, Flame, RefreshCw } from 'lucide-react'
import MovieCard from './MovieCard'
import { getCatalog } from '../services/api'
import { isCatalogItemValid } from '../utils/helpers'
import { HOME_CATALOG_RAILS, createHomeDedupeTracker } from '../utils/catalogs'

// Cineby Content Section Rail Component
function HorizontalRail({ category, onSelectMovie, onQuickSearch, onSeeAll }) {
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
          <button
            type="button"
            onClick={() => (onSeeAll ? onSeeAll(category) : onQuickSearch?.(category.title))}
          >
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
              key={m.imdb_id || m.tmdb_id || `${m.title}-${idx}`}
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

function RailSkeleton({ title }) {
  return (
    <section className="content-section" aria-label={title}>
      <div className="section-heading">
        <h2>
          <span />
          {title}
        </h2>
      </div>
      <div className="rail-wrap">
        <div className="media-rail">
          {[1, 2, 3, 4, 5, 6, 7].map((i) => (
            <div key={i} className="poster-card skeleton-card">
              <div className="skeleton-details">
                <div className="skeleton-line skeleton-title-line" />
                <div className="skeleton-line skeleton-subtitle-line" />
              </div>
            </div>
          ))}
        </div>
      </div>
    </section>
  )
}

const TARGET_RAIL_CARDS = 18
const MAX_PAGES_PER_RAIL = 5

function LazyRailSlot({
  railConfig,
  railState,
  index,
  onNearViewport,
  onSelectMovie,
  onQuickSearch,
  onSeeAll,
}) {
  const containerRef = useRef(null)

  useEffect(() => {
    if (index <= 1) return
    const el = containerRef.current
    if (!el) return

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries[0]?.isIntersecting) {
          observer.disconnect()
          onNearViewport(index)
        }
      },
      { rootMargin: '320px 0px' }
    )
    observer.observe(el)
    return () => observer.disconnect()
  }, [index, onNearViewport])

  if (railState?.status === 'empty') {
    return null
  }

  if (railState?.status !== 'loaded') {
    return (
      <div ref={containerRef}>
        <RailSkeleton title={railConfig.title} />
      </div>
    )
  }

  return (
    <HorizontalRail
      category={{ ...railConfig, isTop10: false, movies: railState.movies }}
      onSelectMovie={onSelectMovie}
      onQuickSearch={onQuickSearch}
      onSeeAll={onSeeAll}
    />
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
  onSeeAll,
  onBackHome,
  onChooseAnotherTitle,
  priorityItems = [],
}) {
  const [maxTriggeredIndex, setMaxTriggeredIndex] = useState(1)
  const [railStates, setRailStates] = useState(() =>
    HOME_CATALOG_RAILS.map((_, idx) => ({ status: idx <= 1 ? 'loading' : 'idle', movies: [] }))
  )
  const rawPagesCacheRef = useRef(new Map())
  const coordinatorSeqRef = useRef(0)

  const handleNearViewport = useCallback((idx) => {
    setMaxTriggeredIndex((prev) => (idx > prev ? idx : prev))
  }, [])

  useEffect(() => {
    if (searchQuery) return
    const seq = ++coordinatorSeqRef.current

    const runPriorityDedupe = async () => {
      const tracker = createHomeDedupeTracker(priorityItems)
      const nextStates = HOME_CATALOG_RAILS.map((_, idx) => ({
        status: idx <= maxTriggeredIndex ? 'loading' : 'idle',
        movies: [],
      }))

      for (let i = 0; i <= maxTriggeredIndex && i < HOME_CATALOG_RAILS.length; i++) {
        if (coordinatorSeqRef.current !== seq) return
        const rail = HOME_CATALOG_RAILS[i]
        const selected = []
        let currentPage = 1
        let exhausted = false

        while (selected.length < TARGET_RAIL_CARDS && currentPage <= MAX_PAGES_PER_RAIL && !exhausted) {
          const cacheKey = `${rail.id}:p${currentPage}`
          let res = rawPagesCacheRef.current.get(cacheKey)
          if (!res) {
            try {
              res = await getCatalog(rail.mediaType, rail.catalog, currentPage, rail.genre || null)
              if (coordinatorSeqRef.current !== seq) return
              if (res && !res.failed) {
                rawPagesCacheRef.current.set(cacheKey, res)
              }
            } catch {
              res = { failed: true, results: [] }
            }
          }

          if (!res || res.failed || !Array.isArray(res.results) || res.results.length === 0) {
            exhausted = true
            break
          }

          const validItems = res.results
            .map((m) => ({ ...m, media_type: rail.mediaType }))
            .filter((m) => isCatalogItemValid(m))

          for (const item of validItems) {
            if (tracker.isDuplicate(item)) continue
            tracker.claim(item)
            selected.push(item)
            if (selected.length >= TARGET_RAIL_CARDS) break
          }

          const hasNext =
            typeof res.has_more === 'boolean'
              ? res.has_more
              : res.next_page != null
                ? Boolean(res.next_page)
                : Number(res.page || currentPage) < Number(res.total_pages || currentPage)

          if (!hasNext) {
            exhausted = true
          } else {
            currentPage = typeof res.next_page === 'number' && res.next_page > currentPage
              ? res.next_page
              : currentPage + 1
          }
        }

        nextStates[i] = {
          status: selected.length > 0 ? 'loaded' : 'empty',
          movies: selected,
        }

        if (coordinatorSeqRef.current === seq) {
          setRailStates([...nextStates])
        }
      }
    }

    runPriorityDedupe()
  }, [maxTriggeredIndex, priorityItems, searchQuery])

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

  // Active search or category catalog results
  if (searchQuery && ((items && items.length > 0) || (groupedItems && groupedItems.length > 0))) {
    const isCatalogList = !(items && items.length > 0)
    return (
      <>
        <div className="search-results-container">
          {/* Search stream count / catalog header & pagination */}
          <div className="section-header" style={{ marginBottom: '16px' }}>
            {isCatalogList ? (
              <div style={{ display: 'flex', alignItems: 'center', gap: '14px', flexWrap: 'wrap' }}>
                {onBackHome && (
                  <button
                    type="button"
                    className="btn btn-secondary btn-back-ott"
                    onClick={onBackHome}
                  >
                    <ArrowLeft size={16} />
                    <span>Back</span>
                  </button>
                )}
                <div>
                  <h2 className="section-title" style={{ margin: 0 }}>
                    {searchQuery}
                  </h2>
                  <p className="section-subtitle" style={{ margin: '4px 0 0' }}>
                    {groupedItems.length} titles
                  </p>
                </div>
              </div>
            ) : (
              <div>
                <p className="section-subtitle" style={{ margin: 0 }}>
                  Found {items.length} verified streams across {groupedItems.length} title releases
                </p>
              </div>
            )}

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

        {/* Related discovery rail removed when few matches */}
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

  // Default Home State: Priority-deduplicated, lazy-loaded Cinemeta discovery rails
  return (
    <div className="curated-discovery-rails">
      {HOME_CATALOG_RAILS.map((railConfig, idx) => (
        <LazyRailSlot
          key={railConfig.id}
          railConfig={railConfig}
          railState={railStates[idx]}
          index={idx}
          onNearViewport={handleNearViewport}
          onSelectMovie={onSelectMovie}
          onQuickSearch={onQuickSearch}
          onSeeAll={onSeeAll}
        />
      ))}
    </div>
  )
}
