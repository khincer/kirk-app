-- Sync schema: one row per (user, record, field) with optimistic concurrency
-- per field. See docs/sync.md for the protocol.

-- ---------------------------------------------------------------------------
-- Global change sequence: every accepted write gets a new server_seq, which
-- clients use as their pull cursor.
-- ---------------------------------------------------------------------------
create sequence public.field_values_server_seq as bigint;

create table public.field_values (
  user_id     uuid not null default auth.uid()
              references auth.users (id) on delete cascade,
  record_type text not null check (record_type in ('item', 'category')),
  record_id   uuid not null,
  field       text not null check (char_length(field) between 1 and 64),
  value       jsonb not null,
  -- Hybrid logical clock revision, encoded so text order equals clock order.
  rev         text not null check (char_length(rev) between 1 and 128),
  server_seq  bigint not null default nextval('public.field_values_server_seq'),
  updated_at  timestamptz not null default now(),
  primary key (user_id, record_type, record_id, field)
);

alter sequence public.field_values_server_seq owned by public.field_values.server_seq;

comment on table public.field_values is
  'Per-field synced values. Written through public.push_changes (compare-and-set on rev); pulled by server_seq.';

-- Pull path: WHERE user_id = auth.uid() AND server_seq > cursor ORDER BY server_seq.
create index field_values_user_seq_idx on public.field_values (user_id, server_seq);

-- Every update gets a fresh server_seq so pulls see it; clients cannot pick it.
create function public.field_values_bump_seq()
returns trigger
language plpgsql
security invoker
set search_path = ''
as $$
begin
  new.server_seq := nextval('public.field_values_server_seq');
  new.updated_at := now();
  return new;
end;
$$;

create trigger field_values_bump_seq
  before update on public.field_values
  for each row execute function public.field_values_bump_seq();

revoke all on function public.field_values_bump_seq() from public, anon, authenticated;

-- ---------------------------------------------------------------------------
-- Row Level Security: a user only ever sees and writes their own rows.
-- No delete policy: deletions are tombstones (a `deleted` field).
-- ---------------------------------------------------------------------------
alter table public.field_values enable row level security;

create policy "field_values_select_own" on public.field_values
  for select to authenticated
  using ((select auth.uid()) = user_id);

create policy "field_values_insert_own" on public.field_values
  for insert to authenticated
  with check ((select auth.uid()) = user_id);

create policy "field_values_update_own" on public.field_values
  for update to authenticated
  using ((select auth.uid()) = user_id)
  with check ((select auth.uid()) = user_id);

-- ---------------------------------------------------------------------------
-- Privileges: nothing for anon; the minimum for authenticated. Column-level
-- grants keep user_id (defaulted from auth.uid()), server_seq and updated_at
-- server-controlled.
-- ---------------------------------------------------------------------------
revoke all on table public.field_values from public, anon, authenticated;
revoke all on sequence public.field_values_server_seq from public, anon, authenticated;

grant select on table public.field_values to authenticated;
grant insert (record_type, record_id, field, value, rev)
  on table public.field_values to authenticated;
grant update (value, rev) on table public.field_values to authenticated;
grant usage on sequence public.field_values_server_seq to authenticated;

grant select, insert, update, delete on table public.field_values to service_role;
grant usage on sequence public.field_values_server_seq to service_role;

-- ---------------------------------------------------------------------------
-- push_changes: per-field compare-and-set.
--
-- Each change: {record_type, record_id, field, value, rev, base_rev}.
-- base_rev is the server rev the client last saw for that field (null if it
-- never saw one). Under a row lock:
--   * no row and base_rev is null      -> insert              -> accepted
--   * row.rev = change.rev             -> no-op (retry)       -> accepted
--   * row.rev = base_rev               -> update, new seq     -> accepted
--   * anything else                    -> untouched           -> rejected
-- A rejected client must pull before pushing that field again.
-- ---------------------------------------------------------------------------
create function public.push_changes(changes jsonb)
returns jsonb
language plpgsql
security invoker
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
      insert into public.field_values (record_type, record_id, field, value, rev)
      values (c_type, c_id, c_field, change -> 'value', c_rev)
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

revoke all on function public.push_changes(jsonb) from public, anon;
grant execute on function public.push_changes(jsonb) to authenticated;
