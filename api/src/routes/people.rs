//! People and memberships (#147).
//!
//! SECURITY (owner decisions on #147):
//! - `/api/people/*` serves the caller's own registry only, with no admin
//!   bypass. Another owner's person is a 404, the same as a missing one.
//! - `GET /api/nodes/{id}/people` needs viewer access to the node and is
//!   redacted per viewer. The person's owner sees the card and the note;
//!   anyone else (a sharee, the admin) sees name and role only. An API
//!   token (`people:read`, #451) sees name and role only, always, even on
//!   its own account's node: the owner's decision of 2026-12-09.
//! - Changing a node's people requires being the node's canonical owner
//!   (not just an editor, not the admin), and using a person you own. An
//!   editor can't put their own contacts onto someone else's node, since
//!   that would leak them to the node owner.
//! - Contact details are never logged.
//! - S10b: a person's links to companies are the caller's own at both
//!   ends, with no admin bypass. They never ride on a membership: an
//!   account a Project is shared with sees a member's name and role only.

use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use common::when::Date;
use common::{
    EmberTroveError,
    auth::AuthClaims,
    birthday::BirthdayOn,
    company_link::{CompanyLink, LinkInput, PersonCompany, normalize_title},
    id::{CompanyId, MembershipId, NodeId, PersonId},
    mention::PersonMention,
    ontology::Capability,
    person::{
        DuplicateMatch, DuplicateWarning, MembershipInput, MembershipUpdate, MembershipView,
        Person, PersonBody, PersonPatch, PersonSaved, PersonUsage, RoleCount, Stored, normalize,
        normalize_membership,
    },
    person_directory::{self, Directory, DirectoryEntry, DirectorySearch},
    person_merge::{MergePlan, MergeRequest},
};

/// The birthdays read is bounded as the events read is: the calendar
/// asks for both over the same days.
use common::event::MAX_WINDOW_DAYS;
use uuid::Uuid;

use crate::{
    auth::permissions::{require_editor, require_viewer, subject_scope},
    error::ApiError,
    routes::capability::refuse_unless,
    state::AppState,
};

/// `/api/people`
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_people).post(create_person))
        .route("/roles", get(role_suggestions))
        // Before `/{id}`: a literal segment.
        .route("/company-links", get(all_company_links))
        .route("/birthdays", get(birthdays))
        // The typed search goes in a body: a query string reaches the
        // proxy's error log and the browser's history (2026-12-03).
        .route("/search", axum::routing::post(search_people))
        // What a `people:read` token reads (#412): a few fields only.
        .route("/directory", get(directory))
        .route("/directory/search", axum::routing::post(directory_search))
        .route("/directory/{id}", get(directory_entry))
        .route(
            "/{id}",
            get(get_person)
                .put(update_person)
                .patch(patch_person)
                .delete(delete_person),
        )
        .route("/{id}/usages", get(person_usages))
        .route("/{id}/mentions", get(person_mentions))
        .route("/{id}/merge", get(merge_preview).post(merge_people))
        .route("/{id}/companies", get(person_companies))
        .route("/{id}/events", get(person_events))
        .route(
            "/{id}/companies/{company_id}",
            axum::routing::put(link_company).delete(unlink_company),
        )
}

/// `/api/nodes/{node_id}/people`
pub fn node_router() -> Router<AppState> {
    Router::new()
        .route("/", get(node_people).post(add_member))
        .route(
            "/{membership_id}",
            axum::routing::put(update_member).delete(remove_member),
        )
}

const LIST_DEFAULT: i64 = 100;
const LIST_MAX: i64 = 500;
const MAX_QUERY_CHARS: usize = 200;

#[derive(Debug, serde::Deserialize)]
struct ListParams {
    q: Option<String>,
    limit: Option<i64>,
}

fn invalid(e: common::person::PersonError) -> ApiError {
    ApiError::Validation(e.to_string())
}

/// `GET /people?limit=`: the whole registry, up to the limit. A search
/// is `POST /people/search`: typed text never goes in a query string,
/// where it reaches the proxy's error log (2026-12-03). A `q` here is
/// refused, not ignored: a tab from before 3.42.2 would otherwise show
/// everyone as the answer to its search.
async fn list_people(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(params): Query<ListParams>,
) -> Result<Json<Vec<Person>>, ApiError> {
    if params.q.is_some() {
        return Err(ApiError::Validation(
            "search with POST /people/search; reload the page".into(),
        ));
    }
    people_matching(&state, &claims, params).await
}

/// `POST /people/search {q, limit}`: the same list, with the typed text
/// in the body.
async fn search_people(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(params): Json<ListParams>,
) -> Result<Json<Vec<Person>>, ApiError> {
    people_matching(&state, &claims, params).await
}

/// SECURITY: the caller's own registry, no admin bypass.
async fn people_matching(
    state: &AppState,
    claims: &AuthClaims,
    params: ListParams,
) -> Result<Json<Vec<Person>>, ApiError> {
    if params
        .q
        .as_ref()
        .is_some_and(|q| q.chars().count() > MAX_QUERY_CHARS)
    {
        return Err(ApiError::Validation("query too long".into()));
    }
    let limit = params.limit.unwrap_or(LIST_DEFAULT).clamp(1, LIST_MAX);
    let people = state
        .people
        .list(&claims.sub, params.q.as_deref(), limit)
        .await?;
    Ok(Json(people))
}

/// How many of the owner's people a directory search looks through. A
/// bound on the work, far above any registry so far.
const DIRECTORY_SEARCHED: i64 = 10_000;

/// `GET /people/directory`: the caller's people as a `people:read` token
/// sees them (`common::person_directory`). SECURITY: the caller's own,
/// no admin bypass (a token's claims carry no role anyway).
async fn directory(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Directory>, ApiError> {
    let limit = i64::try_from(person_directory::MAX_ENTRIES + 1).unwrap_or(i64::MAX);
    let people = state.people.list(&claims.sub, None, limit).await?;
    Ok(Json(person_directory::directory(&people, None)))
}

/// `POST /people/directory/search {q}`: the directory, filtered on the
/// fields it shows and nothing else (never a phone). The text is in the
/// body, as on `/people/search`.
async fn directory_search(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<DirectorySearch>,
) -> Result<Json<Directory>, ApiError> {
    let q = person_directory::search_text(&req).map_err(|e| ApiError::Validation(e.into()))?;
    let people = state
        .people
        .list(&claims.sub, None, DIRECTORY_SEARCHED)
        .await?;
    Ok(Json(person_directory::directory(&people, Some(q))))
}

/// `GET /people/directory/{id}`: one person's entry. Another account's id
/// is the same 404 as a missing one (`PersonRepo::get`).
async fn directory_entry(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<DirectoryEntry>, ApiError> {
    let p = state.people.get(&claims.sub, PersonId(id)).await?;
    Ok(Json(DirectoryEntry::of(&p)))
}

/// The refusal of a save that would give two of the caller's people one
/// email address (S8a; ONTOLOGY §7.1: the same address is the same
/// person): `409` with the caller's own people who have it. Always this
/// body, even with no match left to name: the app reads every 409 on a
/// person save as a `DuplicateWarning`.
fn collides(matches: Vec<DuplicateMatch>) -> Response {
    (StatusCode::CONFLICT, Json(DuplicateWarning { matches })).into_response()
}

/// A person write, or the 409 for the email rule.
///
/// The collisions are read first, to say who has the address, and nothing
/// is written when there is one. The database refuses a collision itself
/// (migration 056), so a save that slipped between that read and the write
/// comes back `AlreadyExists`: the collisions are read again and answered
/// the same way.
///
/// `?confirm=true` used to save anyway. It is ignored now: no route reads
/// it, so an old page's "Save anyway" gets the same 409 again.
async fn save_unless_it_collides<F>(
    state: &AppState,
    owner: &str,
    id: Option<PersonId>,
    input: &common::person::PersonInput,
    write: F,
    answer: fn(Person) -> Response,
) -> Result<Response, ApiError>
where
    F: std::future::Future<Output = Result<Person, EmberTroveError>>,
{
    let matches = state
        .people
        .email_collisions(owner, id, &input.emails)
        .await?;
    if !matches.is_empty() {
        return Ok(collides(matches));
    }
    match write.await {
        Ok(person) => Ok(answer(person)),
        Err(EmberTroveError::AlreadyExists(_)) => Ok(collides(
            state
                .people
                .email_collisions(owner, id, &input.emails)
                .await?,
        )),
        Err(e) => Err(e.into()),
    }
}

/// `GET /people/birthdays?from=&to=`: days, both included. Nothing typed
/// is in the query string; a day is not text a person wrote.
#[derive(Debug, serde::Deserialize)]
struct Window {
    from: Date,
    to: Date,
}

/// The caller's own People whose birthday falls in a window, with the day
/// and, where the year is known, the age (S11b, #383; ONTOLOGY §11: a
/// birthday is computed from the Person record, never stored as an Event).
///
/// SECURITY: `&claims.sub`, never `subject_scope`. There is no admin
/// bypass on People, and a birthday is personal data about someone who is
/// not a user. Nothing of it goes to a log, History or a webhook.
async fn birthdays(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(window): Query<Window>,
) -> Result<Json<Vec<BirthdayOn>>, ApiError> {
    let days = (window.to - window.from).whole_days();
    if !(0..=MAX_WINDOW_DAYS).contains(&days) {
        return Err(ApiError::Validation(format!(
            "the days asked for must be in order and at most {MAX_WINDOW_DAYS} apart"
        )));
    }
    Ok(Json(
        state
            .people
            .birthdays(&claims.sub, window.from, window.to)
            .await?,
    ))
}

/// Create a person. An email address that another of the caller's people
/// already lists refuses it: `409` with those people (see [`collides`]).
async fn create_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(body): Json<PersonBody>,
) -> Result<Response, ApiError> {
    let input = normalize(body.resolve(Stored::default())).map_err(invalid)?;
    let write = state.people.create(&claims.sub, &input);
    save_unless_it_collides(&state, &claims.sub, None, &input, write, |p| {
        (StatusCode::CREATED, Json(p)).into_response()
    })
    .await
}

async fn get_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Person>, ApiError> {
    Ok(Json(state.people.get(&claims.sub, PersonId(id)).await?))
}

/// Replace a person's fields. An address **added** here that another of
/// the caller's people lists refuses the save, as on create. One the
/// person already had never does: people who shared an address before the
/// rule stay editable (owner decision, 2026-11-18).
async fn update_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(body): Json<PersonBody>,
) -> Result<Response, ApiError> {
    let id = PersonId(id);
    // An older tab leaves out what it never saw (the address list before
    // #155, the birthday before S11b): keep what is stored of those.
    // The lookup is owner-scoped, so another owner's id is still a 404.
    let stored = if body.is_legacy() {
        Some(state.people.get(&claims.sub, id).await?)
    } else {
        None
    };
    let stored = stored.as_ref().map(Stored::from).unwrap_or_default();
    // The version the sender read, if it says (S8c): a save from a tab
    // that is out of date is a 412, not a silent overwrite.
    let expected = body.expected_updated_at;
    let input = normalize(body.resolve(stored)).map_err(invalid)?;
    let write = state.people.update(&claims.sub, id, &input, expected);
    save_unless_it_collides(&state, &claims.sub, Some(id), &input, write, |p| {
        Json(p).into_response()
    })
    .await
}

/// `PATCH /people/{id}` (#494): change the named fields of a person, at
/// the version that was read. What a `people:edit` token calls: it can't
/// erase a field by leaving it out, as the PUT would.
///
/// The card is read, changed and written back **at the sender's
/// version**, checked in the statement that writes: a save by anyone
/// meanwhile is a 412 and nothing is written.
///
/// SECURITY: the caller's own people, no admin bypass; another account's
/// id is the same 404 as a missing one. It answers the new version and
/// no field of the card, so a token with `people:edit` alone reads none.
async fn patch_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(patch): Json<PersonPatch>,
) -> Result<Response, ApiError> {
    let expected = patch
        .version()
        .map_err(|e| ApiError::Validation(e.into()))?;
    let id = PersonId(id);
    let stored = state.people.get(&claims.sub, id).await?;
    let input = normalize(patch.onto(&stored)).map_err(invalid)?;
    let write = state.people.update(&claims.sub, id, &input, Some(expected));
    save_unless_it_collides(&state, &claims.sub, Some(id), &input, write, |p| {
        Json(PersonSaved {
            id: p.id,
            updated_at: p.updated_at,
        })
        .into_response()
    })
    .await
}

/// `?from=` of the merge preview: the person who would go.
#[derive(Debug, serde::Deserialize)]
struct MergeFrom {
    from: Uuid,
}

const SAME_PERSON: &str = "a person can't be merged with themself";

/// What merging `from` into `{id}` would do (S8c, #363): the kept person
/// as they would be, what moves, what is joined, what refuses it, and
/// the token to confirm with. Nothing is written.
///
/// SECURITY: both people are the caller's own. `&claims.sub`, never
/// `subject_scope`: there is no admin bypass on People. Either id being
/// another account's, or nobody's, is one 404 that names neither.
async fn merge_preview(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Query(q): Query<MergeFrom>,
) -> Result<Json<MergePlan>, ApiError> {
    let (kept, gone) = (PersonId(id), PersonId(q.from));
    if kept == gone {
        return Err(ApiError::Validation(SAME_PERSON.into()));
    }
    let mut plan = state.people.merge_plan(&claims.sub, kept, gone).await?;
    // Counted after the repo has said both are the caller's, and only
    // among nodes this reader can open: the number is the one their
    // "Mentioned in" list shows, and tells of no node they can't see.
    let mentioned = state
        .mentions
        .mentioned_in(gone, subject_scope(&claims))
        .await?;
    plan.mentioned_in = u32::try_from(mentioned.len()).unwrap_or(u32::MAX);
    Ok(Json(plan))
}

/// Merge `from` into `{id}`, in one transaction, if `confirm` is the
/// token of the plan as it is now.
///
/// - 404: either person is not the caller's, or is not there.
/// - 412: something changed since the plan was shown. Ask for it again.
/// - 422: the plan has a refusal (a list or a note too long), or the two
///   ids are one.
/// - 409: the rows are held by another change. Try again.
async fn merge_people(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<MergeRequest>,
) -> Result<Json<Person>, ApiError> {
    let kept = PersonId(id);
    if kept == req.from {
        return Err(ApiError::Validation(SAME_PERSON.into()));
    }
    // A token is a hash in hex. Anything longer is not one of ours.
    if req.confirm.len() > 64 {
        return Err(ApiError::Validation("that is not a merge token".into()));
    }
    Ok(Json(
        state
            .people
            .merge(&claims.sub, kept, req.from, &req.confirm)
            .await?,
    ))
}

/// Deletes the person and, by cascade, their memberships.
async fn delete_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.people.delete(&claims.sub, PersonId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn person_usages(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<PersonUsage>>, ApiError> {
    Ok(Json(state.people.usages(&claims.sub, PersonId(id)).await?))
}

/// GET /people/{id}/mentions — "Mentioned in" (S9, ONTOLOGY §7.3): the
/// nodes whose body or notes mention this person.
///
/// The person must be the caller's own: another account's reads like a
/// missing one, as on every route here (`PersonRepo::get`). Only nodes
/// the caller can open are listed (§14), with no count of the rest; an
/// admin may open every node, and still only for their own person.
async fn person_mentions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<PersonMention>>, ApiError> {
    state.people.get(&claims.sub, PersonId(id)).await?;
    Ok(Json(
        state
            .mentions
            .mentioned_in(PersonId(id), subject_scope(&claims))
            .await?,
    ))
}

async fn role_suggestions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<RoleCount>>, ApiError> {
    Ok(Json(state.people.role_counts(&claims.sub).await?))
}

// ── Companies (S10b, #373) ───────────────────────────────────────────────────

/// GET /people/company-links: every link of the caller's, for a list of
/// people that shows where each one is.
async fn all_company_links(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<CompanyLink>>, ApiError> {
    Ok(Json(state.company_links.all(&claims.sub).await?))
}

/// GET /people/{id}/companies: the companies a person is linked to.
/// 404 unless the person is the caller's own.
async fn person_companies(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<PersonCompany>>, ApiError> {
    Ok(Json(
        state
            .company_links
            .for_person(&claims.sub, PersonId(id))
            .await?,
    ))
}

/// GET /people/{id}/events: the events the caller named this person on
/// and can still see (the calendar's rule: their own on no node, those on
/// nodes they own or were given). Owner only, no admin bypass: another
/// account's person is the same 404 as a missing one, and the events are
/// not read for it.
async fn person_events(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<common::event::EventList>, ApiError> {
    let person = PersonId(id);
    state.people.get(&claims.sub, person).await?;
    Ok(Json(
        state.events.list_for_person(&claims.sub, person).await?,
    ))
}

/// PUT /people/{id}/companies/{company_id}: link them, or set the title
/// of the link they have. Answers the person's links as they are now.
///
/// - 422: the title is not one line, or too long (decided from the
///   request alone, so it says nothing about a person or a company); or
///   the person is linked to as many companies as one can be.
/// - 404: the person or the company is not the caller's, or not there.
/// - 409: the rows are held by another change. Try again.
async fn link_company(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, company_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<LinkInput>,
) -> Result<Json<Vec<PersonCompany>>, ApiError> {
    let title = normalize_title(input.title).map_err(|e| ApiError::Validation(e.to_string()))?;
    Ok(Json(
        state
            .company_links
            .put(
                &claims.sub,
                PersonId(id),
                CompanyId(company_id),
                title.as_deref(),
            )
            .await?,
    ))
}

/// DELETE /people/{id}/companies/{company_id}. No link, a person that is
/// not the caller's and a company that is not: one 404.
async fn unlink_company(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, company_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    state
        .company_links
        .remove(&claims.sub, PersonId(id), CompanyId(company_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ── Memberships ──────────────────────────────────────────────────────────────

/// A node's people, redacted for the caller.
async fn node_people(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    token: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path(node_id): Path<Uuid>,
) -> Result<Json<Vec<MembershipView>>, ApiError> {
    let node = NodeId(node_id);
    require_viewer(state.permissions.as_ref(), &claims, node).await?;
    let members = state.people.memberships_for_node(node).await?;
    Ok(Json(
        members
            .into_iter()
            .map(|m| match token {
                Some(_) => MembershipView::redacted(m),
                None => MembershipView::for_viewer(m, &claims.sub),
            })
            .collect(),
    ))
}

/// Writes need the node's canonical owner: editor access first (403 for no
/// access at all), then ownership (403 for an editor who isn't the owner,
/// and for the admin).
async fn require_node_owner(
    state: &AppState,
    claims: &AuthClaims,
    node: NodeId,
) -> Result<common::node::Node, ApiError> {
    require_editor(state.permissions.as_ref(), claims, node).await?;
    let n = state.nodes.get(node).await?;
    if n.owner_id != claims.sub {
        return Err(ApiError::Forbidden(
            "only the node's owner can change its people".into(),
        ));
    }
    Ok(n)
}

async fn add_member(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
    Json(input): Json<MembershipInput>,
) -> Result<(StatusCode, Json<MembershipView>), ApiError> {
    let node = NodeId(node_id);
    let (role, note) = normalize_membership(input.role, input.note).map_err(invalid)?;
    let n = require_node_owner(&state, &claims, node).await?;
    // §3.2 (#216): only Projects have people. After the owner check, so
    // only the node's owner can learn its kind from this refusal. Existing
    // memberships elsewhere stay editable and removable.
    refuse_unless(&n.node_type, Capability::People)?;
    // The person must be the caller's own: another owner's id is a 404.
    state.people.get(&claims.sub, input.person_id).await?;
    let id = state
        .people
        .add_membership(node, input.person_id, role.as_deref(), note.as_deref())
        .await?;
    let view = membership_view(&state, node, id, &claims.sub).await?;
    Ok((StatusCode::CREATED, Json(view)))
}

async fn update_member(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((node_id, membership_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<MembershipUpdate>,
) -> Result<Json<MembershipView>, ApiError> {
    let (node, id) = (NodeId(node_id), MembershipId(membership_id));
    let (role, note) = normalize_membership(input.role, input.note).map_err(invalid)?;
    require_node_owner(&state, &claims, node).await?;
    state
        .people
        .update_membership(node, id, role.as_deref(), note.as_deref())
        .await?;
    Ok(Json(membership_view(&state, node, id, &claims.sub).await?))
}

async fn remove_member(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((node_id, membership_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let node = NodeId(node_id);
    require_node_owner(&state, &claims, node).await?;
    state
        .people
        .remove_membership(node, MembershipId(membership_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn membership_view(
    state: &AppState,
    node: NodeId,
    id: MembershipId,
    viewer: &str,
) -> Result<MembershipView, ApiError> {
    state
        .people
        .memberships_for_node(node)
        .await?
        .into_iter()
        .find(|m| m.id == id)
        .map(|m| MembershipView::for_viewer(m, viewer))
        .ok_or_else(|| ApiError::NotFound(format!("membership {id} not found")))
}
