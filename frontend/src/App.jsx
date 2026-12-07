import React, { useState, useEffect, useRef, useMemo } from 'react'
import { useNavigate, useLocation, useSearchParams } from 'react-router-dom'
import Navbar from './components/Navbar'
import HeroBanner from './components/HeroBanner'
import SearchBar from './components/SearchBar'
import SearchModal from './components/SearchModal'
import './stremio-ui/stremio-theme.css'
import MovieGrid from './components/MovieGrid'
import ExploreCatalogPage from './components/ExploreCatalogPage'
import MaintenanceBanner from './components/MaintenanceBanner'
import { ForcedUpdateScreen, OptionalUpdateBanner } from './components/UpdatePrompt'
import { fetchCloudBootstrap, sendCloudHeartbeat } from './services/cloudApi'
import { evaluateUpdatePolicy } from './utils/semver'
import { getVersion } from '@tauri-apps/api/app'
import { EXPLORE_CATALOGS, createHomeDedupeTracker } from './utils/catalogs'
import SearchBarModal from './stremio-ui/SearchBar/SearchBarModal'
import SearchResults from './stremio-ui/Search/SearchResults'
import Details from './stremio-ui/Details/Details'
import WatchPage from './components/WatchPage'
import AuthModal from './components/AuthModal'
import TelegramGateModal from './components/TelegramGateModal'
import ChannelGateModal from './components/ChannelGateModal'
import AccountCenterModal from './components/AccountCenterModal'
import ContinueWatchingRail from './components/ContinueWatchingRail'
import MovieCard from './components/MovieCard'
import Footer from './components/Footer'
import WindowControls from './components/WindowControls'
import { Bookmark, History, ArrowLeft, Loader2, AlertCircle } from 'lucide-react'
import { useAuth } from './context/AuthContext'
import { useWatchHistory } from './context/WatchHistoryContext'
import {
  searchMovies,
  searchTvShow,
  advanceTvStep,
  pollTvEpisodes,
  deliverTvEpisode,
  retryChannelGate,
  searchCatalogTitles,
  getTitleDetailsMetadata,
  selectCandidate,
  deliverCandidate,
  getBackendHealth,
  getCatalog,
  getTelegramAuthStatus,
  resolveApiBase,
} from './services/api'
import {
  parseMovieMetadata,
  titleToSlug,
  slugToQuery,
  isOttReleased,
  filterMatchingCandidates,
  sanitizeStreamsError,
  sanitizeStreamsWarning,
} from './utils/helpers'
import {
  didTelegramSessionInvalidate,
  didTelegramSessionReconnect,
  extractTelegramSessionSnapshot,
  isCurrentPlaybackGeneration,
} from './utils/streamReconnect'

class WatchErrorBoundary extends React.Component {
  constructor(props) {
    super(props)
    this.state = { hasError: false, errorMessage: '' }
  }

  static getDerivedStateFromError(error) {
    return {
      hasError: true,
      errorMessage: error?.message || 'An unexpected error occurred while rendering the player.',
    }
  }

  componentDidCatch(error, info) {
    console.error('WatchPage render error:', error, info)
  }

  render() {
    if (this.state.hasError) {
      return (
        <div className="stream-resolving-container">
          <div className="watch-nav-header" style={{ position: 'relative', zIndex: 1 }}>
            <button
              className="btn btn-secondary btn-back-ott"
              onClick={() => {
                this.setState({ hasError: false, errorMessage: '' })
                this.props.onBack?.()
              }}
            >
              <ArrowLeft size={18} />
              <span>Back to Browse</span>
            </button>
          </div>
          <div className="stream-resolving-card">
            <AlertCircle size={42} className="text-red mb-2" />
            <h2>Unable to Open Player</h2>
            <p className="text-muted" style={{ marginTop: 8, marginBottom: 18 }}>
              {this.state.errorMessage}
            </p>
            <button
              className="btn btn-primary"
              onClick={() => {
                this.setState({ hasError: false, errorMessage: '' })
                this.props.onBack?.()
              }}
            >
              <ArrowLeft size={16} />
              <span>Back to Browse</span>
            </button>
          </div>
        </div>
      )
    }

    return this.props.children
  }
}

export default function App() {
  const navigate = useNavigate()
  const location = useLocation()
  const [searchParams] = useSearchParams()

  const { user, loading: authLoading, isAuthModalOpen, closeAuthModal, openAuthModal } = useAuth()
  const { continueWatchingList, removeFromHistory, watchlist, watchHistory } = useWatchHistory()

  const homeWatchlistItems = useMemo(() => {
    if (!watchlist.length) return []
    const tracker = createHomeDedupeTracker(continueWatchingList)
    const unique = []
    for (const item of watchlist) {
      if (tracker.isDuplicate(item)) continue
      tracker.claim(item)
      unique.push(item)
    }
    return unique
  }, [continueWatchingList, watchlist])

  const homePriorityItems = useMemo(
    () => [...continueWatchingList, ...homeWatchlistItems],
    [continueWatchingList, homeWatchlistItems]
  )
  const [currentView, setCurrentView] = useState('browse') // 'browse' | 'search' | 'details' | 'watch'
  const [activeTab, setActiveTab] = useState('home')
  const [activeCatalogCategory, setActiveCatalogCategory] = useState(null)
  const [isBackendOnline, setIsBackendOnline] = useState(true)
  const [appVersion, setAppVersion] = useState(null)
  const [cloudBootstrap, setCloudBootstrap] = useState({
    announcements: [],
    maintenance: { enabled: false, message: '', eta: '' },
    settings: {},
  })

  useEffect(() => {
    let active = true
    getVersion()
      .then((ver) => {
        if (active) setAppVersion(ver || '0.1.0')
      })
      .catch(() => {
        if (active) setAppVersion('0.1.0')
      })
    return () => {
      active = false
    }
  }, [])

  const updatePolicy = useMemo(() => {
    if (!appVersion) return { mode: 'none' }
    return evaluateUpdatePolicy(appVersion, cloudBootstrap?.settings?.desktop_config)
  }, [appVersion, cloudBootstrap])

  useEffect(() => {
    let lastFetchedAt = 0
    const loadBootstrap = () => {
      const now = Date.now()
      if (now - lastFetchedAt < 30_000) return
      lastFetchedAt = now
      fetchCloudBootstrap().then((data) => {
        if (data) setCloudBootstrap(data)
      })
    }

    loadBootstrap()
    const handleFocus = () => loadBootstrap()
    window.addEventListener('focus', handleFocus)
    return () => window.removeEventListener('focus', handleFocus)
  }, [])
  const [initialProgressSeconds, setInitialProgressSeconds] = useState(0)
  const [isSearchModalOpen, setIsSearchModalOpen] = useState(false)
  const [searchModalInitialQuery, setSearchModalInitialQuery] = useState('')
  const [isTelegramGateOpen, setIsTelegramGateOpen] = useState(false)
  const [isTelegramConnectOpen, setIsTelegramConnectOpen] = useState(false)
  const pendingPlaybackRef = useRef(null)
  const [selectedTitleMatch, setSelectedTitleMatch] = useState(null)

  // Dedicated Title Results state
  const [titleResultsQuery, setTitleResultsQuery] = useState('')
  const [titleResultsMovies, setTitleResultsMovies] = useState([])
  const [titleResultsSeries, setTitleResultsSeries] = useState([])
  const [isLoadingTitleResults, setIsLoadingTitleResults] = useState(false)
  const [titleResultsError, setTitleResultsError] = useState(null)

  // Dedicated Title Details & Spoty Files state
  const [detailsOriginView, setDetailsOriginView] = useState('browse')
  const [detailsTitle, setDetailsTitle] = useState(null)
  const [detailsMetadata, setDetailsMetadata] = useState(null)
  const [detailsFiles, setDetailsFiles] = useState([])
  const [tvStepState, setTvStepState] = useState(null)
  const [isLoadingDetailsFiles, setIsLoadingDetailsFiles] = useState(false)
  const [detailsFilesError, setDetailsFilesError] = useState(null)
  const [detailsFilesWarning, setDetailsFilesWarning] = useState(null)
  const detailsRequestSeqRef = useRef(0)

  // Preparing / Delivery state (in-window player artwork loading)
  const [isPreparingStream, setIsPreparingStream] = useState(false)
  const deliverySeqRef = useRef(0)
  const telegramSessionRef = useRef({ connected: false, accountKey: null })

  // Direct Stream Routing state (/stream/:slug)
  const [isResolvingStream, setIsResolvingStream] = useState(false)
  const [resolvingError, setResolvingError] = useState(null)
  const [resolvingQuery, setResolvingQuery] = useState('')
  const resolvingSlugRef = useRef(null)

  // Search state
  const [searchQuery, setSearchQuery] = useState('')
  const [rawCandidates, setRawCandidates] = useState([])
  const [groupedCandidates, setGroupedCandidates] = useState([])
  const [metadataEnrichment, setMetadataEnrichment] = useState({})
  const [page, setPage] = useState(1)
  const [totalPages, setTotalPages] = useState(1)
  const [hasNextPage, setHasNextPage] = useState(false)
  const [isSearching, setIsSearching] = useState(false)
  const [searchError, setSearchError] = useState(null)
  const [aiInterpretation, setAiInterpretation] = useState(null)
  const [isCached, setIsCached] = useState(false)

  const desktopActivityState =
    currentView === 'watch'
      ? 'watching'
      : isSearchModalOpen || isLoadingTitleResults || isSearching
        ? 'searching'
        : 'browsing'

  // Lightweight non-blocking cloud presence heartbeat (~60s interval)
  useEffect(() => {
    if (!user?.id) return
    let cancelled = false

    const beat = async (state = desktopActivityState) => {
      if (cancelled) return
      let tgConnected
      try {
        const tg = await getTelegramAuthStatus()
        if (typeof tg?.connected === 'boolean') tgConnected = tg.connected
      } catch {
        // Ignore local Telegram status errors during heartbeat
      }
      if (!cancelled) {
        sendCloudHeartbeat({ activityState: state, telegramConnected: tgConnected })
      }
    }

    beat()
    const timer = setInterval(() => beat(), 60_000)

    const handlePageHide = () => {
      sendCloudHeartbeat({ activityState: 'offline', keepalive: true })
    }
    window.addEventListener('pagehide', handlePageHide)
    window.addEventListener('beforeunload', handlePageHide)

    return () => {
      cancelled = true
      clearInterval(timer)
      window.removeEventListener('pagehide', handlePageHide)
      window.removeEventListener('beforeunload', handlePageHide)
    }
  }, [user?.id, desktopActivityState])

  // Delivery & Cinema Watch state
  const [selectedGroup, setSelectedGroup] = useState(null)
  const [activeMovieGroup, setActiveMovieGroup] = useState(null)
  const [candidateInDelivery, setCandidateInDelivery] = useState(null)
  const [activeCandidate, setActiveCandidate] = useState(null)
  const [deliveryError, setDeliveryError] = useState(null)
  const [channelGate, setChannelGate] = useState(null)
  const [isRetryingChannelGate, setIsRetryingChannelGate] = useState(false)
  const [channelGateRetryError, setChannelGateRetryError] = useState(null)
  const [activeDelivery, setActiveDelivery] = useState(null)

  const searchBarRef = useRef(null)

  // Health check on mount and interval
  useEffect(() => {
    const check = async () => {
      const ok = await getBackendHealth()
      setIsBackendOnline(ok)
    }
    check()
    const interval = setInterval(check, 15000)
    return () => clearInterval(interval)
  }, [])

  // Resolve and deliver candidate directly when user opens /stream/:slug
  const resolveAndStreamSlug = async (slug) => {
    if (!slug) return
    if (resolvingSlugRef.current === slug && isResolvingStream) return
    resolvingSlugRef.current = slug

    const query = slugToQuery(slug)
    setResolvingQuery(query)
    setIsResolvingStream(true)
    setResolvingError(null)

    try {
      // 1. Fast path: if this movie exists in watch history with delivery payload, re-deliver immediately
      const historyItem = watchHistory.find((h) => {
        const itemSlug = titleToSlug(h.clean_title || h.title || '')
        const itemClean = (h.clean_title || h.title || '').toLowerCase()
        return itemSlug === slug || itemClean === query.toLowerCase() || itemClean.includes(query.toLowerCase())
      })

      if (historyItem && (historyItem.start_payload || historyItem.candidate_id)) {
        const cand = {
          title: historyItem.candidate_title || historyItem.title,
          quality: historyItem.quality || '1080P',
          container: historyItem.container || 'mp4',
          candidate_id: historyItem.candidate_id,
          source_bot: historyItem.source_bot,
          start_payload: historyItem.start_payload,
        }
        const grp = {
          title: historyItem.clean_title || historyItem.title,
          metadata: historyItem,
        }
        if (historyItem.progress_seconds > 0) {
          setInitialProgressSeconds(historyItem.progress_seconds)
        }
        await startDelivery(cand, grp)
        return
      }

      // No valid watch-history entry: never silently stream an arbitrary first result.
      // Route the user through title-first selection in SearchModal.
      setIsResolvingStream(false)
      resolvingSlugRef.current = null
      setSearchModalInitialQuery(query)
      setIsSearchModalOpen(true)
      navigate('/', { replace: true })
    } catch (err) {
      console.error('Failed to resolve stream for slug:', err)
      setResolvingError(err.message || `Could not connect to stream for "${query}".`)
    } finally {
      setIsResolvingStream(false)
      resolvingSlugRef.current = null
    }
  }

  // Synchronize browser URL route changes with active views & tabs
  useEffect(() => {
    const path = location.pathname.toLowerCase()

    if (path.startsWith('/stream/')) {
      const slug = path.replace('/stream/', '').replace(/\/$/, '')
      if (!slug) {
        navigate('/', { replace: true })
        return
      }

      setCurrentView('watch')

      // Check if current active delivery matches this slug
      const currentActiveTitle = activeMovieGroup?.title || activeCandidate?.title || activeDelivery?.candidate_title || ''
      const currentSlug = titleToSlug(currentActiveTitle)

      if (!activeDelivery || currentSlug !== slug) {
        resolveAndStreamSlug(slug)
      }
    } else if (path === '/login') {
      openAuthModal('signin')
    } else if (path === '/signup') {
      openAuthModal('signup')
    } else {
      // Browse view routes
      setCurrentView('browse')
      setIsResolvingStream(false)
      setResolvingError(null)

      if (path === '/movies') {
        setActiveTab('movies')
        setActiveCatalogCategory((prev) =>
          prev?.id === 'popular-movies' ? prev : EXPLORE_CATALOGS['popular-movies']
        )
      } else if (path === '/series' || path === '/shows') {
        setActiveTab('shows')
        setActiveCatalogCategory((prev) =>
          prev?.id === 'popular-tv-shows' ? prev : EXPLORE_CATALOGS['popular-tv-shows']
        )
      } else if (path.startsWith('/explore/')) {
        const exploreId = path.replace('/explore/', '')
        const matchedCatalog = EXPLORE_CATALOGS[exploreId]
        if (matchedCatalog) {
          setActiveCatalogCategory(matchedCatalog)
          setActiveTab('explore')
        } else {
          setActiveCatalogCategory(null)
          navigate('/')
        }
      } else if (path === '/watchlist') {
        setActiveCatalogCategory(null)
        setActiveTab('watchlist')
      } else if (path === '/history') {
        setActiveCatalogCategory(null)
        setActiveTab('history')
      } else if (path === '/' || path === '') {
        setActiveCatalogCategory(null)
        setActiveTab('home')
      }
    }
  }, [location.pathname])

  // Handle activeTab changes (Home, Movies, Shows, Explore, Featured)
  useEffect(() => {
    if (
      activeTab === 'home' ||
      activeTab === 'movies' ||
      activeTab === 'shows' ||
      activeTab === 'explore'
    ) {
      setSearchQuery('')
      setSelectedTitleMatch(null)
      setSearchError(null)
      setRawCandidates([])
      setGroupedCandidates([])
    } else if (activeTab === 'featured' || activeTab === 'trending') {
      setIsSearching(true)
      Promise.all([
        getCatalog('movie', 'imdbRating', 1),
        getCatalog('tv', 'imdbRating', 1),
      ])
        .then(([moviesRes, tvRes]) => {
          const results = [
            ...(moviesRes?.results || []).map((m) => ({ ...m, media_type: 'movie' })),
            ...(tvRes?.results || []).map((m) => ({ ...m, media_type: 'tv' })),
          ]
          if (results.length > 0) {
            const releasedMovies = results.filter((m) => isOttReleased(m))
            const enrichment = {}
            const groups = releasedMovies.map((m) => {
              const normalizedMeta = { ...m, media_type: m.media_type || 'movie' }
              enrichment[normalizedMeta.title] = normalizedMeta
              return {
                title: normalizedMeta.title,
                metadata: normalizedMeta,
                isTmdbCatalogue: true,
                candidates: [],
              }
            })
            setMetadataEnrichment(enrichment)
            setGroupedCandidates(groups)
            setRawCandidates(groups.flatMap((g) => g.candidates))
            setSearchQuery('Featured Titles')
          }
        })
        .catch((e) => console.error('Failed to load catalogue:', e))
        .finally(() => setIsSearching(false))
    }
  }, [activeTab])

  // Fallback helper to group candidates by title if not grouped by backend
  const fallbackGroupCandidates = (candidates) => {
    const groups = new Map()

    candidates.forEach((cand) => {
      const meta = parseMovieMetadata(cand.title, cand.display_text || cand.size || '')
      const key = meta.cleanTitle.toLowerCase()

      if (!groups.has(key)) {
        groups.set(key, {
          title: meta.cleanTitle,
          candidates: [],
        })
      }
      groups.get(key).candidates.push(cand)
    })

    return Array.from(groups.values())
  }

  // Search executor (called after user selects a TMDb title)
  const handleSearch = async (query, pageNum = 1, titleMatch = selectedTitleMatch, useAi = true) => {
    if (!query.trim()) return

    // If on watch page, switch back to browse
    if (currentView === 'watch') {
      setCurrentView('browse')
    }

    setIsSearching(true)
    setSearchError(null)
    setSearchQuery(query)
    setPage(pageNum)

    try {
      const data = await searchMovies(query, pageNum, useAi)
      if (data.channel_access || data.channel_requirement) {
        const gateObj = data.channel_access || {
          status: 'channel_access_required',
          channels: data.channel_requirement?.channel_username
            ? [
                {
                  title: `@${data.channel_requirement.channel_username}`,
                  username: `@${data.channel_requirement.channel_username}`,
                  telegram_url: `https://t.me/${data.channel_requirement.channel_username}`,
                  state: 'channel_access_required',
                  approval_required: false,
                },
              ]
            : [],
          retry_available: true,
          approval_required: false,
          message: 'Join the required Telegram channel to continue.',
        }
        setChannelGateRetryError(null)
        setChannelGate({
          stage: 'movie_search',
          gate: gateObj,
          retryAction: () => handleSearch(query, pageNum, useAi, titleMatch),
        })
      }
      const candidates = data.candidates || []
      setRawCandidates(candidates)
      setAiInterpretation(data.ai_interpretation || null)
      setIsCached(Boolean(data.is_cached))

      if (titleMatch) {
        setMetadataEnrichment({
          ...(data.metadata_enrichment || {}),
          [titleMatch.title]: titleMatch,
        })
        if (candidates.length > 0) {
          setGroupedCandidates([
            {
              title: titleMatch.title,
              metadata: titleMatch,
              candidates,
            },
          ])
        } else {
          setGroupedCandidates([])
        }
      } else {
        setMetadataEnrichment(data.metadata_enrichment || {})
        if (data.title_groups && Object.keys(data.title_groups).length > 0) {
          const groups = Object.entries(data.title_groups).map(([title, cands]) => ({
            title,
            candidates: cands,
          }))
          setGroupedCandidates(groups)
        } else {
          setGroupedCandidates(fallbackGroupCandidates(candidates))
        }
      }

      if (data.pagination) {
        setTotalPages(data.pagination.total_pages || 1)
        setHasNextPage(Boolean(data.pagination.has_next))
      } else {
        setTotalPages(1)
        setHasNextPage(false)
      }
    } catch (err) {
      console.error('Search failed:', err)
      setSearchError(err.message || 'Failed to search Telegram bot')
      setRawCandidates([])
      setGroupedCandidates([])
    } finally {
      setIsSearching(false)
    }
  }

  // Submit search -> open dedicated Title Results page (no Spoty or delivery calls)
  const handleSubmitSearch = async (query, filterId = 'all') => {
    const clean = (query || '').trim()
    if (!clean) return

    setTitleResultsQuery(clean)
    setCurrentView('search')
    setIsLoadingTitleResults(true)
    setTitleResultsError(null)
    window.scrollTo({ top: 0, behavior: 'smooth' })
    if (user?.id) {
      sendCloudHeartbeat({ activityState: 'searching', event: 'search' })
    }

    try {
      const data = await searchCatalogTitles(clean, filterId, 1)
      const results = Array.isArray(data?.results) ? data.results : []
      setTitleResultsMovies(results.filter((r) => r.media_type !== 'tv'))
      setTitleResultsSeries(results.filter((r) => r.media_type === 'tv'))
    } catch (err) {
      setTitleResultsMovies([])
      setTitleResultsSeries([])
      setTitleResultsError(err?.message || 'Could not search titles. Please try again.')
    } finally {
      setIsLoadingTitleResults(false)
    }
  }

  const runTvEpisodePolling = async (tvSessionId, seq) => {
    for (let i = 0; i < 40; i++) {
      await new Promise((r) => setTimeout(r, 500))
      if (seq !== detailsRequestSeqRef.current) return
      try {
        const res = await pollTvEpisodes(tvSessionId)
        if (seq !== detailsRequestSeqRef.current) return
        if (Array.isArray(res?.episodes) && res.episodes.length > 0) {
          setDetailsFiles((prev) => {
            const seen = new Set(prev.map((p) => p.candidate_id))
            const next = [...prev]
            for (const ep of res.episodes) {
              if (!seen.has(ep.candidate_id)) {
                seen.add(ep.candidate_id)
                next.push(ep)
              }
            }
            return next
          })
        }
        setTvStepState((prev) =>
          prev && prev.tv_session_id === tvSessionId
            ? {
                ...prev,
                episodes_pending: Boolean(res?.episodes_pending),
                episodes_partial: Boolean(res?.episodes_partial),
              }
            : prev
        )
        if (res?.channel_access || (res?.channel_requirement && (!res?.episodes || res.episodes.length === 0))) {
          setChannelGateRetryError(null)
          setChannelGate({
            stage: 'tv_episodes',
            gate: res.channel_access || {
              status: 'channel_access_required',
              channels: [],
              retry_available: true,
              approval_required: false,
              message: 'Join the required Telegram channel to continue.',
            },
            retryAction: () => runTvEpisodePolling(tvSessionId, seq),
          })
          break
        }
        if (!res?.episodes_pending) break
      } catch {
        break
      }
    }
  }

  const handleSelectTvOption = async (option) => {
    if (!tvStepState?.tv_session_id || !option?.callback_data) return
    const seq = detailsRequestSeqRef.current
    setIsLoadingDetailsFiles(true)
    setDetailsFilesError(null)
    try {
      const res = await advanceTvStep(
        tvStepState.tv_session_id,
        tvStepState.step_message_id,
        option.callback_data
      )
      if (seq !== detailsRequestSeqRef.current) return
      setTvStepState(res)
      if (
        res?.channel_access ||
        (res?.channel_requirement && (!res?.episodes || res.episodes.length === 0))
      ) {
        console.warn('[AvailableStreams] TV channel access required', {
          title: detailsTitle?.title,
        })
        setChannelGateRetryError(null)
        setChannelGate({
          stage: 'tv_step',
          gate: res.channel_access || {
            status: 'channel_access_required',
            channels: [],
            retry_available: true,
            approval_required: false,
            message: 'Join the required Telegram channel to continue.',
          },
          retryAction: () => handleSelectTvOption(option),
        })
        setDetailsFilesError(
          sanitizeStreamsError('channel_requirement', detailsTitle?.title)
        )
      } else if (res?.step === 'episodes') {
        const eps = Array.isArray(res.episodes) ? res.episodes : []
        setDetailsFiles(eps)
        if (res.episodes_pending && !(res.options?.length > 0 && eps.length === 0)) {
          runTvEpisodePolling(res.tv_session_id, seq)
        }
      }
    } catch (err) {
      if (seq !== detailsRequestSeqRef.current) return
      console.warn('[AvailableStreams] advanceTvStep failed:', err?.message || err)
      setDetailsFilesError(sanitizeStreamsError(err?.message, detailsTitle?.title))
    } finally {
      if (seq === detailsRequestSeqRef.current) {
        setIsLoadingDetailsFiles(false)
      }
    }
  }

  // Open Title Details page for a chosen title and fetch its files (TV bot vs Movie bot)
  const loadDetailsFiles = async (titleObj, seq) => {
    setIsLoadingDetailsFiles(true)
    setDetailsFilesError(null)
    setDetailsFilesWarning(null)
    setTvStepState(null)

    try {
      const tgStatus = await getTelegramAuthStatus()
      if (seq !== detailsRequestSeqRef.current) return
      if (!tgStatus?.connected) {
        setDetailsFiles([])
        setDetailsFilesError('connect_telegram')
        setIsLoadingDetailsFiles(false)
        return
      }
    } catch {
      if (seq !== detailsRequestSeqRef.current) return
      setDetailsFiles([])
      setDetailsFilesError('connect_telegram')
      setIsLoadingDetailsFiles(false)
      return
    }

    if (titleObj.media_type === 'tv') {
      try {
        const tvData = await searchTvShow(titleObj.title, titleObj.year, titleObj.media_type)
        if (seq !== detailsRequestSeqRef.current) return
        setTvStepState(tvData)
        if (tvData?.channel_access || tvData?.channel_requirement) {
          setChannelGateRetryError(null)
          setChannelGate({
            stage: 'tv_search',
            gate: tvData.channel_access || {
              status: 'channel_access_required',
              channels: [],
              retry_available: true,
              approval_required: false,
              message: 'Join the required Telegram channel to continue.',
            },
            retryAction: () => loadDetailsFiles(titleObj, seq),
          })
          setDetailsFiles([])
        } else if (tvData?.step === 'episodes') {
          setDetailsFiles(Array.isArray(tvData.episodes) ? tvData.episodes : [])
          if (tvData.episodes_pending) {
            runTvEpisodePolling(tvData.tv_session_id, seq)
          }
        } else {
          setDetailsFiles([])
        }
      } catch (err) {
        if (seq !== detailsRequestSeqRef.current) return
        console.warn('[AvailableStreams] searchTvShow failed:', err?.message || err)
        setDetailsFiles([])
        setDetailsFilesError(sanitizeStreamsError(err?.message, titleObj.title))
      } finally {
        if (seq === detailsRequestSeqRef.current) {
          setIsLoadingDetailsFiles(false)
        }
      }
      return
    }

    const spotyQuery = titleObj.year
      ? `${titleObj.title} ${titleObj.year}`
      : titleObj.title
    try {
      const data = await searchMovies(spotyQuery, 1, true)
      if (seq !== detailsRequestSeqRef.current) return
      const candidates = data?.candidates || []
      const filtered = filterMatchingCandidates(candidates, titleObj)
      console.info('[DetailsStreams] search_counts', {
        raw_count: candidates.length,
        filtered_count: filtered.length,
        has_channel_req: Boolean(data?.channel_requirement),
        has_error: Boolean(data?.error),
      })
      setDetailsFiles(filtered)
      if (data?.error && filtered.length > 0) {
        console.warn('[AvailableStreams] partial search warning:', data.error)
        setDetailsFilesWarning(sanitizeStreamsWarning(data.error))
      } else if (data?.error) {
        console.warn('[AvailableStreams] search error:', data.error)
        setDetailsFilesError(sanitizeStreamsError(data.error, titleObj.title))
      } else if (filtered.length === 0 && (data?.channel_access || data?.channel_requirement)) {
        console.warn('[AvailableStreams] movie channel access required', {
          title: titleObj.title,
        })
        setChannelGateRetryError(null)
        setChannelGate({
          stage: 'movie_search',
          gate: data.channel_access || {
            status: 'channel_access_required',
            channels: [],
            retry_available: true,
            approval_required: false,
            message: 'Join the required Telegram channel to continue.',
          },
          retryAction: () => loadDetailsFiles(titleObj, seq),
        })
        setDetailsFilesError(
          sanitizeStreamsError('channel_requirement', titleObj.title)
        )
      }
    } catch (err) {
      if (seq !== detailsRequestSeqRef.current) return
      console.warn('[AvailableStreams] loadDetailsFiles failed:', err?.message || err)
      setDetailsFiles([])
      setDetailsFilesError(sanitizeStreamsError(err?.message, titleObj.title))
    } finally {
      if (seq === detailsRequestSeqRef.current) {
        setIsLoadingDetailsFiles(false)
      }
    }
  }

  const openTitleDetails = (titleObj, origin = 'browse') => {
    if (!titleObj?.title) return
    const seq = ++detailsRequestSeqRef.current
    setChannelGate(null)
    setChannelGateRetryError(null)
    setIsRetryingChannelGate(false)
    setDetailsOriginView(origin)
    setDetailsTitle(titleObj)
    setDetailsMetadata(null)
    setDetailsFiles([])
    setDetailsFilesError(null)
    setDeliveryError(null)
    setSelectedTitleMatch(titleObj)
    setCurrentView('details')
    window.scrollTo({ top: 0, behavior: 'smooth' })

    getTitleDetailsMetadata(titleObj)
      .then((data) => {
        if (seq !== detailsRequestSeqRef.current) return
        if (data && data.source !== 'fallback') {
          setDetailsMetadata(data)
        }
      })
      .catch(() => {})

    loadDetailsFiles(titleObj, seq)
  }

  // User selected a real TMDb title match from SearchModal -> open Title Details
  const handleSelectTmdbTitle = (titleMatch, origin = 'search') => {
    if (!titleMatch || !titleMatch.title) return
    openTitleDetails(titleMatch, origin)
  }

  // Handle movie selection from Home / Watchlist grid -> open unified Title Details
  const handleSelectMovie = (group) => {
    const meta = group?.metadata || {}
    const titleObj = {
      ...meta,
      title: meta.title || group?.title,
      year: meta.year || group?.year || null,
      media_type: meta.media_type || 'movie',
    }
    if (titleObj.title) {
      openTitleDetails(titleObj, 'browse')
    }
  }

  // Resume playback from Continue Watching rail
  const handleResumeFromRail = async (item) => {
    const resumeSeconds = item.progress_seconds || 0
    setInitialProgressSeconds(resumeSeconds)

    const rawTitle = item.clean_title || item.title
    const slug = titleToSlug(rawTitle)

    const resumedTitle = item.clean_title || item.title
    const resumedMeta = {
      ...item,
      title: resumedTitle,
      year: item.year || null,
      poster_url: item.poster_url || null,
      backdrop_url: item.backdrop_url || null,
      logo_url: item.logo_url || null,
      media_type: item.media_type || 'movie',
    }

    // Clear any stale Details-page state from a previously viewed title so
    // WatchPage never inherits another movie's title, backdrop, or logo.
    setDetailsTitle(null)
    setDetailsMetadata(null)
    setDetailsFiles([])
    setDetailsFilesError(null)
    setDetailsFilesWarning(null)
    setTvStepState(null)

    if (item.stream_url) {
      let resolvedStreamUrl = item.stream_url
      try {
        const apiBase = await resolveApiBase()
        if (apiBase) {
          if (item.stream_url.startsWith('/')) {
            resolvedStreamUrl = `${apiBase.replace(/\/$/, '')}${item.stream_url}`
          } else {
            const streamObj = new URL(item.stream_url)
            const apiObj = new URL(apiBase)
            // If the hostname differs (e.g. rotated Cloudflare tunnel), re-anchor origin!
            if (
              streamObj.origin !== apiObj.origin &&
              (streamObj.pathname.includes('/stream') || streamObj.pathname.includes('/watch') || streamObj.pathname.includes('/download'))
            ) {
              resolvedStreamUrl = `${apiObj.origin}${streamObj.pathname}${streamObj.search}`
            }
          }
        }
      } catch (e) {
        console.warn('Could not re-anchor stream URL:', e)
      }

      const cand = {
        title: item.candidate_title || item.title,
        quality: item.quality || '1080P',
        container: item.container || 'mp4',
        candidate_id: item.candidate_id,
        source_bot: item.source_bot,
        start_payload: item.start_payload,
      }

      setActiveCandidate(cand)
      setActiveDelivery({
        stream_url: resolvedStreamUrl,
        candidate_title: item.candidate_title || item.title,
        file_name: item.candidate_title || item.title,
        watch_url: resolvedStreamUrl,
        file_size: item.file_size || null,
        candidate_id: item.candidate_id,
        source_bot: item.source_bot,
        start_payload: item.start_payload,
      })
      setActiveMovieGroup({
        title: resumedTitle,
        metadata: resumedMeta,
      })
      setCurrentView('watch')
      if (slug) {
        navigate(`/stream/${slug}`)
      }
      window.scrollTo({ top: 0, behavior: 'smooth' })
    } else if (item.start_payload || item.candidate_id) {
      // Stream URL was cleared/ephemeral; re-deliver directly using saved start_payload!
      const cand = {
        title: item.candidate_title || item.title,
        quality: item.quality || '1080P',
        container: item.container || 'mp4',
        candidate_id: item.candidate_id,
        source_bot: item.source_bot,
        start_payload: item.start_payload,
      }
      const group = {
        title: resumedTitle,
        metadata: resumedMeta,
        candidates: [cand],
      }
      startDelivery(cand, group)
    } else {
      if (slug) {
        navigate(`/stream/${slug}`)
      } else {
        handleSearch(rawTitle, 1)
      }
    }
  }

  // Auto-reconnect stream if session is expired or tunnel rotated
  const handleReconnectStream = async (cand, grp, resumeTime = null) => {
    if (resumeTime !== null && resumeTime > 0) {
      setInitialProgressSeconds(resumeTime)
    }
    const targetCandidate = cand || activeCandidate
    const targetGroup = grp || activeMovieGroup

    let payload = targetCandidate?.start_payload
    let candidateId = targetCandidate?.candidate_id
    let sourceBot = targetCandidate?.source_bot

    // If candidate lacks start_payload in memory, recover it from watchHistory
    if (!payload && !candidateId) {
      const titleToFind = (targetGroup?.title || targetCandidate?.title || activeDelivery?.candidate_title || '').toLowerCase()
      const histItem = watchHistory.find((h) => {
        const t = (h.clean_title || h.title || '').toLowerCase()
        return t === titleToFind || titleToFind.includes(t) || t.includes(titleToFind)
      })
      if (histItem) {
        payload = histItem.start_payload
        candidateId = histItem.candidate_id
        sourceBot = histItem.source_bot
      }
    }

    if (payload || candidateId) {
      const refreshedCandidate = {
        ...(targetCandidate || {}),
        title: targetCandidate?.title || targetGroup?.title || 'movie',
        candidate_id: candidateId,
        source_bot: sourceBot || 'Spoty_xbot',
        start_payload: payload,
      }
      await startDelivery(refreshedCandidate, targetGroup)
    } else {
      const rawTitle = targetGroup?.title || targetCandidate?.title || activeDelivery?.candidate_title
      if (rawTitle) {
        const cleanQuery = parseMovieMetadata(rawTitle).cleanTitle || rawTitle
        setCurrentView('browse')
        handleSearch(cleanQuery, 1)
      }
    }
  }

  // Start the stream delivery pipeline inside the player window (no delivery popup)
  const startDelivery = async (candidate, group = null) => {
    if (!user) {
      openAuthModal('signin')
      return
    }

    try {
      const tgStatus = await getTelegramAuthStatus()
      if (!tgStatus?.connected) {
        pendingPlaybackRef.current = { candidate, group }
        setIsTelegramGateOpen(true)
        return
      }
    } catch {
      pendingPlaybackRef.current = { candidate, group }
      setIsTelegramGateOpen(true)
      return
    }

    const seq = ++deliverySeqRef.current
    setSelectedGroup(null)
    setCandidateInDelivery(null)
    setDeliveryError(null)
    if (group) {
      setActiveMovieGroup(group)
    } else if (detailsTitle) {
      setActiveMovieGroup({
        title: detailsTitle.title,
        metadata: detailsMetadata || detailsTitle,
        candidates: detailsFiles,
      })
    }
    setActiveCandidate(candidate)
    setActiveDelivery(null)
    setIsPreparingStream(true)
    setCurrentView('watch')
    window.scrollTo({ top: 0, behavior: 'smooth' })

    try {
      let result
      if (
        detailsTitle?.media_type === 'tv' &&
        tvStepState?.tv_session_id &&
        candidate?.candidate_id
      ) {
        result = await deliverTvEpisode(tvStepState.tv_session_id, candidate.candidate_id)
      } else {
        await selectCandidate(candidate)
        result = await deliverCandidate(candidate)
      }
      if (seq !== deliverySeqRef.current) return
      if (!result.candidate_title) {
        result.candidate_title = candidate.title
      }
      setActiveDelivery(result)
      setIsPreparingStream(false)
    } catch (err) {
      console.error('Delivery pipeline failed:', err)
      if (seq !== deliverySeqRef.current) return
      setIsPreparingStream(false)
      setActiveDelivery(null)
      if (err?.channelAccess || err?.channel_requirement) {
        setChannelGateRetryError(null)
        setChannelGate({
          stage: 'delivery',
          gate: err.channelAccess || {
            status: 'channel_access_required',
            channels: [],
            retry_available: true,
            approval_required: false,
            message: 'Join the required Telegram channel to continue.',
          },
          candidate,
          group,
          retryAction: () => startDelivery(candidate, group),
        })
      } else {
        setDeliveryError('Stream generation failed. Please choose another file.')
      }
      setCurrentView(detailsTitle ? 'details' : 'browse')
    }
  }

  // Hero Quick Play -> open Title Details for featured title
  const handleHeroQuickPlay = (titleOrMovie) => {
    if (titleOrMovie && typeof titleOrMovie === 'object' && titleOrMovie.title) {
      openTitleDetails(titleOrMovie, 'browse')
    } else {
      setSearchModalInitialQuery(typeof titleOrMovie === 'string' ? titleOrMovie : '')
      setIsSearchModalOpen(true)
    }
  }

  // Back from Cinema Watch page -> return to the same Title Details & file list
  const handleBackFromWatch = () => {
    deliverySeqRef.current += 1
    setIsPreparingStream(false)
    setActiveDelivery(null)
    setInitialProgressSeconds(0)
    setIsResolvingStream(false)
    setResolvingError(null)
    setCurrentView(detailsTitle ? 'details' : 'browse')
  }

  // Exit WatchPage cleanly to Home/Browse whenever Telegram disconnects, switches accounts,
  // or reconnects during playback. Never auto-redelivers or reuses stale Rust stream URLs.
  const resetWatchToHomeOnTelegramChange = () => {
    deliverySeqRef.current += 1
    detailsRequestSeqRef.current += 1
    pendingPlaybackRef.current = null
    setIsPreparingStream(false)
    setActiveDelivery(null)
    setActiveCandidate(null)
    setActiveMovieGroup(null)
    setSelectedGroup(null)
    setCandidateInDelivery(null)
    setDeliveryError(null)
    setChannelGate(null)
    setChannelGateRetryError(null)
    setIsRetryingChannelGate(false)
    setInitialProgressSeconds(0)
    setIsResolvingStream(false)
    setResolvingError(null)
    setDetailsTitle(null)
    setDetailsMetadata(null)
    setDetailsFiles([])
    setTvStepState(null)
    setCurrentView('browse')
  }

  // Monitor Telegram disconnect / account-switch / reconnect events to exit WatchPage cleanly
  useEffect(() => {
    let disposed = false

    const syncTelegramSession = async (overrideStatus = null) => {
      let statusPayload = overrideStatus
      if (!statusPayload) {
        try {
          statusPayload = await getTelegramAuthStatus()
        } catch {
          return
        }
      }
      if (disposed) return

      const nextSnapshot = extractTelegramSessionSnapshot(statusPayload)
      const prevSnapshot = telegramSessionRef.current
      telegramSessionRef.current = nextSnapshot

      const sessionChanged =
        didTelegramSessionInvalidate(prevSnapshot, nextSnapshot) ||
        didTelegramSessionReconnect(prevSnapshot, nextSnapshot)

      if (sessionChanged && (currentView === 'watch' || activeDelivery || isPreparingStream)) {
        resetWatchToHomeOnTelegramChange()
      }
    }

    const onSessionChanged = (event) => {
      syncTelegramSession(event?.detail || null)
    }
    const onOwnerSynced = () => {
      syncTelegramSession(null)
    }

    syncTelegramSession(null)
    window.addEventListener('cineforge-telegram-session-changed', onSessionChanged)
    window.addEventListener('cineforge-telegram-owner-synced', onOwnerSynced)
    window.addEventListener('focus', onOwnerSynced)
    return () => {
      disposed = true
      window.removeEventListener('cineforge-telegram-session-changed', onSessionChanged)
      window.removeEventListener('cineforge-telegram-owner-synced', onOwnerSynced)
      window.removeEventListener('focus', onOwnerSynced)
    }
  })

  // Global '/' keyboard shortcut to open search modal
  useEffect(() => {
    const handleGlobalKey = (e) => {
      if (e.key === '/' && !['INPUT', 'TEXTAREA'].includes(document.activeElement?.tagName)) {
        e.preventDefault()
        setIsSearchModalOpen(true)
      }
    }
    window.addEventListener('keydown', handleGlobalKey)
    return () => window.removeEventListener('keydown', handleGlobalKey)
  }, [])

  if (updatePolicy.mode === 'required') {
    return <ForcedUpdateScreen policy={updatePolicy} />
  }

  if (authLoading) {
    return (
      <div
        className="app-container"
        style={{
          minHeight: '100vh',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          background: '#07080b',
        }}
      >
        <Loader2 size={28} className="animate-spin" style={{ color: '#9f3038' }} />
      </div>
    )
  }

  if (!user) {
    return (
      <div className="app-container auth-required-shell">
        <div className="auth-required-titlebar" data-tauri-drag-region>
          <span className="auth-required-title" data-tauri-drag-region>Cineforge</span>
          <WindowControls />
        </div>
        <AuthModal isOpen={true} onClose={() => {}} required={true} />
      </div>
    )
  }

  return (
    <div className={`app-container ${currentView === 'watch' ? 'app-watch-mode' : ''}`}>
      {updatePolicy.mode === 'optional' && <OptionalUpdateBanner policy={updatePolicy} />}
      {/* StreamVibe Navigation Header (hidden in dedicated full-window player screen) */}
      {currentView !== 'watch' && (
        <Navbar
          onSearchClick={() => setIsSearchModalOpen(true)}
          isBackendOnline={isBackendOnline}
          activeTab={activeTab}
          announcements={cloudBootstrap.announcements}
          setActiveTab={(tab) => {
            setActiveTab(tab)
            setCurrentView('browse')
            if (tab === 'home') {
              setSearchQuery('')
              setRawCandidates([])
              setGroupedCandidates([])
              setAiInterpretation(null)
              setIsCached(false)
            }
          }}
        />
      )}

      <main className={`main-content ${currentView === 'watch' ? 'watch-fullscreen-shell' : ''}`}>
        {/* Dedicated OTT Cinema Watch Page, Title Results, Title Details, or Browse */}
        {currentView === 'watch' ? (
          (activeDelivery || isPreparingStream) && !isResolvingStream ? (
            <WatchErrorBoundary
              key={activeDelivery?.stream_url || activeCandidate?.candidate_id || 'watch'}
              onBack={handleBackFromWatch}
            >
              <WatchPage
                delivery={activeDelivery}
                candidate={activeCandidate}
                group={activeMovieGroup}
                initialMetadata={activeMovieGroup?.metadata || detailsMetadata || detailsTitle}
                isPreparingStream={isPreparingStream}
                initialProgressSeconds={initialProgressSeconds}
                onBack={handleBackFromWatch}
                onSwitchVersion={(ver) => startDelivery(ver, activeMovieGroup)}
                onReconnectStream={handleReconnectStream}
              />
            </WatchErrorBoundary>
          ) : isResolvingStream ? (
            <div className="stream-resolving-container">
              <div className="watch-nav-header" style={{ position: 'relative', zIndex: 1 }}>
                <button className="btn btn-secondary btn-back-ott" onClick={handleBackFromWatch}>
                  <ArrowLeft size={18} />
                  <span>Back to Browse</span>
                </button>
              </div>
              <div className="stream-resolving-card">
                <div className="stream-resolving-spinner">
                  <Loader2 size={44} className="animate-spin text-red" />
                </div>
                <h2>Streaming {resolvingQuery ? `"${resolvingQuery}"` : 'Movie'}</h2>
                <p className="stream-resolving-subtitle">
                  Connecting to high-speed Telegram streaming nodes...
                </p>
                <div className="stream-resolving-steps">
                  <span className="step-item is-active">1. Searching Release</span>
                  <span className="step-sep">➔</span>
                  <span className="step-item is-active">2. Negotiating MTProto Session</span>
                  <span className="step-sep">➔</span>
                  <span className="step-item">3. Launching Cinema Player</span>
                </div>
              </div>
            </div>
          ) : resolvingError ? (
            <div className="stream-resolving-container">
              <div className="watch-nav-header" style={{ position: 'relative', zIndex: 1 }}>
                <button className="btn btn-secondary btn-back-ott" onClick={handleBackFromWatch}>
                  <ArrowLeft size={18} />
                  <span>Back to Browse</span>
                </button>
              </div>
              <div className="stream-resolving-card is-error">
                <div className="stream-resolving-icon">
                  <AlertCircle size={44} className="text-red" />
                </div>
                <h2>Stream Unavailable</h2>
                <p className="stream-resolving-subtitle">{resolvingError}</p>
                <div className="stream-resolving-actions">
                  <button
                    type="button"
                    className="button button-primary"
                    onClick={handleBackFromWatch}
                  >
                    Explore Movies
                  </button>
                  <button
                    type="button"
                    className="button button-secondary"
                    onClick={() => {
                      setIsSearchModalOpen(true)
                    }}
                  >
                    Search Alternative Title
                  </button>
                </div>
              </div>
            </div>
          ) : null
        ) : currentView === 'search' ? (
          <SearchResults
            query={titleResultsQuery}
            movies={titleResultsMovies}
            series={titleResultsSeries}
            isLoading={isLoadingTitleResults}
            error={titleResultsError}
            onBack={() => setCurrentView('browse')}
            onRetry={() => handleSubmitSearch(titleResultsQuery)}
            onOpenSearch={() => {
              setSearchModalInitialQuery(titleResultsQuery)
              setIsSearchModalOpen(true)
            }}
            onSelectTitle={(item) => openTitleDetails(item, 'search')}
          />
        ) : currentView === 'details' && detailsTitle ? (
          <Details
            selectedTitle={detailsTitle}
            titleMetadata={detailsMetadata}
            files={detailsFiles}
            isLoadingFiles={isLoadingDetailsFiles}
            filesError={detailsFilesError}
            filesWarning={detailsFilesWarning}
            deliveryError={deliveryError}
            hasChannelGate={Boolean(channelGate)}
            onOpenChannelGate={() => {
              if (!channelGate) {
                loadDetailsFiles(detailsTitle, detailsRequestSeqRef.current)
              }
            }}
            tvStep={tvStepState}
            onSelectTvOption={handleSelectTvOption}
            onPollMoreEpisodes={() =>
              tvStepState?.tv_session_id &&
              runTvEpisodePolling(tvStepState.tv_session_id, detailsRequestSeqRef.current)
            }
            backLabel={detailsOriginView === 'search' ? 'Back to Results' : 'Back to Home'}
            onBack={() => setCurrentView(detailsOriginView === 'search' ? 'search' : 'browse')}
            onRetryFiles={() => loadDetailsFiles(detailsTitle, detailsRequestSeqRef.current)}
            onConnectTelegram={() => {
              pendingPlaybackRef.current = null
              setIsTelegramGateOpen(true)
            }}
            onSelectFile={(file) =>
              startDelivery(file, {
                title: detailsTitle.title,
                metadata: detailsMetadata || detailsTitle,
                candidates: detailsFiles,
              })
            }
            onDismissDeliveryError={() => setDeliveryError(null)}
          />
        ) : (
          /* Browse & Discovery View */
          <div className={`browse-view-container ${searchQuery || activeTab !== 'home' ? 'with-search' : ''}`}>
            {/* Hero Showcase (full bleed when not searching on home tab) */}
            {!searchQuery && activeTab === 'home' && (
              <HeroBanner onQuickPlay={handleHeroQuickPlay} />
            )}

            {/* Continue Watching Rail (prominent below Hero Banner) */}
            {!searchQuery && activeTab === 'home' && continueWatchingList.length > 0 && (
              <div className="continue-watching-wrapper">
                <ContinueWatchingRail
                  items={continueWatchingList}
                  onResume={handleResumeFromRail}
                  onRemove={removeFromHistory}
                />
              </div>
            )}

            {/* My Watchlist Rail (right below Continue Watching on Home) */}
            {!searchQuery && activeTab === 'home' && homeWatchlistItems.length > 0 && (
              <section className="content-section" aria-label="My Watchlist">
                <div className="section-heading">
                  <h2>
                    <span />
                    My Watchlist
                  </h2>
                  <div className="section-actions">
                    <button type="button" onClick={() => navigate('/watchlist')}>
                      See all
                    </button>
                  </div>
                </div>
                <div className="rail-wrap">
                  <div className="media-rail">
                    {homeWatchlistItems.slice(0, 18).map((item) => (
                      <MovieCard
                        key={item.title}
                        group={{
                          title: item.title,
                          metadata: item,
                          isTmdbCatalogue: true,
                          candidates: [],
                        }}
                        metadata={item}
                        onSelect={() =>
                          openTitleDetails(
                            {
                              ...item,
                              title: item.clean_title || item.title,
                            },
                            'browse'
                          )
                        }
                      />
                    ))}
                  </div>
                </div>
              </section>
            )}

            <div className="browse-body-container">
              {/* Active Search Results Header */}
              {searchQuery && (
                <div className="search-active-filter-bar">
                  <div className="search-active-info">
                    <span className="search-active-label">
                      {selectedTitleMatch
                        ? `${selectedTitleMatch.media_type === 'tv' ? 'TV SERIES' : 'MOVIE'}${selectedTitleMatch.year ? ` · ${selectedTitleMatch.year}` : ''}`
                        : 'SEARCH RESULTS'}
                    </span>
                    <h2 className="search-active-query">
                      {selectedTitleMatch ? selectedTitleMatch.title : `"${searchQuery}"`}
                    </h2>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => {
                        setSearchModalInitialQuery(selectedTitleMatch?.title || searchQuery)
                        setIsSearchModalOpen(true)
                      }}
                    >
                      Change Title
                    </button>
                    <button
                      type="button"
                      className="search-active-clear-btn"
                      onClick={() => {
                        setSearchQuery('')
                        setSelectedTitleMatch(null)
                        setSearchError(null)
                        setRawCandidates([])
                        setGroupedCandidates([])
                      }}
                    >
                      ✕ Clear
                    </button>
                  </div>
                </div>
              )}

              {/* Dedicated Watchlist Tab */}
              {activeTab === 'watchlist' && !searchQuery ? (
                <section className="content-section">
                  <div className="section-heading">
                    <h2>
                      <span />
                      Watchlist ({watchlist.length})
                    </h2>
                  </div>

                  {watchlist.length === 0 ? (
                    <div className="empty-state">
                      <div className="empty-icon-wrapper">
                        <Bookmark size={48} className="text-muted" />
                      </div>
                      <h3 className="empty-title">Your Watchlist is Empty</h3>
                      <p className="empty-description">
                        Explore our catalogue or featured titles and click "+ Add to Watchlist" to save titles here.
                      </p>
                      <button
                        type="button"
                        className="button button-primary"
                        style={{ marginTop: '16px' }}
                        onClick={() => navigate('/')}
                      >
                        Explore Catalogue
                      </button>
                    </div>
                  ) : (
                    <div className="browse-grid">
                      {watchlist.map((item) => (
                        <MovieCard
                          key={item.title}
                          group={{
                            title: item.title,
                            metadata: item,
                            candidates: [
                              {
                                title: item.title,
                                display_text: `${item.title} (${item.year || ''})`,
                                quality: '1080P',
                                container: 'mp4',
                              },
                            ],
                          }}
                          metadata={item}
                          onSelect={() =>
                            openTitleDetails(
                              {
                                ...item,
                                title: item.clean_title || item.title,
                              },
                              'browse'
                            )
                          }
                        />
                      ))}
                    </div>
                  )}
                </section>
              ) : activeTab === 'history' && !searchQuery ? (
                /* Dedicated History Tab */
                <section className="content-section">
                  <div className="section-heading">
                    <h2>
                      <span />
                      Watch History ({watchHistory.length})
                    </h2>
                  </div>

                  {watchHistory.length === 0 ? (
                    <div className="empty-state">
                      <div className="empty-icon-wrapper">
                        <History size={48} className="text-muted" />
                      </div>
                      <h3 className="empty-title">No Watch History</h3>
                      <p className="empty-description">
                        Movies and series you watch will automatically be recorded here with your playback progress.
                      </p>
                      <button
                        type="button"
                        className="button button-primary"
                        style={{ marginTop: '16px' }}
                        onClick={() => navigate('/')}
                      >
                        Start Watching
                      </button>
                    </div>
                  ) : (
                    <div className="browse-grid">
                      {watchHistory.map((item) => (
                        <MovieCard
                          key={item.title}
                          group={{
                            title: item.title,
                            metadata: item,
                            candidates: [
                              {
                                title: item.title,
                                display_text: `${item.title} (${item.year || ''}) - ${item.progress_percent || 0}%`,
                                quality: item.quality || '1080P',
                                container: 'mp4',
                              },
                            ],
                          }}
                          metadata={item}
                          onSelect={() => handleResumeFromRail(item)}
                        />
                      ))}
                    </div>
                  )}
                </section>
              ) : (activeTab === 'movies' || activeTab === 'shows' || activeTab === 'explore') && !searchQuery ? (
                <ExploreCatalogPage
                  category={
                    activeCatalogCategory ||
                    (activeTab === 'shows'
                      ? EXPLORE_CATALOGS['popular-tv-shows']
                      : EXPLORE_CATALOGS['popular-movies'])
                  }
                  onSelectMovie={handleSelectMovie}
                  onBack={() => {
                    setActiveCatalogCategory(null)
                    navigate('/')
                  }}
                />
              ) : (
                /* Results / Discovery Movie Grid */
                <MovieGrid
                  items={rawCandidates}
                  groupedItems={groupedCandidates}
                  metadataEnrichment={metadataEnrichment}
                  isLoading={isSearching}
                  searchQuery={searchQuery}
                  selectedTitleMatch={selectedTitleMatch}
                  searchError={searchError}
                  page={page}
                  totalPages={totalPages}
                  hasNextPage={hasNextPage}
                  onPageChange={(newPage) => handleSearch(searchQuery, newPage)}
                  onSelectMovie={handleSelectMovie}
                  priorityItems={homePriorityItems}
                  onSeeAll={(category) => {
                    if (!category) return
                    const resolvedCategory = EXPLORE_CATALOGS[category.id] || {
                      id: category.id,
                      title: category.title,
                      mediaType: category.mediaType || 'movie',
                      catalog: category.catalog || 'top',
                    }
                    setActiveCatalogCategory(resolvedCategory)
                    if (resolvedCategory.id === 'popular-movies') {
                      navigate('/movies')
                    } else if (resolvedCategory.id === 'popular-tv-shows') {
                      navigate('/series')
                    } else {
                      navigate(`/explore/${resolvedCategory.id}`)
                    }
                  }}
                  onBackHome={() => {
                    setActiveCatalogCategory(null)
                    navigate('/')
                  }}
                  onQuickSearch={(titleOrMovie) => {
                    if (titleOrMovie && typeof titleOrMovie === 'object' && titleOrMovie.title) {
                      // Selecting a catalog card from a home rail opens details
                      // from Browse; the default handler origin is Search.
                      handleSelectTmdbTitle(titleOrMovie, 'browse')
                    } else {
                      setSearchModalInitialQuery(typeof titleOrMovie === 'string' ? titleOrMovie : '')
                      setIsSearchModalOpen(true)
                    }
                  }}
                  onChooseAnotherTitle={() => {
                    setSearchModalInitialQuery(selectedTitleMatch?.title || searchQuery)
                    setIsSearchModalOpen(true)
                  }}
                />
              )}
            </div>
          </div>
        )}

        {/* Cineby Global Footer */}
        {currentView === 'browse' && (
          <Footer
            onTabChange={(tab) => {
              if (tab === 'home') navigate('/')
              else if (tab === 'movies') navigate('/movies')
              else if (tab === 'shows') navigate('/series')
              else if (tab === 'watchlist') navigate('/watchlist')
              else if (tab === 'history') navigate('/history')
              setSearchQuery('')
              setRawCandidates([])
              setGroupedCandidates([])
              window.scrollTo({ top: 0, behavior: 'smooth' })
            }}
            isBackendOnline={isBackendOnline}
          />
        )}
      </main>

      {/* Stremio-adapted Search Bar Modal */}
      <SearchBarModal
        isOpen={isSearchModalOpen}
        initialQuery={searchModalInitialQuery}
        onClose={() => {
          setIsSearchModalOpen(false)
          setSearchModalInitialQuery('')
        }}
        onSelectTitle={(item) => handleSelectTmdbTitle(item, 'search')}
        onSubmitSearch={handleSubmitSearch}
      />

      {/* Supabase Authentication Modal */}
      <AuthModal
        isOpen={isAuthModalOpen}
        onClose={closeAuthModal}
      />

      {/* Telegram Playback Gate Modal */}
      <TelegramGateModal
        isOpen={isTelegramGateOpen}
        onConnect={() => {
          setIsTelegramGateOpen(false)
          setIsTelegramConnectOpen(true)
        }}
        onClose={() => {
          pendingPlaybackRef.current = null
          setIsTelegramGateOpen(false)
        }}
      />

      {/* Channel Access / Force-Subscription Gate Modal */}
      <ChannelGateModal
        gate={channelGate?.gate || null}
        isRetrying={isRetryingChannelGate}
        retryError={channelGateRetryError}
        onCancel={() => {
          if (isRetryingChannelGate) return
          setChannelGate(null)
          setChannelGateRetryError(null)
        }}
        onRetry={async () => {
          if (!channelGate || isRetryingChannelGate) return
          const snapshot = channelGate
          const detailsSeq = detailsRequestSeqRef.current
          setIsRetryingChannelGate(true)
          setChannelGateRetryError(null)
          try {
            if (snapshot.gate?.flow_id) {
              const resp = await retryChannelGate(snapshot.gate.flow_id)
              if (detailsSeq !== detailsRequestSeqRef.current && snapshot.stage !== 'movie_search' && snapshot.stage !== 'delivery') {
                return
              }
              if (resp?.channel_access) {
                setChannelGate((prev) =>
                  prev ? { ...prev, gate: resp.channel_access } : prev
                )
                return
              }
              setChannelGate(null)
              const payload = resp?.result
              if (resp?.stage === 'movie_search' && payload) {
                if (detailsTitle && currentView === 'details') {
                  const filtered = filterMatchingCandidates(payload.candidates || [], detailsTitle)
                  setDetailsFiles(filtered)
                  setDetailsFilesError(filtered.length === 0 ? 'No matching streams found.' : null)
                } else {
                  setRawCandidates(payload.candidates || [])
                  setSearchError(null)
                }
              } else if ((resp?.stage === 'tv_search' || resp?.stage === 'tv_step') && payload) {
                setTvStepState(payload)
                setDetailsFilesError(null)
                if (payload.step === 'episodes') {
                  setDetailsFiles(Array.isArray(payload.episodes) ? payload.episodes : [])
                  if (payload.episodes_pending) {
                    runTvEpisodePolling(payload.tv_session_id, detailsSeq)
                  }
                }
              } else if (resp?.stage === 'tv_episodes' && payload) {
                if (Array.isArray(payload.episodes) && payload.episodes.length > 0) {
                  setDetailsFiles(payload.episodes)
                }
                setDetailsFilesError(null)
                if (payload.episodes_pending) {
                  runTvEpisodePolling(payload.tv_session_id, detailsSeq)
                }
              } else if (
                (resp?.stage === 'deliver_candidate' || resp?.stage === 'deliver_tv_episode') &&
                payload
              ) {
                setDeliveryError(null)
                setActiveCandidate(snapshot.candidate || activeCandidate)
                setActiveDelivery(payload)
                setIsPreparingStream(false)
                setCurrentView('watch')
                window.scrollTo({ top: 0, behavior: 'smooth' })
              }
            } else if (typeof snapshot.retryAction === 'function') {
              setChannelGate(null)
              await snapshot.retryAction()
            }
          } catch (err) {
            if (err?.channelAccess) {
              setChannelGate((prev) =>
                prev ? { ...prev, gate: err.channelAccess } : prev
              )
            } else {
              setChannelGateRetryError(
                err?.message || 'Could not verify channel access yet. Please try again.'
              )
            }
          } finally {
            setIsRetryingChannelGate(false)
          }
        }}
      />

      {/* Telegram Connect Flow Modal (opened from playback gate) */}
      <AccountCenterModal
        isOpen={isTelegramConnectOpen}
        initialAddAccount={true}
        onClose={() => {
          pendingPlaybackRef.current = null
          setIsTelegramConnectOpen(false)
        }}
        onStatusChange={(nextStatus) => {
          window.dispatchEvent(
            new CustomEvent('cineforge-telegram-session-changed', {
              detail: nextStatus,
            })
          )
          if (nextStatus?.connected) {
            window.dispatchEvent(
              new CustomEvent('cineforge-telegram-owner-synced', {
                detail: { ownerId: user?.id || null },
              })
            )
            setIsTelegramConnectOpen(false)
            const pending = pendingPlaybackRef.current
            pendingPlaybackRef.current = null
            if (pending?.candidate) {
              startDelivery(pending.candidate, pending.group)
            } else if (currentView === 'details' && detailsTitle) {
              loadDetailsFiles(detailsTitle, detailsRequestSeqRef.current)
            }
          }
        }}
      />

      {/* Fixed Bottom Maintenance Notice (hidden during full-window playback) */}
      {currentView !== 'watch' && (
        <MaintenanceBanner maintenance={cloudBootstrap.maintenance} />
      )}
    </div>
  )
}

