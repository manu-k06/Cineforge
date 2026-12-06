// Copyright (C) 2017-2023 Smart code 203358507
// Adapted from Stremio Web SearchBar for Cineforge (wired to TMDb title search & local history).

import React, { useState, useEffect, useRef, useCallback } from 'react'
import { Search, X, Loader2, Film, Star } from 'lucide-react'
import { searchCatalogTitles } from '../../services/api'
import styles from './SearchBar.module.css'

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

function MatchPoster({ posterUrl, title, className }) {
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    setFailed(false)
  }, [posterUrl])

  if (posterUrl && !failed) {
    return (
      <img
        src={posterUrl}
        alt={title}
        className={className}
        loading="lazy"
        onError={() => setFailed(true)}
      />
    )
  }
  return (
    <div className={className} style={{ display: 'flex', alignItems: 'center', justifyContent: 'center' }} aria-hidden="true">
      <Film size={16} opacity={0.45} />
    </div>
  )
}

export default function SearchBarModal({
  isOpen,
  initialQuery = '',
  onClose,
  onSelectTitle,
  onSubmitSearch,
}) {
  const [query, setQuery] = useState('')
  const [titleMatches, setTitleMatches] = useState([])
  const [isLoadingTitles, setIsLoadingTitles] = useState(false)
  const [searchError, setSearchError] = useState(null)
  const [hasSearched, setHasSearched] = useState(false)
  const [recentSearches, setRecentSearches] = useState(() => loadRecentSearches())
  const inputRef = useRef(null)
  const requestSeqRef = useRef(0)

  const runTitleSearch = useCallback(async (searchText) => {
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
      const data = await searchCatalogTitles(trimmed, 'all', 1)
      if (seq !== requestSeqRef.current) return
      setTitleMatches(Array.isArray(data?.results) ? data.results.slice(0, 10) : [])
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

  useEffect(() => {
    if (isOpen) {
      setRecentSearches(loadRecentSearches())
      if (initialQuery) setQuery(initialQuery)
      setTimeout(() => inputRef.current?.focus(), 60)
    } else {
      setQuery('')
      setTitleMatches([])
      setSearchError(null)
      setHasSearched(false)
    }
  }, [isOpen, initialQuery])

  useEffect(() => {
    if (!isOpen) return
    const handleKeyDown = (e) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [isOpen, onClose])

  useEffect(() => {
    if (!isOpen) return
    const trimmed = query.trim()
    if (trimmed.length < 2) {
      setTitleMatches([])
      setSearchError(null)
      setHasSearched(false)
      return
    }
    const timer = setTimeout(() => runTitleSearch(trimmed), 220)
    return () => clearTimeout(timer)
  }, [isOpen, query, runTitleSearch])

  if (!isOpen) return null

  const handleSubmit = (e) => {
    e?.preventDefault()
    const trimmed = query.trim()
    if (!trimmed) return
    setRecentSearches(saveRecentSearch(trimmed))
    if (onSubmitSearch) {
      onSubmitSearch(trimmed, 'all')
      onClose()
    }
  }

  const handleRecentClick = (term) => {
    setRecentSearches(saveRecentSearch(term))
    if (onSubmitSearch) {
      onSubmitSearch(term, 'all')
      onClose()
    }
  }

  const handleTitleClick = (item) => {
    setRecentSearches(saveRecentSearch(item?.title || query))
    onSelectTitle?.(item)
    onClose()
  }

  const handleClearRecent = () => {
    try {
      localStorage.removeItem(RECENT_SEARCHES_KEY)
    } catch {
      // Ignore storage errors
    }
    setRecentSearches([])
  }

  const showHistory = query.trim().length < 2 && recentSearches.length > 0

  return (
    <div className={styles['search-modal-backdrop']} onClick={onClose} role="dialog" aria-modal="true">
      <div className={styles['search-bar-shell']} onClick={(e) => e.stopPropagation()}>
        <form className={styles['search-bar-container']} onSubmit={handleSubmit}>
          <input
            ref={inputRef}
            type="text"
            className={styles['search-input']}
            placeholder="Search movies and TV shows..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {query && (
            <button
              type="button"
              className={styles['clear-btn']}
              onClick={() => setQuery('')}
              aria-label="Clear search"
            >
              <X size={16} />
            </button>
          )}
          <button type="submit" className={styles['submit-button-container']} aria-label="Search">
            <Search size={20} />
          </button>
        </form>

        {(showHistory || isLoadingTitles || searchError || hasSearched) && (
          <div className={styles['menu-container']}>
            {showHistory && (
              <>
                <div className={styles['title']}>
                  <span className={styles['label']}>Search History</span>
                  <button
                    type="button"
                    className={styles['search-history-clear']}
                    onClick={handleClearRecent}
                  >
                    Clear history
                  </button>
                </div>
                <div className={styles['items']}>
                  {recentSearches.map((item) => (
                    <button
                      key={item}
                      type="button"
                      className={styles['item']}
                      onClick={() => handleRecentClick(item)}
                    >
                      {item}
                    </button>
                  ))}
                </div>
              </>
            )}

            {isLoadingTitles && (
              <div className={styles['item']} style={{ cursor: 'default' }}>
                <Loader2 size={16} className="animate-spin text-ember" />
                <span>Searching titles...</span>
              </div>
            )}

            {!isLoadingTitles && searchError && (
              <div className={styles['item']} style={{ cursor: 'default' }}>
                <span>{searchError}</span>
              </div>
            )}

            {!isLoadingTitles && !searchError && hasSearched && titleMatches.length === 0 && (
              <div className={styles['item']} style={{ cursor: 'default' }}>
                <span>No matching titles found for &ldquo;{query.trim()}&rdquo;.</span>
              </div>
            )}

            {!isLoadingTitles && !searchError && titleMatches.length > 0 && (
              <div className={styles['items']}>
                {titleMatches.map((item) => (
                  <button
                    key={item.id || `${item.media_type}-${item.imdb_id || item.tmdb_id || item.title}`}
                    type="button"
                    className={styles['match-row']}
                    onClick={() => handleTitleClick(item)}
                  >
                    <MatchPoster
                      posterUrl={item.poster_url}
                      title={item.title}
                      className={styles['match-poster']}
                    />
                    <div className={styles['match-info']}>
                      <span className={styles['match-title']}>{item.title}</span>
                      <div className={styles['match-meta']}>
                        <span className={styles['match-badge']}>
                          {item.media_type === 'tv' ? 'TV Series' : 'Movie'}
                        </span>
                        {item.year && <span>{item.year}</span>}
                        {item.rating && Number(item.rating) > 0 && (
                          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3, color: '#ffd700' }}>
                            <Star size={11} fill="currentColor" /> {Number(item.rating).toFixed(1)}
                          </span>
                        )}
                      </div>
                    </div>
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
