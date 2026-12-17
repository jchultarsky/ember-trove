//! A company's account numbers (S10c, #376; ONTOLOGY §8.1, §14).
//!
//! SECURITY:
//! - Every statement is scoped to `owner_id = $owner`, with no admin
//!   bypass. The owner is a `&str`, never an `Option`. Only
//!   [`list_all_on`] (the backup) and the key rotation's three
//!   (`count_by_key`, `sealed_under`, `reseal`; a server command, never a
//!   route) cross accounts.
//! - **This module never holds a number.** It is given and gives back
//!   the bytes the route sealed with the data key
//!   (`crate::data_key`): `Sealed`. Nothing here can log one.
//! - The key that ties a row to its company names the company by id
//!   **and owner**, so no writer can hang one account's number on
//!   another's company.
//! - A failed statement is reported with sqlx's `Display` only.
//!
//! No lock order of its own: a write touches one row here and holds a
//! key share on its company (the foreign key). A company deleted, purged
//! or replaced by a restore meanwhile fails that key, which reads as
//! "company not found".

use async_trait::async_trait;
use common::when::Timestamp;
use common::{
    EmberTroveError,
    company_account::{
        AccountRecord, MAX_ACCOUNTS_PER_COMPANY, TOO_MANY, sealed_from_hex, sealed_to_hex,
    },
    id::{CompanyAccountId, CompanyId},
};
use sqlx::{AssertSqlSafe, PgConnection, PgPool};
use uuid::Uuid;

use super::node::sqlstate;

const FOREIGN_KEY_VIOLATION: &str = "23503";

pub(crate) const COMPANY_NOT_FOUND: &str = "company not found";
pub(crate) const ACCOUNT_NOT_FOUND: &str = "account number not found";

/// A number as it is stored: the ciphertext and which key made it.
#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    pub bytes: Vec<u8>,
    pub key_fingerprint: i32,
}

/// Its length and its key, never its bytes: they are ciphertext, and
/// still nothing for a log.
impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealed")
            .field("len", &self.bytes.len())
            .field("key_fingerprint", &self.key_fingerprint)
            .finish()
    }
}

/// A stored row without its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: CompanyAccountId,
    pub label: String,
    pub key_fingerprint: i32,
    pub updated_at: Timestamp,
}

#[async_trait]
pub trait CompanyAccountRepo: Send + Sync {
    /// A company's rows, oldest first, without their numbers. NotFound
    /// unless `owner` owns the company: another account's id reads
    /// exactly like a missing one.
    async fn list(
        &self,
        owner: &str,
        company: CompanyId,
    ) -> Result<Vec<AccountRow>, EmberTroveError>;
    /// Store a new one under the id the route sealed it for. NotFound
    /// unless `owner` owns the company; `Validation` when the company is
    /// full.
    async fn create(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
        label: &str,
        number: &Sealed,
    ) -> Result<AccountRow, EmberTroveError>;
    /// Set the label, and the number when one is given. NotFound unless
    /// it is a row of that company of the owner's.
    async fn update(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
        label: &str,
        number: Option<&Sealed>,
    ) -> Result<AccountRow, EmberTroveError>;
    /// The stored bytes of one, to open. NotFound as for `update`.
    async fn sealed(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
    ) -> Result<Sealed, EmberTroveError>;
    /// NotFound as for `update`.
    async fn remove(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
    ) -> Result<(), EmberTroveError>;
    /// Everything, for a full (admin) backup: ciphertext only.
    async fn list_all(&self) -> Result<Vec<AccountRecord>, EmberTroveError>;
}

pub struct PgCompanyAccountRepo {
    pool: PgPool,
}

impl PgCompanyAccountRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn internal(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| EmberTroveError::Internal(format!("{what} failed: {e}"))
}

fn company_missing() -> EmberTroveError {
    EmberTroveError::NotFound(COMPANY_NOT_FOUND.to_string())
}

fn account_missing() -> EmberTroveError {
    EmberTroveError::NotFound(ACCOUNT_NOT_FOUND.to_string())
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    label: String,
    key_fingerprint: i32,
    updated_at: Timestamp,
}

impl From<Row> for AccountRow {
    fn from(r: Row) -> Self {
        AccountRow {
            id: CompanyAccountId(r.id),
            label: r.label,
            key_fingerprint: r.key_fingerprint,
            updated_at: r.updated_at,
        }
    }
}

const ROW: &str = "id, label, key_fingerprint, updated_at";

/// Whether the company is the owner's.
async fn owns_company(
    conn: &mut PgConnection,
    owner: &str,
    company: CompanyId,
    what: &'static str,
) -> Result<bool, EmberTroveError> {
    let theirs: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM companies WHERE id = $1 AND owner_id = $2")
            .bind(company.0)
            .bind(owner)
            .fetch_optional(conn)
            .await
            .map_err(internal(what))?;
    Ok(theirs.is_some())
}

/// Every account number, all owners, as stored. A free function so the
/// backup can run it on its one snapshot transaction
/// (`backup::read_snapshot`).
pub(crate) async fn list_all_on(
    conn: &mut PgConnection,
) -> Result<Vec<AccountRecord>, EmberTroveError> {
    #[derive(sqlx::FromRow)]
    struct Full {
        id: Uuid,
        company_id: Uuid,
        owner_id: String,
        label: String,
        number: Vec<u8>,
        key_fingerprint: i32,
        created_at: Timestamp,
        updated_at: Timestamp,
    }
    let rows = sqlx::query_as::<_, Full>(
        "SELECT id, company_id, owner_id, label, number, key_fingerprint, created_at, updated_at \
         FROM company_accounts ORDER BY created_at, id",
    )
    .fetch_all(conn)
    .await
    .map_err(internal("list all account numbers"))?;
    Ok(rows
        .into_iter()
        .map(|r| AccountRecord {
            id: CompanyAccountId(r.id),
            company_id: CompanyId(r.company_id),
            owner_id: r.owner_id,
            label: r.label,
            number: sealed_to_hex(&r.number),
            key_fingerprint: r.key_fingerprint,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
        .collect())
}

/// A stored number as the key rotation reads it: what it is sealed for,
/// and the bytes. Never a number in the clear.
#[derive(Debug, Clone)]
pub struct StoredNumber {
    pub id: CompanyAccountId,
    pub company_id: CompanyId,
    pub owner_id: String,
    pub sealed: Sealed,
}

/// How many rows each key made, by fingerprint (the rotation's status).
pub(crate) async fn count_by_key(pool: &PgPool) -> Result<Vec<(i32, i64)>, EmberTroveError> {
    sqlx::query_as(
        "SELECT key_fingerprint, count(*) FROM company_accounts \
         GROUP BY key_fingerprint ORDER BY key_fingerprint",
    )
    .fetch_all(pool)
    .await
    .map_err(internal("count account numbers by key"))
}

/// Every row the key with `fingerprint` made, in every account.
pub(crate) async fn sealed_under(
    pool: &PgPool,
    fingerprint: i32,
) -> Result<Vec<StoredNumber>, EmberTroveError> {
    let rows: Vec<(Uuid, Uuid, String, Vec<u8>, i32)> = sqlx::query_as(
        "SELECT id, company_id, owner_id, number, key_fingerprint FROM company_accounts \
         WHERE key_fingerprint = $1 ORDER BY id",
    )
    .bind(fingerprint)
    .fetch_all(pool)
    .await
    .map_err(internal("read account numbers to re-encrypt"))?;
    Ok(rows
        .into_iter()
        .map(
            |(id, company_id, owner_id, bytes, key_fingerprint)| StoredNumber {
                id: CompanyAccountId(id),
                company_id: CompanyId(company_id),
                owner_id,
                sealed: Sealed {
                    bytes,
                    key_fingerprint,
                },
            },
        )
        .collect())
}

/// Replace a row's number with `new`, only if it still holds `old`
/// exactly: a number changed or removed since it was read is left to
/// that change. `updated_at` stays: re-encrypting is not an edit.
/// Whether the row was written.
pub(crate) async fn reseal(
    pool: &PgPool,
    old: &StoredNumber,
    new: &Sealed,
) -> Result<bool, EmberTroveError> {
    // The row as read, place included: `new` was sealed for this company
    // and owner (the associated data), so a row whose place changed since
    // (a restore in between) is left alone, as a changed number is.
    let done = sqlx::query(
        "UPDATE company_accounts SET number = $4, key_fingerprint = $5 \
         WHERE id = $1 AND key_fingerprint = $2 AND number = $3 \
           AND company_id = $6 AND owner_id = $7",
    )
    .bind(old.id.0)
    .bind(old.sealed.key_fingerprint)
    .bind(old.sealed.bytes.as_slice())
    .bind(new.bytes.as_slice())
    .bind(new.key_fingerprint)
    .bind(old.company_id.0)
    .bind(&old.owner_id)
    .execute(pool)
    .await
    .map_err(internal("re-encrypt an account number"))?;
    Ok(done.rows_affected() == 1)
}

/// Put one of an archive's account numbers back, as stored. The caller
/// passes the list through `common::company_account::restorable` first;
/// the foreign key refuses what that let through wrongly.
pub(crate) async fn insert_restored_on(
    conn: &mut PgConnection,
    r: &AccountRecord,
) -> Result<(), EmberTroveError> {
    let Some(bytes) = sealed_from_hex(&r.number) else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO company_accounts \
             (id, company_id, owner_id, label, number, key_fingerprint, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (id) DO NOTHING",
    )
    .bind(r.id.0)
    .bind(r.company_id.0)
    .bind(&r.owner_id)
    .bind(&r.label)
    .bind(bytes)
    .bind(r.key_fingerprint)
    .bind(r.created_at)
    .bind(r.updated_at)
    .execute(conn)
    .await
    .map_err(internal("insert account number"))?;
    Ok(())
}

#[async_trait]
impl CompanyAccountRepo for PgCompanyAccountRepo {
    async fn list(
        &self,
        owner: &str,
        company: CompanyId,
    ) -> Result<Vec<AccountRow>, EmberTroveError> {
        const WHAT: &str = "list account numbers";
        let mut conn = self.pool.acquire().await.map_err(internal(WHAT))?;
        // Ownership first, so another account's id is a 404 and not an
        // empty list.
        if !owns_company(&mut conn, owner, company, WHAT).await? {
            return Err(company_missing());
        }
        let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "SELECT {ROW} FROM company_accounts \
             WHERE company_id = $1 AND owner_id = $2 ORDER BY created_at, id"
        )))
        .bind(company.0)
        .bind(owner)
        .fetch_all(&mut *conn)
        .await
        .map_err(internal(WHAT))?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn create(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
        label: &str,
        number: &Sealed,
    ) -> Result<AccountRow, EmberTroveError> {
        const WHAT: &str = "add account number";
        let mut conn = self.pool.acquire().await.map_err(internal(WHAT))?;
        if !owns_company(&mut conn, owner, company, WHAT).await? {
            return Err(company_missing());
        }
        // The limit is a bound on the list, not a quota: creates made at
        // once can each pass at the last place.
        let made = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "INSERT INTO company_accounts (id, company_id, owner_id, label, number, key_fingerprint) \
             SELECT $1, $2, $3, $4, $5, $6 \
             WHERE (SELECT count(*) FROM company_accounts \
                    WHERE company_id = $2 AND owner_id = $3) < $7 \
             RETURNING {ROW}"
        )))
        .bind(id.0)
        .bind(company.0)
        .bind(owner)
        .bind(label)
        .bind(&number.bytes)
        .bind(number.key_fingerprint)
        .bind(MAX_ACCOUNTS_PER_COMPANY as i64)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| match sqlstate(&e) {
            // The company went between the check and the insert.
            Some(FOREIGN_KEY_VIOLATION) => company_missing(),
            _ => internal(WHAT)(e),
        })?;
        made.map(Into::into)
            .ok_or_else(|| EmberTroveError::Validation(TOO_MANY.to_string()))
    }

    async fn update(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
        label: &str,
        number: Option<&Sealed>,
    ) -> Result<AccountRow, EmberTroveError> {
        const WHAT: &str = "change account number";
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "UPDATE company_accounts SET \
                 label = $4, \
                 number = COALESCE($5, number), \
                 key_fingerprint = COALESCE($6, key_fingerprint), \
                 updated_at = clock_timestamp() \
             WHERE id = $1 AND company_id = $2 AND owner_id = $3 \
             RETURNING {ROW}"
        )))
        .bind(id.0)
        .bind(company.0)
        .bind(owner)
        .bind(label)
        .bind(number.map(|n| n.bytes.as_slice()))
        .bind(number.map(|n| n.key_fingerprint))
        .fetch_optional(&self.pool)
        .await
        .map_err(internal(WHAT))?;
        row.map(Into::into).ok_or_else(account_missing)
    }

    async fn sealed(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
    ) -> Result<Sealed, EmberTroveError> {
        let row: Option<(Vec<u8>, i32)> = sqlx::query_as(
            "SELECT number, key_fingerprint FROM company_accounts \
             WHERE id = $1 AND company_id = $2 AND owner_id = $3",
        )
        .bind(id.0)
        .bind(company.0)
        .bind(owner)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("read account number"))?;
        row.map(|(bytes, key_fingerprint)| Sealed {
            bytes,
            key_fingerprint,
        })
        .ok_or_else(account_missing)
    }

    async fn remove(
        &self,
        owner: &str,
        company: CompanyId,
        id: CompanyAccountId,
    ) -> Result<(), EmberTroveError> {
        let done = sqlx::query(
            "DELETE FROM company_accounts WHERE id = $1 AND company_id = $2 AND owner_id = $3",
        )
        .bind(id.0)
        .bind(company.0)
        .bind(owner)
        .execute(&self.pool)
        .await
        .map_err(internal("remove account number"))?;
        if done.rows_affected() == 0 {
            return Err(account_missing());
        }
        Ok(())
    }

    async fn list_all(&self) -> Result<Vec<AccountRecord>, EmberTroveError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(internal("list all account numbers"))?;
        list_all_on(&mut conn).await
    }
}
