-- pgTAP tests for the `occurrence` record type (per-occurrence completion).
-- Run with: supabase test db
begin;
create extension if not exists pgtap with schema extensions;

select plan(5);

insert into auth.users (id, email)
values ('33333333-3333-4333-8333-333333333333', 'c@sync.test');

create or replace function pg_temp.change(record_type text, field text, val jsonb, rev text)
returns jsonb language sql as $$
  select jsonb_build_array(jsonb_build_object(
    'record_type', record_type,
    'record_id', 'bbbbbbbb-0000-5000-8000-000000000001',
    'field', field,
    'value', val,
    'rev', rev,
    'base_rev', null));
$$;

select set_config('request.jwt.claims',
                  '{"sub":"33333333-3333-4333-8333-333333333333","role":"authenticated"}',
                  true);
set local role authenticated;

select is(
  jsonb_array_length(public.push_changes(
    pg_temp.change('occurrence', 'completed', 'true', 'r1'))->'accepted'),
  1, 'an occurrence field is accepted');

select is(
  jsonb_array_length(public.push_changes(
    pg_temp.change('occurrence', 'completed', 'true', 'r1'))->'accepted'),
  1, 'retrying the same occurrence revision is accepted (idempotent)');

select is(
  (select count(*)::int from public.field_values where record_type = 'occurrence'), 1,
  'the occurrence is one row, readable by its owner');

select is(
  jsonb_array_length(public.push_changes(
    pg_temp.change('item', 'title', '"still fine"', 'r2'))->'accepted'),
  1, 'items are still accepted');

select throws_ok(
  $$ select public.push_changes(pg_temp.change('note', 'body', '"x"', 'r3')) $$,
  '23514', null, 'unknown record types are still rejected');

select * from finish();
rollback;
