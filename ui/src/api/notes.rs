use common::{
    id::{NodeId, NoteId},
    note::{
        CreateFeedNoteRequest, CreateNoteRequest, FeedNote, Note, NoteSort, ReaderNote, SavedNote,
        UpdateNoteRequest,
    },
};

use super::{delete_empty, get_json, patch_json, post_json};
use crate::error::UiError;

/// A node's notes, newest first, each with what the reader may do to it
/// (`may_edit`, `may_remove`).
pub async fn fetch_notes(node_id: NodeId) -> Result<Vec<ReaderNote>, UiError> {
    get_json(&format!("/nodes/{node_id}/notes")).await
}

pub async fn create_note(node_id: NodeId, req: &CreateNoteRequest) -> Result<Note, UiError> {
    post_json(&format!("/nodes/{node_id}/notes"), req)
        .await
        .inspect(|_| crate::usage::did(common::usage::Action::NoteAdded))
}

/// Create a note from the Notes page, on the node it names (every note has
/// one, §9.2; quick thoughts are captures, #234).
pub async fn create_note_global(req: &CreateFeedNoteRequest) -> Result<Note, UiError> {
    post_json("/notes", req)
        .await
        .inspect(|_| crate::usage::did(common::usage::Action::NoteAdded))
}

/// The saved note, with the people it mentions as the writer may know
/// them (S9), so the card can be drawn from the answer.
pub async fn update_note(note_id: NoteId, req: &UpdateNoteRequest) -> Result<SavedNote, UiError> {
    patch_json(&format!("/notes/{note_id}"), req).await
}

pub async fn delete_note(note_id: NoteId) -> Result<(), UiError> {
    delete_empty(&format!("/notes/{note_id}")).await
}

/// `POST /api/notes/:id/restore` — un-delete a soft-deleted note (undo toast).
pub async fn restore_note(note_id: NoteId) -> Result<Note, UiError> {
    post_json(&format!("/notes/{note_id}/restore"), &serde_json::json!({})).await
}

/// Rows fetched per "Load more" page of the notes feed. A page that comes back
/// full (== this many rows) means there may be more — the feed view uses that
/// to decide whether to keep the "Load more" control visible.
pub const FEED_PAGE_SIZE: u32 = 50;

/// Fetch one page of the notes feed with optional filters + sort.
/// `page` is 1-based; each page returns up to [`FEED_PAGE_SIZE`] rows.
pub async fn fetch_notes_feed(
    node_id: Option<NodeId>,
    from: Option<&str>,
    to: Option<&str>,
    q: Option<&str>,
    sort: NoteSort,
    page: u32,
) -> Result<Vec<FeedNote>, UiError> {
    let sort_str = match sort {
        NoteSort::Newest => "newest",
        NoteSort::Oldest => "oldest",
        NoteSort::Updated => "updated",
    };
    // The filter goes in a body, never in a URL: its search text would
    // reach the proxy's error log and the browser's history (2026-12-03).
    let body = serde_json::json!({
        "node_id": node_id.map(|n| n.0.to_string()),
        "from": from.filter(|s| !s.is_empty()),
        "to": to.filter(|s| !s.is_empty()),
        "q": q.filter(|s| !s.trim().is_empty()),
        "sort": sort_str,
        "per_page": FEED_PAGE_SIZE,
        "page": page.max(1),
    });
    super::post_json("/notes/feed", &body).await
}
