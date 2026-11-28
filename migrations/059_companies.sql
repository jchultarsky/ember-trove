-- S10a (#368, ONTOLOGY §8): Companies. A registry of organisations, an
-- entity like a person and not a node. This slice is the core record:
-- name, legal and alternate names, website, industry, a short
-- description, contact lists, a time zone, key links and free Markdown.
-- Links to people, the relationship-to-me labels, a parent company, a
-- logo and account numbers come in later slices, in tables or columns of
-- their own.
--
-- PRIVACY: a company row is only ever read for its owner_id. The admin
-- role does not reach it (enforced in the repo and the routes), and it
-- is never shared (ONTOLOGY §14).
--
-- `people.company` is not touched: it stays a free-text line until S10b.
--
-- The CHECKs mirror the limits in `common::company`, as defence in depth.

CREATE TABLE companies (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_id        TEXT        NOT NULL,
    name            TEXT        NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    legal_name      TEXT        NULL     CHECK (legal_name IS NULL OR char_length(legal_name) <= 200),
    -- ["ACME", "Acme Co"]
    alternate_names JSONB       NOT NULL DEFAULT '[]'
                                CHECK (jsonb_typeof(alternate_names) = 'array'
                                       AND jsonb_array_length(alternate_names) <= 10),
    website         TEXT        NULL     CHECK (website IS NULL OR char_length(website) <= 2048),
    -- The website's host as `common::company::domain_key` reads it, written
    -- by the API with every save. The duplicate warning compares this
    -- column; nothing in SQL parses an address. A warning only: no unique
    -- index, on purpose (§8.1: subsidiaries share a domain).
    domain_key      TEXT        NULL     CHECK (domain_key IS NULL OR char_length(domain_key) <= 255),
    industry        TEXT        NULL     CHECK (industry IS NULL OR char_length(industry) <= 100),
    description     TEXT        NULL     CHECK (description IS NULL OR char_length(description) <= 500),
    -- [{"label": "support", "value": "...", "preferred": true}, ...]
    emails          JSONB       NOT NULL DEFAULT '[]'
                                CHECK (jsonb_typeof(emails) = 'array' AND jsonb_array_length(emails) <= 10),
    phones          JSONB       NOT NULL DEFAULT '[]'
                                CHECK (jsonb_typeof(phones) = 'array' AND jsonb_array_length(phones) <= 10),
    addresses       JSONB       NOT NULL DEFAULT '[]'
                                CHECK (jsonb_typeof(addresses) = 'array' AND jsonb_array_length(addresses) <= 10),
    time_zone       TEXT        NULL     CHECK (time_zone IS NULL OR char_length(time_zone) <= 64),
    -- [{"label": "Payroll", "url": "https://..."}, ...]
    key_links       JSONB       NOT NULL DEFAULT '[]'
                                CHECK (jsonb_typeof(key_links) = 'array' AND jsonb_array_length(key_links) <= 20),
    body            TEXT        NULL     CHECK (body IS NULL OR char_length(body) <= 100000),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX companies_owner_name_idx ON companies (owner_id, lower(name));

CREATE INDEX companies_owner_domain_idx ON companies (owner_id, domain_key)
    WHERE domain_key IS NOT NULL;

CREATE TRIGGER companies_updated_at
    BEFORE UPDATE ON companies
    FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
