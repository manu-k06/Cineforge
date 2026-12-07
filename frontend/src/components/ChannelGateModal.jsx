import React, { useEffect, useRef } from 'react'

function getStatusHeadline(status, isRetrying) {
  if (isRetrying) {
    return 'Channel joined. Checking access…'
  }
  switch (status) {
    case 'joining':
      return 'Joining channel…'
    case 'joined_checking':
      return 'Channel joined. Checking access…'
    case 'approval_required':
      return 'Join request sent. Waiting for approval.'
    case 'rate_limited':
      return 'Please wait a moment'
    case 'not_connected':
      return 'Telegram disconnected'
    case 'invalid_channel':
    case 'failed':
      return 'Channel access unavailable'
    default:
      return 'Channel access required'
  }
}

function isSafeTelegramUrl(url) {
  return typeof url === 'string' && /^https:\/\/t\.me\/[a-zA-Z0-9_]+$/.test(url.trim())
}

export default function ChannelGateModal({
  gate,
  isRetrying = false,
  retryError = null,
  onRetry,
  onCancel,
}) {
  const modalRef = useRef(null)
  const retryBtnRef = useRef(null)
  const cancelBtnRef = useRef(null)

  useEffect(() => {
    if (!gate) return undefined
    const previousFocus = document.activeElement
    const target = retryBtnRef.current || cancelBtnRef.current
    if (target && typeof target.focus === 'function') {
      target.focus()
    }

    const handleKeyDown = (e) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        onCancel?.()
        return
      }
      if (e.key === 'Tab' && modalRef.current) {
        const focusables = modalRef.current.querySelectorAll(
          'button:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])'
        )
        if (focusables.length === 0) return
        const first = focusables[0]
        const last = focusables[focusables.length - 1]
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault()
          last.focus()
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault()
          first.focus()
        }
      }
    }

    document.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('keydown', handleKeyDown)
      if (previousFocus && typeof previousFocus.focus === 'function') {
        previousFocus.focus()
      }
    }
  }, [gate, onCancel])

  if (!gate) return null

  const status = gate.status || (gate.approval_required ? 'approval_required' : 'channel_access_required')
  const channels = Array.isArray(gate.channels) ? gate.channels : []
  const headline = getStatusHeadline(status, isRetrying)
  const retryAvailable = gate.retry_available !== false
  const isBusy = isRetrying || status === 'joining'

  return (
    <div
      className="fixed inset-0 z-[100] flex items-center justify-center bg-black/80 backdrop-blur-sm p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="channel-gate-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !isBusy) {
          onCancel?.()
        }
      }}
    >
      <div
        ref={modalRef}
        className="w-full max-w-md rounded-xl border border-white/10 bg-[#141414] text-zinc-100 shadow-2xl overflow-hidden"
      >
        <div className="border-b border-white/10 bg-[#181818] px-5 py-4 flex items-center justify-between">
          <div className="flex items-center gap-3">
            <span
              className={`inline-block h-2.5 w-2.5 rounded-full ${
                status === 'approval_required'
                  ? 'bg-amber-400'
                  : isBusy
                    ? 'bg-red-500 animate-pulse'
                    : 'bg-red-600'
              }`}
              aria-hidden="true"
            />
            <h2 id="channel-gate-title" className="text-base font-semibold tracking-tight text-white">
              {headline}
            </h2>
          </div>
          <button
            type="button"
            onClick={onCancel}
            disabled={isBusy}
            aria-label="Close channel access dialog"
            className="rounded-md px-2 py-1 text-xs text-zinc-400 hover:bg-white/10 hover:text-white disabled:opacity-40"
          >
            Esc
          </button>
        </div>

        <div className="px-5 py-4 space-y-4">
          <p className="text-sm text-zinc-300 leading-relaxed">
            {isRetrying
              ? 'Verifying channel membership and retrying your request…'
              : gate.message || 'Join the required Telegram channel to continue.'}
          </p>

          {channels.length > 0 && (
            <ul className="space-y-2" aria-label="Required Telegram channels">
              {channels.map((ch, idx) => {
                const safeUrl = isSafeTelegramUrl(ch.telegram_url) ? ch.telegram_url.trim() : null
                return (
                  <li
                    key={`${ch.title || 'channel'}-${idx}`}
                    className="flex items-center justify-between gap-3 rounded-lg border border-white/10 bg-[#1b1b1b] px-3.5 py-2.5"
                  >
                    <div className="min-w-0">
                      <p className="truncate text-sm font-medium text-white">
                        {ch.title || 'Telegram Channel'}
                      </p>
                      {ch.username && (
                        <p className="truncate text-xs text-zinc-400">{ch.username}</p>
                      )}
                    </div>
                    {safeUrl && (
                      <a
                        href={safeUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="shrink-0 rounded-md border border-white/15 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/10 hover:text-white focus:outline-none focus:ring-2 focus:ring-red-600"
                      >
                        Open Telegram
                      </a>
                    )}
                  </li>
                )
              })}
            </ul>
          )}

          {retryError && (
            <div
              role="alert"
              className="rounded-lg border border-red-900/60 bg-red-950/40 px-3.5 py-2.5 text-xs text-red-200"
            >
              {retryError}
            </div>
          )}
        </div>

        <div className="border-t border-white/10 bg-[#181818] px-5 py-3.5 flex items-center justify-end gap-2.5">
          <button
            ref={cancelBtnRef}
            type="button"
            onClick={onCancel}
            disabled={isBusy}
            className="rounded-lg border border-white/15 bg-transparent px-4 py-2 text-sm font-medium text-zinc-300 hover:bg-white/5 hover:text-white disabled:opacity-40 focus:outline-none focus:ring-2 focus:ring-white/30"
          >
            Cancel
          </button>
          {retryAvailable && (
            <button
              ref={retryBtnRef}
              type="button"
              onClick={onRetry}
              disabled={isBusy}
              className="rounded-lg bg-red-700 px-4 py-2 text-sm font-semibold text-white hover:bg-red-600 disabled:opacity-50 focus:outline-none focus:ring-2 focus:ring-red-500"
            >
              {isRetrying ? 'Checking…' : 'Try again'}
            </button>
          )}
        </div>
      </div>
    </div>
  )
}
