//! An account's own vaults (#417, part B): `vault_providers`.
//!
//! SECURITY: owner only, no admin bypass. Every statement binds the owner
//! (`&str`, never an `Option`); the routes pass `&claims.sub`. Another
//! account's id is the same "not found" as a missing one. A vault's address
//! is never written to a log or an error: a driver's message is dropped.
//!
//! Every write takes the account's advisory lock first
//! (`ember.vaults.<owner>`) and checks the new vault against the account's
//! vaults as read under it (`common::vault::checked_vault`): two saves at
//! once can't give two vaults one word.

use async_trait::async_trait;
use common::{
    EmberTroveError,
    vault::{UserVault, VaultInput, VaultRecord, checked_vault},
    when::Timestamp,
};
use sqlx::{AssertSqlSafe, PgConnection, PgPool};
use uuid::Uuid;

#[async_trait]
pub trait VaultRepo: Send + Sync {
    /// The owner's vaults, oldest first.
    async fn list(&self, owner: &str) -> Result<Vec<UserVault>, EmberTroveError>;

    /// A new vault of the owner's. 422 for a vault the rules refuse.
    async fn create(&self, owner: &str, input: &VaultInput) -> Result<UserVault, EmberTroveError>;

    /// The owner's vault `id`, renamed or re-addressed; its slug stays.
    /// `input.expected_updated_at` is required (422 without it) and must
    /// be the stored one (412). 404 for a vault that is not the owner's.
    async fn update(
        &self,
        owner: &str,
        id: Uuid,
        input: &VaultInput,
    ) -> Result<UserVault, EmberTroveError>;

    /// Deletes the owner's vault `id`. The texts that name it are left
    /// alone. 404 for a vault that is not the owner's.
    async fn delete(&self, owner: &str, id: Uuid) -> Result<(), EmberTroveError>;
}

pub struct PgVaultRepo {
    pool: PgPool,
}

impl PgVaultRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// The error for a statement that failed. The driver's message is dropped:
/// a failed write can quote the address.
fn failed(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |_| EmberTroveError::Internal(format!("{what} failed"))
}

fn not_found() -> EmberTroveError {
    EmberTroveError::NotFound("vault not found".to_string())
}

const COLS: &str = "id, slug, name, url, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    slug: String,
    name: String,
    url: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl From<Row> for UserVault {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            slug: r.slug,
            name: r.name,
            url: r.url,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// The owner's vaults, oldest first, on `conn`: Data health and the export
/// read the reader's registry with it.
pub async fn list_on(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<Vec<UserVault>, EmberTroveError> {
    let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
        "SELECT {COLS} FROM vault_providers WHERE owner_id = $1 ORDER BY created_at, id"
    )))
    .bind(owner)
    .fetch_all(&mut *conn)
    .await
    .map_err(failed("read the vaults"))?;
    Ok(rows.into_iter().map(UserVault::from).collect())
}

#[derive(sqlx::FromRow)]
struct RecordRow {
    owner_id: String,
    #[sqlx(flatten)]
    row: Row,
}

/// Every account's vaults, on `conn`: the backup (in its snapshot) and the
/// admin's Data health counts. Crosses accounts: nothing else may call it.
pub async fn list_all_on(conn: &mut PgConnection) -> Result<Vec<VaultRecord>, EmberTroveError> {
    let rows = sqlx::query_as::<_, RecordRow>(AssertSqlSafe(format!(
        "SELECT owner_id, {COLS} FROM vault_providers ORDER BY owner_id, created_at, id"
    )))
    .fetch_all(&mut *conn)
    .await
    .map_err(failed("read every vault"))?;
    Ok(rows
        .into_iter()
        .map(|r| VaultRecord {
            owner_id: r.owner_id,
            vault: r.row.into(),
        })
        .collect())
}

/// A restore's vault, as the archive has it (`common::vault::restorable`
/// has let it through).
pub async fn insert_restored_on(
    conn: &mut PgConnection,
    record: &VaultRecord,
) -> Result<(), EmberTroveError> {
    let v = &record.vault;
    sqlx::query(
        "INSERT INTO vault_providers (id, owner_id, slug, name, url, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(v.id)
    .bind(&record.owner_id)
    .bind(&v.slug)
    .bind(&v.name)
    .bind(&v.url)
    .bind(v.created_at)
    .bind(v.updated_at)
    .execute(&mut *conn)
    .await
    .map_err(failed("restore a vault"))?;
    Ok(())
}

/// Opens a write: the account's lock, then its vaults as they are.
async fn begin_write(
    pool: &PgPool,
    owner: &str,
) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, Vec<UserVault>), EmberTroveError> {
    let mut tx = pool.begin().await.map_err(failed("begin a vault write"))?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(failed("set the lock timeout"))?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ember.vaults.' || $1))")
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(|_| {
            EmberTroveError::AlreadyExists("vaults are being changed: try again".into())
        })?;
    let own = list_on(&mut tx, owner).await?;
    Ok((tx, own))
}

fn refused(e: common::vault::VaultError) -> EmberTroveError {
    EmberTroveError::Validation(e.to_string())
}

#[async_trait]
impl VaultRepo for PgVaultRepo {
    async fn list(&self, owner: &str) -> Result<Vec<UserVault>, EmberTroveError> {
        let mut conn = self.pool.acquire().await.map_err(failed("connect"))?;
        list_on(&mut conn, owner).await
    }

    async fn create(&self, owner: &str, input: &VaultInput) -> Result<UserVault, EmberTroveError> {
        let (mut tx, own) = begin_write(&self.pool, owner).await?;
        let vault = checked_vault(input, &own, None).map_err(refused)?;
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "INSERT INTO vault_providers (id, owner_id, slug, name, url) \
             VALUES ($1, $2, $3, $4, $5) RETURNING {COLS}"
        )))
        .bind(Uuid::new_v4())
        .bind(owner)
        .bind(&vault.slug)
        .bind(&vault.name)
        .bind(&vault.url)
        .fetch_one(&mut *tx)
        .await
        .map_err(failed("add a vault"))?;
        tx.commit().await.map_err(failed("add a vault"))?;
        Ok(row.into())
    }

    async fn update(
        &self,
        owner: &str,
        id: Uuid,
        input: &VaultInput,
    ) -> Result<UserVault, EmberTroveError> {
        let Some(expected) = input.expected_updated_at else {
            return Err(EmberTroveError::Validation(
                "A vault's save must say which version it changes.".into(),
            ));
        };
        let (mut tx, own) = begin_write(&self.pool, owner).await?;
        let Some(stored) = own.iter().find(|v| v.id == id) else {
            return Err(not_found());
        };
        if stored.updated_at != expected {
            return Err(EmberTroveError::PreconditionFailed(
                "the vault changed since it was read".into(),
            ));
        }
        let vault = checked_vault(input, &own, Some(id)).map_err(refused)?;
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "UPDATE vault_providers SET name = $3, url = $4, updated_at = clock_timestamp() \
             WHERE id = $1 AND owner_id = $2 RETURNING {COLS}"
        )))
        .bind(id)
        .bind(owner)
        .bind(&vault.name)
        .bind(&vault.url)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed("save a vault"))?
        .ok_or_else(not_found)?;
        tx.commit().await.map_err(failed("save a vault"))?;
        Ok(row.into())
    }

    async fn delete(&self, owner: &str, id: Uuid) -> Result<(), EmberTroveError> {
        let done = sqlx::query("DELETE FROM vault_providers WHERE id = $1 AND owner_id = $2")
            .bind(id)
            .bind(owner)
            .execute(&self.pool)
            .await
            .map_err(failed("delete a vault"))?;
        if done.rows_affected() == 0 {
            return Err(not_found());
        }
        Ok(())
    }
}
