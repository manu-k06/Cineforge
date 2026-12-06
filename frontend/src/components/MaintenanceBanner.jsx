import React, { useState } from 'react'
import { Wrench, X } from 'lucide-react'

const DISMISSED_MAINTENANCE_KEY = 'cineforge_dismissed_maintenance_message'

function getNormalizedMessage(maintenance) {
  return typeof maintenance?.message === 'string' ? maintenance.message.trim() : ''
}

function getNormalizedEta(maintenance) {
  return typeof maintenance?.eta === 'string' ? maintenance.eta.trim() : ''
}

/**
 * Stremio-inspired fixed bottom maintenance notice banner.
 * Dismissing hides the current maintenance message across refreshes,
 * while any newly updated message automatically reappears.
 */
export default function MaintenanceBanner({ maintenance }) {
  const [dismissedMessage, setDismissedMessage] = useState(() => {
    try {
      return localStorage.getItem(DISMISSED_MAINTENANCE_KEY) || ''
    } catch {
      return ''
    }
  })

  const message = getNormalizedMessage(maintenance)
  const eta = getNormalizedEta(maintenance)
  const isEnabled = Boolean(maintenance?.enabled && message)

  if (!isEnabled || dismissedMessage === message) {
    return null
  }

  const handleDismiss = () => {
    setDismissedMessage(message)
    try {
      localStorage.setItem(DISMISSED_MAINTENANCE_KEY, message)
    } catch {
      // Ignore storage failures in restricted environments
    }
  }

  return (
    <aside
      className="maintenance-banner"
      role="status"
      aria-live="polite"
      aria-label="Maintenance notice"
    >
      <div className="maintenance-banner-content">
        <span className="maintenance-banner-badge">
          <Wrench size={13} aria-hidden="true" />
          <span>Maintenance</span>
        </span>
        <p className="maintenance-banner-message">{message}</p>
        {eta && <span className="maintenance-banner-eta">ETA: {eta}</span>}
      </div>

      <button
        type="button"
        className="maintenance-banner-close"
        aria-label="Dismiss maintenance notice"
        title="Dismiss maintenance notice"
        onClick={handleDismiss}
      >
        <X size={16} aria-hidden="true" />
      </button>
    </aside>
  )
}
