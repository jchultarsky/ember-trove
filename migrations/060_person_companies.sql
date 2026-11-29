-- S10b (#373, ONTOLOGY §8.1): links between People and Companies.
-- "People are links, never a field": a person is linked to any number of
-- the same account's companies, each link with the title they have there
-- (owner decisions, 2026-11-29).
--
-- `people.company` and `people.position` are not touched and nothing is
-- made from them here: the free-text line stays for a person who is not
-- linked, and is offered to its owner as a suggestion. No company is
-- ever created without its owner's click, by a migration least of all.
--
-- PRIVACY: both ends are owner-only (§14), and a link is read only for
-- its owner_id. The admin role does not reach it.

-- A link's two ends must belong to one account. The link carries the
-- account, and each foreign key names the row by id AND owner: the
-- database refuses a link that ties one account's person to another's
-- company, whoever writes it (a route, a restore, anything later).
ALTER TABLE people    ADD CONSTRAINT people_id_owner_key    UNIQUE (id, owner_id);
ALTER TABLE companies ADD CONSTRAINT companies_id_owner_key UNIQUE (id, owner_id);

CREATE TABLE person_companies (
    person_id   UUID        NOT NULL,
    company_id  UUID        NOT NULL,
    owner_id    TEXT        NOT NULL,
    -- What they are there. The limit is `common::company_link::MAX_TITLE`.
    title       TEXT        NULL CHECK (title IS NULL OR char_length(title) BETWEEN 1 AND 200),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- One link per pair.
    PRIMARY KEY (person_id, company_id),
    CONSTRAINT person_companies_person
        FOREIGN KEY (person_id, owner_id) REFERENCES people (id, owner_id) ON DELETE CASCADE,
    CONSTRAINT person_companies_company
        FOREIGN KEY (company_id, owner_id) REFERENCES companies (id, owner_id) ON DELETE CASCADE
);

-- A company's people (the reverse view), and the cascade from a company.
CREATE INDEX person_companies_company_idx ON person_companies (company_id);
-- All of an account's links, for its list of people.
CREATE INDEX person_companies_owner_idx ON person_companies (owner_id);
