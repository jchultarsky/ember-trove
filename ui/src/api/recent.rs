//! `/recent`: the person's Recent list, kept for the account (#422).

use common::{
    id::NodeId,
    recent::{RecentNode, SeedRecent},
};

use super::{get_json, post_json, put_action_json};
use crate::error::UiError;

/// The newest entries the caller can still open.
pub async fn fetch_recent() -> Result<Vec<RecentNode>, UiError> {
    get_json("/recent").await
}

/// The caller opened this node; answers the list as it is now.
pub async fn record_recent(id: NodeId) -> Result<Vec<RecentNode>, UiError> {
    put_action_json(&format!("/recent/{id}")).await
}

/// A browser's old list, newest first, sent once.
pub async fn seed_recent(req: &SeedRecent) -> Result<Vec<RecentNode>, UiError> {
    post_json("/recent/seed", req).await
}
