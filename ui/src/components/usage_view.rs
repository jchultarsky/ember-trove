//! Admin → Usage (2026-12-05): the anonymous usage counters
//! (`common::usage`), read from the admin-only `GET /api/admin/usage`.
//!
//! What is shown is counts by day, summed: pages by their route, steps from
//! page to page, and a short list of actions. No account, no time of day,
//! nothing anyone typed.
//!
//! An action done with an API token is counted under the app's own name
//! for it (2026-12-21), and the Actions table sets the two side by side
//! (`common::usage::actions_side_by_side`): nothing is joined or summed
//! here.

use common::usage::{
    ActionRow, Counts, EventTotal, PathTotal, UsageReport, actions_side_by_side, label, page_label,
};
use leptos::prelude::*;

use crate::api;
use crate::components::{empty_state::EmptyState, load_error::LoadError, page_header::PageHeader};

/// The icon of the page and its sidebar entry (in the font subset).
pub const USAGE_ICON: &str = "trending_up";

const WINDOWS: [(i32, &str); 4] = [
    (7, "7 days"),
    (30, "30 days"),
    (90, "90 days"),
    (365, "A year"),
];

#[component]
pub fn UsageView() -> impl IntoView {
    let days = RwSignal::new(90i32);
    let refresh = RwSignal::new(0u32);
    let report = LocalResource::new(move || {
        refresh.track();
        api::fetch_usage(days.get())
    });

    view! {
        <div class="flex flex-col h-full" data-testid="usage-page">
            <PageHeader
                icon=USAGE_ICON
                title="Usage"
                subtitle="Anonymous daily counts: pages opened, steps between them, actions done.".into_any()
            >
                <div class="flex flex-wrap gap-1" role="group" aria-label="Window">
                    {WINDOWS
                        .into_iter()
                        .map(|(n, words)| {
                            view! {
                                <button
                                    type="button"
                                    class=move || {
                                        if days.get() == n {
                                            "px-2.5 py-1 rounded-full text-xs font-medium bg-ember text-white"
                                        } else {
                                            "px-2.5 py-1 rounded-full text-xs font-medium text-stone-600 dark:text-stone-300 \
                                             border border-stone-200 dark:border-stone-700 hover:bg-stone-100 dark:hover:bg-stone-800"
                                        }
                                    }
                                    aria-pressed=move || (days.get() == n).to_string()
                                    on:click=move |_| days.set(n)
                                >
                                    {words}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </PageHeader>
            <div class="flex-1 overflow-y-auto px-4 md:px-6 py-4 space-y-6">
                <Transition fallback=|| view! {
                    <p class="text-sm text-stone-400 animate-pulse">"Loading counts\u{2026}"</p>
                }>
                    {move || report.get().map(|result| match result {
                        Err(_) => view! {
                            <LoadError
                                what="the usage counts"
                                on_retry=Callback::new(move |()| refresh.update(|n| *n += 1))
                            />
                        }.into_any(),
                        Ok(r) if r.events.is_empty() => view! {
                            <EmptyState
                                icon=USAGE_ICON
                                message="Nothing counted yet"
                                hint="Counts start with the next pages opened."
                            />
                        }.into_any(),
                        Ok(r) => report_view(r).into_any(),
                    })}
                </Transition>
            </div>
        </div>
    }
}

fn report_view(r: UsageReport) -> impl IntoView {
    // What was done, in the app and with a token, per action.
    let actions = actions_side_by_side(&r.events);
    let (pages, rest): (Vec<EventTotal>, Vec<EventTotal>) = r
        .events
        .into_iter()
        .partition(|e| e.name.starts_with("page:"));
    // Calls made with API tokens (#470): counted by the API, not the app.
    let api: Vec<EventTotal> = rest
        .into_iter()
        .filter(|e| e.name.starts_with("api:"))
        .collect();
    view! {
        <p class="text-sm text-stone-500 dark:text-stone-400" data-testid="usage-days">
            {format!("{} of the last {} days have counts.", r.days_recorded, r.days)}
        </p>
        {totals_table("Pages", "usage-pages", pages)}
        {actions_table(actions)}
        {totals_table("API calls with tokens", "usage-api", api)}
        {paths_table(r.paths)}
    }
}

fn totals_table(
    heading: &'static str,
    testid: &'static str,
    rows: Vec<EventTotal>,
) -> impl IntoView {
    view! {
        <section class="space-y-2" data-testid=testid>
            <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">{heading}</h2>
            <table class="w-full text-sm">
                <thead>
                    <tr class="text-left text-xs text-stone-500 dark:text-stone-400">
                        <th scope="col" class="py-1 pr-3 font-medium">"Name"</th>
                        <th scope="col" class="py-1 pr-3 font-medium text-right">"Total"</th>
                        <th scope="col" class="py-1 pr-3 font-medium text-right">"Last 7 days"</th>
                        <th scope="col" class="py-1 font-medium text-right">"Days used"</th>
                    </tr>
                </thead>
                <tbody class="divide-y divide-stone-100 dark:divide-stone-800">
                    {rows
                        .into_iter()
                        .map(|e| view! {
                            <tr data-testid="usage-row" data-name=e.name.clone()>
                                <td class="py-1 pr-3 text-stone-800 dark:text-stone-200">{label(&e.name)}</td>
                                <td class="py-1 pr-3 text-right tabular-nums">{e.total}</td>
                                <td class="py-1 pr-3 text-right tabular-nums">{e.last_7}</td>
                                <td class="py-1 text-right tabular-nums">{e.days_used}</td>
                            </tr>
                        })
                        .collect_view()}
                </tbody>
            </table>
        </section>
    }
}

/// A token's count, or a dash where no token route does the action: a
/// zero there would read as "never used", not "can't be".
fn token_cell(counts: Option<Counts>, of: fn(Counts) -> i64) -> impl IntoView {
    match counts {
        Some(c) => view! { <span>{of(c)}</span> }.into_any(),
        None => view! {
            <span class="text-stone-400">
                <span aria-hidden="true">"\u{2014}"</span>
                <span class="sr-only">"not open to tokens"</span>
            </span>
        }
        .into_any(),
    }
}

fn actions_table(rows: Vec<ActionRow>) -> impl IntoView {
    view! {
        <section class="space-y-2" data-testid="usage-actions">
            <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">"Actions"</h2>
            <p class="text-xs text-stone-500 dark:text-stone-400">
                "Each action as often as it was done in the app and with an API token."
            </p>
            <div class="overflow-x-auto">
                <table class="w-full text-sm">
                    <thead>
                        <tr class="text-left text-xs text-stone-500 dark:text-stone-400">
                            <th scope="col" class="py-1 pr-3 font-medium">"Action"</th>
                            <th scope="col" class="py-1 pr-3 font-medium text-right">"In the app"</th>
                            <th scope="col" class="py-1 pr-3 font-medium text-right">"With a token"</th>
                            <th scope="col" class="py-1 pr-3 font-medium text-right">"Last 7 days, app"</th>
                            <th scope="col" class="py-1 font-medium text-right">"Last 7 days, token"</th>
                        </tr>
                    </thead>
                    <tbody class="divide-y divide-stone-100 dark:divide-stone-800">
                        {rows
                            .into_iter()
                            .map(|r| view! {
                                <tr data-testid="usage-row" data-name=format!("action:{}", r.action.as_str())>
                                    <th scope="row" class="py-1 pr-3 font-normal text-left text-stone-800 dark:text-stone-200">
                                        {r.action.as_str().replace('_', " ")}
                                    </th>
                                    <td class="py-1 pr-3 text-right tabular-nums" data-testid="in-app">{r.in_app.total}</td>
                                    <td class="py-1 pr-3 text-right tabular-nums" data-testid="with-token">
                                        {token_cell(r.with_token, |c| c.total)}
                                    </td>
                                    <td class="py-1 pr-3 text-right tabular-nums">{r.in_app.last_7}</td>
                                    <td class="py-1 text-right tabular-nums">
                                        {token_cell(r.with_token, |c| c.last_7)}
                                    </td>
                                </tr>
                            })
                            .collect_view()}
                    </tbody>
                </table>
            </div>
        </section>
    }
}

fn page_words(slug: &str) -> String {
    common::usage::Page::parse(slug).map_or_else(|| slug.to_string(), page_label)
}

fn paths_table(rows: Vec<PathTotal>) -> impl IntoView {
    view! {
        <section class="space-y-2" data-testid="usage-paths">
            <h2 class="text-sm font-semibold text-stone-700 dark:text-stone-200">"Steps between pages"</h2>
            <table class="w-full text-sm">
                <thead>
                    <tr class="text-left text-xs text-stone-500 dark:text-stone-400">
                        <th scope="col" class="py-1 pr-3 font-medium">"From"</th>
                        <th scope="col" class="py-1 pr-3 font-medium">"To"</th>
                        <th scope="col" class="py-1 font-medium text-right">"Total"</th>
                    </tr>
                </thead>
                <tbody class="divide-y divide-stone-100 dark:divide-stone-800">
                    {rows
                        .into_iter()
                        .map(|p| view! {
                            <tr data-testid="usage-path">
                                <td class="py-1 pr-3">{page_words(&p.from)}</td>
                                <td class="py-1 pr-3">{page_words(&p.to)}</td>
                                <td class="py-1 text-right tabular-nums">{p.total}</td>
                            </tr>
                        })
                        .collect_view()}
                </tbody>
            </table>
        </section>
    }
}
