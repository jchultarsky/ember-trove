-- S11a (#379, ONTOLOGY §11): the People an event names.
--
-- Owner decision, 2026-11-30: beside its one Project or Area, an event
-- may name any number of its owner's People, and they are shown only to
-- that owner, never to someone the node is shared with.
--
-- So a row belongs to an ACCOUNT, not to the event: `owner_id` is the
-- account whose person this is, and a row is only ever read for its
-- owner_id. Each reader of a shared event has their own rows on it, and
-- sees no one else's. The admin role does not reach them.
--
-- PRIVACY: the person and the row are one account's. The key names the
-- person by id AND owner (migration 060's unique key), so no writer can
-- put one account's person under another account's name.

CREATE TABLE event_people (
    event_id   UUID        NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    person_id  UUID        NOT NULL,
    owner_id   TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (event_id, person_id),
    CONSTRAINT event_people_person
        FOREIGN KEY (person_id, owner_id) REFERENCES people (id, owner_id) ON DELETE CASCADE
);

-- A person's events (the merge tool, the cascade from the person).
CREATE INDEX event_people_person_idx ON event_people (person_id);
