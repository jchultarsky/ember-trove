//! Events (S11a, #379): something that happens, on a Project or an Area
//! or on no node.
//!
//! No call here puts typed text in a query string: a list is asked for by
//! days, and everything a person wrote travels in a body.

use common::when::{Date, Timestamp};
use common::{
    event::{EventInput, EventList, EventUpdate, ListedEvent},
    id::{EventId, NodeId, PersonId},
};

use super::{delete_empty, get_json, post_json, put_json};
use crate::error::UiError;

/// The caller's calendar between two days, both included: their own
/// events on no node and those on nodes they can see.
pub async fn fetch_events(from: Date, to: Date) -> Result<EventList, UiError> {
    get_json(&format!("/events?from={from}&to={to}")).await
}

/// A node's events, for whoever may view the node.
pub async fn fetch_node_events(node: NodeId) -> Result<EventList, UiError> {
    get_json(&format!("/nodes/{node}/events")).await
}

/// The events the caller named this person on and can still see, in
/// calendar order (the newest `LIST_LIMIT` days when there are more).
pub async fn fetch_person_events(person: PersonId) -> Result<EventList, UiError> {
    get_json(&format!("/people/{person}/events")).await
}

pub async fn create_event(input: &EventInput) -> Result<ListedEvent, UiError> {
    post_json("/events", input)
        .await
        .inspect(|_| crate::usage::did(common::usage::Action::EventAdded))
}

/// Replace an event's fields, its node included. `based_on` is its
/// `updated_at` as the page read it, sent back digit for digit: the API
/// answers 412 when the event has been changed since, and writes nothing.
pub async fn update_event(
    id: EventId,
    input: &EventInput,
    based_on: Timestamp,
) -> Result<ListedEvent, UiError> {
    put_json(
        &format!("/events/{id}"),
        &EventUpdate {
            event: input.clone(),
            expected_updated_at: based_on,
        },
    )
    .await
}

pub async fn delete_event(id: EventId) -> Result<(), UiError> {
    delete_empty(&format!("/events/{id}")).await
}

/// Mark a call "No debrief needed" for the caller alone (#460, D4), or
/// take the mark off (`on` false).
pub async fn mark_no_debrief_needed(id: EventId, on: bool) -> Result<(), UiError> {
    let path = format!("/events/{id}/no-debrief-needed");
    if on {
        super::put_empty(&path, &()).await
    } else {
        delete_empty(&path).await
    }
}

// ── The People an event names (S11a) ────────────────────────────────────────
//
// Each account's own, shown to it alone. Both calls answer the caller's
// people on the event afterwards.

/// Name one of the caller's own People on an event they can see.
pub async fn name_person_on_event(
    event: EventId,
    person: common::id::PersonId,
) -> Result<Vec<common::event::EventPerson>, UiError> {
    put_json(&format!("/events/{event}/people/{person}"), &()).await
}

pub async fn take_person_off_event(
    event: EventId,
    person: common::id::PersonId,
) -> Result<Vec<common::event::EventPerson>, UiError> {
    super::delete_json(&format!("/events/{event}/people/{person}")).await
}

/// Save a debrief (#457): the note, the tasks and the Brief, in one go.
pub async fn save_debrief(
    node: common::id::NodeId,
    req: &common::debrief::DebriefRequest,
) -> Result<common::debrief::DebriefSaved, UiError> {
    super::post_json(&format!("/nodes/{node}/debrief"), req)
        .await
        .inspect(|_| crate::usage::did(common::usage::Action::Debriefed))
}
