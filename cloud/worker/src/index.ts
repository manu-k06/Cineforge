import { Hono } from 'hono'
import { cors } from 'hono/cors'
import { z } from 'zod'
import {
  createSupabaseAdmin,
  rateLimit,
  requireAuth,
  requireMinRole,
  writeAuditLog,
} from './middleware'
import type { AppVariables, Env } from './types'

const app = new Hono<{ Bindings: Env; Variables: AppVariables }>()

app.use(
  '*',
  cors({
    origin: (origin, c) => {
      if (!origin) return origin
      const allowed = [
        ...(c.env.ADMIN_ORIGIN || '').split(','),
        ...(c.env.DESKTOP_ORIGINS || '').split(','),
      ]
        .map((s) => s.trim().replace(/\/$/, ''))
        .filter((s) => Boolean(s) && s !== '*')
      return allowed.includes(origin) ? origin : ''
    },
    allowMethods: ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'],
    allowHeaders: ['Authorization', 'Content-Type'],
    maxAge: 86400,
  })
)

app.get('/v1/health', (c) => {
  return c.json({ ok: true, service: 'cineforge-cloud-api' })
})

// ---------------------------------------------------------------------------
// Public / Desktop Bootstrap
// ---------------------------------------------------------------------------
app.get('/v1/bootstrap', rateLimit('bootstrap', 120, 60_000), async (c) => {
  const supabase = createSupabaseAdmin(c.env)
  const nowIso = new Date().toISOString()

  const [{ data: announcements }, { data: settings }] = await Promise.all([
    supabase
      .from('announcements')
      .select('id, title, body, kind, starts_at, ends_at, created_at')
      .eq('is_published', true)
      .or(`starts_at.is.null,starts_at.lte.${nowIso}`)
      .or(`ends_at.is.null,ends_at.gte.${nowIso}`)
      .order('created_at', { ascending: false })
      .limit(10),
    supabase
      .from('app_settings')
      .select('key, value')
      .eq('is_public', true),
  ])

  const settingsMap: Record<string, unknown> = {}
  for (const row of settings || []) {
    settingsMap[row.key] = row.value
  }

  return c.json({
    announcements: announcements || [],
    maintenance: settingsMap.maintenance_mode || { enabled: false, message: '', eta: '' },
    settings: settingsMap,
  })
})

// ---------------------------------------------------------------------------
// Authenticated Desktop User Endpoints
// ---------------------------------------------------------------------------
const preferencesSchema = z.object({
  full_name: z.string().trim().min(1).max(60).optional(),
  avatar_id: z.string().trim().min(1).max(40).optional(),
  preferences: z.record(z.unknown()).optional(),
})

app.get('/v1/me/preferences', requireAuth, async (c) => {
  const supabase = c.get('supabase')
  const { user, role, status } = c.get('auth')

  const { data: profile } = await supabase
    .from('profiles')
    .select('id, full_name, avatar_id, preferences')
    .eq('id', user.id)
    .maybeSingle()

  return c.json({
    user_id: user.id,
    email: user.email,
    role,
    status,
    preferences: profile || { id: user.id, full_name: null, avatar_id: null, preferences: {} },
  })
})

app.patch('/v1/me/preferences', requireAuth, rateLimit('prefs', 30, 60_000), async (c) => {
  const body = await c.req.json().catch(() => null)
  const parsed = preferencesSchema.safeParse(body)
  if (!parsed.success) {
    return c.json({ error: 'Invalid preferences payload.' }, 400)
  }

  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const updatePayload: Record<string, unknown> = {
    id: user.id,
    updated_at: new Date().toISOString(),
  }
  if (parsed.data.full_name !== undefined) updatePayload.full_name = parsed.data.full_name
  if (parsed.data.avatar_id !== undefined) updatePayload.avatar_id = parsed.data.avatar_id
  if (parsed.data.preferences !== undefined) updatePayload.preferences = parsed.data.preferences

  const { data, error } = await supabase
    .from('profiles')
    .upsert(updatePayload, { onConflict: 'id' })
    .select('id, full_name, avatar_id, preferences')
    .single()

  if (error) {
    return c.json({ error: 'Could not update preferences.' }, 500)
  }
  return c.json({ preferences: data })
})

const createSuggestionSchema = z.object({
  category: z.enum(['feature', 'bug', 'content', 'other']).default('feature'),
  title: z.string().trim().min(3).max(160),
  description: z.string().trim().min(5).max(2000),
})

app.get('/v1/me/suggestions', requireAuth, async (c) => {
  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const { data, error } = await supabase
    .from('suggestions')
    .select('id, category, title, description, status, admin_note, created_at, updated_at')
    .eq('user_id', user.id)
    .order('created_at', { ascending: false })
    .limit(50)

  if (error) return c.json({ error: 'Failed to load suggestions.' }, 500)
  return c.json({ suggestions: data || [] })
})

app.post('/v1/me/suggestions', requireAuth, rateLimit('suggestions', 10, 60_000), async (c) => {
  const body = await c.req.json().catch(() => null)
  const parsed = createSuggestionSchema.safeParse(body)
  if (!parsed.success) {
    return c.json({ error: 'Please provide a valid title and description.' }, 400)
  }

  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const { data, error } = await supabase
    .from('suggestions')
    .insert({
      user_id: user.id,
      category: parsed.data.category,
      title: parsed.data.title,
      description: parsed.data.description,
    })
    .select('id, category, title, description, status, admin_note, created_at, updated_at')
    .single()

  if (error) return c.json({ error: 'Could not submit suggestion.' }, 500)
  return c.json({ suggestion: data }, 201)
})

app.get('/v1/me/donations', requireAuth, async (c) => {
  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const { data, error } = await supabase
    .from('donations')
    .select('id, provider, provider_reference, amount_cents, currency, status, donated_at')
    .eq('user_id', user.id)
    .order('donated_at', { ascending: false })
    .limit(50)

  if (error) return c.json({ error: 'Failed to load donation history.' }, 500)
  return c.json({ donations: data || [] })
})

const heartbeatSchema = z.object({
  activity_state: z
    .enum(['idle', 'browsing', 'searching', 'watching', 'offline'])
    .default('browsing'),
  telegram_connected: z.boolean().optional(),
  event: z.enum(['heartbeat', 'search']).optional().default('heartbeat'),
})

app.post('/v1/me/heartbeat', requireAuth, rateLimit('heartbeat', 45, 60_000), async (c) => {
  const body = await c.req.json().catch(() => null)
  const parsed = heartbeatSchema.safeParse(body || {})
  if (!parsed.success) {
    return c.json({ error: 'Invalid heartbeat payload.' }, 400)
  }

  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const now = new Date()
  const nowIso = now.toISOString()
  const fiveMinsAgoIso = new Date(now.getTime() - 5 * 60 * 1000).toISOString()

  const { data: prevPresence } = await supabase
    .from('user_presence')
    .select('activity_state, last_seen_at')
    .eq('user_id', user.id)
    .maybeSingle()

  const wasWatchingRecently =
    Boolean(prevPresence) &&
    prevPresence!.activity_state === 'watching' &&
    prevPresence!.last_seen_at >= fiveMinsAgoIso

  const isWatchingNow = parsed.data.activity_state === 'watching'
  const streamsStarted = isWatchingNow && !wasWatchingRecently ? 1 : 0
  const streamsCompleted = !isWatchingNow && wasWatchingRecently ? 1 : 0
  const searchesDelta = parsed.data.event === 'search' ? 1 : 0

  const upsertPayload: Record<string, unknown> = {
    user_id: user.id,
    activity_state: parsed.data.activity_state,
    last_seen_at: nowIso,
    updated_at: nowIso,
  }
  if (typeof parsed.data.telegram_connected === 'boolean') {
    upsertPayload.telegram_connected = parsed.data.telegram_connected
  }

  const { error } = await supabase
    .from('user_presence')
    .upsert(upsertPayload, { onConflict: 'user_id' })

  if (error) {
    return c.json({ error: 'Could not update presence.' }, 500)
  }

  if (searchesDelta > 0) {
    await supabase.rpc('increment_daily_searches').then(
      () => {},
      () => {}
    )
  }

  const { count: activeCount } = await supabase
    .from('user_presence')
    .select('user_id', { count: 'exact', head: true })
    .gte('last_seen_at', fiveMinsAgoIso)
    .neq('activity_state', 'offline')

  await supabase
    .rpc('record_hourly_activity', {
      p_searches: searchesDelta,
      p_streams_started: streamsStarted,
      p_streams_completed: streamsCompleted,
      p_active_users: activeCount || 0,
    })
    .then(
      () => {},
      () => {}
    )

  // Opportunistically prune stale presence rows older than 7 days
  const staleCutoff = new Date(now.getTime() - 7 * 24 * 60 * 60 * 1000).toISOString()
  await supabase.from('user_presence').delete().lt('last_seen_at', staleCutoff)

  return c.json({ ok: true, last_seen_at: nowIso })
})

// ---------------------------------------------------------------------------
// Server-Enforced Admin Endpoints (/v1/admin/*)
// ---------------------------------------------------------------------------
app.use('/v1/admin/*', requireAuth, rateLimit('admin', 90, 60_000), requireMinRole('moderator'))

app.get('/v1/admin/me', (c) => {
  const { user, role, status } = c.get('auth')
  return c.json({
    user_id: user.id,
    email: user.email,
    role,
    status,
  })
})

interface UserStatsSummary {
  totalUsers: number
  newUsersCurrent: number
  newUsersPrevious: number
  recentSignups: Array<{ id: string; created_at: string }>
}

async function getUserStatsSummary(
  supabase: ReturnType<typeof createSupabaseAdmin>,
  rangeStartIso: string,
  prevRangeStartIso: string
): Promise<UserStatsSummary> {
  let totalUsers = 0
  let newUsersCurrent = 0
  let newUsersPrevious = 0
  const recentSignups: Array<{ id: string; created_at: string }> = []

  let page = 1
  const perPage = 1000
  while (page <= 20) {
    const { data, error } = await supabase.auth.admin.listUsers({ page, perPage })
    if (error || !data?.users) break
    totalUsers += data.users.length
    for (const u of data.users) {
      if (!u.created_at) continue
      if (u.created_at >= rangeStartIso) {
        newUsersCurrent += 1
        if (recentSignups.length < 10) {
          recentSignups.push({ id: u.id, created_at: u.created_at })
        }
      } else if (u.created_at >= prevRangeStartIso) {
        newUsersPrevious += 1
      }
    }
    if (data.users.length < perPage) break
    page += 1
  }

  recentSignups.sort((a, b) => (a.created_at < b.created_at ? 1 : -1))
  return {
    totalUsers,
    newUsersCurrent,
    newUsersPrevious,
    recentSignups: recentSignups.slice(0, 6),
  }
}

app.get('/v1/admin/dashboard', async (c) => {
  const supabase = c.get('supabase')
  const rawRange = c.req.query('range')
  const range: '24h' | '7d' | '30d' =
    rawRange === '7d' || rawRange === '30d' ? rawRange : '24h'

  const now = new Date()
  const rangeMs =
    range === '30d'
      ? 30 * 24 * 60 * 60 * 1000
      : range === '7d'
        ? 7 * 24 * 60 * 60 * 1000
        : 24 * 60 * 60 * 1000

  const rangeStartIso = new Date(now.getTime() - rangeMs).toISOString()
  const prevRangeStartIso = new Date(now.getTime() - rangeMs * 2).toISOString()
  const fiveMinsAgoIso = new Date(now.getTime() - 5 * 60 * 1000).toISOString()
  const todayUtcDate = now.toISOString().slice(0, 10)
  const yesterdayUtcDate = new Date(now.getTime() - 24 * 60 * 60 * 1000).toISOString().slice(0, 10)
  const startOfDayIso = `${todayUtcDate}T00:00:00.000Z`
  const startOfMonthIso = `${todayUtcDate.slice(0, 7)}-01T00:00:00.000Z`
  const prevMonthDate = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - 1, 1))
  const startOfPrevMonthIso = prevMonthDate.toISOString()

  const [
    userStats,
    { data: presenceRows, error: presenceError },
    { data: dailyMetricsRows },
    { data: hourlyRows },
    { data: succeededDonations },
    { count: openSuggestionsCount },
    { data: recentLogs },
    { data: recentAnnouncements },
    { data: recentSuggestions },
    { data: recentDonations },
  ] = await Promise.all([
    getUserStatsSummary(supabase, rangeStartIso, prevRangeStartIso),
    supabase
      .from('user_presence')
      .select('activity_state, telegram_connected, last_seen_at'),
    supabase
      .from('daily_usage_metrics')
      .select('day_utc, searches_count')
      .in('day_utc', [todayUtcDate, yesterdayUtcDate]),
    supabase
      .from('hourly_usage_metrics')
      .select('bucket_utc, searches_count, streams_started_count, streams_completed_count, active_users_peak')
      .gte('bucket_utc', rangeStartIso)
      .order('bucket_utc', { ascending: true }),
    supabase
      .from('donations')
      .select('amount_cents, currency, donated_at')
      .eq('status', 'succeeded'),
    supabase
      .from('suggestions')
      .select('id', { count: 'exact', head: true })
      .in('status', ['pending', 'under_review', 'planned']),
    supabase
      .from('audit_logs')
      .select('id, action, target_type, target_id, actor_role, created_at')
      .order('created_at', { ascending: false })
      .limit(12),
    supabase
      .from('announcements')
      .select('id, title, kind, is_published, created_at')
      .eq('is_published', true)
      .order('created_at', { ascending: false })
      .limit(6),
    supabase
      .from('suggestions')
      .select('id, category, status, created_at')
      .order('created_at', { ascending: false })
      .limit(6),
    supabase
      .from('donations')
      .select('id, provider, amount_cents, currency, status, donated_at')
      .order('donated_at', { ascending: false })
      .limit(6),
  ])

  let activeNow = 0
  let activeToday = 0
  let currentlyStreaming = 0
  let telegramConnectedTotal = 0
  let lastHeartbeatAt: string | null = null
  const breakdown = {
    browsing: 0,
    searching: 0,
    watching: 0,
    offline_stale: 0,
  }

  for (const row of presenceRows || []) {
    if (!lastHeartbeatAt || row.last_seen_at > lastHeartbeatAt) {
      lastHeartbeatAt = row.last_seen_at
    }
    if (row.telegram_connected) {
      telegramConnectedTotal += 1
    }
    if (row.last_seen_at >= startOfDayIso) {
      activeToday += 1
    }
    const isWithin5m = row.last_seen_at >= fiveMinsAgoIso
    if (isWithin5m && row.activity_state !== 'offline') {
      activeNow += 1
      if (row.activity_state === 'watching') {
        currentlyStreaming += 1
        breakdown.watching += 1
      } else if (row.activity_state === 'searching') {
        breakdown.searching += 1
      } else {
        breakdown.browsing += 1
      }
    } else {
      breakdown.offline_stale += 1
    }
  }

  const dailyMap = new Map((dailyMetricsRows || []).map((r) => [r.day_utc, r.searches_count]))
  const searchesToday = dailyMap.get(todayUtcDate) || 0
  const searchesYesterday = dailyMap.has(yesterdayUtcDate) ? dailyMap.get(yesterdayUtcDate)! : null

  const donationTotalsByCurrency: Record<string, number> = {}
  const donationsThisMonthByCurrency: Record<string, number> = {}
  const donationsLastMonthByCurrency: Record<string, number> = {}

  for (const d of succeededDonations || []) {
    donationTotalsByCurrency[d.currency] = (donationTotalsByCurrency[d.currency] || 0) + d.amount_cents
    if (d.donated_at >= startOfMonthIso) {
      donationsThisMonthByCurrency[d.currency] =
        (donationsThisMonthByCurrency[d.currency] || 0) + d.amount_cents
    } else if (d.donated_at >= startOfPrevMonthIso) {
      donationsLastMonthByCurrency[d.currency] =
        (donationsLastMonthByCurrency[d.currency] || 0) + d.amount_cents
    }
  }

  type SeriesPoint = {
    bucket: string
    label: string
    active_users: number
    searches: number
    streams_started: number
    streams_completed: number
  }

  let series: SeriesPoint[] = []
  const rawHourly = hourlyRows || []
  if (rawHourly.length > 0) {
    if (range === '24h') {
      series = rawHourly.map((row) => ({
        bucket: row.bucket_utc,
        label: row.bucket_utc.slice(11, 16),
        active_users: row.active_users_peak || 0,
        searches: row.searches_count || 0,
        streams_started: row.streams_started_count || 0,
        streams_completed: row.streams_completed_count || 0,
      }))
    } else {
      const byDay = new Map<string, SeriesPoint>()
      for (const row of rawHourly) {
        const dayKey = row.bucket_utc.slice(0, 10)
        const existing = byDay.get(dayKey) || {
          bucket: `${dayKey}T00:00:00.000Z`,
          label: dayKey.slice(5),
          active_users: 0,
          searches: 0,
          streams_started: 0,
          streams_completed: 0,
        }
        existing.active_users = Math.max(existing.active_users, row.active_users_peak || 0)
        existing.searches += row.searches_count || 0
        existing.streams_started += row.streams_started_count || 0
        existing.streams_completed += row.streams_completed_count || 0
        byDay.set(dayKey, existing)
      }
      series = Array.from(byDay.values())
    }
  }

  // Sanitized unified activity feed (never exposes Telegram data, stream URLs, search text, or PII)
  const feed: Array<{
    id: string
    type: 'new_user' | 'announcement' | 'suggestion' | 'donation' | 'setting' | 'admin'
    title: string
    detail: string
    actor: string
    timestamp: string
  }> = []

  for (const u of userStats.recentSignups) {
    feed.push({
      id: `user-${u.id}`,
      type: 'new_user',
      title: 'New user registered',
      detail: 'Verified account created',
      actor: 'auth',
      timestamp: u.created_at,
    })
  }
  for (const a of recentAnnouncements || []) {
    feed.push({
      id: `ann-${a.id}`,
      type: 'announcement',
      title: 'Announcement published',
      detail: `${a.title} (${a.kind})`,
      actor: 'admin',
      timestamp: a.created_at,
    })
  }
  for (const s of recentSuggestions || []) {
    feed.push({
      id: `sug-${s.id}`,
      type: 'suggestion',
      title: 'Suggestion submitted',
      detail: `Category: ${s.category} · Status: ${s.status}`,
      actor: 'user',
      timestamp: s.created_at,
    })
  }
  for (const d of recentDonations || []) {
    feed.push({
      id: `don-${d.id}`,
      type: 'donation',
      title: 'Donation recorded',
      detail: `${(d.amount_cents / 100).toFixed(2)} ${d.currency} via ${d.provider} (${d.status})`,
      actor: d.provider,
      timestamp: d.donated_at,
    })
  }
  for (const log of recentLogs || []) {
    const isSetting = log.action === 'settings.update'
    feed.push({
      id: `log-${log.id}`,
      type: isSetting ? 'setting' : 'admin',
      title: isSetting ? 'Admin setting changed' : log.action,
      detail: `${log.target_type}${log.target_id ? ` (${log.target_id})` : ''}`,
      actor: log.actor_role,
      timestamp: log.created_at,
    })
  }

  feed.sort((a, b) => (a.timestamp < b.timestamp ? 1 : -1))

  return c.json({
    range,
    system: {
      status: presenceError ? 'degraded' : 'healthy',
      api_ok: true,
      last_heartbeat_at: lastHeartbeatAt,
    },
    summary: {
      total_users: userStats.totalUsers,
      active_now: activeNow,
      active_today: activeToday,
      currently_streaming: currentlyStreaming,
      searches_today: searchesToday,
      telegram_connected: telegramConnectedTotal,
      donation_totals_by_currency: donationTotalsByCurrency,
      donations_this_month_by_currency: donationsThisMonthByCurrency,
      open_suggestions: openSuggestionsCount || 0,
      previous: {
        new_users_current: userStats.newUsersCurrent,
        new_users_previous: userStats.newUsersPrevious,
        searches_yesterday: searchesYesterday,
        donations_last_month_by_currency: donationsLastMonthByCurrency,
      },
    },
    breakdown,
    series,
    recent_activity: feed.slice(0, 20),
    generated_at: now.toISOString(),
  })
})

app.get('/v1/admin/dashboard/activity', async (c) => {
  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('audit_logs')
    .select('id, action, target_type, actor_role, created_at')
    .order('created_at', { ascending: false })
    .limit(12)

  if (error) return c.json({ error: 'Failed to load recent activity.' }, 500)
  return c.json({ recent_activity: data || [] })
})

// Users & Roles
app.get('/v1/admin/users', requireMinRole('admin'), async (c) => {
  const supabase = c.get('supabase')
  const { data: usersRes, error } = await supabase.auth.admin.listUsers({ page: 1, perPage: 100 })
  if (error) return c.json({ error: 'Failed to list users.' }, 500)

  const [{ data: roles }, { data: profiles }] = await Promise.all([
    supabase.from('user_roles').select('user_id, role, status, updated_at'),
    supabase.from('profiles').select('id, full_name, avatar_id'),
  ])

  const roleMap = new Map((roles || []).map((r) => [r.user_id, r]))
  const profileMap = new Map((profiles || []).map((p) => [p.id, p]))

  const users = (usersRes?.users || []).map((u) => {
    const r = roleMap.get(u.id)
    const p = profileMap.get(u.id)
    return {
      id: u.id,
      email: u.email,
      display_name: p?.full_name || null,
      role: r?.role || 'user',
      status: r?.status || 'active',
      created_at: u.created_at,
      last_sign_in_at: u.last_sign_in_at,
    }
  })

  return c.json({ users })
})

const updateUserSchema = z.object({
  role: z.enum(['user', 'moderator', 'admin', 'super_admin']).optional(),
  status: z.enum(['active', 'suspended']).optional(),
})

// Higher number = more privileged. Used to stop lower-ranked actors from
// modifying peers or superiors (e.g. an admin suspending a super_admin).
const ROLE_RANK: Record<string, number> = {
  user: 0,
  moderator: 1,
  admin: 2,
  super_admin: 3,
}

app.patch('/v1/admin/users/:id', requireMinRole('admin'), async (c) => {
  const targetId = c.req.param('id')
  const body = await c.req.json().catch(() => null)
  const parsed = updateUserSchema.safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid user update payload.' }, 400)

  const { user, role: actorRole } = c.get('auth')
  if (parsed.data.role && actorRole !== 'super_admin') {
    return c.json({ error: 'Only super_admin can change user roles.' }, 403)
  }
  if (targetId === user.id && parsed.data.status === 'suspended') {
    return c.json({ error: 'Cannot suspend your own account.' }, 400)
  }

  const supabase = c.get('supabase')
  const { data: existing } = await supabase
    .from('user_roles')
    .select('role, status')
    .eq('user_id', targetId)
    .maybeSingle()

  const actorRank = ROLE_RANK[actorRole] ?? 0
  const targetRank = ROLE_RANK[existing?.role ?? 'user'] ?? 0
  if (targetRank >= actorRank) {
    return c.json(
      { error: 'Cannot modify a user with equal or higher privileges.' },
      403
    )
  }

  const nextRole = parsed.data.role ?? existing?.role ?? 'user'
  const nextStatus = parsed.data.status ?? existing?.status ?? 'active'

  const { data, error } = await supabase
    .from('user_roles')
    .upsert(
      {
        user_id: targetId,
        role: nextRole,
        status: nextStatus,
        updated_by: user.id,
        updated_at: new Date().toISOString(),
      },
      { onConflict: 'user_id' }
    )
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to update user.' }, 500)

  await writeAuditLog(c, 'user.update', 'user', targetId, {
    role: nextRole,
    status: nextStatus,
  })
  return c.json({ user_role: data })
})

// Announcements
const announcementSchema = z.object({
  title: z.string().trim().min(1).max(160),
  body: z.string().trim().min(1).max(2000),
  kind: z.enum(['info', 'release', 'maintenance', 'warning']).default('info'),
  is_published: z.boolean().default(false),
  starts_at: z.string().datetime().nullable().optional(),
  ends_at: z.string().datetime().nullable().optional(),
})

app.get('/v1/admin/announcements', async (c) => {
  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('announcements')
    .select('*')
    .order('created_at', { ascending: false })
  if (error) return c.json({ error: 'Failed to load announcements.' }, 500)
  return c.json({ announcements: data || [] })
})

app.post('/v1/admin/announcements', requireMinRole('admin'), async (c) => {
  const body = await c.req.json().catch(() => null)
  const parsed = announcementSchema.safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid announcement payload.' }, 400)

  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const { data, error } = await supabase
    .from('announcements')
    .insert({ ...parsed.data, created_by: user.id })
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to create announcement.' }, 500)
  await writeAuditLog(c, 'announcement.create', 'announcement', data.id, {
    title: data.title,
    is_published: data.is_published,
  })
  return c.json({ announcement: data }, 201)
})

app.patch('/v1/admin/announcements/:id', requireMinRole('admin'), async (c) => {
  const id = c.req.param('id')
  const body = await c.req.json().catch(() => null)
  const parsed = announcementSchema.partial().safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid announcement update.' }, 400)

  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('announcements')
    .update({ ...parsed.data, updated_at: new Date().toISOString() })
    .eq('id', id)
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to update announcement.' }, 500)
  await writeAuditLog(c, 'announcement.update', 'announcement', id, parsed.data)
  return c.json({ announcement: data })
})

app.delete('/v1/admin/announcements/:id', requireMinRole('admin'), async (c) => {
  const id = c.req.param('id')
  const supabase = c.get('supabase')
  const { error } = await supabase.from('announcements').delete().eq('id', id)
  if (error) return c.json({ error: 'Failed to delete announcement.' }, 500)
  await writeAuditLog(c, 'announcement.delete', 'announcement', id)
  return c.json({ deleted: true })
})

// Suggestions
const updateSuggestionSchema = z.object({
  status: z.enum(['pending', 'under_review', 'planned', 'completed', 'declined']),
  admin_note: z.string().trim().max(1000).nullable().optional(),
})

app.get('/v1/admin/suggestions', async (c) => {
  const supabase = c.get('supabase')
  const statusFilter = c.req.query('status')
  let query = supabase
    .from('suggestions')
    .select('*')
    .order('created_at', { ascending: false })
    .limit(200)

  if (statusFilter && statusFilter !== 'all') {
    query = query.eq('status', statusFilter)
  }

  const { data, error } = await query
  if (error) return c.json({ error: 'Failed to load suggestions.' }, 500)
  return c.json({ suggestions: data || [] })
})

app.patch('/v1/admin/suggestions/:id', async (c) => {
  const id = c.req.param('id')
  const body = await c.req.json().catch(() => null)
  const parsed = updateSuggestionSchema.safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid suggestion status payload.' }, 400)

  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const { data, error } = await supabase
    .from('suggestions')
    .update({
      status: parsed.data.status,
      admin_note: parsed.data.admin_note ?? null,
      reviewed_by: user.id,
      updated_at: new Date().toISOString(),
    })
    .eq('id', id)
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to update suggestion.' }, 500)
  await writeAuditLog(c, 'suggestion.review', 'suggestion', id, { status: parsed.data.status })
  return c.json({ suggestion: data })
})

// Donations
const createDonationSchema = z.object({
  user_id: z.string().uuid().nullable().optional(),
  provider: z.enum(['stripe', 'razorpay', 'kofi', 'manual']),
  provider_reference: z.string().trim().min(3).max(160),
  amount_cents: z.number().int().positive().max(100_000_000),
  currency: z.string().trim().length(3).transform((s) => s.toUpperCase()),
  status: z.enum(['pending', 'succeeded', 'failed', 'refunded']).default('succeeded'),
  note: z.string().trim().max(240).nullable().optional(),
})

app.get('/v1/admin/donations', requireMinRole('admin'), async (c) => {
  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('donations')
    .select('id, user_id, provider, provider_reference, amount_cents, currency, status, note, donated_at, created_at')
    .order('donated_at', { ascending: false })
    .limit(200)

  if (error) return c.json({ error: 'Failed to load donations.' }, 500)

  const totalsByCurrency: Record<string, number> = {}
  for (const row of data || []) {
    if (row.status === 'succeeded') {
      totalsByCurrency[row.currency] = (totalsByCurrency[row.currency] || 0) + row.amount_cents
    }
  }

  return c.json({
    donations: data || [],
    totals_by_currency: totalsByCurrency,
  })
})

app.post('/v1/admin/donations', requireMinRole('admin'), async (c) => {
  const body = await c.req.json().catch(() => null)
  const parsed = createDonationSchema.safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid donation payload.' }, 400)

  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('donations')
    .insert(parsed.data)
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to record donation.' }, 500)
  await writeAuditLog(c, 'donation.create', 'donation', data.id, {
    provider: data.provider,
    amount_cents: data.amount_cents,
    currency: data.currency,
    status: data.status,
  })
  return c.json({ donation: data }, 201)
})

const updateDonationStatusSchema = z.object({
  status: z.enum(['pending', 'succeeded', 'failed', 'refunded']),
})

app.patch('/v1/admin/donations/:id', requireMinRole('admin'), async (c) => {
  const id = c.req.param('id')
  const body = await c.req.json().catch(() => null)
  const parsed = updateDonationStatusSchema.safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid donation status.' }, 400)

  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('donations')
    .update({ status: parsed.data.status })
    .eq('id', id)
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to update donation.' }, 500)
  await writeAuditLog(c, 'donation.update', 'donation', id, { status: parsed.data.status })
  return c.json({ donation: data })
})

// Global Settings & Maintenance
const updateSettingSchema = z.object({
  key: z.string().trim().min(1).max(64),
  value: z.record(z.unknown()),
  is_public: z.boolean().default(true),
})

app.get('/v1/admin/settings', requireMinRole('admin'), async (c) => {
  const supabase = c.get('supabase')
  const { data, error } = await supabase.from('app_settings').select('*').order('key')
  if (error) return c.json({ error: 'Failed to load settings.' }, 500)
  return c.json({ settings: data || [] })
})

app.put('/v1/admin/settings', requireMinRole('admin'), async (c) => {
  const body = await c.req.json().catch(() => null)
  const parsed = updateSettingSchema.safeParse(body)
  if (!parsed.success) return c.json({ error: 'Invalid setting payload.' }, 400)

  const supabase = c.get('supabase')
  const { user } = c.get('auth')
  const { data, error } = await supabase
    .from('app_settings')
    .upsert(
      {
        key: parsed.data.key,
        value: parsed.data.value,
        is_public: parsed.data.is_public,
        updated_by: user.id,
        updated_at: new Date().toISOString(),
      },
      { onConflict: 'key' }
    )
    .select('*')
    .single()

  if (error) return c.json({ error: 'Failed to save setting.' }, 500)
  await writeAuditLog(c, 'settings.update', 'app_settings', parsed.data.key, {
    is_public: parsed.data.is_public,
  })
  return c.json({ setting: data })
})

// Audit Logs
app.get('/v1/admin/audit-logs', requireMinRole('admin'), async (c) => {
  const supabase = c.get('supabase')
  const { data, error } = await supabase
    .from('audit_logs')
    .select('*')
    .order('created_at', { ascending: false })
    .limit(150)

  if (error) return c.json({ error: 'Failed to load audit logs.' }, 500)
  return c.json({ audit_logs: data || [] })
})

export default app
