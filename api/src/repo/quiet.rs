//! The review of quiet projects (#443): the dates `common::quiet` decides
//! on, and "Keep active" (`project_review_kept`, migration 077).
//!
//! SECURITY: the owner's own projects only (`nodes.owner_id = $1`, the
//! caller's sub as `&str`: no admin bypass, as for Focus). A project shared
//! with the caller is never listed and never kept: parking someone else's
//! project from a review would be a surprise. The dates read are of the
//! caller's own projects, whoever wrote the note or task.

use async_trait::async_trait;
use common::{
    EmberTroveError,
    id::NodeId,
    project_state::ProjectState,
    quiet::{Candidate, Touches},
    when::Timestamp,
};
use sqlx::PgPool;
use uuid::Uuid;

#[async_trait]
pub trait QuietRepo: Send + Sync {
    /// `owner`'s own active projects, not archived, with the dates that
    /// count as touching them and when `owner` last kept each active.
    async fn candidates(&self, owner: &str) -> Result<Vec<Candidate>, EmberTroveError>;

    /// `owner` keeps `node` active now. False, and nothing written, when it
    /// is not one of `owner`'s own projects (missing, someone else's, or
    /// not a Project).
    async fn keep(&self, owner: &str, node: NodeId) -> Result<bool, EmberTroveError>;
}

pub struct PgQuietRepo {
    pool: PgPool,
}

impl PgQuietRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    title: String,
    node: Timestamp,
    note: Option<Timestamp>,
    task: Option<Timestamp>,
    brief: Option<Timestamp>,
    event: Option<Timestamp>,
    kept_at: Option<Timestamp>,
}

fn db(what: &str) -> impl Fn(sqlx::Error) -> EmberTroveError + '_ {
    move |e| EmberTroveError::Internal(format!("{what}: {e}"))
}

/// The candidates' statement. `$1` the owner, `$2` the active state's
/// word (the enum's own, never text from a request).
const CANDIDATES: &str = "\
SELECT n.id, n.title, n.updated_at AS node,
  (SELECT max(COALESCE(x.edited_at, x.created_at)) FROM node_notes x
    WHERE x.node_id = n.id AND x.deleted_at IS NULL) AS note,
  (SELECT max(t.updated_at) FROM node_tasks t
    WHERE t.node_id = n.id AND t.deleted_at IS NULL) AS task,
  (SELECT b.updated_at FROM project_briefs b WHERE b.node_id = n.id) AS brief,
  (SELECT max(e.updated_at) FROM events e WHERE e.node_id = n.id) AS event,
  k.kept_at
FROM nodes n
LEFT JOIN project_review_kept k ON k.node_id = n.id AND k.subject_id = $1
WHERE n.owner_id = $1 AND n.node_type = 'project' AND n.status <> 'archived'
  AND n.project_state = $2";

#[async_trait]
impl QuietRepo for PgQuietRepo {
    async fn candidates(&self, owner: &str) -> Result<Vec<Candidate>, EmberTroveError> {
        let rows: Vec<Row> = sqlx::query_as(CANDIDATES)
            .bind(owner)
            .bind(ProjectState::Active.as_str())
            .fetch_all(&self.pool)
            .await
            .map_err(db("quiet candidates"))?;
        Ok(rows
            .into_iter()
            .map(|r| Candidate {
                node_id: NodeId(r.id),
                title: r.title,
                touches: Touches {
                    node: r.node,
                    note: r.note,
                    task: r.task,
                    brief: r.brief,
                    event: r.event,
                },
                kept_at: r.kept_at,
            })
            .collect())
    }

    async fn keep(&self, owner: &str, node: NodeId) -> Result<bool, EmberTroveError> {
        let done = sqlx::query(
            "INSERT INTO project_review_kept (subject_id, node_id) \
             SELECT $1, n.id FROM nodes n \
             WHERE n.id = $2 AND n.owner_id = $1 AND n.node_type = 'project' \
             ON CONFLICT (subject_id, node_id) DO UPDATE SET kept_at = clock_timestamp()",
        )
        .bind(owner)
        .bind(node.0)
        .execute(&self.pool)
        .await
        .map_err(db("keep a quiet project"))?;
        Ok(done.rows_affected() == 1)
    }
}
