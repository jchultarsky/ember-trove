-- S13 (#390; ONTOLOGY §6): People, Companies and Tasks are vertices of the
-- graph, and a place a person drags one to is kept (owner decision,
-- 2026-12-03). Nodes keep `node_positions`: one layout per node, written by
-- its owner. These are per account: `owner_id` is the account whose graph
-- it is.
--
-- One foreign key per kind, each cascading, so a deleted vertex takes its
-- place with it and no row names a vertex that is gone.
--
-- SECURITY: a person's and a company's key names the row by
-- `(id, owner_id)` (migration 060's keys), so no writer can store a place
-- in one account's graph for another account's person or company. A task
-- has no such key: a reader keeps a place for a task on a Project shared
-- with them. The API writes one only for a task the caller can view.
CREATE TABLE graph_vertex_positions (
    owner_id    TEXT             NOT NULL,
    person_id   UUID             NULL,
    company_id  UUID             NULL,
    task_id     UUID             NULL REFERENCES node_tasks(id) ON DELETE CASCADE,
    x           DOUBLE PRECISION NOT NULL,
    y           DOUBLE PRECISION NOT NULL,
    updated_at  TIMESTAMPTZ      NOT NULL DEFAULT now(),
    CONSTRAINT graph_vertex_positions_one_vertex
        CHECK (num_nonnulls(person_id, company_id, task_id) = 1),
    CONSTRAINT graph_vertex_positions_person_fkey
        FOREIGN KEY (person_id, owner_id) REFERENCES people (id, owner_id) ON DELETE CASCADE,
    CONSTRAINT graph_vertex_positions_company_fkey
        FOREIGN KEY (company_id, owner_id) REFERENCES companies (id, owner_id) ON DELETE CASCADE
);

CREATE UNIQUE INDEX graph_vertex_positions_person
    ON graph_vertex_positions (owner_id, person_id) WHERE person_id IS NOT NULL;
CREATE UNIQUE INDEX graph_vertex_positions_company
    ON graph_vertex_positions (owner_id, company_id) WHERE company_id IS NOT NULL;
CREATE UNIQUE INDEX graph_vertex_positions_task
    ON graph_vertex_positions (owner_id, task_id) WHERE task_id IS NOT NULL;
-- The cascades look rows up by the vertex alone.
CREATE INDEX graph_vertex_positions_person_idx  ON graph_vertex_positions (person_id)  WHERE person_id IS NOT NULL;
CREATE INDEX graph_vertex_positions_company_idx ON graph_vertex_positions (company_id) WHERE company_id IS NOT NULL;
CREATE INDEX graph_vertex_positions_task_idx    ON graph_vertex_positions (task_id)    WHERE task_id IS NOT NULL;
