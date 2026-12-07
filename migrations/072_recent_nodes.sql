-- Migration 072: the Recent list belongs to the account (#422; owner
-- decision of 2026-12-06). It was kept in each browser's localStorage, so
-- a node opened or created on one machine was missing from Recent on
-- another.
--
-- One row per (person, node): the last time that person opened or created
-- it. The list read is the newest ten the reader can still open, with the
-- node's current title. A node's rows go with it. Never in a backup: this
-- is navigation, like a browser's history, and a restore replaces every
-- node anyway.

CREATE TABLE recent_nodes (
    subject_id TEXT        NOT NULL,
    node_id    UUID        NOT NULL REFERENCES nodes (id) ON DELETE CASCADE,
    viewed_at  TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (subject_id, node_id)
);

CREATE INDEX recent_nodes_newest ON recent_nodes (subject_id, viewed_at DESC);
