-- Personal API tokens (#412; common::api_token). A token belongs to the
-- account that made it (owner_id, so the account purge deletes it). Only
-- the SHA-256 of the secret is kept, with a short prefix for the list. Not
-- in a backup archive (no credential goes into one), untouched by a restore.
CREATE TABLE api_tokens (
    id               UUID        PRIMARY KEY,
    owner_id         TEXT        NOT NULL,
    name             TEXT        NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    note             TEXT        CHECK (note IS NULL OR length(note) BETWEEN 1 AND 500),
    prefix           TEXT        NOT NULL CHECK (length(prefix) BETWEEN 1 AND 32),
    token_hash       BYTEA       NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    scopes           TEXT[]      NOT NULL CHECK (cardinality(scopes) >= 1),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at       TIMESTAMPTZ NOT NULL,
    revoked_at       TIMESTAMPTZ,
    last_used_at     TIMESTAMPTZ,
    last_used_route  TEXT        CHECK (last_used_route IS NULL OR length(last_used_route) <= 200),
    last_used_status INTEGER,
    CHECK (expires_at > created_at AND expires_at <= created_at + interval '90 days')
);

CREATE INDEX api_tokens_owner ON api_tokens (owner_id, created_at DESC);
