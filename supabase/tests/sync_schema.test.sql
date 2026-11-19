-- pgTAP tests for the sync schema: per-user isolation and push CAS rules.
-- Run with: supabase test db
begin;
create extension if not exists pgtap with schema extensions;

select plan(26);

-- ---------------------------------------------------------------------------
-- Fixtures (as postgres)
-- ---------------------------------------------------------------------------
insert into auth.users (id, email)
values
  ('11111111-1111-4111-8111-111111111111', 'a@sync.test'),
  ('22222222-2222-4222-8222-222222222222', 'b@sync.test');

create temporary table ids (name text primary key, id uuid not null);
insert into ids values ('item', 'aaaaaaaa-0000-4000-8000-000000000001');
grant select on ids to authenticated, anon;

create or replace function pg_temp.as_user(uid text) returns void
language sql as $$
  select set_config('request.jwt.claims',
                    json_build_object('sub', uid, 'role', 'authenticated')::text,
                    true);
$$;

create or replace function pg_temp.change(rev text, base_rev text, val jsonb)
returns jsonb language sql as $$
  select jsonb_build_array(jsonb_build_object(
    'record_type', 'item',
    'record_id', (select id from ids where name = 'item'),
    'field', 'title',
    'value', val,
    'rev', rev,
    'base_rev', base_rev));
$$;

select ok(
  (select relrowsecurity from pg_class where oid = 'public.field_values'::regclass),
  'RLS is enabled on field_values');

-- ---------------------------------------------------------------------------
-- User A: insert, idempotent retry, CAS update, stale rejection
-- ---------------------------------------------------------------------------
select pg_temp.as_user('11111111-1111-4111-8111-111111111111');
set local role authenticated;

select is(
  jsonb_array_length(public.push_changes(pg_temp.change('r1', null, '"one"'))->'accepted'),
  1, 'new field with null base is accepted');

create temporary table seq_after_insert as
  select server_seq from public.field_values;

select is(
  jsonb_array_length(public.push_changes(pg_temp.change('r1', null, '"one"'))->'accepted'),
  1, 'retrying the same rev is accepted (idempotent)');

select is(
  (select server_seq from public.field_values),
  (select server_seq from seq_after_insert),
  'idempotent retry does not allocate a new server_seq');

select is(
  (select count(*)::int from public.field_values), 1,
  'retry does not duplicate the row');

select is(
  jsonb_array_length(public.push_changes(pg_temp.change('r2', 'r1', '"two"'))->'accepted'),
  1, 'update whose base matches the server rev is accepted');

select ok(
  (select server_seq from public.field_values)
    > (select server_seq from seq_after_insert),
  'accepted update allocates a newer server_seq');

select is(
  public.push_changes(pg_temp.change('r3', 'r1', '"stale"'))->'rejected'->0->>'rev',
  'r3', 'update with a stale base is rejected and its key returned');

select is(
  (select value from public.field_values), '"two"'::jsonb,
  'rejected update leaves the server value untouched');

select is(
  jsonb_array_length(public.push_changes(pg_temp.change('r4', null, '"dup"'))->'rejected'),
  1, 'null base for an existing field is rejected');

select is(
  jsonb_array_length(public.push_changes(
    jsonb_set(pg_temp.change('r5', 'r9', '"x"'), '{0,field}', '"notes"'))->'rejected'),
  1, 'non-null base for a field the server never saw is rejected');

select throws_ok(
  $$ update public.field_values set server_seq = 1 $$,
  '42501', null, 'clients cannot rewrite server_seq directly');

select throws_ok(
  $$ delete from public.field_values $$,
  '42501', null, 'clients cannot hard-delete rows');

select throws_ok(
  $$ update public.field_values set value = '"bypass"', rev = 'zzz' $$,
  '42501', null, 'clients cannot update their own rows outside push_changes');

select throws_ok(
  $$ insert into public.field_values (record_type, record_id, field, value, rev)
     values ('item', gen_random_uuid(), 'title', '"bypass"', 'zzz') $$,
  '42501', null, 'clients cannot insert their own rows outside push_changes');

select throws_ok(
  $$ select nextval('public.field_values_server_seq') $$,
  '42501', null, 'clients cannot draw from the server_seq sequence');

-- ---------------------------------------------------------------------------
-- User B: isolation
-- ---------------------------------------------------------------------------
reset role;
select pg_temp.as_user('22222222-2222-4222-8222-222222222222');
set local role authenticated;

select is(
  (select count(*)::int from public.field_values), 0,
  'user B cannot read user A rows');

select is(
  jsonb_array_length(public.push_changes(pg_temp.change('b1', null, '"mine"'))->'accepted'),
  1, 'user B writing the same record/field creates its own row');

select is(
  jsonb_array_length(public.push_changes(pg_temp.change('b2', 'r2', '"hijack"'))->'rejected'),
  1, 'user B cannot CAS against user A revision');

select throws_ok(
  $$ update public.field_values set value = '"hijack"'
     where user_id = '11111111-1111-4111-8111-111111111111' $$,
  '42501', null, 'user B cannot update user A rows directly');

select throws_ok(
  $$ insert into public.field_values (user_id, record_type, record_id, field, value, rev)
     values ('11111111-1111-4111-8111-111111111111', 'item',
             gen_random_uuid(), 'title', '"x"', 'z') $$,
  '42501', null, 'user B cannot insert rows owned by user A');

select throws_ok(
  $$ select public.push_changes('{"not":"an array"}'::jsonb) $$,
  '22023', null, 'push_changes rejects a non-array payload');

reset role;
select pg_temp.as_user('11111111-1111-4111-8111-111111111111');
set local role authenticated;

select is(
  (select value from public.field_values), '"two"'::jsonb,
  'user B direct update did not touch user A row');

-- ---------------------------------------------------------------------------
-- anon has no access at all
-- ---------------------------------------------------------------------------
reset role;
select set_config('request.jwt.claims', '{"role":"anon"}', true);
set local role anon;

select throws_ok(
  $$ select * from public.field_values $$,
  '42501', null, 'anon cannot read field_values');

select throws_ok(
  $$ select public.push_changes('[]'::jsonb) $$,
  '42501', null, 'anon cannot execute push_changes');

reset role;
select is(
  (select count(*)::int from public.field_values
    where user_id in ('11111111-1111-4111-8111-111111111111',
                      '22222222-2222-4222-8222-222222222222')),
  2, 'exactly one row per test user exists');

select * from finish();
rollback;
