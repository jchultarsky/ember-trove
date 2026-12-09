-- The weekly review, slice 2 (#460; owner decisions D3a and D4 of
-- 2026-12-09).
--
-- A debrief's note records the call it was about. Set only by
-- POST /nodes/{id}/debrief, for an event on the note's own node. A call
-- deleted later leaves the note as it is, unlinked.
ALTER TABLE node_notes
    ADD COLUMN debrief_of UUID REFERENCES events (id) ON DELETE SET NULL;
CREATE INDEX node_notes_debrief_of ON node_notes (debrief_of)
    WHERE debrief_of IS NOT NULL;

-- "No debrief needed": one reader's mark on a call, so the review stops
-- asking them. Screen state like notification_marks: purged with the
-- account, not backed up.
CREATE TABLE review_marks (
    subject_id TEXT NOT NULL,
    event_id UUID NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    marked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (subject_id, event_id)
);
