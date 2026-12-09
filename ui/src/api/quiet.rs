//! `/dashboard/quiet`: the review of the caller's own quiet projects
//! (#443, readiness slice 1).

use common::{id::NodeId, quiet::QuietReview};

use super::{get_json, put_action_json};
use crate::error::UiError;

/// The caller's own active projects nobody has touched for the threshold.
pub async fn fetch_quiet_review() -> Result<QuietReview, UiError> {
    get_json("/dashboard/quiet").await
}

/// Keep one active: it leaves the review for another period. Answers the
/// review as it is now.
pub async fn keep_quiet_project(id: NodeId) -> Result<QuietReview, UiError> {
    put_action_json(&format!("/dashboard/quiet/{id}/keep")).await
}
