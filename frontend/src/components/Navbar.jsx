import React, { useState, useRef, useEffect } from 'react'
import { useNavigate, useLocation } from 'react-router-dom'
import { Bookmark, LogOut, User, ChevronDown, MessageSquare, ShieldCheck } from 'lucide-react'
import { useAuth } from '../context/AuthContext'
import { useWatchHistory } from '../context/WatchHistoryContext'
import { getAvatarSrc, getAvatarInfo } from '../utils/avatars'
import AvatarPickerModal from './AvatarPickerModal'
import AccountCenterModal from './AccountCenterModal'
import CloudFeedbackModal from './CloudFeedbackModal'
import NotificationsMenu from './NotificationsMenu'
import WindowControls from './WindowControls'
import { isDesktopApp, getTelegramAuthStatus } from '../services/api'

export default function Navbar({
  onSearchClick,
  isBackendOnline,
  activeTab,
  setActiveTab,
  announcements = [],
}) {
  const navigate = useNavigate()
  const location = useLocation()
  const { user, profile, openAuthModal, signOut, updateProfile } = useAuth()
  const { watchlist } = useWatchHistory()
  const [isDropdownOpen, setIsDropdownOpen] = useState(false)
  const [isBrowseOpen, setIsBrowseOpen] = useState(false)
  const [isScrolled, setIsScrolled] = useState(false)
  const [isAvatarPickerOpen, setIsAvatarPickerOpen] = useState(false)
  const [isFeedbackModalOpen, setIsFeedbackModalOpen] = useState(false)
  const [isAccountCenterOpen, setIsAccountCenterOpen] = useState(() => {
    if (typeof window !== 'undefined') {
      const params = new URLSearchParams(window.location.search)
      return params.get('open_telegram') === '1' || params.get('open_qr') === '1'
    }
    return false
  })
  const [telegramStatus, setTelegramStatus] = useState(() => {
    if (typeof window !== 'undefined') {
      const param = new URLSearchParams(window.location.search).get('telegram')
      if (param === 'connected') {
        return {
          connected: true,
          status: 'connected',
          user: { first_name: 'Alex', last_name: 'V', username: 'alex_cineforge', phone: '+1 555 0199' },
        }
      }
    }
    return null
  })

  // Fetch desktop Telegram auth status on mount and whenever Cineforge user owner syncs
  useEffect(() => {
    const refreshTg = () => {
      if (isDesktopApp()) {
        getTelegramAuthStatus()
          .then((status) => setTelegramStatus(status))
          .catch(() => {})
      }
    }
    refreshTg()
    window.addEventListener('cineforge-telegram-owner-synced', refreshTg)
    return () => window.removeEventListener('cineforge-telegram-owner-synced', refreshTg)
  }, [user?.id])

  const dropdownRef = useRef(null)
  const browseRef = useRef(null)

  // Track scroll position to transition header from transparent gradient to frosted blur
  useEffect(() => {
    const handleScroll = () => {
      setIsScrolled(window.scrollY > 20)
    }
    window.addEventListener('scroll', handleScroll, { passive: true })
    return () => window.removeEventListener('scroll', handleScroll)
  }, [])

  // Close dropdowns on outside click
  useEffect(() => {
    const handleClickOutside = (e) => {
      if (dropdownRef.current && !dropdownRef.current.contains(e.target)) {
        setIsDropdownOpen(false)
      }
      if (browseRef.current && !browseRef.current.contains(e.target)) {
        setIsBrowseOpen(false)
      }
    }
    document.addEventListener('mousedown', handleClickOutside)
    return () => document.removeEventListener('mousedown', handleClickOutside)
  }, [])

  const currentAvatarId = profile?.avatar_id || (typeof window !== 'undefined' ? localStorage.getItem('cineforge_user_avatar') : null) || 'spider_man'
  const currentAvatarSrc = getAvatarSrc(currentAvatarId)
  const currentAvatarInfo = getAvatarInfo(currentAvatarId)

  const displayName = profile?.full_name || user?.user_metadata?.full_name || user?.email?.split('@')[0] || 'Member'
  const firstName = displayName.split(' ')[0]

  const handleNav = (path, tab) => {
    if (setActiveTab) setActiveTab(tab)
    navigate(path)
  }

  return (
    <header
      className={`site-header ${isScrolled ? 'is-scrolled' : ''}`}
      data-tauri-drag-region
    >
      {/* Brand: Aperture Mark + Cineforge */}
      <div className="brand" onClick={() => handleNav('/', 'home')} title="Cineforge Home">
        <img
          className="brand-image"
          src="/assets/images/cineforge-icon.png"
          alt="Cineforge"
          onError={(e) => {
            e.target.style.display = 'none'
          }}
        />
        <span>Cineforge</span>
      </div>

      {/* Primary Nav */}
      <nav className="primary-nav" aria-label="Primary navigation">
        <button
          className={activeTab === 'home' ? 'is-active' : ''}
          onClick={() => handleNav('/', 'home')}
        >
          Home
        </button>

        {/* Explore Dropdown */}
        <div className="nav-menu nav-browse-menu" ref={browseRef}>
          <button
            className={`nav-menu-trigger ${['movies', 'shows', 'history', 'watchlist'].includes(activeTab) ? 'is-active' : ''} ${isBrowseOpen ? 'is-open' : ''}`}
            type="button"
            onClick={() => setIsBrowseOpen((prev) => !prev)}
            aria-expanded={isBrowseOpen}
          >
            Explore <span className="nav-chevron" aria-hidden="true">⏷</span>
          </button>

          {isBrowseOpen && (
            <div className="nav-popover nav-browse-panel" role="menu">
              <button
                type="button"
                role="menuitem"
                className={`explore-menu-item ${activeTab === 'movies' ? 'is-active' : ''}`}
                onClick={() => {
                  handleNav('/movies', 'movies')
                  setIsBrowseOpen(false)
                }}
              >
                Movies
              </button>
              <button
                type="button"
                role="menuitem"
                className={`explore-menu-item ${activeTab === 'shows' ? 'is-active' : ''}`}
                onClick={() => {
                  handleNav('/series', 'shows')
                  setIsBrowseOpen(false)
                }}
              >
                TV Shows
              </button>
              <button
                type="button"
                role="menuitem"
                className={`explore-menu-item ${activeTab === 'watchlist' ? 'is-active' : ''}`}
                onClick={() => {
                  handleNav('/watchlist', 'watchlist')
                  setIsBrowseOpen(false)
                }}
              >
                <span>Watchlist</span>
                {watchlist.length > 0 && (
                  <span className="explore-menu-count">{watchlist.length}</span>
                )}
              </button>
              <button
                type="button"
                role="menuitem"
                className={`explore-menu-item ${activeTab === 'history' ? 'is-active' : ''}`}
                onClick={() => {
                  handleNav('/history', 'history')
                  setIsBrowseOpen(false)
                }}
              >
                History
              </button>
            </div>
          )}
        </div>
      </nav>

      {/* Draggable empty header space */}
      <div className="header-drag-spacer" data-tauri-drag-region />

      {/* Header Actions: Search & User Profile / Auth */}
      <div className="header-actions">
        <button
          className="icon-button"
          type="button"
          onClick={onSearchClick}
          aria-label="Search titles"
          title="Search titles"
        >
          ⌕
        </button>

        <NotificationsMenu announcements={announcements} user={user} />

        {/* Unified Account Center Trigger */}
        {user ? (
          <button
            className="nav-profile-pill"
            type="button"
            data-testid="account-center-btn"
            onClick={() => setIsDropdownOpen((prev) => !prev)}
            aria-expanded={isDropdownOpen}
            aria-label="Account Center menu"
            title={`${displayName} (${user.email})${
              telegramStatus?.connected
                ? ` · Telegram: ${telegramStatus?.user?.first_name || 'Connected'}`
                : ' · Telegram disconnected'
            }`}
          >
            <div className="nav-profile-avatar-wrap">
              <img
                src={currentAvatarSrc}
                alt={currentAvatarInfo.name}
                className="nav-profile-avatar-img"
              />
            </div>
            <span className="nav-profile-name">{firstName}</span>
            {isDesktopApp() && (
              <span
                aria-hidden="true"
                style={{
                  width: '7px',
                  height: '7px',
                  borderRadius: '50%',
                  backgroundColor: telegramStatus?.connected ? '#22c55e' : '#64748b',
                  flexShrink: 0,
                }}
              />
            )}
            <ChevronDown size={13} className={`nav-profile-chevron ${isDropdownOpen ? 'is-rotated' : ''}`} />
          </button>
        ) : (
          <button
            className="nav-guest-pill"
            type="button"
            data-testid="account-center-btn"
            onClick={() => setIsAccountCenterOpen(true)}
            title="My Account"
          >
            <div className="nav-guest-icon-badge">
              <User size={14} />
            </div>
            <span className="nav-guest-text">Account</span>
            {isDesktopApp() && (
              <span
                aria-hidden="true"
                style={{
                  width: '7px',
                  height: '7px',
                  borderRadius: '50%',
                  backgroundColor: telegramStatus?.connected ? '#22c55e' : '#64748b',
                  flexShrink: 0,
                }}
              />
            )}
          </button>
        )}

        {/* User Profile Dropdown when authenticated */}
        {user && isDropdownOpen && (
          <div className="user-profile-menu" ref={dropdownRef}>
            {/* Profile Hero Header */}
            <div className="user-profile-hero">
              <div
                className="user-hero-avatar"
                onClick={() => setIsAvatarPickerOpen(true)}
                style={{ cursor: 'pointer' }}
                title="Click to choose a superhero avatar"
              >
                <img
                  src={currentAvatarSrc}
                  alt={currentAvatarInfo.name}
                  className="user-hero-avatar-img"
                />
              </div>

              <div className="user-hero-info">
                <strong className="user-hero-name">{displayName}</strong>
                <span className="user-hero-email" title={user.email}>{user.email}</span>
              </div>
            </div>

            {/* Quick Library Shortcuts (Watchlist) */}
            <div className="user-library-shortcuts">
              <button
                type="button"
                className="user-shortcut-card"
                onClick={() => {
                  handleNav('/watchlist', 'watchlist')
                  setIsDropdownOpen(false)
                }}
              >
                <div className="shortcut-icon-wrap watchlist">
                  <Bookmark size={15} />
                </div>
                <div className="shortcut-meta">
                  <span className="shortcut-name">Watchlist</span>
                  <span className="shortcut-number">{watchlist.length} saved titles</span>
                </div>
                <span className="shortcut-arrow">➔</span>
              </button>
            </div>

            {/* Account Actions: Suggestions & Donations, Add Another Account & Sign Out */}
            <div className="user-profile-footer">
              <button
                type="button"
                className="user-action-button"
                onClick={() => {
                  setIsDropdownOpen(false)
                  setIsFeedbackModalOpen(true)
                }}
              >
                <MessageSquare size={14} />
                <span>Suggestions &amp; Donations</span>
              </button>

              <button
                type="button"
                className="user-action-button"
                onClick={() => {
                  setIsDropdownOpen(false)
                  setIsAccountCenterOpen(true)
                }}
              >
                <ShieldCheck size={14} color={telegramStatus?.connected ? '#4ade80' : '#38bdf8'} />
                <span>
                  My Account ({telegramStatus?.connected ? telegramStatus?.user?.first_name || 'Connected' : 'Telegram'})
                </span>
              </button>

              <button
                type="button"
                className="user-signout-button"
                onClick={() => {
                  signOut()
                  setIsDropdownOpen(false)
                }}
              >
                <LogOut size={14} />
                <span>Sign out</span>
              </button>
            </div>
          </div>
        )}
      </div>

      {/* Desktop Window Controls (Minimize / Maximize / Close) */}
      <WindowControls />

      {/* Superhero Avatar Picker Modal */}
      <AvatarPickerModal
        isOpen={isAvatarPickerOpen}
        onClose={() => setIsAvatarPickerOpen(false)}
        currentAvatarId={currentAvatarId}
        onSelectAvatar={(newAvatarId) => {
          updateProfile({ avatarId: newAvatarId })
        }}
      />

      {/* Unified Account Center Modal */}
      <AccountCenterModal
        isOpen={isAccountCenterOpen}
        onClose={() => setIsAccountCenterOpen(false)}
        onStatusChange={(status) => setTelegramStatus(status)}
        onOpenAvatarPicker={() => setIsAvatarPickerOpen(true)}
        onOpenFeedback={() => {
          setIsAccountCenterOpen(false)
          setIsFeedbackModalOpen(true)
        }}
      />

      {/* Cloud Suggestions & Donations Modal */}
      <CloudFeedbackModal
        isOpen={isFeedbackModalOpen}
        onClose={() => setIsFeedbackModalOpen(false)}
      />
    </header>
  )
}
