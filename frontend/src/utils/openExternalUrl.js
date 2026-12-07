import { isDesktopApp } from '../services/api'

/**
 * Validates external URLs.
 * Defaults to strict HTTPS-only; mailto: is allowed only when explicitly opted in.
 */
export function isSafeExternalUrl(raw, { allowMailto = false } = {}) {
  if (typeof raw !== 'string' || !raw.trim()) return false
  try {
    const parsed = new URL(raw.trim())
    if (parsed.protocol === 'https:') return true
    if (allowMailto && parsed.protocol === 'mailto:' && parsed.pathname.includes('@')) {
      return true
    }
    return false
  } catch {
    return false
  }
}

/**
 * Opens a validated external URL via the Tauri opener plugin on desktop,
 * or window.open / navigation in standard browser mode.
 */
export async function openExternalUrl(url, { allowMailto = false } = {}) {
  if (!isSafeExternalUrl(url, { allowMailto })) {
    return { ok: false, reason: 'invalid' }
  }

  const safeUrl = url.trim()
  try {
    if (isDesktopApp()) {
      const { openUrl } = await import('@tauri-apps/plugin-opener')
      await openUrl(safeUrl)
      return { ok: true }
    }

    if (safeUrl.toLowerCase().startsWith('mailto:')) {
      window.location.href = safeUrl
      return { ok: true }
    }

    const opened = window.open(safeUrl, '_blank', 'noopener,noreferrer')
    if (!opened) {
      return { ok: false, reason: 'open_failed' }
    }
    return { ok: true }
  } catch {
    return { ok: false, reason: 'open_failed' }
  }
}
