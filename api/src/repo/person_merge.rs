//! Merging two saved People into one (S8c, #363; ONTOLOGY §7.1).
//!
//! `common::person_merge` is the rule for what the kept person holds
//! afterwards. This module reads what that rule needs and writes its
//! result, in one transaction.
//!
//! SECURITY: both people are the caller's own. Every statement that
//! reads or locks a person binds the owner, with no admin bypass, so an
//! id of another account is never read, never locked and never waited
//! on: it is a missing person, in the same time.
//!
//! **Locks, and who gives way.** First two advisory locks, shared: the
//! account's purge key and the restore key. Then both `people` rows, in
//! id order (`.claude/rules/api.md`: rows first, then the email rule's
//! advisory lock, which the trigger takes when the kept person is
//! written); their `node_people` rows; their links to companies
//! (`person_companies`, S10b: never a company's row); the events they
//! are named on (`event_people`, S11a: never an event's row), the
//! Waiting tasks they are the party of (`task_waiting`, #455); and their
//! `node_mentions` rows.
//! Nothing here locks a node: the rows that hang on nodes are moved by
//! changing `person_id` alone.
//!
//! No order of these fits every other transaction. A node's delete
//! reaches the same rows through its cascades, in an order that depends
//! on the names of the database's triggers; a save, a copy and a note
//! each take a node or a note first and people after. Three reviews of
//! #364 each found a pair that could hold what the other waited for,
//! and each lock added to fit one of them broke the order of another.
//! So the rule is not an order but **who gives way: the merge does.**
//! Once it holds a row, it waits for any other lock for well under the
//! time the database takes to look for a deadlock ([`YIELDS`]). Met
//! head on, it is the merge that gives up, with nothing written, before
//! the database ends either; the other goes on as if nothing happened.
//! The merge is then tried once more and, if it is still in the way,
//! answers "try again". A merge is rare, short and somebody's own
//! deliberate act; a save or a delete ended with a 500 is not.
//!
//! What is left to the others is only what makes them **decide after a
//! merge and not during it** (`repo/mention.rs`, `repo/person.rs`): a
//! statement of their own that waits for the merge's rows before the
//! statement that decides.
//!
//! **No text is touched** (owner decision, 2026-11-19). The id of the
//! person who goes is recorded in `person_aliases` and stands for the
//! one kept wherever a mention is read or written
//! (`api/src/repo/mention.rs`).

use common::when::Timestamp;
use common::{
    EmberTroveError,
    company_link::{LinkIn, MergedLinks, links_fingerprint, merge_links},
    id::{CompanyId, MembershipId, NodeId, PersonId},
    person::{ContactPoint, Person},
    person_merge::{MembershipIn, MergePlan, MergeRefusal, Planned, fingerprint, plan},
};
use sqlx::{AssertSqlSafe, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use super::node::{DEADLOCK, LOCK_NOT_AVAILABLE, sqlstate};

/// A statement stopped by `statement_timeout`: for a merge, the same as
/// a lock it stopped waiting for ([`YIELDS`]).
const STATEMENT_TIMED_OUT: &str = "57014";

/// How long a merge waits for a row or a lock another transaction holds.
const LOCK_TIMEOUT: &str = "SET LOCAL lock_timeout = '5s'";

/// How long a merge waits for a row, once it holds one: two fifths of
/// the time after which the database looks for a deadlock
/// (`deadlock_timeout`, one second unless the server says otherwise).
/// The one that has waited that long finds the deadlock and is ended.
/// A merge that stops waiting sooner is never found in one, and whoever
/// it met goes on.
///
/// Both timeouts, the same length. `lock_timeout` is for each wait on
/// its own: a merge that waited for one row three times, for three
/// holders one after another, each wait short enough, was still there
/// when the save it had kept waiting all along looked for a deadlock
/// and was ended (sixth review of #364). `statement_timeout` is for the
/// statement, however many waits it is made of.
///
/// (Still not a promise: waits in several statements one after another
/// can add up the same way. And a merge whose own statement runs longer
/// than this, with many thousands of rows to move, says "try again"
/// every time: none is near that.)
pub(crate) const YIELDS: &str = "WITH patience AS (SELECT greatest(1, \
     (extract(epoch FROM current_setting('deadlock_timeout')::interval) * 400)::int)::text AS ms) \
     SELECT set_config('lock_timeout', ms, true), set_config('statement_timeout', ms, true) \
     FROM patience";

/// For a test that holds a row to stop a merge half way and needs it to
/// be there still when the row is let go.
#[cfg(all(test, feature = "pg-tests"))]
pub(crate) const WAITS: &str = "SET LOCAL lock_timeout = '20s'";

/// The restore's key: a restore takes it alone, a merge shares it.
pub(crate) const RESTORE_LOCK: &str = "SELECT pg_advisory_xact_lock(hashtext('ember.restore'))";

/// What the answer is when either person is not the caller's, or is not
/// there. One sentence for both, naming neither.
const NOT_FOUND: &str = "person not found";

/// What a merge is told when the plan it confirmed is no longer the plan.
pub(crate) const PLAN_CHANGED: &str =
    "these people changed since you were shown what the merge would do: look again";

const BUSY: &str = "another change to these people is in progress: try again";

/// A failure inside the merge: a database error, kept whole so a deadlock
/// can be told from the rest, or an answer for the caller.
enum MergeError {
    Db(sqlx::Error),
    Public(EmberTroveError),
}

impl From<sqlx::Error> for MergeError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

impl From<EmberTroveError> for MergeError {
    fn from(e: EmberTroveError) -> Self {
        Self::Public(e)
    }
}

impl MergeError {
    fn into_public(self) -> EmberTroveError {
        match self {
            Self::Public(e) => e,
            Self::Db(e)
                if matches!(
                    sqlstate(&e),
                    Some(LOCK_NOT_AVAILABLE | DEADLOCK | STATEMENT_TIMED_OUT)
                ) =>
            {
                EmberTroveError::AlreadyExists(BUSY.to_string())
            }
            // The email rule refused the kept person's new list: someone
            // else took one of the addresses between the plan and now.
            Self::Db(sqlx::Error::Database(db))
                if db.constraint() == Some("people_email_identity") =>
            {
                EmberTroveError::PreconditionFailed(PLAN_CHANGED.to_string())
            }
            // SECURITY: `Display` only, never the error's detail: a detail
            // can quote a row.
            Self::Db(e) => EmberTroveError::Internal(format!("merge people failed: {e}")),
        }
    }
}

#[derive(sqlx::FromRow)]
struct PersonRow {
    id: Uuid,
    owner_id: String,
    display_name: String,
    company: Option<String>,
    position: Option<String>,
    emails: Json<Vec<ContactPoint>>,
    phones: Json<Vec<ContactPoint>>,
    addresses: Json<Vec<ContactPoint>>,
    notes: Option<String>,
    birth_month: Option<i16>,
    birth_day: Option<i16>,
    birth_year: Option<i16>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl From<PersonRow> for Person {
    fn from(r: PersonRow) -> Self {
        Person {
            id: PersonId(r.id),
            owner_id: r.owner_id,
            display_name: r.display_name,
            company: r.company,
            position: r.position,
            emails: r.emails.0,
            phones: r.phones.0,
            addresses: r.addresses.0,
            notes: r.notes,
            birthday: super::person::birthday_from(r.birth_month, r.birth_day, r.birth_year),
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

use super::person::PERSON_COLS;

/// Everything the rule reads, as one transaction sees it.
struct Read {
    kept: Person,
    gone: Person,
    /// Addresses of the one who goes that a third person lists too.
    third_party: Vec<String>,
    kept_on: Vec<MembershipIn>,
    gone_on: Vec<MembershipIn>,
    /// Each one's links to companies (S10b).
    kept_links: Vec<LinkIn>,
    gone_links: Vec<LinkIn>,
}

impl Read {
    /// The plan, with the refusal for too many company links in it: one
    /// list, so the preview and the write refuse for the same reasons.
    fn planned(&self) -> (Planned, MergedLinks) {
        let mut planned = plan(
            &self.kept,
            &self.gone,
            &self.third_party,
            &self.kept_on,
            &self.gone_on,
        );
        let links = merge_links(&self.kept_links, &self.gone_links);
        if links.too_many {
            planned.refusals.push(MergeRefusal::TooManyCompanies);
        }
        (planned, links)
    }

    /// The token that stands for this plan: a hash of what it was made
    /// from. Not a secret; the write decides from the rows under its own
    /// locks, never from the token.
    fn token(&self) -> String {
        use sha2::{Digest, Sha256};
        let people = fingerprint(
            &self.kept,
            &self.gone,
            &self.third_party,
            &self.kept_on,
            &self.gone_on,
        );
        // A link added, removed or retitled since the plan was shown
        // makes it another plan.
        let links = links_fingerprint(&self.kept_links, &self.gone_links);
        hex::encode(Sha256::digest(format!("{people}\n{links}").as_bytes()))
    }
}

/// Read both people and what hangs on them. With `lock`, the rows are
/// held until the transaction ends.
///
/// SECURITY: the people are read by id **and owner**. Fewer than two
/// rows is "not found", whichever is missing and whoever it belongs to.
async fn read(
    conn: &mut PgConnection,
    owner: &str,
    kept: PersonId,
    gone: PersonId,
    lock: bool,
) -> Result<Read, MergeError> {
    let for_update = if lock { " FOR UPDATE" } else { "" };
    let people = sqlx::query_as::<_, PersonRow>(AssertSqlSafe(format!(
        "SELECT {PERSON_COLS} FROM people \
         WHERE id = ANY($1) AND owner_id = $2 ORDER BY id{for_update}"
    )))
    .bind([kept.0, gone.0])
    .bind(owner)
    .fetch_all(&mut *conn)
    .await?;
    let mut people: Vec<Person> = people.into_iter().map(Person::from).collect();
    let not_found = || MergeError::Public(EmberTroveError::NotFound(NOT_FOUND.to_string()));
    let at = |people: &[Person], id: PersonId| people.iter().position(|p| p.id == id);
    let kept_person = at(&people, kept)
        .map(|i| people.remove(i))
        .ok_or_else(not_found)?;
    let gone_person = at(&people, gone)
        .map(|i| people.remove(i))
        .ok_or_else(not_found)?;

    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        node_id: Uuid,
        person_id: Uuid,
        role: Option<String>,
        note: Option<String>,
        title: String,
    }
    let for_update = if lock { " FOR UPDATE OF m" } else { "" };
    let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
        "SELECT m.id, m.node_id, m.person_id, m.role, m.note, n.title \
         FROM node_people m JOIN nodes n ON n.id = m.node_id \
         WHERE m.person_id = ANY($1) ORDER BY m.id{for_update}"
    )))
    .bind([kept.0, gone.0])
    .fetch_all(&mut *conn)
    .await?;
    let (mut kept_on, mut gone_on) = (Vec::new(), Vec::new());
    for r in rows {
        let row = MembershipIn {
            id: MembershipId(r.id),
            node_id: NodeId(r.node_id),
            node_title: r.title,
            role: r.role,
            note: r.note,
        };
        if r.person_id == kept.0 {
            kept_on.push(row);
        } else {
            gone_on.push(row);
        }
    }

    // Their links to companies, after the memberships (module doc). The
    // company's name is read for the plan; its row is not locked.
    #[derive(sqlx::FromRow)]
    struct LinkRow {
        person_id: Uuid,
        company_id: Uuid,
        name: String,
        title: Option<String>,
    }
    let for_update = if lock { " FOR UPDATE OF l" } else { "" };
    let rows = sqlx::query_as::<_, LinkRow>(AssertSqlSafe(format!(
        "SELECT l.person_id, l.company_id, c.name, l.title \
         FROM person_companies l JOIN companies c ON c.id = l.company_id \
         WHERE l.person_id = ANY($1) AND l.owner_id = $2 \
         ORDER BY l.person_id, l.company_id{for_update}"
    )))
    .bind([kept.0, gone.0])
    .bind(owner)
    .fetch_all(&mut *conn)
    .await?;
    let (mut kept_links, mut gone_links) = (Vec::new(), Vec::new());
    for r in rows {
        let link = LinkIn {
            company_id: CompanyId(r.company_id),
            company_name: r.name,
            title: r.title,
        };
        if r.person_id == kept.0 {
            kept_links.push(link);
        } else {
            gone_links.push(link);
        }
    }

    // The database's own function, the one its rule decides with: the
    // addresses the kept person would gain that someone else lists. The
    // one who goes is not "someone else": they are about to be gone.
    let third_party: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT c.email \
         FROM person_email_collisions($1, $2::uuid, $3::jsonb, $4::jsonb) c \
         WHERE c.person_id <> $5 ORDER BY 1",
    )
    .bind(owner)
    .bind(kept.0)
    .bind(Json(&kept_person.emails))
    .bind(Json(&gone_person.emails))
    .bind(gone.0)
    .fetch_all(&mut *conn)
    .await?;

    Ok(Read {
        kept: kept_person,
        gone: gone_person,
        third_party,
        kept_on,
        gone_on,
        kept_links,
        gone_links,
    })
}

/// The plan for merging `gone` into `kept`, both `owner`'s. Nothing is
/// written or locked. `mentioned_in` is left at 0: the route counts it,
/// for its reader.
pub(crate) async fn merge_plan(
    pool: &PgPool,
    owner: &str,
    kept: PersonId,
    gone: PersonId,
) -> Result<MergePlan, EmberTroveError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| EmberTroveError::Internal(format!("acquire connection failed: {e}")))?;
    let read = read(&mut conn, owner, kept, gone, false)
        .await
        .map_err(MergeError::into_public)?;
    let (planned, links) = read.planned();
    Ok(MergePlan {
        kept,
        gone,
        kept_name: read.kept.display_name.clone(),
        gone_name: read.gone.display_name.clone(),
        token: read.token(),
        moved: u32::try_from(planned.moved.len()).unwrap_or(u32::MAX),
        result: planned.result,
        report: planned.report,
        notes_line: planned.notes_line,
        joined: planned.joined,
        mentioned_in: 0,
        companies_moved: u32::try_from(links.moved.len()).unwrap_or(u32::MAX),
        companies_joined: links.joined,
        refusals: planned.refusals,
    })
}

/// One attempt at the merge, in its own transaction.
async fn merge_once(
    pool: &PgPool,
    owner: &str,
    kept: PersonId,
    gone: PersonId,
    confirm: &str,
    patience: &'static str,
) -> Result<Person, MergeError> {
    // READ COMMITTED (the pool's default): the email rule refuses to run
    // under anything else.
    let mut tx = pool.begin().await?;
    sqlx::query(LOCK_TIMEOUT).execute(&mut *tx).await?;
    // Before any row, and with nothing held, so with time to wait: a
    // purge and a restore delete what hangs on nodes before they reach
    // `people`, the other way round from a merge.
    //
    // A purge or a restore still running after that wait is answered
    // "try again" at once. It is not a meeting to give way in and try
    // again: a second go would only wait as long once more.
    let busy = |e: sqlx::Error| {
        if sqlstate(&e) == Some(LOCK_NOT_AVAILABLE) {
            MergeError::Public(EmberTroveError::AlreadyExists(BUSY.to_string()))
        } else {
            MergeError::Db(e)
        }
    };
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext('ember.purge.' || $1))")
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(busy)?;
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext('ember.restore'))")
        .execute(&mut *tx)
        .await
        .map_err(busy)?;
    // From here on the merge holds rows, and gives way: module doc.
    sqlx::query(patience).execute(&mut *tx).await?;

    let read = read(&mut tx, owner, kept, gone, true).await?;
    // The body rows of both, held before anything is decided about them.
    // A save that is taking one of them out of a body ends first, and
    // the moves below see what it left; a save that comes later waits
    // for the row it means to delete (`repo::mention::drop_shared_rows`)
    // and decides after the merge.
    sqlx::query(
        "SELECT 1 FROM node_mentions WHERE person_id = ANY($1) \
         ORDER BY node_id, person_id FOR UPDATE",
    )
    .bind([kept.0, gone.0])
    .execute(&mut *tx)
    .await?;
    // A task title's rows (#426), held the same way and for the same
    // reason: a title, like a body, has several writers, and its save
    // deletes the rows it no longer needs (`drop_shared_rows`).
    sqlx::query(
        "SELECT 1 FROM task_mentions WHERE person_id = ANY($1) \
         ORDER BY task_id, person_id FOR UPDATE",
    )
    .bind([kept.0, gone.0])
    .execute(&mut *tx)
    .await?;
    // A Brief's rows (#426, slice 2): a Brief, too, has several writers.
    sqlx::query(
        "SELECT 1 FROM brief_mentions WHERE person_id = ANY($1) \
         ORDER BY node_id, person_id FOR UPDATE",
    )
    .bind([kept.0, gone.0])
    .execute(&mut *tx)
    .await?;
    // The events they are named on (S11a), held the same way. They are
    // no part of the plan or its token: nothing about them is shown or
    // chosen, they follow the person.
    sqlx::query(
        "SELECT 1 FROM event_people WHERE person_id = ANY($1) AND owner_id = $2 \
         ORDER BY event_id, person_id FOR UPDATE",
    )
    .bind([kept.0, gone.0])
    .bind(owner)
    .execute(&mut *tx)
    .await?;
    // The Waiting tasks they are the party of (#455), held the same way,
    // and no part of the plan either. No task's row is read or locked.
    sqlx::query(
        "SELECT 1 FROM task_waiting WHERE person_id = ANY($1) AND owner_id = $2 \
         ORDER BY task_id FOR UPDATE",
    )
    .bind([kept.0, gone.0])
    .bind(owner)
    .execute(&mut *tx)
    .await?;
    let (planned, links) = read.planned();
    // What was confirmed must be what is true now, under the locks.
    if read.token() != confirm {
        return Err(EmberTroveError::PreconditionFailed(PLAN_CHANGED.to_string()).into());
    }
    if let Some(refusal) = planned.refusals.first() {
        return Err(EmberTroveError::Validation(refusal.says()).into());
    }

    // Where both are on a node: the kept person's row takes the joined
    // role and note, and the other's row goes.
    for join in &planned.joined {
        sqlx::query("UPDATE node_people SET role = $2, note = $3 WHERE id = $1")
            .bind(join.kept_row.0)
            .bind(&join.role)
            .bind(&join.note)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM node_people WHERE id = $1")
            .bind(join.gone_row.0)
            .execute(&mut *tx)
            .await?;
    }
    // The rest move as they are, ids and all: only `person_id` changes,
    // so no node row is read or locked for it.
    sqlx::query("UPDATE node_people SET person_id = $1 WHERE person_id = $2")
        .bind(kept.0)
        .bind(gone.0)
        .execute(&mut *tx)
        .await?;
    // Links to companies (S10b). Where both are linked to one company,
    // the kept person's link takes the title that stands and the other's
    // goes with them, by the cascade. The rest move: only `person_id`
    // changes, so no company's row is read or locked.
    for join in &links.joined {
        sqlx::query(
            "UPDATE person_companies SET title = $3 WHERE person_id = $1 AND company_id = $2",
        )
        .bind(kept.0)
        .bind(join.company_id.0)
        .bind(&join.title)
        .execute(&mut *tx)
        .await?;
    }
    let moved: Vec<Uuid> = links.moved.iter().map(|c| c.0).collect();
    sqlx::query(
        "UPDATE person_companies SET person_id = $1 \
         WHERE person_id = $2 AND company_id = ANY($3)",
    )
    .bind(kept.0)
    .bind(gone.0)
    .bind(&moved)
    .execute(&mut *tx)
    .await?;
    // The events the one who goes is named on name the kept person now
    // (S11a). Where both are named on one event, the other's row is left
    // for the cascade. Only `person_id` changes: no event's row is read
    // or locked.
    sqlx::query(
        "UPDATE event_people m SET person_id = $1 \
         WHERE m.person_id = $2 AND m.owner_id = $3 \
         AND NOT EXISTS (SELECT 1 FROM event_people k \
                         WHERE k.event_id = m.event_id AND k.person_id = $1)",
    )
    .bind(kept.0)
    .bind(gone.0)
    .bind(owner)
    .execute(&mut *tx)
    .await?;
    // A Waiting task's party is the kept person now (#455): one per task,
    // so nothing joins.
    sqlx::query("UPDATE task_waiting SET person_id = $1 WHERE person_id = $2 AND owner_id = $3")
        .bind(kept.0)
        .bind(gone.0)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    // Mention rows the same way. Where the kept person is mentioned in
    // the same text already, the other's row is left for the cascade.
    // A body's rows first, a task title's and a Brief's (all held
    // already), then a note's.
    sqlx::query(
        "UPDATE node_mentions m SET person_id = $1 WHERE m.person_id = $2 \
         AND NOT EXISTS (SELECT 1 FROM node_mentions k \
                         WHERE k.node_id = m.node_id AND k.person_id = $1)",
    )
    .bind(kept.0)
    .bind(gone.0)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE task_mentions m SET person_id = $1 WHERE m.person_id = $2 \
         AND NOT EXISTS (SELECT 1 FROM task_mentions k \
                         WHERE k.task_id = m.task_id AND k.person_id = $1)",
    )
    .bind(kept.0)
    .bind(gone.0)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE brief_mentions m SET person_id = $1 WHERE m.person_id = $2 \
         AND NOT EXISTS (SELECT 1 FROM brief_mentions k \
                         WHERE k.node_id = m.node_id AND k.person_id = $1)",
    )
    .bind(kept.0)
    .bind(gone.0)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE note_mentions m SET person_id = $1 WHERE m.person_id = $2 \
         AND NOT EXISTS (SELECT 1 FROM note_mentions k \
                         WHERE k.note_id = m.note_id AND k.person_id = $1)",
    )
    .bind(kept.0)
    .bind(gone.0)
    .execute(&mut *tx)
    .await?;
    // Ids that stood for the one who goes stand for the kept person now:
    // the table never holds a chain.
    sqlx::query("UPDATE person_aliases SET person_id = $1 WHERE person_id = $2")
        .bind(kept.0)
        .bind(gone.0)
        .execute(&mut *tx)
        .await?;
    // The one who goes, before the kept person is written: the email rule
    // must find their addresses free.
    sqlx::query("DELETE FROM people WHERE id = $1 AND owner_id = $2")
        .bind(gone.0)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    let p = &planned.result;
    let born = super::person::birthday_cols(p.birthday);
    let row = sqlx::query_as::<_, PersonRow>(AssertSqlSafe(format!(
        "UPDATE people SET \
             display_name = $3, company = $4, position = $5, emails = $6, phones = $7, \
             addresses = $8, notes = $9, \
             birth_month = $10, birth_day = $11, birth_year = $12 \
         WHERE id = $1 AND owner_id = $2 \
         RETURNING {PERSON_COLS}"
    )))
    .bind(kept.0)
    .bind(owner)
    .bind(&p.display_name)
    .bind(&p.company)
    .bind(&p.position)
    .bind(Json(&p.emails))
    .bind(Json(&p.phones))
    .bind(Json(&p.addresses))
    .bind(&p.notes)
    .bind(born.0)
    .bind(born.1)
    .bind(born.2)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO person_aliases (old_id, person_id) VALUES ($1, $2)")
        .bind(gone.0)
        .bind(kept.0)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(row.into())
}

/// Merge `gone` into `kept`, both `owner`'s, if `confirm` is the token of
/// the plan as it is now. Returns the kept person as saved.
///
/// - NotFound: either is not the owner's, or not there.
/// - PreconditionFailed (412): something the plan was made from changed.
/// - Validation (422): the plan has a refusal.
/// - AlreadyExists (409): the rows are held by something else; try again.
pub(crate) async fn merge(
    pool: &PgPool,
    owner: &str,
    kept: PersonId,
    gone: PersonId,
    confirm: &str,
) -> Result<Person, EmberTroveError> {
    merge_with(pool, owner, kept, gone, confirm, YIELDS).await
}

/// [`merge`], waiting for a held row as `patience` says.
pub(crate) async fn merge_with(
    pool: &PgPool,
    owner: &str,
    kept: PersonId,
    gone: PersonId,
    confirm: &str,
    patience: &'static str,
) -> Result<Person, EmberTroveError> {
    match merge_once(pool, owner, kept, gone, confirm, patience).await {
        // The merge gave way to something that held a row it needed, or
        // was ended as one of two waiting on each other. Nothing was
        // written: once more, from the start. What it met has most
        // often finished by then, and if what it did changed the plan,
        // the second go says so.
        Err(MergeError::Db(e))
            if matches!(
                sqlstate(&e),
                Some(DEADLOCK | LOCK_NOT_AVAILABLE | STATEMENT_TIMED_OUT)
            ) =>
        {
            merge_once(pool, owner, kept, gone, confirm, patience)
                .await
                .map_err(MergeError::into_public)
        }
        other => other.map_err(MergeError::into_public),
    }
}
