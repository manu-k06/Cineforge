/**
 * Utility helpers for formatting metadata, resolutions, sizes, and poster themes
 */

// Parse candidate title to extract cleaned movie title, year, resolution, and audio
export function parseMovieMetadata(rawTitle, rawDetails = '') {
  const combined = `${rawTitle} ${rawDetails}`

  // Realistic year threshold (1900 to currentYear + 2)
  const maxYear = new Date().getFullYear() + 2
  let year = ''

  // 1. Explicit parenthesized/bracketed year: (2017) or [1982]
  const parenYearMatch = combined.match(/[\(\[]\s*(19\d\d|20[0-2]\d)\s*[\)\]]/)
  if (parenYearMatch) {
    const y = parseInt(parenYearMatch[1], 10)
    if (y >= 1900 && y <= maxYear) {
      year = String(y)
    }
  }

  // 2. Trailing or standalone release year
  if (!year) {
    const matches = Array.from(combined.matchAll(/\b(19\d\d|20[0-2]\d)\b/g))
    if (matches.length > 0) {
      const lastMatch = matches[matches.length - 1]
      const y = parseInt(lastMatch[1], 10)
      if (y >= 1900 && y <= maxYear) {
        if (!(matches.length === 1 && lastMatch.index === 0 && combined.trim().split(/\s+/).length > 1)) {
          year = String(y)
        }
      }
    }
  }

  // Resolution detection (underscore-safe boundaries)
  let resolution = '1080P'
  if (/(?:^|[^a-z0-9])(4k|2160p|uhd)(?=[^a-z0-9]|$)/i.test(combined)) {
    resolution = '4K UHD'
  } else if (/(?:^|[^a-z0-9])(1080p|fhd)(?=[^a-z0-9]|$)/i.test(combined)) {
    resolution = '1080P'
  } else if (/(?:^|[^a-z0-9])(720p|hd)(?=[^a-z0-9]|$)/i.test(combined)) {
    resolution = '720P'
  } else if (/(?:^|[^a-z0-9])(480p|sd)(?=[^a-z0-9]|$)/i.test(combined)) {
    resolution = '480P'
  }

  // Codec / Quality detection
  const tags = []
  if (/hevc|x265|h\.?265/i.test(combined)) tags.push('HEVC')
  if (/hdr|dolby|dovi/i.test(combined)) tags.push('HDR')
  if (/dual\s*audio|multi/i.test(combined)) tags.push('Dual Audio')
  if (/remux|bluray/i.test(combined)) tags.push('BluRay')

  let codec = ''
  if (/h\.?265|hevc|x265/i.test(combined)) {
    codec = /10[\s._-]?bit/i.test(combined) ? 'H.265 10bit' : 'HEVC'
  } else if (/h\.?264|x264|avc/i.test(combined)) {
    codec = 'H.264'
  } else if (/(?:^|[^a-z0-9])av1(?=[^a-z0-9]|$)/i.test(combined)) {
    codec = 'AV1'
  } else if (/10[\s._-]?bit/i.test(combined)) {
    codec = '10bit'
  }

  let source = ''
  if (/web-?dl/i.test(combined)) source = 'WEB-DL'
  else if (/webrip/i.test(combined)) source = 'WEBRip'
  else if (/remux/i.test(combined)) source = 'Remux'
  else if (/bluray|bdrip|brrip/i.test(combined)) source = 'BluRay'
  else if (/hdrip/i.test(combined)) source = 'HDRip'
  else if (/hdtv/i.test(combined)) source = 'HDTV'

  // Clean title
  let cleanTitle = rawTitle
    .replace(/\[\s*[\d\.]+\s*(?:MB|GB|GiB|MiB)\s*\]/gi, '')
    .replace(/\.(?:mkv|mp4|avi|webm|mov)$/i, '')
    .replace(/\b(?:mkv|mp4|avi|webm|mov)\b/gi, '')
    .replace(/(\d{4})(?=\d{3,4}p)/g, '$1 ')
    .replace(/@[\w\d_]+/g, '')
    .replace(/\b\d*(?:tamilmv|tamilblasters|cinemavilla|moviesda|filmywap|cineforge|spoty_xbot)[\w\.-]*/gi, '')
    .replace(/\[.*?\]|\(.*?\)/g, '')
    .replace(/\b(?:s\d{1,2}\s*[eex]\d{1,3}|season\s*\d+|s\d{1,2}|ep(?:isode)?\s*\d+)\b.*/i, '')
    .replace(/\b(?:eng|hin|tam|tel|mal)?(?:bray|bluray|bdrip|brrip|dvdrip|web-?dl|webrip|hdrip)?(?:\d{3,4}p)?(?:hevc|x264|x265)?\b/gi, '')
    .replace(/\b(1080p|720p|480p|2160p|4k|uhd|hevc|x264|x265|bluray|web-?dl|webrip|hdrip|hdtv|esubs?|dual\s*audio|multi\s*sub|proper|repack|org\s*audio)\b.*/i, '')
    .replace(/[._\-–—]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()

  if (year && cleanTitle.endsWith(year)) {
    const beforeYear = cleanTitle.slice(0, -year.length).trim()
    const isTitleNumber = /\b(2049|2077|2012|1917|2001|1984)\b/i.test(cleanTitle)
    if (beforeYear.length >= 2 && !isTitleNumber) {
      cleanTitle = beforeYear
    }
  }

  if (!cleanTitle || cleanTitle.length < 2) {
    cleanTitle = rawTitle.replace(/[._]/g, ' ').trim()
  }

  // Extract file size if available in details or title
  const sizeMatch = combined.match(/(\d+(\.\d+)?\s*(GB|MB|GiB|MiB))/i)
  const fileSize = sizeMatch ? sizeMatch[0] : ''

  return {
    cleanTitle,
    year,
    resolution,
    codec,
    source,
    fileSize,
    tags: tags.slice(0, 3),
  }
}

// Generate consistent cinematic gradient colors based on string hash
export function getPosterGradient(title) {
  const gradients = [
    'linear-gradient(135deg, #1f0b0b 0%, #3d1414 50%, #141414 100%)',
    'linear-gradient(135deg, #0d1b2a 0%, #1b263b 50%, #141414 100%)',
    'linear-gradient(135deg, #1b122c 0%, #2e1c4a 50%, #141414 100%)',
    'linear-gradient(135deg, #142217 0%, #1e3a24 50%, #141414 100%)',
    'linear-gradient(135deg, #2b1704 0%, #4a2707 50%, #141414 100%)',
  ]
  let hash = 0
  for (let i = 0; i < title.length; i++) {
    hash = title.charCodeAt(i) + ((hash << 5) - hash)
  }
  return gradients[Math.abs(hash) % gradients.length]
}

// Format bytes to human readable
export function formatBytes(bytes, decimals = 2) {
  if (!bytes || bytes === 0) return '0 B'
  const k = 1024
  const dm = decimals < 0 ? 0 : decimals
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.floor(Math.log(bytes) / Math.log(k))
  return parseFloat((bytes / Math.pow(k, i)).toFixed(dm)) + ' ' + sizes[i]
}

// Wrap TMDb image paths with Cloudflare wsrv.nl. Keep Cinemeta/Metahub URLs
// direct; they are already complete URLs on a different image service.
export function getOptimizedImageUrl(rawPath, size = 'w500') {
  if (!rawPath) return null
  let fullUrl = String(rawPath).trim()
  if (fullUrl.startsWith('/')) {
    fullUrl = `https://image.tmdb.org/t/p/${size}${fullUrl}`
  } else if (!fullUrl.startsWith('http://') && !fullUrl.startsWith('https://')) {
    fullUrl = `https://image.tmdb.org/t/p/${size}/${fullUrl}`
  }

  // If already proxied via wsrv.nl, return as is
  if (fullUrl.includes('wsrv.nl')) return fullUrl

  // Only proxy TMDb images. Rewriting other providers through wsrv.nl caused
  // Cinemeta poster URLs to fail in the desktop WebView.
  try {
    if (new URL(fullUrl).hostname !== 'image.tmdb.org') return fullUrl
  } catch {
    return fullUrl
  }

  // Proxy through Cloudflare-backed wsrv.nl edge CDN
  return `https://wsrv.nl/?url=${encodeURIComponent(fullUrl)}&output=webp`
}

// Convert a movie title into a clean URL-friendly slug: "Avengers: Endgame (2019)" -> "avengers-endgame"
export function titleToSlug(title) {
  if (!title) return ''
  return title
    .toLowerCase()
    .replace(/\[.*?\]|\(.*?\)/g, '') // remove parenthesized details
    .replace(/[^a-z0-9\s-]/gi, '')   // remove non-alphanumeric except spaces and dashes
    .trim()
    .replace(/[\s_-]+/g, '-')       // collapse multiple spaces/underscores into single dash
    .replace(/^-+|-+$/g, '')        // trim leading/trailing dashes
}

// Convert a URL slug back to a clean search query: "avengers-endgame" -> "avengers endgame"
export function slugToQuery(slug) {
  if (!slug) return ''
  return decodeURIComponent(slug).replace(/-/g, ' ').trim()
}

/**
 * Strict OTT/Digital Release Validator
 * Ensures only genuinely released titles with confirmed digital/home availability
 * are displayed in hero banners, rails, and catalogue listings.
 */
export function isOttReleased(m, options = {}) {
  if (!m) return false
  const title = m.title || m.name
  if (!title || typeof title !== 'string' || !title.trim()) return false

  // 1. Must have a valid poster (unreleased placeholder entries often lack real posters)
  const poster = m.poster_url || m.poster_path
  if (!poster) return false

  // 2. Reject unreleased status if present in metadata
  if (m.status) {
    const s = String(m.status).toLowerCase()
    if (s.includes('production') || s.includes('planned') || s.includes('rumored') || s.includes('announced')) {
      return false
    }
  }

  const today = new Date()
  const todayIso = today.toISOString().split('T')[0]
  const currentYear = today.getFullYear()

  // 3. Evaluate release date
  const rawDate = m.release_date || m.first_air_date
  if (rawDate) {
    // Strict future release cutoff
    if (rawDate > todayIso) return false

    // Theatrical to OTT gap: If released within the last 45 days,
    // require sufficient vote count (at least 150) to prove it has wide digital availability,
    // otherwise it is still in theatrical exclusivity.
    const relMs = new Date(rawDate).getTime()
    if (!isNaN(relMs)) {
      const daysSinceTheatrical = (today.getTime() - relMs) / (1000 * 60 * 60 * 24)
      const minVotesRecent = options.isRegional ? 35 : 150
      const voteCount = m.vote_count ?? 0
      if (daysSinceTheatrical < 45 && voteCount < minVotesRecent) {
        return false
      }
    }
  } else {
    // Missing release date: Check year
    const yr = parseInt(m.year || '0', 10)
    // If year is current or upcoming and date is missing, it is unreleased
    if (yr >= currentYear || yr < 1920) return false
  }

  // 4. Vote count confidence floor:
  // Community placeholders and fake unreleased entries on TMDb have very few votes (0 to 15).
  // Real OTT-released mainstream movies have >= 45 votes; regional titles have >= 25 votes.
  const voteCount = m.vote_count ?? 0
  const minVotesGeneral = options.isRegional ? 25 : (options.minVotes || 45)
  
  // For recent movies (from the last 2 years), require meeting the vote floor
  const releaseYear = parseInt(m.year || (rawDate ? rawDate.split('-')[0] : '0'), 10)
  if (releaseYear >= currentYear - 2) {
    if (voteCount < minVotesGeneral) {
      return false
    }
  }

  return true
}

/**
 * Validates catalog discovery items across both TMDb (with vote_count/release_date)
 * and Cinemeta (which omits vote_count and release_date on catalog entries).
 */
export function isCatalogItemValid(m) {
  if (!m) return false
  const title = m.title || m.name
  if (!title || typeof title !== 'string' || !title.trim()) return false
  if (!(m.poster_url || m.poster_path)) return false

  if (m.vote_count != null || m.release_date || m.first_air_date) {
    return isOttReleased(m)
  }

  if (m.status) {
    const s = String(m.status).toLowerCase()
    if (s.includes('production') || s.includes('planned') || s.includes('rumored') || s.includes('announced')) {
      return false
    }
  }

  if (m.year) {
    const yr = parseInt(m.year, 10)
    const currentYear = new Date().getFullYear()
    if (!Number.isNaN(yr) && (yr > currentYear || yr < 1920)) {
      return false
    }
  }

  return true
}

/**
 * Maps internal/backend stream search or delivery errors to clean, user-friendly
 * messages without exposing bot usernames, Telegram details, RPC/MTProto errors,
 * or internal pipeline state.
 */
export function sanitizeStreamsError(rawError, titleName = '') {
  const msg = String(rawError || '').toLowerCase()
  const cleanTitle = typeof titleName === 'string' ? titleName.trim() : ''

  if (
    msg.includes('join channel') ||
    msg.includes('requires membership') ||
    msg.includes('channel_requirement') ||
    msg.includes('requires access') ||
    msg.includes('subscribe')
  ) {
    return 'This title requires access before streams can be shown.'
  }

  if (
    msg.includes('timeout') ||
    msg.includes('timed out') ||
    msg.includes('took too long') ||
    msg.includes('aborted') ||
    msg.includes('deadline')
  ) {
    return 'The request took too long. Please try again.'
  }

  if (
    msg.includes('no exact match') ||
    msg.includes('no match') ||
    msg.includes('not found') ||
    msg.includes('no files') ||
    msg.includes('no streams') ||
    msg.includes('no playable') ||
    msg.includes('did not return') ||
    msg.includes('no results') ||
    msg.includes('0 results')
  ) {
    return cleanTitle
      ? `No streams were found for "${cleanTitle}".`
      : 'No streams were found for this title.'
  }

  return 'Streams are temporarily unavailable. Please try again.'
}

export function sanitizeStreamsWarning(rawWarning) {
  const msg = String(rawWarning || '').toLowerCase()
  if (msg.includes('timeout') || msg.includes('timed out')) {
    return 'Some stream sources took too long to respond. Showing available results.'
  }
  return 'Some stream sources are temporarily unavailable. Showing available results.'
}

export function categorizeLanguage(cand) {
  const l = (cand?.language || '').toLowerCase()
  const text = `${cand?.title || ''} ${cand?.display_text || ''} ${cand?.details || ''}`.toLowerCase()

  if (l.includes('multi') || l.includes('dual') || /\b(multi\s*audio|dual\s*audio|multi\s*lang)\b/i.test(text)) {
    return 'Multi Audio'
  }
  if (l.includes('english') || /\b(english|eng)\b/i.test(text)) {
    return 'English'
  }
  if (l.includes('tamil') || /\b(tamil|tam)\b/i.test(text)) {
    return 'Tamil'
  }
  if (l.includes('telugu') || /\b(telugu|tel|telug)\b/i.test(text)) {
    return 'Telugu'
  }
  if (l.includes('hindi') || /\b(hindi|hin)\b/i.test(text)) {
    return 'Hindi'
  }
  if (l.includes('malayalam') || /\b(malayalam|mal)\b/i.test(text)) {
    return 'Malayalam'
  }
  if (l.includes('kannada') || /\b(kannada|kan)\b/i.test(text)) {
    return 'Kannada'
  }
  if (/\b(pahe|psa|yts|yify|rarbg|eztv|galaxyrg|bluray|hevc|web-?dl|bdrip)\b/i.test(text)) {
    return 'English'
  }
  return 'Original / Other'
}

export function getLanguageBadgeInfo(category) {
  switch (category) {
    case 'English':
      return { label: 'English', cls: 'badge-lang-eng' }
    case 'Multi Audio':
      return { label: 'Multi Audio', cls: 'badge-lang-multi' }
    case 'Tamil':
      return { label: 'Tamil', cls: 'badge-lang-tam' }
    case 'Telugu':
      return { label: 'Telugu', cls: 'badge-lang-tel' }
    case 'Hindi':
      return { label: 'Hindi', cls: 'badge-lang-hin' }
    case 'Malayalam':
      return { label: 'Malayalam', cls: 'badge-lang-mal' }
    case 'Kannada':
      return { label: 'Kannada', cls: 'badge-lang-kan' }
    default:
      return { label: 'Original', cls: 'badge-lang-other' }
  }
}

function normalizeTitleTokens(str) {
  return String(str || '')
    .toLowerCase()
    .replace(/&/g, ' and ')
    .replace(/\b(?:[a-z]\.){2,}[a-z]?\.?/g, (m) => m.replace(/\./g, ''))
    .replace(/[^a-z0-9\s]/g, ' ')
    .replace(/\s+/g, ' ')
    .replace(/\b(?:[a-z]\s+){1,}[a-z]\b/g, (m) => m.replace(/\s+/g, ''))
    .trim()
}

const STOP_WORDS = new Set(['the', 'a', 'an', 'of', 'and', 'in', 'on', 'to'])

export function filterMatchingCandidates(candidates, selectedTitle) {
  if (!Array.isArray(candidates) || !selectedTitle?.title) return candidates || []
  const targetNorm = normalizeTitleTokens(selectedTitle.title)
  if (!targetNorm) return candidates

  const targetWords = targetNorm.split(' ').filter((w) => w && !STOP_WORDS.has(w))
  const effectiveTargetWords = targetWords.length > 0 ? targetWords : targetNorm.split(' ')
  const targetYear = selectedTitle.year ? parseInt(String(selectedTitle.year).slice(0, 4), 10) : null
  const isTv = selectedTitle.media_type === 'tv'

  const filtered = candidates.filter((cand) => {
    const raw = `${cand?.title || ''} ${cand?.display_text || ''}`
    const meta = parseMovieMetadata(cand?.title || '', cand?.display_text || cand?.details || '')
    const candCleanNorm = normalizeTitleTokens(meta.cleanTitle)
    const candFullNorm = normalizeTitleTokens(raw)

    // Year guard for movies when both years are known
    if (!isTv && targetYear && meta.year) {
      const candYear = parseInt(meta.year, 10)
      if (!isNaN(candYear) && Math.abs(targetYear - candYear) > 1) {
        return false
      }
    }

    if (candCleanNorm === targetNorm) return true
    if (effectiveTargetWords.length === 1) {
      const word = effectiveTargetWords[0]
      const cleanTokens = candCleanNorm.split(' ')
      return candCleanNorm === word || candCleanNorm.startsWith(`${word} `) || cleanTokens.includes(word)
    }

    const candWordSet = new Set(candFullNorm.split(' '))
    const matchedCount = effectiveTargetWords.filter((w) => candWordSet.has(w)).length
    return matchedCount === effectiveTargetWords.length
  })

  return filtered
}

export function extractSeasonEpisodeInfo(cand) {
  if (cand && (cand.season != null || cand.episode != null)) {
    const season = cand.season != null ? Number(cand.season) : null
    const episode = cand.episode != null ? Number(cand.episode) : null
    if (Number.isFinite(season) || Number.isFinite(episode)) {
      return {
        season: Number.isFinite(season) ? season : null,
        episode: Number.isFinite(episode) ? episode : null,
      }
    }
  }

  const text = [
    cand?.original_filename,
    cand?.display_text,
    cand?.title,
    cand?.details,
  ]
    .filter(Boolean)
    .join(' ')

  if (!text) return null

  const seMatch = text.match(/(?:^|[^a-z0-9])s0*(\d{1,2})[\s._-]*e0*(\d{1,3})(?=[^a-z0-9]|$)/i)
  if (seMatch) {
    return { season: parseInt(seMatch[1], 10), episode: parseInt(seMatch[2], 10) }
  }

  const seasonEpMatch = text.match(
    /(?:^|[^a-z0-9])season[\s._-]+0*(\d{1,2})[\s._-]+(?:episode|ep)[\s._-]+0*(\d{1,3})(?=[^a-z0-9]|$)/i
  )
  if (seasonEpMatch) {
    return { season: parseInt(seasonEpMatch[1], 10), episode: parseInt(seasonEpMatch[2], 10) }
  }

  const xMatch = text.match(/(?:^|[^a-z0-9])(\d{1,2})x0*(\d{1,3})(?=[^a-z0-9]|$)/i)
  if (xMatch) {
    return { season: parseInt(xMatch[1], 10), episode: parseInt(xMatch[2], 10) }
  }

  const sMatch = text.match(
    /(?:^|[^a-z0-9])(?:s0*(\d{1,2})|season[\s._-]+0*(\d{1,2}))(?=[^a-z0-9]|$)/i
  )
  const seasonOnly = sMatch ? parseInt(sMatch[1] || sMatch[2], 10) : null

  const epOnlyMatch = text.match(
    /(?:^|[^a-z0-9])(?:episode|ep)[\s._-]+0*(\d{1,3})(?=[^a-z0-9]|$)/i
  )
  if (epOnlyMatch) {
    return { season: seasonOnly, episode: parseInt(epOnlyMatch[1], 10) }
  }

  if (seasonOnly != null) {
    return { season: seasonOnly, episode: null }
  }

  return null
}

export function extractEpisodeTitle(cand) {
  if (typeof cand?.episode_title === 'string' && cand.episode_title.trim()) {
    return cand.episode_title.trim()
  }

  const raw = String(cand?.original_filename || cand?.display_text || '').trim()
  if (!raw) return ''

  const epToken = raw.match(
    /(?:^|[^a-z0-9])(?:s\d{1,2}[\s._-]*e\d{1,3}|season[\s._-]+\d{1,2}[\s._-]+(?:episode|ep)[\s._-]+\d{1,3}|\d{1,2}x\d{1,3}|(?:episode|ep)[\s._-]+\d{1,3})(?=[^a-z0-9]|$)/i
  )
  if (!epToken || epToken.index == null) return ''

  const tail = raw.slice(epToken.index + epToken[0].length)
  const techMatch = tail.match(
    /(?:^|[\s._-])(?:2160p|1080p|720p|480p|360p|4k|uhd|10bit|8bit|web-?dl|webrip|bluray|bdrip|brrip|hdrip|hdtv|h\.?26[45]|x26[45]|hevc|av1|aac|ddp|ac3|dual[\s._-]*audio|multi|@\w+|\.(?:mkv|mp4|avi|webm|mov))/i
  )
  const slice = techMatch && techMatch.index != null ? tail.slice(0, techMatch.index) : tail
  const cleaned = slice
    .replace(/[._]/g, ' ')
    .replace(/\s+/g, ' ')
    .replace(/^[\s\-–—]+|[\s\-–—]+$/g, '')
    .trim()

  return cleaned.length >= 2 ? cleaned : ''
}


