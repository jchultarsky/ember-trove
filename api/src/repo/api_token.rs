//! Personal API tokens (#412; `common::api_token`, migration 068).
//!
//! SECURITY: owner only, no admin bypass. Every statement of the trait but
//! [`ApiTokenRepo::authenticate`] and [`ApiTokenRepo::touch`] binds the
//! owner as `&str`; a foreign id reads like a missing one. The secret is
//! never here: only its SHA-256 (`token_hash`) and the display prefix.

use async_trait::async_trait;
use common::{
    EmberTroveError,
    api_token::{
        LAST_USED_EVERY_SECS, MAX_ACTIVE, NewToken, Scope, TokenStatus, TokenSummary, status_at,
    },
    when::Timestamp,
};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

/// What a request's token is, for the auth layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenAuth {
    pub id: Uuid,
    pub owner_id: String,
    /// The token's name, for the mark on what it writes.
    pub name: String,
    pub scopes: Vec<Scope>,
    pub expires_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
}

/// What a renewal found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renewed {
    /// The new token; the old one is revoked.
    Yes(Box<TokenSummary>),
    /// The old token was revoked: it is not renewed.
    Revoked,
    Missing,
}

/// What a delete found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    Yes,
    /// The token is still active: revoke it first.
    StillActive,
    Missing,
}

#[async_trait]
pub trait ApiTokenRepo: Send + Sync {
    /// Store a new token. Refused (422) when the account already has
    /// `MAX_ACTIVE` active tokens: a bound, checked in the insert.
    async fn create(
        &self,
        owner: &str,
        id: Uuid,
        new: &NewToken,
        prefix: &str,
        hash: &[u8; 32],
    ) -> Result<TokenSummary, EmberTroveError>;
    async fn list(&self, owner: &str) -> Result<Vec<TokenSummary>, EmberTroveError>;
    async fn get(&self, owner: &str, id: Uuid) -> Result<Option<TokenSummary>, EmberTroveError>;
    /// Revoke one token; a token already revoked keeps its first date.
    async fn revoke(&self, owner: &str, id: Uuid) -> Result<Option<TokenSummary>, EmberTroveError>;
    /// Revoke every token of the account that isn't already; returns how many.
    async fn revoke_all(&self, owner: &str) -> Result<u64, EmberTroveError>;
    /// Renew a token (#412): in one transaction, revoke `old` (active or
    /// expired, the caller's own) and store `new_id` with its name, note
    /// and scopes, a new secret's `prefix` and `hash`, living `days`.
    /// `scopes`, when given, replace the old token's (#481): the only way
    /// a token's scopes change, always with a new secret.
    #[allow(clippy::too_many_arguments)]
    async fn renew(
        &self,
        owner: &str,
        old: Uuid,
        new_id: Uuid,
        days: u16,
        scopes: Option<&[Scope]>,
        prefix: &str,
        hash: &[u8; 32],
    ) -> Result<Renewed, EmberTroveError>;
    /// Delete the record of a revoked or expired token.
    async fn delete(&self, owner: &str, id: Uuid) -> Result<Deleted, EmberTroveError>;
    /// The token whose secret hashes to `hash`, whatever its state.
    async fn authenticate(&self, hash: &[u8; 32]) -> Result<Option<TokenAuth>, EmberTroveError>;
    /// Record the last call, at most once a minute per token.
    async fn touch(&self, id: Uuid, route: &str, status: i32) -> Result<(), EmberTroveError>;
}

pub struct PgApiTokenRepo {
    pool: PgPool,
}

impl PgApiTokenRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db(what: &str) -> impl Fn(sqlx::Error) -> EmberTroveError + '_ {
    move |e| EmberTroveError::Internal(format!("api token {what} failed: {e}"))
}

const COLS: &str = "id, name, note, prefix, scopes, created_at, expires_at, revoked_at, \
                    last_used_at, last_used_route, last_used_status";

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    note: Option<String>,
    prefix: String,
    scopes: Vec<String>,
    created_at: Timestamp,
    expires_at: Timestamp,
    revoked_at: Option<Timestamp>,
    last_used_at: Option<Timestamp>,
    last_used_route: Option<String>,
    last_used_status: Option<i32>,
}

fn scopes_of(words: &[String]) -> Vec<Scope> {
    // A scope this build doesn't know grants nothing.
    words.iter().filter_map(|s| Scope::parse(s)).collect()
}

impl Row {
    fn summary(self, now: Timestamp) -> TokenSummary {
        TokenSummary {
            id: self.id,
            status: status_at(self.expires_at, self.revoked_at, now),
            name: self.name,
            note: self.note,
            prefix: self.prefix,
            scopes: scopes_of(&self.scopes),
            created_at: self.created_at,
            expires_at: self.expires_at,
            revoked_at: self.revoked_at,
            last_used_at: self.last_used_at,
            last_used_route: self.last_used_route,
            last_used_status: self.last_used_status,
        }
    }
}

/// The number of active tokens (not revoked, not expired) counted in SQL.
const ACTIVE: &str = "revoked_at IS NULL AND expires_at > now()";

#[async_trait]
impl ApiTokenRepo for PgApiTokenRepo {
    async fn create(
        &self,
        owner: &str,
        id: Uuid,
        new: &NewToken,
        prefix: &str,
        hash: &[u8; 32],
    ) -> Result<TokenSummary, EmberTroveError> {
        let scopes: Vec<&str> = new.scopes.iter().map(Scope::as_str).collect();
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "INSERT INTO api_tokens (id, owner_id, name, note, prefix, token_hash, scopes, created_at, expires_at)
             SELECT $1, $2, $3, $4, $5, $6, $7, now(), now() + make_interval(days => $8)
             WHERE (SELECT count(*) FROM api_tokens WHERE owner_id = $2 AND {ACTIVE}) < $9
             RETURNING {COLS}"
        )))
        .bind(id)
        .bind(owner)
        .bind(&new.name)
        .bind(&new.note)
        .bind(prefix)
        .bind(hash.as_slice())
        .bind(&scopes)
        .bind(i32::from(new.days))
        .bind(MAX_ACTIVE)
        .fetch_optional(&self.pool)
        .await
        .map_err(db("create"))?;
        row.map(|r| r.summary(Timestamp::now())).ok_or_else(|| {
            EmberTroveError::Validation(format!(
                "an account has at most {MAX_ACTIVE} active tokens: revoke one first"
            ))
        })
    }

    async fn list(&self, owner: &str) -> Result<Vec<TokenSummary>, EmberTroveError> {
        let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "SELECT {COLS} FROM api_tokens WHERE owner_id = $1 ORDER BY created_at DESC, id"
        )))
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(db("list"))?;
        let now = Timestamp::now();
        Ok(rows.into_iter().map(|r| r.summary(now)).collect())
    }

    async fn get(&self, owner: &str, id: Uuid) -> Result<Option<TokenSummary>, EmberTroveError> {
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "SELECT {COLS} FROM api_tokens WHERE id = $1 AND owner_id = $2"
        )))
        .bind(id)
        .bind(owner)
        .fetch_optional(&self.pool)
        .await
        .map_err(db("get"))?;
        Ok(row.map(|r| r.summary(Timestamp::now())))
    }

    async fn revoke(&self, owner: &str, id: Uuid) -> Result<Option<TokenSummary>, EmberTroveError> {
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "UPDATE api_tokens SET revoked_at = COALESCE(revoked_at, now())
             WHERE id = $1 AND owner_id = $2 RETURNING {COLS}"
        )))
        .bind(id)
        .bind(owner)
        .fetch_optional(&self.pool)
        .await
        .map_err(db("revoke"))?;
        Ok(row.map(|r| r.summary(Timestamp::now())))
    }

    async fn revoke_all(&self, owner: &str) -> Result<u64, EmberTroveError> {
        let done = sqlx::query(
            "UPDATE api_tokens SET revoked_at = now() WHERE owner_id = $1 AND revoked_at IS NULL",
        )
        .bind(owner)
        .execute(&self.pool)
        .await
        .map_err(db("revoke all"))?;
        Ok(done.rows_affected())
    }

    async fn renew(
        &self,
        owner: &str,
        old: Uuid,
        new_id: Uuid,
        days: u16,
        scopes: Option<&[Scope]>,
        prefix: &str,
        hash: &[u8; 32],
    ) -> Result<Renewed, EmberTroveError> {
        let scopes: Option<Vec<&str>> = scopes.map(|s| s.iter().map(Scope::as_str).collect());
        let mut tx = self.pool.begin().await.map_err(db("begin renew"))?;
        // The old row, by id **and owner**, held so two renewals of one
        // token can't both make a new one.
        let found: Option<(Option<Timestamp>,)> = sqlx::query_as(
            "SELECT revoked_at FROM api_tokens WHERE id = $1 AND owner_id = $2 FOR UPDATE",
        )
        .bind(old)
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db("renew read"))?;
        match found {
            None => return Ok(Renewed::Missing),
            Some((Some(_),)) => return Ok(Renewed::Revoked),
            Some((None,)) => {}
        }
        sqlx::query("UPDATE api_tokens SET revoked_at = now() WHERE id = $1 AND owner_id = $2")
            .bind(old)
            .bind(owner)
            .execute(&mut *tx)
            .await
            .map_err(db("renew revoke"))?;
        // The old one no longer counts as active, so a renewal at the
        // limit still goes through; the bound is checked as for a create.
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "INSERT INTO api_tokens (id, owner_id, name, note, prefix, token_hash, scopes, created_at, expires_at)
             SELECT $1, owner_id, name, note, $2, $3, COALESCE($8::text[], scopes), now(), now() + make_interval(days => $4)
             FROM api_tokens
             WHERE id = $5 AND owner_id = $6
               AND (SELECT count(*) FROM api_tokens WHERE owner_id = $6 AND {ACTIVE}) < $7
             RETURNING {COLS}"
        )))
        .bind(new_id)
        .bind(prefix)
        .bind(hash.as_slice())
        .bind(i32::from(days))
        .bind(old)
        .bind(owner)
        .bind(MAX_ACTIVE)
        .bind(scopes)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db("renew insert"))?;
        let Some(row) = row else {
            return Err(EmberTroveError::Validation(format!(
                "an account has at most {MAX_ACTIVE} active tokens: revoke one first"
            )));
        };
        tx.commit().await.map_err(db("renew commit"))?;
        Ok(Renewed::Yes(Box::new(row.summary(Timestamp::now()))))
    }

    async fn delete(&self, owner: &str, id: Uuid) -> Result<Deleted, EmberTroveError> {
        let done = sqlx::query(AssertSqlSafe(format!(
            "DELETE FROM api_tokens WHERE id = $1 AND owner_id = $2 AND NOT ({ACTIVE})"
        )))
        .bind(id)
        .bind(owner)
        .execute(&self.pool)
        .await
        .map_err(db("delete"))?;
        if done.rows_affected() > 0 {
            return Ok(Deleted::Yes);
        }
        Ok(match self.get(owner, id).await? {
            Some(t) if t.status == TokenStatus::Active => Deleted::StillActive,
            // Expired between the two statements: gone next time.
            Some(_) | None => Deleted::Missing,
        })
    }

    async fn authenticate(&self, hash: &[u8; 32]) -> Result<Option<TokenAuth>, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct A {
            id: Uuid,
            owner_id: String,
            name: String,
            scopes: Vec<String>,
            expires_at: Timestamp,
            revoked_at: Option<Timestamp>,
        }
        let row = sqlx::query_as::<_, A>(
            "SELECT id, owner_id, name, scopes, expires_at, revoked_at FROM api_tokens WHERE token_hash = $1",
        )
        .bind(hash.as_slice())
        .fetch_optional(&self.pool)
        .await
        .map_err(db("authenticate"))?;
        Ok(row.map(|a| TokenAuth {
            id: a.id,
            scopes: scopes_of(&a.scopes),
            owner_id: a.owner_id,
            name: a.name,
            expires_at: a.expires_at,
            revoked_at: a.revoked_at,
        }))
    }

    async fn touch(&self, id: Uuid, route: &str, status: i32) -> Result<(), EmberTroveError> {
        let route: String = route.chars().take(200).collect();
        sqlx::query(
            "UPDATE api_tokens
             SET last_used_at = now(), last_used_route = $2, last_used_status = $3
             WHERE id = $1 AND (last_used_at IS NULL OR last_used_at < now() - make_interval(secs => $4))",
        )
        .bind(id)
        .bind(route)
        .bind(status)
        .bind(f64::from(i32::try_from(LAST_USED_EVERY_SECS).unwrap_or(60)))
        .execute(&self.pool)
        .await
        .map_err(db("touch"))?;
        Ok(())
    }
}
