CREATE TABLE backup_settings (
    only_row    boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    enabled     boolean NOT NULL DEFAULT false,
    at          time NOT NULL DEFAULT '02:00',
    zone        text NOT NULL DEFAULT 'UTC',
    keep_days   int NOT NULL DEFAULT 7,
    keep_weeks  int NOT NULL DEFAULT 4,
    recipient   text,                          -- age public key; the private one is only shown once
    local       boolean NOT NULL DEFAULT true,
    s3          jsonb,                         -- endpoint, region, bucket, prefix, access key
    s3_secret   bytea                          -- encrypted, see vault.rs
);
INSERT INTO backup_settings DEFAULT VALUES;

CREATE TABLE backups (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    started_at   timestamptz NOT NULL DEFAULT now(),
    finished_at  timestamptz,
    scheduled    boolean NOT NULL,
    status       text NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'ok', 'failed')),
    file         text NOT NULL DEFAULT '',
    bytes        bigint NOT NULL DEFAULT 0,
    local        boolean NOT NULL DEFAULT false,
    remote       boolean NOT NULL DEFAULT false,
    error        text NOT NULL DEFAULT ''
);
