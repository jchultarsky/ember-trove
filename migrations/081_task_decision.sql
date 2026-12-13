-- #467 (owner decisions of 2026-12-13): a task can ask its person for a
-- decision. A flag on Open tasks, not a new task state; tasks only (a
-- capture never carries it).
--
-- NULL is no flag; a day is "flagged since", stamped with the setter's
-- own today (as #455 stamps Waiting). Set and cleared only by
-- PATCH /tasks/{id}. Every statement that writes a task's status clears it
-- when the task leaves Open, in that same statement (`DECISION_AFTER` in
-- repo/task.rs, `cancel_open_on`), so the CHECK below is never the
-- answer to a request.
--
-- Every existing row is NULL, so the CHECK is valid at once (not the
-- NOT VALID trap of migration 050).
--
-- This migration writes no data and changes no row.

ALTER TABLE node_tasks
    ADD COLUMN decision_since DATE,
    ADD CONSTRAINT node_tasks_decision_only_open
        CHECK (decision_since IS NULL OR status = 'open');
