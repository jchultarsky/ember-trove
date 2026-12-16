use crate::when::Timestamp;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{AttachmentId, NodeId};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Attachment {
    pub id: AttachmentId,
    pub node_id: NodeId,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub s3_key: String,
    pub created_at: Timestamp,
}

/// The largest file an attachment may be. The proxy's body limit
/// (`client_max_body_size` in `deploy/nginx*.conf`) is the same number.
pub const MAX_BYTES: usize = 50 * 1024 * 1024;

/// The refusal of a file past [`MAX_BYTES`], from the API and the page.
pub const TOO_LARGE: &str = "the file is over the 50 MB limit";

/// How many files [`not_uploaded_words`] names.
const NAMED: usize = 5;

/// What is said after an upload in which some files failed: each one's
/// name and why, when the reason is known. `None` when none failed.
#[must_use]
pub fn not_uploaded_words(failed: &[(String, Option<String>)]) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    let mut each: Vec<String> = failed
        .iter()
        .take(NAMED)
        .map(|(name, why)| match why {
            Some(why) => format!("{name} ({})", why.trim_end_matches('.')),
            None => name.clone(),
        })
        .collect();
    if failed.len() > NAMED {
        each.push(format!("and {} more", failed.len() - NAMED));
    }
    Some(format!("Not uploaded: {}.", each.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_upload_names_the_file_and_says_why() {
        assert_eq!(not_uploaded_words(&[]), None);
        let big = ("film.mp4".to_string(), Some(TOO_LARGE.to_string()));
        assert_eq!(
            not_uploaded_words(&[big.clone(), ("a.txt".to_string(), None)]).as_deref(),
            Some("Not uploaded: film.mp4 (the file is over the 50 MB limit), a.txt.")
        );
        let many = vec![big; NAMED + 2];
        let said = not_uploaded_words(&many).unwrap_or_default();
        assert!(said.ends_with(", and 2 more."), "{said}");
    }

    #[test]
    fn the_refusal_names_the_limit() {
        assert!(TOO_LARGE.contains(&format!("{} MB", MAX_BYTES / 1024 / 1024)));
    }
}
