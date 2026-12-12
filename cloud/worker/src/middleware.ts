import { createClient } from '@supabase/supabase-js'
import type { Context, Next } from 'hono'
import type { AccountStatus, AppRole, AppVariables, Env } from './types'

const ROLE_WEIGHT: Record<AppRole, number> = {
  user: 0,
  moderator: 1,
  admin: 2,
  super_admin: 3,
}

// Per-isolate sliding-window rate limiter (pairs with Cloudflare edge WAF rules).
// This is advisory only: each isolate has its own counters, so it cannot enforce
// a global limit across Cloudflare's fleet.
const rateBuckets = new Map<string, { count: number; resetAt: number }>()
const RATE_BUCKET_SWEEP_INTERVAL_MS = 60_000
let lastRateBucketSweepAt = 0

// Drop expired buckets so the map cannot grow without bound with unique IPs.
function sweepExpiredRateBuckets(now: number) {
  if (now - lastRateBucketSweepAt < RATE_BUCKET_SWEEP_INTERVAL_MS) return
  lastRateBucketSweepAt = now
  for (const [key, bucket] of rateBuckets) {
    if (bucket.resetAt <= now) rateBuckets.delete(key)
  }
}

export function createSupabaseAdmin(env: Env) {
  return createClient(env.SUPABASE_URL, env.SUPABASE_SERVICE_ROLE_KEY, {
    auth: { persistSession: false, autoRefreshToken: false },
  })
}

async function hashIp(ip: string, salt: string): Promise<string> {
  const data = new TextEncoder().encode(`${salt}:${ip}`)
  const digest = await crypto.subtle.digest('SHA-256', data)
  return Array.from(new Uint8Array(digest))
    .slice(0, 12)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('')
}

export function rateLimit(prefix: string, maxRequests: number, windowMs: number) {
  return async (c: Context<{ Bindings: Env; Variables: AppVariables }>, next: Next) => {
    const ip = c.req.header('cf-connecting-ip') || c.req.header('x-forwarded-for') || 'unknown'
    const key = `${prefix}:${ip}`
    const now = Date.now()
    sweepExpiredRateBuckets(now)
    const bucket = rateBuckets.get(key)

    if (!bucket || bucket.resetAt <= now) {
      rateBuckets.set(key, { count: 1, resetAt: now + windowMs })
    } else if (bucket.count >= maxRequests) {
      return c.json({ error: 'Too many requests. Please try again shortly.' }, 429)
    } else {
      bucket.count += 1
    }

    await next()
  }
}

export async function requireAuth(
  c: Context<{ Bindings: Env; Variables: AppVariables }>,
  next: Next
) {
  const authHeader = c.req.header('authorization') || ''
  const token = authHeader.startsWith('Bearer ') ? authHeader.slice(7).trim() : ''
  if (!token) {
    return c.json({ error: 'Authentication required.' }, 401)
  }

  const supabase = createSupabaseAdmin(c.env)
  const { data, error } = await supabase.auth.getUser(token)
  if (error || !data?.user) {
    return c.json({ error: 'Invalid or expired session.' }, 401)
  }

  const { data: roleRow } = await supabase
    .from('user_roles')
    .select('role, status')
    .eq('user_id', data.user.id)
    .maybeSingle()

  const role = (roleRow?.role as AppRole) || 'user'
  const status = (roleRow?.status as AccountStatus) || 'active'

  if (status === 'suspended') {
    return c.json({ error: 'This account has been suspended.' }, 403)
  }

  const configuredSalt = (c.env.AUDIT_IP_SALT || '').trim()
  let reqHostname = ''
  try {
    reqHostname = new URL(c.req.url).hostname
  } catch {
    reqHostname = ''
  }
  const isLocalDev = reqHostname === 'localhost' || reqHostname === '127.0.0.1'

  if (!configuredSalt && !isLocalDev) {
    console.error('[Cineforge Cloud] Missing required AUDIT_IP_SALT secret in production environment.')
    return c.json({ error: 'Server configuration error.' }, 500)
  }

  const rawIp = c.req.header('cf-connecting-ip') || c.req.header('x-forwarded-for') || 'unknown'
  const ipHash = await hashIp(rawIp, configuredSalt || 'cineforge-local-dev-salt')

  c.set('supabase', supabase)
  c.set('auth', { user: data.user, role, status, ipHash })
  await next()
}

export function requireMinRole(minRole: AppRole) {
  return async (c: Context<{ Bindings: Env; Variables: AppVariables }>, next: Next) => {
    const auth = c.get('auth')
    if (!auth || ROLE_WEIGHT[auth.role] < ROLE_WEIGHT[minRole]) {
      return c.json({ error: 'Forbidden: insufficient permissions.' }, 403)
    }
    await next()
  }
}

export async function writeAuditLog(
  c: Context<{ Bindings: Env; Variables: AppVariables }>,
  action: string,
  targetType: string,
  targetId: string | null | undefined,
  metadata: Record<string, unknown> = {}
) {
  const supabase = c.get('supabase')
  const auth = c.get('auth')
  await supabase.from('audit_logs').insert({
    actor_id: auth.user.id,
    actor_role: auth.role,
    action,
    target_type: targetType,
    target_id: targetId ?? null,
    metadata,
    ip_hash: auth.ipHash,
  })
}
