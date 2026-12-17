//! "Keep undated" in the weekly review's sweep (#467;
//! `review_task_kept`, migration 082).
//!
//! SECURITY: a person keeps only their own tasks, on a node they can
//! still see (`owner_id = $1` and `visible_to`, the caller's sub as
//! `&str`: no admin bypass). The sweep lists only those (`/tasks/all`). A
//! foreign, hidden, trashed or missing id writes nothing, and the route
//! answers all four with the same 404. Rows are read only for their
//! person.

use async_trait::async_trait;
use common::{EmberTroveError, id::TaskId, review::KeptTask, when::Timestamp};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

#[async_trait]
pub trait ReviewKeptRepo: Send + Sync {
    /// The tasks `subject` kept, and when.
    async fn list(&self, subject: &str) -> Result<Vec<KeptTask>, EmberTroveError>;

    /// `subject` keeps `task` undated now. False, and nothing written,
    /// when it is not one of `subject`'s own live tasks on a node they
    /// see.
    async fn keep(&self, subject: &str, task: TaskId) -> Result<bool, EmberTroveError>;
}

pub struct PgReviewKeptRepo {
    pool: PgPool,
}

impl PgReviewKeptRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db(what: &str) -> impl Fn(sqlx::Error) -> EmberTroveError + '_ {
    move |e| EmberTroveError::Internal(format!("{what}: {e}"))
}

#[async_trait]
impl ReviewKeptRepo for PgReviewKeptRepo {
    async fn list(&self, subject: &str) -> Result<Vec<KeptTask>, EmberTroveError> {
        let rows: Vec<(Uuid, Timestamp)> =
            sqlx::query_as("SELECT task_id, kept_at FROM review_task_kept WHERE subject_id = $1")
                .bind(subject)
                .fetch_all(&self.pool)
                .await
                .map_err(db("kept tasks"))?;
        Ok(rows
            .into_iter()
            .map(|(id, kept_at)| KeptTask {
                task_id: TaskId(id),
                kept_at,
            })
            .collect())
    }

    async fn keep(&self, subject: &str, task: TaskId) -> Result<bool, EmberTroveError> {
        let done = sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO review_task_kept (subject_id, task_id) \
             SELECT $1, t.id FROM node_tasks t JOIN nodes n ON n.id = t.node_id \
             WHERE t.id = $2 AND t.owner_id = $1 AND t.deleted_at IS NULL AND {visible} \
             ON CONFLICT (subject_id, task_id) DO UPDATE SET kept_at = clock_timestamp()",
            visible = super::visible_to("n", 1),
        )))
        .bind(subject)
        .bind(task.0)
        .execute(&self.pool)
        .await
        .map_err(db("keep a task undated"))?;
        Ok(done.rows_affected() == 1)
    }
}
