import React, { useState } from 'react'
import { AlertTriangle, Megaphone, X } from 'lucide-react'

export default function AnnouncementBanner({ announcements = [] }) {
  const [dismissedIds, setDismissedIds] = useState(() => {
    try {
      const saved = sessionStorage.getItem('cineforge_dismissed_announcements')
      return saved ? JSON.parse(saved) : []
    } catch {
      return []
    }
  })

  const dismiss = (id) => {
    const next = [...dismissedIds, id]
    setDismissedIds(next)
    try {
      sessionStorage.setItem('cineforge_dismissed_announcements', JSON.stringify(next))
    } catch {}
  }

  const visibleAnnouncements = announcements.filter((a) => !dismissedIds.includes(a.id))

  if (visibleAnnouncements.length === 0) {
    return null
  }

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: '10px',
        padding: '12px var(--page-gutter) 0',
      }}
    >
      {visibleAnnouncements.slice(0, 2).map((item) => {
        const Icon = item.kind === 'warning' ? AlertTriangle : Megaphone
        return (
          <div
            key={item.id}
            role="status"
            style={{
              display: 'flex',
              alignItems: 'flex-start',
              justifyContent: 'space-between',
              gap: '12px',
              padding: '12px 16px',
              borderRadius: '10px',
              background: 'rgba(255, 255, 255, 0.05)',
              border: '1px solid rgba(255, 255, 255, 0.1)',
              color: 'rgba(255, 255, 255, 0.9)',
              fontSize: '0.87rem',
            }}
          >
            <div style={{ display: 'flex', alignItems: 'flex-start', gap: '10px' }}>
              <Icon size={16} style={{ marginTop: '2px', flexShrink: 0, color: '#e50914' }} />
              <div>
                <strong style={{ display: 'block', marginBottom: '2px' }}>{item.title}</strong>
                <span style={{ color: 'rgba(255, 255, 255, 0.7)' }}>{item.body}</span>
              </div>
            </div>
            <button
              type="button"
              aria-label="Dismiss announcement"
              onClick={() => dismiss(item.id)}
              style={{
                background: 'none',
                border: 'none',
                color: 'rgba(255, 255, 255, 0.5)',
                cursor: 'pointer',
                padding: '2px',
              }}
            >
              <X size={15} />
            </button>
          </div>
        )
      })}
    </div>
  )
}
