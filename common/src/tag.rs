use crate::when::Timestamp;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::TagId;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Tag {
    pub id: TagId,
    pub owner_id: String,
    pub name: String,
    pub color: String,
    pub created_at: Timestamp,
}

/// How many tags one account may hold (#507). The tag list and every tag
/// picker read all of an account's tags, and a token with `tags:write` can
/// create tags but never delete one, so the number must have a bound.
pub const MAX_TAGS: i64 = 1000;

/// What a create is told at the bound.
pub const TOO_MANY_TAGS: &str = "this account has as many tags as it can hold";

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct CreateTagRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 4, max = 7))]
    #[serde(default = "default_color")]
    pub color: String,
}

fn default_color() -> String {
    "#3b82f6".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateTagRequest {
    pub name: Option<String>,
    pub color: Option<String>,
}

/// Whether a tag comes off a node for `reader`, who may edit the node
/// (#507): the tag is their own, or they own the node. A tag is its
/// owner's, so an editor of a shared node doesn't take off someone else's;
/// the node's owner takes off any, so a co-editor's tag is never stuck
/// there. `owns_node` is the caller's answer (an Owner grant, or an admin).
#[must_use]
pub fn removable_by(tag_owner: &str, reader: &str, owns_node: bool) -> bool {
    owns_node || tag_owner == reader
}

#[cfg(test)]
mod tests {
    use super::removable_by;

    #[test]
    fn a_tag_comes_off_for_its_owner_or_the_nodes_owner() {
        assert!(removable_by("me", "me", false));
        assert!(removable_by("them", "me", true));
        assert!(removable_by("me", "me", true));
        assert!(!removable_by("them", "me", false));
    }
}
