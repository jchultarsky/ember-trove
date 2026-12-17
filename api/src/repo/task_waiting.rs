//! Who a Waiting task is waiting on, and since when (#455; migration
//! 078; rules in `common::task_waiting`).
//!
//! SECURITY (the mentions rules, S9):
//! - **Who may set a party**: the write binds the setter as the party's
//!   owner, and the party is found by id **and** that owner, in the same
//!   statement. A co-editor can't name the owner's contact by its id; the
//!   database's keys (`(id, owner_id)`) hold the same.
//! - **To whom it is named**: its owner, and another reader only while
//!   the party's owner can still open the task's node
//!   (`owned_or_granted("n", "w.owner_id")`, a column, never a bind).
//!   The reader is a `&str`: an admin is told as themself. Only the owner
//!   is told the id.
//! - A row is read only while its task is Waiting and live.

use std::collections::HashMap;

use async_trait::async_trait;
use common::EmberTroveError;
use common::id::{CompanyId, PersonId, TaskId};
use common::task_waiting::{PartyRef, Waiting, WaitingParty, WaitingRecord};
use common::when::Date;
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

#[async_trait]
pub trait TaskWaitingRepo: Send + Sync {
    /// The rows of `tasks` that are Waiting, as `reader` is told them.
    /// The caller has checked that the reader may read these tasks.
    async fn for_tasks(
        &self,
        tasks: &[TaskId],
        reader: &str,
    ) -> Result<HashMap<TaskId, Waiting>, EmberTroveError>;

    /// Set a Waiting task's day and party, the party one of `setter`'s
    /// own. A party that is not theirs, or missing, is `NotFound` and
    /// nothing is written. The caller has checked the task is Waiting and
    /// that the setter may edit it.
    async fn set(
        &self,
        task: TaskId,
        on: Option<PartyRef>,
        since: Date,
        setter: &str,
    ) -> Result<(), EmberTroveError>;
}

pub struct PgTaskWaitingRepo {
    pool: PgPool,
}

impl PgTaskWaitingRepo {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn failed(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| EmberTroveError::Internal(format!("{what} failed: {e}"))
}

/// The words of a party that isn't the caller's: the same as a missing
/// one, naming no id.
pub const PERSON_NOT_FOUND: &str = "person not found";
pub const COMPANY_NOT_FOUND: &str = "company not found";

/// After a task's status is written, in its transaction: a task that
/// became Waiting gets a row stamped `today` (the caller's; the server's
/// when an older tab sent none), replacing any old one; a task that is no
/// longer Waiting loses its row.
pub(crate) async fn follow_status_on(
    conn: &mut sqlx::PgConnection,
    task: TaskId,
    was_waiting: bool,
    is_waiting: bool,
    today: Option<Date>,
) -> Result<(), EmberTroveError> {
    if !is_waiting {
        sqlx::query("DELETE FROM task_waiting WHERE task_id = $1")
            .bind(task.0)
            .execute(conn)
            .await
            .map_err(failed("clear waiting"))?;
    } else if !was_waiting {
        sqlx::query(
            "INSERT INTO task_waiting (task_id, since) \
             VALUES ($1, COALESCE($2, CURRENT_DATE)) \
             ON CONFLICT (task_id) DO UPDATE SET since = EXCLUDED.since, \
                 owner_id = NULL, person_id = NULL, company_id = NULL",
        )
        .bind(task.0)
        .bind(today)
        .execute(conn)
        .await
        .map_err(failed("stamp waiting"))?;
    }
    Ok(())
}

/// A row as `list_all_on` reads it: task, since, owner, person, company.
type RecordRow = (Uuid, Date, Option<String>, Option<Uuid>, Option<Uuid>);

/// Every row, for the backup, inside its snapshot.
pub(crate) async fn list_all_on<'e, E>(executor: E) -> Result<Vec<WaitingRecord>, EmberTroveError>
where
    E: sqlx::PgExecutor<'e>,
{
    let rows: Vec<RecordRow> = sqlx::query_as(
        "SELECT task_id, since, owner_id, person_id, company_id FROM task_waiting ORDER BY task_id",
    )
    .fetch_all(executor)
    .await
    .map_err(failed("list waiting"))?;
    Ok(rows
        .into_iter()
        .map(|(task, since, owner, person, company)| WaitingRecord {
            task_id: TaskId(task),
            since,
            owner_id: owner,
            person_id: person.map(PersonId),
            company_id: company.map(CompanyId),
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct ReadRow {
    task_id: Uuid,
    since: Date,
    owner_id: Option<String>,
    person_id: Option<Uuid>,
    company_id: Option<Uuid>,
    told: bool,
    name: Option<String>,
}

fn told(row: ReadRow, reader: &str) -> (TaskId, Waiting) {
    let own = row.owner_id.as_deref() == Some(reader);
    let on = match (row.person_id, row.company_id, row.told, row.name) {
        (None, None, _, _) => None,
        (Some(id), _, true, Some(name)) => Some(WaitingParty::Person {
            id: own.then_some(PersonId(id)),
            name,
        }),
        (_, Some(id), true, Some(name)) => Some(WaitingParty::Company {
            id: own.then_some(CompanyId(id)),
            name,
        }),
        _ => Some(WaitingParty::Someone),
    };
    (
        TaskId(row.task_id),
        Waiting {
            since: row.since,
            on,
        },
    )
}

#[async_trait]
impl TaskWaitingRepo for PgTaskWaitingRepo {
    async fn for_tasks(
        &self,
        tasks: &[TaskId],
        reader: &str,
    ) -> Result<HashMap<TaskId, Waiting>, EmberTroveError> {
        if tasks.is_empty() {
            return Ok(HashMap::new());
        }
        let ids: Vec<Uuid> = tasks.iter().map(|t| t.0).collect();
        let rows: Vec<ReadRow> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT w.task_id, w.since, w.owner_id, w.person_id, w.company_id, \
                    COALESCE(w.owner_id = $2 OR {sees}, false) AS told, \
                    COALESCE(p.display_name, c.name) AS name \
             FROM task_waiting w \
             JOIN node_tasks t ON t.id = w.task_id \
                  AND t.deleted_at IS NULL AND t.status = 'waiting' \
             JOIN nodes n ON n.id = t.node_id \
             LEFT JOIN people p ON p.id = w.person_id AND p.owner_id = w.owner_id \
             LEFT JOIN companies c ON c.id = w.company_id AND c.owner_id = w.owner_id \
             WHERE w.task_id = ANY($1)",
            sees = super::owned_or_granted("n", "w.owner_id"),
        )))
        .bind(&ids)
        .bind(reader)
        .fetch_all(&self.pool)
        .await
        .map_err(failed("read waiting"))?;
        Ok(rows.into_iter().map(|r| told(r, reader)).collect())
    }

    async fn set(
        &self,
        task: TaskId,
        on: Option<PartyRef>,
        since: Date,
        setter: &str,
    ) -> Result<(), EmberTroveError> {
        let mut conn = self.pool.acquire().await.map_err(failed("set waiting"))?;
        set_on(&mut conn, task, on, since, setter).await
    }
}

/// [`TaskWaitingRepo::set`] on a connection, so the debrief (#457) can
/// name a party inside its transaction.
pub(crate) async fn set_on(
    conn: &mut sqlx::PgConnection,
    task: TaskId,
    on: Option<PartyRef>,
    since: Date,
    setter: &str,
) -> Result<(), EmberTroveError> {
    // The party is read by id AND the setter in the statement that
    // writes, so another account's id writes nothing, exactly as a
    // missing one. The foreign key holds the party's row meanwhile.
    const UPSERT: &str = "ON CONFLICT (task_id) DO UPDATE SET since = EXCLUDED.since, \
         owner_id = EXCLUDED.owner_id, person_id = EXCLUDED.person_id, \
         company_id = EXCLUDED.company_id";
    let (sql, party, missing) = match on {
        None => (
            format!(
                "INSERT INTO task_waiting (task_id, since) \
                 SELECT $1, $2 WHERE $3::uuid IS NULL AND $4::text IS NOT NULL {UPSERT}"
            ),
            None,
            "",
        ),
        Some(PartyRef::Person(p)) => (
            format!(
                "INSERT INTO task_waiting (task_id, since, owner_id, person_id) \
                 SELECT $1, $2, owner_id, id FROM people \
                 WHERE id = $3 AND owner_id = $4 {UPSERT}"
            ),
            Some(p.0),
            PERSON_NOT_FOUND,
        ),
        Some(PartyRef::Company(c)) => (
            format!(
                "INSERT INTO task_waiting (task_id, since, owner_id, company_id) \
                 SELECT $1, $2, owner_id, id FROM companies \
                 WHERE id = $3 AND owner_id = $4 {UPSERT}"
            ),
            Some(c.0),
            COMPANY_NOT_FOUND,
        ),
    };
    let written = sqlx::query(AssertSqlSafe(sql))
        .bind(task.0)
        .bind(since)
        .bind(party)
        .bind(setter)
        .execute(conn)
        .await
        .map_err(failed("set waiting"))?;
    if written.rows_affected() == 0 {
        return Err(EmberTroveError::NotFound(missing.to_string()));
    }
    Ok(())
}
