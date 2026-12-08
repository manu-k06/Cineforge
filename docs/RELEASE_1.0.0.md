# Cineforge 1.2.1 Release Notes & Build Preparation

## Canonical Database Migrations

`supabase/migrations/` at the repository root is the **canonical** Supabase migration directory.

- Canonical root migrations:
  - `supabase/migrations/20261122_managed_bots.sql`
  - `supabase/migrations/20261203_create_profiles.sql`
  - `supabase/migrations/20261204_user_presence_and_stats.sql`
  - `supabase/migrations/20261206_restrict_security_definer_rpcs.sql`
- Unique cloud-admin migrations retained in `cloud/supabase/migrations/`:
  - `cloud/supabase/migrations/001_admin_system.sql`
  - `cloud/supabase/migrations/003_hourly_usage_metrics.sql`
- Duplicate copies (`cloud/supabase/migrations/002_user_presence_and_stats.sql` and `cloud/supabase/migrations/004_restrict_security_definer_rpcs.sql`) are **excluded** from the release commit so `supabase/migrations/` remains the single source of truth without rewriting already-applied migrations.

---

## Native Rust streaming

Playback uses the native Rust Telegram streamer bundled in the desktop application. No external sidecar binary or executable is required for a fresh clone or release build.

---

## Build & Verification Commands

```powershell
# Frontend checks
npm --prefix frontend run lint
npm --prefix frontend test
npm run build --prefix frontend

# Cloud Worker & Admin Web checks
npm --prefix cloud/worker run typecheck
npm --prefix cloud/admin-web run build

# Desktop 1.2.1 release installers
npm run tauri:build
```

---

## Post-Release Cloud Checklist (Manual)

1. Apply `supabase/migrations/20261206_restrict_security_definer_rpcs.sql` in Supabase SQL Editor.
2. Paste `supabase/templates/confirm_signup.html` into **Supabase → Authentication → Email Templates → Confirm signup**.
3. Confirm **Authentication → URL Configuration → Redirect URLs** includes `cineforge://auth/callback`, `http://localhost:5173/**`, and your deployed web URL.
4. Ensure `AUDIT_IP_SALT` is set in Cloudflare Worker (`wrangler secret put AUDIT_IP_SALT`) before deploying `cloud/worker`.
