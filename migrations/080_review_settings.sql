-- The weekly review, slice 3 (#460; owner decision D6 of 2026-12-09): the
-- day of the week the bell asks for the review. One row per account that
-- chose a day; none means Friday (`common::review::DEFAULT_WEEKDAY`).
-- 1 is Monday, 7 Sunday. A person's own setting, like `notification_marks`:
-- purged with the account, not backed up.
CREATE TABLE review_settings (
    subject_id TEXT PRIMARY KEY,
    weekday SMALLINT NOT NULL CHECK (weekday BETWEEN 1 AND 7),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
