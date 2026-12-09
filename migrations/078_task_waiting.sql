-- Readiness, slice 2 (#455): who a Waiting task is waiting on, and since
-- when (owner decisions, 2026-12-09: reuse tasks; a person or a company
-- of one's own; the day stamped when the task becomes Waiting, and
-- correctable).
--
-- A table of its own, not columns on node_tasks: `Task` is what every
-- write answers and what a backup reads, and a party is a registry
-- entity that is told only to some readers (the mentions rule, S9). The
-- rows are read only for a reader (`repo::task_waiting::for_tasks`).
--
-- A row is read only while its task is Waiting; the statement that
-- changes a task's status deletes it or stamps it again. No date is
-- made up for a task that was Waiting before this migration (the
-- completed_at rule, 050).
--
-- PRIVACY: `owner_id` is the account the party belongs to. Each key
-- names the party by id AND owner (migration 060's unique keys), so no
-- writer can put one account's person or company under another's name.
-- A party deleted (by its owner, a merge's loser, a purge) is cleared,
-- with its owner, and the day stays.

CREATE TABLE task_waiting (
    task_id    UUID PRIMARY KEY REFERENCES node_tasks (id) ON DELETE CASCADE,
    since      DATE NOT NULL,
    owner_id   TEXT,
    person_id  UUID,
    company_id UUID,
    CONSTRAINT task_waiting_one_party
        CHECK (person_id IS NULL OR company_id IS NULL),
    CONSTRAINT task_waiting_owner_with_party
        CHECK ((owner_id IS NULL) = (person_id IS NULL AND company_id IS NULL)),
    CONSTRAINT task_waiting_person
        FOREIGN KEY (person_id, owner_id) REFERENCES people (id, owner_id)
        ON DELETE SET NULL (person_id, owner_id),
    CONSTRAINT task_waiting_company
        FOREIGN KEY (company_id, owner_id) REFERENCES companies (id, owner_id)
        ON DELETE SET NULL (company_id, owner_id)
);

-- The foreign keys' actions, and the merge tool.
CREATE INDEX task_waiting_person_idx ON task_waiting (person_id) WHERE person_id IS NOT NULL;
CREATE INDEX task_waiting_company_idx ON task_waiting (company_id) WHERE company_id IS NOT NULL;
