-- Migration 073: an account's own vaults (#417, part B; owner decision of
-- 2026-12-06, "users can define their own provider").
--
-- A vault reference in a text is `[name](vault:<slug>)`. The presets live
-- in the code (`common::vault::PRESETS`); these are the ones an account
-- adds: a name, and the web address a click on a chip opens (`https`
-- only, with `{name}` for the secret's name). Never a secret's value.
--
-- The slug is made from the name when the vault is made and never
-- changes: references hold it. Owner only, no admin bypass. Backed up
-- (format 23) and purged with the account.

CREATE TABLE vault_providers (
    id         UUID        PRIMARY KEY,
    owner_id   TEXT        NOT NULL,
    slug       TEXT        NOT NULL CHECK (slug ~ '^[a-z0-9-]{1,40}$'),
    name       TEXT        NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    url        TEXT        CHECK (url IS NULL OR char_length(url) BETWEEN 1 AND 500),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (owner_id, slug)
);
