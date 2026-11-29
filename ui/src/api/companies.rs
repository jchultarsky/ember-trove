//! Companies (S10a, #368): the caller's own registry of organisations.
//!
//! No call here puts typed text in a query string: the list answers every
//! company and the page filters it, and the domain check posts the website
//! in its body. A query string reaches logs.

use chrono::{DateTime, Utc};
use common::{
    company::{
        Company, CompanyInput, CompanyRef, CompanySummary, CompanyUpdate, SameDomainQuery,
        ViewedCompany,
    },
    id::CompanyId,
};

use super::{delete_empty, get_json, post_json, put_json};
use crate::error::UiError;

/// All of the caller's companies, by name, as cards.
pub async fn fetch_companies() -> Result<Vec<CompanySummary>, UiError> {
    get_json("/companies").await
}

/// A company, and the caller's other companies at the same domain.
pub async fn fetch_company(id: CompanyId) -> Result<ViewedCompany, UiError> {
    get_json(&format!("/companies/{id}")).await
}

pub async fn create_company(input: &CompanyInput) -> Result<Company, UiError> {
    post_json("/companies", input).await
}

/// Replace a company's fields. `based_on` is its `updated_at` as the page
/// read it, sent back digit for digit: the API answers 412 when the
/// company has been changed since, and writes nothing.
pub async fn update_company(
    id: CompanyId,
    input: &CompanyInput,
    based_on: DateTime<Utc>,
) -> Result<Company, UiError> {
    put_json(
        &format!("/companies/{id}"),
        &CompanyUpdate {
            company: input.clone(),
            expected_updated_at: based_on,
        },
    )
    .await
}

pub async fn delete_company(id: CompanyId) -> Result<(), UiError> {
    delete_empty(&format!("/companies/{id}")).await
}

/// The caller's companies whose website has the domain of `website`,
/// without `exclude` (the one being edited). For the editor's warning: a
/// save is never refused for a shared domain.
pub async fn companies_at_domain(
    website: &str,
    exclude: Option<CompanyId>,
) -> Result<Vec<CompanyRef>, UiError> {
    post_json(
        "/companies/same-domain",
        &SameDomainQuery {
            website: website.to_string(),
            exclude,
        },
    )
    .await
}
