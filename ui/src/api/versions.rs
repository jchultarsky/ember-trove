use common::id::NodeId;
use common::node_version::{NodeVersion, VersionsDeleted};

use super::{delete_empty, delete_json, get_json, post_action_json};
use crate::error::UiError;

/// Up to `limit` versions, newest first, after the `offset` newest.
pub async fn fetch_versions(
    node_id: NodeId,
    limit: usize,
    offset: usize,
) -> Result<Vec<NodeVersion>, UiError> {
    get_json(&format!(
        "/nodes/{node_id}/versions?limit={limit}&offset={offset}"
    ))
    .await
}

pub async fn restore_version(
    node_id: NodeId,
    version_id: uuid::Uuid,
) -> Result<common::node::Node, UiError> {
    post_action_json(&format!("/nodes/{node_id}/versions/{version_id}/restore")).await
}

/// Delete one saved version, for good.
pub async fn delete_version(node_id: NodeId, version_id: uuid::Uuid) -> Result<(), UiError> {
    delete_empty(&format!("/nodes/{node_id}/versions/{version_id}")).await
}

/// Delete `through` and every older version, never the current text.
pub async fn delete_old_versions(
    node_id: NodeId,
    through: uuid::Uuid,
) -> Result<VersionsDeleted, UiError> {
    delete_json(&format!("/nodes/{node_id}/versions?through={through}")).await
}
