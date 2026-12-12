import React, { createContext, useContext, useEffect, useState, useMemo, useRef, useCallback } from 'react'
import { useAuth } from './AuthContext'
import {
  getWatchHistoryApi,
  saveWatchProgressApi,
  deleteWatchHistoryApi,
  clearWatchHistoryApi,
  getWatchlistApi,
  saveWatchlistApi,
  deleteWatchlistApi,
  migrateLocalLibraryApi,
} from '../services/api'
import { isEphemeralStreamUrl } from '../utils/streamUrl'

export { isEphemeralStreamUrl }

const LEGACY_STORAGE_KEYS = {
  HISTORY: 'cineforge_watch_history_v1',
  WATCHLIST: 'cineforge_watchlist_v1',
}

function getStorageKeys(userId) {
  const prefix = userId ? `cineforge_u_${userId}` : 'cineforge_guest'
  return {
    HISTORY: `${prefix}_history_v2`,
    WATCHLIST: `${prefix}_watchlist_v2`,
  }
}

export function sanitizeHistoryItem(item) {
  if (!item || typeof item !== 'object') return item
  // If the stream_url contains ephemeral tunnel domains, or obsolete stream links,
  // clear stream_url so that the application automatically resolves a fresh live link
  if (item.stream_url && isEphemeralStreamUrl(item.stream_url)) {
    return { ...item, stream_url: '' }
  }
  return item
}

export function sanitizeHistoryItems(items) {
  if (!Array.isArray(items)) return []
  return items.map(sanitizeHistoryItem)
}

function cleanupLegacyStorage() {
  try {
    localStorage.removeItem(LEGACY_STORAGE_KEYS.HISTORY)
    localStorage.removeItem(LEGACY_STORAGE_KEYS.WATCHLIST)

    // Clear stale tunnel/ephemeral stream links from all cineforge history keys in localStorage
    // Also perform a one-time sweep of all past saved stream URLs so legacy dead links are refreshed
    const hasSanitizedAll = localStorage.getItem('cineforge_sanitized_stream_urls_v2') === 'true'

    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i)
      if (key && key.startsWith('cineforge_') && key.includes('history')) {
        const raw = localStorage.getItem(key)
        if (raw) {
          try {
            const parsed = JSON.parse(raw)
            if (Array.isArray(parsed)) {
              let changed = false
              const sanitized = parsed.map((item) => {
                if (!item) return item
                // If not yet globally sanitized, or if stream_url is an ephemeral tunnel URL, clear it
                if (item.stream_url && (!hasSanitizedAll || isEphemeralStreamUrl(item.stream_url))) {
                  changed = true
                  return { ...item, stream_url: '' }
                }
                return item
              })
              if (changed) {
                localStorage.setItem(key, JSON.stringify(sanitized))
              }
            }
          } catch (_) {}
        }
      }
    }

    if (!hasSanitizedAll) {
      localStorage.setItem('cineforge_sanitized_stream_urls_v2', 'true')
    }
  } catch (e) {
    // Ignore storage errors
  }
}

const WatchHistoryContext = createContext({
  watchHistory: [],
  continueWatchingList: [],
  watchlist: [],
  updateProgress: () => {},
  removeFromHistory: () => {},
  clearHistory: () => {},
  toggleWatchlist: () => {},
  isInWatchlist: () => false,
  removeFromWatchlist: () => {},
})

function loadLocal(key, fallback = []) {
  try {
    const raw = localStorage.getItem(key)
    if (!raw) return fallback
    const parsed = JSON.parse(raw)
    if (key && key.includes('history')) {
      return sanitizeHistoryItems(parsed)
    }
    return parsed
  } catch (e) {
    console.warn(`Failed to read ${key} from localStorage:`, e)
    return fallback
  }
}

function saveLocal(key, value) {
  try {
    localStorage.setItem(key, JSON.stringify(value))
  } catch (e) {
    console.warn(`Failed to save ${key} to localStorage:`, e)
  }
}

export function WatchHistoryProvider({ children }) {
  const { user } = useAuth()
  const currentUserId = user?.id || null
  const profileKey = currentUserId || 'local'
  const keys = useMemo(() => getStorageKeys(currentUserId), [currentUserId])

  const [watchHistory, setWatchHistory] = useState(() => loadLocal(getStorageKeys(user?.id).HISTORY, []))
  const [watchlist, setWatchlist] = useState(() => loadLocal(getStorageKeys(user?.id).WATCHLIST, []))
  const prevUserIdRef = useRef(currentUserId)

  // React immediately to login / logout / account switch
  useEffect(() => {
    if (prevUserIdRef.current !== currentUserId) {
      prevUserIdRef.current = currentUserId
      setWatchHistory(loadLocal(keys.HISTORY, []))
      setWatchlist(loadLocal(keys.WATCHLIST, []))
    }
  }, [currentUserId, keys])

  // Save to the active user's scoped localStorage cache whenever local state changes
  useEffect(() => {
    saveLocal(keys.HISTORY, watchHistory)
  }, [watchHistory, keys.HISTORY])

  useEffect(() => {
    saveLocal(keys.WATCHLIST, watchlist)
  }, [watchlist, keys.WATCHLIST])

  // One-time migration of existing localStorage history/watchlist into local SQLite,
  // then load authoritative records from the local Rust SQLite service.
  useEffect(() => {
    let isMounted = true

    const syncWithLocalSqlite = async () => {
      try {
        const migratedFlagKey = `cineforge_sqlite_migrated_v1_${profileKey}`
        const alreadyMigrated = localStorage.getItem(migratedFlagKey) === 'true'

        if (!alreadyMigrated) {
          const guestKeys = getStorageKeys(null)
          const profileHist = loadLocal(keys.HISTORY, [])
          const profileWatch = loadLocal(keys.WATCHLIST, [])
          const guestHist = currentUserId ? loadLocal(guestKeys.HISTORY, []) : []
          const guestWatch = currentUserId ? loadLocal(guestKeys.WATCHLIST, []) : []
          const legacyHist = loadLocal(LEGACY_STORAGE_KEYS.HISTORY, [])
          const legacyWatch = loadLocal(LEGACY_STORAGE_KEYS.WATCHLIST, [])

          const combinedHist = sanitizeHistoryItems([
            ...profileHist,
            ...guestHist,
            ...legacyHist,
          ])
          const combinedWatch = [...profileWatch, ...guestWatch, ...legacyWatch]

          const migResult = await migrateLocalLibraryApi(profileKey, combinedHist, combinedWatch)
          if (migResult !== null) {
            localStorage.setItem(migratedFlagKey, 'true')
            if (currentUserId) {
              saveLocal(guestKeys.HISTORY, [])
              saveLocal(guestKeys.WATCHLIST, [])
            }
            cleanupLegacyStorage()
          }
        } else {
          cleanupLegacyStorage()
        }

        const [sqliteHist, sqliteWatch] = await Promise.all([
          getWatchHistoryApi(profileKey),
          getWatchlistApi(profileKey),
        ])

        if (!isMounted) return

        if (Array.isArray(sqliteHist)) {
          const sanitized = sanitizeHistoryItems(sqliteHist)
          setWatchHistory(sanitized)
          saveLocal(keys.HISTORY, sanitized)
        }

        if (Array.isArray(sqliteWatch)) {
          setWatchlist(sqliteWatch)
          saveLocal(keys.WATCHLIST, sqliteWatch)
        }
      } catch (err) {
        console.warn('Local SQLite library sync failed:', err)
      }
    }

    syncWithLocalSqlite()

    return () => {
      isMounted = false
    }
  }, [profileKey, currentUserId, keys.HISTORY, keys.WATCHLIST])

  // Record / Upsert Playback Progress
  const updateProgress = useCallback((item) => {
    if (!item || !item.title) return

    const title = item.title
    const progressSeconds = Math.max(0, item.progress_seconds || 0)
    const durationSeconds = Math.max(0, item.duration_seconds || 0)
    const progressPercent = durationSeconds > 0 ? (progressSeconds / durationSeconds) * 100 : 0
    const isCompleted = item.completed || (progressPercent >= 90 && durationSeconds > 0)

    const updatedRecord = {
      title,
      clean_title: item.clean_title || title,
      year: item.year || null,
      poster_url: item.poster_url || null,
      backdrop_url: item.backdrop_url || null,
      stream_url: isEphemeralStreamUrl(item.stream_url) ? '' : (item.stream_url || ''),
      candidate_title: item.candidate_title || title,
      candidate_id: item.candidate_id || null,
      source_bot: item.source_bot || null,
      start_payload: item.start_payload || null,
      file_size: item.file_size || null,
      quality: item.quality || null,
      progress_seconds: progressSeconds,
      duration_seconds: durationSeconds,
      progress_percent: Math.min(100, Math.round(progressPercent)),
      completed: isCompleted,
      updated_at: new Date().toISOString(),
    }

    setWatchHistory((prev) => {
      const filtered = prev.filter((p) => p.title.toLowerCase() !== title.toLowerCase())
      return [updatedRecord, ...filtered]
    })

    // Persist to local SQLite database
    saveWatchProgressApi(profileKey, updatedRecord).catch((e) =>
      console.warn('Failed to save progress to local SQLite:', e)
    )
  }, [profileKey])

  // Remove single title from Watch History
  const removeFromHistory = useCallback((title) => {
    if (!title) return
    setWatchHistory((prev) => prev.filter((p) => p.title.toLowerCase() !== title.toLowerCase()))

    deleteWatchHistoryApi(profileKey, title).catch((e) =>
      console.warn('Failed to delete history from local SQLite:', e)
    )
  }, [profileKey])

  // Clear entire history
  const clearHistory = useCallback(() => {
    setWatchHistory([])
    saveLocal(keys.HISTORY, [])
    clearWatchHistoryApi(profileKey).catch((e) =>
      console.warn('Failed to clear history in local SQLite:', e)
    )
  }, [keys.HISTORY, profileKey])

  // Check if title is in watchlist
  const isInWatchlist = useCallback((title) => {
    if (!title) return false
    return watchlist.some((item) => item.title.toLowerCase() === title.toLowerCase())
  }, [watchlist])

  // 1-Click Toggle for Watchlist
  const toggleWatchlist = useCallback((movie) => {
    if (!movie || !movie.title) return

    const title = movie.title
    const exists = watchlist.some((item) => item.title.toLowerCase() === title.toLowerCase())

    if (exists) {
      // Remove
      setWatchlist((prev) => prev.filter((item) => item.title.toLowerCase() !== title.toLowerCase()))
      deleteWatchlistApi(profileKey, title).catch((e) =>
        console.warn('Failed to delete from local SQLite watchlist:', e)
      )
    } else {
      // Add
      const newEntry = {
        title,
        clean_title: movie.clean_title || movie.title,
        year: movie.year || null,
        rating: movie.rating || null,
        poster_url: movie.poster_url || null,
        backdrop_url: movie.backdrop_url || null,
        overview: movie.overview || null,
        genres: movie.genres || [],
        created_at: new Date().toISOString(),
      }
      setWatchlist((prev) => [newEntry, ...prev])
      saveWatchlistApi(profileKey, newEntry).catch((e) =>
        console.warn('Failed to add to local SQLite watchlist:', e)
      )
    }
  }, [watchlist, profileKey])

  const removeFromWatchlist = useCallback((title) => {
    if (!title) return
    setWatchlist((prev) => prev.filter((item) => item.title.toLowerCase() !== title.toLowerCase()))
    deleteWatchlistApi(profileKey, title).catch((e) =>
      console.warn('Failed to delete from local SQLite watchlist:', e)
    )
  }, [profileKey])

  // Filter for Continue Watching Rail:
  // Requires at least 15s watched, not finished, and duration < 90%
  const continueWatchingList = useMemo(() => {
    return watchHistory.filter((item) => {
      if (item.completed) return false
      if (!item.progress_seconds || item.progress_seconds < 15) return false
      if (item.duration_seconds > 0) {
        const percent = (item.progress_seconds / item.duration_seconds) * 100
        if (percent >= 90) return false
      }
      return true
    })
  }, [watchHistory])

  const value = useMemo(
    () => ({
      watchHistory,
      continueWatchingList,
      watchlist,
      updateProgress,
      removeFromHistory,
      clearHistory,
      toggleWatchlist,
      isInWatchlist,
      removeFromWatchlist,
    }),
    [
      watchHistory,
      continueWatchingList,
      watchlist,
      updateProgress,
      removeFromHistory,
      clearHistory,
      toggleWatchlist,
      isInWatchlist,
      removeFromWatchlist,
    ]
  )

  return (
    <WatchHistoryContext.Provider value={value}>
      {children}
    </WatchHistoryContext.Provider>
  )
}

export function useWatchHistory() {
  const context = useContext(WatchHistoryContext)
  if (!context) {
    throw new Error('useWatchHistory must be used within a WatchHistoryProvider')
  }
  return context
}
