//! Who a Waiting task waits on, and since when (#455): a section of the
//! task editor, like the dependencies' (`task_dependencies.rs`). A change
//! applies at once and is no part of the editor's draft.
//!
//! The party is one of the reader's own People or Companies; the chooser
//! offers nothing else, and the API refuses anything else. A party set by
//! someone else is shown as the API names it (a name, or "someone"), and
//! can only be replaced, never kept under a new day: its id is not ours.

use common::id::TaskId;
use common::task_waiting::{PartyRef, Waiting, WaitingInput, WaitingParty, refusal};
use common::when::{Date, parse_date};
use leptos::prelude::*;

use crate::components::format_helpers::local_today;

/// The chooser's value for a party of the reader's own.
fn choice_of(on: &Option<WaitingParty>) -> String {
    match on {
        Some(WaitingParty::Person { id: Some(id), .. }) => format!("person:{id}"),
        Some(WaitingParty::Company { id: Some(id), .. }) => format!("company:{id}"),
        Some(_) => OTHERS.to_string(),
        None => String::new(),
    }
}

/// A party set by someone else: kept only while nothing is changed.
const OTHERS: &str = "others";

pub(crate) fn party_of(choice: &str) -> Option<PartyRef> {
    let (kind, id) = choice.split_once(':')?;
    let id = uuid::Uuid::parse_str(id).ok()?;
    match kind {
        "person" => Some(PartyRef::Person(common::id::PersonId(id))),
        "company" => Some(PartyRef::Company(common::id::CompanyId(id))),
        _ => None,
    }
}

#[component]
pub fn TaskWaitingSection(task_id: TaskId) -> impl IntoView {
    let today = local_today();
    let waiting = RwSignal::new(None::<Result<Option<Waiting>, ()>>);
    let people = RwSignal::new(Vec::<(String, String)>::new());
    let companies = RwSignal::new(Vec::<(String, String)>::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let load = RwSignal::new(0u32);

    // The row shows what the list read; once something changed here the
    // list reads again when the editor goes (the dependencies' rule).
    let changed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let task_refresh = expect_context::<crate::app::TaskRefresh>().0;
    on_cleanup({
        let changed = changed.clone();
        move || {
            if changed.load(std::sync::atomic::Ordering::Relaxed) {
                wasm_bindgen_futures::spawn_local(async move {
                    task_refresh.try_update(|n| *n += 1);
                });
            }
        }
    });

    Effect::new(move |_| {
        load.track();
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_task_waiting(task_id)
                .await
                .map_err(|_| ());
            waiting.try_set(Some(read));
            // The chooser's own lists: secondary reads, empty on failure.
            if let Ok(list) = crate::api::fetch_people(None).await {
                people.try_set(
                    list.into_iter()
                        .map(|p| (format!("person:{}", p.id), p.display_name))
                        .collect(),
                );
            }
            if let Ok(list) = crate::api::fetch_companies().await {
                companies.try_set(
                    list.into_iter()
                        .map(|c| (format!("company:{}", c.id), c.name))
                        .collect(),
                );
            }
        });
    });

    let changed_send = changed.clone();
    // A change made while a save is on its way is kept, the latest only,
    // and sent when that save answers: dropped, a day typed just after a
    // person was chosen was lost when the first answer redrew the section.
    let queued = StoredValue::new(None::<(String, Date)>);
    let send = move |choice: String, since: Date| {
        if busy.get_untracked() {
            queued.set_value(Some((choice, since)));
            return;
        }
        let input = WaitingInput {
            on: party_of(&choice),
            since,
            today: local_today(),
        };
        if let Some(why) = refusal(&input) {
            error.set(Some(why.to_string()));
            return;
        }
        busy.set(true);
        error.set(None);
        let changed = changed_send.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let mut input = input;
            loop {
                match crate::api::set_task_waiting(task_id, &input).await {
                    Ok(fresh) => {
                        changed.store(true, std::sync::atomic::Ordering::Relaxed);
                        waiting.try_set(Some(Ok(fresh)));
                    }
                    Err(e) => {
                        error.try_set(Some(e.to_string()));
                        queued.try_set_value(None);
                        break;
                    }
                }
                let Some(Some((choice, since))) = queued.try_update_value(Option::take) else {
                    break;
                };
                let next = WaitingInput {
                    on: party_of(&choice),
                    since,
                    today: local_today(),
                };
                if let Some(why) = refusal(&next) {
                    error.try_set(Some(why.to_string()));
                    break;
                }
                input = next;
            }
            busy.try_set(false);
        });
    };
    let send = StoredValue::new(send);

    view! {
        <div class="mt-2 pt-2 border-t border-stone-100 dark:border-stone-800 text-xs"
            data-testid="task-waiting-section">
            {move || match waiting.get() {
                None => view! { <p class="text-stone-400">"Loading\u{2026}"</p> }.into_any(),
                Some(Err(())) => view! {
                    <p role="alert" class="text-stone-500">
                        "Couldn\u{2019}t load who this waits on. "
                        <button type="button" class="underline" on:click=move |_| load.update(|n| *n += 1)>
                            "Retry"
                        </button>
                    </p>
                }.into_any(),
                Some(Ok(w)) => {
                    let since = w.as_ref().map_or(today, |w| w.since);
                    let on = w.as_ref().and_then(|w| w.on.clone());
                    let current = choice_of(&on);
                    let others_name = matches!(current.as_str(), OTHERS)
                        .then(|| on.as_ref().and_then(|p| p.name().map(str::to_string)).unwrap_or_else(|| "someone".into()));
                    let chosen = StoredValue::new(current.clone());
                    let day = StoredValue::new(since);
                    view! {
                        <div class="flex items-center gap-2 flex-wrap">
                            <label for=format!("waiting-on-{task_id}") class="text-stone-500">"Waiting on"</label>
                            <select
                                id=format!("waiting-on-{task_id}")
                                aria-label="Waiting on"
                                class="rounded border border-stone-200 dark:border-stone-700 bg-transparent px-1 py-0.5"
                                aria-disabled=move || busy.get().to_string()
                                on:change=move |ev| {
                                    let v = event_target_value(&ev);
                                    chosen.set_value(v.clone());
                                    send.with_value(|f| f(v, day.get_value()));
                                }
                            >
                                <option value="" selected=current.is_empty()>"Nobody named"</option>
                                {others_name.map(|n| view! {
                                    <option value=OTHERS selected=true disabled=true>{n}" (not yours)"</option>
                                })}
                                <optgroup label="People">
                                    {move || people.get().into_iter().map(|(v, n)| {
                                        let sel = v == chosen.get_value();
                                        view! { <option value=v selected=sel>{n}</option> }
                                    }).collect_view()}
                                </optgroup>
                                <optgroup label="Companies">
                                    {move || companies.get().into_iter().map(|(v, n)| {
                                        let sel = v == chosen.get_value();
                                        view! { <option value=v selected=sel>{n}</option> }
                                    }).collect_view()}
                                </optgroup>
                            </select>
                            <label for=format!("waiting-since-{task_id}") class="text-stone-500">"since"</label>
                            <input
                                id=format!("waiting-since-{task_id}")
                                type="date"
                                data-testid="waiting-since"
                                class="rounded border border-stone-200 dark:border-stone-700 bg-transparent px-1 py-0.5"
                                prop:value=since.to_string()
                                max=today.to_string()
                                on:change=move |ev| {
                                    let Some(d) = parse_date(&event_target_value(&ev)) else { return };
                                    day.set_value(d);
                                    // Someone else's party can't be sent back: a
                                    // new day then names nobody, and says so.
                                    let c = chosen.get_value();
                                    let c = if c == OTHERS { String::new() } else { c };
                                    send.with_value(|f| f(c, d));
                                }
                            />
                            <span class="text-stone-500" data-testid="waiting-age">
                                {common::task_waiting::age_words(since, today)}
                            </span>
                        </div>
                    }.into_any()
                }
            }}
            {move || error.get().map(|e| view! { <p role="alert" class="mt-1 text-heat-max">{e}</p> })}
        </div>
    }
}
