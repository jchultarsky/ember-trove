//! "Insert a vault reference" (#417, decision 4): a small form beside a
//! text box that puts `[name](vault:slug)` where the cursor is.
//!
//! It stores the secret's **name** only. A name that looks like a pasted
//! value (`common::vault::looks_like_a_value`) is warned about, and Insert
//! then needs a second press: a heuristic, not a boundary.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::icon_button::IconButton;
use common::vault::{PRESETS, Registry, looks_like_a_value, reference_token};

/// `text` with the UTF-16 range `from..to` (a text box's selection)
/// replaced by `insert`. Offsets past the end are the end.
pub fn splice_utf16(text: &str, from: usize, to: usize, insert: &str) -> String {
    let byte_at = |unit: usize| {
        let mut units = 0;
        for (at, c) in text.char_indices() {
            if units >= unit {
                return at;
            }
            units += c.len_utf16();
        }
        text.len()
    };
    let (from, to) = (byte_at(from), byte_at(to.max(from)));
    let mut out = String::with_capacity(text.len() + insert.len());
    out.push_str(text.get(..from).unwrap_or_default());
    out.push_str(insert);
    out.push_str(text.get(to..).unwrap_or_default());
    out
}

/// Put `insert` in the box where its selection is, as one edit by the
/// browser (Ctrl+Z takes it back, and the box's own `input` handler sets
/// the signal). Where the browser won't, the text is set outright.
fn insert_at_selection(el: &web_sys::HtmlTextAreaElement, value: RwSignal<String>, insert: &str) {
    let _ = el.focus();
    let text = el.value();
    let from = el.selection_start().ok().flatten().unwrap_or(0) as usize;
    let to = el.selection_end().ok().flatten().unwrap_or(0) as usize;
    let whole = splice_utf16(&text, from, to, insert);
    let by_browser = document()
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()
        .and_then(|doc| {
            doc.exec_command_with_show_ui_and_value("insertText", false, insert)
                .ok()
        })
        .unwrap_or(false);
    if by_browser && el.value() == whole {
        return;
    }
    value.set(whole.clone());
    el.set_value(&whole);
}

/// The lock button and its form, for the text box `textarea` whose text is
/// `value`.
#[component]
pub fn VaultInsert(
    value: RwSignal<String>,
    textarea: NodeRef<leptos::html::Textarea>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let slug = RwSignal::new(PRESETS.first().map_or("vault", |p| p.slug).to_string());
    let name = RwSignal::new(String::new());
    // The name looked like a value and the person was told so: the next
    // press inserts it.
    let warned = RwSignal::new(false);
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let name_ref = NodeRef::<leptos::html::Input>::new();

    let close = move || {
        open.set(false);
        name.set(String::new());
        warned.set(false);
        error.set(None);
    };
    // Focus the name when the form opens (NodeRef + Effect, leptos.md).
    Effect::new(move |_| {
        if open.get()
            && let Some(input) = name_ref.get()
        {
            let _ = input.focus();
        }
    });

    let insert = move || {
        let typed = name.get_untracked();
        let token = match reference_token(&slug.get_untracked(), &typed) {
            Ok(token) => token,
            Err(e) => {
                error.set(Some(e.to_string()));
                return;
            }
        };
        if looks_like_a_value(&typed) && !warned.get_untracked() {
            warned.set(true);
            return;
        }
        let Some(el) = textarea.get_untracked() else {
            return;
        };
        close();
        insert_at_selection(&el, value, &token);
    };

    view! {
        <div class="relative inline-block">
            <IconButton
                icon="lock"
                label="Insert a vault reference"
                on_click=Callback::new(move |()| {
                    if open.get_untracked() { close() } else { open.set(true) }
                })
            />
            <Show when=move || open.get()>
                <div
                    role="dialog"
                    aria-label="Insert a vault reference"
                    data-testid="vault-insert"
                    class="absolute right-0 top-full mt-1 z-30 w-80 p-3 space-y-2 rounded-xl shadow-lg
                        border border-stone-200 dark:border-stone-700 bg-white dark:bg-stone-900 text-sm"
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                        if ev.key() == "Escape" {
                            ev.prevent_default();
                            ev.stop_propagation();
                            close();
                            if let Some(el) = textarea.get_untracked() {
                                let _ = el.focus();
                            }
                        } else if ev.key() == "Enter" {
                            ev.prevent_default();
                            ev.stop_propagation();
                            insert();
                        }
                    }
                >
                    <p class="text-xs text-stone-500 dark:text-stone-400">
                        "Points to a secret in your password manager by its name. "
                        "Trove never stores, fetches or shows the value."
                    </p>
                    <label class="block">
                        <span class="block text-xs font-medium text-stone-600 dark:text-stone-300">"Vault"</span>
                        <select
                            class="mt-0.5 w-full rounded-lg border border-stone-300 dark:border-stone-600
                                bg-white dark:bg-stone-800 px-2 py-1"
                            on:change=move |ev| slug.set(event_target_value(&ev))
                            prop:value=move || slug.get()
                        >
                            // The reader's registry: the presets, then their
                            // own vaults (part B), as the page has them now.
                            {move || {
                                let own = crate::vault::own();
                                Registry::new(&own)
                                    .all()
                                    .map(|p| (p.slug.to_string(), p.name.to_string()))
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .map(|(value, name)| {
                                        let chosen = value.clone();
                                        view! {
                                            <option value=value selected=move || chosen == slug.get()>{name}</option>
                                        }
                                    })
                                    .collect_view()
                            }}
                        </select>
                    </label>
                    <a href="/vaults" class="block text-xs text-stone-500 dark:text-stone-400 hover:text-ember underline">
                        "Your vaults\u{2026}"
                    </a>
                    <label class="block">
                        <span class="block text-xs font-medium text-stone-600 dark:text-stone-300">"Secret's name"</span>
                        <input
                            node_ref=name_ref
                            type="text"
                            autocomplete="off"
                            spellcheck="false"
                            class="mt-0.5 w-full rounded-lg border border-stone-300 dark:border-stone-600
                                bg-white dark:bg-stone-800 px-2 py-1"
                            placeholder="As it is named in the vault"
                            aria-invalid=move || error.get().is_some().then_some("true")
                            prop:value=move || name.get()
                            on:input=move |ev| {
                                name.set(event_target_value(&ev));
                                warned.set(false);
                                error.set(None);
                            }
                        />
                    </label>
                    {move || error.get().map(|e| view! {
                        <p role="alert" class="text-xs text-red-600 dark:text-red-400">{e}</p>
                    })}
                    {move || warned.get().then(|| view! {
                        <p role="alert" data-testid="vault-value-warning"
                            class="text-xs text-amber-800 dark:text-amber-300">
                            "This looks like a secret value. A reference stores the name only; never paste the value."
                        </p>
                    })}
                    <div class="flex justify-end gap-2 pt-1">
                        <button
                            type="button"
                            class="px-2 py-1 rounded-lg text-xs font-medium text-stone-500 dark:text-stone-400
                                hover:text-stone-700 dark:hover:text-stone-200"
                            on:click=move |_| close()
                        >
                            "Cancel"
                        </button>
                        <button
                            type="button"
                            class="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium
                                bg-ember hover:bg-ember-strong text-white"
                            on:click=move |_| insert()
                        >
                            <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"lock"</span>
                            {move || if warned.get() { "Insert anyway" } else { "Insert" }}
                        </button>
                    </div>
                </div>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::splice_utf16;

    #[test]
    fn a_selection_in_utf16_lands_on_the_right_characters() {
        assert_eq!(splice_utf16("ab", 1, 1, "X"), "aXb");
        // "😀" is two UTF-16 units.
        assert_eq!(splice_utf16("😀é!", 3, 3, "X"), "😀éX!");
        assert_eq!(splice_utf16("hello", 1, 4, "_"), "h_o");
        assert_eq!(splice_utf16("ab", 9, 9, "X"), "abX");
    }
}
