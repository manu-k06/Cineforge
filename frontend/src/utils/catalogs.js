// Catalog rails backed strictly by verified Cinemeta manifest catalogs & genres
// (https://v3-cinemeta.strem.io/manifest.json)
export const HOME_CATALOG_RAILS = [
  {
    id: 'popular-movies',
    title: 'Popular Movies',
    mediaType: 'movie',
    catalog: 'top',
    genre: null,
    route: '/movies',
  },
  {
    id: 'popular-tv-shows',
    title: 'Popular TV Shows',
    mediaType: 'tv',
    catalog: 'top',
    genre: null,
    route: '/series',
  },
  {
    id: 'featured-movies',
    title: 'Featured Movies',
    mediaType: 'movie',
    catalog: 'imdbRating',
    genre: null,
  },
  {
    id: 'featured-tv-shows',
    title: 'Featured TV Shows',
    mediaType: 'tv',
    catalog: 'imdbRating',
    genre: null,
  },
  {
    id: 'recent-movies',
    title: 'Recently Released Movies',
    mediaType: 'movie',
    catalog: 'year',
    genre: null,
  },
  {
    id: 'recent-tv-shows',
    title: 'Recently Released TV Shows',
    mediaType: 'tv',
    catalog: 'year',
    genre: null,
  },
  {
    id: 'genre-action',
    title: 'Action',
    mediaType: 'movie',
    catalog: 'top',
    genre: 'Action',
  },
  {
    id: 'genre-comedy',
    title: 'Comedy',
    mediaType: 'movie',
    catalog: 'top',
    genre: 'Comedy',
  },
  {
    id: 'genre-horror',
    title: 'Horror',
    mediaType: 'movie',
    catalog: 'top',
    genre: 'Horror',
  },
  {
    id: 'genre-sci-fi',
    title: 'Sci-Fi',
    mediaType: 'movie',
    catalog: 'top',
    genre: 'Sci-Fi',
  },
  {
    id: 'genre-thriller',
    title: 'Thriller',
    mediaType: 'movie',
    catalog: 'top',
    genre: 'Thriller',
  },
]

export const EXPLORE_CATALOGS = Object.fromEntries(
  HOME_CATALOG_RAILS.map((rail) => [rail.id, rail])
)

export function getHomeRailIdentity(item) {
  if (!item) return { primary: null, fallback: null, hasStableId: false }
  const mediaType = item.media_type === 'tv' || item.media_type === 'series' ? 'tv' : 'movie'
  const normTitle = String(item.clean_title || item.title || item.name || '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, ' ')
    .trim()
  const yrMatch = item.year ? String(item.year).match(/\d{4}/) : null
  const yr = yrMatch ? yrMatch[0] : ''
  const fallback = normTitle ? `title:${mediaType}:${normTitle}:${yr}` : null

  if (item.imdb_id) {
    return { primary: `imdb:${String(item.imdb_id).trim().toLowerCase()}`, fallback, hasStableId: true }
  }
  if (item.tmdb_id) {
    return { primary: `tmdb:${item.tmdb_id}`, fallback, hasStableId: true }
  }
  if (item.id) {
    return { primary: `id:${String(item.id).trim().toLowerCase()}`, fallback, hasStableId: true }
  }
  return { primary: fallback, fallback, hasStableId: false }
}

export function createHomeDedupeTracker(seedItems = []) {
  const seenPrimary = new Set()
  const seenNoIdFallback = new Set()
  const seenFallbackOfIds = new Set()

  const isDuplicate = (item) => {
    const { primary, fallback, hasStableId } = getHomeRailIdentity(item)
    if (!primary) return true
    if (hasStableId) {
      return seenPrimary.has(primary) || (fallback ? seenNoIdFallback.has(fallback) : false)
    }
    return seenNoIdFallback.has(primary) || (fallback ? seenFallbackOfIds.has(fallback) : false)
  }

  const claim = (item) => {
    const { primary, fallback, hasStableId } = getHomeRailIdentity(item)
    if (!primary) return
    if (hasStableId) {
      seenPrimary.add(primary)
      if (fallback) seenFallbackOfIds.add(fallback)
    } else {
      seenNoIdFallback.add(primary)
    }
  }

  for (const item of seedItems) {
    if (!isDuplicate(item)) {
      claim(item)
    }
  }

  return { isDuplicate, claim }
}
