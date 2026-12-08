-- #426, slice 1: mentions of People in task titles.
--
-- A task's title is written by any editor of its node, as a body is, so
-- its mentions follow the body's rule (`api/src/repo/mention.rs`): a row
-- is made only for a mention the save ADDS, of the saver's own person,
-- in the transaction that writes the title. A token with no row names
-- nobody.
--
-- A table of its own, not a column on `node_mentions`: as migration 057
-- says, one text's rows must never be read for another's. Who is told a
-- name is read through the task's current node (`node_tasks.node_id`),
-- never from a copy here, so a moved task takes its rows along and the
-- rule of sight follows the node it is on.
--
-- Both ends cascade. A task in the trash keeps its rows (it can be
-- restored) and every read leaves them out, as for notes.
--
-- No account column: whose a row is follows from `people.owner_id`.
--
-- This migration writes no data and changes no row.

CREATE TABLE task_mentions (
    task_id   UUID NOT NULL REFERENCES node_tasks(id) ON DELETE CASCADE,
    person_id UUID NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, person_id)
);

-- "Mentioned in", and the cascade from a deleted person.
CREATE INDEX task_mentions_person_idx ON task_mentions (person_id);
