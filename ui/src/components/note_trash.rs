//! Deleted notes (`/notes/trash`, 2026-12-23): the reader's own notes in the
//! trash, and the way back for each.
//!
//! What is listed is the server's answer (`GET /notes/trash`): the notes
//! this person wrote and could still restore. The page decides nothing
//! about that. A note in the trash names nobody (S9), so a mention shows
//! as the words it was written with.

use common::id::NoteId;
use common::note::{NoteTrash, TRASH_KEPT_DAYS, TRASH_SHOWN, TrashedNote, trash_words};
use common::when::Timestamp;
use leptos::prelude::*;
use std::collections::HashSet;

use crate::components::empty_state::EmptyState;
use crate::components::format_helpers::format_timestamp;
use crate::components::load_error::LoadError;
use crate::components::page_header::PageHeader;
use crate::components::skeleton::SkeletonList;
use crate::components::toast::{ToastLevel, push_toast};
use crate::markdown::render_note;

/// The page's icon, and the Notes page's link to it.
pub const NOTE_TRASH_ICON: &str = "restore";

#[component]
pub fn NoteTrashView() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    // `None` until the first answer. A row restored leaves at once; the
    // read that follows a refusal brings the list as it is.
    let trash = RwSignal::new(None::<Result<NoteTrash, ()>>);
    let read = StoredValue::new(0u32);
    Effect::new(move |_| {
        refresh.track();
        read.update_value(|n| *n += 1);
        let this = read.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::fetch_note_trash().await.map_err(|_| ());
            // Only the latest answer, and only while the page is here.
            if read.try_get_value() == Some(this) {
                trash.try_set(Some(answer));
            }
        });
    });

    let restoring = RwSignal::new(HashSet::<NoteId>::new());
    let list_ref: NodeRef<leptos::html::Div> = NodeRef::new();
    let restore = Callback::new(move |id: NoteId| {
        if restoring.with_untracked(|r| r.contains(&id)) {
            return;
        }
        restoring.update(|r| {
            r.insert(id);
        });
        wasm_bindgen_futures::spawn_local(async move {
            let done = crate::api::restore_note(id).await;
            restoring.try_update(|r| r.remove(&id));
            match done {
                Ok(_) => {
                    let older = trash.try_update(|t| {
                        let Some(Ok(t)) = t else { return false };
                        t.notes.retain(|n| n.note.id != id);
                        t.notes.is_empty() && t.more
                    });
                    if older == Some(true) {
                        refresh.try_update(|n| *n += 1);
                    }
                    // The pressed button went with its row: the keyboard
                    // stays in the list, not on the page's shortcuts.
                    if let Some(list) = list_ref.try_get_untracked().flatten() {
                        let _ = list.focus();
                    }
                    push_toast(ToastLevel::Success, "Note restored.");
                }
                Err(e) => {
                    push_toast(
                        ToastLevel::Error,
                        format!("Couldn\u{2019}t restore the note: {e}"),
                    );
                    refresh.try_update(|n| *n += 1);
                }
            }
        });
    });

    view! {
        <div class="flex flex-col h-full" data-testid="note-trash">
            <PageHeader
                icon=NOTE_TRASH_ICON
                title="Deleted notes"
                subtitle=view! {
                    {format!("Kept for {TRASH_KEPT_DAYS} days, then removed for good. ")}
                    <a href="/notes" class="underline underline-offset-2 hover:text-ember">
                        "Back to Notes"
                    </a>
                }.into_any()
            />
            <div
                node_ref=list_ref
                tabindex="-1"
                class="flex-1 overflow-auto p-4 md:p-6 flex flex-col focus:outline-none"
            >
                {move || match trash.get() {
                    None => view! { <SkeletonList rows=4 /> }.into_any(),
                    Some(Err(())) => view! {
                        <LoadError
                            what="your deleted notes"
                            on_retry=Callback::new(move |()| refresh.update(|n| *n += 1))
                        />
                    }.into_any(),
                    Some(Ok(t)) if t.notes.is_empty() => view! {
                        <div class="flex-1 flex flex-col justify-center">
                            <EmptyState icon=NOTE_TRASH_ICON message="No deleted notes." />
                        </div>
                    }.into_any(),
                    Some(Ok(t)) => {
                        let more = t.more;
                        let now = Timestamp::now();
                        view! {
                            <div class="space-y-4 w-full">
                                {t.notes.into_iter().map(|n| view! {
                                    <TrashCard trashed=n now=now restoring=restoring restore=restore />
                                }).collect_view()}
                            </div>
                            {more.then(|| view! {
                                <p class="pt-4 text-xs text-stone-500 dark:text-stone-400">
                                    {format!("Only the last {TRASH_SHOWN} are listed.")}
                                </p>
                            })}
                        }.into_any()
                    }
                }}
            </div>
        </div>
    }
}

#[component]
fn TrashCard(
    trashed: TrashedNote,
    now: Timestamp,
    restoring: RwSignal<HashSet<NoteId>>,
    restore: Callback<NoteId>,
) -> impl IntoView {
    let id = trashed.note.id;
    let node = format!("/nodes/{}", trashed.note.node_id);
    let body = render_note(&trashed.note.body, &[]);
    let dates = format!(
        "{} \u{b7} deleted {} \u{b7} {}",
        format_timestamp(&trashed.note.at()),
        format_timestamp(&trashed.deleted_at),
        trash_words(trashed.deleted_at, now),
    );
    let busy = move || restoring.with(|r| r.contains(&id));
    view! {
        <div
            class="rounded-lg border px-4 py-3 bg-stone-50 dark:bg-stone-900/50
                border-stone-200 dark:border-stone-700"
            data-testid="trashed-note"
            data-note-id=id.to_string()
        >
            <div class="flex flex-wrap items-start justify-between gap-2 mb-2">
                <a
                    href=node
                    class="min-w-0 break-words text-xs font-semibold text-stone-500 dark:text-stone-400
                        hover:text-amber-600 dark:hover:text-amber-400"
                >
                    {trashed.node_title}
                </a>
                <button
                    type="button"
                    class="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-lg
                        border border-stone-300 dark:border-stone-700 text-stone-700 dark:text-stone-300
                        hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors
                        aria-disabled:opacity-50"
                    aria-disabled=move || if busy() { "true" } else { "false" }
                    on:click=move |_| restore.run(id)
                >
                    <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">
                        "restore"
                    </span>
                    {move || if busy() { "Restoring\u{2026}" } else { "Restore" }}
                </button>
            </div>
            <div
                class="prose prose-sm max-w-none dark:prose-invert break-words
                    prose-p:my-0.5 prose-ul:my-0.5 prose-ol:my-0.5
                    prose-li:my-0 prose-headings:mt-1 prose-headings:mb-0.5"
                inner_html=body
            />
            <p class="mt-2 text-xs text-stone-400 dark:text-stone-500">{dates}</p>
        </div>
    }
}
