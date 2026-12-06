import React, { useState, useEffect, useRef, useCallback } from 'react'
import { Search, X, Loader2, Film, Star, ChevronDown, Check, RefreshCw, Clock } from 'lucide-react'
import { searchTmdbTitles } from '../services/api'

const RECENT_SEARCHES_KEY = 'cineforge_recent_searches'

function loadRecentSearches() {
  try {
    const raw = localStorage.getItem(RECENT_SEARCHES_KEY)
    const parsed = raw ? JSON.parse(raw) : []
    return Array.isArray(parsed) ? parsed.filter((s) => typeof s === 'string' && s.trim()) : []
  } catch {
    return []
  }
}

function saveRecentSearch(term) {
  const clean = (term || '').trim()
  if (!clean) return loadRecentSearches()
  const existing = loadRecentSearches().filter((s) => s.toLowerCase() !== clean.toLowerCase())
  const next = [clean, ...existing].slice(0, 8)
  try {
    localStorage.setItem(RECENT_SEARCHES_KEY, JSON.stringify(next))
  } catch {
    // Ignore storage quota errors
  }
  return next
}

const FILTER_OPTIONS = [
  { id: 'all', label: 'Movies & TV' },
  { id: 'movie', label: 'Movies' },
  { id: 'tv', label: 'TV Shows' },
]

export default function SearchModal({
  isOpen,
  initialQuery = '',
  onClose,
  onSelectTitle,
  onSubmitSearch,
}) {
  const [query, setQuery] = useState('')
  const [selectedFilter, setSelectedFilter] = useState(FILTER_OPTIONS[0])
  const [isFilterOpen, setIsFilterOpen] = useState(false)
  const [titleMatches, setTitleMatches] = useState([])
  const [isLoadingTitles, setIsLoadingTitles] = useState(false)
  const [searchError, setSearchError] = useState(null)
  const [hasSearched, setHasSearched] = useState(false)
  const [recentSearches, setRecentSearches] = useState(() => loadRecentSearches())
  const inputRef = useRef(null)
  const filterRef = useRef(null)
  const requestSeqRef = useRef(0)

  const runTitleSearch = useCallback(async (searchText, filterId) => {
    const trimmed = (searchText || '').trim()
    if (trimmed.length < 2) {
      setTitleMatches([])
      setSearchError(null)
      setHasSearched(false)
      return
    }

    const seq = ++requestSeqRef.current
    setIsLoadingTitles(true)
    setSearchError(null)
    try {
      const data = await searchTmdbTitles(trimmed, filterId, 1)
      if (seq !== requestSeqRef.current) return
      setTitleMatches(Array.isArray(data?.results) ? data.results.slice(0, 12) : [])
      setHasSearched(true)
    } catch (err) {
      if (seq !== requestSeqRef.current) return
      setTitleMatches([])
      setSearchError(err?.message || 'Could not search titles. Please try again.')
      setHasSearched(true)
    } finally {
      if (seq === requestSeqRef.current) {
        setIsLoadingTitles(false)
      }
    }
  }, [])

  // Focus input automatically when modal opens (and populate initialQuery if provided)
  useEffect(() => {
    if (isOpen) {
      if (initialQuery) {
        setQuery(initialQuery)
      }
      setTimeout(() => {
        inputRef.current?.focus()
      }, 80)
    } else {
      setQuery('')
      setTitleMatches([])
      setSearchError(null)
      setHasSearched(false)
      setIsFilterOpen(false)
    }
  }, [isOpen, initialQuery])

  // Close modal on Escape key
  useEffect(() => {
    const handleKeyDown = (e) => {
      if (e.key === 'Escape') {
        if (isFilterOpen) {
          setIsFilterOpen(false)
        } else {
          onClose()
        }
      }
    }
    if (isOpen) {
      window.addEventListener('keydown', handleKeyDown)
    }
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [isOpen, isFilterOpen, onClose])

  // Close filter dropdown on outside click
  useEffect(() => {
    const handleClickOutside = (e) => {
      if (filterRef.current && !filterRef.current.contains(e.target)) {
        setIsFilterOpen(false)
      }
    }
    if (isFilterOpen) {
      document.addEventListener('mousedown', handleClickOutside)
    }
    return () => document.removeEventListener('mousedown', handleClickOutside)
  }, [isFilterOpen])

  // Debounced live TMDb title search
  useEffect(() => {
    if (!isOpen) return
    const trimmed = query.trim()
    if (trimmed.length < 2) {
      setTitleMatches([])
      setSearchError(null)
      setHasSearched(false)
      return
    }

    const timer = setTimeout(() => {
      runTitleSearch(trimmed, selectedFilter.id)
    }, 220)

    return () => clearTimeout(timer)
  }, [isOpen, query, selectedFilter, runTitleSearch])

  if (!isOpen) return null

  const handleSubmit = (e) => {
    e?.preventDefault()
    const trimmed = query.trim()
    if (!trimmed) return
    setRecentSearches(saveRecentSearch(trimmed))
    if (onSubmitSearch) {
      onSubmitSearch(trimmed, selectedFilter.id)
      onClose()
    } else {
      runTitleSearch(trimmed, selectedFilter.id)
    }
  }

  const handleTitleClick = (item) => {
    setRecentSearches(saveRecentSearch(item?.title || query))
    if (onSelectTitle) {
      onSelectTitle(item)
    }
    onClose()
  }

  const handleRecentClick = (recentTerm) => {
    setQuery(recentTerm)
    setRecentSearches(saveRecentSearch(recentTerm))
    if (onSubmitSearch) {
      onSubmitSearch(recentTerm, selectedFilter.id)
      onClose()
    } else {
      runTitleSearch(recentTerm, selectedFilter.id)
    }
  }

  const handleClearRecent = () => {
    try {
      localStorage.removeItem(RECENT_SEARCHES_KEY)
    } catch {
      // Ignore storage errors
    }
    setRecentSearches([])
  }

  return (
    <div className="search-modal-backdrop" onClick={onClose} role="dialog" aria-modal="true">
      <div
        className="search-modal-card"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Modal Header */}
        <div className="search-modal-header">
          <h3 className="search-modal-title">Search titles</h3>
          <button
            type="button"
            className="search-modal-close-btn"
            onClick={onClose}
            aria-label="Close search"
          >
            ✕
          </button>
        </div>

        {/* Input Row */}
        <form className="search-modal-input-row" onSubmit={handleSubmit}>
          <div className="search-modal-input-box">
            <Search size={18} className="search-modal-search-icon" />
            <input
              ref={inputRef}
              type="text"
              className="search-modal-input"
              placeholder="Search movies and TV shows..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            {query && (
              <button
                type="button"
                className="search-modal-clear-btn"
                onClick={() => {
                  setQuery('')
                  setTitleMatches([])
                  setSearchError(null)
                  setHasSearched(false)
                }}
                title="Clear input"
              >
                <X size={15} />
              </button>
            )}
          </div>

          {/* Filter Dropdown Pill */}
          <div className="search-filter-dropdown-wrap" ref={filterRef}>
            <button
              type="button"
              className="search-filter-btn"
              onClick={() => setIsFilterOpen((prev) => !prev)}
              aria-expanded={isFilterOpen}
            >
              <span>{selectedFilter.label}</span>
              <ChevronDown size={14} className={isFilterOpen ? 'rotate-180' : ''} />
            </button>

            {isFilterOpen && (
              <div className="search-filter-menu">
                {FILTER_OPTIONS.map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    className={`search-filter-item ${opt.id === selectedFilter.id ? 'is-active' : ''}`}
                    onClick={() => {
                      setSelectedFilter(opt)
                      setIsFilterOpen(false)
                    }}
                  >
                    <span>{opt.label}</span>
                    {opt.id === selectedFilter.id && <Check size={14} className="text-ember" />}
                  </button>
                ))}
              </div>
            )}
          </div>

          <button type="submit" className="btn btn-primary btn-sm" style={{ flexShrink: 0 }}>
            Search
          </button>
        </form>

        {/* Subtext info */}
        <p className="search-modal-subtext">
          Choose a movie or TV show first, then pick an available release file.
        </p>

        {/* Loading State */}
        {isLoadingTitles && (
          <div className="search-modal-loading">
            <Loader2 size={18} className="animate-spin text-ember" />
            <span>Finding matching titles...</span>
          </div>
        )}

        {/* Error & Retry State */}
        {!isLoadingTitles && searchError && (
          <div className="search-modal-loading" style={{ justifyContent: 'space-between', gap: '12px' }}>
            <span>{searchError}</span>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => runTitleSearch(query, selectedFilter.id)}
              style={{ display: 'inline-flex', alignItems: 'center', gap: '6px', flexShrink: 0 }}
            >
              <RefreshCw size={13} /> Retry
            </button>
          </div>
        )}

        {/* No-Match State */}
        {!isLoadingTitles && !searchError && hasSearched && titleMatches.length === 0 && (
          <div className="search-modal-loading">
            <span>
              No matching movies or TV shows found for &ldquo;{query.trim()}&rdquo;. Try another title or filter.
            </span>
          </div>
        )}

        {/* TMDb Title Matches */}
        {!isLoadingTitles && !searchError && titleMatches.length > 0 && (
          <div className="search-modal-results">
            {titleMatches.map((item) => {
              const typeLabel = item.media_type === 'tv' ? 'TV Series' : 'Movie'
              return (
                <div
                  key={`${item.media_type}-${item.tmdb_id}`}
                  className="search-modal-result-item"
                  onClick={() => handleTitleClick(item)}
                >
                  {item.poster_url ? (
                    <img
                      src={item.poster_url}
                      alt={item.title}
                      className="search-result-poster"
                      loading="lazy"
                    />
                  ) : (
                    <div className="search-result-poster-fallback">
                      <Film size={18} opacity={0.4} />
                    </div>
                  )}
                  <div className="search-result-info">
                    <strong className="search-result-title">{item.title}</strong>
                    <div className="search-result-meta">
                      {item.year && <span>{item.year}</span>}
                      <span className="search-result-badge">{typeLabel}</span>
                      {item.rating && (
                        <span className="search-result-rating">
                          <Star size={11} fill="currentColor" /> {item.rating}
                        </span>
                      )}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="search-result-action-btn"
                    onClick={(e) => {
                      e.stopPropagation()
                      handleTitleClick(item)
                    }}
                  >
                    Find Files
                  </button>
                </div>
              )
            })}
          </div>
        )}

        {/* Recent Searches (when search field is empty) */}
        {!isLoadingTitles && !hasSearched && titleMatches.length === 0 && (
          <div className="search-history-section">
            <div className="search-history-header">
              <span className="search-history-label">
                {recentSearches.length > 0 ? 'Search History' : 'Type a movie or TV show and press Enter'}
              </span>
              {recentSearches.length > 0 && (
                <button
                  type="button"
                  className="search-history-clear"
                  onClick={handleClearRecent}
                >
                  Clear history
                </button>
              )}
            </div>
            {recentSearches.length > 0 && (
              <div className="search-history-list">
                {recentSearches.map((item) => (
                  <button
                    key={item}
                    type="button"
                    className="search-history-row"
                    onClick={() => handleRecentClick(item)}
                  >
                    <Clock size={14} className="search-history-icon" />
                    <span>{item}</span>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  )
}
