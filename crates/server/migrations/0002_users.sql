CREATE TABLE users (
    id             bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username       text NOT NULL UNIQUE,
    password_hash  text NOT NULL,
    role           text NOT NULL CHECK (role IN ('admin', 'operator', 'viewer')),
    disabled       boolean NOT NULL DEFAULT false,
    failed_logins  int NOT NULL DEFAULT 0,
    locked_until   timestamptz,
    created_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE sessions (
    token_hash  bytea PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL
);

-- Non-admins see only hosts in their groups; a host without a group is admin-only.
CREATE TABLE host_groups (
    id    bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name  text NOT NULL UNIQUE
);
ALTER TABLE hosts ADD COLUMN group_id bigint REFERENCES host_groups ON DELETE SET NULL;
CREATE TABLE user_groups (
    user_id   bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    group_id  bigint NOT NULL REFERENCES host_groups ON DELETE CASCADE,
    PRIMARY KEY (user_id, group_id)
);

CREATE TABLE audit_log (
    id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    time      timestamptz NOT NULL DEFAULT now(),
    username  text NOT NULL,
    action    text NOT NULL,
    detail    text NOT NULL DEFAULT ''
);

-- Encapsulated keys of accepted browser requests, to refuse replays.
CREATE TABLE web_seen (
    encapped    bytea PRIMARY KEY,
    expires_at  timestamptz NOT NULL
);

-- Must match the policies created in 0001.
CREATE TABLE retention (
    only_row  boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    raw_days  int NOT NULL,
    m1_days   int NOT NULL,
    h1_days   int NOT NULL
);
INSERT INTO retention (raw_days, m1_days, h1_days) VALUES (7, 30, 365);
