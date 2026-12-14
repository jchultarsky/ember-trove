use crate::when::Timestamp;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::id::{FavoriteId, NodeId};

/// A single sidebar favorite — either a pinned internal node or an external URL.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Favorite {
    pub id: FavoriteId,
    pub owner_id: String,
    /// Set when this favorite links to an internal node.
    pub node_id: Option<NodeId>,
    /// Set when this favorite links to an external URL.
    pub url: Option<String>,
    /// Display label. For node favorites this is the node's current title
    /// (resolved server-side on list); for URL favorites it is the user-supplied label.
    pub label: String,
    pub position: i32,
    pub created_at: Timestamp,
}

/// Request body for creating a new favorite.
/// Exactly one of `node_id` or `url` must be provided.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateFavoriteRequest {
    /// UUID of an existing node to pin.
    pub node_id: Option<Uuid>,
    /// External URL to bookmark.
    pub url: Option<String>,
    /// Display label.
    /// Required for URL favorites; for node favorites this is overridden by the node title
    /// at list time but still stored as a fallback.
    pub label: String,
}

/// Reorder request: caller sends the complete ordered list of favorite IDs.
/// Any IDs not belonging to the caller are silently ignored.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReorderFavoritesRequest {
    pub ids: Vec<Uuid>,
}

/// A move of one favorite within the sidebar list (#473).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// One place up.
    Up,
    /// One place down.
    Down,
    /// To the first place.
    Top,
    /// To the last place.
    Bottom,
}

impl Favorite {
    /// The sidebar lists web links and nodes as two groups, so a move
    /// stays within the favorite's own group.
    #[must_use]
    pub fn is_web_link(&self) -> bool {
        self.url.is_some()
    }
}

/// The list after `id` is moved by `to`, within its own group (web links
/// or nodes; the other group's items keep their places). `None` when the
/// id is not in the list or the move would change nothing (Top on the
/// first of its group, Down on the last).
///
/// The whole list is returned, because `PATCH /favorites/reorder` takes
/// the full order.
#[must_use]
pub fn moved(list: &[Favorite], id: FavoriteId, to: Move) -> Option<Vec<Favorite>> {
    let at = list.iter().position(|f| f.id == id)?;
    let web = list[at].is_web_link();
    // The slots of the favorite's group, in list order.
    let slots: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, f)| f.is_web_link() == web)
        .map(|(i, _)| i)
        .collect();
    let place = slots.iter().position(|&i| i == at)?;
    let last = slots.len() - 1;
    let new_place = match to {
        Move::Up => place.checked_sub(1)?,
        Move::Down if place < last => place + 1,
        Move::Down => return None,
        Move::Top => 0,
        Move::Bottom => last,
    };
    if new_place == place {
        return None;
    }
    // Reorder the group alone, then write it back into the group's own
    // slots: the other group's items keep theirs.
    let mut group: Vec<Favorite> = slots.iter().map(|&i| list[i].clone()).collect();
    let item = group.remove(place);
    group.insert(new_place, item);
    let mut out = list.to_vec();
    for (slot, item) in slots.into_iter().zip(group) {
        out[slot] = item;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::Timestamp;
    use uuid::Uuid;

    fn fav(n: u128, web: bool) -> Favorite {
        Favorite {
            id: FavoriteId(Uuid::from_u128(n)),
            owner_id: "o".into(),
            node_id: (!web).then(|| NodeId(Uuid::from_u128(1000 + n))),
            url: web.then(|| format!("https://example.com/{n}")),
            label: format!("f{n}"),
            position: 0,
            created_at: Timestamp::now(),
        }
    }

    fn id(n: u128) -> FavoriteId {
        FavoriteId(Uuid::from_u128(n))
    }

    fn order(list: &[Favorite]) -> Vec<u128> {
        list.iter().map(|f| f.id.0.as_u128()).collect()
    }

    fn after(list: &[Favorite], n: u128, to: Move) -> Option<Vec<u128>> {
        moved(list, id(n), to).map(|l| order(&l))
    }

    #[test]
    fn a_move_goes_anywhere_in_one_step_and_keeps_every_item() {
        let list: Vec<_> = (1..=5).map(|n| fav(n, false)).collect();
        assert_eq!(after(&list, 5, Move::Top), Some(vec![5, 1, 2, 3, 4]));
        assert_eq!(after(&list, 3, Move::Top), Some(vec![3, 1, 2, 4, 5]));
        assert_eq!(after(&list, 1, Move::Bottom), Some(vec![2, 3, 4, 5, 1]));
        assert_eq!(after(&list, 3, Move::Bottom), Some(vec![1, 2, 4, 5, 3]));
        assert_eq!(after(&list, 3, Move::Up), Some(vec![1, 3, 2, 4, 5]));
        assert_eq!(after(&list, 3, Move::Down), Some(vec![1, 2, 4, 3, 5]));
    }

    #[test]
    fn a_move_past_the_end_of_its_group_changes_nothing() {
        let list: Vec<_> = (1..=3).map(|n| fav(n, false)).collect();
        assert_eq!(after(&list, 1, Move::Top), None);
        assert_eq!(after(&list, 1, Move::Up), None);
        assert_eq!(after(&list, 3, Move::Bottom), None);
        assert_eq!(after(&list, 3, Move::Down), None);
        assert_eq!(after(&list, 9, Move::Top), None, "not in the list");

        let alone = vec![fav(1, true), fav(2, false)];
        for to in [Move::Up, Move::Down, Move::Top, Move::Bottom] {
            assert_eq!(after(&alone, 1, to), None, "{to:?} of a group of one");
        }
    }

    #[test]
    fn a_move_stays_within_its_group_and_leaves_the_other_in_place() {
        // Interleaved: web 1, node 2, web 3, node 4, web 5.
        let list = vec![
            fav(1, true),
            fav(2, false),
            fav(3, true),
            fav(4, false),
            fav(5, true),
        ];
        // Node 4 to the top of the nodes: it takes node 2's slot, and the
        // web links stay where they are.
        assert_eq!(after(&list, 4, Move::Top), Some(vec![1, 4, 3, 2, 5]));
        // Web 5 up: past node 4 to swap with web 3.
        assert_eq!(after(&list, 5, Move::Up), Some(vec![1, 2, 5, 4, 3]));
        // Web 1 to the bottom of the web links: 3 and 5 move up a slot.
        assert_eq!(after(&list, 1, Move::Bottom), Some(vec![3, 2, 5, 4, 1]));
        // Node 2 down: swaps with node 4.
        assert_eq!(after(&list, 2, Move::Down), Some(vec![1, 4, 3, 2, 5]));

        for n in 1..=5 {
            for to in [Move::Up, Move::Down, Move::Top, Move::Bottom] {
                let Some(out) = moved(&list, id(n), to) else {
                    continue;
                };
                for (slot, (was, now)) in list.iter().zip(&out).enumerate() {
                    assert_eq!(
                        was.is_web_link(),
                        now.is_web_link(),
                        "{n} {to:?} changed slot {slot}'s group"
                    );
                    if was.is_web_link() != list[(n - 1) as usize].is_web_link() {
                        assert_eq!(was.id, now.id, "{n} {to:?} moved the other group");
                    }
                }
            }
        }
    }
}
