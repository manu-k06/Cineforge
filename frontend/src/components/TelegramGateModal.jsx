import React, { useEffect, useState } from 'react'
import { Send, X } from 'lucide-react'

export default function TelegramGateModal({ isOpen, onConnect, onClose }) {
  const [wordmarkError, setWordmarkError] = useState(false)

  useEffect(() => {
    if (!isOpen) return
    const handleKey = (e) => {
      if (e.key === 'Escape') onClose?.()
    }
    window.addEventListener('keydown', handleKey)
    return () => window.removeEventListener('keydown', handleKey)
  }, [isOpen, onClose])

  if (!isOpen) return null

  return (
    <div
      className="auth-modal-backdrop"
      onClick={onClose}
      role="presentation"
    >
      <div
        className="auth-modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="telegram-gate-title"
        aria-describedby="telegram-gate-desc"
        onClick={(e) => e.stopPropagation()}
        style={{ maxWidth: '420px' }}
      >
        <div className="auth-modal-accent-line" aria-hidden="true" />

        <div className="auth-modal-header auth-modal-header--compact">
          <div className="auth-modal-brand-block">
            <div className="auth-modal-brand">
              {!wordmarkError ? (
                <img
                  className="auth-modal-brand-wordmark"
                  src="/assets/images/cineforge-wordmark.png"
                  alt="Cineforge"
                  onError={() => setWordmarkError(true)}
                />
              ) : (
                <span className="auth-modal-brand-text">Cineforge</span>
              )}
            </div>
          </div>
          <button
            type="button"
            className="auth-modal-close"
            onClick={onClose}
            aria-label="Close"
          >
            <X size={18} aria-hidden="true" />
          </button>
        </div>

        <div className="auth-confirm-view">
          <div
            className="auth-confirm-envelope"
            aria-hidden="true"
            style={{
              background: 'rgba(159, 48, 56, 0.14)',
              borderColor: 'rgba(159, 48, 56, 0.36)',
            }}
          >
            <Send size={24} />
          </div>

          <div className="auth-confirm-copy">
            <h3 id="telegram-gate-title" className="auth-confirm-title">
              Connect Telegram to watch
            </h3>
            <p id="telegram-gate-desc" className="auth-confirm-body">
              Cineforge uses Telegram to securely deliver your streams.
            </p>
          </div>

          <div className="auth-confirm-actions">
            <button
              type="button"
              className="auth-confirm-primary"
              onClick={onConnect}
              autoFocus
            >
              <Send size={15} aria-hidden="true" />
              <span>Connect Telegram</span>
            </button>

            <button
              type="button"
              className="auth-confirm-secondary"
              onClick={onClose}
            >
              Not now
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}
