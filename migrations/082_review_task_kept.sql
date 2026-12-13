-- #467 (owner decision of 2026-12-13): "Keep undated" in the weekly
-- review's sweep of open tasks with no date. A keep takes the task out of
-- the sweep for four weeks (`common::review::KEEP_UNDATED_DAYS`); this
-- table remembers when.
--
-- One row per (person, task). A task's rows go with it (deleting it for
-- good; a task in the trash keeps its row, and is not in the sweep).
-- Screen state, like `project_review_kept` and `review_marks`: in the
-- account purge (SETTINGS), never in a backup (a restore can at worst ask
-- about a kept task again).
--
-- This migration writes no data and changes no row.

CREATE TABLE review_task_kept (
    subject_id TEXT        NOT NULL,
    task_id    UUID        NOT NULL REFERENCES node_tasks (id) ON DELETE CASCADE,
    kept_at    TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (subject_id, task_id)
);
