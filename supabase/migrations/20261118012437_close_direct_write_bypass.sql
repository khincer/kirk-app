-- Close the direct-write bypass: clients could INSERT/UPDATE their own rows in
-- public.field_values over the Data API and skip the per-field compare-and-set
-- in push_changes. After this migration, authenticated clients can only READ
-- field_values; every write goes through push_changes.
--
-- Design: public.push_changes stays SECURITY INVOKER (it is the exposed RPC)
-- and delegates to private.push_changes_impl, a SECURITY DEFINER function in a
-- schema that is not exposed through the Data API. The definer function scopes
-- every read and write to auth.uid() explicitly, because it bypasses RLS.

-- ---------------------------------------------------------------------------
-- Remove client write paths on the table and sequence.
-- ---------------------------------------------------------------------------
drop policy "field_values_insert_own" on public.field_values;
drop policy "field_values_update_own" on public.field_values;

revoke insert, update on table public.field_values from authenticated;
revoke usage on sequence public.field_values_server_seq from authenticated;

-- ---------------------------------------------------------------------------
-- Private schema: not listed in [api].schemas, so not reachable over REST.
-- ---------------------------------------------------------------------------
create schema if not exists private;
revoke all on schema private from public, anon;
grant usage on schema private to authenticated;

create function private.push_changes_impl(changes jsonb)
returns jsonb
language plpgsql
security definer
set search_path = ''
as $$
declare
  uid          uuid := (select auth.uid());
  change       jsonb;
  change_key   jsonb;
  c_type       text;
  c_id         uuid;
  c_field      text;
  c_rev        text;
  c_base       text;
  current_rev  text;
  inserted     integer;
  accepted     jsonb := '[]'::jsonb;
  rejected     jsonb := '[]'::jsonb;
begin
  -- Runs with the owner's privileges and bypasses RLS: every statement below
  -- must filter on uid.
  if uid is null then
    raise exception 'push_changes requires an authenticated user'
      using errcode = '42501';
  end if;
  if changes is null or jsonb_typeof(changes) <> 'array' then
    raise exception 'changes must be a JSON array' using errcode = '22023';
  end if;
  if jsonb_array_length(changes) > 1000 then
    raise exception 'at most 1000 changes per call' using errcode = '22023';
  end if;

  for change in select elem from jsonb_array_elements(changes) as t(elem) loop
    c_type  := change ->> 'record_type';
    c_id    := (change ->> 'record_id')::uuid;
    c_field := change ->> 'field';
    c_rev   := change ->> 'rev';
    c_base  := change ->> 'base_rev';
    if c_type is null or c_id is null or c_field is null or c_rev is null
       or not (change ? 'value') then
      raise exception 'malformed change: %', change using errcode = '22023';
    end if;
    change_key := jsonb_build_object(
      'record_type', c_type, 'record_id', c_id, 'field', c_field, 'rev', c_rev);

    select fv.rev into current_rev
      from public.field_values fv
     where fv.user_id = uid and fv.record_type = c_type
       and fv.record_id = c_id and fv.field = c_field
       for update;

    if not found then
      if c_base is not null then
        rejected := rejected || change_key;
        continue;
      end if;
      insert into public.field_values (user_id, record_type, record_id, field, value, rev)
      values (uid, c_type, c_id, c_field, change -> 'value', c_rev)
      on conflict do nothing;
      get diagnostics inserted = row_count;
      if inserted = 1 then
        accepted := accepted || change_key;
        continue;
      end if;
      -- Lost an insert race: re-read the winner under lock and fall through.
      select fv.rev into current_rev
        from public.field_values fv
       where fv.user_id = uid and fv.record_type = c_type
         and fv.record_id = c_id and fv.field = c_field
         for update;
    end if;

    if current_rev = c_rev then
      accepted := accepted || change_key;            -- idempotent retry
    elsif c_base is not null and current_rev = c_base then
      update public.field_values fv
         set value = change -> 'value', rev = c_rev
       where fv.user_id = uid and fv.record_type = c_type
         and fv.record_id = c_id and fv.field = c_field;
      accepted := accepted || change_key;
    else
      rejected := rejected || change_key;            -- stale base
    end if;
  end loop;

  return jsonb_build_object('accepted', accepted, 'rejected', rejected);
end;
$$;

revoke all on function private.push_changes_impl(jsonb) from public, anon;
grant execute on function private.push_changes_impl(jsonb) to authenticated;

-- ---------------------------------------------------------------------------
-- Public RPC: same signature and contract, now a thin invoker wrapper.
-- ---------------------------------------------------------------------------
create or replace function public.push_changes(changes jsonb)
returns jsonb
language sql
security invoker
set search_path = ''
as $$
  select private.push_changes_impl(changes);
$$;

revoke all on function public.push_changes(jsonb) from public, anon;
grant execute on function public.push_changes(jsonb) to authenticated;

comment on table public.field_values is
  'Per-field synced values. Clients read only; all writes go through public.push_changes (compare-and-set on rev); pulled by server_seq.';
