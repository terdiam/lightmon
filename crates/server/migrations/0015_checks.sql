-- What agents check for the people here. Without a host or group: every host.
CREATE TABLE checks (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    -- Names the series, so two of the same name would mix.
    name        text NOT NULL UNIQUE,
    kind        text NOT NULL CHECK (kind IN ('http', 'tcp', 'ping')),
    address     text NOT NULL,
    host_id     bigint REFERENCES hosts ON DELETE CASCADE,
    group_id    bigint REFERENCES host_groups ON DELETE CASCADE,
    CHECK (host_id IS NULL OR group_id IS NULL)
);

INSERT INTO alert_rules (name, severity, metric, op, threshold, for_seconds) VALUES
    ('Pings get lost', 'warn', 'check_loss_percent', 'above', 20, 300)
ON CONFLICT DO NOTHING;
