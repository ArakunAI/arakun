-- How many hours of its account's allowance an hour awake uses, from the size
-- the machine last started at (src/cloud_size.ts). The account's other machines
-- need it to stop on time. 1 is the size every machine had before.
ALTER TABLE cloud_machines ADD COLUMN rate INTEGER NOT NULL DEFAULT 1;
