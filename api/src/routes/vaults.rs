//! `/vaults`: the caller's own vaults (#417, part B), beside the presets
//! of `common::vault::PRESETS`.
//!
//! SECURITY: always the caller's own (`&claims.sub`, no admin bypass): an
//! admin's list is their own, and another account's vault is the same 404
//! as a missing one. No token may call these routes
//! (`common::api_token::ROUTES` lists none). Nothing here is logged with
//! its address.

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use common::{
    auth::AuthClaims,
    vault::{UserVault, VaultInput},
};
use uuid::Uuid;

use crate::{error::ApiError, state::AppState};

/// Mounts under `/vaults`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_vaults).post(create_vault))
        .route("/{id}", put(update_vault).delete(delete_vault))
}

/// GET /vaults: the caller's vaults, oldest first.
async fn list_vaults(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<UserVault>>, ApiError> {
    Ok(Json(state.vaults.list(&claims.sub).await?))
}

/// POST /vaults: a new vault. Its slug is made from its name.
async fn create_vault(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(input): Json<VaultInput>,
) -> Result<(StatusCode, Json<UserVault>), ApiError> {
    let vault = state.vaults.create(&claims.sub, &input).await?;
    Ok((StatusCode::CREATED, Json(vault)))
}

/// PUT /vaults/{id}: a new name or address, at the version read.
async fn update_vault(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(input): Json<VaultInput>,
) -> Result<Json<UserVault>, ApiError> {
    Ok(Json(state.vaults.update(&claims.sub, id, &input).await?))
}

/// DELETE /vaults/{id}: the texts that name it are left as they are; Data
/// health then lists its references as naming a vault Trove doesn't know.
async fn delete_vault(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.vaults.delete(&claims.sub, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
