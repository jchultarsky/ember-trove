-- Migration 074: in-app notifications (#433; owner decisions of 2026-12-07).
--
-- The list is worked out when it is read, for the reader's own day; nothing
-- is generated in the background. Only what the person did with an item is
-- stored: read, dismissed. One row per (person, item key). A key holds ids
-- and a day, never words (`common::notification`). Rows older than 30 days
-- are pruned daily. Never in a backup: like Recent, this is the state of a
-- screen, not content. The account purge deletes them (SETTINGS).

CREATE TABLE notification_marks (
    subject_id   TEXT        NOT NULL,
    key          TEXT        NOT NULL CHECK (char_length(key) BETWEEN 1 AND 120),
    read_at      TIMESTAMPTZ,
    dismissed_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (subject_id, key)
);

CREATE INDEX notification_marks_age ON notification_marks (created_at);
