//! Links between People and Companies (S10b, #373; ONTOLOGY §8.1).
//!
//! SECURITY: both ends are the caller's own, with no admin bypass (§14).
//! The owner is a `&str`, never an `Option`, and every statement binds
//! it: another account's person or company reads exactly like a missing
//! one, and is never locked or waited on. The database refuses a link
//! whose ends belong to two accounts (migration 060). Only
//! [`list_all_on`] (the backup) crosses accounts. No name, line or title
//! is ever logged.
//!
//! **Lock order** for the writes here that touch a company and people
//! (`put`, `link_line`, and `repo::company`'s delete):
//! 1. the account's purge key and the restore key, both **shared**. A
//!    purge deletes people before companies and a restore replaces the
//!    people first and the companies last: the other way round from
//!    these writes. With the keys, neither runs beside them;
//! 2. the company's row;
//! 3. `people` (the table lock a write needs, before any row: see
//!    `PersonRepo::update`), then the people rows, in id order;
//! 4. the link rows.
//!
//! A merge of two people holds its people rows and then their link rows,
//! and never a company's row, so it fits after step 2. Nothing in SQL
//! compares company lines: the account's lines are read and compared in
//! Rust (`common::company_link::name_key`), under the row locks.

use async_trait::async_trait;
use common::when::Timestamp;
use common::{
    EmberTroveError,
    company::{CompanyInput, CompanyRef, CompanySummary, MAX_COMPANIES, TOO_MANY_COMPANIES},
    company_link::{
        CompanyLink, CompanyPerson, LineHolder, LineSuggestion, LinkRecord, LinkedLine,
        MAX_LINKS_PER_PERSON, PersonCompany, PersonName, TOO_MANY_LINKS, name_key, replaces_line,
        suggestions,
    },
    id::{CompanyId, PersonId},
};
use sqlx::{AssertSqlSafe, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use super::node::{DEADLOCK, LOCK_NOT_AVAILABLE, sqlstate};

#[async_trait]
pub trait CompanyLinkRepo: Send + Sync {
    /// A person's companies, by name. NotFound unless `owner` owns the
    /// person.
    async fn for_person(
        &self,
        owner: &str,
        person: PersonId,
    ) -> Result<Vec<PersonCompany>, EmberTroveError>;
    /// A company's people, by name. Empty for a company that is not the
    /// owner's: the caller reads the company first.
    async fn for_company(
        &self,
        owner: &str,
        company: CompanyId,
    ) -> Result<Vec<CompanyPerson>, EmberTroveError>;
    /// Every link of the owner's, for a list of people.
    async fn all(&self, owner: &str) -> Result<Vec<CompanyLink>, EmberTroveError>;
    /// Link the person to the company, or set the title of the link they
    /// have. Where the person's own company line names that company, the
    /// line is taken off and their position goes onto the link when no
    /// title is given. NotFound unless `owner` owns both.
    async fn put(
        &self,
        owner: &str,
        person: PersonId,
        company: CompanyId,
        title: Option<&str>,
    ) -> Result<Vec<PersonCompany>, EmberTroveError>;
    /// NotFound when there is no such link of the owner's.
    async fn remove(
        &self,
        owner: &str,
        person: PersonId,
        company: CompanyId,
    ) -> Result<(), EmberTroveError>;
    /// The company lines the owner's people carry, with who carries each
    /// and the owner's companies it names. A read: nothing is made.
    async fn suggestions(&self, owner: &str) -> Result<Vec<LineSuggestion>, EmberTroveError>;
    /// Link everyone who carries `line` to `company` (`None`: a new
    /// company named as the line) and take the line off them, in one
    /// transaction. `Validation` when nobody carries the line.
    async fn link_line(
        &self,
        owner: &str,
        line: &str,
        company: Option<CompanyId>,
    ) -> Result<LinkedLine, EmberTroveError>;
    /// Everything, for a full (admin) backup.
    async fn list_all(&self) -> Result<Vec<LinkRecord>, EmberTroveError>;
}

pub struct PgCompanyLinkRepo {
    pool: PgPool,
}

impl PgCompanyLinkRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// How long a link write waits for a lock another transaction holds.
pub(crate) const LOCK_TIMEOUT: &str = "SET LOCAL lock_timeout = '5s'";

pub(crate) const BUSY: &str = "another change to these records is in progress: try again";

/// What a line write is told when nobody carries the line (any more).
pub(crate) const NOBODY_HAS_THE_LINE: &str = "no person has that company line";

const PERSON_NOT_FOUND: &str = "person not found";
const COMPANY_NOT_FOUND: &str = "company not found";
const LINK_NOT_FOUND: &str = "link not found";

/// A failed statement of a link write. A lock not had in time, or a
/// deadlock lost, is "try again" (409).
///
/// SECURITY: `Display` only, never the error's detail: a detail can
/// quote a row.
pub(crate) fn write_failed(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| match sqlstate(&e) {
        Some(LOCK_NOT_AVAILABLE | DEADLOCK) => EmberTroveError::AlreadyExists(BUSY.to_string()),
        _ => EmberTroveError::Internal(format!("{what} failed: {e}")),
    }
}

fn internal(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| EmberTroveError::Internal(format!("{what} failed: {e}"))
}

/// Steps 1 of the lock order: the timeout, then the purge key of the
/// account and the restore key, both shared.
pub(crate) async fn begin_write(
    conn: &mut PgConnection,
    owner: &str,
    what: &'static str,
) -> Result<(), EmberTroveError> {
    sqlx::query(LOCK_TIMEOUT)
        .execute(&mut *conn)
        .await
        .map_err(write_failed(what))?;
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext('ember.purge.' || $1))")
        .bind(owner)
        .execute(&mut *conn)
        .await
        .map_err(write_failed(what))?;
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext('ember.restore'))")
        .execute(&mut *conn)
        .await
        .map_err(write_failed(what))?;
    Ok(())
}

/// Step 3's table lock: what a write of `people` needs, taken before any
/// of its rows (a restore's lock on the table would fit between a row
/// lock and the write).
pub(crate) async fn lock_people_table(
    conn: &mut PgConnection,
    what: &'static str,
) -> Result<(), EmberTroveError> {
    sqlx::query("LOCK TABLE people IN ROW EXCLUSIVE MODE")
        .execute(&mut *conn)
        .await
        .map_err(write_failed(what))?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct NamesRow {
    id: Uuid,
    name: String,
    legal_name: Option<String>,
    alternate_names: Json<Vec<String>>,
    updated_at: Timestamp,
}

impl From<NamesRow> for CompanySummary {
    fn from(r: NamesRow) -> Self {
        CompanySummary {
            id: CompanyId(r.id),
            name: r.name,
            legal_name: r.legal_name,
            alternate_names: r.alternate_names.0,
            industry: None,
            website: None,
            description: None,
            updated_at: r.updated_at,
        }
    }
}

const NAMES_COLS: &str = "id, name, legal_name, alternate_names, updated_at";

/// The names of one of the owner's companies, its row held so that it
/// can't be deleted before the link is written.
async fn hold_company(
    conn: &mut PgConnection,
    owner: &str,
    company: CompanyId,
    what: &'static str,
) -> Result<CompanySummary, EmberTroveError> {
    sqlx::query_as::<_, NamesRow>(AssertSqlSafe(format!(
        "SELECT {NAMES_COLS} FROM companies WHERE id = $1 AND owner_id = $2 FOR KEY SHARE"
    )))
    .bind(company.0)
    .bind(owner)
    .fetch_optional(&mut *conn)
    .await
    .map_err(write_failed(what))?
    .map(CompanySummary::from)
    .ok_or_else(|| EmberTroveError::NotFound(COMPANY_NOT_FOUND.to_string()))
}

async fn person_links(
    conn: &mut PgConnection,
    owner: &str,
    person: PersonId,
) -> Result<Vec<PersonCompany>, EmberTroveError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        name: String,
        title: Option<String>,
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT c.id, c.name, l.title \
         FROM person_companies l JOIN companies c ON c.id = l.company_id \
         WHERE l.person_id = $1 AND l.owner_id = $2 \
         ORDER BY lower(c.name), c.id",
    )
    .bind(person.0)
    .bind(owner)
    .fetch_all(&mut *conn)
    .await
    .map_err(internal("read a person's companies"))?;
    Ok(rows
        .into_iter()
        .map(|r| PersonCompany {
            company: CompanyRef {
                id: CompanyId(r.id),
                name: r.name,
            },
            title: r.title,
        })
        .collect())
}

/// Every link, all owners. A free function so the backup can run it on
/// its one snapshot transaction (`backup::read_snapshot`).
pub(crate) async fn list_all_on(
    conn: &mut PgConnection,
) -> Result<Vec<LinkRecord>, EmberTroveError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        person_id: Uuid,
        company_id: Uuid,
        owner_id: String,
        title: Option<String>,
        created_at: Timestamp,
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT person_id, company_id, owner_id, title, created_at FROM person_companies \
         ORDER BY created_at, person_id, company_id",
    )
    .fetch_all(conn)
    .await
    .map_err(internal("list all company links"))?;
    Ok(rows
        .into_iter()
        .map(|r| LinkRecord {
            person_id: PersonId(r.person_id),
            company_id: CompanyId(r.company_id),
            owner_id: r.owner_id,
            title: r.title,
            created_at: r.created_at,
        })
        .collect())
}

/// Put one of an archive's links back. The caller passes the list
/// through `common::company_link::restorable` first; the foreign keys
/// refuse what that let through wrongly.
pub(crate) async fn insert_restored_on(
    conn: &mut PgConnection,
    l: &LinkRecord,
) -> Result<(), EmberTroveError> {
    sqlx::query(
        "INSERT INTO person_companies (person_id, company_id, owner_id, title, created_at) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (person_id, company_id) DO NOTHING",
    )
    .bind(l.person_id.0)
    .bind(l.company_id.0)
    .bind(&l.owner_id)
    .bind(&l.title)
    .bind(l.created_at)
    .execute(conn)
    .await
    .map_err(internal("insert company link"))?;
    Ok(())
}

#[async_trait]
impl CompanyLinkRepo for PgCompanyLinkRepo {
    async fn for_person(
        &self,
        owner: &str,
        person: PersonId,
    ) -> Result<Vec<PersonCompany>, EmberTroveError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(internal("read a person's companies"))?;
        // Ownership first, so another account's id is a 404 and not an
        // empty list.
        let theirs: Option<i32> =
            sqlx::query_scalar("SELECT 1 FROM people WHERE id = $1 AND owner_id = $2")
                .bind(person.0)
                .bind(owner)
                .fetch_optional(&mut *conn)
                .await
                .map_err(internal("read a person's companies"))?;
        if theirs.is_none() {
            return Err(EmberTroveError::NotFound(PERSON_NOT_FOUND.to_string()));
        }
        person_links(&mut conn, owner, person).await
    }

    async fn for_company(
        &self,
        owner: &str,
        company: CompanyId,
    ) -> Result<Vec<CompanyPerson>, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            display_name: String,
            title: Option<String>,
        }
        let rows = sqlx::query_as::<_, Row>(
            "SELECT p.id, p.display_name, l.title \
             FROM person_companies l JOIN people p ON p.id = l.person_id \
             WHERE l.company_id = $1 AND l.owner_id = $2 \
             ORDER BY lower(p.display_name), p.id",
        )
        .bind(company.0)
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("read a company's people"))?;
        Ok(rows
            .into_iter()
            .map(|r| CompanyPerson {
                person: PersonName {
                    id: PersonId(r.id),
                    display_name: r.display_name,
                },
                title: r.title,
            })
            .collect())
    }

    async fn all(&self, owner: &str) -> Result<Vec<CompanyLink>, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct Row {
            person_id: Uuid,
            id: Uuid,
            name: String,
            title: Option<String>,
        }
        let rows = sqlx::query_as::<_, Row>(
            "SELECT l.person_id, c.id, c.name, l.title \
             FROM person_companies l JOIN companies c ON c.id = l.company_id \
             WHERE l.owner_id = $1 \
             ORDER BY l.person_id, lower(c.name), c.id",
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("list company links"))?;
        Ok(rows
            .into_iter()
            .map(|r| CompanyLink {
                person_id: PersonId(r.person_id),
                company: CompanyRef {
                    id: CompanyId(r.id),
                    name: r.name,
                },
                title: r.title,
            })
            .collect())
    }

    async fn put(
        &self,
        owner: &str,
        person: PersonId,
        company: CompanyId,
        title: Option<&str>,
    ) -> Result<Vec<PersonCompany>, EmberTroveError> {
        const WHAT: &str = "link a person to a company";
        #[derive(sqlx::FromRow)]
        struct Held {
            company: Option<String>,
            position: Option<String>,
            links: i64,
            linked: bool,
        }
        // READ COMMITTED (the pool's default): `people` is written, and
        // its email rule refuses to run under anything else.
        let mut tx = self.pool.begin().await.map_err(write_failed(WHAT))?;
        begin_write(&mut tx, owner, WHAT).await?;
        // The person is looked at before the company is held, and locked
        // after it: an id that is not the caller's answers 404 without a
        // company's row ever being waited on for it.
        let theirs: Option<i32> =
            sqlx::query_scalar("SELECT 1 FROM people WHERE id = $1 AND owner_id = $2")
                .bind(person.0)
                .bind(owner)
                .fetch_optional(&mut *tx)
                .await
                .map_err(write_failed(WHAT))?;
        if theirs.is_none() {
            return Err(EmberTroveError::NotFound(PERSON_NOT_FOUND.to_string()));
        }
        let names = hold_company(&mut tx, owner, company, WHAT).await?;
        lock_people_table(&mut tx, WHAT).await?;
        let held = sqlx::query_as::<_, Held>(
            "SELECT p.company, p.position, \
                    (SELECT count(*) FROM person_companies l WHERE l.person_id = p.id) AS links, \
                    EXISTS (SELECT 1 FROM person_companies l \
                            WHERE l.person_id = p.id AND l.company_id = $3) AS linked \
             FROM people p WHERE p.id = $1 AND p.owner_id = $2 FOR UPDATE OF p",
        )
        .bind(person.0)
        .bind(owner)
        .bind(company.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?
        // Deleted between the look and the lock.
        .ok_or_else(|| EmberTroveError::NotFound(PERSON_NOT_FOUND.to_string()))?;
        if !held.linked && usize::try_from(held.links).unwrap_or(usize::MAX) >= MAX_LINKS_PER_PERSON
        {
            return Err(EmberTroveError::Validation(TOO_MANY_LINKS.to_string()));
        }
        // The link is the one record of a line that names its company:
        // the line goes, and the position with it, onto the link unless
        // a title was given.
        let replaces = replaces_line(held.company.as_deref(), &names);
        let position = held
            .position
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let title = title.or(if replaces { position } else { None });
        sqlx::query(
            "INSERT INTO person_companies (person_id, company_id, owner_id, title) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (person_id, company_id) DO UPDATE SET title = EXCLUDED.title",
        )
        .bind(person.0)
        .bind(company.0)
        .bind(owner)
        .bind(title)
        .execute(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?;
        if replaces {
            sqlx::query(
                "UPDATE people SET company = NULL, position = NULL \
                 WHERE id = $1 AND owner_id = $2",
            )
            .bind(person.0)
            .bind(owner)
            .execute(&mut *tx)
            .await
            .map_err(write_failed(WHAT))?;
        }
        let links = person_links(&mut tx, owner, person).await?;
        tx.commit().await.map_err(write_failed(WHAT))?;
        Ok(links)
    }

    async fn remove(
        &self,
        owner: &str,
        person: PersonId,
        company: CompanyId,
    ) -> Result<(), EmberTroveError> {
        // One statement, and no person is written: taking a link away
        // puts nothing back on the person (it is its owner's own act).
        let done = sqlx::query(
            "DELETE FROM person_companies \
             WHERE person_id = $1 AND company_id = $2 AND owner_id = $3",
        )
        .bind(person.0)
        .bind(company.0)
        .bind(owner)
        .execute(&self.pool)
        .await
        .map_err(internal("remove a company link"))?;
        if done.rows_affected() == 0 {
            // No link, a foreign person, a foreign company: one answer.
            return Err(EmberTroveError::NotFound(LINK_NOT_FOUND.to_string()));
        }
        Ok(())
    }

    async fn suggestions(&self, owner: &str) -> Result<Vec<LineSuggestion>, EmberTroveError> {
        // One snapshot for both reads, so a line and the company made
        // from it a moment ago are never both in the answer.
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(internal("read company suggestions"))?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(internal("read company suggestions"))?;
        let holders = line_holders(&mut tx, owner, false).await?;
        let companies: Vec<CompanySummary> = sqlx::query_as::<_, NamesRow>(AssertSqlSafe(format!(
            "SELECT {NAMES_COLS} FROM companies WHERE owner_id = $1"
        )))
        .bind(owner)
        .fetch_all(&mut *tx)
        .await
        .map_err(internal("read company suggestions"))?
        .into_iter()
        .map(CompanySummary::from)
        .collect();
        tx.commit()
            .await
            .map_err(internal("read company suggestions"))?;
        Ok(suggestions(&holders, &companies))
    }

    async fn link_line(
        &self,
        owner: &str,
        line: &str,
        company: Option<CompanyId>,
    ) -> Result<LinkedLine, EmberTroveError> {
        const WHAT: &str = "link a company line";
        let key = name_key(line);
        let mut tx = self.pool.begin().await.map_err(write_failed(WHAT))?;
        begin_write(&mut tx, owner, WHAT).await?;
        // An existing company first (lock order); a new one is made
        // below, once it is known that someone carries the line.
        let existing = match company {
            Some(id) => Some(hold_company(&mut tx, owner, id, WHAT).await?),
            None => None,
        };
        lock_people_table(&mut tx, WHAT).await?;
        // Every person of the owner's who has a line, held: who carries
        // *this* line is decided here, from the rows as they are now.
        let carriers: Vec<Uuid> = line_holders(&mut tx, owner, true)
            .await?
            .into_iter()
            .filter(|h| name_key(&h.line) == key)
            .map(|h| h.id.0)
            .collect();
        if carriers.is_empty() {
            return Err(EmberTroveError::Validation(NOBODY_HAS_THE_LINE.to_string()));
        }
        let company = match existing {
            Some(c) => CompanyRef {
                id: c.id,
                name: c.name,
            },
            None => create_named(&mut tx, owner, line).await?,
        };
        // A person at the limit is left as they are, line and all: they
        // stay a suggestion. One who has the link already keeps its
        // title if it has one.
        let linked: Vec<Uuid> = sqlx::query_scalar(
            "INSERT INTO person_companies (person_id, company_id, owner_id, title) \
             SELECT p.id, $2, $1, NULLIF(btrim(p.position), '') FROM people p \
             WHERE p.id = ANY($3) AND p.owner_id = $1 \
               AND ((SELECT count(*) FROM person_companies l WHERE l.person_id = p.id) < $4 \
                    OR EXISTS (SELECT 1 FROM person_companies l \
                               WHERE l.person_id = p.id AND l.company_id = $2)) \
             ON CONFLICT (person_id, company_id) DO UPDATE \
                 SET title = COALESCE(person_companies.title, EXCLUDED.title) \
             RETURNING person_id",
        )
        .bind(owner)
        .bind(company.id.0)
        .bind(&carriers)
        .bind(i64::try_from(MAX_LINKS_PER_PERSON).unwrap_or(i64::MAX))
        .fetch_all(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?;
        sqlx::query(
            "UPDATE people SET company = NULL, position = NULL \
             WHERE id = ANY($1) AND owner_id = $2",
        )
        .bind(&linked)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?;
        tx.commit().await.map_err(write_failed(WHAT))?;
        Ok(LinkedLine {
            company,
            linked: u32::try_from(linked.len()).unwrap_or(u32::MAX),
        })
    }

    async fn list_all(&self) -> Result<Vec<LinkRecord>, EmberTroveError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(internal("list all company links"))?;
        list_all_on(&mut conn).await
    }
}

/// The owner's people who have a company line, in id order. With `hold`,
/// their rows are kept until the transaction ends.
async fn line_holders(
    conn: &mut PgConnection,
    owner: &str,
    hold: bool,
) -> Result<Vec<LineHolder>, EmberTroveError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        display_name: String,
        company: String,
    }
    let for_update = if hold { " FOR UPDATE" } else { "" };
    let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
        "SELECT id, display_name, company FROM people \
         WHERE owner_id = $1 AND company IS NOT NULL ORDER BY id{for_update}"
    )))
    .bind(owner)
    .fetch_all(conn)
    .await
    .map_err(write_failed("read company lines"))?;
    Ok(rows
        .into_iter()
        .map(|r| LineHolder {
            id: PersonId(r.id),
            display_name: r.display_name,
            line: r.company,
        })
        .collect())
}

/// A new company of the owner's with nothing but a name: the line, as
/// the company rules make it. `Validation` when the name is not one a
/// company can have, or the account holds as many as it can.
async fn create_named(
    conn: &mut PgConnection,
    owner: &str,
    line: &str,
) -> Result<CompanyRef, EmberTroveError> {
    let input = common::company::normalize(CompanyInput {
        name: line.to_string(),
        ..CompanyInput::default()
    })
    // A field and a limit, never the line.
    .map_err(|e| EmberTroveError::Validation(e.to_string()))?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO companies (owner_id, name) \
         SELECT $1, $2 WHERE (SELECT count(*) FROM companies WHERE owner_id = $1) < $3 \
         RETURNING id",
    )
    .bind(owner)
    .bind(&input.name)
    .bind(MAX_COMPANIES)
    .fetch_optional(conn)
    .await
    .map_err(write_failed("create a company from a line"))?;
    id.map(|id| CompanyRef {
        id: CompanyId(id),
        name: input.name,
    })
    .ok_or_else(|| EmberTroveError::Validation(TOO_MANY_COMPANIES.to_string()))
}
