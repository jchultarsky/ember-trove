//! Companies (S10a, #368; ONTOLOGY §8).
//!
//! SECURITY: every query is scoped to `owner_id = $owner`, with no admin
//! bypass: a company is its owner's alone (§14). The owner is a `&str`,
//! never an `Option`, so no caller can ask for "everyone's". Only
//! [`list_all_on`] (the backup) crosses accounts. Every value is a bind
//! parameter, and no field of a company is ever logged.

use async_trait::async_trait;
use common::when::Timestamp;
use common::{
    EmberTroveError,
    company::{
        Company, CompanyInput, CompanyRef, CompanySummary, KeyLink, MAX_COMPANIES,
        TOO_MANY_COMPANIES, domain_key,
    },
    id::CompanyId,
    person::ContactPoint,
};
use sqlx::{AssertSqlSafe, PgPool, types::Json};
use uuid::Uuid;

/// At most this many other companies are named in a domain warning.
const SAME_DOMAIN_SHOWN: i64 = 20;

#[async_trait]
pub trait CompanyRepo: Send + Sync {
    /// All of the owner's companies, by name, as cards.
    async fn list(&self, owner: &str) -> Result<Vec<CompanySummary>, EmberTroveError>;
    /// NotFound unless `owner` owns it: another account's id reads
    /// exactly like a missing one.
    async fn get(&self, owner: &str, id: CompanyId) -> Result<Company, EmberTroveError>;
    /// `Validation` when the account already holds
    /// [`MAX_COMPANIES`](common::company::MAX_COMPANIES).
    async fn create(&self, owner: &str, input: &CompanyInput) -> Result<Company, EmberTroveError>;
    /// Replace the fields, if the company is still at the version the
    /// sender read (`expected`): else `PreconditionFailed` and nothing is
    /// written. NotFound unless `owner` owns `id`, whatever the version.
    async fn update(
        &self,
        owner: &str,
        id: CompanyId,
        input: &CompanyInput,
        expected: Timestamp,
    ) -> Result<Company, EmberTroveError>;
    /// Deletes it and its links. Each person linked to it who has no
    /// company line gets its name back as one (S10b). `AlreadyExists`
    /// (409) when a lock is not had in time: try again.
    async fn delete(&self, owner: &str, id: CompanyId) -> Result<(), EmberTroveError>;
    /// The owner's companies whose website has the domain `key`
    /// (`common::company::domain_key`), without `exclude`. For the
    /// duplicate **warning** (§8.1): nothing is ever refused for it.
    async fn same_domain(
        &self,
        owner: &str,
        key: &str,
        exclude: Option<CompanyId>,
    ) -> Result<Vec<CompanyRef>, EmberTroveError>;
    /// Everything, for a full (admin) backup.
    async fn list_all(&self) -> Result<Vec<Company>, EmberTroveError>;
}

pub struct PgCompanyRepo {
    pool: PgPool,
}

impl PgCompanyRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct CompanyRow {
    id: Uuid,
    owner_id: String,
    name: String,
    legal_name: Option<String>,
    alternate_names: Json<Vec<String>>,
    website: Option<String>,
    industry: Option<String>,
    description: Option<String>,
    emails: Json<Vec<ContactPoint>>,
    phones: Json<Vec<ContactPoint>>,
    addresses: Json<Vec<ContactPoint>>,
    time_zone: Option<String>,
    key_links: Json<Vec<KeyLink>>,
    body: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl From<CompanyRow> for Company {
    fn from(r: CompanyRow) -> Self {
        Company {
            id: CompanyId(r.id),
            owner_id: r.owner_id,
            name: r.name,
            legal_name: r.legal_name,
            alternate_names: r.alternate_names.0,
            website: r.website,
            industry: r.industry,
            description: r.description,
            emails: r.emails.0,
            phones: r.phones.0,
            addresses: r.addresses.0,
            time_zone: r.time_zone,
            key_links: r.key_links.0,
            body: r.body,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// Every column a [`CompanyRow`] reads. `domain_key` is not one: it is
/// derived from the website and only ever compared.
const COMPANY_COLS: &str = "id, owner_id, name, legal_name, alternate_names, website, industry, \
     description, emails, phones, addresses, time_zone, key_links, body, created_at, updated_at";

/// SECURITY: the driver's error is formatted with `Display`, which is the
/// message alone. Never `{e:?}` or the error's detail: a detail can quote
/// a row.
fn internal(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| EmberTroveError::Internal(format!("{what} failed: {e}"))
}

/// Names no id: the message is the same for a missing company and for
/// another account's.
fn not_found() -> EmberTroveError {
    EmberTroveError::NotFound("company not found".to_string())
}

/// What a save is told when the company is no longer at the version the
/// sender read.
pub(crate) const COMPANY_CHANGED: &str =
    "this company changed since you opened it: reload to see how it is now";

/// The domain of a company's website, as stored beside it.
fn stored_domain(website: Option<&str>) -> Option<String> {
    website.and_then(domain_key)
}

/// Every company, all owners. A free function so the backup can run it on
/// its one snapshot transaction (`backup::read_snapshot`).
pub(crate) async fn list_all_on(
    conn: &mut sqlx::PgConnection,
) -> Result<Vec<Company>, EmberTroveError> {
    let rows = sqlx::query_as::<_, CompanyRow>(AssertSqlSafe(format!(
        "SELECT {COMPANY_COLS} FROM companies ORDER BY created_at, id"
    )))
    .fetch_all(conn)
    .await
    .map_err(internal("list all companies"))?;
    Ok(rows.into_iter().map(Company::from).collect())
}

/// Put one of an archive's companies back, as stored: its id, owner and
/// times are the archive's. The caller passes it through
/// [`Company::restorable`] first. The domain is worked out here again,
/// never read from an archive.
pub(crate) async fn insert_restored_on(
    conn: &mut sqlx::PgConnection,
    c: &Company,
) -> Result<(), EmberTroveError> {
    sqlx::query(
        r#"
        INSERT INTO companies
            (id, owner_id, name, legal_name, alternate_names, website, domain_key, industry,
             description, emails, phones, addresses, time_zone, key_links, body,
             created_at, updated_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
        ON CONFLICT (id) DO NOTHING
        "#,
    )
    .bind(c.id.0)
    .bind(&c.owner_id)
    .bind(&c.name)
    .bind(&c.legal_name)
    .bind(Json(&c.alternate_names))
    .bind(&c.website)
    .bind(stored_domain(c.website.as_deref()))
    .bind(&c.industry)
    .bind(&c.description)
    .bind(Json(&c.emails))
    .bind(Json(&c.phones))
    .bind(Json(&c.addresses))
    .bind(&c.time_zone)
    .bind(Json(&c.key_links))
    .bind(&c.body)
    .bind(c.created_at)
    .bind(c.updated_at)
    .execute(conn)
    .await
    // The driver's message alone, and only the constraint's name: never
    // a detail, which can quote the row.
    .map_err(internal("insert company"))?;
    Ok(())
}

#[async_trait]
impl CompanyRepo for PgCompanyRepo {
    async fn list(&self, owner: &str) -> Result<Vec<CompanySummary>, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            name: String,
            legal_name: Option<String>,
            alternate_names: Json<Vec<String>>,
            industry: Option<String>,
            website: Option<String>,
            description: Option<String>,
            updated_at: Timestamp,
        }
        let rows = sqlx::query_as::<_, Row>(
            "SELECT id, name, legal_name, alternate_names, industry, website, description, \
             updated_at FROM companies WHERE owner_id = $1 ORDER BY lower(name), id",
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("list companies"))?;
        Ok(rows
            .into_iter()
            .map(|r| CompanySummary {
                id: CompanyId(r.id),
                name: r.name,
                legal_name: r.legal_name,
                alternate_names: r.alternate_names.0,
                industry: r.industry,
                website: r.website,
                description: r.description,
                updated_at: r.updated_at,
            })
            .collect())
    }

    async fn get(&self, owner: &str, id: CompanyId) -> Result<Company, EmberTroveError> {
        sqlx::query_as::<_, CompanyRow>(AssertSqlSafe(format!(
            "SELECT {COMPANY_COLS} FROM companies WHERE id = $1 AND owner_id = $2"
        )))
        .bind(id.0)
        .bind(owner)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("get company"))?
        .map(Company::from)
        .ok_or_else(not_found)
    }

    async fn create(&self, owner: &str, c: &CompanyInput) -> Result<Company, EmberTroveError> {
        // The bound is checked in the statement that writes. Two creates
        // at once can both pass at the last free place, so an account can
        // end a few over: it bounds the list's answer, it is not a quota.
        let row = sqlx::query_as::<_, CompanyRow>(AssertSqlSafe(format!(
            r#"
            INSERT INTO companies
                (owner_id, name, legal_name, alternate_names, website, domain_key, industry,
                 description, emails, phones, addresses, time_zone, key_links, body)
            SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14
            WHERE (SELECT count(*) FROM companies WHERE owner_id = $1) < $15
            RETURNING {COMPANY_COLS}
            "#
        )))
        .bind(owner)
        .bind(&c.name)
        .bind(&c.legal_name)
        .bind(Json(&c.alternate_names))
        .bind(&c.website)
        .bind(stored_domain(c.website.as_deref()))
        .bind(&c.industry)
        .bind(&c.description)
        .bind(Json(&c.emails))
        .bind(Json(&c.phones))
        .bind(Json(&c.addresses))
        .bind(&c.time_zone)
        .bind(Json(&c.key_links))
        .bind(&c.body)
        .bind(MAX_COMPANIES)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("create company"))?;
        row.map(Company::from)
            .ok_or_else(|| EmberTroveError::Validation(TOO_MANY_COMPANIES.to_string()))
    }

    async fn update(
        &self,
        owner: &str,
        id: CompanyId,
        c: &CompanyInput,
        expected: Timestamp,
    ) -> Result<Company, EmberTroveError> {
        // The version is checked in the statement that writes, so no save
        // can slip in between a check and the write: of two saves made
        // from one version, the second finds the row moved on.
        let saved = sqlx::query_as::<_, CompanyRow>(AssertSqlSafe(format!(
            r#"
            UPDATE companies SET
                name = $3, legal_name = $4, alternate_names = $5, website = $6,
                domain_key = $7, industry = $8, description = $9, emails = $10,
                phones = $11, addresses = $12, time_zone = $13, key_links = $14, body = $15
            WHERE id = $1 AND owner_id = $2 AND updated_at = $16
            RETURNING {COMPANY_COLS}
            "#
        )))
        .bind(id.0)
        .bind(owner)
        .bind(&c.name)
        .bind(&c.legal_name)
        .bind(Json(&c.alternate_names))
        .bind(&c.website)
        .bind(stored_domain(c.website.as_deref()))
        .bind(&c.industry)
        .bind(&c.description)
        .bind(Json(&c.emails))
        .bind(Json(&c.phones))
        .bind(Json(&c.addresses))
        .bind(&c.time_zone)
        .bind(Json(&c.key_links))
        .bind(&c.body)
        .bind(expected)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("update company"))?;
        match saved {
            Some(row) => Ok(row.into()),
            // No row: not the owner's (or not there), or not at that
            // version. The two are told apart only for the owner: for
            // anyone else `get` answers NotFound.
            None => {
                self.get(owner, id).await?;
                Err(EmberTroveError::PreconditionFailed(
                    COMPANY_CHANGED.to_string(),
                ))
            }
        }
    }

    async fn delete(&self, owner: &str, id: CompanyId) -> Result<(), EmberTroveError> {
        use super::company_link::{begin_write, lock_people_table, write_failed};
        const WHAT: &str = "delete company";
        // S10b: the people linked to it get its name back as their
        // company line, where they have none (owner decision,
        // 2026-11-29), so that deleting a company does not lose who was
        // there. The lock order is `repo::company_link`'s: the keys, the
        // company's row, then the people, in id order.
        //
        // READ COMMITTED (the pool's default): `people` is written.
        let mut tx = self.pool.begin().await.map_err(write_failed(WHAT))?;
        begin_write(&mut tx, owner, WHAT).await?;
        // Held for the whole delete: a link made meanwhile waits for it
        // (`hold_company`) and then finds no company.
        let name: Option<String> = sqlx::query_scalar(
            "SELECT name FROM companies WHERE id = $1 AND owner_id = $2 FOR UPDATE",
        )
        .bind(id.0)
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?;
        let Some(name) = name else {
            return Err(not_found());
        };
        lock_people_table(&mut tx, WHAT).await?;
        // Every person it is linked to, held in id order before any is
        // written (`.claude/rules/api.md`: a transaction that writes
        // several people).
        sqlx::query(
            "SELECT 1 FROM people p \
             WHERE p.owner_id = $2 \
               AND EXISTS (SELECT 1 FROM person_companies l \
                           WHERE l.person_id = p.id AND l.company_id = $1) \
             ORDER BY p.id FOR UPDATE OF p",
        )
        .bind(id.0)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?;
        // The name, and their title there where they have no position.
        // A person who has a line of their own keeps it.
        sqlx::query(
            "UPDATE people p SET company = $3, \
                    position = COALESCE(NULLIF(btrim(p.position), ''), l.title) \
             FROM person_companies l \
             WHERE l.person_id = p.id AND l.company_id = $1 AND p.owner_id = $2 \
               AND NULLIF(btrim(COALESCE(p.company, '')), '') IS NULL",
        )
        .bind(id.0)
        .bind(owner)
        .bind(&name)
        .execute(&mut *tx)
        .await
        .map_err(write_failed(WHAT))?;
        // The links go with it (the cascade).
        sqlx::query("DELETE FROM companies WHERE id = $1 AND owner_id = $2")
            .bind(id.0)
            .bind(owner)
            .execute(&mut *tx)
            .await
            .map_err(write_failed(WHAT))?;
        tx.commit().await.map_err(write_failed(WHAT))?;
        Ok(())
    }

    async fn same_domain(
        &self,
        owner: &str,
        key: &str,
        exclude: Option<CompanyId>,
    ) -> Result<Vec<CompanyRef>, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            name: String,
        }
        // `exclude` only ever leaves a row of the owner's out: another
        // account's id matches none of them, so it changes nothing.
        let rows = sqlx::query_as::<_, Row>(
            "SELECT id, name FROM companies \
             WHERE owner_id = $1 AND domain_key = $2 AND ($3::uuid IS NULL OR id <> $3) \
             ORDER BY lower(name), id LIMIT $4",
        )
        .bind(owner)
        .bind(key)
        .bind(exclude.map(|id| id.0))
        .bind(SAME_DOMAIN_SHOWN)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("read companies at a domain"))?;
        Ok(rows
            .into_iter()
            .map(|r| CompanyRef {
                id: CompanyId(r.id),
                name: r.name,
            })
            .collect())
    }

    async fn list_all(&self) -> Result<Vec<Company>, EmberTroveError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(internal("list all companies"))?;
        list_all_on(&mut conn).await
    }
}
