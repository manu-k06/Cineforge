-- Restrict direct RPC execution of internal SECURITY DEFINER functions.
-- Safe and idempotent: checks function existence before revoking/granting.

do $$
begin
  if to_regprocedure('public.increment_daily_searches()') is not null then
    revoke all on function public.increment_daily_searches() from public, anon, authenticated;
    grant execute on function public.increment_daily_searches() to service_role;
  end if;

  if to_regprocedure('public.record_hourly_activity(integer, integer, integer, integer)') is not null then
    revoke all on function public.record_hourly_activity(integer, integer, integer, integer) from public, anon, authenticated;
    grant execute on function public.record_hourly_activity(integer, integer, integer, integer) to service_role;
  end if;

  if to_regprocedure('public.handle_new_user()') is not null then
    revoke all on function public.handle_new_user() from public, anon, authenticated;
    if exists (select 1 from pg_roles where rolname = 'supabase_auth_admin') then
      grant execute on function public.handle_new_user() to supabase_auth_admin;
    end if;
  end if;
end
$$;
