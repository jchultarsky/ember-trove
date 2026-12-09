//! The debrief after a call (#457): one dialog for what was said (a note
//! under the call's heading), what we owe (tasks), what they owe (Waiting
//! tasks on one of the reader's own People or Companies) and, when asked
//! for, the Brief. One save: `POST /nodes/{id}/debrief` writes all of it
//! or nothing.
//!
//! - Offered by `common::debrief::offered` (a call on a Project that has
//!   taken place by the reader's clock), from History's occurred events,
//!   the Agenda and the prep sheet. The route decides; the page offers.
//! - What was typed is kept on the device (`DebriefDraft`, under the
//!   form-draft prefix) until it is saved or discarded.
//! - The chooser offers only the reader's own People and Companies; the
//!   call's People come first.
//! - Names, titles and the note are text, never HTML.

use common::brief::BriefInput;
use common::debrief::{DebriefDraft, DebriefRequest, TheyOwe, WeOwe};
use common::event::ListedEvent;
use common::id::NodeId;
use common::when::{TimeOfDay, parse_date};
use leptos::prelude::*;

use crate::components::format_helpers::local_today;
use crate::components::mention_picker::MentionPicker;
use crate::components::modals::{ModalPlacement, ModalShell};
use crate::components::people_view::{HINT_CLASS, INPUT_CLASS, LABEL_CLASS};
use crate::components::resizable_editor::ResizableEditor;
use crate::components::toast::{ToastLevel, push_toast};

/// The icon of the debrief, beside a call.
pub const DEBRIEF_ICON: &str = "edit_note";

/// The reader's own time of day, for "has the call taken place".
#[must_use]
pub fn local_time_of_day() -> Option<TimeOfDay> {
    let d = js_sys::Date::new_0();
    TimeOfDay::from_hms(d.get_hours(), d.get_minutes(), 0)
}

/// Whether the reader is offered a debrief of `e` now.
#[must_use]
pub fn offered_now(e: &ListedEvent) -> bool {
    e.may_edit && common::debrief::offered(e, local_today(), local_time_of_day())
}

/// Told by the page a debrief was saved on, so it reads again what a
/// debrief writes (the tasks, History, the Brief). Absent elsewhere.
#[derive(Clone, Copy)]
pub struct DebriefWritten(pub Callback<()>);

type Rows = RwSignal<Vec<(u32, RwSignal<String>, RwSignal<String>)>>;

fn rows_of(
    list: &[(String, String)],
    next: &StoredValue<u32>,
) -> Vec<(u32, RwSignal<String>, RwSignal<String>)> {
    list.iter()
        .map(|(a, b)| {
            next.update_value(|n| *n += 1);
            (
                next.get_value(),
                RwSignal::new(a.clone()),
                RwSignal::new(b.clone()),
            )
        })
        .collect()
}

fn read_rows(rows: Rows) -> Vec<(String, String)> {
    rows.with_untracked(|r| {
        r.iter()
            .map(|(_, a, b)| (a.get_untracked(), b.get_untracked()))
            .collect()
    })
}

/// A button that opens the debrief of `event` (or of no call, from the
/// prep sheet), with its dialog.
#[component]
pub fn DebriefButton(
    node_id: NodeId,
    #[prop(optional_no_strip)] event: Option<ListedEvent>,
    #[prop(into)] label: String,
    #[prop(optional)] test_id: Option<&'static str>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let aria = match &event {
        Some(e) => format!("Debrief {}", e.event.title),
        None => label.clone(),
    };
    view! {
        <button
            type="button"
            class="inline-flex items-center gap-0.5 text-xs font-medium text-stone-600
                dark:text-stone-300 hover:text-ember cursor-pointer"
            data-testid=test_id.unwrap_or("debrief-open")
            aria-label=aria
            on:click=move |_| open.set(true)
        >
            <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">{DEBRIEF_ICON}</span>
            {label}
        </button>
        {move || open.get().then(|| view! {
            <DebriefDialog node_id=node_id event=event.clone() open=open />
        })}
    }
}

#[component]
fn DebriefDialog(
    node_id: NodeId,
    #[prop(optional_no_strip)] event: Option<ListedEvent>,
    open: RwSignal<bool>,
) -> impl IntoView {
    let written = use_context::<DebriefWritten>();
    let event_id = event.as_ref().map(|e| e.event.id);
    let draft_key = StoredValue::new(use_context::<crate::auth::AuthState>().and_then(|a| {
        match a.get_untracked() {
            crate::auth::AuthStatus::Authenticated(u) => {
                Some(DebriefDraft::key(&u.sub, node_id, event_id))
            }
            _ => None,
        }
    }));
    let kept = draft_key
        .get_value()
        .and_then(|k| crate::draft::read_debrief_draft(&k))
        .unwrap_or_default();
    let restored = !kept.is_empty();
    let next = StoredValue::new(0u32);
    let note = RwSignal::new(kept.note.clone());
    let we_owe: Rows = RwSignal::new(rows_of(&kept.we_owe, &next));
    let they_owe: Rows = RwSignal::new(rows_of(&kept.they_owe, &next));
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    // The Brief block: closed unless asked for; filled from the Brief.
    let with_brief = RwSignal::new(false);
    let brief_read = RwSignal::new(None::<Result<Option<common::brief::ProjectBrief>, ()>>);
    let headline = RwSignal::new(String::new());
    let pitch = RwSignal::new(String::new());
    let points = RwSignal::new(String::new());
    Effect::new(move |_| {
        if !with_brief.get() || brief_read.get_untracked().is_some() {
            return;
        }
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_brief(node_id).await.map_err(|_| ());
            if let Ok(Some(b)) = &read {
                headline.try_set(b.headline.clone().unwrap_or_default());
                pitch.try_set(b.pitch.clone());
                points.try_set(b.points.join("\n"));
            }
            brief_read.try_set(Some(read));
        });
    });

    // The chooser: the call's People first, then the reader's own.
    let on_call: Vec<(String, String)> = event
        .as_ref()
        .map(|e| {
            e.people
                .iter()
                .map(|p| (format!("person:{}", p.person_id), p.display_name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let on_call = StoredValue::new(on_call);
    let parties = RwSignal::new(Vec::<(String, String)>::new());
    wasm_bindgen_futures::spawn_local(async move {
        let mut all = Vec::new();
        if let Ok(list) = crate::api::fetch_people(None).await {
            all.extend(
                list.into_iter()
                    .map(|p| (format!("person:{}", p.id), p.display_name)),
            );
        }
        if let Ok(list) = crate::api::fetch_companies().await {
            all.extend(
                list.into_iter()
                    .map(|c| (format!("company:{}", c.id), c.name)),
            );
        }
        parties.try_set(all);
    });

    // Kept on the device as it is typed.
    Effect::new(move |_| {
        let d = DebriefDraft {
            note: note.get(),
            we_owe: we_owe.with(|r| r.iter().map(|(_, a, b)| (a.get(), b.get())).collect()),
            they_owe: they_owe.with(|r| r.iter().map(|(_, a, b)| (a.get(), b.get())).collect()),
            saved_at: None,
        };
        if let Some(k) = draft_key.get_value() {
            crate::draft::write_debrief_draft(&k, &d);
        }
    });

    let add_row = move |rows: Rows| {
        next.update_value(|n| *n += 1);
        let id = next.get_value();
        rows.update(|r| {
            r.push((
                id,
                RwSignal::new(String::new()),
                RwSignal::new(String::new()),
            ))
        });
    };
    if we_owe.with_untracked(Vec::is_empty) {
        add_row(we_owe);
    }
    if they_owe.with_untracked(Vec::is_empty) {
        add_row(they_owe);
    }

    let close = Callback::new(move |()| open.set(false));
    let discard = move |_| {
        if let Some(k) = draft_key.get_value() {
            crate::draft::clear_form_draft(&k);
        }
        open.set(false);
    };

    let save = move || {
        if saving.get_untracked() {
            return;
        }
        let mut refusal = None;
        let we: Vec<WeOwe> = read_rows(we_owe)
            .into_iter()
            .filter(|(t, _)| !t.trim().is_empty())
            .map(|(title, due)| WeOwe {
                title: title.trim().to_string(),
                due: parse_date(due.trim()),
            })
            .collect();
        let they: Vec<TheyOwe> = read_rows(they_owe)
            .into_iter()
            .filter(|(t, _)| !t.trim().is_empty())
            .filter_map(
                |(title, on)| match crate::components::task_waiting::party_of(&on) {
                    Some(on) => Some(TheyOwe {
                        title: title.trim().to_string(),
                        on,
                    }),
                    None => {
                        refusal = Some("Choose who owes each thing they owe.".to_string());
                        None
                    }
                },
            )
            .collect();
        if let Some(why) = refusal {
            error.set(Some(why));
            return;
        }
        let brief = if with_brief.get_untracked() {
            match brief_read.get_untracked() {
                Some(Ok(b)) => Some(BriefInput {
                    headline: Some(headline.get_untracked()).filter(|h| !h.trim().is_empty()),
                    pitch: pitch.get_untracked(),
                    points: points
                        .get_untracked()
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(str::to_string)
                        .collect(),
                    expected_updated_at: b.map(|b| b.updated_at),
                }),
                _ => {
                    error.set(Some(
                        "The Brief hasn\u{2019}t loaded: close it, or wait.".into(),
                    ));
                    return;
                }
            }
        } else {
            None
        };
        let req = DebriefRequest {
            event_id,
            note: note.get_untracked(),
            we_owe: we,
            they_owe: they,
            brief,
            today: local_today(),
        };
        // The API's own words, without the round trip.
        if let Err(e) = common::debrief::plan(&req, None) {
            error.set(Some(e.to_string()));
            return;
        }
        saving.set(true);
        error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::save_debrief(node_id, &req).await {
                Ok(saved) => {
                    if let Some(k) = draft_key.try_get_value().flatten() {
                        crate::draft::clear_form_draft(&k);
                    }
                    push_toast(ToastLevel::Success, saved.words());
                    open.try_set(false);
                    if let Some(w) = written {
                        w.0.try_run(());
                    }
                }
                Err(e) => {
                    error.try_set(Some(e.to_string()));
                }
            }
            saving.try_set(false);
        });
    };
    let save = StoredValue::new(save);

    let note_ref: NodeRef<leptos::html::Textarea> = NodeRef::new();
    let mentions = MentionPicker::new(note, note_ref);
    let heading = match &event {
        Some(e) => common::debrief::heading(Some(common::debrief::Call {
            id: e.event.id,
            title: &e.event.title,
            on_day: e.event.on_day,
        }))
        .trim_matches('*')
        .to_string(),
        None => "Debrief".to_string(),
    };

    let chooser = move |value: RwSignal<String>, label: String| {
        view! {
            <select class=INPUT_CLASS aria-label=label data-testid="debrief-party"
                prop:value=move || value.get()
                on:change=move |ev| value.set(event_target_value(&ev))>
                <option value="">"Who owes it\u{2026}"</option>
                {move || {
                    let first = on_call.get_value();
                    let rest: Vec<_> = parties
                        .get()
                        .into_iter()
                        .filter(|(v, _)| !first.iter().any(|(f, _)| f == v))
                        .collect();
                    let sel = value.get_untracked();
                    view! {
                        {(!first.is_empty()).then(|| view! {
                            <optgroup label="On this call">
                                {first.into_iter().map(|(v, n)| {
                                    let s = v == sel;
                                    view! { <option value=v selected=s>{n}</option> }
                                }).collect_view()}
                            </optgroup>
                        })}
                        {rest.into_iter().map(|(v, n)| {
                            let s = v == sel;
                            view! { <option value=v selected=s>{n}</option> }
                        }).collect_view()}
                    }
                }}
            </select>
        }
    };

    view! {
        <ModalShell
            show=open
            on_close=close
            label="Debrief"
            placement=ModalPlacement::Sheet
            panel_class="h-full sm:h-auto sm:max-h-[90vh] sm:max-w-2xl flex flex-col"
        >
            <div class="flex items-center justify-between gap-3 px-4 py-3 border-b border-stone-200 dark:border-stone-800"
                data-testid="debrief-dialog">
                <h2 class="font-display text-lg text-stone-900 dark:text-stone-100 break-words">{heading.clone()}</h2>
            </div>
            <div class="flex-1 overflow-y-auto px-4 py-4 space-y-4">
                {restored.then(|| view! {
                    <p class=HINT_CLASS data-testid="debrief-restored">
                        "What you typed before is back. "
                        <button type="button" class="underline cursor-pointer" on:click=discard>"Discard it"</button>
                    </p>
                })}
                <div>
                    <span class=LABEL_CLASS id="debrief-note-label">"What was said"</span>
                    <ResizableEditor
                        value=note
                        node_ref=note_ref
                        mentions=mentions
                        aria_label="What was said".to_string()
                        placeholder="Notes from the call\u{2026} (@ to mention someone)"
                        on_submit=Callback::new(move |()| save.with_value(|s| s()))
                        class="w-full rounded-lg border border-stone-200 dark:border-stone-700 bg-transparent \
                            px-3 py-2 text-sm text-stone-800 dark:text-stone-200 resize-y min-h-[96px] \
                            focus:outline-none".to_string()
                    />
                </div>
                <fieldset class="space-y-2" data-testid="debrief-we-owe">
                    <legend class=LABEL_CLASS>"We owe"</legend>
                    <For each=move || we_owe.get() key=|r| r.0 let:row>
                        <div class="flex flex-wrap gap-2" data-testid="debrief-we-row">
                            <input type="text" class=format!("{INPUT_CLASS} flex-1 min-w-40") autocomplete="off"
                                aria-label="What we owe"
                                prop:value=move || row.1.get()
                                on:input=move |ev| row.1.set(event_target_value(&ev)) />
                            <input type="date" class=format!("{INPUT_CLASS} w-40") aria-label="Due"
                                prop:value=move || row.2.get()
                                on:input=move |ev| row.2.set(event_target_value(&ev)) />
                        </div>
                    </For>
                    <button type="button" class="text-xs underline cursor-pointer"
                        on:click=move |_| add_row(we_owe)>"Add another"</button>
                </fieldset>
                <fieldset class="space-y-2" data-testid="debrief-they-owe">
                    <legend class=LABEL_CLASS>"They owe"</legend>
                    <For each=move || they_owe.get() key=|r| r.0 let:row>
                        <div class="flex flex-wrap gap-2" data-testid="debrief-they-row">
                            <input type="text" class=format!("{INPUT_CLASS} flex-1 min-w-40") autocomplete="off"
                                aria-label="What they owe"
                                prop:value=move || row.1.get()
                                on:input=move |ev| row.1.set(event_target_value(&ev)) />
                            {chooser(row.2, "Who owes it".to_string())}
                        </div>
                    </For>
                    <button type="button" class="text-xs underline cursor-pointer"
                        on:click=move |_| add_row(they_owe)>"Add another"</button>
                    <p class=HINT_CLASS>"Each becomes a Waiting task, waiting since the call."</p>
                </fieldset>
                <div>
                    <label class="flex items-center gap-2 text-sm text-stone-700 dark:text-stone-300">
                        <input type="checkbox" data-testid="debrief-brief-toggle"
                            prop:checked=move || with_brief.get()
                            on:change=move |ev| with_brief.set(event_target_checked(&ev)) />
                        "Also update the Brief"
                    </label>
                    {move || with_brief.get().then(|| match brief_read.get() {
                        None => view! { <p class=HINT_CLASS>"Loading the Brief\u{2026}"</p> }.into_any(),
                        Some(Err(())) => view! {
                            <p class=HINT_CLASS role="alert">"Couldn\u{2019}t load the Brief."</p>
                        }.into_any(),
                        Some(Ok(_)) => view! {
                            <div class="mt-2 space-y-2" data-testid="debrief-brief">
                                <label class=LABEL_CLASS for="debrief-headline">"Headline"</label>
                                <input id="debrief-headline" type="text" class=INPUT_CLASS autocomplete="off"
                                    prop:value=move || headline.get()
                                    on:input=move |ev| headline.set(event_target_value(&ev)) />
                                <label class=LABEL_CLASS for="debrief-pitch">"Where it stands"</label>
                                <textarea id="debrief-pitch" rows="3" class=INPUT_CLASS
                                    prop:value=move || pitch.get()
                                    on:input=move |ev| pitch.set(event_target_value(&ev)) />
                                <label class=LABEL_CLASS for="debrief-points">"Points, one a line"</label>
                                <textarea id="debrief-points" rows="3" class=INPUT_CLASS
                                    prop:value=move || points.get()
                                    on:input=move |ev| points.set(event_target_value(&ev)) />
                            </div>
                        }.into_any(),
                    })}
                </div>
                {move || error.get().map(|e| view! {
                    <p role="alert" tabindex="-1" class="text-sm text-heat-max" data-testid="debrief-error">{e}</p>
                })}
            </div>
            <div class="flex items-center justify-end gap-2 px-4 pt-3 border-t border-stone-200 dark:border-stone-800"
                style="padding-bottom: max(0.75rem, env(safe-area-inset-bottom));">
                <button type="button"
                    class="px-3 py-2 rounded-lg text-sm text-stone-600 dark:text-stone-300 hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer"
                    on:click=move |_| open.set(false)>
                    "Cancel"
                </button>
                <button type="button" data-testid="debrief-save"
                    class="px-4 py-2 rounded-lg text-sm font-medium bg-ember hover:bg-ember-strong text-white
                        cursor-pointer flex items-center gap-1.5"
                    aria-disabled=move || if saving.get() { "true" } else { "false" }
                    on:click=move |_| save.with_value(|s| s())>
                    <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"check"</span>
                    "Save debrief"
                </button>
            </div>
        </ModalShell>
    }
}
