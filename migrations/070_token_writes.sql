-- #412, stage 3: a body version or a Brief saved with a personal API token
-- says so. As on notes (069): the token's id (no foreign key, so deleting
-- a token's record changes nothing here) and its name when it was used;
-- the API tells the name to the one who made the change only. Neither is
-- in a backup.
ALTER TABLE node_versions
    ADD COLUMN via_token_id UUID,
    ADD COLUMN via_token_name TEXT,
    ADD CONSTRAINT node_versions_via_token_whole
        CHECK ((via_token_id IS NULL) = (via_token_name IS NULL)),
    ADD CONSTRAINT node_versions_via_token_name_length
        CHECK (via_token_name IS NULL OR char_length(via_token_name) BETWEEN 1 AND 80);

ALTER TABLE project_briefs
    ADD COLUMN via_token_id UUID,
    ADD COLUMN via_token_name TEXT,
    ADD CONSTRAINT project_briefs_via_token_whole
        CHECK ((via_token_id IS NULL) = (via_token_name IS NULL)),
    ADD CONSTRAINT project_briefs_via_token_name_length
        CHECK (via_token_name IS NULL OR char_length(via_token_name) BETWEEN 1 AND 80);
