//! The Recent list (#422; owner decision of 2026-12-06): the nodes a person
//! last opened or created, kept for the account rather than the browser.
//!
//! SECURITY: a person's own list, no admin bypass for whose list it is; it
//! holds only nodes its reader can still open, with their current title.
//! No token reads or writes it.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::NodeId;
use crate::when::Timestamp;

/// How many entries the list shows.
pub const SHOWN: usize = 10;
/// How many are kept per person: more than are shown, so a node that can no
/// longer be opened (a share ended) leaves a gap the next one fills.
pub const KEPT: usize = 30;
/// The most ids one seed may carry: a browser's old list held ten.
pub const MAX_SEED: usize = SHOWN;

/// One entry, as read now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecentNode {
    pub node_id: NodeId,
    /// The node's title now, not when it was opened.
    pub title: String,
    /// Lowercase node type, e.g. `"project"`.
    pub node_type: String,
    pub viewed_at: Timestamp,
}

/// `POST /recent/seed`: a browser's old list, newest first. The ids land
/// behind everything already on the account's list, and never move an
/// entry that is there.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SeedRecent {
    pub node_ids: Vec<NodeId>,
}

impl SeedRecent {
    /// The ids to seed, or why the request is refused.
    pub fn checked(&self) -> Result<&[NodeId], &'static str> {
        if self.node_ids.len() > MAX_SEED {
            return Err("at most ten nodes can be seeded");
        }
        Ok(&self.node_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_holds_at_most_a_browsers_list() {
        let ids = |n: usize| SeedRecent {
            node_ids: (0..n).map(|_| NodeId(uuid::Uuid::new_v4())).collect(),
        };
        assert_eq!(ids(MAX_SEED).checked().map(<[NodeId]>::len), Ok(MAX_SEED));
        assert!(ids(MAX_SEED + 1).checked().is_err());
        assert_eq!(ids(0).checked().map(<[NodeId]>::len), Ok(0));
    }
}
