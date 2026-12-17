//! The Recent list (#422): `recent_nodes`, one row per (person, node).
//!
//! SECURITY: whose list it is is always `subject` (`&str`, the caller's
//! own sub: no admin bypass); which nodes it shows is `scope`, the lists'
//! rule (`subject_scope`: an admin may open every node). A node the reader
//! can no longer open is not answered, so a title never outlives a share.

use async_trait::async_trait;
use common::{
    EmberTroveError,
    id::NodeId,
    recent::{KEPT, RecentNode, SHOWN},
    when::Timestamp,
};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use super::visible_to;

#[async_trait]
pub trait RecentRepo: Send + Sync {
    /// The newest [`SHOWN`] entries of `subject` that `scope` may open.
    async fn list(
        &self,
        subject: &str,
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError>;

    /// `node` was opened or created by `subject` now. The caller has
    /// checked that they may open it. Answers the list.
    async fn record(
        &self,
        subject: &str,
        node: NodeId,
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError>;

    /// A browser's old list (newest first), put behind every entry the
    /// account has; an entry that exists is left as it is, and a node
    /// `scope` may not open is skipped. Answers the list.
    async fn seed(
        &self,
        subject: &str,
        nodes: &[NodeId],
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError>;
}

pub struct PgRecentRepo {
    pool: PgPool,
}

impl PgRecentRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    node_id: Uuid,
    title: String,
    node_type: String,
    viewed_at: Timestamp,
}

fn db(what: &str) -> impl Fn(sqlx::Error) -> EmberTroveError + '_ {
    move |e| EmberTroveError::Internal(format!("{what}: {e}"))
}

/// Keeps the newest [`KEPT`] rows of `$1`.
const PRUNE: &str = "DELETE FROM recent_nodes WHERE subject_id = $1 AND node_id NOT IN \
     (SELECT node_id FROM recent_nodes WHERE subject_id = $1 \
      ORDER BY viewed_at DESC LIMIT $2)";

impl PgRecentRepo {
    async fn read(
        &self,
        subject: &str,
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError> {
        let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "SELECT r.node_id, n.title, n.node_type::text AS node_type, r.viewed_at \
             FROM recent_nodes r JOIN nodes n ON n.id = r.node_id \
             WHERE r.subject_id = $1 AND {} \
             ORDER BY r.viewed_at DESC LIMIT $3",
            visible_to("n", 2)
        )))
        .bind(subject)
        .bind(scope)
        .bind(SHOWN as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(db("read the recent list"))?;
        Ok(rows
            .into_iter()
            .map(|r| RecentNode {
                node_id: NodeId(r.node_id),
                title: r.title,
                node_type: r.node_type,
                viewed_at: r.viewed_at,
            })
            .collect())
    }

    async fn prune(&self, subject: &str) -> Result<(), EmberTroveError> {
        sqlx::query(PRUNE)
            .bind(subject)
            .bind(KEPT as i64)
            .execute(&self.pool)
            .await
            .map_err(db("prune the recent list"))?;
        Ok(())
    }
}

#[async_trait]
impl RecentRepo for PgRecentRepo {
    async fn list(
        &self,
        subject: &str,
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError> {
        self.read(subject, scope).await
    }

    async fn record(
        &self,
        subject: &str,
        node: NodeId,
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError> {
        let wrote = sqlx::query(
            "INSERT INTO recent_nodes (subject_id, node_id, viewed_at) \
             VALUES ($1, $2, clock_timestamp()) \
             ON CONFLICT (subject_id, node_id) DO UPDATE SET viewed_at = EXCLUDED.viewed_at",
        )
        .bind(subject)
        .bind(node.0)
        .execute(&self.pool)
        .await;
        match wrote {
            Ok(_) => {}
            // The node was deleted after the rights check.
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23503") => {
                return Err(EmberTroveError::NotFound("node not found".to_string()));
            }
            Err(e) => return Err(db("record a recent node")(e)),
        }
        self.prune(subject).await?;
        self.read(subject, scope).await
    }

    async fn seed(
        &self,
        subject: &str,
        nodes: &[NodeId],
        scope: Option<&str>,
    ) -> Result<Vec<RecentNode>, EmberTroveError> {
        let ids: Vec<Uuid> = nodes.iter().map(|n| n.0).collect();
        sqlx::query(AssertSqlSafe(format!(
            "WITH base AS ( \
                 SELECT COALESCE(min(viewed_at), clock_timestamp()) AS t \
                 FROM recent_nodes WHERE subject_id = $1) \
             INSERT INTO recent_nodes (subject_id, node_id, viewed_at) \
             SELECT $1, n.id, base.t - x.ord * interval '1 second' \
             FROM unnest($2::uuid[]) WITH ORDINALITY AS x(id, ord) \
             JOIN nodes n ON n.id = x.id \
             CROSS JOIN base \
             WHERE {} \
             ON CONFLICT (subject_id, node_id) DO NOTHING",
            visible_to("n", 3)
        )))
        .bind(subject)
        .bind(&ids)
        .bind(scope)
        .execute(&self.pool)
        .await
        .map_err(db("seed the recent list"))?;
        self.prune(subject).await?;
        self.read(subject, scope).await
    }
}
