//! Account lifecycle (#239): the suspended-account list, and purging an
//! account's data.

use common::when::Timestamp;
use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use common::{
    EmberTroveError,
    admin::{DELETED_ACCOUNT, DELETED_ACCOUNT_NAME, PurgeCounts},
};
use sqlx::{AssertSqlSafe, PgConnection, PgPool, SqlSafeStr};

#[async_trait]
pub trait AccountRepo: Send + Sync {
    /// Every suspended subject.
    async fn suspended(&self) -> Result<HashSet<String>, EmberTroveError>;

    /// Record the subject as suspended by `by`. Suspending an account
    /// that is already suspended keeps the first record.
    async fn suspend(&self, subject_id: &str, by: &str) -> Result<(), EmberTroveError>;

    /// Remove the subject from the list. Missing is fine. A deleted
    /// account's row stays (see `mark_deleted`).
    async fn unsuspend(&self, subject_id: &str) -> Result<(), EmberTroveError>;

    /// Keep the subject suspended after its account is deleted, until
    /// `purge_deleted_before` drops it (an ID token issued before the
    /// deletion is valid until it expires).
    async fn mark_deleted(&self, subject_id: &str, by: &str) -> Result<(), EmberTroveError>;

    /// Drop the rows of accounts deleted before `cutoff`. Returns how many.
    async fn purge_deleted_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError>;

    /// When each account's admin role was removed (Unix seconds), for
    /// `auth::demoted`.
    async fn demotions(&self) -> Result<HashMap<String, i64>, EmberTroveError>;

    /// Record that the subject's admin role is being removed now, and
    /// return the time recorded. A later demotion moves the time forward.
    async fn record_demotion(&self, subject_id: &str) -> Result<i64, EmberTroveError>;

    /// Drop demotions recorded before `cutoff`. Returns how many.
    async fn purge_demotions_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError>;

    /// Every deleted account still on the list. The daily sweep purges
    /// each again before dropping its row, for anything written after the
    /// first purge (a request already in flight, another instance that
    /// hadn't refreshed its list yet).
    async fn deleted(&self) -> Result<Vec<String>, EmberTroveError>;

    /// What `purge` would remove now. Counts only (§14).
    async fn deletion_preview(&self, subject_id: &str) -> Result<PurgeCounts, EmberTroveError>;

    /// Delete everything the subject owns, in one transaction (owner
    /// decisions, 2026-11-01):
    /// - their nodes go, with everything on them, shared or not;
    /// - their notes go, on any node; their live tasks on other people's
    ///   nodes pass to the node's owner (off My Day), and the rest go;
    /// - their captures, People, Companies, tags, templates, saved searches,
    ///   favorites, webhooks and editor settings go;
    /// - grants to them go; what stays on other people's nodes and names
    ///   them (History entries, version authorship, `granted_by`) is
    ///   anonymised to `DELETED_ACCOUNT`, matching their sub and `email`;
    /// - their files are queued in `object_deletions` (by the attachment
    ///   trigger), for deletion from storage after the commit;
    /// - removed-edge archive rows with an end that no longer exists go.
    ///
    /// A second run finds nothing and returns zero counts.
    async fn purge(
        &self,
        subject_id: &str,
        email: Option<&str>,
    ) -> Result<PurgeCounts, EmberTroveError>;
}

pub struct PgAccountRepo {
    pool: PgPool,
}

impl PgAccountRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AccountRepo for PgAccountRepo {
    async fn suspended(&self) -> Result<HashSet<String>, EmberTroveError> {
        let rows: Vec<String> = sqlx::query_scalar("SELECT subject_id FROM suspended_accounts")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| {
                EmberTroveError::Internal(format!("list suspended accounts failed: {e}"))
            })?;
        Ok(rows.into_iter().collect())
    }

    async fn suspend(&self, subject_id: &str, by: &str) -> Result<(), EmberTroveError> {
        sqlx::query(
            "INSERT INTO suspended_accounts (subject_id, suspended_by) VALUES ($1, $2)
             ON CONFLICT (subject_id) DO NOTHING",
        )
        .bind(subject_id)
        .bind(by)
        .execute(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("suspend account failed: {e}")))?;
        Ok(())
    }

    async fn unsuspend(&self, subject_id: &str) -> Result<(), EmberTroveError> {
        sqlx::query("DELETE FROM suspended_accounts WHERE subject_id = $1 AND deleted_at IS NULL")
            .bind(subject_id)
            .execute(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("unsuspend account failed: {e}")))?;
        Ok(())
    }

    async fn mark_deleted(&self, subject_id: &str, by: &str) -> Result<(), EmberTroveError> {
        sqlx::query(
            "INSERT INTO suspended_accounts (subject_id, suspended_by, deleted_at)
             VALUES ($1, $2, now())
             ON CONFLICT (subject_id) DO UPDATE
                SET deleted_at = COALESCE(suspended_accounts.deleted_at, now())",
        )
        .bind(subject_id)
        .bind(by)
        .execute(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("mark account deleted failed: {e}")))?;
        Ok(())
    }

    async fn purge_deleted_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError> {
        let done = sqlx::query("DELETE FROM suspended_accounts WHERE deleted_at < $1")
            .bind(cutoff)
            .execute(&self.pool)
            .await
            .map_err(|e| {
                EmberTroveError::Internal(format!("purge deleted accounts failed: {e}"))
            })?;
        Ok(done.rows_affected())
    }

    async fn demotions(&self) -> Result<HashMap<String, i64>, EmberTroveError> {
        let rows: Vec<(String, Timestamp)> =
            sqlx::query_as("SELECT subject_id, demoted_at FROM admin_demotions")
                .fetch_all(&self.pool)
                .await
                .map_err(|e| {
                    EmberTroveError::Internal(format!("list admin demotions failed: {e}"))
                })?;
        Ok(rows
            .into_iter()
            .map(|(subject, at)| (subject, demotion_second(at)))
            .collect())
    }

    async fn record_demotion(&self, subject_id: &str) -> Result<i64, EmberTroveError> {
        let at: Timestamp = sqlx::query_scalar(
            "INSERT INTO admin_demotions (subject_id) VALUES ($1)
             ON CONFLICT (subject_id) DO UPDATE SET demoted_at = now()
             RETURNING demoted_at",
        )
        .bind(subject_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("record admin demotion failed: {e}")))?;
        Ok(demotion_second(at))
    }

    async fn purge_demotions_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError> {
        let done = sqlx::query("DELETE FROM admin_demotions WHERE demoted_at < $1")
            .bind(cutoff)
            .execute(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("purge admin demotions failed: {e}")))?;
        Ok(done.rows_affected())
    }

    async fn deleted(&self) -> Result<Vec<String>, EmberTroveError> {
        sqlx::query_scalar("SELECT subject_id FROM suspended_accounts WHERE deleted_at IS NOT NULL")
            .fetch_all(&self.pool)
            .await
            .map_err(purge_err)
    }

    async fn deletion_preview(&self, subject_id: &str) -> Result<PurgeCounts, EmberTroveError> {
        let mut conn = self.pool.acquire().await.map_err(purge_err)?;
        let shared_nodes = count(&mut conn, SHARED_NODES, subject_id).await?;
        let handed_over = count(&mut conn, TASKS_HANDED_OVER, subject_id).await?;
        let all_tasks = count(
            &mut conn,
            "SELECT count(*) FROM node_tasks WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        let mut settings = 0;
        for (table, column) in SETTINGS {
            let sql = format!("SELECT count(*) FROM {table} WHERE {column} = $1");
            settings += count(&mut conn, AssertSqlSafe(sql), subject_id).await?;
        }
        Ok(PurgeCounts {
            nodes: count(
                &mut conn,
                "SELECT count(*) FROM nodes WHERE owner_id = $1",
                subject_id,
            )
            .await?,
            shared_nodes,
            notes: count(
                &mut conn,
                "SELECT count(*) FROM node_notes WHERE owner_id = $1",
                subject_id,
            )
            .await?,
            tasks: all_tasks.saturating_sub(handed_over),
            tasks_handed_over: handed_over,
            captures: count(
                &mut conn,
                "SELECT count(*) FROM captures WHERE owner_id = $1",
                subject_id,
            )
            .await?,
            people: count(
                &mut conn,
                "SELECT count(*) FROM people WHERE owner_id = $1",
                subject_id,
            )
            .await?,
            companies: count(
                &mut conn,
                "SELECT count(*) FROM companies WHERE owner_id = $1",
                subject_id,
            )
            .await?,
            events: count(&mut conn, EVENTS_DELETED, subject_id).await?,
            files: count(&mut conn, FILES, subject_id).await?,
            settings,
        })
    }

    async fn purge(
        &self,
        subject_id: &str,
        email: Option<&str>,
    ) -> Result<PurgeCounts, EmberTroveError> {
        let mut tx = self.pool.begin().await.map_err(purge_err)?;
        // Two purges of one account (a double click) queue behind each
        // other; the second then finds nothing.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ember.purge.' || $1))")
            .bind(subject_id)
            .execute(&mut *tx)
            .await
            .map_err(purge_err)?;
        // Lock their nodes: a write that needs one (an upload, a note by a
        // sharee) waits for the purge and then finds it gone, instead of
        // landing in between.
        // In id order: the cascade locks a subtree's nodes the same way
        // (`NodeRepo::set_project_state`), and two transactions that take
        // many rows in different orders can deadlock.
        sqlx::query("SELECT 1 FROM nodes WHERE owner_id = $1 ORDER BY id FOR UPDATE")
            .bind(subject_id)
            .execute(&mut *tx)
            .await
            .map_err(purge_err)?;
        // Then their tasks, in id order too, for the same reason: the
        // statements below hand over and delete them in no fixed order.
        sqlx::query("SELECT 1 FROM node_tasks WHERE owner_id = $1 ORDER BY id FOR UPDATE")
            .bind(subject_id)
            .execute(&mut *tx)
            .await
            .map_err(purge_err)?;

        let shared_nodes = count(&mut tx, SHARED_NODES, subject_id).await?;

        // Their files: the node cascade deletes the attachment rows, and the
        // `attachments_queue_object` trigger queues each file for storage.
        let files = count(&mut tx, FILES, subject_id).await?;

        // Live tasks on other people's nodes pass to the node's owner, off
        // My Day (it was the deleted account's day, not theirs).
        let tasks_handed_over = exec(
            &mut tx,
            "UPDATE node_tasks t
             SET owner_id = n.owner_id, focus_date = NULL, sort_order = 0
             FROM nodes n
             WHERE t.node_id = n.id AND t.owner_id = $1 AND n.owner_id <> $1
               AND t.deleted_at IS NULL",
            subject_id,
        )
        .await?;
        let tasks = exec(
            &mut tx,
            "DELETE FROM node_tasks WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        let notes = exec(
            &mut tx,
            "DELETE FROM node_notes WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        let captures = exec(
            &mut tx,
            "DELETE FROM captures WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        let people = exec(
            &mut tx,
            "DELETE FROM people WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        // No node reaches a company. Its links to people (S10b; already gone
        // with the people above), its account numbers (S10c) and its kept
        // graph places (S13) cascade from it.
        let companies = exec(
            &mut tx,
            "DELETE FROM companies WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        // S11a: an event they made on someone else's node stays with
        // that node, as a task does, and passes to its owner. The rest
        // (on no node, or on their own nodes) go. Before the nodes, so
        // those on their own nodes are counted here.
        exec(
            &mut tx,
            "UPDATE events e SET owner_id = n.owner_id FROM nodes n
             WHERE e.node_id = n.id AND e.owner_id = $1 AND n.owner_id <> $1",
            subject_id,
        )
        .await?;
        let events = exec(
            &mut tx,
            "DELETE FROM events WHERE owner_id = $1",
            subject_id,
        )
        .await?;
        // Before the nodes, so favorites of their own nodes are counted
        // here rather than vanishing in the cascade.
        let mut settings = 0;
        for (table, column) in SETTINGS {
            let sql = format!("DELETE FROM {table} WHERE {column} = $1");
            settings += exec(&mut tx, AssertSqlSafe(sql), subject_id).await?;
        }

        exec(
            &mut tx,
            "DELETE FROM permissions WHERE subject_id = $1",
            subject_id,
        )
        .await?;
        // Not counted with the settings: the person never saw this row.
        // A deleted account is refused outright (`suspended_accounts`).
        exec(
            &mut tx,
            "DELETE FROM admin_demotions WHERE subject_id = $1",
            subject_id,
        )
        .await?;
        anonymise(&mut tx, subject_id, email).await?;

        let nodes = exec(&mut tx, "DELETE FROM nodes WHERE owner_id = $1", subject_id).await?;

        // The edge archives have no foreign key, so the cascade misses them.
        // A row with an end that no longer exists can't be restored, and its
        // label is user text: drop it. That covers their nodes deleted just
        // now and any deleted earlier.
        for table in EDGE_ARCHIVES {
            let sql = format!(
                "DELETE FROM {table} t
                 WHERE NOT EXISTS (SELECT 1 FROM nodes n WHERE n.id = t.source_id)
                    OR NOT EXISTS (SELECT 1 FROM nodes n WHERE n.id = t.target_id)"
            );
            sqlx::query(AssertSqlSafe(sql))
                .execute(&mut *tx)
                .await
                .map_err(purge_err)?;
        }

        tx.commit().await.map_err(purge_err)?;
        Ok(PurgeCounts {
            nodes,
            shared_nodes,
            notes,
            tasks,
            tasks_handed_over,
            captures,
            people,
            companies,
            events,
            files,
            settings,
        })
    }
}

/// Their nodes that someone else holds a grant on.
const SHARED_NODES: &str = "SELECT count(DISTINCT n.id) FROM nodes n
     JOIN permissions p ON p.node_id = n.id AND p.subject_id <> $1
     WHERE n.owner_id = $1";

/// Their live tasks on other people's nodes.
const TASKS_HANDED_OVER: &str = "SELECT count(*) FROM node_tasks t JOIN nodes n ON n.id = t.node_id
     WHERE t.owner_id = $1 AND n.owner_id <> $1 AND t.deleted_at IS NULL";

/// Their events that a purge deletes: all but those on other people's
/// nodes, which are handed over.
const EVENTS_DELETED: &str = "SELECT count(*) FROM events e LEFT JOIN nodes n ON n.id = e.node_id
     WHERE e.owner_id = $1 AND (e.node_id IS NULL OR n.owner_id = $1)";

/// Files attached to their nodes.
const FILES: &str = "SELECT count(*) FROM attachments a JOIN nodes n ON n.id = a.node_id
     WHERE n.owner_id = $1";

/// A demotion's time as a token's `iat` is written: whole seconds. Rounded
/// up, so a token issued earlier in that same second still counts as older.
fn demotion_second(at: Timestamp) -> i64 {
    at.unix_seconds() + i64::from(at.inner().nanosecond() > 0)
}

/// Per-account settings: table and the column naming the account. Fixed
/// identifiers only; the subject is always a bind parameter.
const SETTINGS: [(&str, &str); 16] = [
    // Personal API tokens (#412): the account's credentials go first.
    ("api_tokens", "owner_id"),
    ("tags", "owner_id"),
    ("node_templates", "created_by"),
    ("search_presets", "owner_id"),
    ("user_favorites", "owner_id"),
    ("webhooks", "owner_id"),
    ("editor_prefs", "owner_id"),
    // Focus (#282): the account's own entries, on anyone's projects.
    // Other people's entries on this account's projects go with the nodes.
    ("project_focus", "subject_id"),
    // Where the account put People, Companies and Tasks in its graph
    // (S13): a place for a task on someone else's Project would outlive
    // the account otherwise.
    ("graph_vertex_positions", "owner_id"),
    // The Recent list (#422): the account's own entries, on anyone's nodes.
    ("recent_nodes", "subject_id"),
    // The account's own vaults (#417, part B).
    ("vault_providers", "owner_id"),
    // What the account did with its notifications (#433).
    ("notification_marks", "subject_id"),
    // The projects the account kept active in the quiet review (#443).
    ("project_review_kept", "subject_id"),
    // The calls the account marked "No debrief needed" (#460), on anyone's
    // events. Others' marks on this account's events go with the events.
    ("review_marks", "subject_id"),
    // The account's review day (#460, slice 3).
    ("review_settings", "subject_id"),
    // The tasks the account kept undated in the review's sweep (#467).
    // Its tasks' rows by others go with the tasks.
    ("review_task_kept", "subject_id"),
];

/// Archives of removed edges (migrations 033, 034, 041, 042).
const EDGE_ARCHIVES: [&str; 4] = [
    "edges_removed_033",
    "edges_removed_034",
    "edges_removed_041",
    "edges_removed_042",
];

/// Replace the subject (and their email) on what stays behind: History
/// entries on other people's nodes, the authorship of versions they saved
/// there, grants they made, suspensions they made and backups they took.
/// Entries they wrote lose their email and show `DELETED_ACCOUNT_NAME`;
/// any metadata value that is their sub or their email (a grant or an
/// invite naming them) is replaced too.
async fn anonymise(
    conn: &mut PgConnection,
    subject_id: &str,
    email: Option<&str>,
) -> Result<(), EmberTroveError> {
    for (table, column) in [
        ("permissions", "granted_by"),
        ("node_versions", "created_by"),
        ("suspended_accounts", "suspended_by"),
        ("backup_jobs", "created_by"),
        // Briefs they wrote on other people's projects (#282); those on
        // their own projects go with the nodes.
        ("project_briefs", "author_id"),
    ] {
        let sql = format!("UPDATE {table} SET {column} = $2 WHERE {column} = $1");
        sqlx::query(AssertSqlSafe(sql))
            .bind(subject_id)
            .bind(DELETED_ACCOUNT)
            .execute(&mut *conn)
            .await
            .map_err(purge_err)?;
    }
    sqlx::query(
        "UPDATE activity_log a SET
            subject_id = CASE WHEN a.subject_id = $1 THEN $3 ELSE a.subject_id END,
            metadata = CASE WHEN jsonb_typeof(a.metadata) <> 'object' THEN a.metadata
                ELSE COALESCE((
                    SELECT jsonb_object_agg(e.key, CASE
                        WHEN a.subject_id = $1 AND e.key = 'actor_name' THEN to_jsonb($4::text)
                        WHEN e.value = to_jsonb($1::text) THEN to_jsonb($3::text)
                        WHEN $2::text IS NOT NULL AND jsonb_typeof(e.value) = 'string'
                             AND lower(e.value #>> '{}') = lower($2::text)
                            THEN to_jsonb($4::text)
                        ELSE e.value END)
                    FROM jsonb_each(a.metadata) e
                    WHERE NOT (a.subject_id = $1 AND e.key = 'actor_email')
                ), '{}'::jsonb) END
         WHERE a.subject_id = $1
            OR (jsonb_typeof(a.metadata) = 'object' AND EXISTS (
                SELECT 1 FROM jsonb_each(a.metadata) e
                WHERE e.value = to_jsonb($1::text)
                   OR ($2::text IS NOT NULL AND jsonb_typeof(e.value) = 'string'
                       AND lower(e.value #>> '{}') = lower($2::text))
            ))",
    )
    .bind(subject_id)
    .bind(email)
    .bind(DELETED_ACCOUNT)
    .bind(DELETED_ACCOUNT_NAME)
    .execute(&mut *conn)
    .await
    .map_err(purge_err)?;
    Ok(())
}

async fn count(
    conn: &mut PgConnection,
    sql: impl SqlSafeStr,
    subject_id: &str,
) -> Result<u64, EmberTroveError> {
    let n: i64 = sqlx::query_scalar(sql)
        .bind(subject_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(purge_err)?;
    Ok(u64::try_from(n).unwrap_or(0))
}

async fn exec(
    conn: &mut PgConnection,
    sql: impl SqlSafeStr,
    subject_id: &str,
) -> Result<u64, EmberTroveError> {
    let done = sqlx::query(sql)
        .bind(subject_id)
        .execute(&mut *conn)
        .await
        .map_err(purge_err)?;
    Ok(done.rows_affected())
}

/// No subject or content in the message: it may reach the logs.
fn purge_err(e: sqlx::Error) -> EmberTroveError {
    EmberTroveError::Internal(format!("account purge failed: {e}"))
}
