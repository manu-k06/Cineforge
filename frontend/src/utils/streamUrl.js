/**
 * Returns true when a stream URL cannot be trusted after an app restart.
 *
 * Tunnel URLs rotate, and the local Rust backend signs stream URLs with a
 * per-launch key and binds them to a per-launch port. Persisting either kind
 * makes "Continue Watching" try to open a dead URL, so both are treated as
 * ephemeral and re-resolved through the saved `start_payload` instead.
 */
export function isEphemeralStreamUrl(url) {
  if (!url || typeof url !== 'string') return false
  const lower = url.toLowerCase()
  if (
    lower.includes('trycloudflare.com') ||
    lower.includes('loca.lt') ||
    lower.includes('ngrok') ||
    lower.includes('pinggy') ||
    lower.includes('serveo') ||
    lower.includes('.tunnel.')
  ) {
    return true
  }

  try {
    const parsed = new URL(lower, 'http://localhost')
    const isLoopback =
      parsed.hostname === '127.0.0.1' ||
      parsed.hostname === 'localhost' ||
      parsed.hostname === '::1' ||
      parsed.hostname === '[::1]'
    if (isLoopback && parsed.pathname.includes('/api/stream')) {
      return true
    }
  } catch {
    // Not a parseable URL: keep existing behaviour (treat as reusable).
  }

  return false
}

/**
 * Adds the `d=true` download flag to a stream URL without corrupting URLs that
 * have no query string (`?` vs `&`).
 */
export function buildDownloadUrl(streamUrl) {
  if (!streamUrl) return ''
  try {
    const parsed = new URL(streamUrl)
    parsed.searchParams.set('d', 'true')
    return parsed.toString()
  } catch {
    return `${streamUrl}${streamUrl.includes('?') ? '&' : '?'}d=true`
  }
}
