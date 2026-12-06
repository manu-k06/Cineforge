import React, { useState, useEffect, useRef, useCallback } from 'react'
import { ArrowLeft, Loader2, AlertCircle, RefreshCw } from 'lucide-react'
import MovieCard from './MovieCard'
import { getCatalog } from '../services/api'
import { isCatalogItemValid } from '../utils/helpers'

function getCatalogItemKey(item) {
  if (!item) return null
  if (item.imdb_id) return `imdb:${String(item.imdb_id).trim().toLowerCase()}`
  if (item.id) return `id:${String(item.id).trim().toLowerCase()}`
  if (item.tmdb_id) return `tmdb:${item.tmdb_id}`
  const title = (item.title || item.name || '').trim().toLowerCase()
  if (!title) return null
  return `title:${title}::${item.year || ''}`
}

function resolvePagination(data, currentPage, rawCount) {
  if (rawCount === 0) {
    return { hasMore: false, nextPage: null }
  }

  if (typeof data.has_more === 'boolean') {
    if (!data.has_more) {
      return { hasMore: false, nextPage: null }
    }
    const next =
      typeof data.next_page === 'number' && data.next_page > currentPage
        ? data.next_page
        : currentPage + 1
    return { hasMore: true, nextPage: next }
  }

  if (data.next_page !== undefined) {
    const hasNext = typeof data.next_page === 'number' && data.next_page > currentPage
    return { hasMore: hasNext, nextPage: hasNext ? data.next_page : null }
  }

  const totalPages = Number(data.total_pages || currentPage)
  const hasNext = currentPage < totalPages
  return { hasMore: hasNext, nextPage: hasNext ? currentPage + 1 : null }
}

export default function ExploreCatalogPage({ category, onSelectMovie, onBack }) {
  const [items, setItems] = useState([])
  const [nextPage, setNextPage] = useState(1)
  const [hasMore, setHasMore] = useState(true)
  const [isInitialLoading, setIsInitialLoading] = useState(true)
  const [isLoadingMore, setIsLoadingMore] = useState(false)
  const [error, setError] = useState(null)

  const loadingRef = useRef(false)
  const loadedPagesRef = useRef(new Set())
  const seenIdsRef = useRef(new Set())
  const requestSeqRef = useRef(0)
  const sentinelRef = useRef(null)

  const mediaType = category?.mediaType === 'tv' ? 'tv' : 'movie'
  const catalogId = category?.catalog || 'top'
  const genre = category?.genre || null
  const heading = category?.title || (mediaType === 'tv' ? 'Popular TV Shows' : 'Popular Movies')

  const loadPage = useCallback(
    async (targetPage) => {
      if (!targetPage || loadingRef.current || loadedPagesRef.current.has(targetPage)) return
      loadingRef.current = true
      const seq = requestSeqRef.current

      setError(null)
      if (targetPage === 1) {
        setIsInitialLoading(true)
      } else {
        setIsLoadingMore(true)
      }

      try {
        let currentPage = targetPage
        let appendedAny = false
        let pagination = { hasMore: false, nextPage: null }

        // If every card on a non-empty page is filtered out or a duplicate, advance
        // immediately while the backend reports more pages so scrolling never stalls.
        while (currentPage !== null) {
          if (loadedPagesRef.current.has(currentPage)) {
            pagination = { hasMore: false, nextPage: null }
            break
          }

          const data = await getCatalog(mediaType, catalogId, currentPage, genre)
          if (requestSeqRef.current !== seq) return

          if (!data || data.failed) {
            setNextPage(currentPage)
            setError(
              currentPage > 1
                ? 'Could not load more titles. Check your connection and try again.'
                : 'Could not load titles. Check your connection and try again.'
            )
            return
          }

          loadedPagesRef.current.add(currentPage)
          const rawResults = Array.isArray(data.results) ? data.results : []
          pagination = resolvePagination(data, currentPage, rawResults.length)

          const newItems = []
          for (const rawItem of rawResults) {
            const normalized = {
              ...rawItem,
              media_type: mediaType,
            }
            if (!isCatalogItemValid(normalized)) continue
            const key = getCatalogItemKey(normalized)
            if (!key || seenIdsRef.current.has(key)) continue
            seenIdsRef.current.add(key)
            newItems.push({
              ...normalized,
              _exploreKey: key,
            })
          }

          if (newItems.length > 0) {
            setItems((prev) => [...prev, ...newItems])
            appendedAny = true
          }

          setHasMore(pagination.hasMore)
          setNextPage(pagination.nextPage)

          if (appendedAny || !pagination.hasMore || !pagination.nextPage) {
            break
          }
          currentPage = pagination.nextPage
        }
      } catch {
        if (requestSeqRef.current !== seq) return
        setError(
          targetPage > 1
            ? 'Could not load more titles. Check your connection and try again.'
            : 'Could not load titles. Check your connection and try again.'
        )
      } finally {
        if (requestSeqRef.current === seq) {
          loadingRef.current = false
          setIsInitialLoading(false)
          setIsLoadingMore(false)
        }
      }
    },
    [mediaType, catalogId, genre]
  )

  useEffect(() => {
    requestSeqRef.current += 1
    loadingRef.current = false
    loadedPagesRef.current = new Set()
    seenIdsRef.current = new Set()
    setItems([])
    setNextPage(1)
    setHasMore(true)
    setError(null)
    setIsInitialLoading(true)
    setIsLoadingMore(false)
    loadPage(1)
  }, [loadPage])

  useEffect(() => {
    const sentinel = sentinelRef.current
    if (!sentinel || !hasMore || !nextPage || isInitialLoading || error) return

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries[0]?.isIntersecting && !loadingRef.current && hasMore && nextPage) {
          loadPage(nextPage)
        }
      },
      { rootMargin: '400px 0px' }
    )

    observer.observe(sentinel)
    return () => observer.disconnect()
  }, [hasMore, nextPage, isInitialLoading, isLoadingMore, error, loadPage])

  return (
    <section className="explore-catalog-page" aria-label={heading}>
      <div className="explore-catalog-header">
        <div className="explore-catalog-header-left">
          <button type="button" className="btn btn-secondary btn-back-ott" onClick={onBack}>
            <ArrowLeft size={16} />
            <span>Back</span>
          </button>
          <div className="explore-catalog-title-group">
            <h1 className="explore-catalog-title">{heading}</h1>
          </div>
        </div>
      </div>

      {isInitialLoading && items.length === 0 ? (
        <div className="browse-grid explore-catalog-grid">
          {Array.from({ length: 12 }).map((_, idx) => (
            <div key={idx} className="poster-card skeleton-card">
              <div className="skeleton-details">
                <div className="skeleton-line skeleton-title-line" />
                <div className="skeleton-line skeleton-subtitle-line" />
              </div>
            </div>
          ))}
        </div>
      ) : error && items.length === 0 ? (
        <div className="empty-state">
          <div className="empty-icon-wrapper">
            <AlertCircle size={36} color="var(--ember)" />
          </div>
          <h3 className="empty-title">Unable to load {heading}</h3>
          <p className="empty-description">{error}</p>
          <button
            type="button"
            className="button button-primary"
            onClick={() => loadPage(1)}
            style={{ display: 'inline-flex', alignItems: 'center', gap: '8px', marginTop: '12px' }}
          >
            <RefreshCw size={15} /> Retry
          </button>
        </div>
      ) : (
        <>
          <div className="browse-grid explore-catalog-grid">
            {items.map((item) => (
              <MovieCard
                key={item._exploreKey}
                group={{
                  title: item.title,
                  metadata: item,
                  isTmdbCatalogue: true,
                  candidates: [],
                }}
                metadata={item}
                onSelect={onSelectMovie}
              />
            ))}
          </div>

          {isLoadingMore && (
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                gap: '10px',
                padding: '28px 0 12px',
                color: 'var(--text-secondary, rgba(255, 255, 255, 0.7))',
                fontSize: '0.92rem',
              }}
            >
              <Loader2 size={18} className="animate-spin" />
              <span>Loading more...</span>
            </div>
          )}

          {error && items.length > 0 && nextPage && (
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                gap: '12px',
                padding: '20px 16px',
                marginTop: '16px',
                borderRadius: '12px',
                background: 'rgba(255, 255, 255, 0.04)',
                border: '1px solid rgba(255, 255, 255, 0.08)',
                color: 'var(--text-secondary, rgba(255, 255, 255, 0.8))',
                fontSize: '0.9rem',
                flexWrap: 'wrap',
              }}
            >
              <span>{error}</span>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => loadPage(nextPage)}
                style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}
              >
                <RefreshCw size={14} /> Retry
              </button>
            </div>
          )}

          <div ref={sentinelRef} style={{ height: '1px', width: '100%' }} aria-hidden="true" />
        </>
      )}
    </section>
  )
}
