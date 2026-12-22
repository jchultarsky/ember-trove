//! The Agenda's event rows (#453). The Agenda itself is My Day's main
//! list since 2026-12-22 and is drawn by `my_day_view.rs` (`AgendaZone`);
//! what it lists and in what order is `common::agenda::agenda`.
//!
//! Rules kept here:
//! - Whether Prep is offered is `offers_prep` (the event's `node_kind`, as
//!   the server answered it); once the call has taken place it is Debrief
//!   (`debrief::offered_now`).
//! - A title, a label and a name are text. A node's name and Prep are
//!   `<a href>`.

use common::agenda::offers_prep;
use common::event::ListedEvent;
use common::when::Strf;
use leptos::prelude::*;

use crate::components::prep_sheet::PREP_ICON;

const LINK: &str = "underline decoration-stone-300 dark:decoration-stone-600 underline-offset-2 \
    hover:text-ember";

/// One event of a day: its time, title, label, people, node, and Prep or
/// Debrief.
pub fn agenda_row(e: ListedEvent) -> impl IntoView {
    // Once the call has taken place, Prep becomes Debrief (#457).
    let debrief = crate::components::debrief::offered_now(&e);
    let prep = offers_prep(&e) && !debrief;
    let for_debrief = e.clone();
    let node = e.event.node_id;
    let time = e.event.at_time.map(|t| t.strf("%H:%M").to_string());
    let people: Vec<String> = e.people.iter().map(|p| p.display_name.clone()).collect();
    view! {
        <li class="text-sm text-stone-800 dark:text-stone-200 min-w-0 break-words"
            data-testid="agenda-event" data-event-id=e.event.id.to_string()>
            {time.map(|t| view! { <span class="tabular-nums text-stone-500 dark:text-stone-400 mr-2" data-testid="agenda-time">{t}</span> })}
            <span class="font-medium">{e.event.title.clone()}</span>
            {e.event.label.clone().filter(|l| !l.trim().is_empty()).map(|l| view! {
                <span class="ml-1.5 text-xs text-stone-500 dark:text-stone-400" data-testid="agenda-label">{l}</span>
            })}
            {(!people.is_empty()).then(|| view! {
                <span class="text-xs text-stone-500 dark:text-stone-400">" · "{people.join(", ")}</span>
            })}
            {node.zip(e.node_title.clone()).map(|(id, title)| view! {
                <span class="text-xs text-stone-500 dark:text-stone-400">
                    " · "<a class=LINK href=format!("/nodes/{id}") data-testid="agenda-node">{title}</a>
                </span>
            })}
            {node.filter(|_| debrief).map(|id| view! {
                <span class="ml-2">
                    <crate::components::debrief::DebriefButton node_id=id event=Some(for_debrief)
                        label="Debrief" test_id="agenda-debrief" />
                </span>
            })}
            {node.filter(|_| prep).map(|id| view! {
                <a
                    class="ml-2 inline-flex items-center gap-0.5 text-xs font-medium text-stone-600
                        dark:text-stone-300 hover:text-ember"
                    href=format!("/nodes/{id}/prep")
                    data-testid="agenda-prep"
                    aria-label=format!("Prep sheet for {}", e.node_title.clone().unwrap_or_default())
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">{PREP_ICON}</span>
                    "Prep"
                </a>
            })}
        </li>
    }
}
