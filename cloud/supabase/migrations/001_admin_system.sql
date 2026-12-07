-- Cineforge Cloud Admin System Schema (Supabase Postgres)
-- Strictly excludes Telegram sessions, MTProto keys, API hashes, and bot credentials.

create extension if not exists pgcrypto;

-- 1. Server-enforced RBAC roles (never client-writable)
create table if not exists public.user_roles (
  user_id uuid primary key references auth.users(id) on delete cascade,
  role text not null default 'user' check (role in ('user', 'moderator', 'admin', 'super_admin')),
  status text not null default 'active' check (status in ('active', 'suspended')),
  updated_by uuid references auth.users(id) on delete set null,
  updated_at timestamptz not null default now()
);

-- 2. Announcements & release notices
create table if not exists public.announcements (
  id uuid primary key default gen_random_uuid(),
  title text not null check (char_length(title) between 1 and 160),
  body text not null check (char_length(body) between 1 and 2000),
  kind text not null default 'info' check (kind in ('info', 'release', 'maintenance', 'warning')),
  is_published boolean not null default false,
  starts_at timestamptz,
  ends_at timestamptz,
  created_by uuid references auth.users(id) on delete set null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create index if not exists idx_announcements_published
  on public.announcements (is_published, created_at desc);

-- 3. User suggestions & review workflow
create table if not exists public.suggestions (
  id uuid primary key default gen_random_uuid(),
  user_id uuid not null references auth.users(id) on delete cascade,
  category text not null default 'feature' check (category in ('feature', 'bug', 'content', 'other')),
  title text not null check (char_length(title) between 3 and 160),
  description text not null check (char_length(description) between 5 and 2000),
  status text not null default 'pending' check (status in ('pending', 'under_review', 'planned', 'completed', 'declined')),
  admin_note text,
  reviewed_by uuid references auth.users(id) on delete set null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create index if not exists idx_suggestions_user_created
  on public.suggestions (user_id, created_at desc);
create index if not exists idx_suggestions_status
  on public.suggestions (status, created_at desc);

-- 4. Safe donation records (payment references & status only; zero card/bank PII)
create table if not exists public.donations (
  id uuid primary key default gen_random_uuid(),
  user_id uuid references auth.users(id) on delete set null,
  provider text not null check (provider in ('stripe', 'razorpay', 'kofi', 'manual')),
  provider_reference text not null unique,
  amount_cents integer not null check (amount_cents > 0),
  currency text not null default 'USD' check (char_length(currency) = 3),
  status text not null default 'pending' check (status in ('pending', 'succeeded', 'failed', 'refunded')),
  note text,
  donated_at timestamptz not null default now(),
  created_at timestamptz not null default now()
);

create index if not exists idx_donations_user_date
  on public.donations (user_id, donated_at desc);
create index if not exists idx_donations_status
  on public.donations (status, donated_at desc);

-- 5. Global application settings & maintenance notices
create table if not exists public.app_settings (
  key text primary key,
  value jsonb not null default '{}'::jsonb,
  is_public boolean not null default false,
  updated_by uuid references auth.users(id) on delete set null,
  updated_at timestamptz not null default now()
);

insert into public.app_settings (key, value, is_public)
values
  ('maintenance_mode', '{"enabled": false, "message": "", "eta": ""}'::jsonb, true),
  ('desktop_config', '{"min_supported_version": "1.0.0", "latest_version": "1.2.0", "donations_enabled": true, "suggestions_enabled": true}'::jsonb, true)
on conflict (key) do nothing;

-- 6. Immutable admin audit logs
create table if not exists public.audit_logs (
  id uuid primary key default gen_random_uuid(),
  actor_id uuid references auth.users(id) on delete set null,
  actor_role text not null,
  action text not null,
  target_type text not null,
  target_id text,
  metadata jsonb not null default '{}'::jsonb,
  ip_hash text,
  created_at timestamptz not null default now()
);

create index if not exists idx_audit_logs_created
  on public.audit_logs (created_at desc);

-- Enable Row Level Security on all tables
alter table public.user_roles enable row level security;
alter table public.announcements enable row level security;
alter table public.suggestions enable row level security;
alter table public.donations enable row level security;
alter table public.app_settings enable row level security;
alter table public.audit_logs enable row level security;

-- Least-privilege RLS policies (Cloudflare Worker uses service_role on the server after RBAC checks)
create policy "Users can read own role"
  on public.user_roles for select
  using (auth.uid() = user_id);

create policy "Anyone can read active published announcements"
  on public.announcements for select
  using (
    is_published = true
    and (starts_at is null or starts_at <= now())
    and (ends_at is null or ends_at >= now())
  );

create policy "Users can read own suggestions"
  on public.suggestions for select
  using (auth.uid() = user_id);

create policy "Users can insert own suggestions"
  on public.suggestions for insert
  with check (auth.uid() = user_id);

create policy "Users can read own donations"
  on public.donations for select
  using (auth.uid() = user_id);

create policy "Anyone can read public app settings"
  on public.app_settings for select
  using (is_public = true);
