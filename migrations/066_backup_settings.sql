-- How many automatic backups the installation keeps (Admin → Backup).
-- One row at most; no row means the default (common::backup::AUTOMATIC_KEPT).
-- Installation settings, not account data: no owner column, not in a backup
-- archive, untouched by a restore or an account purge.
CREATE TABLE backup_settings (
    only_row       BOOLEAN     PRIMARY KEY DEFAULT TRUE CHECK (only_row),
    automatic_kept INTEGER     NOT NULL CHECK (automatic_kept BETWEEN 1 AND 100),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
