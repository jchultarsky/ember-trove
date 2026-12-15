//! Personal API tokens (#412): a person's own, managed with a session only.
//!
//! - `GET /tokens`, `GET /tokens/{id}`: the caller's tokens, never a
//!   secret or a hash.
//! - `POST /tokens`: make one; the answer holds the secret, once.
//! - `POST /tokens/{id}/revoke`, `POST /tokens/revoke-all`.
//! - `POST /tokens/{id}/renew`: a new secret for an active or expired
//!   token (same name, note and scopes); the old one is revoked at once.
//! - `DELETE /tokens/{id}`: the record of a revoked or expired token.
//! - `GET /tokens/current`: the **calling token's** own record
//!   (`TokenSelf`), the one route here a token may call.
//!
//! SECURITY: owner only, no admin bypass (`&claims.sub`). A token can't
//! reach the other routes (they are not in `common::api_token::ROUTES`),
//! and each of their handlers refuses a token's call again
//! (`session_only`). A token never makes or renews a token: a stolen one
//! could then keep itself alive.

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use common::{
    api_token::{
        CreateToken, CreatedToken, RenewToken, SECRET_PREFIX, TokenSelf, TokenSummary,
        display_prefix, normalize, renew_days, renew_scopes,
    },
    auth::AuthClaims,
    when::Timestamp,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    auth::api_token::{TokenCaller, hash},
    error::ApiError,
    repo::api_token::{Deleted, Renewed},
    state::AppState,
};

/// Mounts under `/tokens`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/revoke-all", post(revoke_all))
        .route("/current", get(current))
        .route("/{id}", get(get_one).delete(delete_one))
        .route("/{id}/revoke", post(revoke))
        .route("/{id}/renew", post(renew))
}

const MISSING: &str = "token not found";

fn session_only(caller: Option<&Extension<TokenCaller>>) -> Result<(), ApiError> {
    match caller {
        Some(_) => Err(ApiError::Forbidden(
            "tokens are managed with a signed-in session only".to_string(),
        )),
        None => Ok(()),
    }
}

/// A new secret: the prefix and 32 random bytes in lower-case hex.
fn new_secret() -> Result<String, ApiError> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| ApiError::Internal("random source failed".to_string()))?;
    Ok(format!("{SECRET_PREFIX}{}", hex::encode(bytes)))
}

async fn list(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
) -> Result<Json<Vec<TokenSummary>>, ApiError> {
    session_only(caller.as_ref())?;
    Ok(Json(state.api_tokens.list(&claims.sub).await?))
}

async fn get_one(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(id): Path<Uuid>,
) -> Result<Json<TokenSummary>, ApiError> {
    session_only(caller.as_ref())?;
    state
        .api_tokens
        .get(&claims.sub, id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(MISSING.to_string()))
}

async fn create(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Json(req): Json<CreateToken>,
) -> Result<(StatusCode, Json<CreatedToken>), ApiError> {
    session_only(caller.as_ref())?;
    let new = normalize(&req).map_err(|e| ApiError::Validation(e.to_string()))?;
    let secret = new_secret()?;
    let id = Uuid::new_v4();
    let token = state
        .api_tokens
        .create(
            &claims.sub,
            id,
            &new,
            &display_prefix(&secret),
            &hash(&secret),
        )
        .await?;
    tracing::info!(token_id = %id, "api token created");
    Ok((StatusCode::CREATED, Json(CreatedToken { token, secret })))
}

/// The calling token's own record. Only a token's call has one: with a
/// session it is a 404.
async fn current(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
) -> Result<Json<TokenSelf>, ApiError> {
    let Some(Extension(caller)) = caller else {
        return Err(ApiError::NotFound(
            "no token in this call: this route answers a token about itself".to_string(),
        ));
    };
    let token = state
        .api_tokens
        .get(&claims.sub, caller.id)
        .await?
        .ok_or_else(|| ApiError::NotFound(MISSING.to_string()))?;
    Ok(Json(TokenSelf::of(&token, Timestamp::now())))
}

/// A new secret for a token, with its name, note and scopes; the old
/// secret stops at once. A revoked token is not renewed (422). The body
/// may name new scopes (#481), checked as a create's: this is the only
/// way a token's scopes change, so a secret never gains a power.
async fn renew(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(id): Path<Uuid>,
    Json(req): Json<RenewToken>,
) -> Result<(StatusCode, Json<CreatedToken>), ApiError> {
    session_only(caller.as_ref())?;
    let days = renew_days(&req).map_err(|e| ApiError::Validation(e.to_string()))?;
    let scopes = renew_scopes(&req).map_err(|e| ApiError::Validation(e.to_string()))?;
    let secret = new_secret()?;
    let new_id = Uuid::new_v4();
    match state
        .api_tokens
        .renew(
            &claims.sub,
            id,
            new_id,
            days,
            scopes.as_deref(),
            &display_prefix(&secret),
            &hash(&secret),
        )
        .await?
    {
        Renewed::Yes(token) => {
            tracing::info!(token_id = %new_id, renewed = %id, "api token renewed");
            Ok((
                StatusCode::CREATED,
                Json(CreatedToken {
                    token: *token,
                    secret,
                }),
            ))
        }
        Renewed::Revoked => Err(ApiError::Validation(
            "a revoked token can't be renewed: make a new one".to_string(),
        )),
        Renewed::Missing => Err(ApiError::NotFound(MISSING.to_string())),
    }
}

async fn revoke(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(id): Path<Uuid>,
) -> Result<Json<TokenSummary>, ApiError> {
    session_only(caller.as_ref())?;
    let token = state
        .api_tokens
        .revoke(&claims.sub, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(MISSING.to_string()))?;
    tracing::info!(token_id = %id, "api token revoked");
    Ok(Json(token))
}

#[derive(Serialize)]
struct Revoked {
    revoked: u64,
}

async fn revoke_all(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
) -> Result<Json<Revoked>, ApiError> {
    session_only(caller.as_ref())?;
    let revoked = state.api_tokens.revoke_all(&claims.sub).await?;
    tracing::info!(revoked, "api tokens revoked, all of an account's");
    Ok(Json(Revoked { revoked }))
}

async fn delete_one(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    session_only(caller.as_ref())?;
    match state.api_tokens.delete(&claims.sub, id).await? {
        Deleted::Yes => Ok(StatusCode::NO_CONTENT),
        Deleted::StillActive => Err(ApiError::Validation(
            "revoke the token before deleting its record".to_string(),
        )),
        Deleted::Missing => Err(ApiError::NotFound(MISSING.to_string())),
    }
}
