import { supabase } from './supabase'

const CLOUD_API_URL = (import.meta?.env?.VITE_CLOUD_API_URL || '').replace(/\/$/, '')
const DESKTOP_CONFIG_CACHE_KEY = 'cineforge_cached_desktop_config'

export const isCloudApiConfigured = Boolean(CLOUD_API_URL)

export function loadCachedDesktopConfig() {
  try {
    const raw = localStorage.getItem(DESKTOP_CONFIG_CACHE_KEY)
    if (!raw) return null
    const parsed = JSON.parse(raw)
    return parsed && typeof parsed === 'object' ? parsed : null
  } catch {
    return null
  }
}

function saveCachedDesktopConfig(config) {
  if (!config || typeof config !== 'object') return
  try {
    localStorage.setItem(DESKTOP_CONFIG_CACHE_KEY, JSON.stringify(config))
  } catch {
    // Ignore storage quota / private mode errors
  }
}

async function getAccessToken() {
  if (!supabase) return null
  const { data } = await supabase.auth.getSession()
  return data?.session?.access_token || null
}

async function cloudFetch(path, options = {}, requireAuth = false, timeoutMs = 7000) {
  if (!CLOUD_API_URL) return null
  const headers = {
    'Content-Type': 'application/json',
    ...(options.headers || {}),
  }

  if (requireAuth) {
    const token = await getAccessToken()
    if (!token) throw new Error('Please sign in to continue.')
    headers.Authorization = `Bearer ${token}`
  }

  const controller = new AbortController()
  const timeout = setTimeout(() => controller.abort(), timeoutMs)
  try {
    const res = await fetch(`${CLOUD_API_URL}${path}`, {
      ...options,
      headers,
      signal: controller.signal,
    })
    const payload = await res.json().catch(() => ({}))
    if (!res.ok) {
      throw new Error(payload?.error || `Cloud request failed (${res.status})`)
    }
    return payload
  } finally {
    clearTimeout(timeout)
  }
}

export async function fetchCloudBootstrap() {
  const cachedDesktopConfig = loadCachedDesktopConfig()
  const fallback = {
    announcements: [],
    maintenance: { enabled: false, message: '', eta: '' },
    settings: cachedDesktopConfig ? { desktop_config: cachedDesktopConfig } : {},
    ok: false,
  }
  if (!CLOUD_API_URL) {
    return fallback
  }
  try {
    const payload = await cloudFetch('/v1/bootstrap', { method: 'GET' }, false, 4500)
    if (payload?.settings?.desktop_config) {
      saveCachedDesktopConfig(payload.settings.desktop_config)
    }
    return {
      announcements: Array.isArray(payload?.announcements) ? payload.announcements : [],
      maintenance: payload?.maintenance || { enabled: false, message: '', eta: '' },
      settings: payload?.settings || {},
      ok: true,
    }
  } catch {
    return fallback
  }
}

export async function fetchMySuggestions() {
  if (!CLOUD_API_URL) return { suggestions: [] }
  return cloudFetch('/v1/me/suggestions', { method: 'GET' }, true)
}

export async function submitMySuggestion({ category, title, description }) {
  return cloudFetch(
    '/v1/me/suggestions',
    {
      method: 'POST',
      body: JSON.stringify({ category, title, description }),
    },
    true
  )
}

export async function fetchMyDonations() {
  if (!CLOUD_API_URL) return { donations: [] }
  return cloudFetch('/v1/me/donations', { method: 'GET' }, true)
}

export async function syncCloudPreferences(preferences) {
  if (!CLOUD_API_URL) return null
  try {
    return await cloudFetch(
      '/v1/me/preferences',
      {
        method: 'PATCH',
        body: JSON.stringify(preferences),
      },
      true
    )
  } catch {
    return null
  }
}

export async function sendCloudHeartbeat({
  activityState = 'browsing',
  telegramConnected,
  event = 'heartbeat',
  keepalive = false,
} = {}) {
  if (!CLOUD_API_URL) return null
  if (typeof navigator !== 'undefined' && navigator.onLine === false) return null
  try {
    const token = await getAccessToken()
    if (!token) return null
    const body = {
      activity_state: activityState,
      event,
      ...(typeof telegramConnected === 'boolean' ? { telegram_connected: telegramConnected } : {}),
    }
    const res = await fetch(`${CLOUD_API_URL}/v1/me/heartbeat`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify(body),
      keepalive,
    })
    return res.ok ? await res.json().catch(() => null) : null
  } catch {
    return null
  }
}
