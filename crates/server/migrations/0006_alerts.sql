-- Where notifications go. `config` is what the UI may show again; tokens,
-- passwords and webhook addresses are in `secret`, encrypted (see vault.rs).
CREATE TABLE channels (
    id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name     text NOT NULL UNIQUE,
    kind     text NOT NULL CHECK (kind IN ('telegram', 'email', 'slack', 'discord', 'webhook')),
    enabled  boolean NOT NULL DEFAULT true,
    config   jsonb NOT NULL,
    secret   bytea
);

-- A rule watches one metric. The metric `offline` means "no data from the host".
CREATE TABLE alert_rules (
    id               bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name             text NOT NULL UNIQUE,
    enabled          boolean NOT NULL DEFAULT true,
    severity         text NOT NULL CHECK (severity IN ('warn', 'crit')),
    metric           text NOT NULL,
    labels           jsonb NOT NULL DEFAULT '{}',    -- only series with these labels
    op               text NOT NULL CHECK (op IN ('above', 'below')),
    threshold        double precision NOT NULL,
    for_seconds      int NOT NULL CHECK (for_seconds BETWEEN 0 AND 86400),
    host_id          bigint REFERENCES hosts ON DELETE CASCADE,
    group_id         bigint REFERENCES host_groups ON DELETE CASCADE,
    note             text NOT NULL DEFAULT '',
    notify_resolved  boolean NOT NULL DEFAULT true,
    all_channels     boolean NOT NULL DEFAULT true
);
CREATE TABLE alert_rule_channels (
    rule_id     bigint NOT NULL REFERENCES alert_rules ON DELETE CASCADE,
    channel_id  bigint NOT NULL REFERENCES channels ON DELETE CASCADE,
    PRIMARY KEY (rule_id, channel_id)
);

CREATE TABLE alerts (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source       text NOT NULL,                      -- rule, anomaly, backup
    key          text NOT NULL,                      -- the same problem has the same key
    rule_id      bigint REFERENCES alert_rules ON DELETE SET NULL,
    host_id      bigint REFERENCES hosts ON DELETE CASCADE,  -- NULL: the server itself
    severity     text NOT NULL CHECK (severity IN ('warn', 'crit')),
    status       text NOT NULL CHECK (status IN ('pending', 'firing', 'resolved')),
    title        text NOT NULL,
    detail       text NOT NULL DEFAULT '',
    labels       jsonb NOT NULL DEFAULT '{}',
    value        double precision,
    started_at   timestamptz NOT NULL DEFAULT now(),
    checked_at   timestamptz NOT NULL DEFAULT now(), -- last time the problem was seen
    fired_at     timestamptz,
    clear_since  timestamptz,
    resolved_at  timestamptz,
    acked_at     timestamptz,
    acked_by     text,
    notified_at  timestamptz,
    escalated    boolean NOT NULL DEFAULT false
);
CREATE UNIQUE INDEX alerts_open ON alerts (key) WHERE status <> 'resolved';
CREATE INDEX alerts_host ON alerts (host_id, status);
CREATE INDEX alerts_resolved ON alerts (resolved_at) WHERE status = 'resolved';

-- No notifications while one applies: quick silences and planned maintenance.
CREATE TABLE silences (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    host_id     bigint REFERENCES hosts ON DELETE CASCADE,
    group_id    bigint REFERENCES host_groups ON DELETE CASCADE,
    rule_id     bigint REFERENCES alert_rules ON DELETE CASCADE,
    starts_at   timestamptz NOT NULL,
    ends_at     timestamptz NOT NULL,
    repeat      text NOT NULL DEFAULT 'none' CHECK (repeat IN ('none', 'daily', 'weekly')),
    reason      text NOT NULL DEFAULT '',
    created_by  text NOT NULL,
    CHECK (ends_at > starts_at)
);

CREATE FUNCTION silence_active(s silences) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT now() >= s.starts_at AND CASE s.repeat
        WHEN 'none' THEN now() < s.ends_at
        ELSE mod(extract(epoch FROM now() - s.starts_at),
                 CASE s.repeat WHEN 'daily' THEN 86400 ELSE 604800 END)
             < extract(epoch FROM s.ends_at - s.starts_at)
    END
$$;

CREATE FUNCTION alert_silenced(a alerts) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM silences s
        WHERE silence_active(s)
          AND (s.host_id IS NULL OR s.host_id = a.host_id)
          AND (s.group_id IS NULL OR s.group_id = (SELECT group_id FROM hosts WHERE id = a.host_id))
          AND (s.rule_id IS NULL OR s.rule_id = a.rule_id))
$$;

-- The outbox. Rows are claimed with SKIP LOCKED, so several servers can send.
CREATE TABLE notifications (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    alert_id     bigint NOT NULL REFERENCES alerts ON DELETE CASCADE,
    channel_id   bigint NOT NULL REFERENCES channels ON DELETE CASCADE,
    event        text NOT NULL CHECK (event IN ('firing', 'repeat', 'escalated', 'resolved')),
    status       text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'sent', 'failed')),
    attempts     int NOT NULL DEFAULT 0,
    next_try_at  timestamptz NOT NULL DEFAULT now(),
    error        text NOT NULL DEFAULT '',
    created_at   timestamptz NOT NULL DEFAULT now(),
    sent_at      timestamptz
);
CREATE INDEX notifications_queue ON notifications (next_try_at) WHERE status = 'queued';
CREATE INDEX notifications_alert ON notifications (alert_id);

CREATE TABLE alert_settings (
    only_row          boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    repeat_minutes    int NOT NULL DEFAULT 0,        -- 0: once
    group_by_host     boolean NOT NULL DEFAULT true,
    escalate_channel  bigint REFERENCES channels ON DELETE SET NULL,
    quiet             boolean NOT NULL DEFAULT false,
    quiet_from        time NOT NULL DEFAULT '22:00',
    quiet_to          time NOT NULL DEFAULT '07:00',
    quiet_zone        text NOT NULL DEFAULT 'UTC',
    critical_always   boolean NOT NULL DEFAULT true
);
INSERT INTO alert_settings DEFAULT VALUES;

CREATE FUNCTION quiet_now() RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT quiet AND CASE WHEN quiet_from <= quiet_to
        THEN t >= quiet_from AND t < quiet_to
        ELSE t >= quiet_from OR t < quiet_to END
    FROM alert_settings, LATERAL (SELECT (now() AT TIME ZONE quiet_zone)::time AS t) x
$$;

INSERT INTO alert_rules (name, severity, metric, op, threshold, for_seconds) VALUES
    ('Host sends no data', 'crit', 'offline', 'above', 0, 120),
    ('CPU above 90%', 'warn', 'cpu_percent', 'above', 90, 300),
    ('Memory above 90%', 'warn', 'memory_percent', 'above', 90, 600),
    ('Disk above 90%', 'crit', 'disk_percent', 'above', 90, 300),
    ('Inodes above 90%', 'warn', 'disk_inodes_percent', 'above', 90, 300),
    ('ZFS pool above 85%', 'warn', 'pool_percent', 'above', 85, 300),
    ('Disk health failing', 'crit', 'disk_health_ok', 'below', 1, 0),
    ('RAID array degraded', 'crit', 'array_ok', 'below', 1, 0),
    ('ZFS pool not healthy', 'crit', 'pool_ok', 'below', 1, 0),
    ('Sensor out of range', 'crit', 'sensor_ok', 'below', 1, 120),
    ('Uncorrected memory errors', 'crit', 'memory_ecc_uncorrected', 'above', 0, 0),
    ('Service not running', 'crit', 'service_ok', 'below', 1, 120),
    ('Container failing', 'warn', 'container_ok', 'below', 1, 120),
    ('Process killed for lack of memory', 'warn', 'oom_kills', 'above', 0, 0);
