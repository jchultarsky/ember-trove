use async_trait::async_trait;
use common::when::{Date, Timestamp};
use common::{
    EmberTroveError,
    id::{NodeId, TaskId},
    project_state::ProjectState,
    task::{
        CreateTaskRequest, ListedTask, MyDayTask, Task, TaskCounts, TaskPriority, TaskStatus,
        TaskSummary, UpdateTaskRequest,
    },
};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

// ── Trait ─────────────────────────────────────────────────────────────────────

#[async_trait]
pub trait TaskRepo: Send + Sync {
    /// Create a task on `node_id`, its Project (S5c: a task always has
    /// one; the route has checked that the node is a Project). The
    /// request's own `node_id` is not read here.
    async fn create(
        &self,
        node_id: NodeId,
        owner_id: &str,
        req: CreateTaskRequest,
    ) -> Result<Task, EmberTroveError>;

    /// A node's live tasks, each with how many tasks it still waits for
    /// as `viewer` sees them (`None`: an admin, who reads every node).
    /// The caller has checked that `viewer` may view the node.
    async fn list_for_node(
        &self,
        node_id: NodeId,
        viewer: Option<&str>,
    ) -> Result<Vec<ListedTask>, EmberTroveError>;

    async fn get(&self, id: TaskId) -> Result<Task, EmberTroveError>;

    /// Change a task, as saved by `saver` (#426: a title it changes makes
    /// mention rows for the people it **adds** who are `saver`'s own).
    async fn update(
        &self,
        id: TaskId,
        saver: &str,
        req: UpdateTaskRequest,
    ) -> Result<Task, EmberTroveError>;

    /// Soft-delete: stamps `deleted_at`; the row becomes invisible to every
    /// other query but can be brought back with [`TaskRepo::restore`].
    async fn delete(&self, id: TaskId) -> Result<(), EmberTroveError>;

    /// Fetch a tombstoned task (`deleted_at IS NOT NULL`) — used by the
    /// restore endpoint's authorization check. [`TaskRepo::get`] deliberately
    /// excludes tombstones.
    async fn get_deleted(&self, id: TaskId) -> Result<Task, EmberTroveError>;

    /// Un-delete a tombstoned task (clears `deleted_at`).
    async fn restore(&self, id: TaskId) -> Result<Task, EmberTroveError>;

    /// Hard-delete tombstones older than `cutoff`. Returns rows purged.
    async fn purge_deleted_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError>;

    /// Tasks the caller has marked for focus on `date` (My Day), with node titles.
    ///
    /// `viewer` scopes the join to the task's node: a task on a node that
    /// subject can no longer see (a revoked share) is left out
    /// ([`ON_A_NODE_THEY_SEE`]), so no row shows a node's title to someone
    /// who lost access. `None` = admin (sees every node); routes pass
    /// `subject_scope`.
    async fn list_my_day(
        &self,
        owner_id: &str,
        viewer: Option<&str>,
        date: Date,
    ) -> Result<Vec<MyDayTask>, EmberTroveError>;

    /// The calendar's tasks: those due in [from, to] inclusive on a node
    /// `reader` owns or was given, whoever wrote them (the events' rule,
    /// #383's follow-up), ordered by due date then priority. `reader` is
    /// bound as is, with no admin branch; `viewer` scopes `node_title` as
    /// in [`TaskRepo::list_my_day`].
    async fn list_by_due_range(
        &self,
        reader: &str,
        viewer: Option<&str>,
        from: Date,
        to: Date,
    ) -> Result<Vec<MyDayTask>, EmberTroveError>;

    /// Aggregated task counts per project node for the dashboard.
    async fn counts_for_nodes(
        &self,
        node_ids: &[NodeId],
    ) -> Result<Vec<(NodeId, TaskCounts)>, EmberTroveError>;

    /// The tasks still to do on the given nodes, open ones before waiting
    /// ones, capped at `limit` per node.
    /// Returns `(node_id, tasks, has_more)` tuples.
    async fn list_open_for_nodes(
        &self,
        node_ids: &[NodeId],
        limit_per_node: i64,
    ) -> Result<Vec<(NodeId, Vec<TaskSummary>, bool)>, EmberTroveError>;

    /// Most recent `updated_at` across tasks for each given node.
    /// Only returns entries for nodes that have at least one task; absent
    /// nodes should fall back to the node's own `updated_at` at the caller.
    async fn max_task_updated_for_nodes(
        &self,
        node_ids: &[NodeId],
    ) -> Result<Vec<(NodeId, Timestamp)>, EmberTroveError>;

    /// All tasks owned by `owner_id` — used for backup.
    async fn list_all_for_owner(&self, owner_id: &str) -> Result<Vec<Task>, EmberTroveError>;

    /// All open tasks (status NOT IN done/cancelled) owned by `owner_id`,
    /// joined with their parent node title.  Used by the My Day Kanban
    /// backlog zone where the user sees every open task to plan against.
    /// Sorted: due_date ASC NULLS LAST, then priority desc, then created_at ASC.
    /// `viewer` scopes `node_title` as in [`TaskRepo::list_my_day`].
    async fn list_open_for_owner(
        &self,
        owner_id: &str,
        viewer: Option<&str>,
    ) -> Result<Vec<MyDayTask>, EmberTroveError>;

    /// How many of `owner_id`'s tasks were completed at or after `from` and
    /// before `to`, whether or not they were ever on My Day. Only what the
    /// feeds would list: not in the trash, and on a node `viewer` sees
    /// ([`ON_A_NODE_THEY_SEE`]). A reopened task has no completion date, so
    /// it is not counted.
    async fn count_done_between(
        &self,
        owner_id: &str,
        viewer: Option<&str>,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<u32, EmberTroveError>;

    /// All tasks across all owners — used for full backup.
    async fn list_all(&self) -> Result<Vec<Task>, EmberTroveError>;

    /// Bulk update sort_order for drag-to-reorder.
    /// Sets `sort_order` on the tasks `subject` may edit, by the rule of
    /// `PATCH /tasks/:id`: those on a node they edit (#281, 2.5; it was
    /// owner-only, so an editor's drag on a shared node's task was
    /// silently dropped). Owning a task is not enough. `None` is an
    /// admin. Any other id is skipped without an error, as before.
    async fn reorder(
        &self,
        updates: &[(TaskId, i32)],
        subject: Option<&str>,
    ) -> Result<(), EmberTroveError>;
}

// ── PgTaskRepo ────────────────────────────────────────────────────────────────

pub struct PgTaskRepo {
    pool: PgPool,
}

impl PgTaskRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: Uuid,
    node_id: Uuid,
    owner_id: String,
    title: String,
    status: String,
    priority: String,
    focus_date: Option<Date>,
    due_date: Option<Date>,
    sort_order: i32,
    created_at: Timestamp,
    updated_at: Timestamp,
    completed_at: Option<Timestamp>,
    decision_since: Option<Date>,
}

fn parse_status(s: &str) -> Result<TaskStatus, EmberTroveError> {
    super::parse_wire(s, "task_status", TaskStatus::parse)
}

fn parse_priority(s: &str) -> Result<TaskPriority, EmberTroveError> {
    super::parse_wire(s, "task_priority", TaskPriority::parse)
}

impl TaskRow {
    fn into_task(self) -> Result<Task, EmberTroveError> {
        Ok(Task {
            id: TaskId(self.id),
            node_id: NodeId(self.node_id),
            owner_id: self.owner_id,
            title: self.title,
            status: parse_status(&self.status)?,
            priority: parse_priority(&self.priority)?,
            focus_date: self.focus_date,
            due_date: self.due_date,
            sort_order: self.sort_order,
            created_at: self.created_at,
            updated_at: self.updated_at,
            completed_at: self.completed_at,
            decision_since: self.decision_since,
        })
    }
}

/// For the owner's task feeds, which `LEFT JOIN nodes n` on the node being
/// visible to the reader: keep a task whose node they see. (Every task has
/// a node since S5c; until then one with none was kept too.)
///
/// SECURITY (owner decision, 2026-11-10): a task on a node its owner can no
/// longer see (a revoked share) is not in their feeds. #230 hid only the
/// node's title and kept the task.
const ON_A_NODE_THEY_SEE: &str = "n.id IS NOT NULL";

/// A task's priority as an `ORDER BY` rank: high, medium, low. One
/// definition for every task list (#281, 3.5; it was written out five
/// times). `T_` is the same for queries that alias `node_tasks` as `t`.
const PRIORITY_RANK: &str =
    "CASE priority::text WHEN 'high' THEN 0 WHEN 'medium' THEN 1 WHEN 'low' THEN 2 END";
const T_PRIORITY_RANK: &str =
    "CASE t.priority::text WHEN 'high' THEN 0 WHEN 'medium' THEN 1 WHEN 'low' THEN 2 END";

/// The columns a [`MyDayRow`] reads: the task (`t`) and what its feeds
/// show of its node (`n`, joined under the reader's visibility, so both
/// are NULL for a node they can't see; such a task is not listed at all,
/// [`ON_A_NODE_THEY_SEE`]). One list for the three feeds: `FromRow` finds
/// a missing column only when that feed runs.
///
/// `viewer` is the placeholder the feed binds its reader at: the count of
/// what still holds the task back (S5d) is cut to what that reader can
/// see, by its own test (`task_dependency::blocked_by_count`), since a
/// prerequisite sits on its own node.
fn feed_cols(viewer: u8) -> String {
    format!(
        "t.id, t.node_id, t.owner_id, t.title, \
         t.status::text AS status, t.priority::text AS priority, \
         t.focus_date, t.due_date, t.sort_order, \
         t.created_at, t.updated_at, t.completed_at, t.decision_since, \
         n.title AS node_title, n.project_state AS project_state, \
         {blocked_by} AS blocked_by",
        blocked_by = super::task_dependency::blocked_by_count("t.id", viewer),
    )
}

/// SQL for `Task::asks_for_attention` in a feed query (`t` the task, `n`
/// its visible node): the task can be acted on and its project, if it is
/// on one, asks for attention. Built from the two rules themselves
/// (`TaskStatus::is_actionable`, `ProjectState::asks_for_attention`), so
/// the SQL can't name a different set; a Postgres test compares the list
/// it gives with the Rust rule for every combination. The words are the
/// enums' own wire strings, never text from a request.
fn asks_for_attention() -> String {
    let quoted = |words: Vec<&'static str>| {
        words
            .iter()
            .map(|w| format!("'{w}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let actionable = quoted(
        TaskStatus::ALL
            .iter()
            .filter(|s| s.is_actionable())
            .map(TaskStatus::as_str)
            .collect(),
    );
    let asking = quoted(
        ProjectState::ALL
            .iter()
            .filter(|s| s.asks_for_attention())
            .map(ProjectState::as_str)
            .collect(),
    );
    // No state: a task on a node that is not a Project (older data).
    format!(
        "(t.status::text IN ({actionable}) \
          AND (n.project_state IS NULL OR n.project_state IN ({asking})))"
    )
}

const SELECT_COLS: &str = r#"
    id, node_id, owner_id, title,
    status::text    AS status,
    priority::text  AS priority,
    focus_date, due_date, sort_order, created_at, updated_at, completed_at,
    decision_since
"#;

/// The completion date a status write leaves behind (ONTOLOGY §9.3; S5a,
/// #314), as the right-hand side of `completed_at = …` in an `UPDATE` whose
/// new status, or NULL for "no change", is bound at `$3`:
/// - no status in the request: untouched;
/// - any state but done: cleared (a reopened or cancelled task has none);
/// - done when it already was: untouched, so a task completed before the
///   column existed keeps its empty date (never made up);
/// - becoming done: now.
///
/// It lives in the statement that sets the status, so the two can't part.
/// The database has only the other half as a CHECK (migration 050 says why).
const COMPLETED_AT_AFTER: &str = "CASE \
    WHEN $3::task_status IS NULL THEN completed_at \
    WHEN $3::task_status <> 'done' THEN NULL \
    WHEN status = 'done' THEN completed_at \
    ELSE now() END";

/// The decision flag a task write leaves behind (#467), as the right-hand
/// side of `decision_since = …` in the `UPDATE` of [`TaskRepo::update`],
/// with the new status (or NULL) at `$3`, the requested flag (or NULL) at
/// `$10`, and the setter's own today (or NULL) at `$11`:
/// - the task is not Open after the write: cleared (Waiting, Done and
///   Cancelled each end it; migration 081's CHECK);
/// - no flag in the request: untouched;
/// - `false`: cleared;
/// - `true`: the stored day kept, or today stamped.
///
/// In the statement that sets the status, so the two can't part. A
/// request that sets the flag on a task that is not Open is refused by
/// the route first (`UpdateTaskRequest::decision_refused_on`); this is
/// what keeps a write that raced it from failing on the CHECK.
const DECISION_AFTER: &str = "CASE \
    WHEN COALESCE($3::task_status, status) <> 'open' THEN NULL \
    WHEN $10::boolean IS NULL THEN decision_since \
    WHEN NOT $10::boolean THEN NULL \
    ELSE COALESCE(decision_since, $11::date, CURRENT_DATE) END";

#[derive(sqlx::FromRow)]
struct MyDayRow {
    id: Uuid,
    node_id: Uuid,
    owner_id: String,
    title: String,
    status: String,
    priority: String,
    focus_date: Option<Date>,
    due_date: Option<Date>,
    sort_order: i32,
    created_at: Timestamp,
    updated_at: Timestamp,
    completed_at: Option<Timestamp>,
    decision_since: Option<Date>,
    node_title: Option<String>,
    project_state: Option<String>,
    blocked_by: i32,
}

fn my_day_row_to_task(r: MyDayRow) -> Result<MyDayTask, EmberTroveError> {
    let task = TaskRow {
        id: r.id,
        node_id: r.node_id,
        owner_id: r.owner_id,
        title: r.title,
        status: r.status,
        priority: r.priority,
        focus_date: r.focus_date,
        due_date: r.due_date,
        sort_order: r.sort_order,
        created_at: r.created_at,
        updated_at: r.updated_at,
        completed_at: r.completed_at,
        decision_since: r.decision_since,
    }
    .into_task()?;
    let project_state = r
        .project_state
        .as_deref()
        .map(|s| super::parse_wire(s, "project_state", ProjectState::parse))
        .transpose()?;
    Ok(MyDayTask {
        task,
        node_title: r.node_title,
        project_state,
        blocked_by: super::task_dependency::as_count(r.blocked_by),
        mentions: vec![],
        waiting: None,
    })
}

/// A [`TaskRow`] with its reader's blocked count, for a node's list.
#[derive(sqlx::FromRow)]
struct ListedRow {
    #[sqlx(flatten)]
    task: TaskRow,
    blocked_by: i32,
}

/// The task states that are still to do (open, waiting): what a cascade
/// cancels, and what "open under a closed project" means. From the enum,
/// so the SQL can't name a different set.
pub(crate) fn still_to_do() -> Vec<&'static str> {
    TaskStatus::ALL
        .iter()
        .filter(|s| !s.is_terminal())
        .map(TaskStatus::as_str)
        .collect()
}

/// Cancel the tasks `ids` that are still to do, in one statement on the
/// caller's transaction: the cascade's write (ONTOLOGY §4.1; S6b). The
/// caller has decided which tasks (the plan, under its locks) and that
/// the actor may: this checks no rights.
///
/// The status goes through [`COMPLETED_AT_AFTER`] like every status
/// write, so a cancelled task never has a completion date, and loses its
/// decision flag (#467: only an Open task carries one). The tasks
/// trigger moves `updated_at`: it is a change.
/// Returns how many it cancelled.
pub(crate) async fn cancel_open_on(
    conn: &mut sqlx::PgConnection,
    ids: &[Uuid],
) -> Result<u64, EmberTroveError> {
    if ids.is_empty() {
        return Ok(0);
    }
    let done = sqlx::query(AssertSqlSafe(format!(
        "UPDATE node_tasks \
         SET status = $3::task_status, completed_at = {COMPLETED_AT_AFTER}, \
             decision_since = NULL \
         WHERE id = ANY($1::uuid[]) AND deleted_at IS NULL AND status::text = ANY($2::text[])"
    )))
    .bind(ids)
    .bind(still_to_do())
    .bind(TaskStatus::Cancelled.as_str())
    .execute(conn)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("cancel tasks failed: {e}")))?;
    Ok(done.rows_affected())
}

/// Insert a task (`TaskRepo::create`), on a connection, so capture
/// conversion (#234) can do it inside its transaction.
///
/// The title's mentions are recorded here, by the same connection (#426):
/// every mention in a new title is one this save adds, made by `owner_id`,
/// who is the saver. Call it inside a transaction.
pub(crate) async fn insert_task(
    conn: &mut sqlx::PgConnection,
    node_id: NodeId,
    owner_id: &str,
    req: &CreateTaskRequest,
) -> Result<Task, EmberTroveError> {
    let status = req.status.as_ref().map_or("open", |s| s.as_str());
    let priority = req.priority.as_ref().map_or("medium", |p| p.as_str());

    let row = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
        r#"
        INSERT INTO node_tasks
            (node_id, owner_id, title, status, priority, focus_date, due_date, completed_at)
        VALUES ($1, $2, $3, $4::task_status, $5::task_priority, $6, $7,
                -- A task created done is completed now (S5a).
                CASE WHEN $4::task_status = 'done' THEN now() END)
        RETURNING {SELECT_COLS}
        "#
    )))
    .bind(node_id.0)
    .bind(owner_id)
    .bind(&req.title)
    .bind(status)
    .bind(priority)
    .bind(req.focus_date)
    .bind(req.due_date)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("create task failed: {e}")))?;

    let task = row.into_task()?;
    let mentioned = common::mention::mentioned_ids(&task.title);
    super::mention::sync_task_on(conn, task.id, &mentioned, &mentioned, owner_id).await?;
    Ok(task)
}

/// Every live task, all owners. A free function so the backup can run it on its one
/// snapshot transaction (`backup::read_snapshot`).
pub(crate) async fn list_all_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
) -> Result<Vec<Task>, EmberTroveError> {
    let rows = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
        r#"
        SELECT {SELECT_COLS}
        FROM node_tasks
        WHERE deleted_at IS NULL
        ORDER BY created_at ASC
        "#
    )))
    .fetch_all(ex)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("list_all tasks failed: {e}")))?;

    rows.into_iter().map(TaskRow::into_task).collect()
}

#[async_trait]
impl TaskRepo for PgTaskRepo {
    async fn create(
        &self,
        node_id: NodeId,
        owner_id: &str,
        req: CreateTaskRequest,
    ) -> Result<Task, EmberTroveError> {
        let failed = |e: sqlx::Error| EmberTroveError::Internal(format!("create task failed: {e}"));
        let mut tx = self.pool.begin().await.map_err(failed)?;
        let task = insert_task(&mut tx, node_id, owner_id, &req).await?;
        tx.commit().await.map_err(failed)?;
        Ok(task)
    }

    async fn list_for_node(
        &self,
        node_id: NodeId,
        viewer: Option<&str>,
    ) -> Result<Vec<ListedTask>, EmberTroveError> {
        let rows = sqlx::query_as::<_, ListedRow>(AssertSqlSafe(format!(
            r#"
            SELECT {SELECT_COLS},
                   {blocked_by} AS blocked_by
            FROM node_tasks
            WHERE node_id = $1
              AND deleted_at IS NULL
            ORDER BY sort_order ASC, created_at ASC
            "#,
            blocked_by = super::task_dependency::blocked_by_count("node_tasks.id", 2),
        )))
        .bind(node_id.0)
        .bind(viewer)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list tasks failed: {e}")))?;

        rows.into_iter()
            .map(|r| {
                Ok(ListedTask {
                    blocked_by: super::task_dependency::as_count(r.blocked_by),
                    mentions: vec![],
                    task: r.task.into_task()?,
                    waiting: None,
                })
            })
            .collect()
    }

    async fn get(&self, id: TaskId) -> Result<Task, EmberTroveError> {
        let row = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM node_tasks WHERE id = $1 AND deleted_at IS NULL"#
        )))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("get task failed: {e}")))?
        .ok_or_else(|| EmberTroveError::NotFound(format!("task {id} not found")))?;

        row.into_task()
    }

    async fn update(
        &self,
        id: TaskId,
        saver: &str,
        req: UpdateTaskRequest,
    ) -> Result<Task, EmberTroveError> {
        let failed = |e: sqlx::Error| EmberTroveError::Internal(format!("update task failed: {e}"));
        let mut tx = self.pool.begin().await.map_err(failed)?;
        // The title as it was, read under the row's lock, when this save
        // carries one (#426): what the save adds is told from it. A save
        // without a title leaves the rows alone, as one without a body
        // does for a node.
        // And its status as it was (#455): a task that becomes Waiting is
        // stamped with a day, and one that leaves Waiting loses its row.
        // The row is locked here, before the UPDATE would lock it anyway.
        let held: Option<(String, String)> = sqlx::query_as(
            "SELECT title, status::text FROM node_tasks \
             WHERE id = $1 AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?;
        let was_waiting = held
            .as_ref()
            .is_some_and(|(_, s)| s == TaskStatus::Waiting.as_str());
        let before = req.title.as_ref().and(held.map(|(title, _)| title));
        let status_s = req.status.as_ref().map(|s| s.as_str().to_string());
        let priority_s = req.priority.as_ref().map(|p| p.as_str().to_string());
        // A move, or nothing. A request to take the task off its node
        // (`Some(None)`) is refused by `UpdateTaskRequest::validate`
        // before it gets here; were one to arrive all the same, it would
        // leave the node as it is, not ask the database for a NULL it
        // refuses (S5c, migration 054).
        let move_to = req.node_id.flatten().map(|n| n.0);

        let row = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
            r#"
            UPDATE node_tasks SET
                title      = COALESCE($2, title),
                status     = COALESCE($3::task_status,   status),
                completed_at = {COMPLETED_AT_AFTER},
                decision_since = {DECISION_AFTER},
                priority   = COALESCE($4::task_priority, priority),
                focus_date = CASE WHEN $5  THEN $6  ELSE focus_date END,
                due_date   = CASE WHEN $7  THEN $8  ELSE due_date   END,
                node_id    = COALESCE($9, node_id)
            WHERE id = $1 AND deleted_at IS NULL
            RETURNING {SELECT_COLS}
            "#
        )))
        .bind(id.0)
        .bind(&req.title)
        .bind(status_s)
        .bind(priority_s)
        .bind(req.focus_date.is_some())
        .bind(req.focus_date.and_then(|d| d))
        .bind(req.due_date.is_some())
        .bind(req.due_date.and_then(|d| d))
        .bind(move_to)
        .bind(req.decision)
        .bind(req.today)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?
        .ok_or_else(|| EmberTroveError::NotFound(format!("task {id} not found")))?;

        let task = row.into_task()?;
        super::task_waiting::follow_status_on(
            &mut tx,
            task.id,
            was_waiting,
            task.status == TaskStatus::Waiting,
            req.today,
        )
        .await?;
        if let Some(before) = before {
            let mentioned = common::mention::mentioned_ids(&task.title);
            let added = common::mention::added_mentions(&before, &task.title);
            super::mention::sync_task_on(&mut tx, task.id, &mentioned, &added, saver).await?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(task)
    }

    async fn delete(&self, id: TaskId) -> Result<(), EmberTroveError> {
        // Soft delete: tombstone the row so the undo toast can restore it.
        let result = sqlx::query(
            "UPDATE node_tasks SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id.0)
        .execute(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("delete task failed: {e}")))?;

        if result.rows_affected() == 0 {
            return Err(EmberTroveError::NotFound(format!("task {id} not found")));
        }
        Ok(())
    }

    async fn get_deleted(&self, id: TaskId) -> Result<Task, EmberTroveError> {
        let row = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM node_tasks WHERE id = $1 AND deleted_at IS NOT NULL"#
        )))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("get deleted task failed: {e}")))?
        .ok_or_else(|| EmberTroveError::NotFound(format!("deleted task {id} not found")))?;

        row.into_task()
    }

    async fn restore(&self, id: TaskId) -> Result<Task, EmberTroveError> {
        let row = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
            r#"
            UPDATE node_tasks SET deleted_at = NULL
            WHERE id = $1 AND deleted_at IS NOT NULL
            RETURNING {SELECT_COLS}
            "#
        )))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("restore task failed: {e}")))?
        .ok_or_else(|| EmberTroveError::NotFound(format!("deleted task {id} not found")))?;

        row.into_task()
    }

    async fn purge_deleted_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError> {
        let result =
            sqlx::query("DELETE FROM node_tasks WHERE deleted_at IS NOT NULL AND deleted_at < $1")
                .bind(cutoff)
                .execute(&self.pool)
                .await
                .map_err(|e| EmberTroveError::Internal(format!("purge tasks failed: {e}")))?;
        Ok(result.rows_affected())
    }

    async fn list_my_day(
        &self,
        owner_id: &str,
        viewer: Option<&str>,
        date: Date,
    ) -> Result<Vec<MyDayTask>, EmberTroveError> {
        let rows = sqlx::query_as::<_, MyDayRow>(AssertSqlSafe(format!(
            r#"
            SELECT
                {feed_cols}
            FROM node_tasks t
            LEFT JOIN nodes n ON n.id = t.node_id AND {visible}
            WHERE t.owner_id = $1
              AND t.deleted_at IS NULL
              AND {on_a_node_they_see}
              AND t.focus_date IS NOT NULL
              AND t.focus_date <= $2
              -- `Task::in_my_day`: focused that day, or carried over from
              -- an earlier one while it still asks for attention. A
              -- waiting task doesn't carry over (S5a), nor one whose
              -- project is parked or closed (S6a).
              AND (
                  t.focus_date = $2
                  OR {asks_for_attention}
              )
            ORDER BY
                t.sort_order ASC,
                {T_PRIORITY_RANK},
                t.node_id,
                t.created_at
            "#,
            feed_cols = feed_cols(3),
            visible = super::visible_to("n", 3),
            on_a_node_they_see = ON_A_NODE_THEY_SEE,
            asks_for_attention = asks_for_attention(),
        )))
        .bind(owner_id)
        .bind(date)
        .bind(viewer)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list my day failed: {e}")))?;

        rows.into_iter().map(my_day_row_to_task).collect()
    }

    async fn list_by_due_range(
        &self,
        reader: &str,
        viewer: Option<&str>,
        from: Date,
        to: Date,
    ) -> Result<Vec<MyDayTask>, EmberTroveError> {
        let rows = sqlx::query_as::<_, MyDayRow>(AssertSqlSafe(format!(
            r#"
            SELECT
                {feed_cols}
            FROM node_tasks t
            LEFT JOIN nodes n ON n.id = t.node_id AND {visible}
            WHERE {follows_its_node}
              AND t.deleted_at IS NULL
              AND {on_a_node_they_see}
              AND t.due_date >= $2
              AND t.due_date <= $3
            ORDER BY t.due_date,
                {T_PRIORITY_RANK},
                t.created_at
            "#,
            feed_cols = feed_cols(4),
            visible = super::visible_to("n", 4),
            on_a_node_they_see = ON_A_NODE_THEY_SEE,
            // The events' rule (#383's follow-up): every task due on a
            // node the reader owns or was given, whoever wrote it.
            // SECURITY: the reader is bound, never the viewer scope, so an
            // admin's calendar holds their own nodes only.
            follows_its_node = super::owned_or_granted("n", "$1::text"),
        )))
        .bind(reader)
        .bind(from)
        .bind(to)
        .bind(viewer)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list by due range failed: {e}")))?;

        rows.into_iter().map(my_day_row_to_task).collect()
    }

    async fn list_open_for_owner(
        &self,
        owner_id: &str,
        viewer: Option<&str>,
    ) -> Result<Vec<MyDayTask>, EmberTroveError> {
        // NULLS LAST on due_date so dated tasks float to the top of the
        // backlog; undated open tasks settle at the bottom.  Priority desc
        // (high → low) breaks ties.  created_at ASC keeps order stable
        // across re-fetches for items with no due date.
        let rows = sqlx::query_as::<_, MyDayRow>(AssertSqlSafe(format!(
            r#"
            SELECT
                {feed_cols}
            FROM node_tasks t
            LEFT JOIN nodes n ON n.id = t.node_id AND {visible}
            WHERE t.owner_id = $1
              AND t.deleted_at IS NULL
              AND {on_a_node_they_see}
              AND t.status::text NOT IN ('done', 'cancelled')
            ORDER BY
                t.due_date ASC NULLS LAST,
                {T_PRIORITY_RANK},
                t.created_at ASC
            "#,
            feed_cols = feed_cols(2),
            visible = super::visible_to("n", 2),
            on_a_node_they_see = ON_A_NODE_THEY_SEE,
        )))
        .bind(owner_id)
        .bind(viewer)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list open for owner failed: {e}")))?;

        rows.into_iter().map(my_day_row_to_task).collect()
    }

    async fn count_done_between(
        &self,
        owner_id: &str,
        viewer: Option<&str>,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<u32, EmberTroveError> {
        let count: i64 = sqlx::query_scalar(AssertSqlSafe(format!(
            r#"
            SELECT COUNT(*)
            FROM node_tasks t
            LEFT JOIN nodes n ON n.id = t.node_id AND {visible}
            WHERE t.owner_id = $1
              AND t.deleted_at IS NULL
              AND {on_a_node_they_see}
              AND t.completed_at >= $2
              AND t.completed_at < $3
            "#,
            visible = super::visible_to("n", 4),
            on_a_node_they_see = ON_A_NODE_THEY_SEE,
        )))
        .bind(owner_id)
        .bind(from)
        .bind(to)
        .bind(viewer)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("count done tasks failed: {e}")))?;

        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    async fn counts_for_nodes(
        &self,
        node_ids: &[NodeId],
    ) -> Result<Vec<(NodeId, TaskCounts)>, EmberTroveError> {
        if node_ids.is_empty() {
            return Ok(vec![]);
        }

        let ids: Vec<Uuid> = node_ids.iter().map(|n| n.0).collect();

        #[derive(sqlx::FromRow)]
        struct CountRow {
            node_id: Uuid,
            open: i64,
            waiting: i64,
            done: i64,
            cancelled: i64,
        }

        let rows = sqlx::query_as::<_, CountRow>(
            r#"
            SELECT
                node_id,
                COUNT(*) FILTER (WHERE status = 'open')        AS open,
                COUNT(*) FILTER (WHERE status = 'waiting')     AS waiting,
                COUNT(*) FILTER (WHERE status = 'done')        AS done,
                COUNT(*) FILTER (WHERE status = 'cancelled')   AS cancelled
            FROM node_tasks
            WHERE node_id = ANY($1)
              AND deleted_at IS NULL
            GROUP BY node_id
            "#,
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("task counts failed: {e}")))?;

        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    NodeId(r.node_id),
                    TaskCounts {
                        open: r.open as u32,
                        waiting: r.waiting as u32,
                        done: r.done as u32,
                        cancelled: r.cancelled as u32,
                    },
                )
            })
            .collect())
    }

    async fn list_open_for_nodes(
        &self,
        node_ids: &[NodeId],
        limit_per_node: i64,
    ) -> Result<Vec<(NodeId, Vec<TaskSummary>, bool)>, EmberTroveError> {
        if node_ids.is_empty() {
            return Ok(vec![]);
        }

        let ids: Vec<Uuid> = node_ids.iter().map(|n| n.0).collect();

        #[derive(sqlx::FromRow)]
        struct SummaryRow {
            node_id: Uuid,
            id: Uuid,
            title: String,
            status: String,
            priority: String,
            due_date: Option<Date>,
            // Window-function rank: filtered in the SQL `WHERE rn <= $n`, so sqlx
            // must map the column, but Rust never reads it after deserialization.
            #[allow(dead_code)]
            rn: i64,
        }

        // Use a window function to rank tasks per node and fetch limit+1 to detect "has more".
        let rows = sqlx::query_as::<_, SummaryRow>(AssertSqlSafe(format!(
            r#"
            SELECT node_id, id, title, status::text AS status, priority::text AS priority,
                   due_date, rn
            FROM (
                SELECT node_id, id, title, status, priority, due_date,
                       ROW_NUMBER() OVER (
                           PARTITION BY node_id
                           ORDER BY
                               -- What can be acted on leads; what waits
                               -- on someone else follows (S5a).
                               (status = 'waiting'),
                               {PRIORITY_RANK},
                               due_date NULLS LAST,
                               sort_order ASC,
                               created_at ASC
                       ) AS rn
                FROM node_tasks
                WHERE node_id = ANY($1)
                  AND deleted_at IS NULL
                  AND status::text IN ('open', 'waiting')
            ) ranked
            WHERE rn <= $2
            ORDER BY node_id, rn
            "#
        )))
        .bind(&ids)
        .bind(limit_per_node + 1) // fetch one extra to detect overflow
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list_open_for_nodes failed: {e}")))?;

        // Group by node_id.
        let mut map: std::collections::HashMap<Uuid, Vec<SummaryRow>> =
            std::collections::HashMap::new();
        for row in rows {
            map.entry(row.node_id).or_default().push(row);
        }

        let limit_usize = limit_per_node as usize;
        let mut result = Vec::with_capacity(map.len());
        for (&nid, rows) in &mut map {
            let has_more = rows.len() > limit_usize;
            rows.truncate(limit_usize);
            // Propagate unknown status/priority rather than silently falling
            // back to Open/Medium — a silent fallback lets a bad migration
            // render done/cancelled tasks as open on the dashboard.
            let summaries: Vec<TaskSummary> = rows
                .drain(..)
                .map(|r| {
                    Ok(TaskSummary {
                        id: TaskId(r.id),
                        title: r.title,
                        status: parse_status(&r.status)?,
                        priority: parse_priority(&r.priority)?,
                        due_date: r.due_date,
                        mentions: vec![],
                    })
                })
                .collect::<Result<Vec<_>, EmberTroveError>>()?;
            result.push((NodeId(nid), summaries, has_more));
        }

        Ok(result)
    }

    async fn max_task_updated_for_nodes(
        &self,
        node_ids: &[NodeId],
    ) -> Result<Vec<(NodeId, Timestamp)>, EmberTroveError> {
        if node_ids.is_empty() {
            return Ok(vec![]);
        }

        let ids: Vec<Uuid> = node_ids.iter().map(|n| n.0).collect();

        #[derive(sqlx::FromRow)]
        struct MaxRow {
            node_id: Uuid,
            max_updated: Timestamp,
        }

        let rows = sqlx::query_as::<_, MaxRow>(
            r#"
            SELECT node_id, MAX(updated_at) AS max_updated
            FROM node_tasks
            WHERE node_id = ANY($1)
              AND deleted_at IS NULL
            GROUP BY node_id
            "#,
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            EmberTroveError::Internal(format!("max_task_updated_for_nodes failed: {e}"))
        })?;

        Ok(rows
            .into_iter()
            .map(|r| (NodeId(r.node_id), r.max_updated))
            .collect())
    }

    async fn list_all_for_owner(&self, owner_id: &str) -> Result<Vec<Task>, EmberTroveError> {
        let rows = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(format!(
            r#"
            SELECT {SELECT_COLS}
            FROM node_tasks
            WHERE owner_id = $1
              AND deleted_at IS NULL
            ORDER BY created_at ASC
            "#
        )))
        .bind(owner_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list_all_for_owner tasks failed: {e}")))?;

        rows.into_iter().map(TaskRow::into_task).collect()
    }

    async fn list_all(&self) -> Result<Vec<Task>, EmberTroveError> {
        list_all_on(&self.pool).await
    }

    async fn reorder(
        &self,
        updates: &[(TaskId, i32)],
        subject: Option<&str>,
    ) -> Result<(), EmberTroveError> {
        if updates.is_empty() {
            return Ok(());
        }
        let ids: Vec<Uuid> = updates.iter().map(|(id, _)| id.0).collect();
        let orders: Vec<i32> = updates.iter().map(|(_, o)| *o).collect();
        let failed =
            |e: sqlx::Error| EmberTroveError::Internal(format!("reorder tasks failed: {e}"));

        // The rows first, in id order, as everything that takes many task
        // rows does (the cascade, the purge). The update below takes them
        // in the order the request lists them, and two writers taking the
        // same rows in different orders can deadlock.
        let mut tx = self.pool.begin().await.map_err(failed)?;
        sqlx::query("SELECT 1 FROM node_tasks WHERE id = ANY($1) ORDER BY id FOR UPDATE")
            .bind(&ids)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        sqlx::query(AssertSqlSafe(format!(
            r#"
            UPDATE node_tasks
            SET sort_order = u.sort_order
            FROM (
                SELECT
                    unnest($1::uuid[])  AS id,
                    unnest($2::int4[])  AS sort_order
            ) AS u
            WHERE node_tasks.id = u.id
              AND node_tasks.deleted_at IS NULL
              -- The routes' rule (`require_task_editor`): the editors of
              -- the task's node. Owning the task is not enough (a revoked
              -- share). An admin (NULL) passes here, by this caller's
              -- choice.
              AND (
                $3::text IS NULL
                OR {edits_its_node}
              )
            "#,
            edits_its_node = super::editable_by("node_tasks.node_id", 3),
        )))
        .bind(&ids)
        .bind(&orders)
        .bind(subject)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
        tx.commit().await.map_err(failed)?;

        Ok(())
    }
}
