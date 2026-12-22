//! The token path of `require_auth` (#412; rules in `common::api_token`).
//!
//! SECURITY:
//! - The claims carry **no roles**: an admin's token is an ordinary
//!   account, so `subject_scope` filters by owner and `require_admin`
//!   refuses.
//! - The route must be in `common::api_token::ROUTES` for one of the
//!   token's scopes, or be `SELF_ROUTE` (the token's own record); anything
//!   else is 403, routes added later included (`token_may_call`).
//! - The secret is never logged or stored: only its SHA-256 is looked up,
//!   and the log line names the token's id.

use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use common::{
    api_token::{Refusal, Scope, TokenStatus, scope_for, status_at, token_may_call, well_formed},
    auth::AuthClaims,
    usage::ApiRoute,
    when::Timestamp,
};
use sha2::{Digest, Sha256};

use crate::{error::ApiError, repo::api_token::TokenAuth, state::AppState};

/// Marks a request made with a token: the token routes refuse it, and a
/// note it adds is marked with it (stage 2).
#[derive(Debug, Clone)]
pub struct TokenCaller {
    pub id: uuid::Uuid,
    pub name: String,
    /// What the token may do. The auth layer has already checked the
    /// route; a route reads this only for a rule that depends on the
    /// request (closing a project needs `projects:close`, #465).
    pub scopes: Vec<Scope>,
}

impl TokenCaller {
    #[must_use]
    pub fn via(&self) -> common::note::ViaToken {
        common::note::ViaToken {
            id: self.id,
            name: self.name.clone(),
        }
    }
}

/// The SHA-256 of a secret, as stored.
#[must_use]
pub fn hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// The claims a token's call runs with: its owner, and **no role**, so an
/// admin's token is an ordinary account.
#[must_use]
pub fn claims_for(token: &TokenAuth) -> AuthClaims {
    AuthClaims {
        sub: token.owner_id.clone(),
        email: None,
        name: None,
        roles: vec![],
        exp: token.expires_at.unix_seconds(),
    }
}

/// The 403 for a route outside a token's scopes, naming the scope that
/// would open it, or saying no token may call it (#412, Muse's review).
/// The scope table is in the code and on the tokens page: no secret.
/// With `hint`, what to call instead (#451: a read of people points to
/// the directory).
fn refusal_words(needed: Option<Scope>, hint: Option<&str>) -> String {
    let words = match needed {
        Some(s) => format!(
            "this token's scopes don't include this route; it needs {}",
            s.as_str()
        ),
        None => "this token's scopes don't include this route; no token may call it".to_string(),
    };
    match hint {
        Some(h) => format!("{words}. {h}"),
        None => words,
    }
}

fn refused(r: Refusal) -> ApiError {
    ApiError::Unauthorized(r.code().to_string())
}

pub async fn authenticate(
    state: &AppState,
    value: &str,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if !well_formed(value) {
        return Err(refused(Refusal::Invalid));
    }
    let Some(token) = state.api_tokens.authenticate(&hash(value)).await? else {
        return Err(refused(Refusal::Invalid));
    };
    match status_at(token.expires_at, token.revoked_at, Timestamp::now()) {
        TokenStatus::Active => {}
        TokenStatus::Expired => return Err(refused(Refusal::Expired)),
        TokenStatus::Revoked => return Err(refused(Refusal::Revoked)),
    }
    let method = request.method().as_str().to_string();
    let pattern = request
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string());
    let route =
        crate::routes::metrics::route_label(&method, request.extensions().get::<MatchedPath>());
    let allowed = pattern
        .as_deref()
        .is_some_and(|p| token_may_call(&token.scopes, &method, p));
    if !allowed {
        tracing::info!(token_id = %token.id, route, "api token refused: route not in its scopes");
        let _ = state.api_tokens.touch(token.id, &route, 403).await;
        state.count_api_call(ApiRoute::of(&method, pattern.as_deref()), 403);
        // The path as asked, not the route it matched: `POST
        // /people/lookup` matches `/people/{id}`.
        let path = request.uri().path().to_string();
        return Err(ApiError::Forbidden(refusal_words(
            pattern.as_deref().and_then(|p| scope_for(&method, p)),
            common::api_token::instead(&method, &path),
        )));
    }
    request.extensions_mut().insert(claims_for(&token));
    request.extensions_mut().insert(TokenCaller {
        id: token.id,
        name: token.name.clone(),
        scopes: token.scopes.clone(),
    });
    let response = next.run(request).await;
    let status = response.status().as_u16();
    state.count_api_call(ApiRoute::of(&method, pattern.as_deref()), status);
    // What it did, where the route alone says so, under the app's own name
    // for it; the task and project-state handlers count theirs.
    if status < 400
        && let Some(action) = pattern
            .as_deref()
            .and_then(|p| common::usage::Action::of_token_route(&method, p))
    {
        state.count_token_action(action);
    }
    tracing::info!(token_id = %token.id, route, status, "api token call");
    if let Err(e) = state
        .api_tokens
        .touch(token.id, &route, i32::from(status))
        .await
    {
        tracing::warn!(?e, token_id = %token.id, "api token last-used update failed");
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_admins_token_carries_no_role() {
        let t = TokenAuth {
            id: uuid::Uuid::new_v4(),
            owner_id: "f1eb2590-0091-70e4-d9b3-24e4a23d24d1".into(),
            name: "t".into(),
            scopes: vec![common::api_token::Scope::NodesRead],
            expires_at: Timestamp::now(),
            revoked_at: None,
        };
        let c = claims_for(&t);
        assert!(c.roles.is_empty());
        assert!(!crate::auth::permissions::is_admin(&c));
        assert_eq!(
            crate::auth::permissions::subject_scope(&c),
            Some(t.owner_id.as_str())
        );
    }

    #[test]
    fn a_refusal_names_the_scope_that_would_open_the_route() {
        assert_eq!(
            refusal_words(Some(Scope::TasksWrite), None),
            "this token's scopes don't include this route; it needs tasks:write"
        );
        assert!(refusal_words(None, None).ends_with("no token may call it"));
    }

    #[test]
    fn the_hash_is_sha256_of_the_whole_secret() {
        assert_eq!(
            hex::encode(hash("abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
