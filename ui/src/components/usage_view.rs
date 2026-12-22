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
use common::usage_report::{
    FeatureUse, Purpose, RHYTHM_DAYS, RhythmDay, Week, axis_top, feature_use, is_monday, rhythm,
    weekly_actions,
};
use common::when::{Date, Strf};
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
        // The report over time (2026-12-21): only with a series and the
        // database's own day, which an older API doesn't send.
        {r.today.filter(|_| !r.daily.is_empty()).map(|today| {
            let weeks = weekly_actions(&r.daily, today, r.days);
            let days = rhythm(&r.daily, today, r.days);
            let features = feature_use(&r.daily);
            view! {
                {weeks_chart(weeks)}
                {rhythm_strip(days, r.days)}
                {features_table(features, today)}
                <h2 class="pt-2 text-xs font-semibold uppercase tracking-wide text-stone-500 dark:text-stone-400">
                    "The counts in full"
                </h2>
            }
        })}
        {totals_table("Pages", "usage-pages", pages)}
        {actions_table(actions)}
        {totals_table("API calls with tokens", "usage-api", api)}
        {paths_table(r.paths)}
    }
}

// ── The report over time ────────────────────────────────────────────────────
//
// Two series, one colour each, in every view: the app (blue) and tokens
// (aqua). Checked for colour-blind separation on both surfaces; each view
// also says which is which in words (a legend, row labels), and the tables
// below hold every number.

const APP_FILL: &str = "fill-[#257de0] dark:fill-[#338ced]";
const TOKEN_FILL: &str = "fill-[#00b894] dark:fill-[#00a888]";
const APP_BG: &str = "bg-[#257de0] dark:bg-[#338ced]";
const TOKEN_BG: &str = "bg-[#00b894] dark:bg-[#00a888]";
const SECTION_H: &str = "text-sm font-semibold text-stone-700 dark:text-stone-200";
const SECTION_NOTE: &str = "text-xs text-stone-500 dark:text-stone-400";

/// A sideways-scrolling box that opens at its right end: time runs left to
/// right, and on a narrow screen the newest days are the ones to see first.
fn opens_at_the_newest() -> NodeRef<leptos::html::Div> {
    let node = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        if let Some(el) = node.get() {
            el.set_scroll_left(el.scroll_width());
        }
    });
    node
}

fn short_day(d: Date) -> String {
    d.strf("%-d %b")
}

fn legend() -> impl IntoView {
    view! {
        <ul class="flex flex-wrap gap-x-4 gap-y-1 text-xs text-stone-600 dark:text-stone-300" aria-label="Legend">
            <li class="flex items-center gap-1.5">
                <span class=format!("inline-block w-2.5 h-2.5 rounded-sm {APP_BG}") aria-hidden="true"></span>
                "In the app"
            </li>
            <li class="flex items-center gap-1.5">
                <span class=format!("inline-block w-2.5 h-2.5 rounded-sm {TOKEN_BG}") aria-hidden="true"></span>
                "With a token"
            </li>
        </ul>
    }
}

/// A column from the baseline up: square at the baseline, rounded at the
/// top by at most 4 (less on a column too thin or too short for it).
fn column_path(x: f64, base: f64, w: f64, h: f64) -> String {
    let r = 4.0_f64.min(w / 2.0).min(h);
    let top = base - h;
    format!(
        "M{x:.1},{base:.1} V{:.1} Q{x:.1},{top:.1} {:.1},{top:.1} H{:.1} Q{:.1},{top:.1} {:.1},{:.1} V{base:.1} Z",
        top + r,
        x + r,
        x + w - r,
        x + w,
        x + w,
        top + r,
    )
}

/// A count as a length on the chart. Counts are far below 2^52, where an
/// `f64` holds every integer.
#[allow(clippy::cast_precision_loss)]
fn as_length(v: i64) -> f64 {
    v as f64
}

fn week_words(w: &Week) -> String {
    format!(
        "Week of {}: {} in the app, {} with a token",
        short_day(w.start),
        w.in_app,
        w.with_token
    )
}

/// Actions per week, the app's column beside the tokens'.
fn weeks_chart(weeks: Vec<Week>) -> impl IntoView {
    const W: f64 = 720.0;
    const H: f64 = 200.0;
    const LEFT: f64 = 44.0;
    const BOTTOM: f64 = 22.0;
    const TOP: f64 = 10.0;
    let total_app: i64 = weeks.iter().map(|w| w.in_app).sum();
    let total_token: i64 = weeks.iter().map(|w| w.with_token).sum();
    let nothing = total_app == 0 && total_token == 0;
    let top = axis_top(
        weeks
            .iter()
            .map(|w| w.in_app.max(w.with_token))
            .max()
            .unwrap_or(0),
    );
    let n = weeks.len().max(1);
    let plot_w = W - LEFT - 8.0;
    let plot_h = H - TOP - BOTTOM;
    let base = TOP + plot_h;
    let slot = plot_w / as_length(i64::try_from(n).unwrap_or(1));
    // Two columns and the 2 between them, never wider than 24 each.
    let bar = ((slot - 8.0) / 2.0).clamp(1.5, 24.0);
    let every = if n <= 14 { 1 } else { n.div_ceil(13) };
    let hovered: RwSignal<Option<usize>> = RwSignal::new(None);
    let summary =
        format!("{total_app} actions in the app and {total_token} with a token in this window.");
    let words: Vec<String> = weeks.iter().map(week_words).collect();
    let readout = {
        let summary = summary.clone();
        move || {
            hovered
                .get()
                .and_then(|i| words.get(i).cloned())
                .unwrap_or_else(|| summary.clone())
        }
    };
    let ticks = [0, top / 2, top];
    view! {
        <section class="space-y-2" data-testid="usage-weeks">
            <h2 class=SECTION_H>"You and the agent"</h2>
            <p class=SECTION_NOTE>
                "Actions each week, done in the app and with an API token. \
                 Token actions are counted since version 4.3.0: earlier weeks show none."
            </p>
            {if nothing {
                view! {
                    <p class="text-sm text-stone-500 dark:text-stone-400" data-testid="usage-weeks-empty">
                        "No actions counted in this window."
                    </p>
                }.into_any()
            } else {
                view! {
                    {legend()}
                    <div class="overflow-x-auto" node_ref=opens_at_the_newest()>
                        <svg
                            viewBox=format!("0 0 {W} {H}")
                            class="w-full min-w-[560px]"
                            role="group"
                            aria-label=summary.clone()
                        >
                            {ticks
                                .into_iter()
                                .enumerate()
                                .filter(|(i, t)| *i == 0 || *t > 0)
                                .map(|(_, t)| {
                                    let y = base - plot_h * as_length(t) / as_length(top);
                                    view! {
                                        <line
                                            x1=LEFT.to_string() x2=(W - 8.0).to_string()
                                            y1=format!("{y:.1}") y2=format!("{y:.1}")
                                            class="stroke-stone-200 dark:stroke-stone-800"
                                            style="stroke-width:1"
                                        />
                                        <text
                                            x=(LEFT - 6.0).to_string() y=format!("{:.1}", y + 3.5)
                                            class="fill-stone-500 dark:fill-stone-400"
                                            style="font-size:11px;text-anchor:end"
                                        >{t}</text>
                                    }
                                })
                                .collect_view()}
                            {weeks
                                .into_iter()
                                .enumerate()
                                .map(|(i, w)| {
                                    let x0 = LEFT + slot * as_length(i64::try_from(i).unwrap_or(0));
                                    let mid = x0 + slot / 2.0;
                                    let h = |v: i64| {
                                        if v <= 0 { 0.0 } else { (plot_h * as_length(v) / as_length(top)).max(1.5) }
                                    };
                                    let (ha, ht) = (h(w.in_app), h(w.with_token));
                                    let said = week_words(&w);
                                    view! {
                                        <g
                                            tabindex="0"
                                            role="img"
                                            aria-label=said
                                            data-testid="usage-week"
                                            data-week=common::when::date_text(w.start)
                                            class="outline-none"
                                            on:mouseenter=move |_| hovered.set(Some(i))
                                            on:mouseleave=move |_| hovered.set(None)
                                            on:focus=move |_| hovered.set(Some(i))
                                            on:blur=move |_| hovered.set(None)
                                        >
                                            <title>{said.clone()}</title>
                                            // The whole slot is the target, not the columns.
                                            <rect
                                                x=format!("{x0:.1}") y=TOP.to_string()
                                                width=format!("{slot:.1}") height=format!("{plot_h:.1}")
                                                class=move || if hovered.get() == Some(i) {
                                                    "fill-stone-100 dark:fill-stone-800"
                                                } else {
                                                    "fill-transparent"
                                                }
                                            />
                                            {(ha > 0.0).then(|| view! {
                                                <path d=column_path(mid - 1.0 - bar, base, bar, ha) class=APP_FILL />
                                            })}
                                            {(ht > 0.0).then(|| view! {
                                                <path d=column_path(mid + 1.0, base, bar, ht) class=TOKEN_FILL />
                                            })}
                                            {(i % every == 0).then(|| view! {
                                                <text
                                                    x=format!("{mid:.1}") y=(H - 6.0).to_string()
                                                    class="fill-stone-500 dark:fill-stone-400"
                                                    style="font-size:11px;text-anchor:middle"
                                                >{short_day(w.start)}</text>
                                            })}
                                        </g>
                                    }
                                })
                                .collect_view()}
                        </svg>
                    </div>
                    <p class="text-xs text-stone-600 dark:text-stone-300 tabular-nums" data-testid="usage-weeks-readout" aria-live="polite">
                        {readout}
                    </p>
                }.into_any()
            }}
        </section>
    }
}

fn day_words(d: &RhythmDay) -> String {
    let who = match (d.app, d.token) {
        (true, true) => "the app and a token",
        (true, false) => "the app",
        (false, true) => "a token",
        (false, false) => "not used",
    };
    format!("{}: {who}", d.day.strf("%a %-d %b"))
}

/// One row's name and count, beside the strip (outside its scroll box, so
/// it stays in view however far the days are scrolled).
fn rhythm_label(
    days: &[RhythmDay],
    name: &'static str,
    fill: &'static str,
    used: fn(&RhythmDay) -> bool,
) -> impl IntoView + use<> {
    let count = days.iter().filter(|d| used(d)).count();
    view! {
        <div
            class="h-4 flex items-center gap-1.5 text-xs text-stone-600 dark:text-stone-300 whitespace-nowrap"
            data-testid="usage-rhythm-row"
            data-row=name
        >
            <span class=format!("inline-block w-2.5 h-2.5 rounded-sm {fill}") aria-hidden="true"></span>
            <span>{name}</span>
            <span class="tabular-nums text-stone-500 dark:text-stone-400">
                {format!("{count} of {} days", days.len())}
            </span>
        </div>
    }
}

/// One row of the strip: a cell per day, filled where `used` says so.
fn rhythm_cells(
    days: &[RhythmDay],
    name: &'static str,
    fill: &'static str,
    used: fn(&RhythmDay) -> bool,
) -> impl IntoView + use<> {
    view! {
        <div class="flex items-center h-4 w-max" data-testid="usage-rhythm-cells" data-row=name>
            {days
                .iter()
                .map(|d| {
                    let on = used(d);
                    let gap = if is_monday(d.day) { "ml-1.5" } else { "ml-px" };
                    let tone = if on { fill } else { "bg-stone-200 dark:bg-stone-800" };
                    view! {
                        <span
                            class=format!("inline-block shrink-0 w-1.5 h-4 rounded-[1px] {gap} {tone}")
                            title=day_words(d)
                            data-used=on.to_string()
                        ></span>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// The days the installation was used, by a person and by a token.
fn rhythm_strip(days: Vec<RhythmDay>, window: i32) -> impl IntoView {
    let note = if window > RHYTHM_DAYS {
        format!("The last {RHYTHM_DAYS} days, a mark for each day of use. Weeks are set apart.")
    } else {
        "A mark for each day of use. Weeks are set apart.".to_string()
    };
    let span = match (days.first(), days.last()) {
        (Some(a), Some(b)) => format!("{} to {}", short_day(a.day), short_day(b.day)),
        _ => String::new(),
    };
    view! {
        <section class="space-y-2" data-testid="usage-rhythm">
            <h2 class=SECTION_H>"Rhythm"</h2>
            <p class=SECTION_NOTE>{note}" "{span}</p>
            <div class="flex items-start gap-3">
                <div class="shrink-0 space-y-1">
                    {rhythm_label(&days, "In the app", APP_BG, |d| d.app)}
                    {rhythm_label(&days, "With a token", TOKEN_BG, |d| d.token)}
                </div>
                // The cells are a picture of what the two lines beside them say.
                <div
                    class="min-w-0 overflow-x-auto space-y-1 pb-1"
                    aria-hidden="true"
                    node_ref=opens_at_the_newest()
                >
                    {rhythm_cells(&days, "In the app", APP_BG, |d| d.app)}
                    {rhythm_cells(&days, "With a token", TOKEN_BG, |d| d.token)}
                </div>
            </div>
        </section>
    }
}

/// Every feature by purpose: how often, by whom, and when last.
fn features_table(rows: Vec<FeatureUse>, today: Date) -> impl IntoView {
    view! {
        <section class="space-y-2" data-testid="usage-features">
            <h2 class=SECTION_H>"Which features are alive"</h2>
            <p class=SECTION_NOTE>
                "A feature's pages opened and actions done. Quiet: not used in this window, or not for 30 days."
            </p>
            <div class="overflow-x-auto">
                <table class="w-full text-sm">
                    <thead>
                        <tr class="text-left text-xs text-stone-500 dark:text-stone-400">
                            <th scope="col" class="py-1 pr-3 font-medium">"Feature"</th>
                            <th scope="col" class="py-1 pr-3 font-medium text-right">"In the app"</th>
                            <th scope="col" class="py-1 pr-3 font-medium text-right">"With a token"</th>
                            <th scope="col" class="py-1 pr-3 font-medium text-right">"Days used"</th>
                            <th scope="col" class="py-1 font-medium">"Last used"</th>
                        </tr>
                    </thead>
                    {Purpose::ALL
                        .into_iter()
                        .map(|purpose| {
                            let of_it: Vec<FeatureUse> = rows
                                .iter()
                                .filter(|u| u.feature.purpose == purpose)
                                .copied()
                                .collect();
                            view! {
                                <tbody class="divide-y divide-stone-100 dark:divide-stone-800">
                                    <tr>
                                        <th
                                            scope="colgroup" colspan="5"
                                            class="pt-3 pb-1 text-left text-xs font-semibold uppercase tracking-wide text-stone-500 dark:text-stone-400"
                                        >{purpose.heading()}</th>
                                    </tr>
                                    {of_it
                                        .into_iter()
                                        .map(|u| {
                                            let quiet = u.is_quiet(today);
                                            view! {
                                                <tr
                                                    data-testid="feature-row"
                                                    data-feature=u.feature.name
                                                    data-quiet=quiet.to_string()
                                                >
                                                    <th
                                                        scope="row"
                                                        class=if u.last_used.is_some() {
                                                            "py-1 pr-3 font-normal text-left text-stone-800 dark:text-stone-200"
                                                        } else {
                                                            // Never used in the window: said in words too.
                                                            "py-1 pr-3 font-normal text-left text-stone-500 dark:text-stone-400"
                                                        }
                                                    >
                                                        {u.feature.name}
                                                    </th>
                                                    <td class="py-1 pr-3 text-right tabular-nums" data-testid="in-app">{u.in_app}</td>
                                                    <td class="py-1 pr-3 text-right tabular-nums" data-testid="with-token">
                                                        {token_cell(u.with_token.map(|total| Counts { total, ..Counts::default() }), |c| c.total)}
                                                    </td>
                                                    <td class="py-1 pr-3 text-right tabular-nums">{u.days_used}</td>
                                                    <td class="py-1 text-stone-600 dark:text-stone-300">
                                                        {u.last_used_words(today)}
                                                        {quiet.then(|| view! {
                                                            <span
                                                                class="ml-2 px-1.5 py-0.5 rounded-full text-[11px] font-medium \
                                                                       bg-stone-100 text-stone-600 dark:bg-stone-800 dark:text-stone-300"
                                                                data-testid="feature-quiet"
                                                            >"quiet"</span>
                                                        })}
                                                    </td>
                                                </tr>
                                            }
                                        })
                                        .collect_view()}
                                </tbody>
                            }
                        })
                        .collect_view()}
                </table>
            </div>
        </section>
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
