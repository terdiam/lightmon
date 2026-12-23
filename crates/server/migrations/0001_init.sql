CREATE EXTENSION IF NOT EXISTS timescaledb;

CREATE TABLE hosts (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    public_key  bytea NOT NULL UNIQUE,
    name        text NOT NULL,
    os          text NOT NULL,
    kernel      text NOT NULL,
    last_seq    bigint NOT NULL DEFAULT 0,
    last_seen   timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE enroll_tokens (
    token_hash  bytea PRIMARY KEY,
    expires_at  timestamptz NOT NULL,
    used_at     timestamptz
);

CREATE TABLE series (
    id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    host_id  bigint NOT NULL REFERENCES hosts ON DELETE CASCADE,
    name     text NOT NULL,
    labels   jsonb NOT NULL,
    UNIQUE (host_id, name, labels)
);

CREATE TABLE samples (
    time       timestamptz NOT NULL,
    series_id  bigint NOT NULL,
    value      double precision NOT NULL
);
SELECT create_hypertable('samples', by_range('time', INTERVAL '1 day'));
CREATE UNIQUE INDEX samples_series_time ON samples (series_id, time);

ALTER TABLE samples SET (
    timescaledb.enable_columnstore,
    timescaledb.segmentby = 'series_id',
    timescaledb.orderby = 'time DESC'
);
CALL add_columnstore_policy('samples', after => INTERVAL '1 day');
SELECT add_retention_policy('samples', INTERVAL '7 days');

-- sum and count instead of avg, so the hourly rollup stays exact.
CREATE MATERIALIZED VIEW samples_1m
WITH (timescaledb.continuous, timescaledb.materialized_only = false) AS
SELECT time_bucket(INTERVAL '1 minute', time) AS time, series_id,
       sum(value) AS sum, count(*) AS count, min(value) AS min, max(value) AS max
FROM samples
GROUP BY 1, 2
WITH NO DATA;

CREATE MATERIALIZED VIEW samples_1h
WITH (timescaledb.continuous, timescaledb.materialized_only = false) AS
SELECT time_bucket(INTERVAL '1 hour', time) AS time, series_id,
       sum(sum) AS sum, sum(count) AS count, min(min) AS min, max(max) AS max
FROM samples_1m
GROUP BY 1, 2
WITH NO DATA;

-- start_offset must stay inside the source's retention, or a refresh would
-- erase aggregates whose raw rows are already gone.
SELECT add_continuous_aggregate_policy('samples_1m',
    start_offset => INTERVAL '2 days', end_offset => INTERVAL '1 minute',
    schedule_interval => INTERVAL '1 minute');
SELECT add_continuous_aggregate_policy('samples_1h',
    start_offset => INTERVAL '3 days', end_offset => INTERVAL '1 hour',
    schedule_interval => INTERVAL '1 hour');
SELECT add_retention_policy('samples_1m', INTERVAL '30 days');
SELECT add_retention_policy('samples_1h', INTERVAL '365 days');
