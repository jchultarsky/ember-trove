//! Personal API tokens (#412): a person's own, managed with a session only.
//!
//! - `GET /tokens`, `GET /tokens/{id}`: the caller's tokens, never a
//!   secret or a hash.
//! - `POST /tokens`: make one; the answer holds the secret, once.
//! - `POST /tokens/{id}/revoke`, `POST /tokens/revoke-all`.
//! - `DELETE /tokens/{id}`: the record of a revoked or expired token.
//!
//! SECURITY: owner only, no admin bypass (`&claims.sub`). A token can't
//! reach these routes (they are not in `common::api_token::ROUTES`), and
//! each handler refuses a token's call again (`session_only`).

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use common::{
    api_token::{
        CreateToken, CreatedToken, SECRET_PREFIX, TokenSummary, display_prefix, normalize,
    },
    auth::AuthClaims,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    auth::api_token::{TokenCaller, hash},
    error::ApiError,
    repo::api_token::Deleted,
    state::AppState,
};

/// Mounts under `/tokens`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/revoke-all", post(revoke_all))
        .route("/{id}", get(get_one).delete(delete_one))
        .route("/{id}/revoke", post(revoke))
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
