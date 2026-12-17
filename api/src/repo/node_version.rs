use async_trait::async_trait;
use common::when::Timestamp;
use common::{
    EmberTroveError,
    id::{NodeId, NodeVersionId},
    node_version::NodeVersion,
    note::ViaToken,
};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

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

    /// List up to `limit` most-recent versions for a node, newest first.
    async fn list(&self, node_id: NodeId, limit: i64) -> Result<Vec<NodeVersion>, EmberTroveError>;

    /// Fetch a single version by ID.
    async fn get(&self, id: NodeVersionId) -> Result<NodeVersion, EmberTroveError>;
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
}

/// The columns of a [`NodeVersionRow`] for a live read: with the token
/// mark. The backup reads [`BACKUP_COLS`], without it.
const COLS: &str = "id, node_id, body, created_by, created_at, via_token_id IS NOT NULL AS via_token, via_token_name";
/// The backup's columns: no token mark goes into an archive.
const BACKUP_COLS: &str =
    "id, node_id, body, created_by, created_at, false AS via_token, NULL::text AS via_token_name";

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

    async fn list(&self, node_id: NodeId, limit: i64) -> Result<Vec<NodeVersion>, EmberTroveError> {
        let rows = sqlx::query_as::<_, NodeVersionRow>(AssertSqlSafe(format!(
            "SELECT {COLS} FROM node_versions WHERE node_id = $1
             ORDER BY created_at DESC LIMIT $2"
        )))
        .bind(node_id.0)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list node versions failed: {e}")))?;

        Ok(rows.into_iter().map(NodeVersionRow::into_version).collect())
    }

    async fn get(&self, id: NodeVersionId) -> Result<NodeVersion, EmberTroveError> {
        sqlx::query_as::<_, NodeVersionRow>(AssertSqlSafe(format!(
            "SELECT {COLS} FROM node_versions WHERE id = $1"
        )))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("get node version failed: {e}")))?
        .map(NodeVersionRow::into_version)
        .ok_or_else(|| EmberTroveError::NotFound("node version not found".to_string()))
    }
}
