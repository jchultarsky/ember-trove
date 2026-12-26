use async_trait::async_trait;
use common::when::Timestamp;
use common::{
    EmberTroveError,
    activity::ActivityAction,
    id::{NodeId, NodeVersionId},
    node_version::{IS_CURRENT, NodeVersion},
    note::ViaToken,
};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use super::activity::{ActivityActor, record_in};

#[async_trait]
pub trait NodeVersionRepo: Send + Sync + 'static {
    /// All versions across all nodes, for backup purposes.
    async fn list_all(&self) -> Result<Vec<NodeVersion>, EmberTroveError>;

    /// Record a snapshot of `body` for `node_id`, attributed to `created_by`.
    async fn record(
        &self,
        node_id: NodeId,
        body: &str,
        created_by: &str,
    ) -> Result<(), EmberTroveError>;

    /// [`NodeVersionRepo::record`], marked as saved with the token `via`
    /// (#412, stage 3). The default ignores `via`: only the Postgres repo
    /// records it.
    async fn record_via(
        &self,
        node_id: NodeId,
        body: &str,
        created_by: &str,
        via: Option<&ViaToken>,
    ) -> Result<(), EmberTroveError> {
        let _ = via;
        self.record(node_id, body, created_by).await
    }

    /// List up to `limit` versions of a node, newest first, after the
    /// `offset` newest.
    async fn list(
        &self,
        node_id: NodeId,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<NodeVersion>, EmberTroveError>;

    /// Fetch a single version by ID.
    async fn get(&self, id: NodeVersionId) -> Result<NodeVersion, EmberTroveError>;

    /// Delete versions of `node_id` for good, and say so in Activity in
    /// the same transaction: a delete that can't write its line is not
    /// made. Never the current one ([`IS_CURRENT_SQL`]). Answers how many went.
    ///
    /// The caller has checked the rights on the node; a version of another
    /// node is a missing one.
    async fn delete(
        &self,
        node_id: NodeId,
        which: Which,
        actor: &ActivityActor,
    ) -> Result<u64, EmberTroveError>;
}

/// Which versions of a node a delete is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// This one. Refused (`Validation`) when it is the current text.
    One(NodeVersionId),
    /// This one and every older one, leaving out the current text. One
    /// newer than it stays: the caller has not read it.
    Through(NodeVersionId),
}

// ── Internal row type ─────────────────────────────────────────────────────────

#[derive(FromRow)]
struct NodeVersionRow {
    id: Uuid,
    node_id: Uuid,
    body: String,
    created_by: String,
    created_at: Timestamp,
    via_token: bool,
    via_token_name: Option<String>,
    is_current: bool,
}

/// In SQL: the row `node_versions` is its node's newest version, and says
/// what the node says now. Read by the list and by the delete, so what the
/// page offers is what the API does.
const IS_CURRENT_SQL: &str = "(EXISTS (SELECT 1 FROM nodes n \
       WHERE n.id = node_versions.node_id AND COALESCE(n.body, '') = node_versions.body) \
     AND NOT EXISTS (SELECT 1 FROM node_versions newer \
       WHERE newer.node_id = node_versions.node_id \
         AND (newer.created_at, newer.id) > (node_versions.created_at, node_versions.id)))";

/// The columns of a [`NodeVersionRow`] for a live read: with the token
/// mark. The backup reads [`BACKUP_COLS`], without it. The current mark is
/// [`IS_CURRENT_SQL`], beside these.
const COLS: &str = "id, node_id, body, created_by, created_at, via_token_id IS NOT NULL AS via_token, via_token_name";
/// The backup's columns: no token mark goes into an archive.
const BACKUP_COLS: &str = "id, node_id, body, created_by, created_at, false AS via_token, NULL::text AS via_token_name, false AS is_current";

impl NodeVersionRow {
    fn into_version(self) -> NodeVersion {
        NodeVersion {
            id: NodeVersionId(self.id),
            node_id: NodeId(self.node_id),
            body: self.body,
            created_by: self.created_by,
            created_at: self.created_at,
            via_token: self.via_token,
            via_token_name: self.via_token_name,
            is_current: self.is_current,
        }
    }
}

// ── Postgres implementation ───────────────────────────────────────────────────

pub struct PgNodeVersionRepo {
    pool: PgPool,
}

impl PgNodeVersionRepo {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Every stored node version. A free function so the backup can run it on its one
/// snapshot transaction (`backup::read_snapshot`).
pub(crate) async fn list_all_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
) -> Result<Vec<NodeVersion>, EmberTroveError> {
    let rows = sqlx::query_as::<_, NodeVersionRow>(AssertSqlSafe(format!(
        "SELECT {BACKUP_COLS} FROM node_versions ORDER BY created_at ASC"
    )))
    .fetch_all(ex)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("list_all node_versions failed: {e}")))?;

    Ok(rows.into_iter().map(NodeVersionRow::into_version).collect())
}

#[async_trait]
impl NodeVersionRepo for PgNodeVersionRepo {
    async fn list_all(&self) -> Result<Vec<NodeVersion>, EmberTroveError> {
        list_all_on(&self.pool).await
    }

    async fn record(
        &self,
        node_id: NodeId,
        body: &str,
        created_by: &str,
    ) -> Result<(), EmberTroveError> {
        self.record_via(node_id, body, created_by, None).await
    }

    async fn record_via(
        &self,
        node_id: NodeId,
        body: &str,
        created_by: &str,
        via: Option<&ViaToken>,
    ) -> Result<(), EmberTroveError> {
        sqlx::query(
            "INSERT INTO node_versions (node_id, body, created_by, via_token_id, via_token_name)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(node_id.0)
        .bind(body)
        .bind(created_by)
        .bind(via.map(|v| v.id))
        .bind(via.map(|v| v.name.as_str()))
        .execute(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("record node version failed: {e}")))?;
        Ok(())
    }

    async fn list(
        &self,
        node_id: NodeId,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<NodeVersion>, EmberTroveError> {
        let rows = sqlx::query_as::<_, NodeVersionRow>(AssertSqlSafe(format!(
            "SELECT {COLS}, {IS_CURRENT_SQL} AS is_current
             FROM node_versions WHERE node_id = $1
             ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3"
        )))
        .bind(node_id.0)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list node versions failed: {e}")))?;

        Ok(rows.into_iter().map(NodeVersionRow::into_version).collect())
    }

    async fn get(&self, id: NodeVersionId) -> Result<NodeVersion, EmberTroveError> {
        sqlx::query_as::<_, NodeVersionRow>(AssertSqlSafe(format!(
            "SELECT {COLS}, {IS_CURRENT_SQL} AS is_current
             FROM node_versions WHERE id = $1"
        )))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("get node version failed: {e}")))?
        .map(NodeVersionRow::into_version)
        .ok_or_else(|| EmberTroveError::NotFound("node version not found".to_string()))
    }

    async fn delete(
        &self,
        node_id: NodeId,
        which: Which,
        actor: &ActivityActor,
    ) -> Result<u64, EmberTroveError> {
        let db_err =
            |e: sqlx::Error| EmberTroveError::Internal(format!("delete node version: {e}"));
        let missing = || EmberTroveError::NotFound("node version not found".to_string());
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        // The node before its versions, as the node's own delete takes them
        // (the log line's foreign key would take it anyway, but after).
        sqlx::query("SELECT 1 FROM nodes WHERE id = $1 FOR KEY SHARE")
            .bind(node_id.0)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .ok_or_else(missing)?;
        let (NodeVersionId(id), older) = match which {
            Which::One(id) => (id, false),
            Which::Through(id) => (id, true),
        };
        let current: bool = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT {IS_CURRENT_SQL} FROM node_versions WHERE id = $1 AND node_id = $2"
        )))
        .bind(id)
        .bind(node_id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or_else(missing)?;
        if current && !older {
            return Err(EmberTroveError::Validation(IS_CURRENT.to_string()));
        }
        // The named one's own place is read in the statement, so the set is
        // "it and older" whatever was saved since the caller's read.
        let gone: Vec<Timestamp> = sqlx::query_scalar(AssertSqlSafe(format!(
            "DELETE FROM node_versions
             WHERE node_id = $2
               AND (id = $1 OR ($3 AND (created_at, id) <=
                     (SELECT t.created_at, t.id FROM node_versions t
                      WHERE t.id = $1 AND t.node_id = $2)))
               AND NOT {IS_CURRENT_SQL}
             RETURNING created_at"
        )))
        .bind(id)
        .bind(node_id.0)
        .bind(older)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(newest) = gone.iter().max() else {
            // Only the current text was left to delete, or a delete at the
            // same moment took the one named.
            return if older { Ok(0) } else { Err(missing()) };
        };
        let count = u64::try_from(gone.len()).unwrap_or(u64::MAX);
        record_in(
            &mut tx,
            node_id,
            &actor.subject_id,
            ActivityAction::VersionsDeleted,
            actor.metadata_with(serde_json::json!({
                "count": count,
                "newest_at": newest.rfc3339(),
            })),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        Ok(count)
    }
}
