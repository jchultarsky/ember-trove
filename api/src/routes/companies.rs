//! `/companies` (S10a, #368; ONTOLOGY §8): the caller's own registry of
//! organisations.
//!
//! SECURITY (ONTOLOGY §14):
//! - Owner-only with **no admin bypass**: every handler passes
//!   `&claims.sub`, never `subject_scope`, and the repo matches it. Another
//!   account's company is a 404 for everyone, an admin included, the same
//!   as one that does not exist.
//! - No route takes typed text in its query string: the list answers all
//!   of the caller's companies and the page filters them, and the domain
//!   check is a POST. A query string reaches logs.
//! - Nothing of a company is logged, written to History, sent to a
//!   webhook, indexed for search or exported.
//! - A shared domain is a **warning**: no save is refused or answered 409
//!   for it (§8.1).

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use common::{
    auth::AuthClaims,
    company::{
        Company, CompanyError, CompanyInput, CompanyRef, CompanySummary, CompanyUpdate,
        MAX_WEBSITE, SameDomainQuery, ViewedCompany, domain_key, normalize,
    },
    id::CompanyId,
};
use uuid::Uuid;

use crate::{error::ApiError, state::AppState};

/// `/api/companies`
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_companies).post(create_company))
        // Before `/{id}`: a literal segment, and a POST only.
        .route("/same-domain", post(same_domain))
        .route(
            "/{id}",
            get(get_company).put(update_company).delete(delete_company),
        )
}

/// A validation message names a field and a limit, never a value.
fn invalid(e: CompanyError) -> ApiError {
    ApiError::Validation(e.to_string())
}

/// GET /companies: all of the caller's companies, by name, as cards.
async fn list_companies(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<CompanySummary>>, ApiError> {
    Ok(Json(state.companies.list(&claims.sub).await?))
}

/// POST /companies: create one. Never refused for its domain.
async fn create_company(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(input): Json<CompanyInput>,
) -> Result<(StatusCode, Json<Company>), ApiError> {
    let input = normalize(input).map_err(invalid)?;
    let company = state.companies.create(&claims.sub, &input).await?;
    Ok((StatusCode::CREATED, Json(company)))
}

/// GET /companies/{id}: the company, and the caller's other companies at
/// the same domain.
async fn get_company(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<ViewedCompany>, ApiError> {
    let id = CompanyId(id);
    // The company first: an id that is not the caller's answers 404
    // before anything else is read.
    let company = state.companies.get(&claims.sub, id).await?;
    let same_domain = match company.website.as_deref().and_then(domain_key) {
        Some(key) => {
            state
                .companies
                .same_domain(&claims.sub, &key, Some(id))
                .await?
        }
        None => Vec::new(),
    };
    Ok(Json(ViewedCompany {
        company,
        same_domain,
    }))
}

/// PUT /companies/{id}: replace the fields, if the company is still at
/// the version the sender read.
///
/// - 404: not the caller's, or not there (one answer for both).
/// - 412: it changed since. Nothing is written.
/// - 422: a field is not valid. Decided from the request alone, before
///   any lookup, so it says nothing about a company.
async fn update_company(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(update): Json<CompanyUpdate>,
) -> Result<Json<Company>, ApiError> {
    let input = normalize(update.company).map_err(invalid)?;
    Ok(Json(
        state
            .companies
            .update(
                &claims.sub,
                CompanyId(id),
                &input,
                update.expected_updated_at,
            )
            .await?,
    ))
}

/// DELETE /companies/{id}.
async fn delete_company(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.companies.delete(&claims.sub, CompanyId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /companies/same-domain: the caller's companies whose website has
/// the domain of the one typed, for the editor's warning before a save.
/// The website travels in the body. An address with no host to read, or
/// one longer than a website may be, has no domain: the answer is empty,
/// as it is when nobody else is there.
async fn same_domain(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(q): Json<SameDomainQuery>,
) -> Result<Json<Vec<CompanyRef>>, ApiError> {
    if q.website.chars().count() > MAX_WEBSITE {
        return Ok(Json(Vec::new()));
    }
    let Some(key) = domain_key(&q.website) else {
        return Ok(Json(Vec::new()));
    };
    Ok(Json(
        state
            .companies
            .same_domain(&claims.sub, &key, q.exclude)
            .await?,
    ))
}
