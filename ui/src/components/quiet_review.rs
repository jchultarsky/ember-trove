//! The review of quiet projects on the dashboard (#443, readiness slice 1;
//! owner decisions of 2026-12-08).
//!
//! One line when any of the reader's own active projects has gone
//! untouched for the threshold ("32 active projects have been quiet for
//! 60 days."), opening a list: each row parks (the park dialog, with its
//! handover note) or keeps the project active. "Park all shown, without
//! notes" parks the list after a confirmation, paced.
//!
//! What is quiet, and in what order, is `common::quiet` on the server:
//! the page shows the answer as it comes. A secondary read: while it
//! loads, or if it fails, the section is not there.

use common::id::NodeId;
use common::project_state::ProjectState;
use common::quiet::{QuietProject, QuietReview, notice};
use leptos::prelude::*;

use crate::components::data_health_view::InlineConfirm;
use crate::components::format_helpers::format_relative_short;
use crate::components::task_actions::paced;
use crate::components::toast::{ToastLevel, push_toast};

const ROW_BUTTON: &str = "px-2 py-1 rounded-md text-xs border border-stone-200 \
    dark:border-stone-700 text-stone-700 dark:text-stone-200 hover:bg-stone-100 \
    dark:hover:bg-stone-800 aria-disabled:opacity-50";

/// The section. `refresh` is the dashboard's: a park moves the project to
/// the Parked group, so the whole page reads again.
#[component]
pub fn QuietReviewSection(refresh: RwSignal<u32>) -> impl IntoView {
    let review: RwSignal<Option<QuietReview>> = RwSignal::new(None);
    let read = LocalResource::new(move || {
        refresh.track();
        crate::api::fetch_quiet_review()
    });
    // The read's answer replaces what is shown; a keep's answer too.
    Effect::new(move |_| {
        if let Some(Ok(answer)) = read.get() {
            review.set(Some(answer));
        }
    });
    let open = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let confirm_all = RwSignal::new(false);

    let keep = move |id: NodeId| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::keep_quiet_project(id).await {
                Ok(answer) => {
                    review.try_set(Some(answer));
                }
                Err(e) => push_toast(
                    ToastLevel::Error,
                    format!("Couldn\u{2019}t keep it active: {e}"),
                ),
            }
            busy.try_set(false);
        });
    };
    let park_one = move |id: NodeId| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        crate::components::project_state::declare(
            id,
            ProjectState::Parked,
            move |_| {
                busy.try_set(false);
                refresh.try_update(|n| *n += 1);
            },
            move || {
                busy.try_set(false);
            },
        );
    };
    let park_all = move || {
        let ids: Vec<NodeId> = review
            .get_untracked()
            .map(|r| r.projects.iter().map(|p| p.node_id).collect())
            .unwrap_or_default();
        if ids.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        confirm_all.set(false);
        wasm_bindgen_futures::spawn_local(async move {
            let (parked, failed) = paced(ids, |id| {
                crate::api::declare_project_state(id, ProjectState::Parked, None)
            })
            .await;
            let said = match (parked.len(), failed) {
                (n, 0) => format!("Parked {n}"),
                (n, f) => format!("Parked {n}; {f} couldn\u{2019}t be parked"),
            };
            let level = if failed == 0 {
                ToastLevel::Success
            } else {
                ToastLevel::Error
            };
            push_toast(level, said);
            busy.try_set(false);
            refresh.try_update(|n| *n += 1);
        });
    };

    view! {
        {move || {
            let shown = review.get()?;
            let count = shown.projects.len();
            let line = notice(count, shown.after_days)?;
            Some(view! {
                <section data-testid="quiet-review"
                    class="rounded-lg border border-stone-200 dark:border-stone-700 px-4 py-3">
                    <div class="flex flex-wrap items-center gap-x-3 gap-y-2">
                        <span class="material-symbols-outlined text-stone-400" style="font-size: 18px;"
                            aria-hidden="true">"pause_circle"</span>
                        <span class="text-sm text-stone-700 dark:text-stone-200"
                            data-testid="quiet-notice">{line}</span>
                        <button type="button"
                            class="text-sm text-ember hover:underline"
                            aria-expanded=move || if open.get() { "true" } else { "false" }
                            data-testid="quiet-toggle"
                            on:click=move |_| open.update(|o| *o = !*o)>
                            {move || if open.get() { "Hide" } else { "Review" }}
                        </button>
                    </div>
                    {move || open.get().then(|| {
                        let projects = review.get().map(|r| r.projects).unwrap_or_default();
                        let n = projects.len();
                        view! {
                            <ul class="mt-3 divide-y divide-stone-100 dark:divide-stone-800"
                                data-testid="quiet-list">
                                {projects.into_iter().map(|p| view! {
                                    <QuietRow project=p busy=busy
                                        on_park=Callback::new(park_one)
                                        on_keep=Callback::new(keep) />
                                }).collect_view()}
                            </ul>
                            <div class="mt-3 flex justify-end">
                                {move || if confirm_all.get() {
                                    view! {
                                        <InlineConfirm
                                            question=format!(
                                                "Park all {n} without a handover note? Each keeps its Brief as it is."
                                            )
                                            commit="Park all"
                                            on_confirm=Callback::new(move |()| park_all())
                                            on_cancel=Callback::new(move |()| confirm_all.set(false)) />
                                    }.into_any()
                                } else {
                                    view! {
                                        <button type="button" class=ROW_BUTTON
                                            data-testid="quiet-park-all"
                                            aria-disabled=move || if busy.get() { "true" } else { "false" }
                                            on:click=move |_| if !busy.get_untracked() {
                                                confirm_all.set(true);
                                            }>
                                            "Park all shown, without notes"
                                        </button>
                                    }.into_any()
                                }}
                            </div>
                        }
                    })}
                </section>
            })
        }}
    }
}

/// One quiet project.
#[component]
fn QuietRow(
    project: QuietProject,
    busy: RwSignal<bool>,
    on_park: Callback<NodeId>,
    on_keep: Callback<NodeId>,
) -> impl IntoView {
    let id = project.node_id;
    let touched = format!(
        "Last touched {}",
        format_relative_short(&project.last_touch)
    );
    let brief = match project.brief_updated_at {
        Some(at) => format!("Brief {}", format_relative_short(&at)),
        None => "No Brief".to_string(),
    };
    let title = project.title;
    view! {
        <li class="py-2 flex flex-wrap items-center gap-x-3 gap-y-1"
            data-testid="quiet-row" data-node-id=id.to_string()>
            <a href=format!("/nodes/{id}")
                class="flex-1 min-w-[10rem] text-sm font-medium text-stone-800 dark:text-stone-100 hover:underline">
                {title.clone()}
            </a>
            <span class="text-xs text-stone-500 dark:text-stone-400">{touched}</span>
            <span class="text-xs text-stone-500 dark:text-stone-400">{brief}</span>
            <button type="button" class=ROW_BUTTON
                aria-label=format!("Park {title}")
                aria-disabled=move || if busy.get() { "true" } else { "false" }
                on:click=move |_| if !busy.get_untracked() { on_park.run(id) }>
                "Park\u{2026}"
            </button>
            <button type="button" class=ROW_BUTTON
                aria-label=format!("Keep {title} active")
                aria-disabled=move || if busy.get() { "true" } else { "false" }
                on:click=move |_| if !busy.get_untracked() { on_keep.run(id) }>
                "Keep active"
            </button>
        </li>
    }
}
