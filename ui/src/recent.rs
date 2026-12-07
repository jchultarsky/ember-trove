//! The Recent list, kept for the account (#422; owner decision of
//! 2026-12-06).
//!
//! The server holds it (`/recent`): a node opened on one device shows on
//! the others, and each entry carries the node's current title. The page
//! keeps one copy in a [`RecentList`] context, which the sidebar and the
//! command palette read.
//!
//! Before 3.57 the list lived in this browser's `localStorage` under
//! [`LS_KEY`]. [`load`] sends that old list once (`POST /recent/seed`) and
//! removes the key when the server has it. The key is still cleared with
//! the device history (`draft::clear_device_history`), and is dropped
//! before sign-in when it was someone else's (`note_signed_in_subject`),
//! so a seed only ever sends the signed-in person's own list.

use std::cell::RefCell;

use common::{
    id::NodeId,
    recent::{RecentNode, SeedRecent},
};
use leptos::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

/// The old browser list. Holds node titles: cleared with the session.
pub const LS_KEY: &str = "ember_trove_recent";

/// One row of the list, as the sidebar and the palette show it.
#[derive(Debug, Clone, PartialEq)]
pub struct RecentEntry {
    pub id: Uuid,
    pub title: String,
    /// Material Symbols icon name matching the node type.
    pub icon: String,
}

impl From<RecentNode> for RecentEntry {
    fn from(n: RecentNode) -> Self {
        Self {
            id: n.node_id.0,
            title: n.title,
            icon: crate::components::node_meta::type_icon(&n.node_type).to_string(),
        }
    }
}

/// The page's one copy of the list.
#[derive(Clone, Copy)]
pub struct RecentList(pub RwSignal<Vec<RecentEntry>>);

impl RecentList {
    pub fn new() -> Self {
        Self(RwSignal::new(Vec::new()))
    }

    fn put(self, answer: Vec<RecentNode>) {
        self.0
            .try_set(answer.into_iter().map(RecentEntry::from).collect());
    }
}

/// An entry of the old browser list: only its id is used.
#[derive(Deserialize)]
struct OldEntry {
    id: Uuid,
}

/// The ids of the old browser list, newest first, if there is one.
fn old_list() -> Option<Vec<NodeId>> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(LS_KEY).ok()??;
    let entries: Vec<OldEntry> = serde_json::from_str(&raw).unwrap_or_default();
    Some(old_ids(entries))
}

/// At most what a seed may carry, each id once, in the list's order.
fn old_ids(entries: Vec<OldEntry>) -> Vec<NodeId> {
    let mut ids: Vec<NodeId> = Vec::new();
    for e in entries {
        if !ids.iter().any(|id| id.0 == e.id) {
            ids.push(NodeId(e.id));
        }
    }
    ids.truncate(common::recent::MAX_SEED);
    ids
}

fn drop_old_list() {
    if let Some(Ok(Some(storage))) = web_sys::window().map(|w| w.local_storage()) {
        let _ = storage.remove_item(LS_KEY);
    }
}

/// Read the list once the person is signed in: the old browser list is
/// seeded first, when there is one. A failed read leaves the list empty
/// (a secondary read: the sidebar section is then not shown), and a failed
/// seed keeps the old list for the next start.
pub fn load(list: RecentList) {
    wasm_bindgen_futures::spawn_local(async move {
        let answer = match old_list() {
            Some(ids) if !ids.is_empty() => {
                match crate::api::seed_recent(&SeedRecent { node_ids: ids }).await {
                    Ok(answer) => {
                        drop_old_list();
                        Ok(answer)
                    }
                    Err(_) => crate::api::fetch_recent().await,
                }
            }
            Some(_) => {
                drop_old_list();
                crate::api::fetch_recent().await
            }
            None => crate::api::fetch_recent().await,
        };
        if let Ok(answer) = answer {
            list.put(answer);
        }
    });
}

/// Read the list again (the palette, when it opens: another device may
/// have added to it). A failure keeps what is shown.
pub fn refresh(list: RecentList) {
    wasm_bindgen_futures::spawn_local(async move {
        if let Ok(answer) = crate::api::fetch_recent().await {
            list.put(answer);
        }
    });
}

thread_local! {
    /// The last node recorded from this page, with the title it was shown
    /// with: the node page renders again on every change of its data, and
    /// a visit is one request.
    static LAST_RECORDED: RefCell<Option<(Uuid, String)>> = const { RefCell::new(None) };
}

/// Whether this visit is new: not the node (with this title) recorded last.
fn is_new_visit(id: Uuid, title: &str) -> bool {
    LAST_RECORDED.with(|last| {
        let mut last = last.borrow_mut();
        let seen = (id, title.to_string());
        if last.as_ref() == Some(&seen) {
            false
        } else {
            *last = Some(seen);
            true
        }
    })
}

/// The node page is gone: the next opening of any node is a visit, even of
/// the one shown last (something else may have come first on the list since).
pub fn forget_visit() {
    LAST_RECORDED.with(|last| last.borrow_mut().take());
}

/// The person opened this node. Sent once per node (and again when the
/// title shown changed, so the list follows a rename); the answer replaces
/// the list. A failure is not shown: the visit is simply not recorded.
pub fn record(list: RecentList, id: Uuid, title: &str) {
    if !is_new_visit(id, title) {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        if let Ok(answer) = crate::api::record_recent(NodeId(id)).await {
            list.put(answer);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_list_is_seeded_once_per_node_and_at_most_ten() {
        let a = Uuid::new_v4();
        let mut entries = vec![OldEntry { id: a }, OldEntry { id: a }];
        entries.extend((0..12).map(|_| OldEntry { id: Uuid::new_v4() }));
        let ids = old_ids(entries);
        assert_eq!(ids.len(), common::recent::MAX_SEED);
        assert_eq!(ids[0].0, a);
        assert_ne!(ids[1].0, a);
    }

    #[test]
    fn an_old_entry_is_read_by_its_id_alone() {
        let raw =
            r#"[{"id":"00000000-0000-0000-0000-000000000001","title":"t","icon":"bookmarks"}]"#;
        let entries: Vec<OldEntry> = serde_json::from_str(raw).unwrap();
        assert_eq!(old_ids(entries).len(), 1);
    }

    #[test]
    fn a_visit_is_recorded_once_and_again_after_a_rename() {
        let a = Uuid::new_v4();
        assert!(is_new_visit(a, "A"));
        assert!(!is_new_visit(a, "A"));
        assert!(is_new_visit(a, "A renamed"));
        assert!(is_new_visit(Uuid::new_v4(), "B"));
        assert!(is_new_visit(a, "A renamed"));
    }
}
