//! People linked to Companies (S10b, #373; ONTOLOGY §8.1): the Companies
//! section of a person's page, the People section of a company's, and
//! the suggestions made from the company lines typed on people.
//!
//! Both ends are the caller's own: the API only ever answers the
//! caller's people and companies, so nothing here filters by account.
//! Names and titles render as text. Nothing typed travels in a query
//! string: the companies to pick from are the whole list, and a line is
//! posted in a body.
//!
//! A link write applies at once (it is not part of the person editor's
//! draft). The link replaces the text line: linking a person to the
//! company their own line names takes the line off, so the page reads
//! the person again after every change here (`on_changed`).

use common::company_link::{CompanyPerson, LineSuggestion, PersonCompany, who};
use common::id::{CompanyId, PersonId};
use leptos::prelude::*;

use crate::components::icon_button::{IconButton, IconButtonVariant};
use crate::components::load_error::LoadError;
use crate::components::people_view::{INPUT_CLASS, LABEL_CLASS};
use crate::components::toast::{ToastLevel, push_toast};

/// A link in running text.
const LINK_CLASS: &str = "text-amber-700 dark:text-amber-400 hover:underline";
const HEADING_CLASS: &str = "text-sm font-semibold text-stone-700 dark:text-stone-300";
/// A dialog-style commit button: icon and word.
const COMMIT_CLASS: &str = "inline-flex items-center gap-1 px-3 py-1.5 text-sm rounded-lg \
     bg-amber-600 text-white hover:bg-amber-700 cursor-pointer aria-disabled:opacity-60";
const QUIET_CLASS: &str = "px-3 py-1.5 text-sm rounded-lg text-stone-600 dark:text-stone-400 \
     hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer";

fn typed(title: &str) -> Option<String> {
    let title = title.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// The Companies section of a person's page: where they are, what they
/// are there, and the controls to link, retitle and unlink.
#[component]
pub fn PersonCompanies(
    id: PersonId,
    /// After any change here: the person's own line may have gone.
    #[prop(into)]
    on_changed: Callback<()>,
) -> impl IntoView {
    // `None`: not read yet. `Err`: the read failed.
    let links = RwSignal::new(None::<Result<Vec<PersonCompany>, ()>>);
    let version = RwSignal::new(0u32);
    Effect::new(move |_| {
        version.track();
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_person_companies(id).await.map_err(|_| ());
            // The page may be gone by now.
            links.try_set(Some(read));
        });
    });
    let adding = RwSignal::new(false);
    // One write at a time in this section.
    let busy = RwSignal::new(false);
    let wrote = Callback::new(move |list: Vec<PersonCompany>| {
        links.try_set(Some(Ok(list)));
        on_changed.try_run(());
    });
    let removed = Callback::new(move |()| {
        version.try_update(|v| *v += 1);
        on_changed.try_run(());
    });
    // Made here, not where the form is rendered: a callback made inside
    // the closure that shows the form belongs to that closure, and closing
    // the form from inside it disposed the callback while it ran (a
    // panic in the browser; ERRORS.md, 2026-11-29).
    let added = Callback::new(move |list: Vec<PersonCompany>| {
        wrote.run(list);
        adding.try_set(false);
    });
    let cancel_adding = Callback::new(move |()| {
        adding.try_set(false);
    });
    let linked = Signal::derive(move || {
        links
            .get()
            .and_then(Result::ok)
            .map(|l| l.iter().map(|c| c.company.id).collect::<Vec<_>>())
            .unwrap_or_default()
    });

    view! {
        <section aria-labelledby="person-companies-heading" data-testid="person-companies">
            <div class="flex items-center justify-between gap-2 mb-2">
                <h2 id="person-companies-heading" class=HEADING_CLASS>"Companies"</h2>
                <IconButton icon="add_link" label="Link a company"
                    on_click=Callback::new(move |()| adding.set(true)) />
            </div>
            {move || adding.get().then(|| view! {
                <AddLink person=id linked=linked busy=busy on_done=added on_cancel=cancel_adding />
            })}
            {move || match links.get() {
                None => view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }.into_any(),
                // Not "not linked to any company" (#281, 1.7).
                Some(Err(())) => view! {
                    <LoadError what="this person\u{2019}s companies"
                        on_retry=Callback::new(move |()| version.update(|n| *n += 1)) />
                }.into_any(),
                Some(Ok(list)) if list.is_empty() => view! {
                    <p class="text-sm text-stone-400" data-testid="no-person-companies">
                        "Not linked to any company yet."
                    </p>
                }.into_any(),
                Some(Ok(list)) => view! {
                    <ul class="divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border border-stone-200 dark:border-stone-800">
                        {list.into_iter().map(|link| view! {
                            <LinkRow person=id link=link busy=busy on_saved=wrote on_removed=removed />
                        }).collect_view()}
                    </ul>
                }.into_any(),
            }}
        </section>
    }
}

/// One company a person is linked to.
#[component]
fn LinkRow(
    person: PersonId,
    link: PersonCompany,
    busy: RwSignal<bool>,
    on_saved: Callback<Vec<PersonCompany>>,
    on_removed: Callback<()>,
) -> impl IntoView {
    let company = link.company.id;
    let name = link.company.name.clone();
    let stored = link.title.clone().unwrap_or_default();
    let editing = RwSignal::new(false);
    let title = RwSignal::new(stored.clone());
    let save = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let sent = typed(&title.get_untracked());
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::link_person_company(person, company, sent).await;
            busy.try_set(false);
            match answer {
                Ok(list) => on_saved.try_run(list).unwrap_or_default(),
                Err(e) => push_toast(ToastLevel::Error, format!("Couldn\u{2019}t save: {e}")),
            }
        });
    };
    let remove = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::unlink_person_company(person, company).await;
            busy.try_set(false);
            match answer {
                Ok(()) => on_removed.try_run(()).unwrap_or_default(),
                Err(e) => push_toast(ToastLevel::Error, format!("Couldn\u{2019}t remove: {e}")),
            }
        });
    };
    let reset = stored.clone();
    let (edit_label, remove_label, field_label) = (
        format!("Edit the title at {name}"),
        format!("Remove the link to {name}"),
        format!("Title at {name}"),
    );

    view! {
        <li class="px-4 py-2 flex flex-wrap items-center justify-between gap-2"
            data-testid="person-company-row">
            <div class="min-w-[10rem] flex-1">
                <a href=format!("/companies/{company}") class=format!("{LINK_CLASS} text-sm font-medium break-words")>
                    {name}
                </a>
                {move || (!editing.get()).then(|| {
                    let shown = stored.clone();
                    (!shown.is_empty()).then(|| view! {
                        <span class="block text-xs text-stone-500 break-words" data-testid="link-title">{shown}</span>
                    })
                })}
            </div>
            {move || if editing.get() {
                let (field_label, reset) = (field_label.clone(), reset.clone());
                view! {
                    <div class="flex items-center gap-1 w-full sm:w-auto">
                        <input type="text" class=INPUT_CLASS maxlength="200"
                            aria-label=field_label placeholder="Title\u{2026}"
                            prop:value=move || title.get()
                            on:input=move |ev| title.set(event_target_value(&ev))
                            on:keydown=move |ev| {
                                if ev.key() == "Enter" {
                                    ev.prevent_default();
                                    save();
                                } else if ev.key() == "Escape" {
                                    // The row's own: it must not reach the page.
                                    ev.stop_propagation();
                                    title.set(reset.clone());
                                    editing.set(false);
                                }
                            } />
                        <IconButton icon="check" label="Save title"
                            on_click=Callback::new(move |()| save()) />
                        <IconButton icon="close" label="Cancel"
                            on_click=Callback::new(move |()| editing.set(false)) />
                    </div>
                }.into_any()
            } else {
                view! {
                    <div class="flex items-center gap-1">
                        <IconButton icon="edit" label=edit_label.clone()
                            on_click=Callback::new(move |()| editing.set(true)) />
                        <IconButton icon="link_off" label=remove_label.clone()
                            variant=IconButtonVariant::Danger
                            on_click=Callback::new(move |()| remove()) />
                    </div>
                }.into_any()
            }}
        </li>
    }
}

/// The form that links a person to one more of the caller's companies.
/// The companies are the whole list, filtered here to those not linked.
#[component]
fn AddLink(
    person: PersonId,
    #[prop(into)] linked: Signal<Vec<CompanyId>>,
    busy: RwSignal<bool>,
    on_done: Callback<Vec<PersonCompany>>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let companies = LocalResource::new(crate::api::fetch_companies);
    let chosen = RwSignal::new(String::new());
    let title = RwSignal::new(String::new());
    let refused = RwSignal::new(None::<String>);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let Ok(company) = chosen.get_untracked().parse::<CompanyId>() else {
            refused.set(Some("Choose a company first.".to_string()));
            return;
        };
        busy.set(true);
        refused.set(None);
        let sent = typed(&title.get_untracked());
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::link_person_company(person, company, sent).await;
            busy.try_set(false);
            match answer {
                Ok(list) => on_done.try_run(list).unwrap_or_default(),
                Err(e) => {
                    refused.try_set(Some(format!("Not linked: {e}")));
                }
            }
        });
    };

    view! {
        <div class="mb-3 p-3 rounded-lg border border-stone-200 dark:border-stone-800 space-y-3"
            data-testid="link-company-form">
            <Suspense fallback=|| view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }>
                {move || companies.get().map(|r| match r {
                    Err(_) => view! {
                        <p class="text-sm text-red-600 dark:text-red-400" role="alert">
                            "Couldn\u{2019}t load your companies. Close this and try again."
                        </p>
                    }.into_any(),
                    Ok(list) => {
                        let have = linked.get();
                        let open: Vec<_> = list.into_iter().filter(|c| !have.contains(&c.id)).collect();
                        if open.is_empty() {
                            view! {
                                <p class="text-sm text-stone-600 dark:text-stone-400" data-testid="no-company-to-link">
                                    "There is no other company to link. Add one in "
                                    <a href="/companies" class=LINK_CLASS>"Companies"</a>
                                    "."
                                </p>
                            }.into_any()
                        } else {
                            view! {
                                <div class="grid gap-3 sm:grid-cols-2">
                                    <div>
                                        <label class=LABEL_CLASS for="link-company-choice">"Company"</label>
                                        <select id="link-company-choice" class=INPUT_CLASS
                                            on:change=move |ev| chosen.set(event_target_value(&ev))>
                                            <option value="">"Choose a company\u{2026}"</option>
                                            {open.into_iter().map(|c| view! {
                                                <option value=c.id.to_string()>{c.name}</option>
                                            }).collect_view()}
                                        </select>
                                    </div>
                                    <div>
                                        <label class=LABEL_CLASS for="link-company-title">"Title there"</label>
                                        <input id="link-company-title" type="text" class=INPUT_CLASS maxlength="200"
                                            prop:value=move || title.get()
                                            on:input=move |ev| title.set(event_target_value(&ev)) />
                                    </div>
                                </div>
                            }.into_any()
                        }
                    }
                })}
            </Suspense>
            {move || refused.get().map(|said| view! {
                <p class="text-sm text-red-600 dark:text-red-400" role="alert">{said}</p>
            })}
            <div class="flex justify-end gap-2">
                <button type="button" class=QUIET_CLASS on:click=move |_| on_cancel.run(())>"Cancel"</button>
                <button type="button" class=COMMIT_CLASS
                    aria-disabled=move || busy.get().to_string()
                    on:click=move |_| submit()>
                    <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">"add_link"</span>
                    "Link"
                </button>
            </div>
        </div>
    }
}

/// The People section of a company's page: the reverse view of the
/// links. Read with the company, so it is as new as the page.
#[component]
pub fn CompanyPeople(people: Vec<CompanyPerson>) -> impl IntoView {
    view! {
        <section aria-labelledby="company-people-heading" data-testid="company-people">
            <h2 id="company-people-heading" class=format!("{HEADING_CLASS} mb-2")>"People"</h2>
            {if people.is_empty() {
                view! {
                    <p class="text-sm text-stone-400">
                        "Nobody is linked to this company yet. Link a person from their page."
                    </p>
                }.into_any()
            } else {
                view! {
                    <ul class="space-y-1 text-sm">
                        {people.into_iter().map(|p| view! {
                            <li class="flex flex-wrap items-baseline gap-x-2 min-w-0" data-testid="company-person-row">
                                <a href=format!("/people/{}", p.person.id) class=format!("{LINK_CLASS} break-words")>
                                    {p.person.display_name}
                                </a>
                                {p.title.map(|t| view! {
                                    <span class="text-xs text-stone-500 break-words">{t}</span>
                                })}
                            </li>
                        }).collect_view()}
                    </ul>
                }.into_any()
            }}
        </section>
    }
}

/// "From your People": the company lines typed on people, each once,
/// with who carries it. One press links everyone on a line to a company
/// and takes the line off them. Nothing is made until then.
///
/// A secondary read beside the registry: while it loads, when it fails
/// and when there is nothing to suggest, the section is not there.
#[component]
pub fn LineSuggestions(
    /// After a line was linked: a company may have been made.
    #[prop(into)]
    on_linked: Callback<()>,
) -> impl IntoView {
    let version = RwSignal::new(0u32);
    let suggestions = LocalResource::new(move || {
        version.track();
        crate::api::fetch_line_suggestions()
    });
    let busy = RwSignal::new(false);
    let act = Callback::new(move |(line, company): (String, Option<CompanyId>)| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::link_company_line(&line, company).await;
            busy.try_set(false);
            match answer {
                Ok(done) => {
                    let people = if done.linked == 1 {
                        "1 person".to_string()
                    } else {
                        format!("{} people", done.linked)
                    };
                    push_toast(
                        ToastLevel::Success,
                        format!("Linked {people} to {}.", done.company.name),
                    );
                    version.try_update(|v| *v += 1);
                    on_linked.try_run(());
                }
                Err(e) => {
                    push_toast(ToastLevel::Error, format!("Couldn\u{2019}t link them: {e}"));
                    // The line may be gone: show what is there now.
                    version.try_update(|v| *v += 1);
                }
            }
        });
    });

    view! {
        <Transition fallback=|| ()>
            {move || suggestions.get().and_then(Result::ok).filter(|l| !l.is_empty()).map(|list| view! {
                <section aria-labelledby="line-suggestions-heading" data-testid="line-suggestions"
                    class="rounded-lg border border-stone-200 dark:border-stone-800 p-4 space-y-3">
                    <div>
                        <h2 id="line-suggestions-heading" class=HEADING_CLASS>"From your People"</h2>
                        <p class="text-xs text-stone-500 dark:text-stone-400">
                            "Company names typed on people. Linking puts a link in place of the typed name."
                        </p>
                    </div>
                    <ul class="divide-y divide-stone-100 dark:divide-stone-800">
                        {list.into_iter().map(|s| view! { <SuggestionRow suggestion=s busy=busy act=act /> }).collect_view()}
                    </ul>
                </section>
            })}
        </Transition>
    }
}

#[component]
fn SuggestionRow(
    suggestion: LineSuggestion,
    busy: RwSignal<bool>,
    act: Callback<(String, Option<CompanyId>)>,
) -> impl IntoView {
    let LineSuggestion {
        line,
        people,
        matches,
    } = suggestion;
    let count = match people.len() {
        1 => "1 person".to_string(),
        n => format!("{n} people"),
    };
    let names = who(&people);
    let has_match = !matches.is_empty();
    let create_line = line.clone();
    let create_label = format!("Create the company {line} and link {count}");
    view! {
        <li class="py-2 flex flex-wrap items-center justify-between gap-2" data-testid="line-suggestion">
            <div class="min-w-[10rem] flex-1">
                <span class="block text-sm font-medium text-stone-900 dark:text-stone-100 break-words">{line.clone()}</span>
                <span class="block text-xs text-stone-500 break-words">{format!("{count}: {names}")}</span>
            </div>
            <div class="flex flex-wrap items-center gap-2">
                {matches.into_iter().map(|m| {
                    let line = line.clone();
                    let id = m.id;
                    view! {
                        <button type="button" class=COMMIT_CLASS
                            aria-disabled=move || busy.get().to_string()
                            on:click=move |_| act.run((line.clone(), Some(id)))>
                            <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">"link"</span>
                            {format!("Link to {}", m.name)}
                        </button>
                    }
                }).collect_view()}
                // Beside a company of that name, making another is the
                // quieter choice.
                <button type="button"
                    class=if has_match { QUIET_CLASS } else { COMMIT_CLASS }
                    aria-label=create_label
                    aria-disabled=move || busy.get().to_string()
                    on:click=move |_| act.run((create_line.clone(), None))>
                    {(!has_match).then(|| view! {
                        <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">"add"</span>
                    })}
                    "Create company"
                </button>
            </div>
        </li>
    }
}
