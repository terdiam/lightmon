-- The latest state of each host, one row per section; see protocol/src/state.rs.
CREATE TABLE host_state (
    host_id     bigint NOT NULL REFERENCES hosts ON DELETE CASCADE,
    kind        text NOT NULL,
    data        jsonb NOT NULL,
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (host_id, kind)
);
