-- #412, stage 2: a note added with a personal API token says so.
--
-- `via_token_id` names the token (no foreign key: deleting a revoked
-- token's record must not change History), `via_token_name` is its name
-- when it was used. The API tells the name to the note's author only.
-- Neither is in a backup: a restored note loses the mark.
ALTER TABLE node_notes
    ADD COLUMN via_token_id UUID,
    ADD COLUMN via_token_name TEXT,
    ADD CONSTRAINT node_notes_via_token_whole
        CHECK ((via_token_id IS NULL) = (via_token_name IS NULL)),
    ADD CONSTRAINT node_notes_via_token_name_length
        CHECK (via_token_name IS NULL OR char_length(via_token_name) BETWEEN 1 AND 80);
