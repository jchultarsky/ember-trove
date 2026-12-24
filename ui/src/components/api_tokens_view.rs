//! API tokens (#412): a person makes, sees and revokes their own tokens.
//!
//! SECURITY: the secret is on the page only between the create answer and
//! Done, in one signal of this page (never a draft, storage, URL, title or
//! toast). The list shows prefixes. Revoke and Revoke all ask first; a
//! record is deleted only once its token is revoked or expired. Renew asks
//! first too, and its new secret is shown by the same `Reveal`.
//!
//! The list comes first: tokens are renewed far more often than made, so
//! the create form opens from the header's "New token" button (owner
//! request, 2026-12-24).

use common::api_token::{
    CreateToken, DEFAULT_DAYS, EXPIRY_DAYS, MAX_NAME, MAX_NOTE, Scope, TokenStatus, TokenSummary,
    cant_words, expires_soon, expiry_hint, lifetime_days, normalize, renewable, ticked,
};
use common::when::{Duration, Timestamp};
use leptos::prelude::*;

use crate::api;
use crate::components::data_health_view::InlineConfirm;
use crate::components::format_helpers::{copy_to_clipboard, format_timestamp};
use crate::components::load_error::LoadError;
use crate::components::page_header::PageHeader;
use crate::components::people_view::{INPUT_CLASS, LABEL_CLASS};
use crate::components::toast::{ToastLevel, push_toast};

/// The page's icon (in the font subset).
pub const TOKENS_ICON: &str = "key";

const COMMIT_CLASS: &str = "inline-flex items-center gap-1 px-3 py-1.5 text-sm rounded-lg \
     bg-amber-600 text-white hover:bg-amber-700 cursor-pointer aria-disabled:opacity-60";
const QUIET_CLASS: &str = "px-2 py-1 text-xs rounded-lg text-stone-600 dark:text-stone-400 \
     hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer";
const DANGER_CLASS: &str = "px-2 py-1 text-xs rounded-lg text-red-700 dark:text-red-400 \
     border border-red-200 dark:border-red-900 hover:bg-red-50 dark:hover:bg-red-950/40 cursor-pointer";

#[component]
pub fn ApiTokensView() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let tokens = LocalResource::new(move || {
        refresh.track();
        api::list_tokens()
    });
    // The secret just made: shown once, dropped on Done or when the page goes.
    let secret = RwSignal::new(None::<String>);
    let reread = Callback::new(move |()| refresh.update(|n| *n += 1));
    let creating = RwSignal::new(false);
    // The page's, not the form's: a create that answers after Cancel must
    // still show its secret, which is told only once.
    let created = Callback::new(move |s: String| {
        creating.set(false);
        secret.set(Some(s));
        reread.run(());
    });
    let opener = NodeRef::<leptos::html::Button>::new();
    let close_form = Callback::new(move |()| {
        creating.set(false);
        // The form held the keyboard: give it back to what opened it.
        if let Some(el) = opener.get_untracked() {
            let _ = el.focus();
        }
    });

    view! {
        <div class="flex flex-col h-full" data-testid="tokens-page">
            <PageHeader
                icon=TOKENS_ICON
                title="API tokens"
                subtitle="A token lets a script or an assistant act as you, with less than you can do. \
                          Treat it like a password. Revoking it is instant and can't be undone.".into_any()
            >
                // Not while a secret is shown: that is Done's to close.
                <button type="button" class=COMMIT_CLASS node_ref=opener
                    data-testid="new-token"
                    aria-expanded=move || creating.get().to_string()
                    aria-disabled=move || secret.with(Option::is_some).to_string()
                    on:click=move |_| {
                        if secret.with_untracked(Option::is_some) {
                            return;
                        }
                        if creating.get_untracked() {
                            close_form.run(());
                        } else {
                            creating.set(true);
                        }
                    }>
                    <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"add"</span>
                    "New token"
                </button>
            </PageHeader>
            <div class="flex-1 overflow-y-auto px-4 md:px-6 py-4 space-y-6 max-w-3xl">
                {move || match secret.get() {
                    Some(s) => view! {
                        <Reveal secret=s on_done=Callback::new(move |()| secret.set(None)) />
                    }.into_any(),
                    None if creating.get() => view! {
                        <CreateForm on_cancel=close_form on_created=created />
                    }.into_any(),
                    None => ().into_any(),
                }}
                <Transition fallback=|| view! {
                    <p class="text-sm text-stone-400 animate-pulse">"Loading tokens\u{2026}"</p>
                }>
                    {move || tokens.get().map(|r| match r {
                        Err(_) => view! { <LoadError what="your tokens" on_retry=reread /> }.into_any(),
                        Ok(list) => view! {
                            <TokenList list=list on_changed=reread
                                on_renewed=Callback::new(move |s: String| {
                                    secret.set(Some(s));
                                    reread.run(());
                                }) />
                        }.into_any(),
                    })}
                </Transition>
            </div>
        </div>
    }
}

/// Make a token: name, note, scopes, expiry. Opened by the header's button;
/// Cancel and Escape close it and drop what was typed.
#[component]
fn CreateForm(on_created: Callback<String>, on_cancel: Callback<()>) -> impl IntoView {
    let first = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(el) = first.get() {
            let _ = el.focus();
        }
    });
    let name = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let scopes = RwSignal::new(vec![Scope::NodesRead]);
    let days = RwSignal::new(DEFAULT_DAYS);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let req = CreateToken {
            name: name.get_untracked(),
            note: Some(note.get_untracked()),
            scopes: scopes.get_untracked(),
            days: days.get_untracked(),
        };
        if let Err(e) = normalize(&req) {
            error.set(Some(e.to_string()));
            return;
        }
        error.set(None);
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match api::create_token(&req).await {
                Ok(made) => {
                    let _ = name.try_set(String::new());
                    let _ = note.try_set(String::new());
                    let _ = on_created.try_run(made.secret);
                }
                Err(e) => {
                    let _ = error.try_set(Some(e.to_string()));
                }
            }
            let _ = busy.try_set(false);
        });
    };

    view! {
        <section class="space-y-3 rounded-lg border border-stone-200 dark:border-stone-800 p-4"
            data-testid="token-create"
            on:keydown=move |ev| {
                // Its own Escape: the page's would leave the page.
                if ev.key() == "Escape" {
                    ev.stop_propagation();
                    on_cancel.run(());
                }
            }>
            <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">"New token"</h2>
            <label class="block space-y-1">
                <span class=LABEL_CLASS>"Name"</span>
                <input class=INPUT_CLASS type="text" maxlength=MAX_NAME autocomplete="off"
                    node_ref=first
                    placeholder="Assistant \u{2014} read-only"
                    prop:value=move || name.get()
                    on:input=move |ev| name.set(event_target_value(&ev)) />
            </label>
            <label class="block space-y-1">
                <span class=LABEL_CLASS>"What it is for (optional)"</span>
                <textarea class=INPUT_CLASS rows="2" maxlength=MAX_NOTE autocomplete="off"
                    prop:value=move || note.get()
                    on:input=move |ev| note.set(event_target_value(&ev)) />
            </label>
            <ScopeChoices scopes=scopes />
            <fieldset class="space-y-1">
                <legend class=LABEL_CLASS>"Expires after"</legend>
                <div class="flex flex-wrap gap-3 text-sm">
                    {EXPIRY_DAYS.iter().map(|d| {
                        let d = *d;
                        view! {
                            <label class="inline-flex items-center gap-1">
                                <input type="radio" name="token-days"
                                    prop:checked=move || days.get() == d
                                    on:change=move |_| days.set(d) />
                                {if d == DEFAULT_DAYS { format!("{d} days (default)") } else { format!("{d} days") }}
                            </label>
                        }
                    }).collect_view()}
                </div>
                <p class="text-xs text-stone-500 dark:text-stone-400" data-testid="token-expires-on">
                    {move || format!(
                        "Expires {}",
                        format_timestamp(&(Timestamp::now() + Duration::days(i64::from(days.get()))))
                    )}
                </p>
            </fieldset>
            {move || error.get().map(|e| view! {
                <p role="alert" class="text-sm text-red-600 dark:text-red-400">{e}</p>
            })}
            <div class="flex items-center gap-2">
                <button type="button" class=COMMIT_CLASS
                    aria-disabled=move || busy.get().to_string()
                    on:click=move |_| submit()>
                    <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"add"</span>
                    "Create token"
                </button>
                <button type="button" class=QUIET_CLASS on:click=move |_| on_cancel.run(())>
                    "Cancel"
                </button>
            </div>
        </section>
    }
}

/// The secret, once. Done waits for the "stored it" box.
#[component]
fn Reveal(secret: String, on_done: Callback<()>) -> impl IntoView {
    let stored = RwSignal::new(false);
    let copy = secret.clone();
    // A renewal is pressed far down the list: bring the secret into view.
    let here = NodeRef::<leptos::html::Section>::new();
    Effect::new(move |_| {
        if let Some(el) = here.get() {
            el.scroll_into_view();
        }
    });
    view! {
        <section class="space-y-3 rounded-lg border border-amber-300 dark:border-amber-800 p-4"
            node_ref=here data-testid="token-reveal">
            <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">"Your new token"</h2>
            <p class="text-sm text-amber-800 dark:text-amber-300" role="alert">
                "You won't be able to see this token again. Copy it now and keep it somewhere safe."
            </p>
            <div class="flex items-center gap-2">
                <code class="flex-1 min-w-0 break-all font-mono text-xs bg-stone-100 dark:bg-stone-800 \
                             rounded-lg px-3 py-2" data-testid="token-secret">{secret}</code>
                <button type="button" class=QUIET_CLASS on:click=move |_| {
                    copy_to_clipboard(&copy);
                    push_toast(ToastLevel::Success, "Copied.");
                }>"Copy"</button>
            </div>
            <label class="flex items-center gap-2 text-sm">
                <input type="checkbox" prop:checked=move || stored.get()
                    on:change=move |ev| stored.set(event_target_checked(&ev)) />
                "I've stored this token in a safe place"
            </label>
            <button type="button" class=COMMIT_CLASS
                aria-disabled=move || (!stored.get()).to_string()
                on:click=move |_| if stored.get_untracked() { on_done.run(()) }>
                <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"check"</span>
                "Done"
            </button>
        </section>
    }
}

fn status_chip(s: TokenStatus) -> impl IntoView {
    let (words, class) = match s {
        TokenStatus::Active => (
            "Active",
            "bg-emerald-50 text-emerald-800 dark:bg-emerald-950/40 dark:text-emerald-300",
        ),
        TokenStatus::Expired => (
            "Expired",
            "bg-stone-100 text-stone-600 dark:bg-stone-800 dark:text-stone-400",
        ),
        TokenStatus::Revoked => (
            "Revoked",
            "bg-stone-100 text-stone-600 dark:bg-stone-800 dark:text-stone-400",
        ),
    };
    view! {
        <span class=format!("px-2 py-0.5 rounded-full text-xs font-medium {class}") data-testid="token-status">{words}</span>
    }
}

#[component]
fn TokenList(
    list: Vec<TokenSummary>,
    on_changed: Callback<()>,
    on_renewed: Callback<String>,
) -> impl IntoView {
    if list.is_empty() {
        return view! {
            <p class="text-sm text-stone-500 dark:text-stone-400" data-testid="no-tokens">
                "You have no tokens. Press \u{201c}New token\u{201d} to make one for a script or an assistant."
            </p>
        }
        .into_any();
    }
    // What works now, apart from what has ended (owner request, 2026-12-24):
    // renewals leave a revoked record each, and mixed in they hid the rest.
    let (active, old): (Vec<_>, Vec<_>) = list
        .into_iter()
        .partition(|t| t.status == TokenStatus::Active);
    let any_active = !active.is_empty();
    let rows = move |list: Vec<TokenSummary>| {
        view! {
            <ul class="divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border border-stone-200 dark:border-stone-800">
                {list.into_iter().map(|t| view! { <TokenRow token=t on_changed=on_changed on_renewed=on_renewed /> }).collect_view()}
            </ul>
        }
    };
    let confirm_all = RwSignal::new(false);
    view! {
        <section class="space-y-2" data-testid="active-tokens">
            <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">"Active tokens"</h2>
            {if any_active {
                rows(active).into_any()
            } else {
                view! {
                    <p class="text-sm text-stone-500 dark:text-stone-400">"None of your tokens is active."</p>
                }.into_any()
            }}
        </section>
        {(!old.is_empty()).then(|| view! {
            <section class="space-y-2" data-testid="old-tokens">
                <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">"Expired and revoked"</h2>
                <p class="text-xs text-stone-500 dark:text-stone-400">
                    "These no longer work. An expired token can be renewed; a revoked one can only be deleted."
                </p>
                {rows(old)}
            </section>
        })}
        {any_active.then(|| view! {
            <section class="space-y-2 rounded-lg border border-red-200 dark:border-red-900 p-4" data-testid="token-danger">
                <h2 class="text-sm font-semibold text-red-700 dark:text-red-400">"Danger zone"</h2>
                <p class="text-xs text-stone-500 dark:text-stone-400">
                    "If a token may have leaked, revoke them all. Anything using them stops at once."
                </p>
                {move || if confirm_all.get() {
                    view! {
                        <InlineConfirm
                            question="Revoke every active token? This can't be undone.".to_string()
                            commit="Revoke all"
                            on_confirm=Callback::new(move |()| {
                                confirm_all.set(false);
                                wasm_bindgen_futures::spawn_local(async move {
                                    match api::revoke_all_tokens().await {
                                        Ok(r) => push_toast(ToastLevel::Success, format!("Revoked {} tokens.", r.revoked)),
                                        Err(e) => push_toast(ToastLevel::Error, format!("Couldn't revoke them: {e}")),
                                    }
                                    on_changed.run(());
                                });
                            })
                            on_cancel=Callback::new(move |()| confirm_all.set(false))
                        />
                    }.into_any()
                } else {
                    view! {
                        <button type="button" class=DANGER_CLASS on:click=move |_| confirm_all.set(true)>
                            "Revoke all tokens"
                        </button>
                    }.into_any()
                }}
            </section>
        })}
    }
    .into_any()
}

/// The scope checkboxes, for a new token and for a renewal (#481).
/// Ticking `nodes:write` also ticks `projects:close` (`ticked`; owner
/// decision, 2026-12-15), which can be unticked on its own.
#[component]
fn ScopeChoices(scopes: RwSignal<Vec<Scope>>) -> impl IntoView {
    view! {
        <fieldset class="space-y-1" data-testid="token-scopes">
            <legend class=LABEL_CLASS>"What it may do"</legend>
            {Scope::ALL.iter().map(|s| {
                let s = *s;
                view! {
                    <label class="flex items-start gap-2 text-sm">
                        <input type="checkbox" class="mt-1"
                            prop:checked=move || scopes.get().contains(&s)
                            on:change=move |ev| {
                                let on = event_target_checked(&ev);
                                scopes.update(|v| *v = ticked(v, s, on));
                            } />
                        <span>
                            <span class="font-mono text-xs">{s.as_str()}</span>
                            <span class="block text-xs text-stone-500 dark:text-stone-400">{s.describes()}</span>
                        </span>
                    </label>
                }
            }).collect_view()}
        </fieldset>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asking {
    No,
    Revoke,
    Delete,
    Renew,
}

#[component]
fn TokenRow(
    token: TokenSummary,
    on_changed: Callback<()>,
    on_renewed: Callback<String>,
) -> impl IntoView {
    let now = Timestamp::now();
    let asking = RwSignal::new(Asking::No);
    let id = token.id;
    let name = token.name.clone();
    let name_r = token.name.clone();
    let soon = token.status == TokenStatus::Active && expires_soon(token.expires_at, now);
    let expiry_class = if soon {
        "text-amber-700 dark:text-amber-400 font-medium"
    } else {
        ""
    };
    let last_used = match (&token.last_used_at, &token.last_used_route) {
        (Some(at), route) => format!(
            "Last used {}{}{}",
            format_timestamp(at),
            route
                .as_deref()
                .map(|r| format!(" \u{b7} {r}"))
                .unwrap_or_default(),
            token
                .last_used_status
                .map(|s| format!(" \u{b7} {s}"))
                .unwrap_or_default(),
        ),
        (None, _) => "Never used".to_string(),
    };
    let ended = token
        .revoked_at
        .map(|at| format!("Revoked {}", format_timestamp(&at)));
    let status = token.status;
    // A renewal lives as long as the token was made to.
    let days = lifetime_days(token.created_at, token.expires_at);
    // A renewal may change the scopes (#481): the only way to, so a
    // secret never gains a power. Sent only when changed.
    let mut had = token.scopes.clone();
    had.sort();
    let had = StoredValue::new(had);
    let renew_scopes = RwSignal::new(had.get_value());
    let act = move |what: Asking| {
        asking.set(Asking::No);
        wasm_bindgen_futures::spawn_local(async move {
            let done = match what {
                Asking::Revoke => api::revoke_token(id).await.map(|_| "Revoked."),
                Asking::Delete => api::delete_token(id).await.map(|()| "Deleted."),
                Asking::Renew => match api::renew_token(id, days, {
                    let mut chosen = renew_scopes.get_untracked();
                    chosen.sort();
                    (chosen != had.get_value()).then_some(chosen)
                })
                .await
                {
                    Ok(made) => {
                        on_renewed.try_run(made.secret);
                        Ok("Renewed. Store the new token now: the old one has stopped.")
                    }
                    Err(e) => Err(e),
                },
                Asking::No => return,
            };
            match done {
                Ok(words) => push_toast(ToastLevel::Success, words),
                Err(e) => push_toast(ToastLevel::Error, format!("That didn't work: {e}")),
            }
            on_changed.run(());
        });
    };
    view! {
        <li class="p-3 space-y-1 text-sm" data-testid="token-row" data-token-id=id.to_string()>
            <div class="flex flex-wrap items-center gap-2">
                <span class="font-medium text-stone-800 dark:text-stone-100">{token.name.clone()}</span>
                <code class="font-mono text-xs text-stone-500" data-testid="token-prefix">{token.prefix.clone()}</code>
                {status_chip(status)}
                {token.scopes.iter().map(|s| view! {
                    <span class="px-1.5 py-0.5 rounded bg-stone-100 dark:bg-stone-800 font-mono text-xs">{s.as_str()}</span>
                }).collect_view()}
            </div>
            // What it can't do for want of a scope (#485). Only while it works.
            {(status == TokenStatus::Active).then(|| cant_words(&token.scopes)).flatten().map(|w| view! {
                <p class="text-xs text-stone-500 dark:text-stone-400" data-testid="token-cannot">{w}</p>
            })}
            {token.note.clone().map(|n| view! {
                <p class="text-xs text-stone-600 dark:text-stone-300 whitespace-pre-wrap">{n}</p>
            })}
            <p class="text-xs text-stone-500 dark:text-stone-400">
                {format!("Created {}", format_timestamp(&token.created_at))}
                // A revoked token has no days left, whatever its date says.
                {(status != TokenStatus::Revoked).then(|| view! {
                    " \u{b7} "
                    <span class=expiry_class data-testid="token-expiry">
                        {format!("Expires {} ({})", format_timestamp(&token.expires_at), expiry_hint(token.expires_at, now))}
                    </span>
                })}
            </p>
            <p class="text-xs text-stone-500 dark:text-stone-400" data-testid="token-last-used">{last_used}</p>
            {ended.map(|e| view! { <p class="text-xs text-stone-500 dark:text-stone-400">{e}</p> })}
            <div class="pt-1">
                {move || match asking.get() {
                    Asking::Revoke => view! {
                        <InlineConfirm
                            question=format!("Anything using \u{201c}{name}\u{201d} loses access at once. This can't be undone.")
                            commit="Revoke"
                            on_confirm=Callback::new(move |()| act(Asking::Revoke))
                            on_cancel=Callback::new(move |()| asking.set(Asking::No))
                        />
                    }.into_any(),
                    Asking::Delete => view! {
                        <InlineConfirm
                            question="Delete this token's record? It leaves the list for good.".to_string()
                            commit="Delete record"
                            on_confirm=Callback::new(move |()| act(Asking::Delete))
                            on_cancel=Callback::new(move |()| asking.set(Asking::No))
                        />
                    }.into_any(),
                    Asking::Renew => view! {
                        <div class="space-y-2" data-testid="renew-scopes">
                        <ScopeChoices scopes=renew_scopes />
                        <InlineConfirm
                            question=format!(
                                "Make a new secret for \u{201c}{name_r}\u{201d}, good for {days} days, \
                                 with the scopes ticked above? The current one stops at once.",
                                name_r = name_r.clone(),
                            )
                            commit="Renew"
                            on_confirm=Callback::new(move |()| {
                                if renew_scopes.get_untracked().is_empty() {
                                    push_toast(ToastLevel::Error, "A token needs at least one scope.");
                                } else {
                                    act(Asking::Renew);
                                }
                            })
                            on_cancel=Callback::new(move |()| {
                                renew_scopes.set(had.get_value());
                                asking.set(Asking::No);
                            })
                        />
                        </div>
                    }.into_any(),
                    Asking::No if status == TokenStatus::Active => view! {
                        <span class="inline-flex gap-2">
                            <button type="button" class=QUIET_CLASS on:click=move |_| asking.set(Asking::Renew)>"Renew"</button>
                            <button type="button" class=DANGER_CLASS on:click=move |_| asking.set(Asking::Revoke)>"Revoke"</button>
                        </span>
                    }.into_any(),
                    Asking::No if renewable(status) => view! {
                        <span class="inline-flex gap-2">
                            <button type="button" class=QUIET_CLASS on:click=move |_| asking.set(Asking::Renew)>"Renew"</button>
                            <button type="button" class=QUIET_CLASS on:click=move |_| asking.set(Asking::Delete)>"Delete record"</button>
                        </span>
                    }.into_any(),
                    Asking::No => view! {
                        <button type="button" class=QUIET_CLASS on:click=move |_| asking.set(Asking::Delete)>"Delete record"</button>
                    }.into_any(),
                }}
            </div>
        </li>
    }
}
