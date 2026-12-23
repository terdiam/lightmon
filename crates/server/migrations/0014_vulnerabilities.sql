-- Known vulnerabilities, from OSV.dev, and which hosts have them.
CREATE TABLE vuln_settings (
    only_row      boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    source        text NOT NULL DEFAULT 'download' CHECK (source IN ('download', 'api', 'off')),
    requested_at  timestamptz                        -- somebody asked for new data
);
INSERT INTO vuln_settings DEFAULT VALUES;

-- One row per distribution release in use, such as 'Debian:12', and one for 'kev'.
CREATE TABLE vuln_feeds (
    release     text PRIMARY KEY,
    etag        text,
    advisories  int NOT NULL DEFAULT 0,
    tried_at    timestamptz,
    fetched_at  timestamptz,                         -- the last success
    error       text NOT NULL DEFAULT ''
);

CREATE TABLE advisories (
    release    text NOT NULL REFERENCES vuln_feeds ON DELETE CASCADE,
    id         text NOT NULL,
    cves       text[] NOT NULL,
    summary    text NOT NULL,
    severity   smallint NOT NULL CHECK (severity BETWEEN 0 AND 4),   -- 0 unknown, 4 critical
    score      double precision,                                     -- CVSS
    published  timestamptz,
    modified   text NOT NULL,
    PRIMARY KEY (release, id)
);

CREATE TABLE advisory_packages (
    release  text NOT NULL,
    id       text NOT NULL,
    package  text NOT NULL,
    stream   text NOT NULL DEFAULT '',               -- 'nodejs:20' for a module of the Red Hat family
    ranges   jsonb NOT NULL,
    PRIMARY KEY (release, package, id),
    FOREIGN KEY (release, id) REFERENCES advisories ON DELETE CASCADE
);
CREATE INDEX ON advisory_packages (release, id);

-- CISA's list of vulnerabilities that are being used in attacks.
CREATE TABLE exploited (
    cve         text PRIMARY KEY,
    added       date,
    ransomware  boolean NOT NULL
);

CREATE TABLE findings (
    host_id     bigint NOT NULL REFERENCES hosts ON DELETE CASCADE,
    image       text NOT NULL,                       -- '' is the host itself
    release     text NOT NULL,
    advisory    text NOT NULL,
    package     text NOT NULL,
    installed   text NOT NULL,
    fixed       text,                                -- NULL: no update yet
    severity    smallint NOT NULL,
    exploited   boolean NOT NULL,
    first_seen  timestamptz NOT NULL DEFAULT now(),
    seen_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (host_id, image, advisory, package)
);
CREATE INDEX ON findings (release, advisory, package);

CREATE TABLE host_scans (
    host_id     bigint PRIMARY KEY REFERENCES hosts ON DELETE CASCADE,
    scanned_at  timestamptz NOT NULL DEFAULT now(),
    problem     text NOT NULL DEFAULT ''
);

INSERT INTO alert_rules (name, severity, metric, op, threshold, for_seconds) VALUES
    ('Vulnerability used in attacks', 'crit', 'vulnerabilities_exploited', 'above', 0, 0),
    ('Critical vulnerability with an update', 'warn', 'vulnerabilities_critical', 'above', 0, 0),
    ('fail2ban does not run', 'crit', 'fail2ban_ok', 'below', 1, 600);
