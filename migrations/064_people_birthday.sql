-- S11b (#383, ONTOLOGY §11): a person's birthday. "People's birthdays are
-- computed from the Person record and shown yearly — never stored as
-- Events": this is the record's field, and the days it falls on are worked
-- out in Rust (`common::birthday`).
--
-- Owner decision, 2026-11-30: a month and a day, and the year when it is
-- known. Three small numbers, never a DATE: a DATE needs a year, and a
-- made-up one would be read as a fact. Never turn them into a timestamp.
--
-- The checks are `common::birthday::Birthday::checked`, said again where
-- the data lives: a restore and a backfill write here too.

ALTER TABLE people
    ADD COLUMN birth_month SMALLINT,
    ADD COLUMN birth_day   SMALLINT,
    ADD COLUMN birth_year  SMALLINT,
    -- A month and a day together or not at all; a year only with them.
    ADD CONSTRAINT people_birthday_whole CHECK (
        (birth_month IS NULL) = (birth_day IS NULL)
        AND (birth_year IS NULL OR birth_month IS NOT NULL)
    ),
    -- A day of that month. 29 February is one: without a year it has to be.
    ADD CONSTRAINT people_birthday_a_day CHECK (
        birth_month IS NULL
        OR (
            birth_month BETWEEN 1 AND 12
            AND birth_day BETWEEN 1 AND CASE
                WHEN birth_month = 2 THEN 29
                WHEN birth_month IN (4, 6, 9, 11) THEN 30
                ELSE 31
            END
        )
    ),
    -- `common::birthday::MIN_YEAR` and `MAX_YEAR`.
    ADD CONSTRAINT people_birth_year_range CHECK (
        birth_year IS NULL OR birth_year BETWEEN 1800 AND 2200
    ),
    -- With a year, 29 February only in a year that has one.
    ADD CONSTRAINT people_birthday_leap CHECK (
        birth_year IS NULL
        OR NOT (birth_month = 2 AND birth_day = 29)
        OR (birth_year % 4 = 0 AND (birth_year % 100 <> 0 OR birth_year % 400 = 0))
    );
