import React, { useState } from 'react'
import { Shield, X } from 'lucide-react'

export default function Footer({ onTabChange }) {
  const [isLegalOpen, setIsLegalOpen] = useState(false)

  const handleHome = () => {
    if (onTabChange) {
      onTabChange('home')
      window.scrollTo({ top: 0, behavior: 'smooth' })
    }
  }

  return (
    <>
      <footer className="site-footer">
        <div className="footer-centered-inner">
          <div className="footer-centered-brand">
            <button
              type="button"
              className="footer-brand-header"
              onClick={handleHome}
            >
              <img
                className="brand-image"
                src="/assets/images/cineforge-icon.png"
                alt="Cineforge"
                onError={(e) => {
                  e.target.style.display = 'none'
                }}
              />
              <strong>Cineforge</strong>
            </button>
            <p className="footer-tagline">Your personal movie and TV library</p>
          </div>

          <div className="footer-bottom-meta">
            <span>&copy; 2026 Cineforge</span>
            <span className="footer-dot" aria-hidden="true">&middot;</span>
            <button
              type="button"
              className="footer-legal-link"
              onClick={() => setIsLegalOpen(true)}
            >
              Legal
            </button>
          </div>
        </div>
      </footer>

      {isLegalOpen && (
        <div className="delivery-modal-backdrop" onClick={() => setIsLegalOpen(false)}>
          <div className="dmca-modal-content" onClick={(e) => e.stopPropagation()}>
            <div className="dmca-modal-header">
              <div className="dmca-modal-title">
                <Shield size={18} className="text-red" />
                <h3>Legal &amp; DMCA Notice</h3>
              </div>
              <button
                type="button"
                className="dmca-modal-close"
                onClick={() => setIsLegalOpen(false)}
                aria-label="Close modal"
              >
                <X size={18} />
              </button>
            </div>

            <div className="dmca-modal-body">
              <p>
                <strong>Cineforge</strong> operates strictly as a client-side metadata and playback
                interface. No video media is hosted, stored, or transcoded on Cineforge servers.
              </p>
              <p>
                All media streams and metadata come from user-configured third-party sources and
                public metadata catalogs.
              </p>

              <div className="dmca-modal-footer">
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => setIsLegalOpen(false)}
                >
                  Close
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </>
  )
}
