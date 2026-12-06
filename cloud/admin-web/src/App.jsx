import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  Activity,
  ClipboardList,
  HeartHandshake,
  LayoutDashboard,
  LogOut,
  Megaphone,
  Menu,
  MessageSquare,
  Play,
  RefreshCw,
  Search,
  Send,
  Settings,
  Shield,
  Users,
  X,
} from 'lucide-react'
import { adminFetch, isConfigured, supabase } from './api'
import CustomSelect from './components/CustomSelect'
import {
  ActiveUsersChart,
  ActivityBreakdownChart,
  Sparkline,
  UsageActivityChart,
} from './components/Charts'

const NAV_ITEMS = [
  { id: 'overview', label: 'Overview', subtitle: 'Realtime telemetry & operations', icon: LayoutDashboard },
  { id: 'users', label: 'Users', subtitle: 'Accounts, roles & access status', icon: Users },
  { id: 'activity', label: 'Activity', subtitle: 'Live presence & usage stream', icon: Activity },
  { id: 'announcements', label: 'Announcements', subtitle: 'Desktop notices & schedules', icon: Megaphone },
  { id: 'suggestions', label: 'Suggestions', subtitle: 'User feedback & roadmap triage', icon: MessageSquare },
  { id: 'donations', label: 'Donations', subtitle: 'Verified contributions & currencies', icon: HeartHandshake },
  { id: 'settings', label: 'Settings', subtitle: 'Maintenance mode & desktop flags', icon: Settings },
  { id: 'audit', label: 'Audit Logs', subtitle: 'Immutable admin action history', icon: ClipboardList },
]

const RANGE_OPTIONS = [
  { id: '24h', label: '24h' },
  { id: '7d', label: '7d' },
  { id: '30d', label: '30d' },
]

function formatRelativeTime(isoOrMs) {
  if (!isoOrMs) return 'Never'
  const ts = typeof isoOrMs === 'number' ? isoOrMs : new Date(isoOrMs).getTime()
  if (!Number.isFinite(ts)) return 'Never'
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000))
  if (diffSec < 10) return 'Just now'
  if (diffSec < 60) return `${diffSec}s ago`
  const mins = Math.floor(diffSec / 60)
  if (mins < 60) return `${mins}m ago`
  const hrs = Math.floor(mins / 60)
  return `${hrs}h ago`
}

function formatCurrencyMap(totalsByCurrency) {
  const entries = Object.entries(totalsByCurrency || {})
  if (entries.length === 0) return '—'
  return entries.map(([curr, cents]) => `${(cents / 100).toFixed(2)} ${curr}`).join(' · ')
}

function computeDelta(current, previous) {
  if (typeof current !== 'number' || typeof previous !== 'number') return null
  const diff = current - previous
  if (previous === 0) {
    if (current === 0) return { label: '0 vs prev', tone: 'flat' }
    return { label: `+${current} vs prev`, tone: 'up' }
  }
  const pct = Math.round((diff / previous) * 100)
  if (pct === 0) return { label: '0% vs prev', tone: 'flat' }
  return {
    label: `${pct > 0 ? '+' : ''}${pct}% vs prev`,
    tone: pct > 0 ? 'up' : 'down',
  }
}

function roleBadgeClass(role) {
  if (role === 'super_admin') return 'badge badge-red'
  if (role === 'admin') return 'badge badge-cyan'
  if (role === 'moderator') return 'badge badge-amber'
  return 'badge'
}

function statusBadgeClass(status) {
  if (status === 'active' || status === 'succeeded' || status === 'completed' || status === 'published') {
    return 'badge badge-green'
  }
  if (status === 'under_review' || status === 'planned' || status === 'pending' || status === 'scheduled') {
    return 'badge badge-amber'
  }
  if (status === 'suspended' || status === 'failed' || status === 'declined' || status === 'refunded') {
    return 'badge badge-red'
  }
  return 'badge'
}

export default function App() {
  const [adminMe, setAdminMe] = useState(null)
  const [authLoading, setAuthLoading] = useState(true)
  const [authError, setAuthError] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')

  const [activeTab, setActiveTab] = useState('overview')
  const [sidebarOpen, setSidebarOpen] = useState(false)
  const [timeRange, setTimeRange] = useState('24h')

  // Overview / Activity state
  const [dashboard, setDashboard] = useState(null)
  const [dashboardLoading, setDashboardLoading] = useState(false)
  const [lastUpdatedAt, setLastUpdatedAt] = useState(null)
  const [, setClockTick] = useState(0)
  const [realtimeStatus, setRealtimeStatus] = useState('connecting')
  const [isOnline, setIsOnline] = useState(() =>
    typeof navigator !== 'undefined' ? navigator.onLine : true
  )
  const debounceTimerRef = useRef(null)

  // Section data
  const [announcements, setAnnouncements] = useState([])
  const [suggestions, setSuggestions] = useState([])
  const [donations, setDonations] = useState([])
  const [donationTotals, setDonationTotals] = useState({})
  const [users, setUsers] = useState([])
  const [auditLogs, setAuditLogs] = useState([])
  const [maintenance, setMaintenance] = useState({ enabled: false, message: '', eta: '' })
  const [desktopConfig, setDesktopConfig] = useState({
    update_enabled: true,
    latest_version: '1.0.0',
    min_supported_version: '1.0.0',
    download_url: '',
    release_notes: '',
    donations_enabled: true,
    suggestions_enabled: true,
  })
  const [sectionLoading, setSectionLoading] = useState(false)
  const [actionError, setActionError] = useState('')
  const [toast, setToast] = useState(null)
  const [wordmarkFailed, setWordmarkFailed] = useState(false)
  const [iconFailed, setIconFailed] = useState(false)

  // Filters & drafts
  const [userSearch, setUserSearch] = useState('')
  const [userRoleFilter, setUserRoleFilter] = useState('all')
  const [suggestionFilter, setSuggestionFilter] = useState('all')
  const [suggestionNotes, setSuggestionNotes] = useState({})
  const [donationFilter, setDonationFilter] = useState('all')
  const [auditSearch, setAuditSearch] = useState('')
  const [auditActionFilter, setAuditActionFilter] = useState('all')

  const [newAnn, setNewAnn] = useState({
    title: '',
    body: '',
    kind: 'info',
    is_published: true,
    starts_at: '',
    ends_at: '',
  })
  const [newDonation, setNewDonation] = useState({
    provider: 'manual',
    provider_reference: '',
    amount_cents: '500',
    currency: 'USD',
    status: 'succeeded',
    note: '',
  })

  const showToast = useCallback((message, isError = false) => {
    setToast({ message, isError, id: Date.now() })
  }, [])

  useEffect(() => {
    if (!toast) return
    const t = setTimeout(() => setToast(null), 3200)
    return () => clearTimeout(t)
  }, [toast])

  const verifyAdminSession = async () => {
    setAuthLoading(true)
    setAuthError('')
    try {
      const me = await adminFetch('/v1/admin/me')
      setAdminMe(me)
    } catch (err) {
      setAdminMe(null)
      if (err.message !== 'Not signed in.') {
        setAuthError(err.message)
      }
    } finally {
      setAuthLoading(false)
    }
  }

  useEffect(() => {
    if (!isConfigured) {
      setAuthLoading(false)
      return
    }
    verifyAdminSession()
  }, [])

  useEffect(() => {
    const onOnline = () => setIsOnline(true)
    const onOffline = () => setIsOnline(false)
    window.addEventListener('online', onOnline)
    window.addEventListener('offline', onOffline)
    return () => {
      window.removeEventListener('online', onOnline)
      window.removeEventListener('offline', onOffline)
    }
  }, [])

  useEffect(() => {
    const t = setInterval(() => setClockTick((n) => n + 1), 10_000)
    return () => clearInterval(t)
  }, [])

  const loadTabData = useCallback(
    async (tab, { silent = false, range = timeRange } = {}) => {
      if (!silent) setActionError('')
      const isOverviewOrActivity = tab === 'overview' || tab === 'activity'
      try {
        if (isOverviewOrActivity) {
          if (!silent) setDashboardLoading(true)
          const res = await adminFetch(`/v1/admin/dashboard?range=${encodeURIComponent(range)}`)
          setDashboard(res)
          setLastUpdatedAt(Date.now())
        } else {
          if (!silent) setSectionLoading(true)
          if (tab === 'announcements') {
            const res = await adminFetch('/v1/admin/announcements')
            setAnnouncements(res.announcements || [])
          } else if (tab === 'suggestions') {
            const res = await adminFetch('/v1/admin/suggestions')
            const list = res.suggestions || []
            setSuggestions(list)
            setSuggestionNotes(
              Object.fromEntries(list.map((s) => [s.id, s.admin_note || '']))
            )
          } else if (tab === 'donations') {
            const res = await adminFetch('/v1/admin/donations')
            setDonations(res.donations || [])
            setDonationTotals(res.totals_by_currency || {})
          } else if (tab === 'users') {
            const res = await adminFetch('/v1/admin/users')
            setUsers(res.users || [])
          } else if (tab === 'settings') {
            const res = await adminFetch('/v1/admin/settings')
            for (const s of res.settings || []) {
              if (s.key === 'maintenance_mode') setMaintenance(s.value)
              if (s.key === 'desktop_config') setDesktopConfig(s.value)
            }
          } else if (tab === 'audit') {
            const res = await adminFetch('/v1/admin/audit-logs')
            setAuditLogs(res.audit_logs || [])
          }
          setLastUpdatedAt(Date.now())
        }
      } catch (err) {
        setActionError(err.message)
      } finally {
        if (isOverviewOrActivity) setDashboardLoading(false)
        else setSectionLoading(false)
      }
    },
    [timeRange]
  )

  useEffect(() => {
    if (adminMe) loadTabData(activeTab, { range: timeRange })
  }, [adminMe, activeTab, timeRange, loadTabData])

  // Single shared Supabase Realtime channel while signed in
  useEffect(() => {
    if (!adminMe || !supabase) return

    const scheduleRefresh = () => {
      if (activeTab !== 'overview' && activeTab !== 'activity') return
      if (debounceTimerRef.current) clearTimeout(debounceTimerRef.current)
      debounceTimerRef.current = setTimeout(() => {
        loadTabData(activeTab, { silent: true, range: timeRange })
      }, 700)
    }

    setRealtimeStatus('connecting')
    const channel = supabase
      .channel('admin-dashboard-live')
      .on('postgres_changes', { event: '*', schema: 'public', table: 'user_presence' }, scheduleRefresh)
      .on('postgres_changes', { event: '*', schema: 'public', table: 'suggestions' }, scheduleRefresh)
      .on('postgres_changes', { event: '*', schema: 'public', table: 'donations' }, scheduleRefresh)
      .on('postgres_changes', { event: '*', schema: 'public', table: 'daily_usage_metrics' }, scheduleRefresh)
      .on('postgres_changes', { event: '*', schema: 'public', table: 'hourly_usage_metrics' }, scheduleRefresh)
      .subscribe((status) => {
        if (status === 'SUBSCRIBED') setRealtimeStatus('live')
        else if (status === 'CHANNEL_ERROR' || status === 'TIMED_OUT' || status === 'CLOSED') {
          setRealtimeStatus('offline')
        }
      })

    return () => {
      if (debounceTimerRef.current) clearTimeout(debounceTimerRef.current)
      supabase.removeChannel(channel)
    }
  }, [adminMe, activeTab, timeRange, loadTabData])

  // Fallback polling when on Overview/Activity (faster if Realtime disconnects)
  useEffect(() => {
    if (!adminMe || (activeTab !== 'overview' && activeTab !== 'activity')) return
    const pollMs = realtimeStatus === 'live' ? 60_000 : 20_000
    const timer = setInterval(() => {
      loadTabData(activeTab, { silent: true, range: timeRange })
    }, pollMs)
    return () => clearInterval(timer)
  }, [adminMe, activeTab, realtimeStatus, timeRange, loadTabData])

  const handleLogin = async (e) => {
    e.preventDefault()
    setAuthError('')
    try {
      const { error } = await supabase.auth.signInWithPassword({ email, password })
      if (error) throw error
      await verifyAdminSession()
    } catch (err) {
      setAuthError(err.message)
    }
  }

  const handleLogout = async () => {
    await supabase?.auth.signOut()
    setAdminMe(null)
  }

  const filteredUsers = useMemo(() => {
    const q = userSearch.trim().toLowerCase()
    return users.filter((u) => {
      if (userRoleFilter !== 'all' && u.role !== userRoleFilter) return false
      if (!q) return true
      return (
        (u.email || '').toLowerCase().includes(q) ||
        (u.display_name || '').toLowerCase().includes(q)
      )
    })
  }, [users, userSearch, userRoleFilter])

  const filteredSuggestions = useMemo(() => {
    if (suggestionFilter === 'all') return suggestions
    return suggestions.filter((s) => s.status === suggestionFilter)
  }, [suggestions, suggestionFilter])

  const filteredDonations = useMemo(() => {
    if (donationFilter === 'all') return donations
    return donations.filter((d) => d.status === donationFilter)
  }, [donations, donationFilter])

  const auditActions = useMemo(() => {
    return Array.from(new Set(auditLogs.map((l) => l.action))).sort()
  }, [auditLogs])

  const filteredAuditLogs = useMemo(() => {
    const q = auditSearch.trim().toLowerCase()
    return auditLogs.filter((l) => {
      if (auditActionFilter !== 'all' && l.action !== auditActionFilter) return false
      if (!q) return true
      return (
        (l.action || '').toLowerCase().includes(q) ||
        (l.target_type || '').toLowerCase().includes(q) ||
        (l.target_id || '').toLowerCase().includes(q) ||
        (l.actor_role || '').toLowerCase().includes(q)
      )
    })
  }, [auditLogs, auditSearch, auditActionFilter])

  const activeNav = NAV_ITEMS.find((n) => n.id === activeTab) || NAV_ITEMS[0]

  if (!isConfigured) {
    return (
      <div className="login-shell">
        <div className="login-card">
          <h2 style={{ margin: 0 }}>Cineforge Cloud Admin</h2>
          <p className="muted" style={{ margin: 0 }}>
            Configure <code>VITE_SUPABASE_URL</code>, <code>VITE_SUPABASE_ANON_KEY</code>, and{' '}
            <code>VITE_CLOUD_API_URL</code> to connect.
          </p>
        </div>
      </div>
    )
  }

  if (authLoading) {
    return (
      <div className="login-shell">
        <p className="muted">Verifying server admin permissions...</p>
      </div>
    )
  }

  if (!adminMe) {
    return (
      <div className="login-shell">
        <form className="login-card" onSubmit={handleLogin}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div className="brand-lockup">
              {!wordmarkFailed ? (
                <img
                  className="brand-wordmark"
                  src="/assets/images/cineforge-wordmark.png"
                  alt="Cineforge"
                  onError={() => setWordmarkFailed(true)}
                />
              ) : (
                <>
                  {!iconFailed ? (
                    <img
                      className="brand-icon-img"
                      src="/assets/images/cineforge-icon.png"
                      alt="Cineforge"
                      onError={() => setIconFailed(true)}
                    />
                  ) : (
                    <div className="brand-mark">C</div>
                  )}
                  <h2 style={{ margin: 0, fontSize: 17 }}>Cineforge</h2>
                </>
              )}
            </div>
            <div className="muted">Cloud Ops · Admin & Moderator Console</div>
          </div>
          {authError && <div className="error-box">{authError}</div>}
          <input
            className="input"
            type="email"
            placeholder="Admin email"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
            required
          />
          <input
            className="input"
            type="password"
            placeholder="Password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required
          />
          <button type="submit" className="btn btn-primary" style={{ justifyContent: 'center' }}>
            <Shield size={15} />
            Sign In
          </button>
        </form>
      </div>
    )
  }

  const summary = dashboard?.summary || {}
  const prev = summary.previous || {}
  const series = dashboard?.series || []
  const systemHealth = !isOnline
    ? 'Offline'
    : dashboard?.system?.status === 'degraded'
      ? 'Degraded'
      : 'Healthy'

  const userDelta = computeDelta(prev.new_users_current, prev.new_users_previous)
  const searchDelta = computeDelta(summary.searches_today, prev.searches_yesterday)

  const renderMetricCards = () => (
    <div className="stats-grid">
      <div className="stat-card">
        <div className="stat-card-top">
          <span>Total Users</span>
          <Users size={14} />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.total_users ?? 0}</div>
        </div>
        <div className="stat-card-foot">
          <span>{prev.new_users_current ?? 0} new in {timeRange}</span>
          {userDelta && <span className={`delta-badge ${userDelta.tone}`}>{userDelta.label}</span>}
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Active Now</span>
          <Activity size={14} color="#3ecf8e" />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.active_now ?? 0}</div>
          <Sparkline values={series.map((s) => s.active_users)} color="#3ecf8e" />
        </div>
        <div className="stat-card-foot">
          <span>Seen within 5 minutes</span>
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Active Today</span>
          <Users size={14} />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.active_today ?? 0}</div>
        </div>
        <div className="stat-card-foot">
          <span>Since 00:00 UTC</span>
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Currently Watching</span>
          <Play size={14} color="#8f1f2b" />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.currently_streaming ?? 0}</div>
          <Sparkline values={series.map((s) => s.streams_started)} color="#8f1f2b" />
        </div>
        <div className="stat-card-foot">
          <span>Active watch sessions</span>
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Searches Today</span>
          <Search size={14} color="#5b9cff" />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.searches_today ?? 0}</div>
          <Sparkline values={series.map((s) => s.searches)} color="#5b9cff" />
        </div>
        <div className="stat-card-foot">
          <span>Aggregate UTC day</span>
          {searchDelta && <span className={`delta-badge ${searchDelta.tone}`}>{searchDelta.label}</span>}
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Telegram Connected</span>
          <Send size={14} color="#3ecf8e" />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.telegram_connected ?? 0}</div>
        </div>
        <div className="stat-card-foot">
          <span>Boolean status only</span>
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Donations This Month</span>
          <HeartHandshake size={14} color="#3ecf8e" />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value" style={{ fontSize: 18 }}>
            {Object.keys(summary.donations_this_month_by_currency || {}).length === 0
              ? 'Not enabled'
              : formatCurrencyMap(summary.donations_this_month_by_currency)}
          </div>
        </div>
        <div className="stat-card-foot">
          <span>
            {Object.keys(summary.donation_totals_by_currency || {}).length === 0
              ? 'Donations coming soon'
              : `All-time: ${formatCurrencyMap(summary.donation_totals_by_currency)}`}
          </span>
        </div>
      </div>

      <div className="stat-card">
        <div className="stat-card-top">
          <span>Open Suggestions</span>
          <MessageSquare size={14} color="#d9a441" />
        </div>
        <div className="stat-card-main">
          <div className="stat-card-value">{summary.open_suggestions ?? 0}</div>
        </div>
        <div className="stat-card-foot">
          <span>Pending, review & planned</span>
        </div>
      </div>
    </div>
  )

  const renderRecentActivityTable = (items = []) => (
    <div className="card card-flush">
      <div className="card-head">
        <div>
          <h3 className="card-title">Recent Activity</h3>
          <p className="card-sub">
            Sanitized operational events (zero Telegram data, stream URLs, or search text)
          </p>
        </div>
      </div>
      {items.length === 0 ? (
        <div className="muted">No recent activity recorded yet.</div>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Event</th>
                <th>Details</th>
                <th>Source</th>
                <th>Time</th>
              </tr>
            </thead>
            <tbody>
              {items.map((item) => (
                <tr key={item.id}>
                  <td>
                    <span
                      className={
                        item.type === 'donation'
                          ? 'badge badge-green'
                          : item.type === 'setting'
                            ? 'badge badge-red'
                            : item.type === 'announcement'
                              ? 'badge badge-cyan'
                              : item.type === 'suggestion'
                                ? 'badge badge-amber'
                                : 'badge'
                      }
                    >
                      {item.title}
                    </span>
                  </td>
                  <td>{item.detail}</td>
                  <td className="muted">{item.actor}</td>
                  <td className="muted">{formatRelativeTime(item.timestamp)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  )

  return (
    <div className="admin-shell">
      <div
        className={`sidebar-backdrop ${sidebarOpen ? 'is-open' : ''}`}
        onClick={() => setSidebarOpen(false)}
      />

      <aside className={`sidebar ${sidebarOpen ? 'is-open' : ''}`} aria-label="Admin Navigation">
        <div className="sidebar-brand">
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4, minWidth: 0 }}>
            <div className="brand-lockup">
              {!wordmarkFailed ? (
                <img
                  className="brand-wordmark"
                  src="/assets/images/cineforge-wordmark.png"
                  alt="Cineforge"
                  onError={() => setWordmarkFailed(true)}
                />
              ) : (
                <>
                  {!iconFailed ? (
                    <img
                      className="brand-icon-img"
                      src="/assets/images/cineforge-icon.png"
                      alt="Cineforge"
                      onError={() => setIconFailed(true)}
                    />
                  ) : (
                    <div className="brand-mark">C</div>
                  )}
                  <div className="brand-name">Cineforge</div>
                </>
              )}
            </div>
            <div className="brand-sub">Cloud Ops</div>
          </div>
          {sidebarOpen && (
            <button
              type="button"
              className="mobile-menu-btn"
              aria-label="Close navigation"
              onClick={() => setSidebarOpen(false)}
            >
              <X size={16} />
            </button>
          )}
        </div>

        <nav className="sidebar-nav">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon
            return (
              <button
                key={item.id}
                type="button"
                className={`nav-btn ${activeTab === item.id ? 'active' : ''}`}
                onClick={() => {
                  setActiveTab(item.id)
                  setSidebarOpen(false)
                }}
              >
                <Icon size={16} />
                <span>{item.label}</span>
              </button>
            )
          })}
        </nav>

        <div className="sidebar-footer">
          <div className="account-card">
            <span className="role-pill">{adminMe.role}</span>
            <div className="account-email" title={adminMe.email}>
              {adminMe.email}
            </div>
          </div>
          <button type="button" className="nav-btn" onClick={handleLogout}>
            <LogOut size={15} />
            <span>Sign Out</span>
          </button>
        </div>
      </aside>

      <div className="workspace-column">
        <header className="topbar">
          <div className="topbar-left">
            <button
              type="button"
              className="mobile-menu-btn"
              aria-label="Open navigation"
              onClick={() => setSidebarOpen(true)}
            >
              <Menu size={16} />
            </button>
            <div>
              <h1 className="topbar-title">{activeNav.label}</h1>
              <div className="topbar-meta">
                {activeNav.subtitle}
                {lastUpdatedAt ? ` · Updated ${formatRelativeTime(lastUpdatedAt)}` : ''}
              </div>
            </div>
          </div>

          <div className="topbar-right">
            <span
              className={`status-chip ${
                !isOnline ? 'offline' : realtimeStatus === 'live' ? 'live' : ''
              }`}
            >
              <span className="status-dot" />
              {!isOnline
                ? 'Offline'
                : realtimeStatus === 'live'
                  ? 'Realtime Live'
                  : 'Auto-refresh'}
            </span>

            {(activeTab === 'overview' || activeTab === 'activity') && (
              <div className="range-group" role="group" aria-label="Time range">
                {RANGE_OPTIONS.map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    className={`range-btn ${timeRange === opt.id ? 'active' : ''}`}
                    onClick={() => setTimeRange(opt.id)}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            )}

            <button
              type="button"
              className="btn btn-sm"
              onClick={() => loadTabData(activeTab, { range: timeRange })}
            >
              <RefreshCw size={13} />
              Refresh
            </button>

            <button type="button" className="btn btn-sm" onClick={handleLogout} title="Sign Out">
              <LogOut size={13} />
              Sign Out
            </button>
          </div>
        </header>

        <main className="main-content">
          {!isOnline && (
            <div className="error-box">
              <span>You appear to be offline. Showing the most recently loaded data.</span>
            </div>
          )}

          {actionError && (
            <div className="error-box">
              <span>{actionError}</span>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => loadTabData(activeTab, { range: timeRange })}
              >
                Retry
              </button>
            </div>
          )}

          {activeTab === 'overview' && (
            <>
              <div className="status-strip">
                <div className="strip-item">
                  <div>
                    <div className="strip-label">System Status</div>
                    <div className="strip-value">{systemHealth}</div>
                  </div>
                  <span
                    className={`badge ${
                      systemHealth === 'Healthy'
                        ? 'badge-green'
                        : systemHealth === 'Degraded'
                          ? 'badge-amber'
                          : 'badge-red'
                    }`}
                  >
                    {systemHealth}
                  </span>
                </div>
                <div className="strip-item">
                  <div>
                    <div className="strip-label">Live Users Now</div>
                    <div className="strip-value">{summary.active_now ?? 0}</div>
                  </div>
                  <span className="badge badge-cyan">5m window</span>
                </div>
                <div className="strip-item">
                  <div>
                    <div className="strip-label">Last Heartbeat</div>
                    <div className="strip-value">
                      {formatRelativeTime(dashboard?.system?.last_heartbeat_at)}
                    </div>
                  </div>
                </div>
                <div className="strip-item">
                  <div>
                    <div className="strip-label">Worker API</div>
                    <div className="strip-value">
                      {dashboard?.system?.api_ok ? 'Operational' : dashboardLoading ? 'Checking' : 'Standby'}
                    </div>
                  </div>
                </div>
                <div className="strip-item">
                  <div>
                    <div className="strip-label">Realtime Socket</div>
                    <div className="strip-value">
                      {!isOnline ? 'Offline' : realtimeStatus === 'live' ? 'Subscribed' : 'Fallback Poll'}
                    </div>
                  </div>
                </div>
              </div>

              {dashboardLoading && !dashboard ? (
                <div className="stats-grid">
                  {Array.from({ length: 8 }).map((_, i) => (
                    <div key={i} className="skeleton-box" style={{ height: 108 }} />
                  ))}
                </div>
              ) : (
                renderMetricCards()
              )}

              <div className="charts-grid-3">
                <div className="card card-flush">
                  <div className="card-head">
                    <div>
                      <h3 className="card-title">Active Users</h3>
                      <p className="card-sub">Peak active users ({timeRange}) · Live: {summary.active_now ?? 0}</p>
                    </div>
                  </div>
                  <ActiveUsersChart
                    series={series}
                    liveValue={summary.active_now ?? 0}
                    range={timeRange}
                    loading={dashboardLoading}
                  />
                </div>

                <div className="card card-flush">
                  <div className="card-head">
                    <div>
                      <h3 className="card-title">Usage Activity</h3>
                      <p className="card-sub">Searches, streams started & completed ({timeRange})</p>
                    </div>
                  </div>
                  <UsageActivityChart series={series} loading={dashboardLoading} />
                </div>

                <div className="card card-flush">
                  <div className="card-head">
                    <div>
                      <h3 className="card-title">User Activity Breakdown</h3>
                      <p className="card-sub">Current presence distribution</p>
                    </div>
                  </div>
                  <ActivityBreakdownChart
                    breakdown={dashboard?.breakdown}
                    loading={dashboardLoading}
                  />
                </div>
              </div>

              {renderRecentActivityTable(dashboard?.recent_activity || [])}
            </>
          )}

          {activeTab === 'activity' && (
            <>
              <div className="charts-grid">
                <div className="card card-flush">
                  <div className="card-head">
                    <div>
                      <h3 className="card-title">Usage Activity ({timeRange})</h3>
                      <p className="card-sub">Toggle series to inspect searches and stream events</p>
                    </div>
                  </div>
                  <UsageActivityChart series={series} loading={dashboardLoading} />
                </div>
                <div className="card card-flush">
                  <div className="card-head">
                    <div>
                      <h3 className="card-title">Live Presence Breakdown</h3>
                      <p className="card-sub">Active within 5 minutes vs offline/stale</p>
                    </div>
                  </div>
                  <ActivityBreakdownChart
                    breakdown={dashboard?.breakdown}
                    loading={dashboardLoading}
                  />
                </div>
              </div>
              {renderRecentActivityTable(dashboard?.recent_activity || [])}
            </>
          )}

          {activeTab === 'users' && (
            <div className="card">
              <div className="toolbar">
                <div className="toolbar-group" style={{ flex: 1, minWidth: 220 }}>
                  <input
                    className="input"
                    style={{ maxWidth: 320 }}
                    placeholder="Search users by email or name..."
                    value={userSearch}
                    onChange={(e) => setUserSearch(e.target.value)}
                  />
                  <CustomSelect
                    ariaLabel="Filter users by role"
                    style={{ width: 160 }}
                    value={userRoleFilter}
                    onChange={setUserRoleFilter}
                    options={[
                      { value: 'all', label: 'All Roles' },
                      { value: 'user', label: 'user' },
                      { value: 'moderator', label: 'moderator' },
                      { value: 'admin', label: 'admin' },
                      { value: 'super_admin', label: 'super_admin' },
                    ]}
                  />
                </div>
                <span className="muted">{filteredUsers.length} users shown</span>
              </div>

              {sectionLoading && users.length === 0 ? (
                <div className="skeleton-box" />
              ) : filteredUsers.length === 0 ? (
                <div className="muted">No matching users found.</div>
              ) : (
                <div className="table-wrap">
                  <table className="table">
                    <thead>
                      <tr>
                        <th>User</th>
                        <th>Role Badge</th>
                        <th>Role</th>
                        <th>Status</th>
                        <th>Last Sign In</th>
                      </tr>
                    </thead>
                    <tbody>
                      {filteredUsers.map((u) => {
                        const isSelf = u.id === adminMe.user_id
                        return (
                          <tr key={u.id}>
                            <td>
                              <strong>{u.email}</strong>
                              {u.display_name && <div className="muted">{u.display_name}</div>}
                            </td>
                            <td>
                              <span className={roleBadgeClass(u.role)}>{u.role}</span>
                            </td>
                            <td>
                              <CustomSelect
                                ariaLabel={`Role for ${u.email}`}
                                style={{ width: 145 }}
                                value={u.role}
                                disabled={adminMe.role !== 'super_admin'}
                                options={[
                                  { value: 'user', label: 'user' },
                                  { value: 'moderator', label: 'moderator' },
                                  { value: 'admin', label: 'admin' },
                                  { value: 'super_admin', label: 'super_admin' },
                                ]}
                                onChange={async (nextRole) => {
                                  try {
                                    await adminFetch(`/v1/admin/users/${u.id}`, {
                                      method: 'PATCH',
                                      body: JSON.stringify({ role: nextRole }),
                                    })
                                    showToast(`Updated role for ${u.email}`)
                                    loadTabData('users')
                                  } catch (err) {
                                    showToast(err.message, true)
                                  }
                                }}
                              />
                            </td>
                            <td>
                              <CustomSelect
                                ariaLabel={`Status for ${u.email}`}
                                style={{ width: 130 }}
                                value={u.status}
                                options={[
                                  { value: 'active', label: 'active' },
                                  { value: 'suspended', label: 'suspended', disabled: isSelf },
                                ]}
                                onChange={async (nextStatus) => {
                                  if (isSelf && nextStatus === 'suspended') {
                                    showToast('Cannot suspend your own account.', true)
                                    return
                                  }
                                  try {
                                    await adminFetch(`/v1/admin/users/${u.id}`, {
                                      method: 'PATCH',
                                      body: JSON.stringify({ status: nextStatus }),
                                    })
                                    showToast(`Updated status for ${u.email}`)
                                    loadTabData('users')
                                  } catch (err) {
                                    showToast(err.message, true)
                                  }
                                }}
                              />
                            </td>
                            <td className="muted">
                              {u.last_sign_in_at
                                ? new Date(u.last_sign_in_at).toLocaleDateString()
                                : 'Never'}
                            </td>
                          </tr>
                        )
                      })}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}

          {activeTab === 'announcements' && (
            <>
              <form
                className="card"
                onSubmit={async (e) => {
                  e.preventDefault()
                  try {
                    const payload = {
                      title: newAnn.title,
                      body: newAnn.body,
                      kind: newAnn.kind,
                      is_published: newAnn.is_published,
                      starts_at: newAnn.starts_at ? new Date(newAnn.starts_at).toISOString() : null,
                      ends_at: newAnn.ends_at ? new Date(newAnn.ends_at).toISOString() : null,
                    }
                    await adminFetch('/v1/admin/announcements', {
                      method: 'POST',
                      body: JSON.stringify(payload),
                    })
                    setNewAnn({
                      title: '',
                      body: '',
                      kind: 'info',
                      is_published: true,
                      starts_at: '',
                      ends_at: '',
                    })
                    showToast('Announcement created')
                    loadTabData('announcements')
                  } catch (err) {
                    showToast(err.message, true)
                  }
                }}
              >
                <div className="card-head">
                  <div>
                    <h3 className="card-title">Create Announcement</h3>
                    <p className="card-sub">Publish immediately or schedule a visibility window</p>
                  </div>
                </div>
                <div className="grid-2" style={{ marginBottom: 10 }}>
                  <input
                    className="input"
                    placeholder="Title"
                    value={newAnn.title}
                    onChange={(e) => setNewAnn({ ...newAnn, title: e.target.value })}
                    required
                  />
                  <CustomSelect
                    ariaLabel="Announcement kind"
                    value={newAnn.kind}
                    onChange={(kind) => setNewAnn({ ...newAnn, kind })}
                    options={[
                      { value: 'info', label: 'Info' },
                      { value: 'release', label: 'Release' },
                      { value: 'warning', label: 'Warning' },
                      { value: 'maintenance', label: 'Maintenance' },
                    ]}
                  />
                </div>
                <textarea
                  className="textarea"
                  placeholder="Announcement body..."
                  value={newAnn.body}
                  onChange={(e) => setNewAnn({ ...newAnn, body: e.target.value })}
                  required
                />
                <div className="grid-2" style={{ marginTop: 10 }}>
                  <div>
                    <label className="muted">Starts At (optional)</label>
                    <input
                      className="input"
                      type="datetime-local"
                      value={newAnn.starts_at}
                      onChange={(e) => setNewAnn({ ...newAnn, starts_at: e.target.value })}
                    />
                  </div>
                  <div>
                    <label className="muted">Ends At (optional)</label>
                    <input
                      className="input"
                      type="datetime-local"
                      value={newAnn.ends_at}
                      onChange={(e) => setNewAnn({ ...newAnn, ends_at: e.target.value })}
                    />
                  </div>
                </div>
                <div className="toolbar" style={{ marginTop: 12, marginBottom: 0 }}>
                  <label style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 13 }}>
                    <input
                      type="checkbox"
                      checked={newAnn.is_published}
                      onChange={(e) => setNewAnn({ ...newAnn, is_published: e.target.checked })}
                    />
                    <span>Publish immediately</span>
                  </label>
                  <button type="submit" className="btn btn-primary">
                    Create Announcement
                  </button>
                </div>
              </form>

              <div className="card">
                {announcements.length === 0 ? (
                  <div className="muted">No announcements created yet.</div>
                ) : (
                  <div className="table-wrap">
                    <table className="table">
                      <thead>
                        <tr>
                          <th>Announcement</th>
                          <th>Kind</th>
                          <th>Status</th>
                          <th>Actions</th>
                        </tr>
                      </thead>
                      <tbody>
                        {announcements.map((a) => (
                          <tr key={a.id}>
                            <td>
                              <strong>{a.title}</strong>
                              <div className="muted">{a.body}</div>
                            </td>
                            <td>
                              <span className="badge badge-cyan">{a.kind}</span>
                            </td>
                            <td>
                              <span className={statusBadgeClass(a.is_published ? 'published' : 'draft')}>
                                {a.is_published ? 'Published' : 'Archived / Draft'}
                              </span>
                            </td>
                            <td>
                              <div className="toolbar-group">
                                <button
                                  type="button"
                                  className="btn btn-sm"
                                  onClick={async () => {
                                    try {
                                      await adminFetch(`/v1/admin/announcements/${a.id}`, {
                                        method: 'PATCH',
                                        body: JSON.stringify({ is_published: !a.is_published }),
                                      })
                                      showToast(a.is_published ? 'Announcement archived' : 'Announcement published')
                                      loadTabData('announcements')
                                    } catch (err) {
                                      showToast(err.message, true)
                                    }
                                  }}
                                >
                                  {a.is_published ? 'Archive' : 'Publish'}
                                </button>
                                <button
                                  type="button"
                                  className="btn btn-sm"
                                  onClick={async () => {
                                    try {
                                      await adminFetch(`/v1/admin/announcements/${a.id}`, { method: 'DELETE' })
                                      showToast('Announcement deleted')
                                      loadTabData('announcements')
                                    } catch (err) {
                                      showToast(err.message, true)
                                    }
                                  }}
                                >
                                  Delete
                                </button>
                              </div>
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
              </div>
            </>
          )}

          {activeTab === 'suggestions' && (
            <div className="card">
              <div className="toolbar">
                <div className="toolbar-group">
                  {['all', 'pending', 'under_review', 'planned', 'completed', 'declined'].map((st) => (
                    <button
                      key={st}
                      type="button"
                      className={`btn btn-sm ${suggestionFilter === st ? 'btn-primary' : ''}`}
                      onClick={() => setSuggestionFilter(st)}
                    >
                      {st.replace('_', ' ')}
                    </button>
                  ))}
                </div>
                <span className="muted">{filteredSuggestions.length} items</span>
              </div>

              {filteredSuggestions.length === 0 ? (
                <div className="muted">No suggestions match this filter.</div>
              ) : (
                <div className="table-wrap">
                  <table className="table">
                    <thead>
                      <tr>
                        <th>Suggestion</th>
                        <th>Category</th>
                        <th>Status</th>
                        <th>Admin Note</th>
                        <th>Action</th>
                      </tr>
                    </thead>
                    <tbody>
                      {filteredSuggestions.map((s) => (
                        <tr key={s.id}>
                          <td>
                            <strong>{s.title}</strong>
                            <div className="muted">{s.description}</div>
                          </td>
                          <td>
                            <span className="badge">{s.category}</span>
                          </td>
                          <td>
                            <CustomSelect
                              ariaLabel={`Status for ${s.title}`}
                              style={{ width: 145 }}
                              value={s.status}
                              options={[
                                { value: 'pending', label: 'Pending' },
                                { value: 'under_review', label: 'Under Review' },
                                { value: 'planned', label: 'Planned' },
                                { value: 'completed', label: 'Completed' },
                                { value: 'declined', label: 'Declined' },
                              ]}
                              onChange={async (nextStatus) => {
                                try {
                                  await adminFetch(`/v1/admin/suggestions/${s.id}`, {
                                    method: 'PATCH',
                                    body: JSON.stringify({
                                      status: nextStatus,
                                      admin_note: suggestionNotes[s.id] || null,
                                    }),
                                  })
                                  showToast('Suggestion status updated')
                                  loadTabData('suggestions')
                                } catch (err) {
                                  showToast(err.message, true)
                                }
                              }}
                            />
                          </td>
                          <td>
                            <input
                              className="input"
                              style={{ minWidth: 180 }}
                              placeholder="Optional note..."
                              value={suggestionNotes[s.id] ?? ''}
                              onChange={(e) =>
                                setSuggestionNotes({ ...suggestionNotes, [s.id]: e.target.value })
                              }
                            />
                          </td>
                          <td>
                            <button
                              type="button"
                              className="btn btn-sm"
                              onClick={async () => {
                                try {
                                  await adminFetch(`/v1/admin/suggestions/${s.id}`, {
                                    method: 'PATCH',
                                    body: JSON.stringify({
                                      status: s.status,
                                      admin_note: suggestionNotes[s.id] || null,
                                    }),
                                  })
                                  showToast('Admin note saved')
                                  loadTabData('suggestions')
                                } catch (err) {
                                  showToast(err.message, true)
                                }
                              }}
                            >
                              Save Note
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}

          {activeTab === 'donations' && (
            <>
              <div className="status-strip">
                {Object.keys(donationTotals).length === 0 ? (
                  <div className="strip-item">
                    <div>
                      <div className="strip-label">Donations Status</div>
                      <div className="strip-value">Donations are not enabled yet</div>
                    </div>
                    <span className="badge badge-amber">Coming Soon</span>
                  </div>
                ) : (
                  Object.entries(donationTotals).map(([curr, cents]) => (
                    <div key={curr} className="strip-item">
                      <div>
                        <div className="strip-label">Total ({curr})</div>
                        <div className="strip-value" style={{ fontSize: 18 }}>
                          {(cents / 100).toFixed(2)} {curr}
                        </div>
                      </div>
                      <span className="badge badge-green">Succeeded</span>
                    </div>
                  ))
                )}
              </div>

              <form
                className="card"
                onSubmit={async (e) => {
                  e.preventDefault()
                  try {
                    await adminFetch('/v1/admin/donations', {
                      method: 'POST',
                      body: JSON.stringify({
                        ...newDonation,
                        amount_cents: Number(newDonation.amount_cents),
                      }),
                    })
                    setNewDonation({ ...newDonation, provider_reference: '', note: '' })
                    showToast('Donation record saved')
                    loadTabData('donations')
                  } catch (err) {
                    showToast(err.message, true)
                  }
                }}
              >
                <div className="card-head">
                  <div>
                    <h3 className="card-title">Record Verified Donation Reference</h3>
                    <p className="card-sub">Stores safe reference IDs only (zero card/bank PII)</p>
                  </div>
                </div>
                <div className="grid-2">
                  <CustomSelect
                    ariaLabel="Donation provider"
                    value={newDonation.provider}
                    onChange={(provider) => setNewDonation({ ...newDonation, provider })}
                    options={[
                      { value: 'stripe', label: 'Stripe' },
                      { value: 'razorpay', label: 'Razorpay' },
                      { value: 'kofi', label: 'Ko-fi' },
                      { value: 'manual', label: 'Manual' },
                    ]}
                  />
                  <input
                    className="input"
                    placeholder="Provider Reference ID"
                    value={newDonation.provider_reference}
                    onChange={(e) =>
                      setNewDonation({ ...newDonation, provider_reference: e.target.value })
                    }
                    required
                  />
                  <input
                    className="input"
                    type="number"
                    min="1"
                    placeholder="Amount (cents)"
                    value={newDonation.amount_cents}
                    onChange={(e) => setNewDonation({ ...newDonation, amount_cents: e.target.value })}
                    required
                  />
                  <input
                    className="input"
                    maxLength={3}
                    placeholder="Currency (USD)"
                    value={newDonation.currency}
                    onChange={(e) => setNewDonation({ ...newDonation, currency: e.target.value })}
                    required
                  />
                </div>
                <button type="submit" className="btn btn-primary" style={{ marginTop: 12 }}>
                  Save Record
                </button>
              </form>

              <div className="card">
                <div className="toolbar">
                  <div className="toolbar-group">
                    {['all', 'succeeded', 'pending', 'failed', 'refunded'].map((st) => (
                      <button
                        key={st}
                        type="button"
                        className={`btn btn-sm ${donationFilter === st ? 'btn-primary' : ''}`}
                        onClick={() => setDonationFilter(st)}
                      >
                        {st}
                      </button>
                    ))}
                  </div>
                  <span className="muted">{filteredDonations.length} records</span>
                </div>

                {filteredDonations.length === 0 ? (
                  <div className="muted">
                    {donations.length === 0
                      ? 'Donations are not enabled yet. Verified records will appear here once community support is launched.'
                      : 'No donations match this filter.'}
                  </div>
                ) : (
                  <div className="table-wrap">
                    <table className="table">
                      <thead>
                        <tr>
                          <th>Reference</th>
                          <th>Provider</th>
                          <th>Amount</th>
                          <th>Status</th>
                          <th>Update</th>
                        </tr>
                      </thead>
                      <tbody>
                        {filteredDonations.map((d) => (
                          <tr key={d.id}>
                            <td>{d.provider_reference}</td>
                            <td>
                              <span className="badge">{d.provider}</span>
                            </td>
                            <td>
                              <strong>
                                {(d.amount_cents / 100).toFixed(2)} {d.currency}
                              </strong>
                            </td>
                            <td>
                              <span className={statusBadgeClass(d.status)}>{d.status}</span>
                            </td>
                            <td>
                              <CustomSelect
                                ariaLabel={`Donation status for ${d.provider_reference}`}
                                style={{ width: 135 }}
                                value={d.status}
                                options={[
                                  { value: 'pending', label: 'pending' },
                                  { value: 'succeeded', label: 'succeeded' },
                                  { value: 'failed', label: 'failed' },
                                  { value: 'refunded', label: 'refunded' },
                                ]}
                                onChange={async (nextStatus) => {
                                  try {
                                    await adminFetch(`/v1/admin/donations/${d.id}`, {
                                      method: 'PATCH',
                                      body: JSON.stringify({ status: nextStatus }),
                                    })
                                    showToast('Donation status updated')
                                    loadTabData('donations')
                                  } catch (err) {
                                    showToast(err.message, true)
                                  }
                                }}
                              />
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
              </div>
            </>
          )}

          {activeTab === 'settings' && (
            <div className="grid-2">
              <div className="card">
                <div className="card-head">
                  <div>
                    <h3 className="card-title">Maintenance Notice</h3>
                    <p className="card-sub">Shown as a dismissible bottom banner in desktop app</p>
                  </div>
                  <span className={`badge ${maintenance.enabled ? 'badge-red' : ''}`}>
                    {maintenance.enabled ? 'Active' : 'Disabled'}
                  </span>
                </div>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 12, fontSize: 13 }}>
                  <input
                    type="checkbox"
                    checked={Boolean(maintenance.enabled)}
                    onChange={(e) => setMaintenance({ ...maintenance, enabled: e.target.checked })}
                  />
                  <span>Enable maintenance banner in desktop app</span>
                </label>
                <textarea
                  className="textarea"
                  placeholder="Maintenance message..."
                  value={maintenance.message || ''}
                  onChange={(e) => setMaintenance({ ...maintenance, message: e.target.value })}
                />
                <input
                  className="input"
                  style={{ marginTop: 10 }}
                  placeholder="Estimated completion (optional)"
                  value={maintenance.eta || ''}
                  onChange={(e) => setMaintenance({ ...maintenance, eta: e.target.value })}
                />
                <button
                  type="button"
                  className="btn btn-primary"
                  style={{ marginTop: 12 }}
                  onClick={async () => {
                    try {
                      await adminFetch('/v1/admin/settings', {
                        method: 'PUT',
                        body: JSON.stringify({
                          key: 'maintenance_mode',
                          value: maintenance,
                          is_public: true,
                        }),
                      })
                      showToast('Maintenance settings saved')
                      loadTabData('settings')
                    } catch (err) {
                      showToast(err.message, true)
                    }
                  }}
                >
                  <Settings size={14} /> Save Maintenance Notice
                </button>
              </div>

              <div className="card">
                <div className="card-head">
                  <div>
                    <h3 className="card-title">Global Desktop Settings</h3>
                    <p className="card-sub">Feature flags and minimum client version</p>
                  </div>
                </div>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 12, fontSize: 13 }}>
                  <input
                    type="checkbox"
                    checked={desktopConfig.update_enabled !== false}
                    onChange={(e) =>
                      setDesktopConfig({ ...desktopConfig, update_enabled: e.target.checked })
                    }
                  />
                  <span>Enable update checks in desktop app</span>
                </label>
                <label className="muted">Current / Latest Version</label>
                <input
                  className="input"
                  placeholder="1.0.0"
                  style={{ margin: '6px 0 12px' }}
                  value={desktopConfig.latest_version || ''}
                  onChange={(e) =>
                    setDesktopConfig({ ...desktopConfig, latest_version: e.target.value })
                  }
                />
                <label className="muted">Minimum Supported Version</label>
                <input
                  className="input"
                  placeholder="1.0.0"
                  style={{ margin: '6px 0 12px' }}
                  value={desktopConfig.min_supported_version || '1.0.0'}
                  onChange={(e) =>
                    setDesktopConfig({ ...desktopConfig, min_supported_version: e.target.value })
                  }
                />
                <label className="muted">Download URL</label>
                <input
                  className="input"
                  placeholder="https://..."
                  style={{ margin: '6px 0 12px' }}
                  value={desktopConfig.download_url || ''}
                  onChange={(e) =>
                    setDesktopConfig({ ...desktopConfig, download_url: e.target.value })
                  }
                />
                <label className="muted">Release Notes</label>
                <textarea
                  className="input"
                  rows={3}
                  placeholder="Bug fixes and performance improvements..."
                  style={{ margin: '6px 0 12px', resize: 'vertical' }}
                  value={desktopConfig.release_notes || ''}
                  onChange={(e) =>
                    setDesktopConfig({ ...desktopConfig, release_notes: e.target.value })
                  }
                />
                <label style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 8, fontSize: 13 }}>
                  <input
                    type="checkbox"
                    checked={Boolean(desktopConfig.suggestions_enabled)}
                    onChange={(e) =>
                      setDesktopConfig({ ...desktopConfig, suggestions_enabled: e.target.checked })
                    }
                  />
                  <span>Allow user suggestions</span>
                </label>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 14, fontSize: 13 }}>
                  <input
                    type="checkbox"
                    checked={Boolean(desktopConfig.donations_enabled)}
                    onChange={(e) =>
                      setDesktopConfig({ ...desktopConfig, donations_enabled: e.target.checked })
                    }
                  />
                  <span>Show donation status in desktop app</span>
                </label>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={async () => {
                    try {
                      await adminFetch('/v1/admin/settings', {
                        method: 'PUT',
                        body: JSON.stringify({
                          key: 'desktop_config',
                          value: desktopConfig,
                          is_public: true,
                        }),
                      })
                      showToast('Global desktop settings saved')
                      loadTabData('settings')
                    } catch (err) {
                      showToast(err.message, true)
                    }
                  }}
                >
                  Save Global Settings
                </button>
              </div>
            </div>
          )}

          {activeTab === 'audit' && (
            <div className="card">
              <div className="toolbar">
                <div className="toolbar-group" style={{ flex: 1, minWidth: 220 }}>
                  <input
                    className="input"
                    style={{ maxWidth: 320 }}
                    placeholder="Filter by action, target, or role..."
                    value={auditSearch}
                    onChange={(e) => setAuditSearch(e.target.value)}
                  />
                  <CustomSelect
                    ariaLabel="Filter audit logs by action"
                    style={{ width: 190 }}
                    value={auditActionFilter}
                    onChange={setAuditActionFilter}
                    options={[
                      { value: 'all', label: 'All Actions' },
                      ...auditActions.map((act) => ({ value: act, label: act })),
                    ]}
                  />
                </div>
                <span className="muted">{filteredAuditLogs.length} entries</span>
              </div>

              {filteredAuditLogs.length === 0 ? (
                <div className="muted">No audit logs match this filter.</div>
              ) : (
                <div className="table-wrap">
                  <table className="table">
                    <thead>
                      <tr>
                        <th>Time</th>
                        <th>Action</th>
                        <th>Target</th>
                        <th>Actor Role</th>
                      </tr>
                    </thead>
                    <tbody>
                      {filteredAuditLogs.map((log) => (
                        <tr key={log.id}>
                          <td className="muted">{new Date(log.created_at).toLocaleString()}</td>
                          <td>
                            <span className="badge badge-cyan">{log.action}</span>
                          </td>
                          <td>
                            {log.target_type} {log.target_id ? `(${log.target_id})` : ''}
                          </td>
                          <td>
                            <span className={roleBadgeClass(log.actor_role)}>{log.actor_role}</span>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}
        </main>
      </div>

      {toast && (
        <div className={`toast ${toast.isError ? 'is-error' : ''}`} role="status">
          {toast.message}
        </div>
      )}
    </div>
  )
}
