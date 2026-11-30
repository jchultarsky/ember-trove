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

/// The company lines typed on the caller's people (S10b): each line, who
/// carries it, and the caller's companies of that name. A read.
pub async fn fetch_line_suggestions() -> Result<Vec<common::company_link::LineSuggestion>, UiError>
{
    get_json("/companies/suggestions").await
}

/// Link everyone who carries `line` to `company` (`None`: a new company
/// named as the line) and take the line off them. The line travels in
/// the body.
pub async fn link_company_line(
    line: &str,
    company: Option<CompanyId>,
) -> Result<common::company_link::LinkedLine, UiError> {
    post_json(
        "/companies/link-line",
        &common::company_link::LinkLineRequest {
            line: line.to_string(),
            company,
        },
    )
    .await
}

// ── Account numbers (S10c, #376) ────────────────────────────────────────────
//
// A number travels in a request's or an answer's body only, never in a
// URL, and is never written to this device's storage.

/// A company's account numbers as a list shows them: labels, no numbers.
pub async fn fetch_company_accounts(
    company: CompanyId,
) -> Result<common::company_account::CompanyAccounts, UiError> {
    get_json(&format!("/companies/{company}/accounts")).await
}

pub async fn add_company_account(
    company: CompanyId,
    input: &common::company_account::AccountInput,
) -> Result<common::company_account::CompanyAccount, UiError> {
    post_json(&format!("/companies/{company}/accounts"), input).await
}

/// The label, and the number when `number` is given.
pub async fn update_company_account(
    company: CompanyId,
    account: common::id::CompanyAccountId,
    update: &common::company_account::AccountUpdate,
) -> Result<common::company_account::CompanyAccount, UiError> {
    put_json(&format!("/companies/{company}/accounts/{account}"), update).await
}

/// The number itself: a POST, so it is in no URL and no cached answer.
pub async fn reveal_company_account(
    company: CompanyId,
    account: common::id::CompanyAccountId,
) -> Result<String, UiError> {
    let shown: common::company_account::RevealedNumber = post_json(
        &format!("/companies/{company}/accounts/{account}/reveal"),
        &(),
    )
    .await?;
    Ok(shown.number)
}

pub async fn remove_company_account(
    company: CompanyId,
    account: common::id::CompanyAccountId,
) -> Result<(), UiError> {
    delete_empty(&format!("/companies/{company}/accounts/{account}")).await
}
