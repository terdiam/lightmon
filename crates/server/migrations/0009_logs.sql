CREATE TABLE logs (
    time     timestamptz NOT NULL,
    seq      bigint GENERATED ALWAYS AS IDENTITY,   -- tells lines of the same moment apart
    host_id  bigint NOT NULL,
    level    smallint NOT NULL,
    source   text NOT NULL,
    message  text NOT NULL
);
SELECT create_hypertable('logs', by_range('time', INTERVAL '1 day'), create_default_indexes => false);
CREATE INDEX logs_host_time ON logs (host_id, time DESC, seq DESC);
CREATE INDEX logs_time ON logs (time DESC, seq DESC);

ALTER TABLE logs SET (
    timescaledb.enable_columnstore,
    timescaledb.segmentby = 'host_id',
    timescaledb.orderby = 'time DESC, seq DESC'
);
CALL add_columnstore_policy('logs', after => INTERVAL '1 day');
SELECT add_retention_policy('logs', INTERVAL '14 days');
ALTER TABLE retention ADD COLUMN logs_days int NOT NULL DEFAULT 14;

INSERT INTO alert_rules (name, severity, metric, op, threshold, for_seconds) VALUES
    ('Many failed SSH logins', 'warn', 'ssh_failed_logins', 'above', 20, 0),
    ('Host restarted', 'warn', 'uptime_seconds', 'below', 300, 0);
