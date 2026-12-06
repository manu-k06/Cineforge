import React, { useEffect, useMemo, useRef, useState } from 'react'
import { AlertTriangle, Bell, CheckCheck, Info, Megaphone, Sparkles } from 'lucide-react'

function getReadStorageKey(userId) {
  return `cineforge_read_announcements_${userId || 'guest'}`
}

function loadReadIds(userId) {
  try {
    const raw = localStorage.getItem(getReadStorageKey(userId))
    const parsed = raw ? JSON.parse(raw) : []
    return Array.isArray(parsed) ? parsed : []
  } catch {
    return []
  }
}

function saveReadIds(userId, ids) {
  try {
    localStorage.setItem(getReadStorageKey(userId), JSON.stringify(ids))
  } catch {
    // Ignore storage errors in restricted contexts
  }
}

function formatAnnouncementTime(iso) {
  if (!iso) return ''
  const ts = new Date(iso).getTime()
  if (!Number.isFinite(ts)) return ''
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000))
  if (diffSec < 60) return 'Just now'
  const mins = Math.floor(diffSec / 60)
  if (mins < 60) return `${mins}m ago`
  const hrs = Math.floor(mins / 60)
  if (hrs < 24) return `${hrs}h ago`
  return new Date(iso).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
}

function KindIcon({ kind }) {
  if (kind === 'warning' || kind === 'maintenance') {
    return <AlertTriangle size={14} color="#d9a441" aria-hidden="true" />
  }
  if (kind === 'release') {
    return <Sparkles size={14} color="#5b9cff" aria-hidden="true" />
  }
  if (kind === 'info') {
    return <Megaphone size={14} color="#9f3038" aria-hidden="true" />
  }
  return <Info size={14} color="#a1a8b0" aria-hidden="true" />
}

export default function NotificationsMenu({ announcements = [], user = null }) {
  const [isOpen, setIsOpen] = useState(false)
  const [readIds, setReadIds] = useState(() => loadReadIds(user?.id))
  const [expandedId, setExpandedId] = useState(null)

  const containerRef = useRef(null)
  const triggerRef = useRef(null)

  // Reload per-user/device read state whenever signed-in user changes
  useEffect(() => {
    setReadIds(loadReadIds(user?.id))
  }, [user?.id])

  // Public announcements are visible to everyone; account-targeted announcements only to matching signed-in user
  const visibleAnnouncements = useMemo(() => {
    return (announcements || []).filter((item) => {
      const targetId = item.target_user_id || item.user_id
      if (!targetId) return true
      return Boolean(user?.id && user.id === targetId)
    })
  }, [announcements, user?.id])

  const readSet = useMemo(() => new Set(readIds), [readIds])
  const unreadCount = useMemo(
    () => visibleAnnouncements.filter((a) => !readSet.has(a.id)).length,
    [visibleAnnouncements, readSet]
  )

  useEffect(() => {
    if (!isOpen) return

    const handleClickOutside = (e) => {
      if (containerRef.current && !containerRef.current.contains(e.target)) {
        setIsOpen(false)
      }
    }

    const handleKeyDown = (e) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        setIsOpen(false)
        triggerRef.current?.focus()
      }
    }

    document.addEventListener('mousedown', handleClickOutside)
    window.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('mousedown', handleClickOutside)
      window.removeEventListener('keydown', handleKeyDown)
    }
  }, [isOpen])

  const markAsRead = (id) => {
    if (readSet.has(id)) return
    const next = [...readIds, id]
    setReadIds(next)
    saveReadIds(user?.id, next)
  }

  const markAllAsRead = () => {
    if (visibleAnnouncements.length === 0) return
    const allIds = Array.from(new Set([...readIds, ...visibleAnnouncements.map((a) => a.id)]))
    setReadIds(allIds)
    saveReadIds(user?.id, allIds)
  }

  return (
    <div className="notifications-menu-wrap" ref={containerRef}>
      <button
        ref={triggerRef}
        type="button"
        className="icon-button notifications-trigger"
        onClick={() => setIsOpen((prev) => !prev)}
        aria-label={
          unreadCount > 0 ? `Notifications (${unreadCount} unread)` : 'Notifications'
        }
        aria-expanded={isOpen}
        aria-haspopup="dialog"
        title="Notifications"
      >
        <Bell size={16} aria-hidden="true" />
        {unreadCount > 0 && (
          <span className="notifications-unread-badge" aria-hidden="true">
            {unreadCount > 9 ? '9+' : unreadCount}
          </span>
        )}
      </button>

      {isOpen && (
        <div
          className="notifications-panel"
          role="dialog"
          aria-label="Notifications"
        >
          <div className="notifications-panel-head">
            <span className="notifications-panel-title">Notifications</span>
            {unreadCount > 0 && (
              <button
                type="button"
                className="notifications-mark-all"
                onClick={markAllAsRead}
              >
                <CheckCheck size={13} aria-hidden="true" />
                <span>Mark all as read</span>
              </button>
            )}
          </div>

          <div className="notifications-panel-list">
            {visibleAnnouncements.length === 0 ? (
              <div className="notifications-empty">You’re all caught up.</div>
            ) : (
              visibleAnnouncements.map((item) => {
                const isRead = readSet.has(item.id)
                const isExpanded = expandedId === item.id
                return (
                  <button
                    key={item.id}
                    type="button"
                    className={`notifications-item ${isRead ? 'is-read' : 'is-unread'}`}
                    onClick={() => {
                      markAsRead(item.id)
                      setExpandedId((prev) => (prev === item.id ? null : item.id))
                    }}
                  >
                    <div className="notifications-item-icon">
                      <KindIcon kind={item.kind} />
                    </div>
                    <div className="notifications-item-body">
                      <div className="notifications-item-top">
                        <strong className="notifications-item-title">{item.title}</strong>
                        <span className="notifications-item-time">
                          {formatAnnouncementTime(item.starts_at || item.created_at)}
                        </span>
                      </div>
                      <p
                        className={`notifications-item-preview ${isExpanded ? 'is-expanded' : ''}`}
                      >
                        {item.body}
                      </p>
                    </div>
                    {!isRead && <span className="notifications-item-dot" aria-label="Unread" />}
                  </button>
                )
              })
            )}
          </div>
        </div>
      )}
    </div>
  )
}
