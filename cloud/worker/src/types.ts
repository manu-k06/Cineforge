import type { SupabaseClient, User } from '@supabase/supabase-js'

export type AppRole = 'user' | 'moderator' | 'admin' | 'super_admin'
export type AccountStatus = 'active' | 'suspended'

export interface Env {
  SUPABASE_URL: string
  SUPABASE_SERVICE_ROLE_KEY: string
  AUDIT_IP_SALT?: string
  ADMIN_ORIGIN?: string
  DESKTOP_ORIGINS?: string
}

export interface AuthState {
  user: User
  role: AppRole
  status: AccountStatus
  ipHash: string
}

export type AppVariables = {
  supabase: SupabaseClient
  auth: AuthState
}
