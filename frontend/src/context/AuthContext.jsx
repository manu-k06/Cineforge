import React, { createContext, useContext, useEffect, useRef, useState } from 'react'
import { isSupabaseConfigured, supabase } from '../services/supabase'
import { disconnectTelegram, isDesktopApp, setTelegramOwner } from '../services/api'

export const DESKTOP_AUTH_CALLBACK_URL = 'cineforge://auth/callback'

function getWebAppOrigin() {
  const configured = (import.meta?.env?.VITE_WEB_APP_URL || '').trim().replace(/\/$/, '')
  if (configured) return configured
  if (typeof window !== 'undefined' && window.location?.origin) {
    return window.location.origin
  }
  return ''
}

export function getEmailRedirectUrl() {
  if (isDesktopApp()) return DESKTOP_AUTH_CALLBACK_URL
  const origin = getWebAppOrigin()
  return origin || undefined
}

export function getPasswordResetRedirectUrl() {
  if (isDesktopApp()) return `${DESKTOP_AUTH_CALLBACK_URL}#reset-password`
  const origin = getWebAppOrigin()
  return origin ? `${origin}/#reset-password` : undefined
}

export function formatSupabaseAuthError(err, fallback = 'Something went wrong. Please try again.') {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) {
    return 'We couldn’t connect right now. Check your internet connection and try again.'
  }

  const name = (err?.name || '').toLowerCase()
  const msg = (err?.message || '').toLowerCase()
  const status = Number(err?.status || 0)

  if (
    name === 'authretryablefetcherror' ||
    msg.includes('failed to fetch') ||
    msg.includes('networkerror') ||
    msg.includes('load failed') ||
    msg.includes('network request failed') ||
    (err instanceof TypeError && msg.includes('fetch'))
  ) {
    console.warn('[Cineforge Auth] Network error during sign-in:', err)
    return 'We couldn’t connect right now. Check your internet connection and try again.'
  }

  if (msg.includes('invalid login credentials')) {
    return 'Incorrect email or password. Please try again.'
  }
  if (msg.includes('email not confirmed')) {
    return 'Please confirm your email address before signing in.'
  }
  if (msg.includes('already registered') || msg.includes('already exists')) {
    return 'An account with this email already exists.'
  }
  if (msg.includes('password') && (msg.includes('weak') || msg.includes('least'))) {
    return 'Password must be at least 6 characters long.'
  }
  if (status === 429 || msg.includes('rate limit') || msg.includes('too many requests')) {
    return 'Too many attempts. Please wait a moment and try again.'
  }
  if (status >= 500 || msg.includes('service unavailable')) {
    return 'Sign-in is temporarily unavailable. Please try again shortly.'
  }

  // Never expose raw technical strings (HTTP codes, URLs, API/JWT/RLS/Supabase/etc.) in UI
  if (
    !err?.message ||
    /\b(http|api|jwt|rls|supabase|fetch|json|url|token|backend|database|sql)\b/i.test(err.message)
  ) {
    console.warn('[Cineforge Auth] Technical auth error hidden from UI:', err)
    return fallback
  }

  return err.message
}

const AuthContext = createContext({
  user: null,
  profile: null,
  session: null,
  loading: true,
  isAuthModalOpen: false,
  authModalTab: 'signin',
  openAuthModal: () => {},
  closeAuthModal: () => {},
  signIn: async () => {},
  signUp: async () => {},
  signOut: async () => {},
  updateProfile: async () => {},
  resetPasswordForEmail: async () => {},
  updateUserPassword: async () => {},
})

export function AuthProvider({ children }) {
  const [user, setUser] = useState(null)
  const [profile, setProfile] = useState(null)
  const [session, setSession] = useState(null)
  const [loading, setLoading] = useState(true)
  const [isAuthModalOpen, setIsAuthModalOpen] = useState(false)
  const [authModalTab, setAuthModalTab] = useState('signin')
  const lastOwnerSyncedRef = useRef(undefined)
  const handledAuthUrlsRef = useRef(new Set())

  const openAuthModal = (tab = 'signin') => {
    setAuthModalTab(tab)
    setIsAuthModalOpen(true)
  }
  const closeAuthModal = () => setIsAuthModalOpen(false)

  const fetchProfile = async (userId) => {
    if (!isSupabaseConfigured || !supabase || !userId) return null
    try {
      const { data, error } = await supabase
        .from('profiles')
        .select('*')
        .eq('id', userId)
        .maybeSingle()

      if (!error && data) {
        setProfile(data)
        if (data.avatar_id) {
          try {
            localStorage.setItem('cineforge_user_avatar', data.avatar_id)
          } catch {}
        }
        return data
      }
    } catch (e) {
      console.warn('[Cineforge Auth] Failed to fetch profile from Supabase:', e)
    }
    return null
  }

  useEffect(() => {
    if (!isSupabaseConfigured || !supabase) {
      setLoading(false)
      return
    }

    // 1. Check active session on mount
    supabase.auth.getSession().then(({ data: { session } }) => {
      setSession(session)
      const currentUser = session?.user ?? null
      setUser(currentUser)
      if (currentUser?.id) {
        fetchProfile(currentUser.id)
      }
      setLoading(false)
    })

    // 2. Listen for auth state changes (sign in, sign out, token refresh, password recovery)
    const { data: { subscription } } = supabase.auth.onAuthStateChange((event, session) => {
      setSession(session)
      const currentUser = session?.user ?? null
      setUser(currentUser)
      if (currentUser?.id) {
        fetchProfile(currentUser.id)
      } else {
        setProfile(null)
      }

      if (event === 'PASSWORD_RECOVERY') {
        setAuthModalTab('update_password')
        setIsAuthModalOpen(true)
      }

      setLoading(false)
    })

    // Check if URL hash indicates password recovery
    if (typeof window !== 'undefined' && window.location.hash) {
      if (window.location.hash.includes('type=recovery') || window.location.hash.includes('reset-password')) {
        setAuthModalTab('update_password')
        setIsAuthModalOpen(true)
      }
    }

    // 3. Desktop deep-link auth callback handler (cineforge://auth/callback)
    let deepLinkUnlisten = null
    let active = true

    const processAuthCallbackUrl = async (rawUrl) => {
      if (!rawUrl || typeof rawUrl !== 'string') return
      if (handledAuthUrlsRef.current.has(rawUrl)) return

      let parsed
      try {
        parsed = new URL(rawUrl)
      } catch {
        return
      }

      const isCineforgeAuthCallback =
        parsed.protocol === 'cineforge:' &&
        (parsed.host === 'auth' || parsed.pathname.includes('/auth/callback'))
      if (!isCineforgeAuthCallback) return

      handledAuthUrlsRef.current.add(rawUrl)
      if (handledAuthUrlsRef.current.size > 10) {
        const first = handledAuthUrlsRef.current.values().next().value
        if (first) handledAuthUrlsRef.current.delete(first)
      }

      const queryParams = parsed.searchParams
      const hashParams = new URLSearchParams(parsed.hash.replace(/^#/, ''))
      const authError =
        queryParams.get('error_description') ||
        hashParams.get('error_description') ||
        queryParams.get('error') ||
        hashParams.get('error')
      if (authError) {
        console.warn('[Cineforge Auth] Verification link returned an authentication error.')
        return
      }

      const callbackType = hashParams.get('type') || queryParams.get('type') || ''
      const isRecovery =
        callbackType === 'recovery' || parsed.hash.toLowerCase().includes('reset-password')

      try {
        const code = queryParams.get('code')
        const accessToken = hashParams.get('access_token') || queryParams.get('access_token')
        const refreshToken = hashParams.get('refresh_token') || queryParams.get('refresh_token')
        const tokenHash = queryParams.get('token_hash')

        if (code) {
          const { error } = await supabase.auth.exchangeCodeForSession(code)
          if (error) throw error
        } else if (accessToken && refreshToken) {
          const { error } = await supabase.auth.setSession({
            access_token: accessToken,
            refresh_token: refreshToken,
          })
          if (error) throw error
        } else if (tokenHash && callbackType) {
          const { error } = await supabase.auth.verifyOtp({
            token_hash: tokenHash,
            type: callbackType,
          })
          if (error) throw error
        } else {
          return
        }

        if (!active) return
        if (isRecovery) {
          setAuthModalTab('update_password')
          setIsAuthModalOpen(true)
        } else {
          setIsAuthModalOpen(false)
          if (typeof window !== 'undefined' && window.location.pathname !== '/') {
            window.history.replaceState(null, '', '/')
            window.dispatchEvent(new PopStateEvent('popstate'))
          }
        }
      } catch {
        console.warn('[Cineforge Auth] Failed to complete email verification callback.')
      }
    }

    if (isDesktopApp()) {
      import('@tauri-apps/plugin-deep-link')
        .then(async ({ getCurrent, onOpenUrl }) => {
          if (!active) return
          try {
            const initialUrls = await getCurrent()
            if (Array.isArray(initialUrls)) {
              for (const u of initialUrls) {
                await processAuthCallbackUrl(u)
              }
            }
          } catch {
            // Ignore when no initial deep link URL is present
          }
          if (!active) return
          try {
            deepLinkUnlisten = await onOpenUrl((urls) => {
              if (!Array.isArray(urls)) return
              urls.forEach((u) => {
                processAuthCallbackUrl(u)
              })
            })
          } catch {
            // Ignore if deep link listener cannot attach
          }
        })
        .catch(() => {})
    }

    return () => {
      active = false
      if (typeof deepLinkUnlisten === 'function') deepLinkUnlisten()
      subscription.unsubscribe()
    }
  }, [])

  // Sync active Cineforge user ID to local Rust backend so Telegram accounts are strictly isolated per user
  useEffect(() => {
    if (loading) return
    const ownerId = user?.id || null
    if (lastOwnerSyncedRef.current === ownerId) return
    lastOwnerSyncedRef.current = ownerId
    setTelegramOwner(ownerId).then(() => {
      window.dispatchEvent(new CustomEvent('cineforge-telegram-owner-synced', { detail: { ownerId } }))
    })
  }, [user?.id, loading])

  const resetPasswordForEmail = async (email) => {
    if (!isSupabaseConfigured || !supabase) {
      throw new Error('Account sign-in is currently unavailable.')
    }
    const redirectUrl = getPasswordResetRedirectUrl()
    try {
      const { data, error } = await supabase.auth.resetPasswordForEmail(email, {
        redirectTo: redirectUrl,
      })
      if (error) throw error
      return data
    } catch (err) {
      throw new Error(formatSupabaseAuthError(err, 'Could not send reset link. Please check your email address.'))
    }
  }

  const updateUserPassword = async (newPassword) => {
    if (!isSupabaseConfigured || !supabase) {
      throw new Error('Account sign-in is currently unavailable.')
    }
    try {
      const { data, error } = await supabase.auth.updateUser({
        password: newPassword,
      })
      if (error) throw error
      return data
    } catch (err) {
      throw new Error(formatSupabaseAuthError(err, 'Could not update password. Your reset link may have expired.'))
    }
  }

  const signIn = async (email, password) => {
    if (!isSupabaseConfigured || !supabase) {
      throw new Error('Account sign-in is currently unavailable. You can still browse and stream as a guest.')
    }
    try {
      const { data, error } = await supabase.auth.signInWithPassword({
        email,
        password,
      })
      if (error) throw error
      if (data?.user?.id) {
        fetchProfile(data.user.id)
      }
      return data
    } catch (err) {
      throw new Error(formatSupabaseAuthError(err, 'Incorrect email or password. Please try again.'))
    }
  }

  const signUp = async (email, password, fullName) => {
    if (!isSupabaseConfigured || !supabase) {
      throw new Error('Account sign-in is currently unavailable. You can still browse and stream as a guest.')
    }
    const redirectUrl = getEmailRedirectUrl()
    try {
      const { data, error } = await supabase.auth.signUp({
        email,
        password,
        options: {
          emailRedirectTo: redirectUrl,
          data: {
            full_name: fullName,
            avatar_id: localStorage.getItem('cineforge_user_avatar') || 'spider_man',
          },
        },
      })
      if (error) throw error
      if (data?.user?.id) {
        fetchProfile(data.user.id)
      }
      return data
    } catch (err) {
      throw new Error(formatSupabaseAuthError(err, 'Failed to create account. Please try again.'))
    }
  }

  const updateProfile = async ({ fullName, avatarId, preferences }) => {
    // 1. Optimistic update
    setProfile((prev) => ({
      ...(prev || {}),
      ...(fullName ? { full_name: fullName } : {}),
      ...(avatarId ? { avatar_id: avatarId } : {}),
      ...(preferences ? { preferences: { ...(prev?.preferences || {}), ...preferences } } : {}),
    }))

    if (avatarId) {
      try {
        localStorage.setItem('cineforge_user_avatar', avatarId)
      } catch {}
    }

    if (!isSupabaseConfigured || !supabase || !user) return

    // 2. Persist to Supabase public.profiles table
    try {
      const payload = {
        id: user.id,
        updated_at: new Date().toISOString(),
        ...(fullName ? { full_name: fullName } : {}),
        ...(avatarId ? { avatar_id: avatarId } : {}),
        ...(preferences ? { preferences } : {}),
      }

      const { data, error } = await supabase
        .from('profiles')
        .upsert(payload)
        .select()
        .single()

      if (!error && data) {
        setProfile(data)
      }
    } catch (e) {
      console.warn('[Cineforge Auth] Failed to persist profile to Supabase:', e)
    }
  }

  const signOut = async () => {
    let telegramDisconnectFailed = false
    try {
      await disconnectTelegram({ removeAll: false })
    } catch {
      telegramDisconnectFailed = true
    }

    await setTelegramOwner(null)
    lastOwnerSyncedRef.current = null
    if (typeof window !== 'undefined') {
      window.dispatchEvent(
        new CustomEvent('cineforge-telegram-owner-synced', { detail: { ownerId: null } })
      )
    }

    if (!isSupabaseConfigured || !supabase) {
      setUser(null)
      setProfile(null)
      setSession(null)
      return { telegramDisconnectFailed }
    }
    const { error } = await supabase.auth.signOut()
    if (error) console.error('Sign out error:', error)
    setUser(null)
    setProfile(null)
    setSession(null)
    return { telegramDisconnectFailed }
  }

  const value = {
    user,
    profile,
    session,
    loading,
    isAuthModalOpen,
    authModalTab,
    setAuthModalTab,
    openAuthModal,
    closeAuthModal,
    signIn,
    signUp,
    signOut,
    updateProfile,
    resetPasswordForEmail,
    updateUserPassword,
  }

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>
}

export function useAuth() {
  const context = useContext(AuthContext)
  if (!context) {
    throw new Error('useAuth must be used within an AuthProvider')
  }
  return context
}
