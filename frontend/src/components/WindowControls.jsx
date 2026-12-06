import React, { useEffect, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isDesktopApp } from '../services/api'

export default function WindowControls() {
  const [isMaximized, setIsMaximized] = useState(false)
  const isTauri =
    typeof window !== 'undefined' &&
    (Boolean(window.__TAURI_INTERNALS__) || isDesktopApp())

  useEffect(() => {
    if (!isTauri) return
    let unlisten = null
    let mounted = true

    const syncMaximized = async () => {
      try {
        const win = getCurrentWindow()
        const max = await win.isMaximized()
        if (mounted) {
          setIsMaximized(max)
          document.documentElement.classList.toggle('window-maximized', max)
        }
        unlisten = await win.onResized(async () => {
          try {
            const nextMax = await win.isMaximized()
            if (mounted) {
              setIsMaximized(nextMax)
              document.documentElement.classList.toggle('window-maximized', nextMax)
            }
          } catch {
            // ignore resize check error
          }
        })
      } catch {
        // Not running in a Tauri window context
      }
    }

    syncMaximized()
    return () => {
      mounted = false
      document.documentElement.classList.remove('window-maximized')
      if (typeof unlisten === 'function') unlisten()
    }
  }, [isTauri])

  if (!isTauri) return null

  const handleMinimize = async () => {
    try {
      await getCurrentWindow().minimize()
    } catch {
      // ignore
    }
  }

  const handleToggleMaximize = async () => {
    try {
      const win = getCurrentWindow()
      await win.toggleMaximize()
      const max = await win.isMaximized()
      setIsMaximized(max)
      document.documentElement.classList.toggle('window-maximized', max)
    } catch {
      // ignore
    }
  }

  const handleClose = async () => {
    try {
      await getCurrentWindow().close()
    } catch {
      // ignore
    }
  }

  return (
    <div className="window-controls" role="group" aria-label="Window controls">
      <button
        type="button"
        className="window-ctrl-btn"
        onClick={handleMinimize}
        aria-label="Minimize window"
        title="Minimize"
      >
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
          <rect x="0" y="4.5" width="10" height="1" fill="currentColor" />
        </svg>
      </button>

      <button
        type="button"
        className="window-ctrl-btn"
        onClick={handleToggleMaximize}
        aria-label={isMaximized ? 'Restore window' : 'Maximize window'}
        title={isMaximized ? 'Restore' : 'Maximize'}
      >
        {isMaximized ? (
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
            <path
              d="M2.5 0.5H9.5V7.5H7.5V9.5H0.5V2.5H2.5V0.5ZM3.5 1.5V2.5H7.5V6.5H8.5V1.5H3.5ZM1.5 3.5V8.5H6.5V3.5H1.5Z"
              fill="currentColor"
            />
          </svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
            <rect
              x="0.5"
              y="0.5"
              width="9"
              height="9"
              fill="none"
              stroke="currentColor"
              strokeWidth="1"
            />
          </svg>
        )}
      </button>

      <button
        type="button"
        className="window-ctrl-btn window-ctrl-close"
        onClick={handleClose}
        aria-label="Close window"
        title="Close"
      >
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
          <path
            d="M1 0L5 4L9 0L10 1L6 5L10 9L9 10L5 6L1 10L0 9L4 5L0 1L1 0Z"
            fill="currentColor"
          />
        </svg>
      </button>
    </div>
  )
}
