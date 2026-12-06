-- Safe, additive, idempotent migration for realtime dashboard presence & daily search metrics.
-- Stores ONLY user_id, activity_state, telegram_connected boolean, and timestamps.
-- Never stores Telegram sessions, API hashes, stream URLs, media filenames, or search queries.

create table if not exists public.user_presence (
  user_id uuid primary key references auth.users(id) on delete cascade,
  activity_state text not null default 'idle'
    check (activity_state in ('idle', 'browsing', 'searching', 'watching', 'offline')),
  telegram_connected boolean not null default false,
  last_seen_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create index if not exists idx_user_presence_last_seen
  on public.user_presence (last_seen_at desc);

create table if not exists public.daily_usage_metrics (
  day_utc date primary key default (now() at time zone 'utc')::date,
  searches_count integer not null default 0 check (searches_count >= 0),
  updated_at timestamptz not null default now()
);

-- Enable Row Level Security
alter table public.user_presence enable row level security;
alter table public.daily_usage_metrics enable row level security;

-- Owner-only RLS policies for user_presence (idempotent; never drops existing policies)
do $$
begin
  if not exists (
    select 1 from pg_policies
    where schemaname = 'public' and tablename = 'user_presence' and policyname = 'Users can read own presence'
  ) then
    create policy "Users can read own presence"
      on public.user_presence
      for select
      to authenticated
      using (auth.uid() = user_id);
  end if;

  if not exists (
    select 1 from pg_policies
    where schemaname = 'public' and tablename = 'user_presence' and policyname = 'Users can insert own presence'
  ) then
    create policy "Users can insert own presence"
      on public.user_presence
      for insert
      to authenticated
      with check (auth.uid() = user_id);
  end if;

  if not exists (
    select 1 from pg_policies
    where schemaname = 'public' and tablename = 'user_presence' and policyname = 'Users can update own presence'
  ) then
    create policy "Users can update own presence"
      on public.user_presence
      for update
      to authenticated
      using (auth.uid() = user_id)
      with check (auth.uid() = user_id);
  end if;
end
$$;

-- Atomic daily search counter (no search query text is ever stored)
create or replace function public.increment_daily_searches()
returns void
language plpgsql
security definer
set search_path = public
as $$
declare
  today_utc date := (now() at time zone 'utc')::date;
begin
  insert into public.daily_usage_metrics (day_utc, searches_count, updated_at)
  values (today_utc, 1, now())
  on conflict (day_utc)
  do update set
    searches_count = public.daily_usage_metrics.searches_count + 1,
    updated_at = now();
end;
$$;

-- Add tables to Supabase Realtime publication safely (idempotent)
do $$
begin
  begin
    alter publication supabase_realtime add table public.user_presence;
  exception when duplicate_object or undefined_object then null;
  end;
  begin
    alter publication supabase_realtime add table public.suggestions;
  exception when duplicate_object or undefined_object then null;
  end;
  begin
    alter publication supabase_realtime add table public.donations;
  exception when duplicate_object or undefined_object then null;
  end;
  begin
    alter publication supabase_realtime add table public.daily_usage_metrics;
  exception when duplicate_object or undefined_object then null;
  end;
end
$$;
