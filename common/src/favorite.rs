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
