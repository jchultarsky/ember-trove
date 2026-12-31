use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, patch},
};
use common::{
    auth::AuthClaims,
    favorite::{
        CreateFavoriteRequest, Favorite, ORDER_ON_ITS_OWN_ROUTE, ReorderFavoritesRequest,
        token_reorder, token_sees,
    },
    id::{FavoriteId, NodeId},
};
use uuid::Uuid;

use crate::{
    auth::{
        api_token::TokenCaller,
        permissions::{missing, require_viewer},
    },
    error::ApiError,
    state::AppState,
};

/// A token's call, if it is one (#472): it works with node favorites only.
type Token = Option<Extension<TokenCaller>>;

/// What a token is told when it names a favorite it may not see (a web
/// link): the same answer as one that doesn't exist.
fn not_found() -> ApiError {
    missing("favorite")
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_favorites).post(create_favorite))
        .route("/{id}", delete(delete_favorite))
        .route("/reorder", patch(reorder_favorites))
}

// ── Handlers ──────────────────────────────────────────────────────────────────

/// GET /favorites — list the caller's favorites ordered by position.
///
/// A token is answered the node favorites only (`favorite::token_sees`).
async fn list_favorites(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    token: Token,
) -> Result<Json<Vec<Favorite>>, ApiError> {
    let mut favs = state.favorites.list(&claims.sub).await?;
    if token.is_some() {
        favs.retain(token_sees);
    }
    Ok(Json(favs))
}

/// `POST /favorites`' body: the favorite, and `position`, read only to
/// refuse it (#574). A field of its own here, not on
/// `CreateFavoriteRequest`, which the app builds and never sends it in.
#[derive(serde::Deserialize)]
struct CreateFavoriteBody {
    #[serde(flatten)]
    req: CreateFavoriteRequest,
    #[serde(default)]
    position: Option<serde_json::Value>,
}

/// POST /favorites — add a new favorite (node or URL), at the end of the
/// list. The order is `PATCH /favorites/reorder`'s: a `position` here is
/// refused from the request alone, for a session and a token alike.
///
/// A node favorite needs view rights on the node (§14, #228): its list
/// shows the node's live title. A missing node is a 403 like a hidden one,
/// so the answer never says whether an id exists.
///
/// A token adds a node favorite only, refused from the request alone.
async fn create_favorite(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    token: Token,
    Json(body): Json<CreateFavoriteBody>,
) -> Result<(StatusCode, Json<Favorite>), ApiError> {
    if body.position.is_some() {
        return Err(ApiError::Validation(ORDER_ON_ITS_OWN_ROUTE.to_string()));
    }
    let req = body.req;
    if token.is_some() && (req.url.is_some() || req.node_id.is_none()) {
        return Err(ApiError::Validation(TOKEN_NODES_ONLY.to_string()));
    }
    if let Some(node_id) = req.node_id {
        require_viewer(state.permissions.as_ref(), &claims, NodeId(node_id)).await?;
    }
    // A link favourite is opened by the app: http and https only, as for a
    // node's links (`common::node_link::is_web_url`).
    if let Some(url) = &req.url
        && !common::node_link::is_web_url(url)
    {
        return Err(ApiError::Validation(
            "url: must start with http:// or https://".to_string(),
        ));
    }
    let fav = state.favorites.create(&claims.sub, req).await?;
    Ok((StatusCode::CREATED, Json(fav)))
}

/// DELETE /favorites/:id — remove a favorite.
///
/// A token removes a node favorite only; a web link reads to it as missing.
async fn delete_favorite(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    token: Token,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if token.is_some() {
        let favs = state.favorites.list(&claims.sub).await?;
        if !favs.iter().any(|f| f.id.0 == id && token_sees(f)) {
            return Err(not_found());
        }
    }
    state.favorites.delete(FavoriteId(id), &claims.sub).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// PATCH /favorites/reorder — reorder by sending the full ordered ID list.
///
/// A token sends the order of the node favorites it sees, each once; the
/// web links keep their slots (`favorite::token_reorder`).
async fn reorder_favorites(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    token: Token,
    Json(req): Json<ReorderFavoritesRequest>,
) -> Result<Json<Vec<Favorite>>, ApiError> {
    let ids = if token.is_some() {
        let favs = state.favorites.list(&claims.sub).await?;
        token_reorder(&favs, &req.ids)
            .ok_or_else(|| ApiError::Validation(TOKEN_ORDER.to_string()))?
    } else {
        req.ids
    };
    let ids: Vec<FavoriteId> = ids.into_iter().map(FavoriteId).collect();
    let mut favs = state.favorites.reorder(&claims.sub, &ids).await?;
    if token.is_some() {
        favs.retain(token_sees);
    }
    Ok(Json(favs))
}

/// A token's favorite is a node (#472).
const TOKEN_NODES_ONLY: &str = "a token may add a node favorite only (node_id, no url)";

/// A token's order names each of its node favorites once.
const TOKEN_ORDER: &str =
    "ids: a token's order must name each node favorite (GET /favorites) exactly once";
