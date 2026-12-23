-- A note can carry a date of its own (owner request, 2026-12-23;
-- docs/ONTOLOGY.md §9.2): something remembered late is filed where it
-- belongs in the History, not where it happened to be typed.
--
-- `created_at` stays what it was, when the note was written, and is never
-- changed. `dated_at` is the date the author gave it, or NULL. A note's
-- place is COALESCE(dated_at, created_at): `common::note::Note::at`, and
-- `place` in `repo/note.rs`.
--
-- This migration changes no row: every existing note stands where it was.

ALTER TABLE node_notes ADD COLUMN dated_at TIMESTAMPTZ;

-- The Notes feed is one owner's notes by date. The index it had (028) is on
-- `created_at`, which the feed no longer orders by; nothing else used it
-- (`node_notes_owner_id_idx` serves a lookup by owner).
DROP INDEX IF EXISTS idx_node_notes_owner_created;
CREATE INDEX idx_node_notes_owner_place
    ON node_notes (owner_id, (COALESCE(dated_at, created_at)) DESC);
