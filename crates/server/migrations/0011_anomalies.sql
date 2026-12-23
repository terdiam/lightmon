-- What a series usually does at this hour, worked out once an hour.
CREATE TABLE baselines (
    series_id    bigint PRIMARY KEY REFERENCES series ON DELETE CASCADE,
    hour         timestamptz NOT NULL,               -- the hour it is for
    median       double precision,                   -- NULL: not enough history yet
    spread       double precision,                   -- median distance from the median, scaled like a standard deviation
    weekly       boolean NOT NULL                    -- same hour of past weeks, or only the last 24 hours
);

-- Ports open to other machines. One that shows up later is news until accepted.
CREATE TABLE known_ports (
    host_id     bigint NOT NULL REFERENCES hosts ON DELETE CASCADE,
    protocol    text NOT NULL,
    port        int NOT NULL,
    accepted    boolean NOT NULL,
    first_seen  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (host_id, protocol, port)
);

CREATE TABLE anomalies (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    host_id       bigint NOT NULL REFERENCES hosts ON DELETE CASCADE,
    key           text NOT NULL,                     -- the same thing has the same key
    kind          text NOT NULL CHECK (kind IN ('metric', 'log', 'security', 'forecast')),
    severity      text NOT NULL CHECK (severity IN ('warn', 'crit')),
    title         text NOT NULL,
    detail        text NOT NULL,
    metric        text,
    labels        jsonb NOT NULL DEFAULT '{}',
    value         double precision,
    expected      double precision,
    score         double precision NOT NULL,         -- 5: just enough to report, 10: twice that or more
    started_at    timestamptz NOT NULL DEFAULT now(),
    seen_at       timestamptz NOT NULL DEFAULT now(),
    ended_at      timestamptz,
    dismissed_at  timestamptz,                       -- somebody said this is expected
    dismissed_by  text
);
CREATE UNIQUE INDEX anomalies_open ON anomalies (key) WHERE ended_at IS NULL;
CREATE INDEX anomalies_dismissed ON anomalies (key, dismissed_at) WHERE dismissed_at IS NOT NULL;

CREATE TABLE anomaly_settings (
    only_row      boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    sensitivity   text NOT NULL DEFAULT 'normal' CHECK (sensitivity IN ('low', 'normal', 'high')),
    alerts        boolean NOT NULL DEFAULT true,
    severity      text NOT NULL DEFAULT 'crit' CHECK (severity IN ('warn', 'crit')),   -- the lowest to send
    kinds         text[] NOT NULL DEFAULT '{metric,log,security,forecast}',
    channels      bigint[],                          -- NULL: all
    wait_minutes  int NOT NULL DEFAULT 5 CHECK (wait_minutes BETWEEN 0 AND 60),
    recover       boolean NOT NULL DEFAULT true
);
INSERT INTO anomaly_settings DEFAULT VALUES;
