-- Migration 077: "Keep active" in the review of quiet projects (#443,
-- readiness slice 1; owner decision of 2026-12-08).
--
-- The dashboard offers a person's own active projects that nobody has
-- touched for 60 days (`common::quiet`): park one, or keep it active. A
-- keep hides the project until it has been quiet for another 60 days after
-- it; this table remembers when.
--
-- One row per (person, project). A project's rows go with it. It is the
-- person's own screen state, like `recent_nodes` and `notification_marks`:
-- in the account purge (SETTINGS), never in a backup (a restore replaces
-- every node, and the cascade empties it; the worst a restore can do is
-- show a kept project in the review again).
--
-- This migration writes no data and changes no row.

CREATE TABLE project_review_kept (
    subject_id TEXT        NOT NULL,
    node_id    UUID        NOT NULL REFERENCES nodes (id) ON DELETE CASCADE,
    kept_at    TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (subject_id, node_id)
);
