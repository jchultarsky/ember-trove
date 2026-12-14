//! Shared display-mode skeleton for task rows.
//!
//! My Day (`task_row.rs`) and the node task panel (`task_panel.rs`) are
//! both "lists of tasks" and share one geometry contract:
//!
//! ```text
//! [checkbox] [ title line  (dot + title)          ] [action cluster]
//!            [ meta line   (chips · due · badges) ]
//! ```
//!
//! The title leads; supporting metadata sits on a small second line that
//! wraps freely at phone widths. Each list keeps its own outer container
//! (drag/click/borders genuinely differ). Edit mode is shared too:
//! [`TaskEditor`] is the one inline editor (#132), and [`PriorityPicker`]
//! the one priority control.

#[allow(unused_imports)]
use common::when::{Date, Strf, Timestamp};
use std::sync::Arc;

use common::id::{NodeId, TaskId};
use common::task::{TaskPriority, TaskStatus, UpdateTaskRequest};
use leptos::prelude::*;

use crate::components::due_date_field::DueDateField;
use crate::components::icon_button::{IconButton, IconButtonVariant};
use crate::components::mention_picker::MentionPicker;
use crate::components::resizable_editor::ResizableEditor;
use crate::components::task_actions::TaskEditDraft;
use crate::components::task_common::WAITING_TONE;
use crate::components::task_dependencies::TaskDependenciesSection;
use crate::components::task_row::TaskEditorHeights;

/// Standard task checkbox classes (5×5, amber hover) — pair with an amber
/// fill + white `check` glyph when done.
pub const CHECKBOX_CLASS: &str = "flex-shrink-0 mt-0.5 w-5 h-5 rounded border-2 \
     border-stone-300 dark:border-stone-600 flex items-center \
     justify-center hover:border-amber-500 transition-colors cursor-pointer";

/// The task checkbox: ticked (amber fill + `check`) for terminal statuses.
/// Clicks never bubble to the row (rows navigate on click). Wire `on_toggle`
/// to [`crate::components::task_actions::toggle_done`], passing the event
/// for the completion spark.
#[component]
pub fn TaskCheckbox(
    /// Reactive "is this task ticked" (`status_done(&status.get())`).
    #[prop(into)]
    done: Signal<bool>,
    #[prop(into)] on_toggle: Callback<web_sys::MouseEvent>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class=CHECKBOX_CLASS
            style=move || if done.get() {
                "background:#d97706;border-color:#d97706;"
            } else { "" }
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                on_toggle.run(ev);
            }
            title="Toggle done"
            aria-pressed=move || if done.get() { "true" } else { "false" }
        >
            {move || done.get().then(|| view! {
                <span aria-hidden="true" class="material-symbols-outlined text-white" style="font-size:13px;">"check"</span>
            })}
        </button>
    }
}

/// The row ☀ action (Add to / Remove from My Day): filled amber when the task
/// is in My Day. Wire `on_toggle` to
/// [`crate::components::task_actions::toggle_my_day`].
#[component]
pub fn MyDayButton(
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] on_toggle: Callback<()>,
) -> impl IntoView {
    let label = move || {
        if active.get() {
            "Remove from My Day"
        } else {
            "Add to My Day"
        }
    };
    view! {
        <button
            type="button"
            class=move || if active.get() {
                "p-1.5 rounded text-amber-500 bg-amber-50 dark:text-amber-400 \
                 dark:bg-amber-900/30 hover:text-amber-600 dark:hover:text-amber-300 \
                 transition-colors cursor-pointer".to_string()
            } else {
                action_btn_class("hover:text-amber-500 dark:hover:text-amber-400")
            }
            title=label
            aria-label=label
            aria-pressed=move || if active.get() { "true" } else { "false" }
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                on_toggle.run(());
            }
        >
            <span
                class="material-symbols-outlined"
                style=move || if active.get() {
                    "font-size:16px; font-variation-settings: 'FILL' 1;"
                } else {
                    "font-size:16px;"
                }
            >"wb_sunny"</span>
        </button>
    }
}

/// The row Copy action (#269): puts the task's title on the clipboard as the
/// row shows it (plain text, no Markdown source). Rows are drag sources, so a
/// mouse can't select their text; this is the one-click path instead, and it
/// leaves drag-to-reorder untouched. `title` is read on click, so an edited
/// title copies its latest value.
#[component]
pub fn CopyTaskButton(#[prop(into)] title: Signal<String>) -> impl IntoView {
    view! {
        <button
            type="button"
            class=action_btn_class("hover:text-stone-600 dark:hover:text-stone-300")
            title="Copy task"
            aria-label="Copy task"
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                let text = crate::markdown::markdown_inline_plain_text(&title.get_untracked());
                crate::components::format_helpers::copy_to_clipboard(&text);
                crate::components::toast::push_toast(
                    crate::components::toast::ToastLevel::Success,
                    "Copied.",
                );
            }
        >
            <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">"content_copy"</span>
        </button>
    }
}

/// Text colour and selected tint per priority: the row dot's colours
/// (`priority_dot_view`), so the picker and the dot read as one cue.
fn priority_tint(p: &TaskPriority) -> (&'static str, &'static str) {
    match p {
        TaskPriority::High => ("#ef4444", "rgba(239,68,68,0.12)"),
        TaskPriority::Medium => ("#f59e0b", "rgba(245,158,11,0.14)"),
        TaskPriority::Low => ("#9ca3af", "rgba(156,163,175,0.18)"),
    }
}

/// One option of a [`SegmentedRadio`].
#[derive(Clone)]
struct Segment {
    /// The wire string the picker's signal holds when this is chosen.
    value: &'static str,
    label: &'static str,
    /// Text colour and selected tint when checked.
    tint: (&'static str, &'static str),
}

/// A labelled segmented radio group over a few fixed options: the shape of
/// every small picker in the task editor ([`PriorityPicker`],
/// [`StatePicker`]). Labels, not colour-only dots (WCAG 1.4.1); WAI-ARIA APG
/// radio group — one tab stop on the checked option, arrow keys move the
/// selection.
#[component]
fn SegmentedRadio(
    /// The group's accessible name.
    label: &'static str,
    testid: &'static str,
    segments: Vec<Segment>,
    /// The chosen option's wire string.
    value: RwSignal<String>,
    /// The option shown as chosen while `value` names none of them, so
    /// there is always exactly one checked option / tab stop.
    fallback: usize,
) -> impl IntoView {
    let segments = StoredValue::new(segments);
    let len = segments.with_value(Vec::len);
    let index_of = move |v: &str| {
        segments
            .with_value(|s| s.iter().position(|seg| seg.value == v))
            .unwrap_or(fallback)
    };
    let refs = StoredValue::new(
        (0..len)
            .map(|_| NodeRef::<leptos::html::Button>::new())
            .collect::<Vec<_>>(),
    );
    let on_keydown = move |ev: leptos::ev::KeyboardEvent| {
        let down = match ev.key().as_str() {
            "ArrowRight" | "ArrowDown" => true,
            "ArrowLeft" | "ArrowUp" => false,
            _ => return,
        };
        ev.prevent_default();
        ev.stop_propagation();
        let active = Some(index_of(&value.get_untracked()));
        let Some(i) = common::picker::step(active, len, down) else {
            return;
        };
        if let Some(v) = segments.with_value(|s| s.get(i).map(|seg| seg.value)) {
            value.set(v.to_string());
        }
        // Focus follows the selection (roving tab stop).
        if let Some(btn) = refs.with_value(|r| r.get(i).and_then(|n| n.get_untracked())) {
            let _ = btn.focus();
        }
    };
    view! {
        <div
            role="radiogroup"
            aria-label=label
            // `flex-wrap`, `max-w-full`: in a box narrower than its options
            // the group wraps. It must never cut an option off, which
            // `overflow-hidden` (for the rounded corners) would do silently.
            class="inline-flex flex-wrap max-w-full items-center rounded-lg border border-stone-200 dark:border-stone-700 overflow-hidden"
            data-testid=testid
            on:keydown=on_keydown
        >
            {segments
                .get_value()
                .into_iter()
                .enumerate()
                .map(|(i, seg)| {
                    let v = seg.value;
                    let (fg, tint) = seg.tint;
                    let checked = move || index_of(&value.get()) == i;
                    let node_ref = refs.with_value(|r| r.get(i).copied()).unwrap_or_default();
                    view! {
                        <button
                            type="button"
                            role="radio"
                            node_ref=node_ref
                            aria-checked=move || if checked() { "true" } else { "false" }
                            tabindex=move || if checked() { "0" } else { "-1" }
                            // Tighter at phone width: the editor is about
                            // 170px wide there, and three state labels at
                            // `px-2` were 13px wider than that (the last
                            // one was clipped). `px-1` leaves room.
                            class="text-xs px-1 sm:px-2 py-0.5 whitespace-nowrap transition-colors cursor-pointer \
                                   text-stone-500 dark:text-stone-400 \
                                   hover:bg-stone-100 dark:hover:bg-stone-800 \
                                   focus:outline-none focus-visible:ring-1 focus-visible:ring-amber-500"
                            style=move || if checked() {
                                format!("color:{fg};background-color:{tint};font-weight:600;")
                            } else {
                                String::new()
                            }
                            on:click=move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                value.set(v.to_string());
                            }
                        >
                            {seg.label}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// The one priority control (#132), over `TaskPriority::ALL`: used by every
/// task editor and the add-task form.
#[component]
pub fn PriorityPicker(
    /// The priority's wire string (`"low"` / `"medium"` / `"high"`).
    value: RwSignal<String>,
) -> impl IntoView {
    let segments = TaskPriority::ALL
        .iter()
        .map(|p| Segment {
            value: p.as_str(),
            label: p.label(),
            tint: priority_tint(p),
        })
        .collect::<Vec<_>>();
    // An unknown value reads as Medium (`parse_priority`).
    let fallback = TaskPriority::ALL
        .iter()
        .position(|p| *p == TaskPriority::Medium)
        .unwrap_or(0);
    view! {
        <SegmentedRadio
            label="Priority"
            testid="priority-picker"
            segments=segments
            value=value
            fallback=fallback
        />
    }
}

/// What the Calendar's day composer makes (S11b, #383): a task, an event
/// or a capture, over `common::calendar::Compose::ALL`. Neutral: none of
/// the three is urgent.
#[component]
pub fn ComposeKindPicker(
    /// The choice's wire string (`Compose::as_str`).
    value: RwSignal<String>,
) -> impl IntoView {
    let segments = common::calendar::Compose::ALL
        .iter()
        .map(|c| Segment {
            value: c.as_str(),
            label: c.label(),
            tint: ("#78716c", "rgba(120,113,108,0.18)"),
        })
        .collect::<Vec<_>>();
    view! {
        <SegmentedRadio
            label="What to add"
            testid="compose-kind"
            segments=segments
            value=value
            fallback=0
        />
    }
}

/// Text colour and selected tint per state. Cool or neutral, never warm:
/// warm colour means urgency here, and none of these states is urgent.
fn state_tint(s: &TaskStatus) -> (&'static str, &'static str) {
    match s {
        TaskStatus::Waiting => ("#0284c7", "rgba(14,165,233,0.15)"),
        TaskStatus::Cancelled => ("#9ca3af", "rgba(156,163,175,0.18)"),
        TaskStatus::Open | TaskStatus::Done => ("#78716c", "rgba(120,113,108,0.18)"),
    }
}

/// The one state control (S5a, #314), over `TaskStatus::PICKABLE`: Open,
/// Waiting, Cancelled. Done is not here; it is the row's checkbox. The task
/// editor shows it for a task that is not done.
#[component]
pub fn StatePicker(
    /// The state's wire string (`"open"` / `"waiting"` / `"cancelled"`).
    value: RwSignal<String>,
) -> impl IntoView {
    let segments = TaskStatus::PICKABLE
        .iter()
        .map(|s| Segment {
            value: s.as_str(),
            label: s.label(),
            tint: state_tint(s),
        })
        .collect::<Vec<_>>();
    view! {
        <SegmentedRadio
            label="State"
            testid="state-picker"
            segments=segments
            value=value
            fallback=0
        />
    }
}

/// The row badge of a state that needs saying: Waiting (cool, see
/// [`WAITING_TONE`]) and Cancelled (muted). Open is the unmarked case and
/// Done is the ticked checkbox, so neither has one.
pub fn state_badge_view(status: &TaskStatus) -> Option<AnyView> {
    let tone = match status {
        TaskStatus::Waiting => WAITING_TONE,
        TaskStatus::Cancelled => {
            "bg-stone-100 dark:bg-stone-800 text-stone-500 dark:text-stone-400"
        }
        TaskStatus::Open | TaskStatus::Done => return None,
    };
    Some(
        view! {
            <span class=format!("flex-shrink-0 px-1.5 rounded {tone}")
                data-testid="task-state">
                {status.label()}
            </span>
        }
        .into_any(),
    )
}

/// Who a Waiting task waits on and for how long (#455): "on Ada · 12
/// days", beside the Waiting badge. In the Waiting tone, never warm: it is
/// information. The name is text; the API sends it only to a reader it
/// may be told to (`common::task_waiting`).
pub fn waiting_badge_view(waiting: &common::task_waiting::Waiting, today: Date) -> AnyView {
    let age = common::task_waiting::age_words(waiting.since, today);
    let words = match &waiting.on {
        Some(p) => format!("on {} · {age}", p.name().unwrap_or("someone")),
        None => age,
    };
    view! {
        <span class=format!("flex-shrink-0 px-1.5 rounded {WAITING_TONE}")
            data-testid="task-waiting">
            {words}
        </span>
    }
    .into_any()
}

/// The icon of the decision flag (#467), in the font subset.
pub const DECISION_ICON: &str = "gavel";

/// "Decision · 3 days" on a row whose task asks its person for a decision
/// (#467). Neutral like "Blocked": the Decisions zone is what puts it in
/// front of its person, and the words say it, never a colour alone.
pub fn decision_badge_view(since: Date, today: Date) -> AnyView {
    let age = common::task_waiting::age_words(since, today);
    view! {
        <span class=BLOCKED_CHIP data-testid="task-decision" title="Decision needed">
            <span class="material-symbols-outlined" style="font-size:12px;"
                aria-hidden="true">{DECISION_ICON}</span>
            {format!("Decision · {age}")}
        </span>
    }
    .into_any()
}

/// The editor's "Decision needed" switch (#467): a checkbox with its
/// label, shown by the caller only while the draft's state is Open. Part
/// of the draft: Save sends it.
#[component]
pub fn DecisionSwitch(value: RwSignal<bool>) -> impl IntoView {
    view! {
        <label class="inline-flex items-center gap-1 text-xs text-stone-600 dark:text-stone-300
                      cursor-pointer select-none"
            data-testid="decision-switch">
            <input type="checkbox" class="accent-ember"
                prop:checked=move || value.get()
                on:change=move |ev| value.set(event_target_checked(&ev))
            />
            <span class="material-symbols-outlined" style="font-size:14px;"
                aria-hidden="true">{DECISION_ICON}</span>
            "Decision needed"
        </label>
    }
}

/// "Blocked" on a row whose task still waits for another (S5d): by how
/// many is in its tooltip and its accessible text. Neutral like Cancelled:
/// it is information, never urgency, and nothing about the task changes
/// (ONTOLOGY §6.4: surfaced, never enforced). The caller decides whether
/// to show it (`common::task_dependency::is_blocked`).
pub fn blocked_badge_view(blocked_by: u32) -> AnyView {
    let label = common::task_dependency::blocked_label(blocked_by);
    let rest = label.trim_start_matches("Blocked").to_string();
    blocked_chip(label, rest, "task-blocked")
}

/// The "Blocked" chip itself, one look for a task and for a node (S7b):
/// `label` is its tooltip, `rest` what a screen reader hears after the
/// word, `testid` says which it is.
pub fn blocked_chip(label: String, rest: String, testid: &'static str) -> AnyView {
    view! {
        <span class=BLOCKED_CHIP
            title=label
            data-testid=testid>
            <span class="material-symbols-outlined" style="font-size:12px;"
                aria-hidden="true">"block"</span>
            "Blocked"
            <span class="sr-only">{rest}</span>
        </span>
    }
    .into_any()
}

/// The chip's classes: neutral, never a warm colour (it is information,
/// not urgency).
pub const BLOCKED_CHIP: &str = "flex-shrink-0 inline-flex items-center gap-0.5 px-1.5 rounded text-xs \
     bg-stone-100 dark:bg-stone-800 text-stone-600 dark:text-stone-300";

/// "Project parked" on a My Day row whose project is parked or closed
/// (S6a): why an open task is in the Backlog and not carried into Today
/// or listed as overdue. It shows in Today as well, on a task its person
/// chose for today, so the wording says what the state does and not where
/// the row is. Muted like Cancelled: it is information, not urgency.
pub fn quiet_project_badge_view(state: common::project_state::ProjectState) -> AnyView {
    let text = format!("Project {}", state.label().to_lowercase());
    view! {
        <span class="flex-shrink-0 px-1.5 rounded bg-stone-100 dark:bg-stone-800 \
                     text-stone-500 dark:text-stone-400"
            title="Its project is not active: its tasks are not carried over into Today or listed as overdue"
            data-testid="task-project-state">
            {text}
        </span>
    }
    .into_any()
}

/// "Done Nov 12" for the meta line of a done task: the day it was
/// completed, on the reader's own calendar. A task completed before S5a has
/// no date, and shows nothing.
pub fn completed_badge_view(completed_at: Timestamp) -> AnyView {
    let day = crate::components::format_helpers::local_date(&completed_at);
    view! {
        <span class="flex-shrink-0 text-stone-400 dark:text-stone-500"
            data-testid="task-completed"
            title="Completed">
            {format!("Done {}", day.strf("%b %-d"))}
        </span>
    }
    .into_any()
}

/// [`TaskEditor`]'s title box. (The Inbox's roomier variant went with the
/// Inbox's task list, S4c.)
const EDITOR_TEXTAREA_CLASS: &str = "w-full bg-stone-100 dark:bg-stone-800 text-sm \
     text-stone-900 dark:text-stone-100 rounded px-2 py-1 resize-y \
     min-h-[40px] focus:outline-none focus:ring-1 focus:ring-amber-500";

/// The one inline task editor (#132): title, priority, state, due date,
/// Save / Cancel — the same controls and keys in My Day and the node
/// panel. The draft semantics live here too: Cancel resets every
/// field, Escape discards with "Edit discarded · Undo" (`TaskEditDraft`),
/// and Save hands the list the PATCH. Escape and Ctrl/⌘+Enter work from
/// any control, not just the title box. Each list keeps only its open
/// state (`close` / `reopen`) and its save side effects (`on_save`).
#[component]
pub fn TaskEditor(
    draft: TaskEditDraft,
    task_id: TaskId,
    /// The task's node: its dependencies name another Project's tasks by
    /// their Project.
    node_id: NodeId,
    /// The row's count of what still holds the task back. The
    /// dependencies section keeps it current, so the row's "Blocked" chip
    /// is right when the editor closes.
    blocked_by: RwSignal<u32>,
    /// The task's saved due date (the past-date warning's baseline).
    due: Option<Date>,
    /// Runs after the editor closed, with the PATCH to send (blank title =
    /// no call). Wire it to `task_actions::patch_task`.
    #[prop(into)]
    on_save: Callback<UpdateTaskRequest>,
    /// Close the editor (the list's open state).
    #[prop(into)]
    close: Callback<()>,
    /// Reopen it, from the Undo toast. Must tolerate a row that was
    /// refetched away meanwhile (`try_set`).
    reopen: Arc<dyn Fn() + Send + Sync>,
    /// The people the title is known to mention, as this reader may know
    /// them (#426): the row's `mentions`. A save puts the ones picked here
    /// beside them, so the row names them before the list is read again.
    #[prop(optional)]
    names: Option<RwSignal<Vec<common::mention::MentionName>>>,
) -> impl IntoView {
    // The `@` picker on the title (#426). Never the vault button.
    let title_ref = NodeRef::<leptos::html::Textarea>::new();
    let picker = MentionPicker::new(draft.title, title_ref);
    if let Some(names) = names {
        picker.set_known(names.get_untracked());
    }
    let save = Callback::new(move |()| {
        if let Some(req) = draft.take_request() {
            if let Some(names) = names {
                names.set(picker.names());
            }
            close.run(());
            on_save.run(req);
        }
    });
    let escape = Callback::new(move |()| {
        close.run(());
        let reopen = reopen.clone();
        draft.discard_with_undo(move || reopen());
    });
    let cancel = Callback::new(move |()| {
        draft.reset();
        close.run(());
    });
    // Keys from the other controls. The title box handles its own (and
    // `preventDefault`s them), so skip those here.
    let on_keydown = move |ev: leptos::ev::KeyboardEvent| {
        if ev.default_prevented() {
            return;
        }
        if ev.key() == "Escape" {
            ev.prevent_default();
            // Same reason as the title box: the window dispatcher would
            // otherwise read it as "leave the page" (#123).
            ev.stop_propagation();
            escape.run(());
        } else if ev.key() == "Enter" && (ev.ctrl_key() || ev.meta_key()) {
            ev.prevent_default();
            save.run(());
        }
    };
    view! {
        // Clicks stay in the editor (My Day rows navigate on click).
        <div
            class="space-y-2"
            data-testid="task-editor"
            on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()
            on:keydown=on_keydown
        >
            <ResizableEditor
                value=draft.title
                node_ref=title_ref
                mentions=picker
                no_vault=true
                placeholder="Task title\u{2026}"
                initial_height=TaskEditorHeights::saved(task_id)
                on_submit=save
                on_escape=escape
                on_resize=TaskEditorHeights::on_resize(task_id)
                class=EDITOR_TEXTAREA_CLASS.to_string()
            />
            <div class="flex items-center gap-2 flex-wrap">
                <PriorityPicker value=draft.priority />
                // Not for a done task: it is reopened with its checkbox,
                // and the picker has no "Done" to show as chosen.
                {draft.picks_state().then(|| view! { <StatePicker value=draft.status /> })}
                // Only an Open task can ask for a decision (#467): the
                // switch follows the state picked.
                {move || draft.picks_decision().then(|| view! { <DecisionSwitch value=draft.decision /> })}
                <DueDateField value=draft.due original=due />
                <span class="flex-1" />
                <IconButton
                    icon="check"
                    label="Save"
                    variant=IconButtonVariant::Save
                    stop_propagation=true
                    on_click=save
                />
                <IconButton icon="close" label="Cancel" stop_propagation=true on_click=cancel />
            </div>
            // What the task waits for (S5d). Not part of the draft: a
            // change there applies at once.
            <TaskDependenciesSection task_id=task_id node_id=node_id blocked_by=blocked_by />
            // Who it waits on (#455), for a task saved as Waiting. Applies
            // at once, like the dependencies.
            {draft.is_waiting().then(|| view! {
                <crate::components::task_waiting::TaskWaitingSection task_id=task_id />
            })}
        </div>
    }
}

/// Title classes: wraps below `sm` (phone real estate), truncates at sm+
/// (list density). `task-title` gives a link in it the look of a link
/// (`input.css`, #445).
pub const TITLE_CLASS: &str =
    "task-title text-sm text-stone-800 dark:text-stone-200 min-w-0 break-words sm:truncate";

/// Whether a click landed on a link (#445): a row that navigates on a
/// click leaves this one to the link.
pub fn on_a_link(ev: &web_sys::MouseEvent) -> bool {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest("a").ok().flatten())
        .is_some()
}

/// Compact icon-action button classes; pass the hover colour utilities
/// (e.g. `"hover:text-red-500 dark:hover:text-red-400"`).
pub fn action_btn_class(hover: &'static str) -> String {
    format!(
        "p-1.5 rounded text-stone-400 dark:text-stone-500 {hover} \
         hover:bg-stone-100 dark:hover:bg-stone-800 \
         transition-colors cursor-pointer disabled:opacity-50"
    )
}

/// The colour-coded priority dot (High red, Medium amber, Low renders
/// nothing), accessible name on title/aria-label.
pub fn priority_dot_view(priority: &TaskPriority) -> Option<AnyView> {
    let (style, label) = match priority {
        TaskPriority::High => ("color:#ef4444;", "High priority"),
        TaskPriority::Medium => ("color:#f59e0b;", "Medium priority"),
        TaskPriority::Low => return None,
    };
    Some(
        view! {
            <span
                class="flex-shrink-0 mt-1.5 sm:mt-0"
                style=format!("{style}font-size:8px;line-height:1;")
                title=label
                aria-label=label
                role="img"
            >"●"</span>
        }
        .into_any(),
    )
}

/// Standard due-date badge for the meta line: `⚠ due <date>` red when
/// overdue, muted otherwise.
pub fn due_badge_view(due: Date, overdue: bool) -> AnyView {
    let style = if overdue {
        "color:#dc2626;font-weight:600;"
    } else {
        "color:#9ca3af;"
    };
    let label = if overdue {
        format!("⚠ due {}", due.strf("%b %-d"))
    } else {
        format!("due {}", due.strf("%b %-d"))
    };
    view! {
        <span style=style class="flex-shrink-0" title="External deadline">{label}</span>
    }
    .into_any()
}

/// Display-mode body: title line over a wrapping meta line. Render inside a
/// `flex-1 min-w-0` body slot of a `flex items-start gap-2` row container.
#[component]
pub fn TaskRowBody(title_line: AnyView, meta_line: AnyView) -> impl IntoView {
    view! {
        <div class="flex items-start sm:items-center gap-2">{title_line}</div>
        <div class="flex flex-wrap items-center gap-x-2 gap-y-0.5 mt-0.5 text-xs">
            {meta_line}
        </div>
    }
}
