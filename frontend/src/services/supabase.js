import { createClient } from '@supabase/supabase-js'

// Vite injects `import.meta.env` in the app; plain Node test imports do not.
// Keep both environments safe while using direct Vite keys when available.
const viteEnv = import.meta.env || {}
const supabaseUrl = viteEnv.VITE_SUPABASE_URL || ''
const supabaseAnonKey = viteEnv.VITE_SUPABASE_ANON_KEY || ''

export const isSupabaseConfigured = Boolean(supabaseUrl && supabaseAnonKey)

if (!isSupabaseConfigured) {
  console.warn(
    '[Cineforge Auth] VITE_SUPABASE_URL or VITE_SUPABASE_ANON_KEY is missing in frontend environment variables. Auth will operate in demo/fallback mode.'
  )
}

// Initialize Supabase Client with persistent localStorage session storage
export const supabase = isSupabaseConfigured
  ? createClient(supabaseUrl, supabaseAnonKey, {
      auth: {
        persistSession: true,
        autoRefreshToken: true,
        detectSessionInUrl: true,
      },
    })
  : null
