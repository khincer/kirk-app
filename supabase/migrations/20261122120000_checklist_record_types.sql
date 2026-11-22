-- Shopping lists and the Needs list sync as two record types: 'checklist'
-- (fields kind, name, position, deleted) and 'checklist_entry' (fields
-- checklist_id, text, done, position, deleted). See docs/sync.md.

alter table public.field_values
  drop constraint field_values_record_type_check;

alter table public.field_values
  add constraint field_values_record_type_check
  check (record_type in ('item', 'category', 'occurrence', 'checklist', 'checklist_entry'));
