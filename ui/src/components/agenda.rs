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
//! - **No skeleton, and an empty state in words** (owner decision,
//!   2026-12-22): while loading the strip is not there. With nothing to
//!   list it stays and says so (`common::agenda::nothing_words`,
//!   `agenda-empty`), but only once the tasks read has answered well too:
//!   "nothing" must not be said over tasks not yet read or not readable
//!   (the backlog below says a failed tasks read). A failed events read
//!   is one line and a retry (`LoadError`): My Day's tasks below are
//!   untouched.
//! - A title, a label and a name are text. A node's name and Prep are
//!   `<a href>`.
//! - **Tasks due in the window, today included** (#467) come from My Day's own read of
//!   the open tasks (`tasks`), never a read of the strip's own; which ones
//!   is `common::agenda::listed_task`. A failed or pending tasks read
//!   leaves the events on screen. A task row goes to the task's row on My
//!   Day (`focus_task_here`), and to its Project otherwise. It carries
//!   `data-agenda-task`, never `data-task-id`: that is how a row is found.
//! - **Every task in My Day's focus list is on Today** (#482), whatever
//!   its due date (`common::agenda::in_focus`); a carried one shows the
//!   day it was carried from (`carried_from`, `agenda-carried`), as text
//!   only: keeping or removing it is the row's own control below.

use common::agenda::{agenda, carried_from, in_focus, nothing_words, offers_prep, window};
use common::event::ListedEvent;
use common::task::MyDayTask;
use common::when::Strf;
use leptos::prelude::*;

use crate::components::format_helpers::local_today;
use crate::components::load_error::LoadError;
use crate::components::prep_sheet::PREP_ICON;

const LINK: &str = "underline decoration-stone-300 dark:decoration-stone-600 underline-offset-2 \
    hover:text-ember";

#[component]
pub fn AgendaStrip(
    /// My Day's read of the reader's open tasks (`/tasks/all`).
    tasks: LocalResource<Result<Vec<MyDayTask>, crate::error::UiError>>,
) -> impl IntoView {
    let today = local_today();
    let (from, to) = window(today);
    let read = LocalResource::new(move || crate::api::fetch_events(from, to));
    move || {
        let tasks_read = tasks.get();
        let tasks_known = matches!(tasks_read, Some(Ok(_)));
        let open: Vec<MyDayTask> = tasks_read.and_then(Result::ok).unwrap_or_default();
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
                let days = agenda(&list.events, &open, today);
                if days.is_empty() {
                    // Said only when both reads answered well.
                    return tasks_known.then(|| {
                        view! {
                            <section
                                data-testid="agenda"
                                aria-labelledby="agenda-h"
                                class="rounded-lg border border-stone-200 dark:border-stone-800
                                    bg-white dark:bg-stone-900 px-4 py-3 flex flex-wrap items-baseline gap-x-3 gap-y-1"
                            >
                                <h2 id="agenda-h" class="text-xs font-semibold uppercase tracking-wide
                                    text-stone-500 dark:text-stone-400">
                                    "Agenda"
                                </h2>
                                <p class="text-sm text-stone-500 dark:text-stone-400" data-testid="agenda-empty">
                                    {nothing_words(today)}
                                </p>
                            </section>
                        }
                        .into_any()
                    });
                }
                Some(()).map(|()| {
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
                                        {d.tasks.into_iter().map(|t| agenda_task_row(t, today)).collect_view()}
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

/// A task due that day (#467), or in My Day's focus list (#482): its
/// title, a link that goes to its row on My Day when it is there, its
/// Project, and the day a carried one was carried from.
fn agenda_task_row(t: MyDayTask, today: common::when::Date) -> impl IntoView {
    let id = t.task.id;
    let focus = in_focus(&t, today);
    let carried = carried_from(&t, today).map(|d| d.strf("%b %-d").to_string());
    let title = crate::markdown::markdown_inline_plain_text(&t.task.title);
    let href = crate::components::task_common::task_href(id.0, t.task.node_id.0);
    view! {
        <li class="text-sm text-stone-800 dark:text-stone-200 min-w-0 break-words"
            data-testid="agenda-task" data-agenda-task=id.to_string()>
            <span aria-hidden="true" class="material-symbols-outlined align-middle mr-1
                text-stone-400 dark:text-stone-500" style="font-size:14px;">"task_alt"</span>
            <a class=LINK href=href
                on:click=move |ev: web_sys::MouseEvent| {
                    // A modified click is the browser's (a new tab).
                    if ev.button() != 0 || ev.ctrl_key() || ev.meta_key()
                        || ev.shift_key() || ev.alt_key()
                    {
                        return;
                    }
                    // Its row is below on My Day: go to it, not away.
                    if crate::focus_task::focus_task_here(id.0) {
                        ev.prevent_default();
                    }
                }
            >{title}</a>
            <span class="sr-only">{if focus { " (task in My Day)" } else { " (task due)" }}</span>
            {carried.map(|label| view! {
                <span class="ml-1.5 inline-flex items-center px-1.5 rounded-full text-xs
                    bg-amber-100 dark:bg-amber-950/50 text-amber-700 dark:text-amber-400"
                    data-testid="agenda-carried">
                    "carried " {label}
                </span>
            })}
            {t.node_title.map(|p| view! {
                <span class="text-xs text-stone-500 dark:text-stone-400">" · "{p}</span>
            })}
        </li>
    }
}
