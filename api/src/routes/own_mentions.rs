//! Names for the mentions in a text only its owner writes and reads
//! (#426, slice 3): a capture and a template.
//!
//! SECURITY: such a text has one writer, so every token in it was typed
//! by its owner and no row is kept (a note's reasoning: "a note has one
//! writer, its author"). The names are worked out when the route answers,
//! for the **caller**, among the caller's **own** People only
//! (`MentionRepo::own_names`). So nothing about another account's person
//! is told: an admin who reads someone else's template is answered their
//! own people, which that text won't name.

use common::mention::{MentionName, mentioned_ids};

use crate::{error::ApiError, state::AppState};

/// Fill each item's names with one read: `text` reads an item's text,
/// `set` stores what it is told. An item whose text holds no token is
/// given none, and when no item holds one nothing is read.
pub(crate) async fn name_own<T>(
    state: &AppState,
    reader: &str,
    items: &mut [T],
    text: impl Fn(&T) -> &str,
    set: impl Fn(&mut T, Vec<MentionName>),
) -> Result<(), ApiError> {
    let held: Vec<_> = items.iter().map(|i| mentioned_ids(text(i))).collect();
    let mut all: Vec<_> = held.iter().flatten().copied().collect();
    all.sort_by_key(|p| p.0);
    all.dedup();
    let names = if all.is_empty() {
        Vec::new()
    } else {
        state.mentions.own_names(reader, &all).await?
    };
    for (item, ids) in items.iter_mut().zip(held) {
        set(
            item,
            names
                .iter()
                .filter(|n| ids.contains(&n.person_id))
                .cloned()
                .collect(),
        );
    }
    Ok(())
}
