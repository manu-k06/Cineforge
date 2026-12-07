import React, { useState } from 'react'
import { ArrowRight, CheckCircle2, Download, Film, Power, Sparkles, X } from 'lucide-react'
import { isSafeExternalUrl, openExternalUrl } from '../utils/openExternalUrl'
import './UpdatePrompt.css'

async function quitDesktopApp() {
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    await getCurrentWindow().close()
  } catch {
    window.close()
  }
}

function formatVersionLabel(raw) {
  if (typeof raw !== 'string' || !raw.trim()) return 'v0.1.0'
  return `v${raw.trim().replace(/^v/i, '')}`
}

function parseReleaseNoteItems(raw) {
  if (typeof raw !== 'string' || !raw.trim()) return []
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim().replace(/^(?:[-*•]+|\d+[.)])\s*/, '').trim())
    .filter(Boolean)
    .slice(0, 3)
}

export function ForcedUpdateScreen({ policy }) {
  const [downloadStatus, setDownloadStatus] = useState('idle') // 'idle' | 'opened' | 'missing' | 'failed'
  const [isOpening, setIsOpening] = useState(false)
  const [logoError, setLogoError] = useState(false)

  const currentVersion = formatVersionLabel(policy?.installedVersion)
  const newVersion = formatVersionLabel(policy?.latestVersion || policy?.requiredVersion)
  const releaseNoteItems = parseReleaseNoteItems(policy?.releaseNotes)

  const handleDownload = async () => {
    if (isOpening) return
    setIsOpening(true)
    try {
      const result = await openExternalUrl(policy?.downloadUrl)
      if (result.ok) {
        setDownloadStatus('opened')
      } else if (result.reason === 'invalid') {
        setDownloadStatus('missing')
      } else {
        setDownloadStatus('failed')
      }
    } finally {
      setIsOpening(false)
    }
  }

  return (
    <div className="forced-update-backdrop">
      <div
        className="forced-update-card"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="forced-update-title"
        aria-describedby="forced-update-subtitle"
      >
        <div className="forced-update-accent-line" aria-hidden="true" />

        <div className="forced-update-brand">
          {!logoError ? (
            <img
              className="forced-update-brand-mark"
              src="/assets/images/cineforge-icon.png"
              alt="Cineforge"
              onError={() => setLogoError(true)}
            />
          ) : (
            <span className="forced-update-brand-fallback" aria-hidden="true">
              <Film size={15} />
            </span>
          )}
          <span className="forced-update-brand-name">Cineforge</span>
        </div>

        <header className="forced-update-header">
          <h1 id="forced-update-title" className="forced-update-title">
            Cineforge needs an update
          </h1>
          <p id="forced-update-subtitle" className="forced-update-subtitle">
            Please install the latest version to continue watching.
          </p>
        </header>

        <div className="forced-update-versions" aria-label="Version comparison">
          <div className="forced-update-version-cell">
            <span className="forced-update-version-label">Your version</span>
            <span className="forced-update-version-value">{currentVersion}</span>
          </div>

          <div className="forced-update-version-arrow" aria-hidden="true">
            <ArrowRight size={16} />
          </div>

          <div className="forced-update-version-cell forced-update-version-cell--new">
            <span className="forced-update-version-label">New version</span>
            <span className="forced-update-version-value forced-update-version-value--new">
              {newVersion}
            </span>
          </div>
        </div>

        {releaseNoteItems.length > 0 && (
          <section className="forced-update-notes" aria-label="New in this version">
            <h2 className="forced-update-notes-title">New in this version</h2>
            <ul className="forced-update-notes-list">
              {releaseNoteItems.map((item, idx) => (
                <li key={idx} className="forced-update-notes-item">
                  {item}
                </li>
              ))}
            </ul>
          </section>
        )}

        {downloadStatus === 'opened' && (
          <div className="forced-update-status forced-update-status--opened" role="status">
            <CheckCircle2 size={16} aria-hidden="true" />
            <span>The download has opened in your browser.</span>
          </div>
        )}

        {downloadStatus === 'missing' && (
          <div className="forced-update-status forced-update-status--missing" role="status">
            <span>Please visit the official Cineforge website to download the latest version.</span>
          </div>
        )}

        {downloadStatus === 'failed' && (
          <div className="forced-update-status forced-update-status--missing" role="alert">
            <span>We couldn’t open your browser automatically. Please try again.</span>
          </div>
        )}

        <div className="forced-update-actions">
          <button
            type="button"
            className="forced-update-btn forced-update-btn--primary"
            onClick={handleDownload}
            disabled={isOpening}
            autoFocus
          >
            <Download size={16} aria-hidden="true" />
            <span>{isOpening ? 'Opening...' : 'Update Cineforge'}</span>
          </button>

          <button
            type="button"
            className="forced-update-btn forced-update-btn--secondary"
            onClick={quitDesktopApp}
          >
            <Power size={15} aria-hidden="true" />
            <span>Quit</span>
          </button>
        </div>
      </div>
    </div>
  )
}

export function OptionalUpdateBanner({ policy }) {
  const [dismissedVersion, setDismissedVersion] = useState(() => {
    try {
      return sessionStorage.getItem('cineforge_dismissed_optional_update') || ''
    } catch {
      return ''
    }
  })
  const [bannerStatus, setBannerStatus] = useState('idle') // 'idle' | 'opened' | 'error'
  const [isOpening, setIsOpening] = useState(false)

  if (!policy || policy.mode !== 'optional' || dismissedVersion === policy.latestVersion) {
    return null
  }

  const handleDismiss = () => {
    setDismissedVersion(policy.latestVersion)
    try {
      sessionStorage.setItem('cineforge_dismissed_optional_update', policy.latestVersion)
    } catch {}
  }

  const handleOptionalDownload = async () => {
    if (isOpening) return
    setIsOpening(true)
    try {
      const result = await openExternalUrl(policy?.downloadUrl)
      setBannerStatus(result.ok ? 'opened' : 'error')
    } finally {
      setIsOpening(false)
    }
  }

  return (
    <aside
      className="maintenance-banner"
      role="status"
      aria-live="polite"
      aria-label="Update available"
      style={{
        borderTopColor: 'rgba(91, 156, 255, 0.42)',
        background: 'linear-gradient(90deg, rgba(13, 16, 23, 0.96), rgba(20, 27, 41, 0.96), rgba(13, 16, 23, 0.96))',
      }}
    >
      <div className="maintenance-banner-content">
        <span
          className="maintenance-banner-badge"
          style={{
            background: 'rgba(91, 156, 255, 0.16)',
            borderColor: 'rgba(91, 156, 255, 0.4)',
            color: '#93beff',
          }}
        >
          <Sparkles size={13} aria-hidden="true" />
          <span>Update Available</span>
        </span>
        <p className="maintenance-banner-message">
          Cineforge v{policy.latestVersion} is available{policy.releaseNotes ? ` — ${policy.releaseNotes}` : '.'}
          {bannerStatus === 'opened' ? ' The download has opened in your browser.' : ''}
          {bannerStatus === 'error' ? ' We couldn’t open your browser automatically. Please try again.' : ''}
        </p>
        {isSafeExternalUrl(policy.downloadUrl) && (
          <button
            type="button"
            onClick={handleOptionalDownload}
            disabled={isOpening}
            style={{
              padding: '4px 10px',
              borderRadius: '6px',
              border: '1px solid rgba(91, 156, 255, 0.4)',
              background: 'rgba(91, 156, 255, 0.18)',
              color: '#dbeafe',
              fontSize: '12px',
              fontWeight: 600,
              cursor: isOpening ? 'default' : 'pointer',
              opacity: isOpening ? 0.7 : 1,
            }}
          >
            {isOpening ? 'Opening...' : 'Update Now'}
          </button>
        )}
      </div>

      <button
        type="button"
        className="maintenance-banner-close"
        aria-label="Dismiss update notification"
        onClick={handleDismiss}
      >
        <X size={16} aria-hidden="true" />
      </button>
    </aside>
  )
}
