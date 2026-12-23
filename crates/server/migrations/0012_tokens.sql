-- Tokens stay listed after use, and say where the hosts they let in belong.
ALTER TABLE enroll_tokens
    ADD COLUMN kind text NOT NULL DEFAULT 'host' CHECK (kind IN ('host', 'cluster')),
    -- What the cluster is called; its own agent takes this name.
    ADD COLUMN cluster text,
    -- Without a group only admins see a host, so losing the group is safe.
    ADD COLUMN group_id bigint REFERENCES host_groups ON DELETE SET NULL,
    ADD COLUMN created_by text NOT NULL DEFAULT '',
    -- The first characters, to tell tokens apart. The rest is only kept as a hash.
    ADD COLUMN prefix text NOT NULL DEFAULT '',
    ADD COLUMN uses integer NOT NULL DEFAULT 0,
    ADD COLUMN revoked_at timestamptz;

UPDATE enroll_tokens
SET kind = CASE WHEN reusable THEN 'cluster' ELSE 'host' END,
    uses = CASE WHEN used_at IS NULL THEN 0 ELSE 1 END;
