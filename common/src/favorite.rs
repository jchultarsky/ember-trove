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

/// The refusal of a `POST /favorites` that carries `position` (#574): a new
/// favorite goes to the end of the list, and dropping the field silently
/// told a client its favorite was where it had asked (the lesson of #465).
pub const ORDER_ON_ITS_OWN_ROUTE: &str = "position: a new favorite is added at the end; \
     set the order with PATCH /api/favorites/reorder {\"ids\": [...]}, every favorite \
     of GET /api/favorites once, in the order wanted";

/// Whether an API token is shown this favorite, and may remove it (#472).
///
/// SECURITY: a token works with **node** favorites only. A web link's
/// address can hold something private (a token in its query string), and a
/// token that could add one could plant a look-alike link in its owner's
/// sidebar. So a token never reads, adds, removes or moves a link.
#[must_use]
pub fn token_sees(f: &Favorite) -> bool {
    f.node_id.is_some()
}

/// The full order to save after a token reorders the favorites it sees
/// (#472). `ids` must name each node favorite in `list` exactly once; the
/// web links keep their slots, so the order of what the token can't see
/// is left as it was. `None` when `ids` is not such a list.
#[must_use]
pub fn token_reorder(list: &[Favorite], ids: &[Uuid]) -> Option<Vec<Uuid>> {
    let slots: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, f)| token_sees(f))
        .map(|(i, _)| i)
        .collect();
    if ids.len() != slots.len() {
        return None;
    }
    let mut named = std::collections::HashSet::with_capacity(ids.len());
    for id in ids {
        let seen = slots.iter().any(|&i| list[i].id.0 == *id);
        if !seen || !named.insert(*id) {
            return None;
        }
    }
    let mut out: Vec<Uuid> = list.iter().map(|f| f.id.0).collect();
    for (&slot, &id) in slots.iter().zip(ids) {
        out[slot] = id;
    }
    Some(out)
}

#[cfg(test)]
mod token_tests {
    use super::*;
    use crate::when::Timestamp;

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

    fn ids(ns: &[u128]) -> Vec<Uuid> {
        ns.iter().map(|&n| Uuid::from_u128(n)).collect()
    }

    #[test]
    fn a_token_sees_node_favorites_only() {
        assert!(token_sees(&fav(1, false)));
        assert!(!token_sees(&fav(2, true)));
    }

    #[test]
    fn a_token_orders_the_node_favorites_and_the_links_keep_their_slots() {
        // web 1, node 2, web 3, node 4, node 5
        let list = vec![
            fav(1, true),
            fav(2, false),
            fav(3, true),
            fav(4, false),
            fav(5, false),
        ];
        assert_eq!(
            token_reorder(&list, &ids(&[5, 2, 4])),
            Some(ids(&[1, 5, 3, 2, 4]))
        );
        assert_eq!(
            token_reorder(&list, &ids(&[2, 4, 5])),
            Some(ids(&[1, 2, 3, 4, 5]))
        );
    }

    #[test]
    fn a_token_order_must_name_each_node_favorite_once_and_nothing_else() {
        let list = vec![fav(1, true), fav(2, false), fav(3, false)];
        assert_eq!(token_reorder(&list, &ids(&[2])), None, "one left out");
        assert_eq!(token_reorder(&list, &ids(&[2, 2])), None, "one twice");
        assert_eq!(token_reorder(&list, &ids(&[2, 1])), None, "a link named");
        assert_eq!(token_reorder(&list, &ids(&[2, 9])), None, "a stranger");
        assert_eq!(token_reorder(&list, &ids(&[2, 3, 1])), None, "too many");
        assert_eq!(token_reorder(&[fav(1, true)], &[]), Some(ids(&[1])));
    }
}

/// Reorder request: caller sends the complete ordered list of favorite IDs.
/// Any IDs not belonging to the caller are silently ignored.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReorderFavoritesRequest {
    pub ids: Vec<Uuid>,
}

/// How a Favorites row moves (#473). Every move stays inside the row's own
/// group (Web Links or Nodes): the sidebar shows the two apart, so "top"
/// means the top of the group the person is looking at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FavoriteMove {
    /// One place up.
    Up,
    /// One place down.
    Down,
    /// To the top of its group.
    Top,
    /// To the bottom of its group.
    Bottom,
}

/// Moves the favorite `id` within its group and answers whether the order
/// changed. The other group keeps every one of its positions, so the list
/// sent to `PATCH /favorites/reorder` is the whole list, as before.
pub fn move_favorite(list: &mut [Favorite], id: FavoriteId, mv: FavoriteMove) -> bool {
    let Some(idx) = list.iter().position(|f| f.id == id) else {
        return false;
    };
    let is_url = list[idx].url.is_some();
    let same = |f: &Favorite| f.url.is_some() == is_url;
    let target = match mv {
        FavoriteMove::Up => (0..idx).rev().find(|&i| same(&list[i])),
        FavoriteMove::Down => (idx + 1..list.len()).find(|&i| same(&list[i])),
        FavoriteMove::Top => (0..idx).find(|&i| same(&list[i])),
        FavoriteMove::Bottom => (idx + 1..list.len()).rev().find(|&i| same(&list[i])),
    };
    let Some(target) = target else {
        return false;
    };
    match mv {
        // A neighbour of the same group swaps places, as it always has.
        FavoriteMove::Up | FavoriteMove::Down => list.swap(idx, target),
        // The row goes to the group's end; the rest of the group shifts one
        // place. Rows of the other group in between keep their indices,
        // because the rotation only reassigns slots of this group.
        FavoriteMove::Top | FavoriteMove::Bottom => {
            let slots: Vec<usize> = (0..list.len()).filter(|&i| same(&list[i])).collect();
            let mut group: Vec<Favorite> = slots.iter().map(|&i| list[i].clone()).collect();
            let Some(from) = group.iter().position(|f| f.id == id) else {
                return false;
            };
            let row = group.remove(from);
            if mv == FavoriteMove::Top {
                group.insert(0, row);
            } else {
                group.push(row);
            }
            for (slot, fav) in slots.into_iter().zip(group) {
                list[slot] = fav;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fav(n: u128, web: bool) -> Favorite {
        Favorite {
            id: FavoriteId(Uuid::from_u128(n)),
            owner_id: "o".into(),
            node_id: None,
            url: web.then(|| format!("https://example.com/{n}")),
            label: n.to_string(),
            position: 0,
            created_at: Timestamp::now(),
        }
    }

    fn order(list: &[Favorite]) -> Vec<u128> {
        list.iter().map(|f| f.id.0.as_u128()).collect()
    }

    fn id(n: u128) -> FavoriteId {
        FavoriteId(Uuid::from_u128(n))
    }

    // Nodes 1..=4, web links 10 and 11 interleaved.
    fn mixed() -> Vec<Favorite> {
        vec![
            fav(1, false),
            fav(10, true),
            fav(2, false),
            fav(3, false),
            fav(11, true),
            fav(4, false),
        ]
    }

    #[test]
    fn move_to_top_takes_one_step_from_the_bottom_of_its_group() {
        let mut list = mixed();
        assert!(move_favorite(&mut list, id(4), FavoriteMove::Top));
        assert_eq!(order(&list), vec![4, 10, 1, 2, 11, 3]);
    }

    #[test]
    fn move_to_bottom_is_the_mirror() {
        let mut list = mixed();
        assert!(move_favorite(&mut list, id(1), FavoriteMove::Bottom));
        assert_eq!(order(&list), vec![2, 10, 3, 4, 11, 1]);
    }

    #[test]
    fn the_other_group_keeps_its_places() {
        let mut list = mixed();
        move_favorite(&mut list, id(3), FavoriteMove::Top);
        let web: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, f)| f.url.is_some())
            .map(|(i, _)| i)
            .collect();
        assert_eq!(web, vec![1, 4]);
        assert_eq!(order(&list), vec![3, 10, 1, 2, 11, 4]);
    }

    #[test]
    fn a_web_link_moves_among_web_links_only() {
        let mut list = mixed();
        assert!(move_favorite(&mut list, id(11), FavoriteMove::Top));
        assert_eq!(order(&list), vec![1, 11, 2, 3, 10, 4]);
    }

    #[test]
    fn one_place_moves_are_unchanged_swaps() {
        let mut list = mixed();
        assert!(move_favorite(&mut list, id(3), FavoriteMove::Up));
        assert_eq!(order(&list), vec![1, 10, 3, 2, 11, 4]);
        assert!(move_favorite(&mut list, id(3), FavoriteMove::Down));
        assert_eq!(order(&list), order(&mixed()));
        assert!(move_favorite(&mut list, id(1), FavoriteMove::Down));
        assert_eq!(order(&list), vec![2, 10, 1, 3, 11, 4]);
    }

    #[test]
    fn nothing_moves_past_an_end_or_for_an_unknown_id() {
        let mut list = mixed();
        assert!(!move_favorite(&mut list, id(1), FavoriteMove::Top));
        assert!(!move_favorite(&mut list, id(1), FavoriteMove::Up));
        assert!(!move_favorite(&mut list, id(4), FavoriteMove::Bottom));
        assert!(!move_favorite(&mut list, id(4), FavoriteMove::Down));
        assert!(!move_favorite(&mut list, id(10), FavoriteMove::Top));
        assert!(!move_favorite(&mut list, id(99), FavoriteMove::Top));
        assert_eq!(order(&list), order(&mixed()));
    }
}
