import React, { useState, useEffect } from 'react'
import { useNavigate, useSearchParams, useLocation } from 'react-router-dom'
import { X, Mail, Lock, User, AlertCircle, CheckCircle2, Loader2, ExternalLink, KeyRound, ArrowLeft } from 'lucide-react'
import { formatSupabaseAuthError, getEmailRedirectUrl, useAuth } from '../context/AuthContext'
import { supabase } from '../services/supabase'
import { openExternalUrl } from '../utils/openExternalUrl'
import './AuthModal.css'

export default function AuthModal({ isOpen, onClose, required = false }) {
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const location = useLocation()
  const {
    signIn,
    signUp,
    resetPasswordForEmail,
    updateUserPassword,
    authModalTab,
  } = useAuth()

  const [activeTab, setActiveTab] = useState('signin') // 'signin' | 'signup' | 'forgot' | 'update_password'

  // Form fields
  const [fullName, setFullName] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [newPassword, setNewPassword] = useState('')
  const [confirmNewPassword, setConfirmNewPassword] = useState('')

  // UI state
  const [error, setError] = useState(null)
  const [successMsg, setSuccessMsg] = useState(null)
  const [loading, setLoading] = useState(false)
  const [unconfirmedEmail, setUnconfirmedEmail] = useState(null)
  const [resetEmailSentTo, setResetEmailSentTo] = useState(null)
  const [resendLoading, setResendLoading] = useState(false)
  const [resendSent, setResendSent] = useState(false)
  const [resendError, setResendError] = useState('')
  const [resetOpenError, setResetOpenError] = useState('')
  const [openingEmailApp, setOpeningEmailApp] = useState(false)
  const [confirmLogoError, setConfirmLogoError] = useState(false)
  const [confirmWordmarkError, setConfirmWordmarkError] = useState(false)

  const handleModalClose = () => {
    if (onClose) onClose()
    if (location.pathname === '/login' || location.pathname === '/signup') {
      const redirectUrl = searchParams.get('redirect')
      if (redirectUrl) {
        navigate(redirectUrl)
      } else if (window.history.length > 1) {
        navigate(-1)
      } else {
        navigate('/')
      }
    }
  }

  const handleSuccessRedirect = () => {
    if (onClose) onClose()
    const redirectUrl = searchParams.get('redirect')
    if (redirectUrl) {
      navigate(redirectUrl)
    } else if (location.pathname === '/login' || location.pathname === '/signup') {
      if (window.history.length > 1) {
        navigate(-1)
      } else {
        navigate('/')
      }
    }
  }

  // Sync tab with AuthContext trigger
  useEffect(() => {
    if (isOpen) {
      if (authModalTab) {
        setActiveTab(authModalTab)
      }
      setError(null)
      setSuccessMsg(null)
    } else {
      setUnconfirmedEmail(null)
      setResetEmailSentTo(null)
      setResendSent(false)
      setResendError('')
      setResetOpenError('')
    }
  }, [isOpen, authModalTab])

  // Clear errors when switching tabs and sync URL if applicable
  const handleSwitchTab = (tab) => {
    setError(null)
    setSuccessMsg(null)
    setActiveTab(tab)
    const redirectParam = searchParams.get('redirect') ? `?redirect=${encodeURIComponent(searchParams.get('redirect'))}` : ''
    if (tab === 'signin' && location.pathname === '/signup') {
      navigate(`/login${redirectParam}`, { replace: true })
    } else if (tab === 'signup' && location.pathname === '/login') {
      navigate(`/signup${redirectParam}`, { replace: true })
    }
  }

  // Close on Escape key
  useEffect(() => {
    const handleKeyDown = (e) => {
      if (e.key === 'Escape' && isOpen) {
        handleModalClose()
      }
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [isOpen, onClose, location.pathname])

  if (!isOpen) return null

  const handleResendSignupEmail = async () => {
    if (!unconfirmedEmail || !supabase) return
    setResendLoading(true)
    setResendError('')
    try {
      const { error: resendErr } = await supabase.auth.resend({
        type: 'signup',
        email: unconfirmedEmail,
        options: {
          emailRedirectTo: getEmailRedirectUrl(),
        },
      })
      if (resendErr) {
        setResendError(
          formatSupabaseAuthError(resendErr) ||
            'Could not resend the confirmation email. Please try again.'
        )
        return
      }
      setResendSent(true)
      setTimeout(() => setResendSent(false), 6000)
    } catch (err) {
      console.warn('[Cineforge Auth] Resend email error:', err)
      setResendError('Could not resend the confirmation email. Please try again.')
    } finally {
      setResendLoading(false)
    }
  }

  const handleOpenEmailClient = async (targetEmail, setErrorFn) => {
    if (!targetEmail || openingEmailApp) return
    setOpeningEmailApp(true)
    setErrorFn('')
    try {
      const isGmail = /@(?:gmail|googlemail)\./i.test(targetEmail)
      const destination = isGmail ? 'https://mail.google.com' : `mailto:${targetEmail}`
      const result = await openExternalUrl(destination, { allowMailto: true })
      if (!result.ok) {
        setErrorFn('We couldn’t open your browser or email app automatically. Please open it manually.')
      }
    } finally {
      setOpeningEmailApp(false)
    }
  }

  const handleSubmit = async (e) => {
    e.preventDefault()
    setError(null)
    setSuccessMsg(null)

    // Flow 1: Sign Up
    if (activeTab === 'signup') {
      if (!fullName.trim()) {
        setError('Please enter your full name.')
        return
      }
      if (password !== confirmPassword) {
        setError('Passwords do not match.')
        return
      }
      if (password.length < 6) {
        setError('Password must be at least 6 characters long.')
        return
      }

      setLoading(true)
      try {
        const data = await signUp(email.trim(), password, fullName.trim())
        if (data?.user && !data?.session) {
          setUnconfirmedEmail(email.trim())
        } else {
          setSuccessMsg('Welcome to Cineforge! You are now logged in.')
          setTimeout(() => {
            handleSuccessRedirect()
          }, 1200)
        }
      } catch (err) {
        setError(formatSupabaseAuthError(err, 'Failed to create account. Please try again.'))
      } finally {
        setLoading(false)
      }
    } 
    // Flow 2: Sign In
    else if (activeTab === 'signin') {
      setLoading(true)
      try {
        await signIn(email.trim(), password)
        setSuccessMsg('Successfully signed in!')
        setTimeout(() => {
          handleSuccessRedirect()
        }, 800)
      } catch (err) {
        setError(formatSupabaseAuthError(err, 'Invalid email or password.'))
      } finally {
        setLoading(false)
      }
    } 
    // Flow 3: Forgot Password (Request Reset Link)
    else if (activeTab === 'forgot') {
      if (!email.trim()) {
        setError('Please enter your email address.')
        return
      }

      setLoading(true)
      try {
        await resetPasswordForEmail(email.trim())
        setResetEmailSentTo(email.trim())
      } catch (err) {
        setError(formatSupabaseAuthError(err, 'Failed to send reset link. Please check your email address.'))
      } finally {
        setLoading(false)
      }
    } 
    // Flow 4: Update Password (from reset link callback)
    else if (activeTab === 'update_password') {
      if (!newPassword) {
        setError('Please enter a new password.')
        return
      }
      if (newPassword !== confirmNewPassword) {
        setError('Passwords do not match.')
        return
      }
      if (newPassword.length < 6) {
        setError('Password must be at least 6 characters long.')
        return
      }

      setLoading(true)
      try {
        await updateUserPassword(newPassword)
        setSuccessMsg('Password updated successfully! Redirecting...')
        setTimeout(() => {
          setActiveTab('signin')
          setNewPassword('')
          setConfirmNewPassword('')
          setSuccessMsg('You can now sign in with your new password.')
        }, 1500)
      } catch (err) {
        setError(formatSupabaseAuthError(err, 'Failed to update password. Link may have expired.'))
      } finally {
        setLoading(false)
      }
    }
  }

  const getSubtitle = () => {
    switch (activeTab) {
      case 'signup':
        return 'Create an account for personalized streaming'
      case 'forgot':
        return 'Enter your email to receive a password reset link'
      case 'update_password':
        return 'Choose a new password for your account'
      default:
        return ''
    }
  }

  const headerSubtitle = unconfirmedEmail
    ? 'Confirm your email to activate your account'
    : resetEmailSentTo
    ? 'Check your email to finish resetting your password'
    : getSubtitle()

  return (
    <div
      className="auth-modal-backdrop"
      onClick={required ? undefined : handleModalClose}
    >
      <div
        className="auth-modal-card"
        role="dialog"
        aria-modal="true"
        aria-label="Cineforge account"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="auth-modal-accent-line" aria-hidden="true" />

        {/* Header with Consistent Brand Logo and Close Button */}
        <div
          className={`auth-modal-header ${headerSubtitle ? '' : 'auth-modal-header--compact'}`}
        >
          <div className="auth-modal-brand-block">
            <div className="auth-modal-brand">
              {!confirmWordmarkError ? (
                <img
                  className="auth-modal-brand-wordmark"
                  src="/assets/images/cineforge-wordmark.png"
                  alt="Cineforge"
                  onError={() => setConfirmWordmarkError(true)}
                />
              ) : (
                <>
                  {!confirmLogoError && (
                    <img
                      className="auth-modal-brand-icon"
                      src="/assets/images/cineforge-icon.png"
                      alt="Cineforge"
                      onError={() => setConfirmLogoError(true)}
                    />
                  )}
                  <span className="auth-modal-brand-text">Cineforge</span>
                </>
              )}
            </div>
            {headerSubtitle && (
              <p className="auth-modal-subtitle">{headerSubtitle}</p>
            )}
          </div>
          {!required && (
            <button
              type="button"
              className="auth-modal-close"
              onClick={handleModalClose}
              aria-label="Close"
            >
              <X size={18} aria-hidden="true" />
            </button>
          )}
        </div>

        {/* 1. Account Confirmation Inbox Screen */}
        {unconfirmedEmail ? (
          <div className="auth-confirm-view">
            <div className="auth-confirm-envelope" aria-hidden="true">
              <Mail size={26} />
            </div>

            <div className="auth-confirm-copy">
              <h3 className="auth-confirm-title">Check your email</h3>
              <p className="auth-confirm-subtitle">We sent a confirmation link to</p>
            </div>

            <div className="auth-confirm-email-pill">{unconfirmedEmail}</div>

            <p className="auth-confirm-body">
              Click the link in the email to activate your Cineforge account and start watching.
            </p>

            <div className="auth-confirm-actions">
              <button
                type="button"
                className="auth-confirm-primary"
                disabled={openingEmailApp}
                onClick={() => handleOpenEmailClient(unconfirmedEmail, setResendError)}
                aria-label={
                  /@(?:gmail|googlemail)\./i.test(unconfirmedEmail)
                    ? 'Open Gmail'
                    : 'Open Email App'
                }
              >
                <ExternalLink size={16} aria-hidden="true" />
                <span>
                  {/@(?:gmail|googlemail)\./i.test(unconfirmedEmail)
                    ? 'Open Gmail'
                    : 'Open Email App'}
                </span>
              </button>

              <button
                type="button"
                className="auth-confirm-secondary"
                onClick={handleResendSignupEmail}
                disabled={resendLoading || resendSent}
                aria-label="Resend confirmation email"
              >
                {resendLoading ? (
                  <>
                    <Loader2 size={15} className="animate-spin" aria-hidden="true" />
                    <span>Resending...</span>
                  </>
                ) : (
                  <span>Resend confirmation email</span>
                )}
              </button>

              {resendSent && (
                <div className="auth-confirm-status auth-confirm-status--success" role="status">
                  <CheckCircle2 size={15} aria-hidden="true" />
                  <span>Confirmation email sent again.</span>
                </div>
              )}

              {resendError && (
                <div className="auth-confirm-status auth-confirm-status--error" role="alert">
                  <AlertCircle size={15} aria-hidden="true" />
                  <span>{resendError}</span>
                </div>
              )}

              <button
                type="button"
                className="auth-confirm-footer-btn"
                onClick={() => {
                  setUnconfirmedEmail(null)
                  setResendError('')
                  handleSwitchTab('signin')
                }}
              >
                <ArrowLeft size={14} aria-hidden="true" />
                <span>Back to sign in</span>
              </button>
            </div>
          </div>
        ) : resetEmailSentTo ? (
          /* 2. Forgot Password Email Sent Confirmation Screen */
          <div className="auth-confirm-view">
            <div className="auth-confirm-envelope" aria-hidden="true">
              <KeyRound size={26} />
            </div>

            <div className="auth-confirm-copy">
              <h3 className="auth-confirm-title">Password reset link sent</h3>
              <p className="auth-confirm-subtitle">We sent a reset link to</p>
            </div>

            <div className="auth-confirm-email-pill">{resetEmailSentTo}</div>

            <p className="auth-confirm-body">
              Click the link in the email from Cineforge to choose a new password.
            </p>

            <div className="auth-confirm-actions">
              <button
                type="button"
                className="auth-confirm-primary"
                disabled={openingEmailApp}
                onClick={() => handleOpenEmailClient(resetEmailSentTo, setResetOpenError)}
                aria-label={
                  /@(?:gmail|googlemail)\./i.test(resetEmailSentTo)
                    ? 'Open Gmail'
                    : 'Open Email App'
                }
              >
                <ExternalLink size={16} aria-hidden="true" />
                <span>
                  {/@(?:gmail|googlemail)\./i.test(resetEmailSentTo)
                    ? 'Open Gmail'
                    : 'Open Email App'}
                </span>
              </button>

              {resetOpenError && (
                <div className="auth-confirm-status auth-confirm-status--error" role="alert">
                  <AlertCircle size={15} aria-hidden="true" />
                  <span>{resetOpenError}</span>
                </div>
              )}

              <button
                type="button"
                className="auth-confirm-footer-btn"
                onClick={() => {
                  setResetEmailSentTo(null)
                  setResetOpenError('')
                  handleSwitchTab('signin')
                }}
              >
                <ArrowLeft size={14} aria-hidden="true" />
                <span>Back to sign in</span>
              </button>
            </div>
          </div>
        ) : (
          <>
            {/* Tab switchers (only visible for signin and signup) */}
            {(activeTab === 'signin' || activeTab === 'signup') && (
              <div className="auth-tabs" role="tablist" aria-label="Account mode">
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'signin'}
                  className={`auth-tab ${activeTab === 'signin' ? 'auth-tab--active' : ''}`}
                  onClick={() => handleSwitchTab('signin')}
                >
                  Sign In
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'signup'}
                  className={`auth-tab ${activeTab === 'signup' ? 'auth-tab--active' : ''}`}
                  onClick={() => handleSwitchTab('signup')}
                >
                  Create Account
                </button>
              </div>
            )}

            {/* Back button for Forgot Password & Update Password views */}
            {(activeTab === 'forgot' || activeTab === 'update_password') && (
              <div className="auth-back-wrap">
                <button
                  type="button"
                  className="auth-back-btn"
                  onClick={() => handleSwitchTab('signin')}
                >
                  <ArrowLeft size={14} aria-hidden="true" />
                  <span>Back to sign in</span>
                </button>
              </div>
            )}

            {/* Form Body */}
            <form className="auth-form" onSubmit={handleSubmit}>
              {error && (
                <div className="auth-alert auth-alert--error" role="alert">
                  <AlertCircle size={16} style={{ flexShrink: 0, marginTop: '2px' }} aria-hidden="true" />
                  <div>{error}</div>
                </div>
              )}

              {successMsg && (
                <div className="auth-alert auth-alert--success" role="status">
                  <CheckCircle2 size={16} style={{ flexShrink: 0, marginTop: '2px' }} aria-hidden="true" />
                  <div>{successMsg}</div>
                </div>
              )}

              {/* 1. Full Name (Sign Up only) */}
              {activeTab === 'signup' && (
                <div className="auth-field">
                  <label className="auth-label" htmlFor="auth-full-name">
                    Full Name
                  </label>
                  <div className="auth-input-wrap">
                    <User size={16} className="auth-input-icon" aria-hidden="true" />
                    <input
                      id="auth-full-name"
                      className="auth-input"
                      type="text"
                      required
                      placeholder="Enter your full name"
                      value={fullName}
                      onChange={(e) => setFullName(e.target.value)}
                    />
                  </div>
                </div>
              )}

              {/* 2. Email Address (Sign In, Sign Up, and Forgot Password) */}
              {(activeTab === 'signin' || activeTab === 'signup' || activeTab === 'forgot') && (
                <div className="auth-field">
                  <label className="auth-label" htmlFor="auth-email">
                    Email Address
                  </label>
                  <div className="auth-input-wrap">
                    <Mail size={16} className="auth-input-icon" aria-hidden="true" />
                    <input
                      id="auth-email"
                      className="auth-input"
                      type="email"
                      required
                      placeholder="Enter your email address"
                      value={email}
                      onChange={(e) => setEmail(e.target.value)}
                    />
                  </div>
                </div>
              )}

              {/* 3. Password (Sign In and Sign Up) */}
              {(activeTab === 'signin' || activeTab === 'signup') && (
                <div className="auth-field">
                  <div className="auth-field-header">
                    <label className="auth-label" htmlFor="auth-password">
                      Password
                    </label>
                    {activeTab === 'signin' && (
                      <button
                        type="button"
                        className="auth-link-inline"
                        onClick={() => handleSwitchTab('forgot')}
                      >
                        Forgot password?
                      </button>
                    )}
                  </div>
                  <div className="auth-input-wrap">
                    <Lock size={16} className="auth-input-icon" aria-hidden="true" />
                    <input
                      id="auth-password"
                      className="auth-input"
                      type="password"
                      required
                      placeholder="••••••••"
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                    />
                  </div>
                </div>
              )}

              {/* 4. Confirm Password (Sign Up only) */}
              {activeTab === 'signup' && (
                <div className="auth-field">
                  <label className="auth-label" htmlFor="auth-confirm-password">
                    Confirm Password
                  </label>
                  <div className="auth-input-wrap">
                    <Lock size={16} className="auth-input-icon" aria-hidden="true" />
                    <input
                      id="auth-confirm-password"
                      className="auth-input"
                      type="password"
                      required
                      placeholder="••••••••"
                      value={confirmPassword}
                      onChange={(e) => setConfirmPassword(e.target.value)}
                    />
                  </div>
                </div>
              )}

              {/* 5. Update Password Fields (from recovery link) */}
              {activeTab === 'update_password' && (
                <>
                  <div className="auth-field">
                    <label className="auth-label" htmlFor="auth-new-password">
                      New Password
                    </label>
                    <div className="auth-input-wrap">
                      <Lock size={16} className="auth-input-icon" aria-hidden="true" />
                      <input
                        id="auth-new-password"
                        className="auth-input"
                        type="password"
                        required
                        placeholder="••••••••"
                        value={newPassword}
                        onChange={(e) => setNewPassword(e.target.value)}
                      />
                    </div>
                  </div>

                  <div className="auth-field">
                    <label className="auth-label" htmlFor="auth-confirm-new-password">
                      Confirm New Password
                    </label>
                    <div className="auth-input-wrap">
                      <Lock size={16} className="auth-input-icon" aria-hidden="true" />
                      <input
                        id="auth-confirm-new-password"
                        className="auth-input"
                        type="password"
                        required
                        placeholder="••••••••"
                        value={confirmNewPassword}
                        onChange={(e) => setConfirmNewPassword(e.target.value)}
                      />
                    </div>
                  </div>
                </>
              )}

              {/* Submit Button */}
              <button type="submit" className="auth-submit-btn" disabled={loading}>
                {loading ? (
                  <>
                    <Loader2 size={17} className="animate-spin" aria-hidden="true" />
                    <span>
                      {activeTab === 'signin'
                        ? 'Signing In...'
                        : activeTab === 'signup'
                        ? 'Creating Account...'
                        : activeTab === 'forgot'
                        ? 'Sending Reset Link...'
                        : 'Updating Password...'}
                    </span>
                  </>
                ) : (
                  <span>
                    {activeTab === 'signin'
                      ? 'Sign In'
                      : activeTab === 'signup'
                      ? 'Create Free Account'
                      : activeTab === 'forgot'
                      ? 'Send Reset Link'
                      : 'Set New Password'}
                  </span>
                )}
              </button>

              {/* Bottom Switcher */}
              <div className="auth-footer-switch">
                {activeTab === 'signin' ? (
                  <span>
                    Don't have an account?{' '}
                    <button
                      type="button"
                      className="auth-footer-link"
                      onClick={() => handleSwitchTab('signup')}
                    >
                      Create one now
                    </button>
                  </span>
                ) : activeTab === 'signup' ? (
                  <span>
                    Already have an account?{' '}
                    <button
                      type="button"
                      className="auth-footer-link"
                      onClick={() => handleSwitchTab('signin')}
                    >
                      Sign in here
                    </button>
                  </span>
                ) : (
                  <span>
                    Remembered your password?{' '}
                    <button
                      type="button"
                      className="auth-footer-link"
                      onClick={() => handleSwitchTab('signin')}
                    >
                      Sign in
                    </button>
                  </span>
                )}
              </div>
            </form>
          </>
        )}
      </div>
    </div>
  )
}
