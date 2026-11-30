-- S11a (#379, ONTOLOGY §10, §11): events. Something that happens, known
-- about and not completable: a title, a calendar day, an optional time
-- of day, an open type label, optional text, and at most one node (a
-- Project or an Area) it is about.
--
-- Owner decisions, 2026-11-30:
--   * An event follows its node: whoever can view the node sees it, its
--     editors change it. `owner_id` is who made it and grants nothing
--     there.
--   * An event with no node is its owner_id's alone. The admin role does
--     not reach it.
--   * The day and the time are as written: a DATE and a TIME, with no
--     time zone on purpose. Never turn them into a timestamp in SQL.
--   * "Occurred" is not stored: it is the reader's own calendar against
--     `on_day`.
--
-- "The node is a Project or an Area" is the API's rule
-- (`common::event::kind_holds_events`), as for tasks: a node's kind can
-- change, and a CHECK can't look at another table.

CREATE TABLE events (
    id         UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_id   TEXT        NOT NULL,
    -- With the node goes the event, as a note and a task do.
    node_id    UUID        REFERENCES nodes (id) ON DELETE CASCADE,
    -- The limits are `common::event::MAX_TITLE`, `MAX_LABEL`, `MAX_BODY`.
    title      TEXT        NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    on_day     DATE        NOT NULL,
    at_time    TIME,
    label      TEXT        CHECK (char_length(label) BETWEEN 1 AND 50),
    body       TEXT        CHECK (char_length(body) BETWEEN 1 AND 10000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A node's events, and the cascade from it.
CREATE INDEX events_node_idx ON events (node_id, on_day) WHERE node_id IS NOT NULL;
-- A person's private events by day.
CREATE INDEX events_private_idx ON events (owner_id, on_day) WHERE node_id IS NULL;
-- The window read of events on nodes, and the purge.
CREATE INDEX events_day_idx ON events (on_day);
CREATE INDEX events_owner_idx ON events (owner_id);

-- `updated_at` is the version a save is checked against.
CREATE TRIGGER events_touch_updated_at
    BEFORE UPDATE ON events
    FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
