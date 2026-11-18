-- Per-occurrence completion: the done state of one occurrence of a recurring
-- item syncs as its own record, record_type 'occurrence', with the fields
-- item_id, occurrence_date, completed and deleted. Its id is a UUID v5 of the
-- item id and the occurrence date, so devices completing the same occurrence
-- write the same rows and the usual per-field rules apply. See docs/sync.md.

alter table public.field_values
  drop constraint field_values_record_type_check;

alter table public.field_values
  add constraint field_values_record_type_check
  check (record_type in ('item', 'category', 'occurrence'));
