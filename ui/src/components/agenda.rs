//! The Agenda on My Day (readiness, slice 4; #453): the reader's events
//! for today and the next two working days, each one click from its
//! Project's prep sheet.
//!
//! Rules kept here:
//! - **One read that exists**: the calendar's (`fetch_events` over
//!   `common::agenda::window`), with its own rule of sight. What is
//!   listed and in what order is `common::agenda::agenda`; whether Prep
//!   is offered is `offers_prep` (the event's `node_kind`, as the server
//!   answered it).
//! - **No empty state and no skeleton**: while loading, and with nothing
//!   in the window, the strip is not there. A failed read is one line and
//!   a retry (`LoadError`): My Day's tasks below are untouched.
//! - A title, a label and a name are text. A node's name and Prep are
//!   `<a href>`.

use common::agenda::{agenda, offers_prep, window};
use common::event::ListedEvent;
use common::when::Strf;
use leptos::prelude::*;

use crate::components::format_helpers::local_today;
use crate::components::load_error::LoadError;
use crate::components::prep_sheet::PREP_ICON;

const LINK: &str = "underline decoration-stone-300 dark:decoration-stone-600 underline-offset-2 \
    hover:text-ember";

#[component]
pub fn AgendaStrip() -> impl IntoView {
    let today = local_today();
    let (from, to) = window(today);
    let read = LocalResource::new(move || crate::api::fetch_events(from, to));
    move || {
        read.get().and_then(|answer| match answer {
            Err(_) => Some(
                view! {
                    <section data-testid="agenda" aria-label="Agenda">
                        <LoadError what="your agenda" on_retry=Callback::new(move |()| read.refetch()) />
                    </section>
                }
                .into_any(),
            ),
            Ok(list) => {
                let days = agenda(&list.events, today);
                (!days.is_empty()).then(|| {
                    view! {
                        <section
                            data-testid="agenda"
                            aria-labelledby="agenda-h"
                            class="rounded-lg border border-stone-200 dark:border-stone-800
                                bg-white dark:bg-stone-900 px-4 py-3 space-y-2"
                        >
                            <h2 id="agenda-h" class="text-xs font-semibold uppercase tracking-wide
                                text-stone-500 dark:text-stone-400">
                                "Agenda"
                            </h2>
                            {days.into_iter().map(|d| view! {
                                <div class="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-x-2" data-testid="agenda-day"
                                    data-date=d.day.to_string()>
                                    <h3 class="text-xs font-medium text-stone-500 dark:text-stone-400 pt-0.5">
                                        {d.words}
                                    </h3>
                                    <ul class="space-y-1 min-w-0">
                                        {d.events.into_iter().map(agenda_row).collect_view()}
                                    </ul>
                                </div>
                            }).collect_view()}
                        </section>
                    }
                    .into_any()
                })
            }
        })
    }
}

fn agenda_row(e: ListedEvent) -> impl IntoView {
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
