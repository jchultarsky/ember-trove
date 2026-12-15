//! Personal API tokens (#412). Session-only routes; the secret is in the
//! create answer alone.

use common::api_token::{CreateToken, CreatedToken, RenewToken, TokenSummary};
use uuid::Uuid;

use super::{delete_empty, get_json, post_action_json, post_json};
use crate::error::UiError;

pub async fn list_tokens() -> Result<Vec<TokenSummary>, UiError> {
    get_json("/tokens").await
}

pub async fn create_token(req: &CreateToken) -> Result<CreatedToken, UiError> {
    post_json("/tokens", req).await
}

pub async fn revoke_token(id: Uuid) -> Result<TokenSummary, UiError> {
    post_action_json(&format!("/tokens/{id}/revoke")).await
}

#[derive(serde::Deserialize)]
pub struct RevokedAll {
    pub revoked: u64,
}

pub async fn revoke_all_tokens() -> Result<RevokedAll, UiError> {
    post_action_json("/tokens/revoke-all").await
}

pub async fn delete_token(id: Uuid) -> Result<(), UiError> {
    delete_empty(&format!("/tokens/{id}")).await
}

/// A new secret for a token (same name and note; the same scopes unless
/// `scopes` names others, #481); the old one stops at once. The answer
/// holds the secret, once.
pub async fn renew_token(
    id: Uuid,
    days: u16,
    scopes: Option<Vec<common::api_token::Scope>>,
) -> Result<CreatedToken, UiError> {
    post_json(&format!("/tokens/{id}/renew"), &RenewToken { days, scopes }).await
}
