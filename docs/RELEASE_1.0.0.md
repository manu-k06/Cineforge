# Cineforge 1.0.0 Release Notes & Build Preparation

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

## Required Local Sidecar Binary (`fsb`)

`src-tauri/tauri.conf.json` bundles `binaries/fsb` as a Tauri `externalBin`. Raw `.exe` binaries remain ignored by `.gitignore` (`*.exe`) and are not committed to Git history.

Before running `npm run tauri:build` on a fresh clone, place the verified Windows binary at:

- **Path**: `src-tauri/binaries/fsb-x86_64-pc-windows-msvc.exe`
- **Size**: `49,570,304` bytes (`47.27 MiB`)
- **SHA-256**: `625154E20370F9A5D20DD9BF342168E5CF586D95632539678E5942E5BB2F6109`

Verify locally in PowerShell before building:

```powershell
Get-FileHash src-tauri\binaries\fsb-x86_64-pc-windows-msvc.exe -Algorithm SHA256
```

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

# Desktop 1.0.0 release installers (requires fsb-x86_64-pc-windows-msvc.exe)
npm run tauri:build
```

---

## Post-Release Cloud Checklist (Manual)

1. Apply `supabase/migrations/20261206_restrict_security_definer_rpcs.sql` in Supabase SQL Editor.
2. Paste `supabase/templates/confirm_signup.html` into **Supabase → Authentication → Email Templates → Confirm signup**.
3. Confirm **Authentication → URL Configuration → Redirect URLs** includes `cineforge://auth/callback`, `http://localhost:5173/**`, and your deployed web URL.
4. Ensure `AUDIT_IP_SALT` is set in Cloudflare Worker (`wrangler secret put AUDIT_IP_SALT`) before deploying `cloud/worker`.
