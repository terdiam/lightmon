-- Second factors, passkeys and single sign-on.
ALTER TABLE users
    ALTER COLUMN password_hash DROP NOT NULL,          -- single sign-on accounts have none
    ADD COLUMN oidc_subject   text UNIQUE,             -- "issuer|sub"
    ADD COLUMN webauthn_id    uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE,
    ADD COLUMN totp_secret    bytea,                   -- encrypted, see vault.rs
    ADD COLUMN totp_enabled   boolean NOT NULL DEFAULT false,
    ADD COLUMN totp_last_step bigint NOT NULL DEFAULT 0;

-- How the session was proven: password, passkey or oidc.
ALTER TABLE sessions ADD COLUMN method text NOT NULL DEFAULT 'password';

CREATE TABLE recovery_codes (
    user_id    bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    code_hash  bytea NOT NULL,
    PRIMARY KEY (user_id, code_hash)
);

CREATE TABLE passkeys (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id       bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    cred_id       bytea NOT NULL UNIQUE,
    name          text NOT NULL,
    data          jsonb NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_used_at  timestamptz
);

-- Short-lived, single-use state between two steps of a sign-in or registration.
CREATE TABLE auth_flows (
    id_hash     bytea PRIMARY KEY,
    kind        text NOT NULL,
    user_id     bigint REFERENCES users ON DELETE CASCADE,
    state       jsonb NOT NULL,
    attempts    int NOT NULL DEFAULT 0,
    expires_at  timestamptz NOT NULL
);

-- Roles that must have a second factor before they can do anything.
CREATE TABLE mfa_required (
    role text PRIMARY KEY CHECK (role IN ('admin', 'operator', 'viewer'))
);
