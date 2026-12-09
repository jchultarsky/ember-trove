//! Fast-capture modal — the *primary* `n`-shortcut surface.
//!
//! One autofocused textarea, no other fields, no decisions.  Cmd/Ctrl+Enter
//! sends the text to `POST /api/inbox/quick`, which lands a capture on the
//! Captures wall (ONTOLOGY §9.1, #234): unclassified, so no date or priority —
//! those come when it's processed.  Esc closes.  "More fields…" hands off
//! to the structured `CreateNodeModal` when the thing is already a node.
//!
//! Why a separate component vs. extending `CreateNodeModal`:
//!   - The structured modal asks for type + template + body + title — that's
//!     the right surface for "I want to make a Project node," not for "I'm
//!     about to lose this thought."
//!   - Different submit target (a capture vs. typed Node), different
//!     post-success behaviour (toast + close vs. navigate to new node).
//!   - The `n` shortcut should always be the friction floor.  Extending
//!     CreateNodeModal would mean either gating on a flag (more code paths)
//!     or breaking existing callers.
//!
//! The composer is a blank sticky note (#240): the same paper as the
//! Captures wall (`StickyPaper`), so what you write here looks like what
//! lands there. A row of swatches under it picks the paper (#273), which
//! the composer shows as you choose.
//!
//! See `common::inbox::QuickCaptureRequest` for the wire contract.

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{ModalPlacement, ModalShell};
use crate::components::captures_view::CAPTURED_TOAST;
use crate::{
    api::quick_capture,
    components::resizable_editor::ResizableEditor,
    components::sticky_note::{CAPTURE_ICON, PaperPicker, StickyPaper},
    components::toast::{ToastLevel, push_toast},
};

/// Fast-capture modal.  Show/hide is driven by the `ShowCapture` context
/// signal that's also wired to the `n` keyboard shortcut in `layout.rs`.
///
/// Props:
///   * `show` — visibility signal (typically `ShowCapture(...).0.read_only()`)
///   * `prefill` — text to open with, taken (and cleared) when the modal
///     opens: what another app shared (`sw.js`). It is only ever put in the
///     box; nothing is saved until the person presses Capture.
///   * `on_close` — fired on Esc, backdrop click, successful save, or
///     when the user clicks "More fields…"
///   * `on_more_fields` — fired when the user clicks "More fields…".  The
///     parent is responsible for opening the structured `CreateNodeModal`.
///     The current draft text is passed so the structured modal can pre-fill
///     its body field (so users don't lose what they already typed).
#[component]
pub fn FastCaptureModal(
    #[prop(into)] show: Signal<bool>,
    prefill: RwSignal<Option<String>>,
    on_close: Callback<()>,
    on_more_fields: Callback<String>,
) -> impl IntoView {
    let text = RwSignal::new(String::new());
    // Opened with text from a share: say where the words came from.
    let shared = RwSignal::new(false);
    let color = RwSignal::new(common::capture::CaptureColor::default());
    let loading = RwSignal::new(false);
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let textarea_ref: NodeRef<html::Textarea> = NodeRef::new();
    // `@` lists the author's own People (#426, slice 3).
    let picker = crate::components::mention_picker::MentionPicker::new(text, textarea_ref);

    // Reset every time the modal opens.
    Effect::new(move |_| {
        if show.get() {
            let given = prefill.try_update_untracked(Option::take).flatten();
            shared.set(given.is_some());
            text.set(given.unwrap_or_default());
            color.set(common::capture::CaptureColor::default());
            error.set(None);
            loading.set(false);
        }
    });
    // Focus the textarea once it is mounted: tracking the NodeRef re-runs
    // this when the element attaches (no rAF; .claude/rules/leptos.md).
    Effect::new(move |_| {
        if show.get()
            && let Some(el) = textarea_ref.get()
        {
            let _ = el.focus();
        }
    });

    // The Captures wall reloads on the app-wide refresh.
    let task_refresh = expect_context::<crate::app::TaskRefresh>().0;
    let submit_pending = RwSignal::new(false);
    Effect::new(move |_| {
        if !submit_pending.get() {
            return;
        }
        submit_pending.set(false);
        // The text as typed: a capture keeps it whole, words like "friday"
        // or "p1" included, until it's processed (§9.1).
        let owned = text.get_untracked();
        let paper = color.get_untracked();
        if owned.trim().is_empty() {
            error.set(Some("Type something to capture.".to_string()));
            return;
        }
        loading.set(true);
        error.set(None);
        spawn_local(async move {
            match quick_capture(&owned, paper).await {
                Ok(resp) => {
                    loading.set(false);
                    task_refresh.try_update(|n| *n += 1);
                    let msg = if resp.truncated {
                        format!(
                            "{CAPTURED_TOAST} (text was clipped to {} characters)",
                            common::capture::MAX_LEN
                        )
                    } else {
                        CAPTURED_TOAST.to_string()
                    };
                    push_toast(ToastLevel::Success, msg);
                    on_close.run(());
                }
                Err(e) => {
                    loading.set(false);
                    error.set(Some(e.to_string()));
                }
            }
        });
    });

    let handle_keydown = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Enter" && (ev.ctrl_key() || ev.meta_key()) {
            ev.prevent_default();
            submit_pending.set(true);
        }
    };

    let on_more = move |_| {
        let draft = text.get_untracked();
        on_more_fields.run(draft);
    };

    view! {
        <ModalShell
            show=show
            on_close=on_close
            label="Quick capture"
            panel_class="w-full max-w-xl mt-8 sm:mt-16"
            placement=ModalPlacement::Top
            on_key=Callback::new(handle_keydown)
        >
            <div class="p-4 flex items-center justify-between border-b border-stone-200 \
                        dark:border-stone-700">
                <div class="flex items-center gap-2 text-stone-700 dark:text-stone-200">
                    <span class="material-symbols-outlined text-amber-600 dark:text-amber-500"
                        aria-hidden="true">{CAPTURE_ICON}</span>
                    <span class="font-medium">"Quick capture"</span>
                </div>
                <button
                    type="button"
                    class="text-stone-500 dark:text-stone-400 hover:text-stone-800 \
                           dark:hover:text-stone-100 text-sm"
                    on:click=move |_| on_close.run(())
                    aria-label="Close"
                >
                    "Esc"
                </button>
            </div>
            <div class="p-4 pt-6">
                <StickyPaper class="p-3 pt-4" color=color>
                // The bar under it makes it taller, like a note's editor.
                // Ctrl+Enter and Escape are the modal's (`on_key`, ModalShell).
                <ResizableEditor
                    value=text
                    placeholder="What\u{2019}s on your mind? (Cmd/Ctrl+Enter to capture)"
                    node_ref=textarea_ref
                    mentions=picker
                    no_vault=true
                    class="w-full bg-transparent text-stone-900 dark:text-stone-100 \
                           placeholder-stone-500 dark:placeholder-stone-400 outline-none \
                           resize-y text-base leading-relaxed min-h-[6rem]"
                />
                </StickyPaper>
                <div class="mt-3">
                    <PaperPicker selected=color
                        on_pick=Callback::new(move |()| {
                            if let Some(el) = textarea_ref.get_untracked() {
                                let _ = el.focus();
                            }
                        }) />
                </div>
                <Show when=move || shared.get()>
                    <p data-testid="shared-hint"
                        class="mt-2 text-sm text-stone-600 dark:text-stone-300">
                        "Shared from another app. It isn\u{2019}t saved until you press Capture."
                    </p>
                </Show>
                <Show when=move || error.get().is_some()>
                    <div role="alert" class="mt-2 text-sm text-red-600 dark:text-red-400">
                        {move || error.get().unwrap_or_default()}
                    </div>
                </Show>
            </div>
            <div class="p-3 flex items-center justify-between border-t border-stone-200 \
                        dark:border-stone-700">
                <button
                    type="button"
                    class="text-sm text-stone-500 dark:text-stone-400 hover:text-stone-800 \
                           dark:hover:text-stone-100"
                    on:click=on_more
                >
                    "More fields…"
                </button>
                <button
                    type="button"
                    class="inline-flex items-center justify-center gap-1.5 px-4 py-1.5 rounded-lg bg-ember text-white text-sm \
                           hover:bg-ember-strong disabled:opacity-50"
                    prop:disabled=move || loading.get()
                    on:click=move |_| submit_pending.set(true)
                >
                    <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"bolt"</span>
                    {move || if loading.get() { "Saving…" } else { "Capture" }}
                </button>
            </div>
        </ModalShell>
    }
}
