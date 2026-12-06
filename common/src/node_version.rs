use crate::when::Timestamp;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{NodeId, NodeVersionId};

/// A point-in-time snapshot of a node's body.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NodeVersion {
    pub id: NodeVersionId,
    pub node_id: NodeId,
    /// Markdown body at the time this version was saved.
    pub body: String,
    /// Cognito sub of the user who saved this version.
    pub created_by: String,
    pub created_at: Timestamp,
    /// Saved with a personal API token (#412, stage 3). Never in a
    /// backup (the backup reads none).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub via_token: bool,
    /// That token's name, told to `created_by` only ([`Self::for_reader`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_token_name: Option<String>,
}

impl NodeVersion {
    /// The version as `reader` may be told it: the token's name only to
    /// the one who saved it.
    pub fn for_reader(&mut self, reader: &str) {
        self.via_token_name =
            crate::api_token::name_for(reader, &self.created_by, self.via_token_name.as_deref())
                .map(str::to_string);
    }
}
