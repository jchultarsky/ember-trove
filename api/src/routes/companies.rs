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
//! - S10b: the people of a company, and the suggestions made from the
//!   company lines typed on people, are the caller's own as well. A line
//!   travels in a body, never in a query string, and no company is made
//!   from one without the caller's own request (`POST /link-line`).
//! - S10c: a company's **account numbers** are encrypted at rest with
//!   the installation's data key (`crate::data_key`), here, before the
//!   repo sees them. A number is answered by one route only, a POST
//!   (`…/reveal`), with `Cache-Control: no-store`: it is in no list, no
//!   URL and no cached answer. Nothing about one is logged but its id.
//!   Without a data key the feature is off (422), never plain text.

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post, put},
};
use common::{
    auth::AuthClaims,
    company::{
        Company, CompanyError, CompanyInput, CompanyRef, CompanySummary, CompanyUpdate,
        MAX_WEBSITE, SameDomainQuery, ViewedCompany, domain_key, normalize,
    },
    company_account::{
        AccountError, AccountInput, AccountUpdate, CompanyAccount, CompanyAccounts, RevealedNumber,
        UNAVAILABLE, UNREADABLE, normalize_label, normalize_number,
    },
    company_link::{LineSuggestion, LinkLineRequest, LinkedLine},
    id::{CompanyAccountId, CompanyId},
};
use uuid::Uuid;

use crate::{
    data_key::{Keyring, Place},
    error::ApiError,
    repo::company_account::{AccountRow, Sealed},
    state::AppState,
};

/// `/api/companies`
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_companies).post(create_company))
        // Before `/{id}`: a literal segment, and a POST only.
        .route("/same-domain", post(same_domain))
        .route("/suggestions", get(line_suggestions))
        .route("/link-line", post(link_line))
        .route(
            "/{id}",
            get(get_company).put(update_company).delete(delete_company),
        )
        .route("/{id}/accounts", get(list_accounts).post(add_account))
        .route(
            "/{id}/accounts/{account_id}",
            put(update_account).delete(remove_account),
        )
        // A POST: the number is in no URL and in no answer a browser or
        // the service worker keeps.
        .route("/{id}/accounts/{account_id}/reveal", post(reveal_account))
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
    // Its people, the caller's own (the repo binds the owner again).
    let people = state.company_links.for_company(&claims.sub, id).await?;
    // How many account numbers it holds (S10c): the count only.
    let account_numbers = state.company_accounts.list(&claims.sub, id).await?.len();
    Ok(Json(ViewedCompany {
        company,
        same_domain,
        people,
        account_numbers,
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

/// DELETE /companies/{id}. Its links go with it, and each person linked
/// to it who has no company line gets its name back as one (S10b).
/// 409 when the rows are held by another change: try again.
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

/// GET /companies/suggestions: the company lines typed on the caller's
/// people, each with who carries it and the caller's companies of that
/// name (S10b). A read: nothing is made from a line until its owner asks.
async fn line_suggestions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<LineSuggestion>>, ApiError> {
    Ok(Json(state.company_links.suggestions(&claims.sub).await?))
}

/// POST /companies/link-line: link everyone who carries a line to one
/// company (the caller's own, or a new one named as the line) and take
/// the line off them. One transaction.
///
/// - 422: the line is blank or too long (decided from the request
///   alone), nobody carries it, or the account can hold no more
///   companies.
/// - 404: the company is not the caller's, or not there (one answer).
/// - 409: the rows are held by another change. Try again.
async fn link_line(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<LinkLineRequest>,
) -> Result<Json<LinkedLine>, ApiError> {
    // A field and a limit, never the line.
    let line = req
        .line()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    Ok(Json(
        state
            .company_links
            .link_line(&claims.sub, line, req.company)
            .await?,
    ))
}

// ── Account numbers (S10c, #376) ────────────────────────────────────────────

fn invalid_account(e: AccountError) -> ApiError {
    ApiError::Validation(e.to_string())
}

/// The installation's data key, or the refusal that says the feature is
/// off. Decided from the installation alone: it says nothing about a
/// company.
fn data_key(state: &AppState) -> Result<&Keyring, ApiError> {
    state
        .data_key
        .as_deref()
        .ok_or_else(|| ApiError::Validation(UNAVAILABLE.to_string()))
}

/// What a number is sealed for: this account, this company, this row.
/// Bytes copied to another row or account do not open.
fn seal(
    keys: &Keyring,
    owner: &str,
    company: CompanyId,
    account: CompanyAccountId,
    number: &str,
) -> Result<Sealed, ApiError> {
    let ids = [company.0, account.0];
    // Always with the current key: the previous one only reads.
    let key = keys.current();
    let bytes = key
        .seal(account_place(owner, &ids), number)
        .map_err(|_| ApiError::Internal("sealing an account number failed".to_string()))?;
    Ok(Sealed {
        bytes,
        key_fingerprint: key.fingerprint(),
    })
}

/// Part of every stored number's associated data: never change it.
const ACCOUNT_KIND: &str = "company_account";

/// What a number is sealed for: `ids` are its company's and its own.
/// Shared with the rotation (`crate::key_rotation`), which must open and
/// seal each number for exactly the place the routes do.
pub(crate) fn account_place<'a>(owner: &'a str, ids: &'a [Uuid; 2]) -> Place<'a> {
    Place {
        kind: ACCOUNT_KIND,
        owner,
        ids,
    }
}

/// `readable`: one of this installation's keys made it (during a
/// rotation, the previous key too).
fn listed(row: AccountRow, keys: Option<&Keyring>) -> CompanyAccount {
    CompanyAccount {
        id: row.id,
        label: row.label,
        readable: keys.is_some_and(|k| k.reads(row.key_fingerprint)),
        updated_at: row.updated_at,
    }
}

/// GET /companies/{id}/accounts: the labels of the company's account
/// numbers, never the numbers. 404 unless the company is the caller's.
async fn list_accounts(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<CompanyAccounts>, ApiError> {
    let rows = state
        .company_accounts
        .list(&claims.sub, CompanyId(id))
        .await?;
    let keys = state.data_key.as_deref();
    Ok(Json(CompanyAccounts {
        available: keys.is_some(),
        accounts: rows.into_iter().map(|r| listed(r, keys)).collect(),
    }))
}

/// POST /companies/{id}/accounts: add one.
///
/// - 422: a field is not valid, the installation has no data key, or the
///   company is full. The first two are decided before any lookup.
/// - 404: the company is not the caller's, or not there.
async fn add_account(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(input): Json<AccountInput>,
) -> Result<(StatusCode, Json<CompanyAccount>), ApiError> {
    let label = normalize_label(&input.label).map_err(invalid_account)?;
    let number = normalize_number(&input.number).map_err(invalid_account)?;
    let key = data_key(&state)?;
    let company = CompanyId(id);
    // The row's id is part of what the number is sealed for, so it is
    // chosen here.
    let account = CompanyAccountId::new();
    let sealed = seal(key, &claims.sub, company, account, &number)?;
    let row = state
        .company_accounts
        .create(&claims.sub, company, account, &label, &sealed)
        .await?;
    Ok((StatusCode::CREATED, Json(listed(row, Some(key)))))
}

/// PUT /companies/{id}/accounts/{account_id}: the label, and the number
/// when one is sent. A label alone needs no data key.
async fn update_account(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, account_id)): Path<(Uuid, Uuid)>,
    Json(update): Json<AccountUpdate>,
) -> Result<Json<CompanyAccount>, ApiError> {
    let label = normalize_label(&update.label).map_err(invalid_account)?;
    let company = CompanyId(id);
    let account = CompanyAccountId(account_id);
    let sealed = match update.number.as_deref() {
        Some(number) => {
            let number = normalize_number(number).map_err(invalid_account)?;
            Some(seal(
                data_key(&state)?,
                &claims.sub,
                company,
                account,
                &number,
            )?)
        }
        None => None,
    };
    let row = state
        .company_accounts
        .update(&claims.sub, company, account, &label, sealed.as_ref())
        .await?;
    Ok(Json(listed(row, state.data_key.as_deref())))
}

/// POST /companies/{id}/accounts/{account_id}/reveal: the number.
///
/// - 422: the installation has no data key (before any lookup), or the
///   number was stored under another key.
/// - 404: not a number of a company of the caller's.
async fn reveal_account(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, account_id)): Path<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let key = data_key(&state)?;
    let company = CompanyId(id);
    let account = CompanyAccountId(account_id);
    let sealed = state
        .company_accounts
        .sealed(&claims.sub, company, account)
        .await?;
    let unreadable = || ApiError::Validation(UNREADABLE.to_string());
    // The key that made it: during a rotation, maybe the previous one.
    let opener = key
        .for_fingerprint(sealed.key_fingerprint)
        .ok_or_else(unreadable)?;
    let ids = [company.0, account.0];
    let number = opener
        .open(account_place(&claims.sub, &ids), &sealed.bytes)
        .map_err(|_| {
            // This key's fingerprint, and still it does not open: the
            // bytes were changed or moved. The id only: nothing else.
            tracing::warn!(account = %account, "a stored account number did not open");
            unreadable()
        })?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(RevealedNumber { number }),
    ))
}

/// DELETE /companies/{id}/accounts/{account_id}. Needs no data key.
async fn remove_account(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, account_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    state
        .company_accounts
        .remove(&claims.sub, CompanyId(id), CompanyAccountId(account_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
