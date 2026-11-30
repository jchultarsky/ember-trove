-- S10c (#376, ONTOLOGY §8.1, §14): a company's account numbers ("my
-- customer number at this vendor"). A label in plain text, and the
-- number ENCRYPTED AT REST by the API with the installation's data key
-- (`api/src/data_key.rs`; owner decisions, 2026-11-29).
--
-- PRIVACY: a row is only ever read for its owner_id. The admin role does
-- not reach it, and it is never shared.
--
-- The database never sees a number: `number` holds
-- `nonce || ciphertext || tag`, bound by the API to this row's owner,
-- company and id, so the bytes do not open anywhere else. Nothing in SQL
-- can compare, search or index a number, on purpose.

CREATE TABLE company_accounts (
    id              UUID        PRIMARY KEY,
    company_id      UUID        NOT NULL,
    owner_id        TEXT        NOT NULL,
    -- The limit is `common::company_account::MAX_LABEL`.
    label           TEXT        NOT NULL CHECK (char_length(label) BETWEEN 1 AND 100),
    -- Ciphertext. The bounds are `MIN_SEALED` and `MAX_SEALED`: a 12-byte
    -- nonce, the number (1 to 200 characters, four bytes each at most),
    -- a 16-byte tag.
    number          BYTEA       NOT NULL CHECK (octet_length(number) BETWEEN 29 AND 828),
    -- Which key: its fingerprint (`DataKey::fingerprint`). A row whose
    -- fingerprint is not the installation's can't be read there (a
    -- restore from elsewhere; a later rotation re-encrypts by it).
    key_fingerprint INTEGER     NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The company and the row are one account's: the key names the
    -- company by id AND owner (migration 060's unique key).
    CONSTRAINT company_accounts_company
        FOREIGN KEY (company_id, owner_id) REFERENCES companies (id, owner_id) ON DELETE CASCADE
);

-- A company's account numbers, and the cascade from it.
CREATE INDEX company_accounts_company_idx ON company_accounts (company_id);
