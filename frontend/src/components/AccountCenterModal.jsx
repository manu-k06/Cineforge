import React, { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import {
  AlertCircle,
  CheckCircle2,
  Loader2,
  Lock,
  LogIn,
  LogOut,
  MessageSquare,
  Phone,
  Plus,
  QrCode,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from 'lucide-react'
import {
  checkTelegramQr,
  disconnectTelegram,
  getTelegramAccounts,
  getTelegramAuthStatus,
  reconnectTelegramAccount,
  requestTelegramPhoneCode,
  startTelegramQr,
  submitTelegramCode,
  submitTelegramPassword,
  switchTelegramAccount,
} from '../services/api'
import { useAuth } from '../context/AuthContext'
import { useDialog } from '../context/DialogContext'
import { getAvatarInfo, getAvatarSrc } from '../utils/avatars'

function formatLastUsed(ts) {
  const num = Number(ts)
  if (!Number.isFinite(num) || num <= 0) return 'Recently'
  const diffSec = Math.max(0, Math.floor(Date.now() / 1000 - num))
  if (diffSec < 60) return 'Active just now'
  const mins = Math.floor(diffSec / 60)
  if (mins < 60) return `Used ${mins}m ago`
  const hrs = Math.floor(mins / 60)
  if (hrs < 24) return `Used ${hrs}h ago`
  return `Used ${Math.floor(hrs / 24)}d ago`
}

function toFriendlyMessage(err, fallback = 'Something went wrong. Please try again.') {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) {
    return 'We couldn’t connect right now. Check your internet connection and try again.'
  }
  const raw = err?.message || ''
  if (
    !raw ||
    /\b(http|api|jwt|rls|supabase|fetch|json|url|token|backend|database|sql|timeout|ebweb)\b/i.test(
      raw
    )
  ) {
    console.warn('[Cineforge Account Center] Technical error hidden from UI:', err)
    return fallback
  }
  return raw
}

export default function AccountCenterModal({
  isOpen,
  onClose,
  onStatusChange,
  onOpenAvatarPicker,
  onOpenFeedback,
  initialAddAccount = false,
}) {
  const { user, profile, signOut, openAuthModal } = useAuth()
  const { confirm, showToast } = useDialog()

  const [authStatus, setAuthStatus] = useState(null)
  const [accountsData, setAccountsData] = useState({ accounts: [] })
  const [isInitialLoading, setIsInitialLoading] = useState(true)
  const [loadError, setLoadError] = useState(null)
  const [isAddingAccount, setIsAddingAccount] = useState(false)
  const [busyAccountId, setBusyAccountId] = useState(null)

  // Add-account login flow
  const [loginMethod, setLoginMethod] = useState('qr') // 'qr' | 'phone'
  const [qrData, setQrData] = useState(null)
  const [isQrLoading, setIsQrLoading] = useState(false)
  const [qrError, setQrError] = useState(null)

  const [phoneNumber, setPhoneNumber] = useState('')
  const [verificationCode, setVerificationCode] = useState('')
  const [twoFaPassword, setTwoFaPassword] = useState('')
  const [passwordHint, setPasswordHint] = useState(null)
  const [phoneStep, setPhoneStep] = useState('phone') // 'phone' | 'code' | 'password'
  const [isSubmitting, setIsSubmitting] = useState(false)
  const [phoneError, setPhoneError] = useState(null)

  const pollIntervalRef = useRef(null)
  const hasLoadedOnceRef = useRef(false)
  const onStatusChangeRef = useRef(onStatusChange)
  onStatusChangeRef.current = onStatusChange

  const refreshState = useCallback(async ({ showSpinner = false } = {}) => {
    if (showSpinner && !hasLoadedOnceRef.current) {
      setIsInitialLoading(true)
    }
    setLoadError(null)
    try {
      const [statusRes, listRes] = await Promise.all([
        getTelegramAuthStatus(),
        getTelegramAccounts(),
      ])
      hasLoadedOnceRef.current = true
      setAuthStatus(statusRes)
      setAccountsData(listRes || { accounts: [] })
      if (onStatusChangeRef.current) onStatusChangeRef.current(statusRes)
      return { statusRes, listRes }
    } catch (err) {
      console.warn('[Cineforge Account Center] Failed to load state:', err)
      setLoadError('We couldn’t load your Telegram accounts right now. Please try again.')
      return null
    } finally {
      setIsInitialLoading(false)
    }
  }, [])

  useEffect(() => {
    if (!isOpen) {
      if (pollIntervalRef.current) clearInterval(pollIntervalRef.current)
      hasLoadedOnceRef.current = false
      setIsInitialLoading(true)
      setIsAddingAccount(false)
      setQrData(null)
      setQrError(null)
      setPhoneError(null)
      setPhoneStep('phone')
      setLoadError(null)
      return
    }

    refreshState({ showSpinner: true }).then(() => {
      if (initialAddAccount) {
        startAddingAccount()
      }
    })
    return () => {
      if (pollIntervalRef.current) clearInterval(pollIntervalRef.current)
    }
  }, [isOpen, user?.id, initialAddAccount, refreshState])

  useEffect(() => {
    const handleKeyDown = (e) => {
      if (e.key === 'Escape' && isOpen) onClose()
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [isOpen, onClose])

  const loadQr = async () => {
    setIsQrLoading(true)
    setQrError(null)
    if (pollIntervalRef.current) clearInterval(pollIntervalRef.current)

    try {
      const data = await startTelegramQr()
      setQrData(data)

      pollIntervalRef.current = setInterval(async () => {
        try {
          const checkRes = await checkTelegramQr()
          if (checkRes.status === 'connected') {
            clearInterval(pollIntervalRef.current)
            setIsAddingAccount(false)
            setQrData(null)
            await refreshState()
            showToast('Your account is ready. Telegram is connected.')
          } else if (checkRes.status === 'expired') {
            clearInterval(pollIntervalRef.current)
            setQrError('That code expired. Tap Refresh to get a new one.')
          }
        } catch {
          // Ignore transient polling errors
        }
      }, 2500)
    } catch (err) {
      setQrError(
        toFriendlyMessage(err, 'We couldn’t connect right now. Check your internet connection and try again.')
      )
    } finally {
      setIsQrLoading(false)
    }
  }

  const startAddingAccount = () => {
    setIsAddingAccount(true)
    setLoginMethod('qr')
    setQrError(null)
    setPhoneError(null)
    setPhoneStep('phone')
    setVerificationCode('')
    setTwoFaPassword('')
    loadQr()
  }

  const handleRequestPhoneCode = async (e) => {
    e.preventDefault()
    if (!phoneNumber.trim()) return
    setIsSubmitting(true)
    setPhoneError(null)
    try {
      const res = await requestTelegramPhoneCode(phoneNumber.trim())
      if (res.status === 'code_pending') {
        setPhoneStep('code')
      } else {
        setPhoneError('Something went wrong. Please try again.')
      }
    } catch (err) {
      setPhoneError(
        toFriendlyMessage(err, 'We couldn’t send a verification code right now. Please try again.')
      )
    } finally {
      setIsSubmitting(false)
    }
  }

  const handleSubmitCode = async (e) => {
    e.preventDefault()
    if (!verificationCode.trim()) return
    setIsSubmitting(true)
    setPhoneError(null)
    try {
      const res = await submitTelegramCode(verificationCode.trim())
      if (res.status === 'connected') {
        setIsAddingAccount(false)
        setPhoneStep('phone')
        setPhoneNumber('')
        setVerificationCode('')
        await refreshState()
        showToast('Your account is ready. Telegram is connected.')
      } else if (res.status === 'password_pending') {
        setPasswordHint(res.hint)
        setPhoneStep('password')
      } else if (res.status === 'invalid_code') {
        setPhoneError('That verification code is incorrect. Please try again.')
      } else {
        setPhoneError('Something went wrong. Please try again.')
      }
    } catch (err) {
      setPhoneError(toFriendlyMessage(err, 'Something went wrong. Please try again.'))
    } finally {
      setIsSubmitting(false)
    }
  }

  const handleSubmitPassword = async (e) => {
    e.preventDefault()
    if (!twoFaPassword.trim()) return
    setIsSubmitting(true)
    setPhoneError(null)
    try {
      const res = await submitTelegramPassword(twoFaPassword.trim())
      if (res.status === 'connected') {
        setIsAddingAccount(false)
        setPhoneStep('phone')
        setPhoneNumber('')
        setVerificationCode('')
        setTwoFaPassword('')
        await refreshState()
        showToast('Your account is ready. Telegram is connected.')
      } else if (res.status === 'invalid_password') {
        setPhoneError('That password is incorrect. Please try again.')
      } else {
        setPhoneError('Something went wrong. Please try again.')
      }
    } catch (err) {
      setPhoneError(toFriendlyMessage(err, 'Something went wrong. Please try again.'))
    } finally {
      setIsSubmitting(false)
    }
  }

  const handleSwitchAccount = async (account) => {
    setBusyAccountId(account.account_id)
    try {
      await switchTelegramAccount(account.account_id)
      await refreshState()
      showToast(`Switched to ${account.display_name}.`)
    } catch (err) {
      showToast(toFriendlyMessage(err, 'Could not switch accounts right now. Please try again.'), true)
    } finally {
      setBusyAccountId(null)
    }
  }

  const handleReconnectAccount = async (account) => {
    setBusyAccountId(account.account_id)
    try {
      const res = await reconnectTelegramAccount(account.account_id)
      await refreshState()
      if (res.status === 'connected') {
        showToast('Telegram is connected.')
      } else {
        showToast('Telegram needs to be connected. Please add this account again.', true)
      }
    } catch (err) {
      showToast(toFriendlyMessage(err, 'We couldn’t connect right now. Check your internet connection and try again.'), true)
    } finally {
      setBusyAccountId(null)
    }
  }

  const handleDisconnectAccount = async (account) => {
    const confirmed = await confirm({
      title: `Disconnect ${account.display_name}?`,
      message:
        'This removes only this Telegram account from this device. Your Cineforge account and other Telegram accounts stay untouched.',
      confirmLabel: 'Disconnect',
      cancelLabel: 'Cancel',
      variant: 'danger',
    })
    if (!confirmed) return

    setBusyAccountId(account.account_id)
    try {
      await disconnectTelegram({ accountId: account.account_id, removeAll: false })
      await refreshState()
      showToast({
        type: 'success',
        message: 'Telegram account disconnected.',
      })
    } catch {
      showToast({
        type: 'error',
        message: 'We couldn’t disconnect Telegram right now. Please try again.',
      })
    } finally {
      setBusyAccountId(null)
    }
  }

  const handleRemoveAllAccounts = async () => {
    const confirmed = await confirm({
      title: 'Disconnect all Telegram accounts?',
      message:
        'All Telegram accounts saved on this device for your profile will be disconnected.',
      confirmLabel: 'Disconnect All',
      cancelLabel: 'Cancel',
      variant: 'danger',
    })
    if (!confirmed) return

    setBusyAccountId('all')
    try {
      await disconnectTelegram({ removeAll: true })
      await refreshState()
      showToast({
        type: 'success',
        message: 'All Telegram accounts disconnected.',
      })
    } catch {
      showToast({
        type: 'error',
        message: 'We couldn’t disconnect Telegram right now. Please try again.',
      })
    } finally {
      setBusyAccountId(null)
    }
  }

  const handleSignOutCineforge = async () => {
    const result = await signOut()
    setAccountsData({ accounts: [] })
    setAuthStatus({ connected: false, status: 'disconnected', user: null, active_account_id: null })
    setIsAddingAccount(false)
    if (onStatusChangeRef.current) {
      onStatusChangeRef.current({ connected: false, status: 'disconnected', user: null, active_account_id: null })
    }
    onClose()
    if (result?.telegramDisconnectFailed) {
      showToast({
        type: 'error',
        message: 'We couldn’t disconnect Telegram right now. Please try again.',
      })
    } else {
      showToast({
        type: 'info',
        message: 'You have signed out of Cineforge.',
      })
    }
  }

  if (!isOpen) return null

  const currentAvatarId =
    profile?.avatar_id ||
    (typeof window !== 'undefined' ? localStorage.getItem('cineforge_user_avatar') : null) ||
    'spider_man'
  const currentAvatarSrc = getAvatarSrc(currentAvatarId)
  const currentAvatarInfo = getAvatarInfo(currentAvatarId)
  const displayName =
    profile?.full_name ||
    user?.user_metadata?.full_name ||
    user?.email?.split('@')[0] ||
    'Cineforge Member'
  const accounts = accountsData?.accounts || []

  const content = (
    <div
      style={{
        position: 'fixed',
        inset: 0,
        zIndex: 9999,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        backgroundColor: 'rgba(6, 8, 12, 0.84)',
        backdropFilter: 'blur(8px)',
        padding: '16px',
        animation: 'fadeIn 0.16s ease-out',
      }}
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="My Account"
        style={{
          width: '100%',
          maxWidth: '520px',
          maxHeight: '90vh',
          display: 'flex',
          flexDirection: 'column',
          backgroundColor: '#11141a',
          border: '1px solid rgba(255, 255, 255, 0.1)',
          borderRadius: '14px',
          boxShadow: '0 24px 60px rgba(0, 0, 0, 0.65)',
          overflow: 'hidden',
          color: '#f3f5f8',
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div
          style={{
            padding: '16px 20px',
            borderBottom: '1px solid rgba(255, 255, 255, 0.08)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            flexShrink: 0,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            <div
              style={{
                width: '32px',
                height: '32px',
                borderRadius: '8px',
                backgroundColor: 'rgba(229, 9, 20, 0.14)',
                border: '1px solid rgba(229, 9, 20, 0.35)',
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                color: '#ff8e94',
              }}
            >
              <ShieldCheck size={17} />
            </div>
            <div>
              <h2 style={{ margin: 0, fontSize: '1rem', fontWeight: 700 }}>My Account</h2>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            style={{
              background: 'transparent',
              border: 'none',
              color: 'rgba(255,255,255,0.6)',
              cursor: 'pointer',
              padding: '6px',
              borderRadius: '8px',
              display: 'flex',
            }}
          >
            <X size={18} />
          </button>
        </div>

        {/* Scrollable Body */}
        <div style={{ flex: '1 1 auto', minHeight: 0, overflowY: 'auto', padding: '18px 20px' }}>
          {/* Profile / Sign In */}
          {!user ? (
            <div style={{ display: 'flex', gap: '10px', marginBottom: '16px', flexWrap: 'wrap' }}>
              <button
                type="button"
                onClick={() => {
                  onClose()
                  openAuthModal('signin')
                }}
                style={{
                  flex: '1 1 180px',
                  display: 'inline-flex',
                  alignItems: 'center',
                  justifyContent: 'center',
                  gap: '7px',
                  padding: '10px 16px',
                  borderRadius: '9px',
                  border: 'none',
                  backgroundColor: '#9f3038',
                  color: '#fff',
                  fontWeight: 600,
                  fontSize: '0.84rem',
                  cursor: 'pointer',
                }}
              >
                <LogIn size={15} />
                Sign In / Create Account
              </button>

              {!isAddingAccount && (
                <button
                  type="button"
                  onClick={startAddingAccount}
                  style={{
                    flex: '1 1 180px',
                    display: 'inline-flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                    gap: '7px',
                    padding: '10px 16px',
                    borderRadius: '9px',
                    border: '1px solid rgba(56, 189, 248, 0.35)',
                    backgroundColor: 'rgba(56, 189, 248, 0.12)',
                    color: '#7dd3fc',
                    fontWeight: 600,
                    fontSize: '0.84rem',
                    cursor: 'pointer',
                  }}
                >
                  <Plus size={15} />
                  {accounts.length > 0 ? 'Connect another account' : 'Connect Telegram'}
                </button>
              )}
            </div>
          ) : (
            <div
              style={{
                padding: '14px',
                borderRadius: '12px',
                backgroundColor: 'rgba(255,255,255,0.03)',
                border: '1px solid rgba(255,255,255,0.08)',
                marginBottom: '16px',
              }}
            >
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: '12px',
                  flexWrap: 'wrap',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: '12px', minWidth: 0 }}>
                  <button
                    type="button"
                    onClick={() => {
                      if (onOpenAvatarPicker) onOpenAvatarPicker()
                    }}
                    title={`Avatar: ${currentAvatarInfo.name} (click to change)`}
                    style={{
                      width: '44px',
                      height: '44px',
                      borderRadius: '50%',
                      padding: 0,
                      border: '2px solid rgba(229, 9, 20, 0.5)',
                      overflow: 'hidden',
                      backgroundColor: '#0c0e14',
                      cursor: 'pointer',
                      flexShrink: 0,
                    }}
                  >
                    <img
                      src={currentAvatarSrc}
                      alt={currentAvatarInfo.name}
                      style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                    />
                  </button>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 700, fontSize: '0.94rem' }}>{displayName}</div>
                    <div
                      style={{
                        fontSize: '0.78rem',
                        color: 'rgba(255,255,255,0.58)',
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                      }}
                    >
                      {user.email}
                    </div>
                  </div>
                </div>

                <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
                  {onOpenFeedback && (
                    <button
                      type="button"
                      onClick={onOpenFeedback}
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: '5px',
                        padding: '7px 10px',
                        borderRadius: '8px',
                        border: '1px solid rgba(255,255,255,0.12)',
                        backgroundColor: 'rgba(255,255,255,0.04)',
                        color: '#e5e7eb',
                        fontSize: '0.76rem',
                        fontWeight: 600,
                        cursor: 'pointer',
                      }}
                    >
                      <MessageSquare size={12} />
                      Feedback
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={handleSignOutCineforge}
                    style={{
                      display: 'inline-flex',
                      alignItems: 'center',
                      gap: '6px',
                      padding: '7px 12px',
                      borderRadius: '8px',
                      border: '1px solid rgba(255,255,255,0.12)',
                      backgroundColor: 'rgba(255,255,255,0.05)',
                      color: '#e5e7eb',
                      fontSize: '0.78rem',
                      fontWeight: 600,
                      cursor: 'pointer',
                    }}
                  >
                    <LogOut size={13} />
                    Sign out
                  </button>
                </div>
              </div>
            </div>
          )}

          {/* Signed-in Connect Telegram Action */}
          {user && !isAddingAccount && (
            <div style={{ display: 'flex', justifyContent: 'flex-end', marginBottom: '12px' }}>
              <button
                type="button"
                onClick={startAddingAccount}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '6px',
                  padding: '7px 12px',
                  borderRadius: '8px',
                  border: '1px solid rgba(56, 189, 248, 0.35)',
                  backgroundColor: 'rgba(56, 189, 248, 0.12)',
                  color: '#7dd3fc',
                  fontSize: '0.78rem',
                  fontWeight: 600,
                  cursor: 'pointer',
                }}
              >
                <Plus size={14} />
                {accounts.length > 0 ? 'Connect another account' : 'Connect Telegram'}
              </button>
            </div>
          )}

          {loadError && (
            <div
              style={{
                padding: '10px 12px',
                borderRadius: '8px',
                backgroundColor: 'rgba(239,68,68,0.12)',
                border: '1px solid rgba(239,68,68,0.3)',
                color: '#fca5a5',
                fontSize: '0.8rem',
                marginBottom: '12px',
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: '8px',
              }}
            >
              <span>{loadError}</span>
              <button
                type="button"
                onClick={() => refreshState({ showSpinner: true })}
                style={{
                  background: 'rgba(255,255,255,0.08)',
                  border: 'none',
                  color: '#fff',
                  borderRadius: '6px',
                  padding: '4px 10px',
                  fontSize: '0.75rem',
                  cursor: 'pointer',
                }}
              >
                Retry
              </button>
            </div>
          )}

          {isInitialLoading ? (
            <div style={{ padding: '24px 0', textAlign: 'center', color: 'rgba(255,255,255,0.6)' }}>
              <Loader2 size={24} className="animate-spin" />
            </div>
          ) : (
            <>
              {accounts.length > 0 && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', marginBottom: '14px' }}>
                  {accounts.map((acc) => {
                    const isBusy = busyAccountId === acc.account_id
                    return (
                      <div
                        key={acc.account_id}
                        style={{
                          padding: '12px',
                          borderRadius: '10px',
                          border: acc.active
                            ? '1px solid rgba(34, 197, 94, 0.4)'
                            : '1px solid rgba(255, 255, 255, 0.08)',
                          backgroundColor: acc.active
                            ? 'rgba(34, 197, 94, 0.07)'
                            : 'rgba(255, 255, 255, 0.02)',
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          gap: '10px',
                          flexWrap: 'wrap',
                        }}
                      >
                        <div style={{ minWidth: 0 }}>
                          <div style={{ display: 'flex', alignItems: 'center', gap: '7px' }}>
                            <strong style={{ fontSize: '0.88rem' }}>{acc.display_name}</strong>
                            {acc.active && (
                              <span
                                style={{
                                  display: 'inline-flex',
                                  alignItems: 'center',
                                  gap: '4px',
                                  fontSize: '0.68rem',
                                  fontWeight: 700,
                                  padding: '2px 7px',
                                  borderRadius: '999px',
                                  backgroundColor: 'rgba(34, 197, 94, 0.16)',
                                  color: '#4ade80',
                                  textTransform: 'uppercase',
                                }}
                              >
                                <CheckCircle2 size={10} /> Active
                              </span>
                            )}
                          </div>
                          <div style={{ fontSize: '0.75rem', color: 'rgba(255,255,255,0.58)', marginTop: '2px' }}>
                            {acc.username ? `@${acc.username}` : 'Telegram account'}
                            {acc.phone_label ? ` · ${acc.phone_label}` : ''} ·{' '}
                            {formatLastUsed(acc.last_used_at)}
                          </div>
                        </div>

                        <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
                          {!acc.active && (
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => handleSwitchAccount(acc)}
                              style={{
                                padding: '5px 10px',
                                borderRadius: '7px',
                                border: '1px solid rgba(56, 189, 248, 0.35)',
                                backgroundColor: 'rgba(56, 189, 248, 0.12)',
                                color: '#7dd3fc',
                                fontSize: '0.75rem',
                                fontWeight: 600,
                                cursor: 'pointer',
                              }}
                            >
                              {isBusy ? 'Switching...' : 'Switch account'}
                            </button>
                          )}
                          {acc.active && !acc.connected && (
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => handleReconnectAccount(acc)}
                              style={{
                                padding: '5px 10px',
                                borderRadius: '7px',
                                border: '1px solid rgba(245, 158, 11, 0.35)',
                                backgroundColor: 'rgba(245, 158, 11, 0.12)',
                                color: '#fcd34d',
                                fontSize: '0.75rem',
                                fontWeight: 600,
                                cursor: 'pointer',
                              }}
                            >
                              Reconnect
                            </button>
                          )}
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() => handleDisconnectAccount(acc)}
                            style={{
                              padding: '5px 10px',
                              borderRadius: '7px',
                              border: '1px solid rgba(239, 68, 68, 0.3)',
                              backgroundColor: 'rgba(239, 68, 68, 0.1)',
                              color: '#fca5a5',
                              fontSize: '0.75rem',
                              fontWeight: 600,
                              cursor: 'pointer',
                            }}
                          >
                            Disconnect
                          </button>
                        </div>
                      </div>
                    )
                  })}

                  {accounts.length > 1 && (
                    <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: '4px' }}>
                      <button
                        type="button"
                        disabled={busyAccountId === 'all'}
                        onClick={handleRemoveAllAccounts}
                        style={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          gap: '5px',
                          padding: '5px 10px',
                          borderRadius: '7px',
                          border: '1px solid rgba(239, 68, 68, 0.25)',
                          backgroundColor: 'transparent',
                          color: '#fca5a5',
                          fontSize: '0.74rem',
                          cursor: 'pointer',
                        }}
                      >
                        <Trash2 size={12} />
                        Disconnect all
                      </button>
                    </div>
                  )}
                </div>
              )}

              {/* Add Telegram Account Inline Panel */}
              {isAddingAccount && (
                <div
                  style={{
                    padding: '14px',
                    borderRadius: '12px',
                    border: '1px solid rgba(56, 189, 248, 0.25)',
                    backgroundColor: 'rgba(15, 23, 38, 0.6)',
                  }}
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      marginBottom: '12px',
                    }}
                  >
                    <span style={{ fontSize: '0.84rem', fontWeight: 700 }}>
                      Add Telegram account
                    </span>
                    <button
                      type="button"
                      onClick={() => {
                        if (pollIntervalRef.current) clearInterval(pollIntervalRef.current)
                        setIsAddingAccount(false)
                      }}
                      style={{
                        background: 'none',
                        border: 'none',
                        color: 'rgba(255,255,255,0.6)',
                        fontSize: '0.76rem',
                        cursor: 'pointer',
                      }}
                    >
                      Cancel
                    </button>
                  </div>

                  <div style={{ display: 'flex', gap: '6px', marginBottom: '14px' }}>
                    <button
                      type="button"
                      onClick={() => {
                        setLoginMethod('qr')
                        loadQr()
                      }}
                      style={{
                        flex: 1,
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        gap: '6px',
                        padding: '8px',
                        borderRadius: '8px',
                        border: 'none',
                        backgroundColor: loginMethod === 'qr' ? 'rgba(0,136,204,0.2)' : 'rgba(255,255,255,0.05)',
                        color: loginMethod === 'qr' ? '#38bdf8' : 'rgba(255,255,255,0.65)',
                        fontSize: '0.8rem',
                        fontWeight: 600,
                        cursor: 'pointer',
                      }}
                    >
                      <QrCode size={14} /> QR Code
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        if (pollIntervalRef.current) clearInterval(pollIntervalRef.current)
                        setLoginMethod('phone')
                      }}
                      style={{
                        flex: 1,
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        gap: '6px',
                        padding: '8px',
                        borderRadius: '8px',
                        border: 'none',
                        backgroundColor: loginMethod === 'phone' ? 'rgba(0,136,204,0.2)' : 'rgba(255,255,255,0.05)',
                        color: loginMethod === 'phone' ? '#38bdf8' : 'rgba(255,255,255,0.65)',
                        fontSize: '0.8rem',
                        fontWeight: 600,
                        cursor: 'pointer',
                      }}
                    >
                      <Phone size={14} /> Phone & Code
                    </button>
                  </div>

                  {loginMethod === 'qr' ? (
                    <div style={{ textAlign: 'center' }}>
                      {isQrLoading ? (
                        <div style={{ padding: '24px 0' }}>
                          <Loader2 size={28} className="animate-spin" color="#38bdf8" />
                        </div>
                      ) : qrError ? (
                        <div>
                          <AlertCircle size={24} color="#ef4444" />
                          <div style={{ fontSize: '0.8rem', color: '#fca5a5', margin: '8px 0 12px' }}>
                            {qrError}
                          </div>
                          <button
                            type="button"
                            onClick={loadQr}
                            style={{
                              padding: '7px 14px',
                              borderRadius: '8px',
                              border: 'none',
                              backgroundColor: '#0088cc',
                              color: '#fff',
                              fontSize: '0.8rem',
                              fontWeight: 600,
                              cursor: 'pointer',
                            }}
                          >
                            <RefreshCw size={13} /> Refresh QR
                          </button>
                        </div>
                      ) : qrData ? (
                        <div>
                          <div
                            style={{
                              display: 'inline-block',
                              padding: '10px',
                              borderRadius: '10px',
                              backgroundColor: '#fff',
                              marginBottom: '10px',
                            }}
                            dangerouslySetInnerHTML={{ __html: qrData.qr_svg }}
                          />
                          <div style={{ fontSize: '0.76rem', color: 'rgba(255,255,255,0.65)' }}>
                            Scan with Telegram on your phone → Settings → Devices → Link Desktop Device
                          </div>
                        </div>
                      ) : null}
                    </div>
                  ) : (
                    <div>
                      {phoneError && (
                        <div
                          style={{
                            padding: '8px 10px',
                            borderRadius: '8px',
                            backgroundColor: 'rgba(239,68,68,0.12)',
                            border: '1px solid rgba(239,68,68,0.3)',
                            color: '#fca5a5',
                            fontSize: '0.78rem',
                            marginBottom: '10px',
                          }}
                        >
                          {phoneError}
                        </div>
                      )}
                      {phoneStep === 'phone' && (
                        <form onSubmit={handleRequestPhoneCode} style={{ display: 'flex', flexDirection: 'column', gap: '10px' }}>
                          <input
                            type="tel"
                            placeholder="+1 234 567 8900"
                            value={phoneNumber}
                            onChange={(e) => setPhoneNumber(e.target.value)}
                            required
                            style={{
                              padding: '9px 12px',
                              borderRadius: '8px',
                              border: '1px solid rgba(255,255,255,0.12)',
                              backgroundColor: 'rgba(0,0,0,0.3)',
                              color: '#fff',
                              fontSize: '0.86rem',
                            }}
                          />
                          <button
                            type="submit"
                            disabled={isSubmitting}
                            style={{
                              padding: '9px',
                              borderRadius: '8px',
                              border: 'none',
                              backgroundColor: '#0088cc',
                              color: '#fff',
                              fontWeight: 600,
                              fontSize: '0.84rem',
                              cursor: 'pointer',
                            }}
                          >
                            {isSubmitting ? 'Sending...' : 'Send verification code'}
                          </button>
                        </form>
                      )}
                      {phoneStep === 'code' && (
                        <form onSubmit={handleSubmitCode} style={{ display: 'flex', flexDirection: 'column', gap: '10px' }}>
                          <input
                            type="text"
                            placeholder="5-digit code"
                            value={verificationCode}
                            onChange={(e) => setVerificationCode(e.target.value)}
                            required
                            style={{
                              padding: '9px 12px',
                              borderRadius: '8px',
                              border: '1px solid rgba(255,255,255,0.12)',
                              backgroundColor: 'rgba(0,0,0,0.3)',
                              color: '#fff',
                              fontSize: '0.86rem',
                            }}
                          />
                          <button
                            type="submit"
                            disabled={isSubmitting}
                            style={{
                              padding: '9px',
                              borderRadius: '8px',
                              border: 'none',
                              backgroundColor: '#0088cc',
                              color: '#fff',
                              fontWeight: 600,
                              fontSize: '0.84rem',
                              cursor: 'pointer',
                            }}
                          >
                            {isSubmitting ? 'Verifying...' : 'Verify code'}
                          </button>
                        </form>
                      )}
                      {phoneStep === 'password' && (
                        <form onSubmit={handleSubmitPassword} style={{ display: 'flex', flexDirection: 'column', gap: '10px' }}>
                          <div style={{ fontSize: '0.76rem', color: 'rgba(255,255,255,0.6)', display: 'flex', alignItems: 'center', gap: '5px' }}>
                            <Lock size={12} /> Two-step verification {passwordHint ? `(Hint: ${passwordHint})` : ''}
                          </div>
                          <input
                            type="password"
                            placeholder="Two-step password"
                            value={twoFaPassword}
                            onChange={(e) => setTwoFaPassword(e.target.value)}
                            required
                            style={{
                              padding: '9px 12px',
                              borderRadius: '8px',
                              border: '1px solid rgba(255,255,255,0.12)',
                              backgroundColor: 'rgba(0,0,0,0.3)',
                              color: '#fff',
                              fontSize: '0.86rem',
                            }}
                          />
                          <button
                            type="submit"
                            disabled={isSubmitting}
                            style={{
                              padding: '9px',
                              borderRadius: '8px',
                              border: 'none',
                              backgroundColor: '#0088cc',
                              color: '#fff',
                              fontWeight: 600,
                              fontSize: '0.84rem',
                              cursor: 'pointer',
                            }}
                          >
                            {isSubmitting ? 'Unlocking...' : 'Unlock account'}
                          </button>
                        </form>
                      )}
                    </div>
                  )}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  )

  return typeof document !== 'undefined' ? createPortal(content, document.body) : content
}
