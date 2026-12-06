-- Anonymous usage counters (common::usage). Per day, how often a page was
-- opened, which page led to which, and a short list of actions. No account,
-- no time of day, no id, no typed text: these are installation statistics,
-- not account data. Not in a backup archive, untouched by a restore or an
-- account purge. The daily sweep deletes days older than
-- common::usage::KEPT_DAYS.
CREATE TABLE usage_daily (
    day    DATE   NOT NULL,
    event  TEXT   NOT NULL CHECK (length(event) BETWEEN 1 AND 64),
    count  BIGINT NOT NULL CHECK (count > 0),
    PRIMARY KEY (day, event)
);

CREATE TABLE usage_paths (
    day       DATE   NOT NULL,
    from_page TEXT   NOT NULL CHECK (length(from_page) BETWEEN 1 AND 32),
    to_page   TEXT   NOT NULL CHECK (length(to_page) BETWEEN 1 AND 32),
    count     BIGINT NOT NULL CHECK (count > 0),
    PRIMARY KEY (day, from_page, to_page)
);
