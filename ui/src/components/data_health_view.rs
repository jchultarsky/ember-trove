//! `/data-health` (#208): the caller's data that doesn't fit the data model
//! yet (`docs/ONTOLOGY.md`), one card per rule that has items.
//!
//! Each item links to where it lives, and each rule says how to fix it.
//! Most rules also get one-click fixes (#216, #228), which call the same
//! endpoints as the rest of the app, so the same checks apply. An admin
//! also sees each rule's count across every account (counts only, §14).

use common::data_health::{
    DataHealthReport, FilingFix, LinkRef, Ref, RefKind, RuleCount, RuleId, RuleReport, Violation,
};
use common::edge::{CreateEdgeRequest, EdgeType};
use common::id::{EdgeId, MembershipId, NodeId, TaskId};
use common::node::{NodeType, UpdateNodeRequest};
use common::project_state::ProjectState;
use common::task::UpdateTaskRequest;
use leptos::prelude::*;

use crate::api;
use crate::app::TaskRefresh;
use crate::auth::{AuthStatus, use_auth_state};
use crate::components::empty_state::EmptyState;
use crate::components::icon_button::{IconButton, IconButtonVariant};
use crate::components::node_picker::NodePicker;
use crate::components::page_header::PageHeader;
use crate::components::task_actions::{delete_tasks_with_undo, paced, paced_by};
use crate::components::task_common::task_href;
use crate::components::task_common::undo_restore_task;
use crate::components::toast::{ToastLevel, ToastState, push_toast, push_undo_toast};

/// Where an item lives in the app. A done or cancelled task sits in its
/// list's collapsed "completed" section, where `?task=` can't land, so it
/// links to the list itself.
fn ref_href(r: &Ref) -> Option<String> {
    match r.kind {
        RefKind::Node => Some(format!("/nodes/{}", r.id)),
        RefKind::Task => {
            let node = r.node_id?;
            Some(if r.closed {
                format!("/nodes/{node}")
            } else {
                task_href(r.id, node)
            })
        }
        RefKind::Person => Some(format!("/people/{}", r.id)),
    }
}

/// A one-click fix for an item (#216).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fix {
    /// Put the task on a Project (a task on a node of another kind).
    MoveToProject,
    /// Clear a project status off a non-Project.
    ClearStatus,
    /// Take the person off the non-Project.
    RemoveMembership,
    /// Delete the task: the other deliberate end for a task with no proper
    /// home (§9.3), most often a finished one.
    DeleteTask,
    /// Turn a contained Reference's home into a `references` link (#228).
    MakeReference,
    /// Turn a home that isn't allowed, or a dependency on an Area, into a
    /// `related_to` link (#228).
    LinkInstead,
    /// Remove the item's link (#228).
    RemoveLink,
    /// What a derived-from-an-Area link was meant as (S7a): the Area
    /// becomes the node's home, or the Area's source. Never `Remove`:
    /// that is [`Fix::RemoveLink`].
    File(FilingFix),
    /// Declare the state the project's label reads as (S6a).
    DeclareState(ProjectState),
    /// Declare the state the project already has: the label stays, and
    /// the item is settled (S6a).
    KeepState(ProjectState),
    /// Close what is still open under a project that is already in this
    /// closed state (S6b): the cascade's catch-up, confirmed first.
    CloseStillOpen(ProjectState),
    /// Merge the person with one they share an address with (S8c): the
    /// merge dialog, which shows what it does first.
    Merge,
    /// Make a body's plain-text vault names real references (#417): an
    /// ordinary save of the converted body, at the version just read.
    ConvertVault,
}

/// Read the node, convert its plain-text vault names
/// (`common::vault::convert`) and save the body at the version read: a
/// change made meanwhile is a 412, said, and nothing is written over it.
/// The save is the editor's own route, so the old text stays in Versions.
async fn convert_vault_names(node: NodeId) -> Result<String, String> {
    let current = api::fetch_node(node)
        .await
        .map_err(|e| format!("Couldn't read the node: {e}"))?;
    let body = current.body.unwrap_or_default();
    // The reader's own registry: the body is theirs (Data health lists
    // only the reader's own), and the server listed it by the same words.
    let own = crate::vault::own_untracked();
    let converted = common::vault::convert(&body, &common::vault::Registry::new(&own));
    if converted == body {
        return Ok("Nothing left to convert".to_string());
    }
    let req = UpdateNodeRequest {
        title: None,
        body: Some(converted),
        metadata: None,
        status: None,
        project_status: None,
        expected_updated_at: Some(current.updated_at),
    };
    api::update_node(node, &req)
        .await
        .map(|_| "Converted to vault references".to_string())
        .map_err(|e| format!("Couldn't convert: {e}"))
}

/// The words on a state fix's button, and what its toast says.
fn state_fix_words(fix: Fix) -> Option<(ProjectState, &'static str, &'static str)> {
    match fix {
        Fix::DeclareState(state) => Some(match state {
            ProjectState::Active => (state, "Make active", "Active"),
            ProjectState::Parked => (state, "Park", "Parked"),
            ProjectState::Complete => (state, "Mark complete", "Complete"),
            ProjectState::Cancelled => (state, "Mark cancelled", "Cancelled"),
        }),
        Fix::KeepState(state) => Some(match state {
            ProjectState::Active => (state, "Keep active", "Kept active"),
            ProjectState::Parked => (state, "Keep parked", "Kept parked"),
            ProjectState::Complete => (state, "Keep complete", "Kept complete"),
            ProjectState::Cancelled => (state, "Keep cancelled", "Kept cancelled"),
        }),
        _ => None,
    }
}

/// "complete, with 2 tasks and 1 sub-project still open".
fn still_open_words(s: &common::data_health::StillOpenRef) -> String {
    let count = |n: u32, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let open: Vec<String> = [
        count(s.tasks, "task", "tasks"),
        count(s.sub_projects, "sub-project", "sub-projects"),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!(
        "{}, with {} still open",
        s.state.label().to_lowercase(),
        open.join(" and ")
    )
}

/// The fixes an item offers, in button order. Removing a membership needs
/// the node's owner (the API's rule), so it's offered only to them.
fn fixes_for(rule: RuleId, v: &Violation) -> Vec<Fix> {
    match rule {
        RuleId::TaskOnNonProject if v.subject.kind == RefKind::Task => {
            vec![Fix::MoveToProject, Fix::DeleteTask]
        }
        RuleId::StatusOnNonProject => vec![Fix::ClearStatus],
        RuleId::VaultReferenceConvertible if v.subject.kind == RefKind::Node => {
            vec![Fix::ConvertVault]
        }
        // What the label reads as, then what the project is (S6a). Either
        // is a declaration, which settles the item.
        RuleId::LabelReadsAsAnotherState => v.label_reading.as_ref().map_or_else(Vec::new, |r| {
            vec![Fix::DeclareState(r.reads_as), Fix::KeepState(r.state)]
        }),
        // Close what is still open (only when the reader could close any
        // of it: otherwise the button would do nothing), or re-open the
        // project (S6b).
        RuleId::OpenUnderClosedProject => v.still_open.as_ref().map_or_else(Vec::new, |s| {
            let mut fixes = Vec::new();
            if s.can_close {
                fixes.push(Fix::CloseStillOpen(s.state));
            }
            fixes.push(Fix::DeclareState(ProjectState::Active));
            fixes
        }),
        // Needs the membership, the reader's ownership of the node, and the
        // node itself (the call names it).
        RuleId::MembershipOnNonProject
            if v.membership.as_ref().is_some_and(|m| m.node_owned) && !v.related.is_empty() =>
        {
            vec![Fix::RemoveMembership]
        }
        // One bad link each (#228). Offered by the API's own rules
        // (`LinkRef`), judged by ownership.
        RuleId::ContainedReference | RuleId::ContainmentNotAllowed | RuleId::DependsOnArea => {
            let Some(link) = v.links.first() else {
                return Vec::new();
            };
            let (convert, to) = if rule == RuleId::ContainedReference {
                (Fix::MakeReference, EdgeType::References)
            } else {
                (Fix::LinkInstead, EdgeType::RelatedTo)
            };
            let mut fixes = Vec::new();
            if link.convertible_to(&to) {
                fixes.push(convert);
            }
            if link.removable() {
                fixes.push(Fix::RemoveLink);
            }
            fixes
        }
        // A node filed under an Area with "derived from" (S7a): what the
        // link was meant as, when the reader may do it, then plain removal
        // for whoever would rather drop it.
        RuleId::DerivedFromArea => {
            let Some(link) = v.links.first() else {
                return Vec::new();
            };
            let mut fixes = Vec::new();
            if let Some(job) = filing_job(v)
                && job.fix != FilingFix::Remove
            {
                fixes.push(Fix::File(job.fix));
            }
            if link.removable() {
                fixes.push(Fix::RemoveLink);
            }
            fixes
        }
        // Two of the reader's own people with one address (S8c). Both
        // are theirs, or the report would not name them.
        RuleId::SharedEmail
            if v.subject.kind == RefKind::Person
                && v.related.iter().any(|r| r.kind == RefKind::Person) =>
        {
            vec![Fix::Merge]
        }
        _ => Vec::new(),
    }
}

/// One derived-from-an-Area link and the fix that fits it (S7a).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FilingJob {
    fix: FilingFix,
    link: uuid::Uuid,
    /// The node that was filed (the link's source).
    node: uuid::Uuid,
    /// The Area it was filed under (the link's target).
    area: uuid::Uuid,
}

impl FilingJob {
    /// How many requests [`apply_filing`] makes for it: "Fix all" keeps
    /// its pace per request, and making a home is two.
    fn requests(self) -> usize {
        match self.fix {
            FilingFix::MakeHome => 2,
            FilingFix::LinkAsSource | FilingFix::Remove => 1,
        }
    }
}

/// The fix that fits an item (`FiledRef::fix`), when the reader may apply
/// it (`LinkRef::filing_fix_allowed`: the calls it makes would pass).
fn filing_job(v: &Violation) -> Option<FilingJob> {
    let link = v.links.first()?;
    let fix = v.filed.as_ref()?.fix();
    link.filing_fix_allowed(fix).then_some(FilingJob {
        fix,
        link: link.id,
        node: link.source,
        area: link.target,
    })
}

/// What "Fix all" does on the derived-from-an-Area card: for every listed
/// link the reader may fix, the fix that fits it.
///
/// A node has one home. One filed under two Areas is offered each as its
/// home, item by item, and which it should be is the reader's to say:
/// "Fix all" makes the first listed its home and leaves the others on
/// the card, where they then read as "has a home" and offer removal. It
/// never picks a home by the order of a list and removes the rest.
fn filing_jobs(report: &RuleReport) -> Vec<FilingJob> {
    if report.rule != RuleId::DerivedFromArea {
        return Vec::new();
    }
    let mut homed = std::collections::HashSet::new();
    report
        .items
        .iter()
        .filter_map(filing_job)
        .filter(|job| job.fix != FilingFix::MakeHome || homed.insert(job.node))
        .collect()
}

/// "Fix all" asks first, and says how many of each fix it will apply:
/// making an Area the home of thirty Projects moves thirty cards on the
/// dashboard.
fn filing_question(jobs: &[FilingJob], capped: bool) -> String {
    let count = |fix: FilingFix| jobs.iter().filter(|j| j.fix == fix).count();
    let parts: Vec<String> = [
        (
            count(FilingFix::MakeHome),
            "make its Area the home of 1 node",
            "make their Area the home of {n} nodes",
        ),
        (
            count(FilingFix::LinkAsSource),
            "link 1 Reference as a source of its Area",
            "link {n} References as sources of their Area",
        ),
        (
            count(FilingFix::Remove),
            "remove 1 link from a node that has a home already",
            "remove {n} links from nodes that have a home already",
        ),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| {
        if n == 1 {
            one.to_string()
        } else {
            many.replace("{n}", &n.to_string())
        }
    })
    .collect();
    let all = match parts.as_slice() {
        [] => return String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third, ..] => format!("{first}, {second} and {third}"),
    };
    let mut question = all;
    if let Some(first) = question.get(..1) {
        question.replace_range(..1, &first.to_uppercase());
    }
    if capped {
        format!("{question}, of the ones shown?")
    } else {
        format!("{question}?")
    }
}

/// Applies one filing fix, through the routes the rest of the app uses.
///
/// Making a home is two writes: the copy first, the original second. The
/// home is added with `POST /edges`, never the home route: that one
/// replaces a home, and a node that was given one since this report was
/// read must keep it (the API refuses the second home). A failure in
/// between leaves the node with both links, never with neither.
async fn apply_filing(job: FilingJob) -> Result<(), crate::error::UiError> {
    match job.fix {
        FilingFix::MakeHome => {
            api::create_edge(&CreateEdgeRequest {
                source_id: NodeId(job.area),
                target_id: NodeId(job.node),
                edge_type: EdgeType::Contains,
                label: None,
            })
            .await?;
            api::delete_edge(EdgeId(job.link)).await
        }
        FilingFix::LinkAsSource => api::convert_edge(job.link, EdgeType::References, true).await,
        FilingFix::Remove => api::delete_edge(EdgeId(job.link)).await,
    }
}

/// The button's glyph for a filing fix.
fn filing_fix_icon(fix: FilingFix) -> &'static str {
    match fix {
        FilingFix::MakeHome => "home",
        FilingFix::LinkAsSource => "menu_book",
        FilingFix::Remove => "link_off",
    }
}

/// What a fix's convert turns its link into.
fn convert_target(fix: Fix) -> Option<EdgeType> {
    match fix {
        Fix::MakeReference => Some(EdgeType::References),
        Fix::LinkInstead => Some(EdgeType::RelatedTo),
        _ => None,
    }
}

/// The links a contained-Reference card's "Convert all" turns into
/// `references` links: every listed one the reader may convert.
fn convertible_references(report: &RuleReport) -> Vec<uuid::Uuid> {
    if report.rule != RuleId::ContainedReference {
        return Vec::new();
    }
    report
        .items
        .iter()
        .filter_map(|v| v.links.first())
        .filter(|l| l.convertible_to(&EdgeType::References))
        .map(|l| l.id)
        .collect()
}

/// A loop's links as "A → B", named from the item's own nodes: the subject
/// and the related ones are exactly the loop's members.
fn hop_label(v: &Violation, link: &LinkRef) -> String {
    let name = |id: uuid::Uuid| {
        std::iter::once(&v.subject)
            .chain(&v.related)
            .find(|r| r.id == id)
            .map_or("\u{2026}", |r| r.label.as_str())
            .to_string()
    };
    format!("{} \u{2192} {}", name(link.source), name(link.target))
}

fn is_loop(rule: RuleId) -> bool {
    matches!(
        rule,
        RuleId::ContainsCycle | RuleId::DependsOnCycle | RuleId::DerivedFromCycle
    )
}

/// The finished tasks (done or cancelled) a task card lists: what its
/// "Delete finished" button deletes.
fn finished_tasks(report: &RuleReport) -> Vec<TaskId> {
    if report.rule != RuleId::TaskOnNonProject {
        return Vec::new();
    }
    report
        .items
        .iter()
        .filter(|v| v.subject.kind == RefKind::Task && v.subject.closed)
        .map(|v| TaskId(v.subject.id))
        .collect()
}

/// "showing 200 of 341" when a rule has more items than it lists.
fn shown_of(report: &RuleReport) -> Option<String> {
    let shown = report.items.len() as u64;
    (report.count > shown).then(|| format!("Showing {shown} of {}", report.count))
}

#[component]
pub fn DataHealthView() -> impl IntoView {
    // Reloads on the app-wide task refresh too, so a task delete (and its
    // Undo, which can outlive this page) shows here.
    let task_refresh = expect_context::<TaskRefresh>().0;
    let report = LocalResource::new(move || {
        task_refresh.track();
        api::fetch_data_health()
    });
    // After a fix, read the report again: the item leaves its card.
    let on_fixed = Callback::new(move |()| report.refetch());
    let auth = use_auth_state();
    // Memoized: auth refreshes don't remount (and refetch) the admin counts.
    let is_admin =
        Memo::new(move |_| matches!(auth.get(), AuthStatus::Authenticated(ref u) if u.is_admin()));

    view! {
        <div class="flex flex-col h-full">
            <PageHeader
                icon="checklist"
                title="Data health"
                subtitle="Data that doesn't fit the data model yet. Fix each item where it lives.".into_any()
            />
            <div class="flex-1 overflow-y-auto px-4 md:px-6 py-4 space-y-4">
                <Transition fallback=|| view! {
                    <p class="text-sm text-stone-400 animate-pulse">"Checking your data\u{2026}"</p>
                }>
                    {move || report.get().map(|result| match result {
                        Err(e) => view! {
                            <p class="text-sm text-red-600 dark:text-red-400">{format!("Couldn't load the report: {e}")}</p>
                        }.into_any(),
                        Ok(r) => report_view(r, on_fixed).into_any(),
                    })}
                </Transition>
                {move || is_admin.get().then(|| view! { <AdminCounts /> })}
            </div>
        </div>
    }
}

fn report_view(report: DataHealthReport, on_fixed: Callback<()>) -> impl IntoView {
    let with_items: Vec<RuleReport> = report.rules.into_iter().filter(|r| r.count > 0).collect();
    if with_items.is_empty() {
        return view! {
            <EmptyState
                icon="task_alt"
                message="Everything fits the data model."
                hint="Nothing to clean up."
            />
        }
        .into_any();
    }
    view! {
        <div class="space-y-4">
            {with_items.into_iter().map(|r| rule_card(r, on_fixed)).collect_view()}
        </div>
    }
    .into_any()
}

fn rule_card(report: RuleReport, on_fixed: Callback<()>) -> impl IntoView {
    let rule = report.rule;
    let shown = shown_of(&report);
    let finished = finished_tasks(&report);
    let convertible = convertible_references(&report);
    let filing = filing_jobs(&report);
    // Only what this card lists: past the cap, the label says so.
    let capped = report.count > report.items.len() as u64;
    // One in-flight guard for the whole card: a row's Move and Delete, and
    // the card's bulk delete, never run over each other.
    let busy = RwSignal::new(false);
    view! {
        <section
            class="rounded-lg border border-stone-200 dark:border-stone-700 bg-white dark:bg-stone-900"
            data-testid=format!("data-health-{}", rule.as_str())
            aria-labelledby=format!("dh-{}", rule.as_str())
        >
            <header class="px-4 py-3 border-b border-stone-100 dark:border-stone-800">
                <div class="flex items-baseline justify-between gap-3">
                    <h2 id=format!("dh-{}", rule.as_str())
                        class="text-sm font-semibold text-stone-800 dark:text-stone-200">
                        {rule.title()}
                    </h2>
                    <span class="text-xs font-medium tabular-nums text-stone-500 dark:text-stone-400">
                        {report.count}
                    </span>
                </div>
                {(!finished.is_empty()).then(|| view! {
                    <DeleteFinished tasks=finished capped=capped busy=busy />
                })}
                {(convertible.len() > 1).then(|| view! {
                    <ConvertAll links=convertible capped=capped busy=busy on_fixed=on_fixed />
                })}
                {(filing.len() > 1).then(|| view! {
                    <FixAllFiled jobs=filing capped=capped busy=busy on_fixed=on_fixed />
                })}
                <p class="mt-1 text-xs text-stone-600 dark:text-stone-400">
                    {rule.explanation()}
                    <span class="text-stone-400 dark:text-stone-500">{format!(" ({})", rule.section())}</span>
                </p>
                <p class="mt-1 text-xs text-stone-500 dark:text-stone-400">
                    <span class="font-medium">"To fix: "</span>{rule.fix_hint()}
                </p>
            </header>
            <ul class="divide-y divide-stone-100 dark:divide-stone-800">
                {report.items.into_iter().map(|v| {
                    let more = v.more;
                    let fixes = fixes_for(rule, &v);
                    let hops = is_loop(rule).then(|| {
                        let item = v.clone();
                        view! { <LoopLinks item=item busy=busy on_fixed=on_fixed /> }
                    });
                    let fix = (!fixes.is_empty()).then(|| {
                        let item = v.clone();
                        view! {
                            <span class="ml-auto inline-flex flex-wrap items-center justify-end gap-1">
                                {fixes.into_iter().map(|fix| view! {
                                    <FixControl fix=fix item=item.clone() busy=busy on_fixed=on_fixed />
                                }).collect_view()}
                            </span>
                        }
                    });
                    view! {
                        <li class="px-4 py-2 text-sm flex flex-wrap items-center gap-x-2 gap-y-1"
                            data-testid="data-health-item">
                            <RefLink r=v.subject />
                            // Its own label and what it reads as (S6a).
                            {v.label_reading.clone().map(|r| view! {
                                <span class="text-xs text-stone-500 dark:text-stone-400"
                                    data-testid="label-reading">
                                    {format!(
                                        "\u{201c}{}\u{201d} reads as {}; the project is {}",
                                        r.label,
                                        r.reads_as.label().to_lowercase(),
                                        r.state.label().to_lowercase(),
                                    )}
                                </span>
                            })}
                            // What a vault-reference item found (#417): the
                            // reasons, or the text that would be converted.
                            {(!v.vault.is_empty()).then(|| view! {
                                <span class="text-xs text-stone-500 dark:text-stone-400 break-all"
                                    data-testid="vault-found">
                                    {v.vault.join(" \u{00b7} ")}
                                </span>
                            })}
                            // What is still open under it (S6b).
                            {v.still_open.map(|s| view! {
                                <span class="text-xs text-stone-500 dark:text-stone-400"
                                    data-testid="still-open">
                                    {still_open_words(&s)}
                                </span>
                            })}
                            {(!v.related.is_empty()).then(|| view! {
                                <span class="text-stone-400 dark:text-stone-500" aria-hidden="true">"\u{2192}"</span>
                            })}
                            {v.related.into_iter().map(|r| view! { <RefLink r=r /> }).collect_view()}
                            {(more > 0).then(|| view! {
                                <span class="text-xs text-stone-400">{format!("+{more} more")}</span>
                            })}
                            {fix}
                            {hops}
                        </li>
                    }
                }).collect_view()}
            </ul>
            {shown.map(|s| view! {
                <p class="px-4 py-2 text-xs text-stone-400 dark:text-stone-500">{s}</p>
            })}
        </section>
    }
}

const FIX_BUTTON: &str = "inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs \
    text-stone-600 dark:text-stone-300 border border-stone-200 dark:border-stone-700 \
    hover:bg-stone-100 dark:hover:bg-stone-800 disabled:opacity-40 aria-disabled:opacity-40";

/// `aria-disabled` for a fix that may open the cascade's confirmation:
/// the button stays focusable while busy (its click is ignored), so the
/// dialog can give the keyboard back to it. A `disabled` button can't
/// take focus.
fn aria_busy(busy: RwSignal<bool>) -> impl Fn() -> &'static str {
    move || if busy.get() { "true" } else { "false" }
}

/// An inline "are you sure?" for a fix: the question, the commit button,
/// and Cancel. Worded for what the action does, not a generic delete.
///
/// It replaces the button that opened it, which had the keyboard. So it
/// takes the keyboard itself, on Cancel (the harmless one of the two),
/// and Escape cancels. Giving the keyboard back afterwards is its
/// caller's: only the caller knows what comes back in its place.
#[component]
pub(crate) fn InlineConfirm(
    question: String,
    commit: &'static str,
    on_confirm: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let cancel_ref = NodeRef::<leptos::html::Button>::new();
    // Tracked in an effect, not a frame callback (`.claude/rules/leptos.md`).
    Effect::new(move |_| {
        if let Some(el) = cancel_ref.get() {
            let _ = el.focus();
        }
    });
    view! {
        <span class="inline-flex flex-wrap items-center gap-2 text-xs" role="group"
            aria-label=format!("Confirm {}", commit.to_lowercase())
            on:keydown=move |ev| {
                if ev.key() == "Escape" {
                    // Its own Escape: the window's dispatcher must not
                    // act on it too.
                    ev.stop_propagation();
                    ev.prevent_default();
                    on_cancel.run(());
                }
            }>
            <span class="text-stone-600 dark:text-stone-300">{question}</span>
            <button type="button" class=FIX_BUTTON on:click=move |_| on_confirm.run(())>{commit}</button>
            <button type="button" node_ref=cancel_ref
                class="text-stone-500 hover:text-stone-700 dark:hover:text-stone-300"
                on:click=move |_| on_cancel.run(())>
                "Cancel"
            </button>
        </span>
    }
}

/// An item's one-click fix. Each calls an existing endpoint (task PATCH or
/// DELETE, node PUT, membership DELETE), so the API's own checks apply.
///
/// `busy` is the card's: on success it stays set, because the report then
/// reloads and the item leaves its card, and until then a second action
/// would only repeat or contradict the first. Everything after an `.await`
/// uses `try_` access: the page may be gone by then (`.claude/rules/leptos.md`).
#[component]
fn FixControl(
    fix: Fix,
    item: Violation,
    busy: RwSignal<bool>,
    on_fixed: Callback<()>,
) -> impl IntoView {
    let finish = move |result: Result<String, String>| match result {
        Ok(done) => {
            push_toast(ToastLevel::Success, done);
            on_fixed.try_run(());
        }
        Err(e) => {
            busy.try_set(false);
            push_toast(ToastLevel::Error, e);
        }
    };
    match fix {
        Fix::MoveToProject => {
            let picking = RwSignal::new(false);
            let target = RwSignal::new(None::<(NodeId, String)>);
            let task = TaskId(item.subject.id);
            let commit = move || {
                if busy.get_untracked() {
                    return;
                }
                let Some((dest, title)) = target.get_untracked() else {
                    return;
                };
                busy.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    let req = UpdateTaskRequest {
                        node_id: Some(Some(dest)),
                        ..Default::default()
                    };
                    finish(
                        api::update_task(task, &req)
                            .await
                            .map(|_| format!("Moved to {title}"))
                            // A refusal reads as the API's own sentence
                            // (#351: a task only its Project's owner moves
                            // to another person's Project).
                            .map_err(|e| {
                                e.explained()
                                    .unwrap_or_else(|| format!("Couldn't move: {e}"))
                            }),
                    );
                });
            };
            view! {
                {move || if picking.get() {
                    view! {
                        <div class="w-full sm:w-80 flex items-start gap-1">
                            <div class="flex-1 min-w-0">
                                <NodePicker
                                    selected=target
                                    placeholder="Move to a Project\u{2026}"
                                    autofocus=true
                                    only_type=NodeType::Project
                                    on_commit=Callback::new(move |()| commit())
                                />
                            </div>
                            <IconButton
                                icon="close"
                                label="Cancel"
                                disabled=Signal::derive(move || busy.get())
                                on_click=Callback::new(move |()| {
                                    picking.set(false);
                                    target.set(None);
                                })
                            />
                        </div>
                    }.into_any()
                } else {
                    view! {
                        <button type="button" class=FIX_BUTTON disabled=move || busy.get()
                            on:click=move |_| picking.set(true)>
                            <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"arrow_forward"</span>
                            "Move to a Project\u{2026}"
                        </button>
                    }.into_any()
                }}
            }
            .into_any()
        }
        Fix::DeclareState(_) | Fix::KeepState(_) => {
            let Some((state, label, done)) = state_fix_words(fix) else {
                return ().into_any();
            };
            let node = NodeId(item.subject.id);
            // Through the one write for a state: closing a project that
            // has something under it asks first (S6b). It says its own
            // failures, so only the lock is put back here.
            let declare = move |_| {
                if busy.get_untracked() {
                    return;
                }
                busy.set(true);
                crate::components::project_state::declare_without_note(
                    node,
                    state,
                    move |_| finish(Ok(done.to_string())),
                    move || {
                        busy.try_set(false);
                    },
                );
            };
            view! {
                <button type="button" class=FIX_BUTTON aria-disabled=aria_busy(busy) on:click=declare
                    data-testid=format!("fix-state-{}", state.as_str())>
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">
                        {crate::components::project_state::project_state_icon(state)}
                    </span>
                    {label}
                </button>
            }
            .into_any()
        }
        Fix::CloseStillOpen(state) => {
            let node = NodeId(item.subject.id);
            let close = move |_| {
                if busy.get_untracked() {
                    return;
                }
                busy.set(true);
                crate::components::project_state::ask_to_close(
                    node,
                    state,
                    move |_| finish(Ok("Closed".to_string())),
                    // Out of date (closed elsewhere, or the project was
                    // re-opened): the report reads again, as after a fix.
                    move |why| {
                        if why == crate::components::modals::cascade_confirm::NotClosed::NothingLeft
                        {
                            on_fixed.try_run(());
                        } else {
                            busy.try_set(false);
                        }
                    },
                );
            };
            view! {
                <button type="button" class=FIX_BUTTON aria-disabled=aria_busy(busy) on:click=close
                    data-testid="fix-close-still-open">
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">
                        {crate::components::project_state::project_state_icon(state)}
                    </span>
                    "Close them\u{2026}"
                </button>
            }
            .into_any()
        }
        Fix::Merge => {
            use crate::components::modals::merge_people::{self, MergeAsk};
            let kept = common::id::PersonId(item.subject.id);
            let among: Vec<(common::id::PersonId, String)> = item
                .related
                .iter()
                .filter(|r| r.kind == RefKind::Person)
                .map(|r| (common::id::PersonId(r.id), r.label.clone()))
                .collect();
            let merge = move |_| {
                if busy.get_untracked() {
                    return;
                }
                // With one other, the dialog opens on the plan; with
                // more, it asks which of them first.
                let other = match among.as_slice() {
                    [(only, _)] => Some(*only),
                    _ => None,
                };
                let opened = merge_people::ask(MergeAsk {
                    kept,
                    other,
                    among: among.clone(),
                    asked_on: crate::components::modals::cascade_confirm::current_path(),
                    // The dialog says "Merged."; the report reads again.
                    on_merged: std::sync::Arc::new(move |_| {
                        on_fixed.try_run(());
                    }),
                    on_back: std::sync::Arc::new(move || {
                        busy.try_set(false);
                    }),
                });
                if opened {
                    busy.set(true);
                }
            };
            view! {
                <button type="button" class=FIX_BUTTON aria-disabled=aria_busy(busy) on:click=merge
                    data-testid="fix-merge-people">
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"merge"</span>
                    "Merge\u{2026}"
                </button>
            }
            .into_any()
        }
        Fix::ClearStatus => {
            let node = NodeId(item.subject.id);
            let clear = move |_| {
                busy.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    let req = UpdateNodeRequest {
                        title: None,
                        body: None,
                        metadata: None,
                        status: None,
                        project_status: Some(None),
                        expected_updated_at: None,
                    };
                    finish(
                        api::update_node(node, &req)
                            .await
                            .map(|_| "Status cleared".to_string())
                            .map_err(|e| format!("Couldn't clear: {e}")),
                    );
                });
            };
            view! {
                <button type="button" class=FIX_BUTTON disabled=move || busy.get() on:click=clear>
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"close"</span>
                    "Clear status"
                </button>
            }
            .into_any()
        }
        Fix::ConvertVault => {
            let node = NodeId(item.subject.id);
            let convert = move |_| {
                if busy.get_untracked() {
                    return;
                }
                busy.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    finish(convert_vault_names(node).await);
                });
            };
            view! {
                <button type="button" class=FIX_BUTTON disabled=move || busy.get() on:click=convert>
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"lock"</span>
                    "Convert"
                </button>
            }
            .into_any()
        }
        Fix::DeleteTask => {
            let task_refresh = expect_context::<TaskRefresh>().0;
            let toast_state = use_context::<ToastState>();
            let confirming = RwSignal::new(false);
            let task = TaskId(item.subject.id);
            let question = format!("Delete \u{201c}{}\u{201d}?", item.subject.label);
            let delete = Callback::new(move |()| {
                confirming.set(false);
                busy.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    match api::delete_task(task).await {
                        Ok(()) => {
                            // Soft-deleted. The Undo bumps the app-wide task
                            // refresh, so it works even after leaving the page.
                            push_undo_toast(
                                "Task deleted",
                                undo_restore_task(task, task_refresh, toast_state),
                            );
                            task_refresh.try_update(|n| *n += 1);
                        }
                        Err(e) => {
                            busy.try_set(false);
                            push_toast(ToastLevel::Error, format!("Couldn't delete: {e}"));
                        }
                    }
                });
            });
            view! {
                {move || if confirming.get() {
                    view! {
                        <InlineConfirm question=question.clone() commit="Delete"
                            on_confirm=delete
                            on_cancel=Callback::new(move |()| confirming.set(false)) />
                    }.into_any()
                } else {
                    // A row action: icon only (`.claude/rules/leptos.md`).
                    view! {
                        <IconButton icon="delete" label="Delete task"
                            variant=IconButtonVariant::Danger
                            disabled=Signal::derive(move || busy.get())
                            on_click=Callback::new(move |()| confirming.set(true)) />
                    }.into_any()
                }}
            }
            .into_any()
        }
        Fix::MakeReference | Fix::LinkInstead => {
            let (Some(link), Some(to)) = (item.links.first().cloned(), convert_target(fix)) else {
                return ().into_any();
            };
            let (icon, label, done) = if fix == Fix::MakeReference {
                (
                    "menu_book",
                    "Make it a reference link",
                    "Now a reference link",
                )
            } else {
                ("link", "Link instead", "Now a related link")
            };
            let convert = move |_| {
                busy.set(true);
                let to = to.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    finish(
                        api::convert_edge(link.id, to, false)
                            .await
                            .map(|()| done.to_string())
                            .map_err(|e| format!("Couldn't change the link: {e}")),
                    );
                });
            };
            view! {
                <button type="button" class=FIX_BUTTON disabled=move || busy.get() on:click=convert>
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">{icon}</span>
                    {label}
                </button>
            }
            .into_any()
        }
        Fix::File(fix) => {
            let Some(job) = filing_job(&item).filter(|j| j.fix == fix) else {
                return ().into_any();
            };
            let done = match fix {
                FilingFix::MakeHome => "The Area is its home now",
                FilingFix::LinkAsSource => "Now a source of the Area",
                FilingFix::Remove => "Link removed",
            };
            let apply = move |_| {
                if busy.get_untracked() {
                    return;
                }
                busy.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    match apply_filing(job).await {
                        Ok(()) => finish(Ok(done.to_string())),
                        // Making a home is two writes, and the first may
                        // have gone through: read the report again, so
                        // the card shows what is true now (the node has a
                        // home; its old link offers removal).
                        Err(e) => {
                            push_toast(
                                ToastLevel::Error,
                                format!("Couldn\u{2019}t change the link: {e}"),
                            );
                            on_fixed.try_run(());
                        }
                    }
                });
            };
            view! {
                <button type="button" class=FIX_BUTTON disabled=move || busy.get() on:click=apply
                    data-testid="fix-filing">
                    <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">
                        {filing_fix_icon(fix)}
                    </span>
                    {fix.label()}
                </button>
            }
            .into_any()
        }
        Fix::RemoveLink => {
            let (Some(link), Some(other)) =
                (item.links.first().cloned(), item.related.first().cloned())
            else {
                return ().into_any();
            };
            let confirming = RwSignal::new(false);
            // Worded for the link: a home is left, a dependency dropped.
            let question = if link.edge_type == EdgeType::Contains {
                format!(
                    "Take \u{201c}{}\u{201d} out of \u{201c}{}\u{201d}?",
                    item.subject.label, other.label
                )
            } else if link.edge_type == EdgeType::DerivedFrom {
                format!(
                    "Remove the link from \u{201c}{}\u{201d} to \u{201c}{}\u{201d}?",
                    item.subject.label, other.label
                )
            } else {
                format!("Drop the dependency on \u{201c}{}\u{201d}?", other.label)
            };
            let remove = Callback::new(move |()| {
                confirming.set(false);
                busy.set(true);
                wasm_bindgen_futures::spawn_local(async move {
                    finish(
                        api::delete_edge(common::id::EdgeId(link.id))
                            .await
                            .map(|()| "Link removed".to_string())
                            .map_err(|e| format!("Couldn't remove: {e}")),
                    );
                });
            });
            view! {
                {move || if confirming.get() {
                    view! {
                        <InlineConfirm question=question.clone() commit="Remove"
                            on_confirm=remove
                            on_cancel=Callback::new(move |()| confirming.set(false)) />
                    }.into_any()
                } else {
                    view! {
                        <IconButton icon="link_off" label="Remove the link"
                            variant=IconButtonVariant::Danger
                            disabled=Signal::derive(move || busy.get())
                            on_click=Callback::new(move |()| confirming.set(true)) />
                    }.into_any()
                }}
            }
            .into_any()
        }
        Fix::RemoveMembership => {
            // `fixes_for` offers this only with a membership and a node.
            let (Some(membership), Some(node)) =
                (item.membership.clone(), item.related.first().cloned())
            else {
                return ().into_any();
            };
            let confirming = RwSignal::new(false);
            let person = item.subject.label.clone();
            // Worded for what it does: the person stays in the registry;
            // only their place on this node goes.
            let question = format!("Remove {person} from {}?", node.label);
            let remove = Callback::new(move |()| {
                confirming.set(false);
                busy.set(true);
                let person = person.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    finish(
                        api::remove_node_person(NodeId(node.id), MembershipId(membership.id))
                            .await
                            .map(|()| format!("Removed {person}"))
                            .map_err(|e| format!("Couldn't remove: {e}")),
                    );
                });
            });
            view! {
                {move || if confirming.get() {
                    view! {
                        <InlineConfirm question=question.clone() commit="Remove"
                            on_confirm=remove
                            on_cancel=Callback::new(move |()| confirming.set(false)) />
                    }.into_any()
                } else {
                    view! {
                        <button type="button" class=FIX_BUTTON disabled=move || busy.get()
                            on:click=move |_| confirming.set(true)>
                            <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"person_remove"</span>
                            "Remove\u{2026}"
                        </button>
                    }.into_any()
                }}
            }
            .into_any()
        }
    }
}

/// "Delete finished" on a task card (#220): its listed done or cancelled
/// tasks, after one confirmation, with one Undo for all of them. Shares
/// the bulk delete with the Tasks panel (`task_actions::delete_tasks_with_undo`).
#[component]
fn DeleteFinished(tasks: Vec<TaskId>, capped: bool, busy: RwSignal<bool>) -> impl IntoView {
    let task_refresh = expect_context::<TaskRefresh>().0;
    let toast_state = use_context::<ToastState>();
    let n = tasks.len();
    let confirming = RwSignal::new(false);
    let shown = if capped { " shown" } else { "" };
    let label = format!("Delete the {n} finished tasks{shown} (done or cancelled)");
    let question = format!(
        "Delete {n} finished task{} (done or cancelled){shown}? You can undo it.",
        if n == 1 { "" } else { "s" }
    );
    let tasks = StoredValue::new(tasks);
    let delete_all = Callback::new(move |()| {
        confirming.set(false);
        busy.set(true);
        delete_tasks_with_undo(tasks.get_value(), "finished", task_refresh, toast_state);
    });
    view! {
        <div class="mt-2 flex flex-wrap items-center gap-2 text-xs" data-testid="delete-finished">
            {move || if confirming.get() {
                view! {
                    <InlineConfirm question=question.clone() commit="Delete"
                        on_confirm=delete_all
                        on_cancel=Callback::new(move |()| confirming.set(false)) />
                }.into_any()
            } else {
                // A card action: icon only, like the Tasks panel's bulk delete.
                view! {
                    <IconButton icon="delete_sweep" label=label.clone()
                        variant=IconButtonVariant::Danger
                        disabled=Signal::derive(move || busy.get())
                        on_click=Callback::new(move |()| confirming.set(true)) />
                    <span class="text-stone-500 dark:text-stone-400">{format!("{n} finished")}</span>
                }.into_any()
            }}
        </div>
    }
}

/// A loop's links (#228): each hop "A → B", with a remove button on the
/// ones the reader may remove. Taking out any one breaks the loop.
#[component]
fn LoopLinks(item: Violation, busy: RwSignal<bool>, on_fixed: Callback<()>) -> impl IntoView {
    let hops: Vec<(LinkRef, String)> = item
        .links
        .iter()
        .filter(|l| l.removable())
        .map(|l| (l.clone(), hop_label(&item, l)))
        .collect();
    if hops.is_empty() {
        return ().into_any();
    }
    let confirming = RwSignal::new(None::<uuid::Uuid>);
    view! {
        <div class="w-full flex flex-wrap items-center gap-1 text-xs" data-testid="loop-links">
            <span class="text-stone-500 dark:text-stone-400">"Break the loop:"</span>
            {hops.into_iter().map(|(link, label)| {
                let id = link.id;
                let question = format!("Remove the link {label}?");
                let remove = Callback::new(move |()| {
                    confirming.set(None);
                    busy.set(true);
                    wasm_bindgen_futures::spawn_local(async move {
                        match api::delete_edge(common::id::EdgeId(id)).await {
                            Ok(()) => {
                                push_toast(ToastLevel::Success, "Link removed".to_string());
                                on_fixed.try_run(());
                            }
                            Err(e) => {
                                busy.try_set(false);
                                push_toast(ToastLevel::Error, format!("Couldn't remove: {e}"));
                            }
                        }
                    });
                });
                view! {
                    <span class="inline-flex items-center gap-1 rounded-md border border-stone-200 dark:border-stone-700 px-1.5 py-0.5">
                        {move || if confirming.get() == Some(id) {
                            view! {
                                <InlineConfirm question=question.clone() commit="Remove"
                                    on_confirm=remove
                                    on_cancel=Callback::new(move |()| confirming.set(None)) />
                            }.into_any()
                        } else {
                            let label = label.clone();
                            view! {
                                <span class="text-stone-700 dark:text-stone-300">{label.clone()}</span>
                                <IconButton icon="link_off" label=format!("Remove the link {label}")
                                    variant=IconButtonVariant::Danger
                                    disabled=Signal::derive(move || busy.get())
                                    on_click=Callback::new(move |()| confirming.set(Some(id))) />
                            }.into_any()
                        }}
                    </span>
                }
            }).collect_view()}
        </div>
    }
    .into_any()
}

/// "Convert all" on the contained-Reference card (#228): every listed link
/// the reader may convert becomes a `references` link, after one
/// confirmation. The report's other fixes stay per item.
#[component]
fn ConvertAll(
    links: Vec<uuid::Uuid>,
    capped: bool,
    busy: RwSignal<bool>,
    on_fixed: Callback<()>,
) -> impl IntoView {
    let n = links.len();
    let confirming = RwSignal::new(false);
    let shown = if capped { " shown" } else { "" };
    let question = format!("Turn the {n}{shown} contains links into references links?");
    let links = StoredValue::new(links);
    let convert_all = Callback::new(move |()| {
        confirming.set(false);
        // A row's fix is on its way: its link must not be converted twice.
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let links = links.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            let total = links.len();
            // Paced like the bulk task delete, so a long card can't trip
            // the write limiter halfway (429s).
            let (done, failed) = paced(links, |id| {
                api::convert_edge(id, EdgeType::References, false)
            })
            .await;
            if failed == 0 {
                push_toast(
                    ToastLevel::Success,
                    format!("Converted {} links", done.len()),
                );
            } else {
                push_toast(
                    ToastLevel::Error,
                    format!("Converted {} of {total}; {failed} failed", done.len()),
                );
            }
            // Reload either way: what did convert leaves the card.
            on_fixed.try_run(());
        });
    });
    view! {
        <div class="mt-2 flex flex-wrap items-center gap-2 text-xs" data-testid="convert-all">
            {move || if confirming.get() {
                view! {
                    <InlineConfirm question=question.clone() commit="Convert"
                        on_confirm=convert_all
                        on_cancel=Callback::new(move |()| confirming.set(false)) />
                }.into_any()
            } else {
                view! {
                    <button type="button" class=FIX_BUTTON disabled=move || busy.get()
                        on:click=move |_| confirming.set(true)>
                        <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"link"</span>
                        {format!("Convert all {n}")}
                    </button>
                }.into_any()
            }}
        </div>
    }
}

/// "Fix all" on the derived-from-an-Area card (S7a): every listed link
/// the reader may fix gets the fix that fits it, after one confirmation
/// that says how many of each. Nothing changes until it is confirmed.
#[component]
fn FixAllFiled(
    jobs: Vec<FilingJob>,
    capped: bool,
    busy: RwSignal<bool>,
    on_fixed: Callback<()>,
) -> impl IntoView {
    let n = jobs.len();
    let confirming = RwSignal::new(false);
    let question = filing_question(&jobs, capped);
    let jobs = StoredValue::new(jobs);
    let fix_all = Callback::new(move |()| {
        confirming.set(false);
        // A row's fix is on its way: its link must not be fixed twice.
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let jobs = jobs.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            let total = jobs.len();
            // Paced by request (making a home is two), so a long card
            // can't trip the limiter halfway (429s).
            let (done, failed) = paced_by(jobs, FilingJob::requests, apply_filing).await;
            if failed == 0 {
                push_toast(ToastLevel::Success, format!("Fixed {} links", done.len()));
            } else {
                push_toast(
                    ToastLevel::Error,
                    format!("Fixed {} of {total}; {failed} failed", done.len()),
                );
            }
            // Reload either way: what was fixed leaves the card.
            on_fixed.try_run(());
        });
    });
    view! {
        <div class="mt-2 flex flex-wrap items-center gap-2 text-xs" data-testid="fix-all-filed">
            {move || if confirming.get() {
                view! {
                    <InlineConfirm question=question.clone() commit="Fix all"
                        on_confirm=fix_all
                        on_cancel=Callback::new(move |()| confirming.set(false)) />
                }.into_any()
            } else {
                view! {
                    <button type="button" class=FIX_BUTTON disabled=move || busy.get()
                        on:click=move |_| confirming.set(true)>
                        <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"checklist"</span>
                        {format!("Fix all {n}\u{2026}")}
                    </button>
                }.into_any()
            }}
        </div>
    }
}

#[component]
fn RefLink(r: Ref) -> impl IntoView {
    let href = ref_href(&r);
    // A task's `archived` is its node's: the badge belongs on the node.
    let archived = r.archived && r.kind == RefKind::Node;
    let closed = r.closed;
    view! {
        {match href {
            Some(href) => view! {
                <a href=href
                   class="text-stone-800 dark:text-stone-200 hover:text-amber-700 dark:hover:text-amber-400 underline-offset-2 hover:underline">
                    {r.label}
                </a>
            }.into_any(),
            None => view! {
                <span class="text-stone-800 dark:text-stone-200">{r.label}</span>
            }.into_any(),
        }}
        {archived.then(|| view! { <Badge text="archived" /> })}
        {closed.then(|| view! { <Badge text="completed" /> })}
    }
}

#[component]
fn Badge(text: &'static str) -> impl IntoView {
    view! {
        <span class="text-[10px] uppercase tracking-wide rounded px-1 bg-stone-100 dark:bg-stone-800 text-stone-500">
            {text}
        </span>
    }
}

/// Admin only: how much cleanup is left across every account. Counts only.
#[component]
fn AdminCounts() -> impl IntoView {
    let counts = LocalResource::new(api::fetch_admin_data_health);
    view! {
        <section class="rounded-lg border border-stone-200 dark:border-stone-700 px-4 py-3"
                 aria-labelledby="dh-admin">
            <h2 id="dh-admin" class="text-sm font-semibold text-stone-800 dark:text-stone-200">
                "Across all accounts"
            </h2>
            <p class="mt-1 text-xs text-stone-500 dark:text-stone-400">
                "Admin view: counts only. A rule's database check is added once its count reaches zero."
            </p>
            <Suspense fallback=|| ()>
                {move || counts.get().map(|result| match result {
                    Err(e) => view! {
                        <p class="mt-2 text-xs text-red-600 dark:text-red-400">{format!("Couldn't load counts: {e}")}</p>
                    }.into_any(),
                    Ok(list) => counts_table(list).into_any(),
                })}
            </Suspense>
        </section>
    }
}

fn counts_table(list: Vec<RuleCount>) -> impl IntoView {
    view! {
        <table class="mt-2 w-full text-xs">
            <tbody class="divide-y divide-stone-100 dark:divide-stone-800">
                {list.into_iter().map(|c| view! {
                    <tr>
                        <td class="py-1 text-stone-600 dark:text-stone-300">{c.rule.title()}</td>
                        <td class="py-1 text-right tabular-nums text-stone-700 dark:text-stone-200">{c.count}</td>
                    </tr>
                }).collect_view()}
            </tbody>
        </table>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::data_health::{RuleId, Violation};
    use uuid::Uuid;

    #[test]
    fn each_kind_links_to_where_it_lives() {
        let id = Uuid::from_u128(1);
        let node = Uuid::from_u128(2);
        assert_eq!(
            ref_href(&Ref::node(id, "n", false)),
            Some(format!("/nodes/{id}"))
        );
        assert_eq!(
            ref_href(&Ref::task(id, "t", node, false)),
            Some(format!("/nodes/{node}?task={id}"))
        );
        assert_eq!(
            ref_href(&Ref::person(id, "p")),
            Some(format!("/people/{id}"))
        );
    }

    /// S8c: two of the reader's people with one address can be merged
    /// from the report. A person with nobody named beside them can't.
    #[test]
    fn plain_vault_names_offer_a_conversion_and_broken_references_none() {
        let node = Violation::new(Ref::node(Uuid::nil(), "n", false), vec![]);
        assert_eq!(
            fixes_for(RuleId::VaultReferenceConvertible, &node),
            vec![Fix::ConvertVault]
        );
        assert!(fixes_for(RuleId::VaultReferenceMalformed, &node).is_empty());
    }

    #[test]
    fn people_who_share_an_address_offer_a_merge() {
        let (ada, abe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let pair = Violation::new(Ref::person(ada, "Ada"), vec![Ref::person(abe, "Abe")]);
        assert_eq!(fixes_for(RuleId::SharedEmail, &pair), vec![Fix::Merge]);
        let alone = Violation::new(Ref::person(ada, "Ada"), vec![]);
        assert_eq!(fixes_for(RuleId::SharedEmail, &alone), vec![]);
    }

    #[test]
    fn a_closed_task_links_to_its_list_not_into_the_collapsed_section() {
        let id = Uuid::from_u128(1);
        let node = Uuid::from_u128(2);
        let done = Ref::task(id, "t", node, false).with_closed(true);
        assert_eq!(ref_href(&done), Some(format!("/nodes/{node}")));
    }

    #[test]
    fn a_closed_project_with_something_open_offers_to_close_it_or_reopen() {
        use common::data_health::StillOpenRef;
        let id = Uuid::from_u128(1);
        let item = |can_close| {
            Violation::new(Ref::node(id, "p", false), vec![]).with_still_open(StillOpenRef {
                state: ProjectState::Cancelled,
                tasks: 2,
                sub_projects: 1,
                can_close,
            })
        };
        assert_eq!(
            fixes_for(RuleId::OpenUnderClosedProject, &item(true)),
            vec![
                Fix::CloseStillOpen(ProjectState::Cancelled),
                Fix::DeclareState(ProjectState::Active)
            ]
        );
        // Nothing of it is the reader's to close: no button that would do
        // nothing. Re-opening the project is still theirs.
        assert_eq!(
            fixes_for(RuleId::OpenUnderClosedProject, &item(false)),
            vec![Fix::DeclareState(ProjectState::Active)]
        );
        // The item says what is open, in words.
        let s = item(true).still_open.expect("set above");
        assert_eq!(
            still_open_words(&s),
            "cancelled, with 2 tasks and 1 sub-project still open"
        );
        let one = StillOpenRef {
            state: ProjectState::Complete,
            tasks: 1,
            sub_projects: 0,
            can_close: true,
        };
        assert_eq!(still_open_words(&one), "complete, with 1 task still open");
    }

    #[test]
    fn a_label_item_offers_the_state_it_reads_as_and_the_one_it_has() {
        use common::data_health::LabelReadingRef;
        let id = Uuid::from_u128(1);
        let item =
            Violation::new(Ref::node(id, "p", false), vec![]).with_label_reading(LabelReadingRef {
                label: "On hold".into(),
                reads_as: ProjectState::Parked,
                state: ProjectState::Active,
            });
        let fixes = fixes_for(RuleId::LabelReadsAsAnotherState, &item);
        assert_eq!(
            fixes,
            vec![
                Fix::DeclareState(ProjectState::Parked),
                Fix::KeepState(ProjectState::Active)
            ]
        );
        let words: Vec<_> = fixes
            .into_iter()
            .filter_map(state_fix_words)
            .map(|(state, label, _)| (state, label))
            .collect();
        assert_eq!(
            words,
            [
                (ProjectState::Parked, "Park"),
                (ProjectState::Active, "Keep active")
            ]
        );
        // Without the reading there is nothing to choose between.
        let bare = Violation::new(Ref::node(id, "p", false), vec![]);
        assert!(fixes_for(RuleId::LabelReadsAsAnotherState, &bare).is_empty());
        assert_eq!(state_fix_words(Fix::ClearStatus), None);
    }

    #[test]
    fn each_s2_rule_offers_its_fixes_and_the_rest_offer_none() {
        let id = Uuid::from_u128(1);
        let task = Violation::new(Ref::task(id, "t", Uuid::from_u128(2), false), vec![]);
        assert_eq!(
            fixes_for(RuleId::TaskOnNonProject, &task),
            vec![Fix::MoveToProject, Fix::DeleteTask],
            "a task can be homed or deliberately deleted"
        );
        let node = Violation::new(Ref::node(id, "n", false), vec![]);
        assert_eq!(
            fixes_for(RuleId::StatusOnNonProject, &node),
            vec![Fix::ClearStatus]
        );
        let person = || Violation::new(Ref::person(id, "p"), vec![Ref::node(id, "n", false)]);
        assert_eq!(
            fixes_for(
                RuleId::MembershipOnNonProject,
                &person().with_membership(id, true)
            ),
            vec![Fix::RemoveMembership]
        );
        assert!(
            fixes_for(
                RuleId::MembershipOnNonProject,
                &person().with_membership(id, false)
            )
            .is_empty(),
            "only the node's owner may remove it"
        );
        assert!(fixes_for(RuleId::MembershipOnNonProject, &person()).is_empty());
        let nodeless = Violation::new(Ref::person(id, "p"), vec![]).with_membership(id, true);
        assert!(
            fixes_for(RuleId::MembershipOnNonProject, &nodeless).is_empty(),
            "no node to name in the call: no button"
        );
        // Loops are broken hop by hop (`LoopLinks`), not by item fixes.
        for rule in [RuleId::ContainsCycle, RuleId::DependsOnCycle] {
            assert!(
                fixes_for(rule, &node).is_empty(),
                "{} has no item fix",
                rule.as_str()
            );
        }
    }

    fn link(edge_type: EdgeType, source_owned: bool, target_owned: bool) -> LinkRef {
        LinkRef {
            id: Uuid::from_u128(9),
            edge_type,
            source: Uuid::from_u128(1),
            target: Uuid::from_u128(2),
            source_owned,
            target_owned,
        }
    }

    fn edge_item(l: LinkRef) -> Violation {
        Violation::new(
            Ref::node(l.target, "child", false),
            vec![Ref::node(l.source, "parent", false)],
        )
        .with_links(vec![l])
    }

    #[test]
    fn an_edge_item_offers_what_the_reader_may_do_to_its_link() {
        let parents = edge_item(link(EdgeType::Contains, true, false));
        assert_eq!(
            fixes_for(RuleId::ContainedReference, &parents),
            vec![Fix::MakeReference, Fix::RemoveLink]
        );
        // The Reference's own owner may free it, but not speak for the parent.
        let childs = edge_item(link(EdgeType::Contains, false, true));
        assert_eq!(
            fixes_for(RuleId::ContainedReference, &childs),
            vec![Fix::RemoveLink]
        );
        assert_eq!(
            fixes_for(RuleId::ContainmentNotAllowed, &childs),
            vec![Fix::LinkInstead, Fix::RemoveLink]
        );
        // A dependency is its source's.
        let dep = edge_item(link(EdgeType::DependsOn, false, true));
        assert!(fixes_for(RuleId::DependsOnArea, &dep).is_empty());
        let no_link = Violation::new(Ref::node(Uuid::nil(), "n", false), vec![]);
        assert!(fixes_for(RuleId::ContainedReference, &no_link).is_empty());
    }

    #[test]
    fn convert_all_takes_only_the_links_the_reader_may_convert() {
        let mut theirs = link(EdgeType::Contains, false, true);
        theirs.id = Uuid::from_u128(8);
        let card = RuleReport::new(
            RuleId::ContainedReference,
            vec![
                edge_item(link(EdgeType::Contains, true, false)),
                edge_item(theirs),
            ],
        );
        assert_eq!(convertible_references(&card), vec![Uuid::from_u128(9)]);
        let other = RuleReport::new(
            RuleId::ContainmentNotAllowed,
            vec![edge_item(link(EdgeType::Contains, true, false))],
        );
        assert!(convertible_references(&other).is_empty(), "only that card");
    }

    /// A node of `kind` filed under an Area with `derived_from`. The
    /// link runs from the node (the subject) to the Area.
    fn filed_item(
        n: u128,
        kind: NodeType,
        has_home: bool,
        source_owned: bool,
        target_owned: bool,
    ) -> Violation {
        use common::data_health::FiledRef;
        let mut l = link(EdgeType::DerivedFrom, source_owned, target_owned);
        l.id = Uuid::from_u128(0x900 + n);
        l.source = Uuid::from_u128(0x100 + n);
        Violation::new(
            Ref::node(l.source, "filed", false),
            vec![Ref::node(l.target, "area", false)],
        )
        .with_links(vec![l])
        .with_filed(FiledRef { kind, has_home })
    }

    #[test]
    fn a_node_filed_under_an_area_offers_the_fix_that_fits_and_removal() {
        let rule = RuleId::DerivedFromArea;
        // A Project with no home, both ends the reader's: the Area can be
        // its home.
        assert_eq!(
            fixes_for(rule, &filed_item(1, NodeType::Project, false, true, true)),
            vec![Fix::File(FilingFix::MakeHome), Fix::RemoveLink]
        );
        // A Reference is never contained: the Area lists it as a source.
        assert_eq!(
            fixes_for(rule, &filed_item(2, NodeType::Reference, false, true, true)),
            vec![Fix::File(FilingFix::LinkAsSource), Fix::RemoveLink]
        );
        // It has a home already: a second is never offered. Only removal,
        // once (not as the fitting fix and again as removal).
        assert_eq!(
            fixes_for(rule, &filed_item(3, NodeType::Project, true, true, true)),
            vec![Fix::RemoveLink]
        );
        // The Area is someone else's: making it the home would write on
        // it. The node's owner may still drop their own link.
        assert_eq!(
            fixes_for(rule, &filed_item(4, NodeType::Project, false, true, false)),
            vec![Fix::RemoveLink]
        );
        // Only the Area is the reader's: a `derived_from` link is its
        // source's, so nothing is theirs to do to a Project's.
        assert!(fixes_for(rule, &filed_item(5, NodeType::Project, false, false, true)).is_empty());
        // No link named (past the cap): nothing to act on.
        let bare = Violation::new(Ref::node(Uuid::nil(), "n", false), vec![]);
        assert!(fixes_for(rule, &bare).is_empty());
    }

    #[test]
    fn fix_all_takes_each_listed_link_the_reader_may_fix_with_the_fix_that_fits() {
        let card = RuleReport::new(
            RuleId::DerivedFromArea,
            vec![
                filed_item(1, NodeType::Project, false, true, true),
                filed_item(2, NodeType::Reference, false, true, true),
                filed_item(3, NodeType::Article, true, true, true),
                // Not the reader's to fix: left out.
                filed_item(4, NodeType::Project, false, false, true),
            ],
        );
        let jobs = filing_jobs(&card);
        // Making a home is two requests (the home, then the old link).
        assert_eq!(
            jobs.iter().map(|j| j.requests()).collect::<Vec<_>>(),
            vec![2, 1, 1]
        );
        let fixes: Vec<FilingFix> = jobs.iter().map(|j| j.fix).collect();
        assert_eq!(
            fixes,
            vec![
                FilingFix::MakeHome,
                FilingFix::LinkAsSource,
                FilingFix::Remove
            ]
        );
        // Each job names its own link, the filed node and the Area.
        let first = jobs.first().copied();
        assert_eq!(
            first.map(|j| (j.link, j.node, j.area)),
            Some((
                Uuid::from_u128(0x901),
                Uuid::from_u128(0x101),
                Uuid::from_u128(2)
            ))
        );
        // Only on that card.
        let other = RuleReport::new(
            RuleId::DependsOnArea,
            vec![filed_item(1, NodeType::Project, false, true, true)],
        );
        assert!(filing_jobs(&other).is_empty());

        // One node filed under two Areas: each item offers its Area as
        // the home, but "Fix all" makes only the first one its home. The
        // second is left for the reader, never applied by list order.
        let mut second = filed_item(1, NodeType::Project, false, true, true);
        let other_area = Uuid::from_u128(0x77);
        second.related = vec![Ref::node(other_area, "another area", false)];
        if let Some(l) = second.links.first_mut() {
            l.id = Uuid::from_u128(0x999);
            l.target = other_area;
        }
        assert_eq!(
            fixes_for(RuleId::DerivedFromArea, &second),
            vec![Fix::File(FilingFix::MakeHome), Fix::RemoveLink]
        );
        let twice = RuleReport::new(
            RuleId::DerivedFromArea,
            vec![
                filed_item(1, NodeType::Project, false, true, true),
                second,
                // Two References under one Area are two source links.
                filed_item(2, NodeType::Reference, false, true, true),
            ],
        );
        let jobs = filing_jobs(&twice);
        assert_eq!(
            jobs.iter().map(|j| (j.fix, j.link)).collect::<Vec<_>>(),
            vec![
                (FilingFix::MakeHome, Uuid::from_u128(0x901)),
                (FilingFix::LinkAsSource, Uuid::from_u128(0x902)),
            ]
        );
    }

    #[test]
    fn fix_all_says_how_many_of_each_fix_before_it_does_anything() {
        let job = |fix| FilingJob {
            fix,
            link: Uuid::nil(),
            node: Uuid::nil(),
            area: Uuid::nil(),
        };
        let mut jobs = vec![job(FilingFix::MakeHome); 35];
        jobs.extend(vec![job(FilingFix::LinkAsSource); 24]);
        jobs.push(job(FilingFix::Remove));
        assert_eq!(
            filing_question(&jobs, false),
            "Make their Area the home of 35 nodes, link 24 References as sources of their Area \
             and remove 1 link from a node that has a home already?"
        );
        assert_eq!(
            filing_question(&[job(FilingFix::MakeHome), job(FilingFix::Remove)], true),
            "Make its Area the home of 1 node and remove 1 link from a node that has a home \
             already, of the ones shown?"
        );
        assert_eq!(
            filing_question(&vec![job(FilingFix::LinkAsSource); 2], false),
            "Link 2 References as sources of their Area?"
        );
    }

    #[test]
    fn a_loop_hop_is_named_from_the_items_own_nodes() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let v = Violation::new(
            Ref::node(a, "alpha", false),
            vec![Ref::node(b, "beta", false)],
        );
        let mut l = link(EdgeType::DependsOn, true, false);
        (l.source, l.target) = (b, a);
        assert_eq!(hop_label(&v, &l), "beta \u{2192} alpha");
    }

    #[test]
    fn delete_finished_takes_only_the_finished_tasks_of_a_task_card() {
        let task = |n: u128, closed: bool| {
            Violation::new(
                Ref::task(Uuid::from_u128(n), "t", Uuid::nil(), false).with_closed(closed),
                vec![],
            )
        };
        let card = RuleReport::new(
            RuleId::TaskOnNonProject,
            vec![task(1, true), task(2, false), task(3, true)],
        );
        assert_eq!(
            finished_tasks(&card),
            vec![TaskId(Uuid::from_u128(1)), TaskId(Uuid::from_u128(3))]
        );
        let other = RuleReport::new(RuleId::StatusOnNonProject, vec![task(4, true)]);
        assert!(finished_tasks(&other).is_empty(), "only task cards");
    }

    #[test]
    fn a_capped_rule_says_how_many_it_shows() {
        let item = Violation::new(Ref::node(Uuid::nil(), "n", false), vec![]);
        let capped = RuleReport::with_count(RuleId::TaskOnNonProject, 341, vec![item.clone()]);
        assert_eq!(shown_of(&capped).as_deref(), Some("Showing 1 of 341"));
        let whole = RuleReport::new(RuleId::TaskOnNonProject, vec![item]);
        assert_eq!(shown_of(&whole), None);
    }
}
