-- Safe, additive, idempotent migration for hourly usage & presence metrics.
-- Stores ONLY aggregated counts per UTC hour. Never stores search text, stream URLs, or PII.

create table if not exists public.hourly_usage_metrics (
  bucket_utc timestamptz primary key,
  searches_count integer not null default 0 check (searches_count >= 0),
  streams_started_count integer not null default 0 check (streams_started_count >= 0),
  streams_completed_count integer not null default 0 check (streams_completed_count >= 0),
  active_users_peak integer not null default 0 check (active_users_peak >= 0),
  updated_at timestamptz not null default now()
);

create index if not exists idx_hourly_usage_metrics_bucket
  on public.hourly_usage_metrics (bucket_utc desc);

alter table public.hourly_usage_metrics enable row level security;

-- Atomic hourly activity recorder (aggregates counts only; zero PII or query text)
create or replace function public.record_hourly_activity(
  p_searches integer default 0,
  p_streams_started integer default 0,
  p_streams_completed integer default 0,
  p_active_users integer default 0
)
returns void
language plpgsql
security definer
set search_path = public
as $$
declare
  v_bucket timestamptz := date_trunc('hour', now() at time zone 'utc') at time zone 'utc';
begin
  insert into public.hourly_usage_metrics (
    bucket_utc,
    searches_count,
    streams_started_count,
    streams_completed_count,
    active_users_peak,
    updated_at
  )
  values (
    v_bucket,
    greatest(0, coalesce(p_searches, 0)),
    greatest(0, coalesce(p_streams_started, 0)),
    greatest(0, coalesce(p_streams_completed, 0)),
    greatest(0, coalesce(p_active_users, 0)),
    now()
  )
  on conflict (bucket_utc)
  do update set
    searches_count = public.hourly_usage_metrics.searches_count + greatest(0, coalesce(p_searches, 0)),
    streams_started_count = public.hourly_usage_metrics.streams_started_count + greatest(0, coalesce(p_streams_started, 0)),
    streams_completed_count = public.hourly_usage_metrics.streams_completed_count + greatest(0, coalesce(p_streams_completed, 0)),
    active_users_peak = greatest(public.hourly_usage_metrics.active_users_peak, greatest(0, coalesce(p_active_users, 0))),
    updated_at = now();
end;
$$;

do $$
begin
  begin
    alter publication supabase_realtime add table public.hourly_usage_metrics;
  exception when duplicate_object or undefined_object then null;
  end;
end
$$;
