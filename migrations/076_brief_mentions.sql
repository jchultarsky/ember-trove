-- #426, slice 2: mentions of People in a Project's Brief.
--
-- A Brief is written by any editor of its Project, as a body is, so its
-- mentions follow the body's rule (`api/src/repo/mention.rs`): a row is
-- made only for a mention the save ADDS, of the saver's own person, in
-- the transaction that writes the Brief. A token with no row names
-- nobody. The Brief's three fields are read as one text
-- (`common::brief::BriefFields::text`).
--
-- A table of its own, not rows of `node_mentions`: as migration 057
-- says, one text's rows must never be read for another's, and a body and
-- its node's Brief share a key.
--
-- The Brief is keyed by its node, and so is this table. A removed Brief
-- takes its rows (cascade from `project_briefs`); a replaced one keeps
-- the rows its new text still holds. Who is told a name is read through
-- the node, so the rule of sight follows the Project's sharing.
--
-- No account column: whose a row is follows from `people.owner_id`.
--
-- This migration writes no data and changes no row.

CREATE TABLE brief_mentions (
    node_id   UUID NOT NULL REFERENCES project_briefs(node_id) ON DELETE CASCADE,
    person_id UUID NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    PRIMARY KEY (node_id, person_id)
);

-- "Mentioned in", and the cascade from a deleted person.
CREATE INDEX brief_mentions_person_idx ON brief_mentions (person_id);
