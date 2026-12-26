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
    /// The newest version, while it says what the node says now. It is the
    /// page's own text, so it can be neither restored nor deleted
    /// ([`IS_CURRENT`]). Worked out on each read; never in a backup.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_current: bool,
}

/// The most versions one read answers; the rest are behind `offset`.
pub const MAX_LISTED: i64 = 50;

/// Why the current version is not deleted (422): its words are still on
/// the page, so deleting it would remove nothing.
pub const IS_CURRENT: &str = "this version is the node's current text: take the words out of the \
     node first, then delete the version";

/// Why a delete of old versions that names no version is refused (422). The
/// caller names the newest it has read, so a version saved meanwhile, which
/// nobody has looked at, is never deleted.
pub const NEEDS_THROUGH: &str = "name the newest version to delete with `through`: it and every \
     older one are deleted, never the node's current text";

/// What a delete of old versions did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VersionsDeleted {
    pub deleted: u64,
}

/// "1 version" / "12 versions".
#[must_use]
pub fn count_words(n: u64) -> String {
    if n == 1 {
        "1 version".to_string()
    } else {
        format!("{n} versions")
    }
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

/// What a delete took, for Activity: "3 versions, saved up to Dec 20,
/// 2026". `day` is when the newest of them was saved, in the reader's words.
#[must_use]
pub fn deleted_words(count: u64, day: Option<&str>) -> String {
    let words = count_words(count);
    match day {
        Some(day) if count == 1 => format!("{words}, saved {day}"),
        Some(day) => format!("{words}, saved up to {day}"),
        None => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archived_version_has_no_current_mark() {
        // The archive's JSON is what it was before the mark existed.
        let v = NodeVersion {
            id: NodeVersionId(uuid::Uuid::nil()),
            node_id: NodeId(uuid::Uuid::nil()),
            body: "x".into(),
            created_by: "me".into(),
            created_at: Timestamp::now(),
            via_token: false,
            via_token_name: None,
            is_current: false,
        };
        let json = serde_json::to_value(&v).unwrap();
        assert!(json.get("is_current").is_none());
        let back: NodeVersion = serde_json::from_value(json).unwrap();
        assert!(!back.is_current);
    }

    #[test]
    fn versions_are_counted_in_words() {
        assert_eq!(count_words(1), "1 version");
        assert_eq!(count_words(12), "12 versions");
        let day = Some("Dec 20, 2026");
        assert_eq!(deleted_words(1, day), "1 version, saved Dec 20, 2026");
        assert_eq!(
            deleted_words(3, day),
            "3 versions, saved up to Dec 20, 2026"
        );
        assert_eq!(deleted_words(3, None), "3 versions");
    }
}
