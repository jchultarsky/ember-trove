//! `/vaults`: the person's own vaults (#417, part B), beside the presets.
//!
//! A vault is a name and, optionally, the web address a click on a chip
//! opens (`https`, with `{name}` for the secret's name). Its slug is made
//! from the name once and never changes: references in texts hold it. The
//! page writes at once, and every change replaces the page's copy of the
//! reader's registry (`crate::vault::set_own`), so chips follow.
//!
//! SECURITY: nothing here is ever a secret's value. The rules are
//! `common::vault::checked_vault`, checked before anything is sent and again
//! by the API; a refusal is the API's own sentence.

use common::vault::{PRESETS, UserVault, VaultInput, checked_vault};
use leptos::prelude::*;
use uuid::Uuid;

use crate::components::{
    data_health_view::InlineConfirm,
    empty_state::EmptyState,
    icon_button::{IconButton, IconButtonVariant},
    load_error::LoadError,
    page_header::PageHeader,
    toast::{ToastLevel, push_toast},
};

/// The icon of the page and its sidebar entry.
pub const VAULTS_ICON: &str = "lock";

#[component]
pub fn VaultsView() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let vaults = LocalResource::new(move || {
        let _ = refresh.get();
        async move {
            let answer = crate::api::list_vaults().await;
            if let Ok(list) = &answer {
                crate::vault::set_own(list.clone());
            }
            answer
        }
    });
    let reread = Callback::new(move |()| refresh.update(|n| *n += 1));
    let adding = RwSignal::new(false);

    view! {
        <div class="max-w-3xl mx-auto p-4 sm:p-6 space-y-6" data-testid="vaults-page">
            <PageHeader
                icon=VAULTS_ICON
                title="Vaults"
                subtitle=view! {
                    <p class="text-sm text-stone-500 dark:text-stone-400">
                        "Where your secrets live. A vault reference in a text names a secret and its vault; "
                        "a click copies the name and opens the vault. Trove never stores, fetches or shows a value."
                    </p>
                }.into_any()
            >
                <IconButton
                    icon="add"
                    label="Add a vault"
                    variant=IconButtonVariant::Accent
                    on_click=Callback::new(move |()| adding.set(true))
                />
            </PageHeader>

            <Show when=move || adding.get()>
                <VaultForm
                    initial=None
                    on_done=Callback::new(move |()| {
                        adding.set(false);
                        reread.run(());
                    })
                    on_cancel=Callback::new(move |()| adding.set(false))
                />
            </Show>

            <section aria-labelledby="own-vaults-heading" class="space-y-2">
                <h2 id="own-vaults-heading" class="text-sm font-semibold text-stone-700 dark:text-stone-200">
                    "Your vaults"
                </h2>
                <Transition fallback=|| view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }>
                    {move || vaults.get().map(|answer| match answer {
                        Err(_) => view! {
                            <LoadError what="your vaults" on_retry=reread />
                        }.into_any(),
                        Ok(list) if list.is_empty() => view! {
                            <EmptyState
                                icon=VAULTS_ICON
                                message="No vaults of your own yet"
                                hint="Add one to reference secrets in a vault that isn't built in."
                            />
                        }.into_any(),
                        Ok(list) => view! {
                            <ul class="divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border
                                border-stone-200 dark:border-stone-700" data-testid="own-vaults">
                                <For
                                    each=move || list.clone()
                                    key=|v| (v.id, v.updated_at)
                                    children=move |v| view! { <VaultRow vault=v on_changed=reread /> }
                                />
                            </ul>
                        }.into_any(),
                    })}
                </Transition>
            </section>

            <section aria-labelledby="preset-vaults-heading" class="space-y-2" data-testid="preset-vaults">
                <h2 id="preset-vaults-heading" class="text-sm font-semibold text-stone-700 dark:text-stone-200">
                    "Built in"
                </h2>
                <ul class="divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border
                    border-stone-200 dark:border-stone-700 text-sm">
                    {PRESETS.iter().map(|p| view! {
                        <li class="px-3 py-2 flex flex-wrap items-baseline gap-x-3">
                            <span class="font-medium text-stone-800 dark:text-stone-100">{p.name}</span>
                            <code class="text-xs text-stone-500">{format!("vault:{}", p.slug)}</code>
                            <span class="text-xs text-stone-500 dark:text-stone-400 break-all">
                                {p.url.unwrap_or("Copies the name only")}
                            </span>
                        </li>
                    }).collect_view()}
                </ul>
            </section>
        </div>
    }
}

/// One of the person's vaults: shown, edited in place, or deleted.
#[component]
fn VaultRow(vault: UserVault, on_changed: Callback<()>) -> impl IntoView {
    let editing = RwSignal::new(false);
    let confirming = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let id = vault.id;
    let name = vault.name.clone();
    let shown = vault.clone();

    let delete = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::delete_vault(id).await {
                Ok(()) => on_changed.run(()),
                Err(e) => {
                    push_toast(ToastLevel::Error, format!("Couldn't delete the vault: {e}"));
                    busy.try_set(false);
                }
            }
        });
    };

    view! {
        <li class="px-3 py-2 text-sm" data-testid="vault-row" data-vault-slug=vault.slug.clone()>
            {move || if editing.get() {
                view! {
                    <VaultForm
                        initial=Some(shown.clone())
                        on_done=on_changed
                        on_cancel=Callback::new(move |()| editing.set(false))
                    />
                }.into_any()
            } else {
                let v = shown.clone();
                let name = name.clone();
                view! {
                    <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <span class="font-medium text-stone-800 dark:text-stone-100" data-testid="vault-name">
                            {v.name.clone()}
                        </span>
                        <code class="text-xs text-stone-500" data-testid="vault-slug">
                            {format!("vault:{}", v.slug)}
                        </code>
                        <span class="text-xs text-stone-500 dark:text-stone-400 break-all min-w-0 flex-1"
                            data-testid="vault-url">
                            {v.url.clone().unwrap_or_else(|| "Copies the name only".to_string())}
                        </span>
                        <span class="flex items-center gap-1 ml-auto">
                            <IconButton
                                icon="edit"
                                label=format!("Edit {name}")
                                on_click=Callback::new(move |()| editing.set(true))
                            />
                            <IconButton
                                icon="delete"
                                label=format!("Delete {name}")
                                variant=IconButtonVariant::Danger
                                on_click=Callback::new(move |()| confirming.set(true))
                            />
                        </span>
                    </div>
                    <Show when=move || confirming.get()>
                        <div class="mt-2">
                            <InlineConfirm
                                question=format!(
                                    "Delete {}? Its references stay in your texts, and Data health lists them as naming a vault Trove doesn't know.",
                                    v.name
                                )
                                commit="Delete"
                                on_confirm=Callback::new(move |()| delete())
                                on_cancel=Callback::new(move |()| confirming.set(false))
                            />
                        </div>
                    </Show>
                }.into_any()
            }}
        </li>
    }
}

/// The form for a new vault (`initial` is `None`) or a change to one.
#[component]
fn VaultForm(
    initial: Option<UserVault>,
    on_done: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let name = RwSignal::new(initial.as_ref().map(|v| v.name.clone()).unwrap_or_default());
    let url = RwSignal::new(
        initial
            .as_ref()
            .and_then(|v| v.url.clone())
            .unwrap_or_default(),
    );
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let busy = RwSignal::new(false);
    let editing: Option<(Uuid, common::when::Timestamp)> =
        initial.as_ref().map(|v| (v.id, v.updated_at));
    let name_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = name_ref.get() {
            let _ = input.focus();
        }
    });
    let suffix = initial
        .as_ref()
        .map_or("new".to_string(), |v| v.id.to_string());
    let name_id = format!("vault-name-{suffix}");
    let url_id = format!("vault-url-{suffix}");

    let save = move || {
        if busy.get_untracked() {
            return;
        }
        let input = VaultInput {
            name: name.get_untracked(),
            url: Some(url.get_untracked()),
            expected_updated_at: editing.map(|(_, at)| at),
        };
        // The API's own rule first, against the registry as the page has
        // it: a refusal without the round trip.
        let own = crate::vault::own_untracked();
        if let Err(e) = checked_vault(&input, &own, editing.map(|(id, _)| id)) {
            error.set(Some(e.to_string()));
            return;
        }
        busy.set(true);
        error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let saved = match editing {
                Some((id, _)) => crate::api::update_vault(id, &input).await,
                None => crate::api::create_vault(&input).await,
            };
            match saved {
                Ok(_) => on_done.run(()),
                Err(e) => {
                    let words = match &e {
                        crate::error::UiError::Api { status: 412, .. } => {
                            "This vault changed since the page read it. Reload the page and try again."
                                .to_string()
                        }
                        _ => e
                            .explained()
                            .unwrap_or_else(|| "Couldn't save the vault. Try again.".to_string()),
                    };
                    error.try_set(Some(words));
                    busy.try_set(false);
                }
            }
        });
    };

    view! {
        <form
            class="space-y-2 p-3 rounded-lg border border-stone-200 dark:border-stone-700 bg-stone-50 dark:bg-stone-900"
            data-testid="vault-form"
            on:submit=move |ev| {
                ev.prevent_default();
                save();
            }
            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                if ev.key() == "Escape" {
                    ev.prevent_default();
                    ev.stop_propagation();
                    on_cancel.run(());
                }
            }
        >
            <div>
                <label for=name_id.clone() class="block text-xs font-medium text-stone-600 dark:text-stone-300">
                    "Name"
                </label>
                <input
                    id=name_id
                    node_ref=name_ref
                    type="text"
                    autocomplete="off"
                    maxlength="60"
                    class="mt-0.5 w-full rounded-lg border border-stone-300 dark:border-stone-600
                        bg-white dark:bg-stone-800 px-2 py-1 text-sm"
                    prop:value=move || name.get()
                    on:input=move |ev| {
                        name.set(event_target_value(&ev));
                        error.set(None);
                    }
                />
            </div>
            <div>
                <label for=url_id.clone() class="block text-xs font-medium text-stone-600 dark:text-stone-300">
                    "Web address (optional)"
                </label>
                <input
                    id=url_id
                    type="url"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="https://vault.example.com/search?q={name}"
                    class="mt-0.5 w-full rounded-lg border border-stone-300 dark:border-stone-600
                        bg-white dark:bg-stone-800 px-2 py-1 text-sm"
                    prop:value=move || url.get()
                    on:input=move |ev| {
                        url.set(event_target_value(&ev));
                        error.set(None);
                    }
                />
                <p class="mt-0.5 text-xs text-stone-500 dark:text-stone-400">
                    "Opened by a click on a reference. {name} is replaced by the secret's name. Leave it empty to only copy the name."
                </p>
            </div>
            {move || error.get().map(|e| view! {
                <p role="alert" class="text-xs text-red-600 dark:text-red-400">{e}</p>
            })}
            <div class="flex justify-end gap-2">
                <button
                    type="button"
                    class="px-2 py-1 rounded-lg text-xs font-medium text-stone-500 dark:text-stone-400
                        hover:text-stone-700 dark:hover:text-stone-200"
                    on:click=move |_| on_cancel.run(())
                >
                    "Cancel"
                </button>
                <button
                    type="submit"
                    aria-disabled=move || busy.get().to_string()
                    class="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium
                        bg-ember hover:bg-ember-strong text-white"
                >
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">
                        {if editing.is_some() { "check" } else { "add" }}
                    </span>
                    {if editing.is_some() { "Save" } else { "Add vault" }}
                </button>
            </div>
        </form>
    }
}
