//! A company's account numbers (S10c, #376; ONTOLOGY §8.1, §14): the
//! Account numbers section of a company's page.
//!
//! SECURITY: a number is sensitive, and encrypted at rest by the API.
//! - **It is on this page only while it is shown.** The list holds labels;
//!   a number is asked for by name when its owner presses Show, kept in
//!   a signal of that row, and dropped when it is hidden, when the row
//!   changes or when the page is left.
//! - **Never written to this device**: not to a draft, not to
//!   localStorage, and never to a URL. That is why this is its own
//!   section that applies at once (the links' precedent) and not fields
//!   of the company editor, whose form is kept as a draft.
//! - A number renders as text. Its inputs are `autocomplete="off"`.
//! - What may be done follows the API's answer (`available`, `readable`):
//!   nothing about keys is decided here.

use common::company_account::{
    AccountInput, AccountUpdate, CompanyAccount, CompanyAccounts, MAX_ACCOUNTS_PER_COMPANY,
    MAX_LABEL, MAX_NUMBER, normalize_label, normalize_number,
};
use common::id::{CompanyAccountId, CompanyId};
use leptos::prelude::*;

use crate::components::data_health_view::InlineConfirm;
use crate::components::format_helpers::copy_to_clipboard;
use crate::components::icon_button::{IconButton, IconButtonVariant};
use crate::components::load_error::LoadError;
use crate::components::people_view::{INPUT_CLASS, LABEL_CLASS};
use crate::components::toast::{ToastLevel, push_toast};

const HEADING_CLASS: &str = "text-sm font-semibold text-stone-700 dark:text-stone-300";
/// A form's commit button: icon and word.
const COMMIT_CLASS: &str = "inline-flex items-center gap-1 px-3 py-1.5 text-sm rounded-lg \
     bg-amber-600 text-white hover:bg-amber-700 cursor-pointer aria-disabled:opacity-60";
const QUIET_CLASS: &str = "px-3 py-1.5 text-sm rounded-lg text-stone-600 dark:text-stone-400 \
     hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer";
/// What stands where a number is until it is shown.
const HIDDEN: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// The Account numbers section of a company's page.
#[component]
pub fn CompanyAccountsSection(
    id: CompanyId,
    /// After a row is added or removed: the page counts them for its
    /// delete confirmation.
    #[prop(into)]
    on_changed: Callback<()>,
) -> impl IntoView {
    // `None`: not read yet. `Err`: the read failed.
    let accounts = RwSignal::new(None::<Result<CompanyAccounts, ()>>);
    let version = RwSignal::new(0u32);
    Effect::new(move |_| {
        version.track();
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_company_accounts(id).await.map_err(|_| ());
            // The page may be gone by now.
            accounts.try_set(Some(read));
        });
    });
    let adding = RwSignal::new(false);
    // One write at a time in this section.
    let busy = RwSignal::new(false);
    // Made here, not where the form is rendered: a callback made inside
    // the closure that shows the form is disposed with it (ERRORS.md,
    // 2026-11-29).
    let reread = Callback::new(move |()| {
        version.try_update(|v| *v += 1);
    });
    let added = Callback::new(move |()| {
        adding.try_set(false);
        reread.run(());
        on_changed.try_run(());
    });
    let removed = Callback::new(move |()| {
        reread.run(());
        on_changed.try_run(());
    });
    let cancel_adding = Callback::new(move |()| {
        adding.try_set(false);
    });
    let available = Signal::derive(move || {
        accounts
            .get()
            .and_then(Result::ok)
            .is_some_and(|a| a.available)
    });
    let full = Signal::derive(move || {
        accounts
            .get()
            .and_then(Result::ok)
            .is_some_and(|a| a.accounts.len() >= MAX_ACCOUNTS_PER_COMPANY)
    });
    let can_add = Signal::derive(move || available.get() && !full.get());

    view! {
        <section aria-labelledby="company-accounts-heading" data-testid="company-accounts">
            <div class="flex items-center justify-between gap-2 mb-2">
                <h2 id="company-accounts-heading" class=HEADING_CLASS>"Account numbers"</h2>
                {move || can_add.get().then(|| view! {
                    <IconButton icon="add" label="Add an account number"
                        on_click=Callback::new(move |()| adding.set(true)) />
                })}
            </div>
            {move || (adding.get() && can_add.get()).then(|| view! {
                <AddAccount company=id busy=busy on_done=added on_cancel=cancel_adding />
            })}
            {move || match accounts.get() {
                None => view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }.into_any(),
                // Not "no account numbers" (#281, 1.7).
                Some(Err(())) => view! {
                    <LoadError what="this company\u{2019}s account numbers"
                        on_retry=Callback::new(move |()| version.update(|n| *n += 1)) />
                }.into_any(),
                Some(Ok(read)) => {
                    let off = !read.available;
                    let none = read.accounts.is_empty();
                    view! {
                        {off.then(|| view! {
                            <p class="text-sm text-stone-600 dark:text-stone-400 mb-2"
                                data-testid="accounts-unavailable">
                                "Account numbers are switched off on this installation: \
                                 it has no data key to encrypt them with."
                            </p>
                        })}
                        {(none && !off).then(|| view! {
                            <p class="text-sm text-stone-400" data-testid="no-company-accounts">
                                "No account numbers yet. A number is stored encrypted and \
                                 shown only when you ask for it."
                            </p>
                        })}
                        {(!none).then(|| view! {
                            <ul class="divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border border-stone-200 dark:border-stone-800">
                                {read.accounts.into_iter().map(|account| view! {
                                    <AccountRow company=id account=account available=!off
                                        busy=busy on_saved=reread on_removed=removed />
                                }).collect_view()}
                            </ul>
                        })}
                    }.into_any()
                }
            }}
        </section>
    }
}

/// One account number: its label, the number when it is shown, and the
/// controls to show, copy, change and remove it.
#[component]
fn AccountRow(
    company: CompanyId,
    account: CompanyAccount,
    /// Whether the installation has a data key.
    available: bool,
    busy: RwSignal<bool>,
    on_saved: Callback<()>,
    on_removed: Callback<()>,
) -> impl IntoView {
    let id: CompanyAccountId = account.id;
    let stored_label = account.label.clone();
    // Shown only where this installation's key made it.
    let readable = available && account.readable;
    // The number, while it is shown. Nowhere else on this device.
    let shown = RwSignal::new(None::<String>);
    let editing = RwSignal::new(false);
    let confirming = RwSignal::new(false);
    let label = RwSignal::new(stored_label.clone());
    // Blank keeps the stored number.
    let number = RwSignal::new(String::new());
    let refused = RwSignal::new(None::<String>);

    let reveal = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::reveal_company_account(company, id).await;
            busy.try_set(false);
            match answer {
                Ok(n) => {
                    shown.try_set(Some(n));
                }
                Err(e) => push_toast(ToastLevel::Error, format!("Couldn\u{2019}t show it: {e}")),
            }
        });
    };
    let save = move || {
        if busy.get_untracked() {
            return;
        }
        // The API's own rules, without the round trip.
        let sent_label = match normalize_label(&label.get_untracked()) {
            Ok(l) => l,
            Err(e) => {
                refused.set(Some(sentence(&e.to_string())));
                return;
            }
        };
        let typed = number.get_untracked();
        let sent_number = if typed.trim().is_empty() {
            None
        } else {
            match normalize_number(&typed) {
                Ok(n) => Some(n),
                Err(e) => {
                    refused.set(Some(sentence(&e.to_string())));
                    return;
                }
            }
        };
        busy.set(true);
        refused.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let update = AccountUpdate {
                label: sent_label,
                number: sent_number,
            };
            let answer = crate::api::update_company_account(company, id, &update).await;
            busy.try_set(false);
            match answer {
                Ok(_) => {
                    // What was typed is not kept after it is saved.
                    number.try_set(String::new());
                    shown.try_set(None);
                    on_saved.try_run(());
                }
                Err(e) => {
                    refused.try_set(Some(format!("Not saved: {e}")));
                }
            }
        });
    };
    let remove = Callback::new(move |()| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::remove_company_account(company, id).await;
            busy.try_set(false);
            match answer {
                Ok(()) => {
                    on_removed.try_run(());
                }
                Err(e) => {
                    confirming.try_set(false);
                    push_toast(ToastLevel::Error, format!("Couldn\u{2019}t remove: {e}"));
                }
            }
        });
    });
    let stop_editing = move || {
        label.set(stored_label.clone());
        number.set(String::new());
        refused.set(None);
        editing.set(false);
    };
    let stop_editing = StoredValue::new(stop_editing);

    let name = account.label.clone();
    let (show_label, hide_label, copy_label, edit_label, remove_label) = (
        format!("Show {name}"),
        format!("Hide {name}"),
        format!("Copy {name}"),
        format!("Edit {name}"),
        format!("Remove {name}"),
    );
    let question =
        format!("Remove \u{201c}{name}\u{201d}? Its number can\u{2019}t be brought back.");
    let (label_id, number_id) = (
        format!("account-label-{id}"),
        format!("account-number-{id}"),
    );

    view! {
        <li class="px-4 py-2 space-y-2" data-testid="company-account-row">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="min-w-[10rem] flex-1">
                    <span class="block text-sm font-medium text-stone-800 dark:text-stone-200 break-words"
                        data-testid="account-label">{name.clone()}</span>
                    {if readable {
                        view! {
                            <span class="block text-sm font-mono text-stone-600 dark:text-stone-300 break-all"
                                data-testid="account-number">
                                {move || match shown.get() {
                                    Some(n) => n,
                                    None => HIDDEN.to_string(),
                                }}
                            </span>
                            // The dots are not the number: say so to a
                            // screen reader.
                            {move || shown.get().is_none().then(|| view! {
                                <span class="sr-only">"Hidden"</span>
                            })}
                        }.into_any()
                    } else if available {
                        view! {
                            <span class="block text-xs text-stone-500" data-testid="account-unreadable">
                                "Stored under another data key: it can\u{2019}t be shown here."
                            </span>
                        }.into_any()
                    } else {
                        ().into_any()
                    }}
                </div>
                {move || (!editing.get() && !confirming.get()).then(|| {
                    let (show_label, hide_label, copy_label, edit_label, remove_label) = (
                        show_label.clone(), hide_label.clone(), copy_label.clone(),
                        edit_label.clone(), remove_label.clone(),
                    );
                    view! {
                        <div class="flex items-center gap-1">
                            {readable.then(|| view! {
                                {move || if shown.get().is_some() {
                                    let (hide_label, copy_label) = (hide_label.clone(), copy_label.clone());
                                    view! {
                                        <IconButton icon="content_copy" label=copy_label
                                            on_click=Callback::new(move |()| {
                                                if let Some(n) = shown.get_untracked() {
                                                    copy_to_clipboard(&n);
                                                    push_toast(ToastLevel::Success, "Copied.");
                                                }
                                            }) />
                                        <IconButton icon="visibility_off" label=hide_label
                                            on_click=Callback::new(move |()| shown.set(None)) />
                                    }.into_any()
                                } else {
                                    view! {
                                        <IconButton icon="visibility" label=show_label.clone()
                                            on_click=Callback::new(move |()| reveal()) />
                                    }.into_any()
                                }}
                            })}
                            <IconButton icon="edit" label=edit_label
                                on_click=Callback::new(move |()| {
                                    shown.set(None);
                                    editing.set(true);
                                }) />
                            <IconButton icon="delete" label=remove_label
                                variant=IconButtonVariant::Danger
                                on_click=Callback::new(move |()| confirming.set(true)) />
                        </div>
                    }
                })}
            </div>
            {move || confirming.get().then(|| view! {
                <InlineConfirm question=question.clone() commit="Remove"
                    on_confirm=remove
                    on_cancel=Callback::new(move |()| confirming.set(false)) />
            })}
            {move || editing.get().then(|| {
                let (label_id, number_id) = (label_id.clone(), number_id.clone());
                view! {
                    <div class="space-y-3" data-testid="edit-account-form"
                        on:keydown=move |ev| {
                            if ev.key() == "Escape" {
                                // The row's own: it must not reach the page.
                                ev.stop_propagation();
                                stop_editing.with_value(|f| f());
                            } else if ev.key() == "Enter" {
                                ev.prevent_default();
                                save();
                            }
                        }>
                        <div class="grid gap-3 sm:grid-cols-2">
                            <div>
                                <label class=LABEL_CLASS for=label_id.clone()>"Label"</label>
                                <input id=label_id type="text" class=INPUT_CLASS
                                    maxlength=MAX_LABEL.to_string() autocomplete="off"
                                    prop:value=move || label.get()
                                    on:input=move |ev| label.set(event_target_value(&ev)) />
                            </div>
                            {available.then(|| view! {
                                <div>
                                    <label class=LABEL_CLASS for=number_id.clone()>"New number"</label>
                                    <input id=number_id.clone() type="text" class=INPUT_CLASS
                                        maxlength=MAX_NUMBER.to_string() autocomplete="off"
                                        spellcheck="false"
                                        placeholder="Leave blank to keep it\u{2026}"
                                        prop:value=move || number.get()
                                        on:input=move |ev| number.set(event_target_value(&ev)) />
                                </div>
                            })}
                        </div>
                        {move || refused.get().map(|said| view! {
                            <p class="text-sm text-red-600 dark:text-red-400" role="alert">{said}</p>
                        })}
                        <div class="flex justify-end gap-2">
                            <button type="button" class=QUIET_CLASS
                                on:click=move |_| stop_editing.with_value(|f| f())>"Cancel"</button>
                            <button type="button" class=COMMIT_CLASS
                                aria-disabled=move || busy.get().to_string()
                                on:click=move |_| save()>
                                <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">"check"</span>
                                "Save"
                            </button>
                        </div>
                    </div>
                }
            })}
        </li>
    }
}

/// The form that adds an account number.
#[component]
fn AddAccount(
    company: CompanyId,
    busy: RwSignal<bool>,
    on_done: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let label = RwSignal::new(String::new());
    let number = RwSignal::new(String::new());
    let refused = RwSignal::new(None::<String>);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let checked = normalize_label(&label.get_untracked())
            .and_then(|l| normalize_number(&number.get_untracked()).map(|n| (l, n)));
        let (sent_label, sent_number) = match checked {
            Ok(pair) => pair,
            Err(e) => {
                refused.set(Some(sentence(&e.to_string())));
                return;
            }
        };
        busy.set(true);
        refused.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let input = AccountInput {
                label: sent_label,
                number: sent_number,
            };
            let answer = crate::api::add_company_account(company, &input).await;
            busy.try_set(false);
            match answer {
                Ok(_) => {
                    on_done.try_run(());
                }
                Err(e) => {
                    refused.try_set(Some(format!("Not added: {e}")));
                }
            }
        });
    };

    view! {
        <div class="mb-3 p-3 rounded-lg border border-stone-200 dark:border-stone-800 space-y-3"
            data-testid="add-account-form"
            on:keydown=move |ev| {
                if ev.key() == "Escape" {
                    // The form's own: it must not reach the page.
                    ev.stop_propagation();
                    on_cancel.run(());
                } else if ev.key() == "Enter" {
                    ev.prevent_default();
                    submit();
                }
            }>
            <div class="grid gap-3 sm:grid-cols-2">
                <div>
                    <label class=LABEL_CLASS for="add-account-label">"Label"</label>
                    <input id="add-account-label" type="text" class=INPUT_CLASS
                        maxlength=MAX_LABEL.to_string() autocomplete="off"
                        placeholder="Customer no.\u{2026}"
                        prop:value=move || label.get()
                        on:input=move |ev| label.set(event_target_value(&ev)) />
                </div>
                <div>
                    <label class=LABEL_CLASS for="add-account-number">"Number"</label>
                    <input id="add-account-number" type="text" class=INPUT_CLASS
                        maxlength=MAX_NUMBER.to_string() autocomplete="off" spellcheck="false"
                        prop:value=move || number.get()
                        on:input=move |ev| number.set(event_target_value(&ev)) />
                </div>
            </div>
            {move || refused.get().map(|said| view! {
                <p class="text-sm text-red-600 dark:text-red-400" role="alert">{said}</p>
            })}
            <div class="flex justify-end gap-2">
                <button type="button" class=QUIET_CLASS on:click=move |_| on_cancel.run(())>"Cancel"</button>
                <button type="button" class=COMMIT_CLASS
                    aria-disabled=move || busy.get().to_string()
                    on:click=move |_| submit()>
                    <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">"add"</span>
                    "Add"
                </button>
            </div>
        </div>
    }
}

/// A rule's words ("the label is required") as a sentence.
fn sentence(rule: &str) -> String {
    let mut chars = rule.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_reads_as_a_sentence() {
        assert_eq!(sentence("the label is required"), "The label is required.");
        assert_eq!(sentence(""), "");
    }

    #[test]
    fn the_dots_are_not_a_number_of_any_length() {
        // The same for every number: its length tells nothing.
        assert_eq!(HIDDEN.chars().count(), 8);
    }
}
