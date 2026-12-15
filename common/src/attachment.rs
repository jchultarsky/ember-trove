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

/// The largest file an upload takes, app or token (#488). The route's body
/// limit is this plus room for the multipart framing.
pub const MAX_BYTES: usize = 50 * 1024 * 1024;

/// The refusal for a file over [`MAX_BYTES`]: it names the limit, never
/// the file.
pub const TOO_LARGE: &str = "the file is over the 50 MiB limit for an attachment";

/// SECURITY: the content types an upload accepts, as an allowlist (a
/// blocklist is bypassable: any type not explicitly blocked would slip
/// through). Active types (`text/html`, `image/svg+xml`, `*javascript`)
/// are simply not on it. SVG is an image type that can carry script, so it
/// is excluded from the `image/` prefix. Defense in depth beside the
/// download's `Content-Disposition: attachment` and `nosniff`.
const ALLOWED_PREFIXES: &[&str] = &["image/", "audio/", "video/"];
const ALLOWED_EXACT: &[&str] = &[
    "application/pdf",
    "application/json",
    "application/zip",
    "application/octet-stream",
    "application/msword",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/vnd.oasis.opendocument.presentation",
    "text/plain",
    "text/markdown",
    "text/csv",
    "text/calendar",
];

/// Whether an upload of `content_type` is accepted (parameters such as
/// `; charset=utf-8` are ignored, case too).
#[must_use]
pub fn type_allowed(content_type: &str) -> bool {
    let lower = content_type.to_lowercase();
    let base = lower.split(';').next().unwrap_or("").trim();
    (ALLOWED_PREFIXES.iter().any(|p| base.starts_with(p)) && !base.starts_with("image/svg"))
        || ALLOWED_EXACT.contains(&base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_and_media_are_accepted() {
        for t in [
            "application/pdf",
            "text/markdown; charset=utf-8",
            "Text/CSV",
            "image/png",
            "video/mp4",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ] {
            assert!(type_allowed(t), "{t}");
        }
    }

    #[test]
    fn active_types_are_refused() {
        for t in [
            "text/html",
            "image/svg+xml",
            "IMAGE/SVG+XML",
            "application/javascript",
            "text/javascript",
            "application/xhtml+xml",
            "",
        ] {
            assert!(!type_allowed(t), "{t}");
        }
    }

    #[test]
    fn the_size_refusal_names_the_limit() {
        assert_eq!(MAX_BYTES, 50 * 1024 * 1024);
        assert!(TOO_LARGE.contains("50 MiB"));
    }
}
