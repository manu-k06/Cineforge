/**
 * Parses a semantic version string (e.g. "0.2.0", "v1.4.2-beta.1") into numeric components.
 * Returns null if the version cannot be parsed cleanly.
 */
export function parseSemver(raw) {
  if (typeof raw !== 'string') return null
  const cleaned = raw.trim().replace(/^v/i, '').split('+')[0]
  if (!cleaned) return null

  const [corePart, prePart = ''] = cleaned.split('-', 2)
  const segments = corePart.split('.')
  if (segments.length === 0 || segments.length > 3) return null

  const nums = segments.map((s) => (/^\d+$/.test(s) ? Number(s) : NaN))
  if (nums.some((n) => !Number.isFinite(n) || n < 0)) return null

  return {
    major: nums[0] ?? 0,
    minor: nums[1] ?? 0,
    patch: nums[2] ?? 0,
    prerelease: prePart ? prePart.split('.') : [],
  }
}

/**
 * Compares two semantic version strings.
 * Returns -1 if a < b, 0 if a == b, 1 if a > b, or null if either is invalid.
 */
export function compareSemver(a, b) {
  const pa = parseSemver(a)
  const pb = parseSemver(b)
  if (!pa || !pb) return null

  if (pa.major !== pb.major) return pa.major < pb.major ? -1 : 1
  if (pa.minor !== pb.minor) return pa.minor < pb.minor ? -1 : 1
  if (pa.patch !== pb.patch) return pa.patch < pb.patch ? -1 : 1

  // A release version has higher precedence than a pre-release version
  if (pa.prerelease.length === 0 && pb.prerelease.length === 0) return 0
  if (pa.prerelease.length === 0) return 1
  if (pb.prerelease.length === 0) return -1

  const len = Math.max(pa.prerelease.length, pb.prerelease.length)
  for (let i = 0; i < len; i++) {
    const x = pa.prerelease[i]
    const y = pb.prerelease[i]
    if (x === undefined) return -1
    if (y === undefined) return 1
    if (x === y) continue

    const xNum = /^\d+$/.test(x)
    const yNum = /^\d+$/.test(y)
    if (xNum && yNum) {
      return Number(x) < Number(y) ? -1 : 1
    }
    if (xNum !== yNum) return xNum ? -1 : 1
    return x < y ? -1 : 1
  }
  return 0
}

/**
 * Evaluates desktop_config update policy against the installed app version.
 * Returns { mode: 'required' | 'optional' | 'none', ... }.
 */
export function evaluateUpdatePolicy(installedVersion, desktopConfig) {
  if (!desktopConfig || typeof desktopConfig !== 'object') {
    return { mode: 'none' }
  }
  if (desktopConfig.update_enabled === false) {
    return { mode: 'none' }
  }
  if (!parseSemver(installedVersion)) {
    return { mode: 'none' }
  }

  const minSupported =
    typeof desktopConfig.min_supported_version === 'string'
      ? desktopConfig.min_supported_version.trim()
      : ''
  const latest =
    typeof desktopConfig.latest_version === 'string'
      ? desktopConfig.latest_version.trim()
      : ''
  const downloadUrl =
    typeof desktopConfig.download_url === 'string'
      ? desktopConfig.download_url.trim()
      : ''
  const releaseNotes =
    typeof desktopConfig.release_notes === 'string'
      ? desktopConfig.release_notes.trim()
      : ''

  if (minSupported) {
    const cmpMin = compareSemver(installedVersion, minSupported)
    if (cmpMin !== null && cmpMin < 0) {
      return {
        mode: 'required',
        installedVersion,
        requiredVersion: minSupported,
        latestVersion: latest || minSupported,
        downloadUrl,
        releaseNotes,
      }
    }
  }

  if (latest) {
    const cmpLatest = compareSemver(installedVersion, latest)
    if (cmpLatest !== null && cmpLatest < 0) {
      return {
        mode: 'optional',
        installedVersion,
        latestVersion: latest,
        downloadUrl,
        releaseNotes,
      }
    }
  }

  return { mode: 'none' }
}
