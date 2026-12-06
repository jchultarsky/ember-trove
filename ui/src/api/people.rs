//! People and memberships (#147).

use common::when::{Date, Timestamp};
use common::{
    id::{MembershipId, NodeId, PersonId},
    person::{
        DuplicateWarning, MembershipInput, MembershipUpdate, MembershipView, Person, PersonInput,
        PersonUsage, RoleCount,
    },
    person_merge::{MergePlan, MergeRequest},
};
use gloo_net::http::Request;

use super::{api_url, delete_empty, get_json, parse_json, post_json, put_json, send_authed};
use crate::error::UiError;

/// The caller's own people whose birthday falls between two days, both
/// included (S11b). Days only: nothing typed is in the address.
pub async fn fetch_birthdays(
    from: Date,
    to: Date,
) -> Result<Vec<common::birthday::BirthdayOn>, UiError> {
    get_json(&format!("/people/birthdays?from={from}&to={to}")).await
}

/// The caller's people; `q` filters on name, company, email and phone.
pub async fn fetch_people(q: Option<&str>) -> Result<Vec<Person>, UiError> {
    match q.map(str::trim).filter(|q| !q.is_empty()) {
        // The typed text goes in a body, never in a URL (2026-12-03).
        Some(q) => {
            super::post_json(
                "/people/search",
                &serde_json::json!({ "q": q, "limit": 500 }),
            )
            .await
        }
        None => get_json("/people?limit=500").await,
    }
}

/// At most `limit` of the caller's people matching `q` (global search).
pub async fn search_people(q: &str, limit: u32) -> Result<Vec<Person>, UiError> {
    super::post_json(
        "/people/search",
        &serde_json::json!({ "q": q.trim(), "limit": limit }),
    )
    .await
}

pub async fn fetch_person(id: PersonId) -> Result<Person, UiError> {
    get_json(&format!("/people/{id}")).await
}

/// What saving a person (create or update) did: saved it, or was refused
/// because an email address already belongs to someone else in the
/// registry (S8a; ONTOLOGY §7.1: the same address is the same person).
/// There is no saving anyway.
pub enum SavePerson {
    Saved(Person),
    /// The API's 409: the caller's own people who have the address. It
    /// can be empty, when whoever took it was removed a moment later.
    Collides(DuplicateWarning),
}

pub async fn create_person(input: &PersonInput) -> Result<SavePerson, UiError> {
    let url = api_url("/people");
    let resp = send_authed(|| {
        Request::post(&url)
            .json(input)
            .map_err(|e| UiError::Parse(e.to_string()))
    })
    .await?;
    if resp.status() == 409 {
        let warning = resp
            .json::<DuplicateWarning>()
            .await
            .map_err(|e| UiError::Parse(e.to_string()))?;
        return Ok(SavePerson::Collides(warning));
    }
    parse_json(resp)
        .await
        .map(SavePerson::Saved)
        .inspect(|_| crate::usage::did(common::usage::Action::PersonAdded))
}

/// The body of a person's save: the fields, and the version they were
/// edited from (S8c). `None` sends no version, as before.
fn save_body(
    input: &PersonInput,
    based_on: Option<Timestamp>,
) -> Result<serde_json::Value, UiError> {
    let mut body = serde_json::to_value(input).map_err(|e| UiError::Parse(e.to_string()))?;
    if let (Some(at), Some(fields)) = (based_on, body.as_object_mut()) {
        fields.insert(
            "expected_updated_at".to_string(),
            serde_json::Value::String(at.rfc3339()),
        );
    }
    Ok(body)
}

/// Save a person. Like create, an address **added** here that someone
/// else in the registry has refuses the save.
///
/// `based_on`: the person's `updated_at` as this page read them (S8c).
/// The API answers 412 when they have been changed since, by another
/// tab or by a merge, and nothing is written.
pub async fn update_person(
    id: PersonId,
    input: &PersonInput,
    based_on: Option<Timestamp>,
) -> Result<SavePerson, UiError> {
    let url = api_url(&format!("/people/{id}"));
    let body = save_body(input, based_on)?;
    let resp = send_authed(|| {
        Request::put(&url)
            .json(&body)
            .map_err(|e| UiError::Parse(e.to_string()))
    })
    .await?;
    if resp.status() == 409 {
        let warning = resp
            .json::<DuplicateWarning>()
            .await
            .map_err(|e| UiError::Parse(e.to_string()))?;
        return Ok(SavePerson::Collides(warning));
    }
    parse_json(resp).await.map(SavePerson::Saved)
}

/// What merging `gone` into `kept` would do (S8c). Nothing is written.
pub async fn merge_preview(kept: PersonId, gone: PersonId) -> Result<MergePlan, UiError> {
    get_json(&format!("/people/{kept}/merge?from={gone}")).await
}

/// Merge `gone` into `kept`, if `confirm` is still the plan's token. A
/// 412 means the plan changed: ask for it again and show it.
pub async fn merge_people(
    kept: PersonId,
    gone: PersonId,
    confirm: &str,
) -> Result<Person, UiError> {
    post_json(
        &format!("/people/{kept}/merge"),
        &MergeRequest {
            from: gone,
            confirm: confirm.to_string(),
        },
    )
    .await
}

pub async fn delete_person(id: PersonId) -> Result<(), UiError> {
    delete_empty(&format!("/people/{id}")).await
}

pub async fn fetch_person_usages(id: PersonId) -> Result<Vec<PersonUsage>, UiError> {
    get_json(&format!("/people/{id}/usages")).await
}

/// "Mentioned in" (S9): the nodes whose text mentions this person,
/// among those the caller can open.
pub async fn fetch_person_mentions(
    id: PersonId,
) -> Result<Vec<common::mention::PersonMention>, UiError> {
    get_json(&format!("/people/{id}/mentions")).await
}

pub async fn fetch_role_suggestions() -> Result<Vec<RoleCount>, UiError> {
    get_json("/people/roles").await
}

pub async fn fetch_node_people(node: NodeId) -> Result<Vec<MembershipView>, UiError> {
    get_json(&format!("/nodes/{node}/people")).await
}

pub async fn add_node_person(
    node: NodeId,
    input: &MembershipInput,
) -> Result<MembershipView, UiError> {
    post_json(&format!("/nodes/{node}/people"), input).await
}

pub async fn update_node_person(
    node: NodeId,
    id: MembershipId,
    input: &MembershipUpdate,
) -> Result<MembershipView, UiError> {
    put_json(&format!("/nodes/{node}/people/{id}"), input).await
}

pub async fn remove_node_person(node: NodeId, id: MembershipId) -> Result<(), UiError> {
    delete_empty(&format!("/nodes/{node}/people/{id}")).await
}

// ── Companies a person is linked to (S10b, #373) ─────────────────────────────

/// The companies a person is linked to, with their title at each.
pub async fn fetch_person_companies(
    id: PersonId,
) -> Result<Vec<common::company_link::PersonCompany>, UiError> {
    get_json(&format!("/people/{id}/companies")).await
}

/// Every link of the caller's, for a list of people that shows where
/// each one is.
pub async fn fetch_company_links() -> Result<Vec<common::company_link::CompanyLink>, UiError> {
    get_json("/people/company-links").await
}

/// Link a person to a company, or set the title of the link they have.
/// Answers the person's links as they are now.
pub async fn link_person_company(
    person: PersonId,
    company: common::id::CompanyId,
    title: Option<String>,
) -> Result<Vec<common::company_link::PersonCompany>, UiError> {
    put_json(
        &format!("/people/{person}/companies/{company}"),
        &common::company_link::LinkInput { title },
    )
    .await
}

pub async fn unlink_person_company(
    person: PersonId,
    company: common::id::CompanyId,
) -> Result<(), UiError> {
    delete_empty(&format!("/people/{person}/companies/{company}")).await
}
