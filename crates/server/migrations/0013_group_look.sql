-- How a host group is shown. Names from the UI's icon and colour lists.
ALTER TABLE host_groups
    ADD COLUMN icon text NOT NULL DEFAULT 'cluster',
    ADD COLUMN color text NOT NULL DEFAULT 'gray';
