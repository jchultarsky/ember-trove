//! `/vaults`: the person's own vaults (#417, part B).

use common::vault::{UserVault, VaultInput};
use uuid::Uuid;

use super::{delete_empty, get_json, post_json, put_json};
use crate::error::UiError;

/// The caller's own vaults, oldest first.
pub async fn list_vaults() -> Result<Vec<UserVault>, UiError> {
    get_json("/vaults").await
}

/// A new vault; its slug is made from its name.
pub async fn create_vault(input: &VaultInput) -> Result<UserVault, UiError> {
    post_json("/vaults", input).await
}

/// A new name or address, at the version in `input`.
pub async fn update_vault(id: Uuid, input: &VaultInput) -> Result<UserVault, UiError> {
    put_json(&format!("/vaults/{id}"), input).await
}

/// Deletes a vault; the texts that name it stay as they are.
pub async fn delete_vault(id: Uuid) -> Result<(), UiError> {
    delete_empty(&format!("/vaults/{id}")).await
}
