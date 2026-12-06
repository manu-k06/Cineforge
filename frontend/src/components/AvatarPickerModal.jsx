import React, { useEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import { X, Check } from 'lucide-react'
import { SUPERHERO_AVATARS } from '../utils/avatars'

export default function AvatarPickerModal({ isOpen, onClose, currentAvatarId, onSelectAvatar }) {
  const scrollContainerRef = useRef(null)
  const isClosingRef = useRef(false)

  useEffect(() => {
    if (!isOpen) return
    isClosingRef.current = false

    const prevBodyOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'

    const handleKeyDown = (e) => {
      if (e.key === 'Escape') {
        onClose()
      }
    }
    window.addEventListener('keydown', handleKeyDown)

    const rafId = requestAnimationFrame(() => {
      scrollContainerRef.current?.focus({ preventScroll: true })
    })

    return () => {
      cancelAnimationFrame(rafId)
      window.removeEventListener('keydown', handleKeyDown)
      document.body.style.overflow = prevBodyOverflow
    }
  }, [isOpen, onClose])

  const handleListKeyDown = (e) => {
    const el = scrollContainerRef.current
    if (!el) return

    const step = 72
    const pageStep = Math.max(120, el.clientHeight - 48)

    switch (e.key) {
      case 'ArrowDown':
        e.preventDefault()
        el.scrollBy({ top: step, behavior: 'auto' })
        break
      case 'ArrowUp':
        e.preventDefault()
        el.scrollBy({ top: -step, behavior: 'auto' })
        break
      case 'PageDown':
        e.preventDefault()
        el.scrollBy({ top: pageStep, behavior: 'auto' })
        break
      case 'PageUp':
        e.preventDefault()
        el.scrollBy({ top: -pageStep, behavior: 'auto' })
        break
      case 'Home':
        e.preventDefault()
        el.scrollTo({ top: 0, behavior: 'auto' })
        break
      case 'End':
        e.preventDefault()
        el.scrollTo({ top: el.scrollHeight, behavior: 'auto' })
        break
      default:
        break
    }
  }

  if (!isOpen) return null

  const modalContent = (
    <div
      className="avatar-picker-overlay"
      role="dialog"
      aria-modal="true"
      aria-labelledby="avatar-picker-title"
      onClick={onClose}
    >
      <div className="avatar-picker-card" onClick={(e) => e.stopPropagation()}>
        {/* Fixed Header */}
        <div className="avatar-picker-header">
          <div>
            <h3 id="avatar-picker-title" className="avatar-picker-title">
              Choose Your Superhero Avatar
            </h3>
            <p className="avatar-picker-subtitle">
              Select an emblem to personalize your Cineforge cinema persona
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="avatar-picker-close"
            aria-label="Close"
          >
            <X size={20} />
          </button>
        </div>

        {/* Scrollable Avatar List */}
        <div
          ref={scrollContainerRef}
          tabIndex={0}
          role="region"
          aria-label="Superhero avatar list"
          className="avatar-picker-body"
          onKeyDown={handleListKeyDown}
        >
          <div className="avatar-picker-grid">
            {SUPERHERO_AVATARS.map((avatar) => {
              const isSelected = (currentAvatarId || 'spider_man') === avatar.id
              return (
                <button
                  key={avatar.id}
                  type="button"
                  onClick={() => {
                    if (isClosingRef.current) return
                    isClosingRef.current = true
                    onSelectAvatar(avatar.id)
                    onClose()
                  }}
                  style={{
                    position: 'relative',
                    display: 'flex',
                    flexDirection: 'column',
                    alignItems: 'center',
                    background: isSelected
                      ? 'rgba(255, 255, 255, 0.08)'
                      : 'rgba(255, 255, 255, 0.02)',
                    border: isSelected
                      ? `2px solid ${avatar.color || '#E50000'}`
                      : '1px solid rgba(255, 255, 255, 0.08)',
                    borderRadius: '12px',
                    padding: '10px 6px 8px',
                    cursor: 'pointer',
                    transition: 'all 0.2s ease',
                    boxShadow: isSelected ? `0 0 16px ${avatar.color}40` : 'none',
                  }}
                  title={avatar.name}
                >
                  {/* Avatar Icon */}
                  <div
                    style={{
                      width: '54px',
                      height: '54px',
                      borderRadius: '50%',
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'center',
                      overflow: 'hidden',
                      backgroundColor: 'rgba(0, 0, 0, 0.2)',
                    }}
                  >
                    <img
                      src={avatar.src}
                      alt={avatar.name}
                      style={{
                        width: '100%',
                        height: '100%',
                        objectFit: 'contain',
                        transition: 'transform 0.2s ease',
                      }}
                    />
                  </div>

                  {/* Name Label */}
                  <span
                    style={{
                      marginTop: '6px',
                      fontSize: '11px',
                      fontWeight: isSelected ? '700' : '500',
                      color: isSelected ? '#ffffff' : '#9ca3af',
                      textAlign: 'center',
                      whiteSpace: 'nowrap',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      width: '100%',
                      maxWidth: '70px',
                    }}
                  >
                    {avatar.name}
                  </span>

                  {/* Selected Check Badge */}
                  {isSelected && (
                    <div
                      style={{
                        position: 'absolute',
                        top: '4px',
                        right: '4px',
                        width: '18px',
                        height: '18px',
                        borderRadius: '50%',
                        backgroundColor: avatar.color || '#E50000',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        color: '#ffffff',
                        boxShadow: '0 2px 6px rgba(0,0,0,0.5)',
                      }}
                    >
                      <Check size={11} strokeWidth={3} />
                    </div>
                  )}
                </button>
              )
            })}
          </div>
        </div>
      </div>
    </div>
  )

  return typeof document !== 'undefined'
    ? createPortal(modalContent, document.body)
    : modalContent
}
