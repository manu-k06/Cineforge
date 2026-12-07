import { defineConfig, loadEnv } from 'vite'
import react from '@vitejs/plugin-react'
import { fileURLToPath } from 'node:url'

const frontendDir = fileURLToPath(new URL('.', import.meta.url))

// https://vite.dev/config/
export default defineConfig(({ mode }) => {
  // Tauri invokes Vite through `npm --prefix frontend`; pin env loading to
  // this directory so dev and release builds use the same Supabase config.
  const env = loadEnv(mode, frontendDir, '')

  return {
    root: frontendDir,
    envDir: frontendDir,
    // Explicitly expose the public frontend values in dev as well as build
    // mode. This avoids a missing-config fallback when Tauri starts Vite.
    define: {
      'import.meta.env.VITE_SUPABASE_URL': JSON.stringify(env.VITE_SUPABASE_URL || ''),
      'import.meta.env.VITE_SUPABASE_ANON_KEY': JSON.stringify(env.VITE_SUPABASE_ANON_KEY || ''),
      'import.meta.env.VITE_CLOUD_API_URL': JSON.stringify(env.VITE_CLOUD_API_URL || ''),
    },
    plugins: [react()],
    server: {
      port: 5173,
      // Tauri's devUrl is fixed to port 5173. Never silently move to another
      // port, or Tauri could attach to an older stale Vite process.
      strictPort: true,
    },
  }
})
