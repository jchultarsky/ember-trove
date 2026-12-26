//! The Versions section of a node page (called "Version History" until
//! S6d, when History came to mean what occurred about the node): previous
//! body snapshots. Each shows its text; the node's owner can put one back,
//! or delete it for good (2026-12-25: a password taken out of a body stayed
//! readable here).
//!
//! Which one is the current text is the server's answer (`is_current`): it
//! has no Restore and no Delete, because it is what the page says now.
use common::id::NodeId;
use common::node_version::{NodeVersion, count_words};
use leptos::prelude::*;
use uuid::Uuid;

use crate::api;
use crate::components::data_health_view::InlineConfirm;
use crate::components::format_helpers::format_timestamp;
use crate::components::icon_button::{IconButton, IconButtonVariant, icon_button_class};
use crate::components::load_error::LoadError;
use crate::components::toast::{ToastLevel, push_toast};

/// How many versions one read brings; "Show older versions" brings more.
const PAGE: usize = 20;

/// A refusal in the API's own words, else the error as it is.
fn said(e: &crate::error::UiError) -> String {
    e.explained().unwrap_or_else(|| e.to_string())
}

/// What the section has read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Loading,
    Failed,
    Loaded,
}

#[component]
pub fn VersionPanel(
    node_id: NodeId,
    /// Only the node's owner (or an admin) restores and deletes; anyone
    /// else sees the list read-only.
    is_owner: bool,
    /// Called after a successful restore so the parent can refresh the node body.
    on_restore: Callback<()>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let phase = RwSignal::new(Phase::Loading);
    let versions = RwSignal::new(Vec::<NodeVersion>::new());
    // Whether the last read came back full, so there may be older ones.
    let more = RwSignal::new(false);
    // One write at a time; Restore and both deletes share it.
    let busy = RwSignal::new(false);
    let confirming_all = RwSignal::new(false);
    let list_ref: NodeRef<leptos::html::Div> = NodeRef::new();
    let read = StoredValue::new(0u32);

    // The list from the top, or the next page of it.
    let load = move |older: bool| {
        read.update_value(|n| *n += 1);
        let this = read.get_value();
        let offset = if older {
            versions.with_untracked(Vec::len)
        } else {
            0
        };
        leptos::task::spawn_local(async move {
            let answer = api::fetch_versions(node_id, PAGE, offset).await;
            // Only the latest read, and only while the page is here.
            if read.try_get_value() != Some(this) {
                return;
            }
            match answer {
                Ok(page) => {
                    more.try_set(page.len() == PAGE);
                    versions.try_update(|list| {
                        if !older {
                            list.clear();
                        }
                        // A version saved since moves the pages along by one.
                        for v in page {
                            if !list.iter().any(|have| have.id == v.id) {
                                list.push(v);
                            }
                        }
                    });
                    phase.try_set(Phase::Loaded);
                }
                Err(e) if older => {
                    push_toast(
                        ToastLevel::Error,
                        format!("Couldn\u{2019}t load older versions: {e}"),
                    );
                }
                Err(_) => {
                    phase.try_set(Phase::Failed);
                }
            }
        });
    };
    Effect::new(move |_| {
        if open.get() {
            load(false);
        }
    });
    // The pressed control is gone with its row: keep the keyboard here, not
    // on the page's shortcuts.
    let hold_focus = move || {
        if let Some(el) = list_ref.try_get_untracked().flatten() {
            let _ = el.focus();
        }
    };

    let restore = Callback::new(move |id: Uuid| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        leptos::task::spawn_local(async move {
            let done = api::restore_version(node_id, id).await;
            busy.try_set(false);
            match done {
                Ok(_) => {
                    push_toast(ToastLevel::Success, "Body restored to selected version.");
                    // `try_`: the page reloads the node, and may be gone.
                    on_restore.try_run(());
                    if open.try_get_untracked().is_some() {
                        load(false);
                    }
                }
                Err(e) => push_toast(ToastLevel::Error, format!("Restore failed: {e}")),
            }
        });
    });
    let delete_one = Callback::new(move |id: Uuid| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        leptos::task::spawn_local(async move {
            let done = api::delete_version(node_id, id).await;
            busy.try_set(false);
            match done {
                Ok(()) => {
                    let empty = versions.try_update(|list| {
                        list.retain(|v| v.id.0 != id);
                        list.iter().all(|v| v.is_current)
                    });
                    if empty == Some(true) && more.try_get_untracked() == Some(true) {
                        load(false);
                    }
                    hold_focus();
                    push_toast(ToastLevel::Success, "Version deleted.");
                }
                Err(e) => {
                    push_toast(
                        ToastLevel::Error,
                        format!("Couldn\u{2019}t delete the version: {}", said(&e)),
                    );
                    // It may be gone already, or be the current text now.
                    if open.try_get_untracked().is_some() {
                        load(false);
                    }
                }
            }
        });
    });
    let delete_all = Callback::new(move |()| {
        // The newest on screen: one saved since is not deleted unread.
        let Some(through) = versions.with_untracked(|list| list.first().map(|v| v.id.0)) else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        leptos::task::spawn_local(async move {
            let done = api::delete_old_versions(node_id, through).await;
            busy.try_set(false);
            confirming_all.try_set(false);
            match done {
                Ok(gone) => push_toast(
                    ToastLevel::Success,
                    format!("Deleted {}.", count_words(gone.deleted)),
                ),
                Err(e) => push_toast(
                    ToastLevel::Error,
                    format!("Couldn\u{2019}t delete the versions: {}", said(&e)),
                ),
            }
            if open.try_get_untracked().is_some() {
                load(false);
                hold_focus();
            }
        });
    });

    let any_old = Memo::new(move |_| versions.with(|list| list.iter().any(|v| !v.is_current)));

    view! {
        <crate::components::node_section::SectionShell section=crate::components::node_section::NodeSection::Versions open=open>
            <div node_ref=list_ref tabindex="-1" class="focus:outline-none">
                {move || match phase.get() {
                    Phase::Loading => view! {
                        <p class="text-xs text-stone-400 dark:text-stone-500 animate-pulse py-2">"Loading versions\u{2026}"</p>
                    }.into_any(),
                    Phase::Failed => view! {
                        <LoadError what="the versions"
                            on_retry=Callback::new(move |()| {
                                phase.set(Phase::Loading);
                                load(false);
                            }) />
                    }.into_any(),
                    Phase::Loaded => view! {
                        {move || versions.with(Vec::is_empty).then(|| view! {
                            <p class="text-xs text-stone-400 dark:text-stone-500 py-2">
                                "No saved versions. One is saved each time the text changes."
                            </p>
                        })}
                        <ol class="relative border-l border-stone-200 dark:border-stone-700 ml-2 space-y-4 py-1">
                            // The mark is in the key: a version that stops
                            // being the current one gets its controls.
                            <For each=move || versions.get()
                                key=|v| (v.id, v.is_current)
                                children=move |v| view! {
                                    <VersionRow version=v is_owner=is_owner busy=busy
                                        on_restore=restore on_delete=delete_one />
                                } />
                        </ol>
                        <div class="flex flex-wrap items-center gap-x-4 gap-y-2 pt-3 text-xs">
                            {move || more.get().then(|| view! {
                                <button type="button"
                                    class="text-stone-500 dark:text-stone-400 underline underline-offset-2 hover:text-ember"
                                    on:click=move |_| load(true)>
                                    "Show older versions"
                                </button>
                            })}
                            {move || (is_owner && any_old.get()).then(|| view! {
                                {move || if confirming_all.get() {
                                    view! {
                                        <InlineConfirm
                                            question="Delete every old version of this node? The text \
                                                on the page stays. This can\u{2019}t be undone.".to_string()
                                            commit="Delete all"
                                            on_confirm=delete_all
                                            on_cancel=Callback::new(move |()| {
                                                confirming_all.set(false);
                                                hold_focus();
                                            }) />
                                    }.into_any()
                                } else {
                                    view! {
                                        <button type="button"
                                            class="text-stone-500 dark:text-stone-400 underline underline-offset-2 hover:text-red-600 dark:hover:text-red-400"
                                            on:click=move |_| confirming_all.set(true)>
                                            "Delete all old versions\u{2026}"
                                        </button>
                                    }.into_any()
                                }}
                            })}
                        </div>
                    }.into_any(),
                }}
            </div>
        </crate::components::node_section::SectionShell>
    }
}

/// One saved version: when, its text on request, and for the owner the way
/// back to it and the delete.
#[component]
fn VersionRow(
    version: NodeVersion,
    is_owner: bool,
    busy: RwSignal<bool>,
    on_restore: Callback<Uuid>,
    on_delete: Callback<Uuid>,
) -> impl IntoView {
    let id = version.id.0;
    let current = version.is_current;
    let ts = format_timestamp(&version.created_at);
    // #412 stage 3: saved with an API token.
    let via = common::api_token::via_words(version.via_token, version.via_token_name.as_deref());
    let shown = RwSignal::new(false);
    let confirming = RwSignal::new(false);
    let row_ref: NodeRef<leptos::html::Li> = NodeRef::new();
    let body = StoredValue::new(version.body);
    let text_id = format!("version-text-{id}");
    let controls = text_id.clone();
    let (show_label, hide_label) = (
        format!("Show the text saved {ts}"),
        format!("Hide the text saved {ts}"),
    );
    let text_label = StoredValue::new((show_label, hide_label));
    let label_now = move || {
        text_label.with_value(|(show, hide)| {
            if shown.get() {
                hide.clone()
            } else {
                show.clone()
            }
        })
    };
    let delete_label = format!("Delete the version saved {ts}");

    view! {
        <li node_ref=row_ref tabindex="-1" class="ml-4 focus:outline-none" data-testid="version-row"
            data-version-id=id.to_string()>
            // Timeline dot
            <span class=format!(
                "absolute -left-2.5 h-5 w-5 rounded-full border-2 border-white dark:border-stone-900 {}",
                if current { "bg-amber-500" } else { "bg-stone-400 dark:bg-stone-600" }
            )></span>
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="text-xs leading-relaxed min-w-[8rem]">
                    <span class=format!(
                        "font-medium {}",
                        if current { "text-amber-600 dark:text-amber-400" } else { "text-stone-700 dark:text-stone-300" }
                    )>
                        {if current { "Current version" } else { "Previous version" }}
                    </span>
                    <br />
                    <span class="text-stone-400 dark:text-stone-500 text-[11px]">{ts}</span>
                    {via.map(|words| view! {
                        <span class="text-stone-400 dark:text-stone-500 text-[11px]"
                            data-testid="version-via-token">
                            {format!(" \u{b7} {words}")}
                        </span>
                    })}
                </div>
                <div class="flex items-center gap-1">
                    // One stable button, so a press keeps the keyboard.
                    <button type="button" class=icon_button_class(IconButtonVariant::Neutral)
                        title=label_now aria-label=label_now
                        aria-expanded=move || shown.get().to_string()
                        aria-controls=controls
                        on:click=move |_| shown.update(|s| *s = !*s)>
                        <span class="material-symbols-outlined" aria-hidden="true">
                            {move || if shown.get() { "visibility_off" } else { "visibility" }}
                        </span>
                    </button>
                    {(!current && is_owner).then(|| view! {
                        <button type="button"
                            class="inline-flex items-center justify-center gap-1.5 text-xs px-2 py-1 rounded border border-stone-300 dark:border-stone-600 text-stone-600 dark:text-stone-400 hover:border-amber-500 hover:text-amber-600 dark:hover:text-amber-400 transition-colors aria-disabled:opacity-40"
                            aria-disabled=move || busy.get().to_string()
                            on:click=move |_| on_restore.run(id)
                        >
                            <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"history"</span>
                            "Restore"
                        </button>
                        <IconButton icon="delete" label=delete_label
                            variant=IconButtonVariant::Danger
                            on_click=Callback::new(move |()| confirming.set(true)) />
                    })}
                </div>
            </div>
            {move || confirming.get().then(|| view! {
                <div class="pt-1">
                    <InlineConfirm
                        question="Delete this version? Its text can\u{2019}t be brought back.".to_string()
                        commit="Delete"
                        on_confirm=Callback::new(move |()| {
                            confirming.set(false);
                            if let Some(el) = row_ref.get_untracked() {
                                let _ = el.focus();
                            }
                            on_delete.run(id);
                        })
                        on_cancel=Callback::new(move |()| {
                            confirming.set(false);
                            if let Some(el) = row_ref.get_untracked() {
                                let _ = el.focus();
                            }
                        }) />
                </div>
            })}
            // The text as it was saved: words, never rendered Markdown.
            <div id=text_id>
                {move || shown.get().then(|| {
                    let text = body.get_value();
                    if text.trim().is_empty() {
                        view! { <p class="pt-1 text-xs text-stone-400 dark:text-stone-500">"No text."</p> }.into_any()
                    } else {
                        view! {
                            <pre class="mt-2 max-h-80 overflow-auto whitespace-pre-wrap break-words rounded-lg border border-stone-200 dark:border-stone-700 bg-stone-50 dark:bg-stone-900/50 p-3 text-xs text-stone-700 dark:text-stone-300"
                                tabindex="0" data-testid="version-text">{text}</pre>
                        }.into_any()
                    }
                })}
            </div>
        </li>
    }
}
