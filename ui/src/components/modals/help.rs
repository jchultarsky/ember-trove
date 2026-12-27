//! In-app help — keyboard shortcuts + concept reference + workflow tips.
//!
//! Triggered by the `?` keyboard shortcut (anywhere) or the `(?)` icon
//! in the sidebar header.  Three tabs:
//!
//! * **Shortcuts** — full keyboard reference, grouped by surface.
//! * **Concepts**  — what each data type and field actually means.  This
//!   is the highest-ROI tab: the user shouldn't have to reverse-engineer
//!   `focus_date` vs `due_date`, PARA grouping rules, or what a
//!   capture is in this app.
//! * **Workflow** — how to actually use the app day-to-day.
//!
//! Content is intentionally short and structured (headings + bullets, no
//! flowing prose) so updates are surgical.  See the release checklist:
//! when a release changes a user-visible model or workflow, sync the
//! corresponding tab content here.

use super::ModalShell;
use leptos::prelude::*;

// ── Tabs ──────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum HelpTab {
    Shortcuts,
    Concepts,
    Workflow,
}

impl HelpTab {
    fn label(self) -> &'static str {
        match self {
            HelpTab::Shortcuts => "Shortcuts",
            HelpTab::Concepts => "Concepts",
            HelpTab::Workflow => "Workflow",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            HelpTab::Shortcuts => "keyboard",
            HelpTab::Concepts => "category",
            HelpTab::Workflow => "route",
        }
    }
}

// ── Shortcut table (carried over from the v2.6.x ShortcutsModal) ─────────────

struct Shortcut {
    key: &'static str,
    description: &'static str,
}

struct ShortcutGroup {
    title: &'static str,
    items: &'static [Shortcut],
}

// The "Anywhere" group is NOT defined here — it is rendered from the shared
// registry `common::keyboard::GLOBAL` (the same table the dispatcher uses), so
// documented and dispatched global shortcuts cannot drift. See `ShortcutsTab`.

// `d` is handled in `layout.rs` (the contextual key after the registry's).
// There is no `p`: the node page's pin went on 2026-04-10, when Favorites
// became the one way to keep a node at hand, and this table went on
// listing it until 2026-11-12.
const NODE_VIEW: &[Shortcut] = &[Shortcut {
    key: "d",
    description: "Duplicate current node",
}];

const MY_DAY: &[Shortcut] = &[
    Shortcut {
        key: "j / ↓",
        description: "Focus next task",
    },
    Shortcut {
        key: "k / ↑",
        description: "Focus previous task",
    },
    Shortcut {
        key: "Enter",
        description: "Open focused task in its parent",
    },
    Shortcut {
        key: "Space",
        description: "Toggle done on focused task",
    },
    Shortcut {
        key: "t",
        description: "Toggle Today / Backlog for focused task",
    },
    Shortcut {
        key: "e",
        description: "Edit focused task inline",
    },
    Shortcut {
        key: "d",
        description: "Delete focused task (undo via toast)",
    },
];

const CAPTURES: &[Shortcut] = &[
    Shortcut {
        key: "j / k",
        description: "Next / previous capture",
    },
    Shortcut {
        key: "← → ↑ ↓",
        description: "Move across the wall",
    },
    Shortcut {
        key: "Enter / c",
        description: "Convert the focused capture",
    },
    Shortcut {
        key: "e",
        description: "Edit it",
    },
    Shortcut {
        key: "d",
        description: "Delete it (undo via toast)",
    },
    Shortcut {
        key: "Escape",
        description: "Drop the focus",
    },
];

// View-specific groups. The "Anywhere" group is prepended at render time from
// `common::keyboard::GLOBAL` (see `ShortcutsTab`); these still migrate to the
// registry with the Phase 2 scope model.
const SHORTCUT_GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: "My Day Kanban",
        items: MY_DAY,
    },
    ShortcutGroup {
        title: "Captures",
        items: CAPTURES,
    },
    ShortcutGroup {
        title: "Node view",
        items: NODE_VIEW,
    },
];

// ── Concepts content ─────────────────────────────────────────────────────────
//
// Headings + short paragraphs. Keep each section to 1-3 sentences.

struct Concept {
    title: &'static str,
    body: &'static str,
}

const CONCEPTS: &[Concept] = &[
    Concept {
        title: "Nodes",
        body: "The unit of knowledge. Four types — Article (free-form text), Project \
               (an outcome with tasks), Area (long-running responsibility), Reference \
               (material you keep and cite). Pick the type that matches how you'll \
               come back to it, not the contents.",
    },
    Concept {
        title: "Tasks",
        body: "Discrete actionable work, always in a Project: a task can be moved \
               to another Project, never left without one. Something that isn't \
               a task yet is a capture. Has a \
               state (open, waiting, done or cancelled), priority, focus_date \
               and due_date. A task happens once: it doesn't repeat. Tick the \
               box when it is done; set Waiting or Cancelled in the task's editor. A \
               waiting task is on someone or something else: My Day doesn't \
               carry it over or list it as overdue, and it stays in the \
               backlog and on its Project. A task can wait for other tasks: \
               add them under Blocked by in its editor, and it shows Blocked \
               until each of them is done. Being blocked changes nothing \
               else: the task stays in its lists and can still be ticked \
               off.",
    },
    Concept {
        title: "Project states",
        body: "A Project is active, parked, complete or cancelled. You declare \
               the state on the Project's page (the icon beside its status \
               label); it is never worked out from the tasks or read from the \
               label. Park a project to set it aside on purpose: it leaves \
               Focus and moves to the Dashboard's Parked group (the pause \
               button on its card does the same), and its tasks are not carried \
               into Today or listed as overdue. They stay in the Backlog, \
               marked. Make it active and it is back where it was. Complete \
               and cancelled close a project: it leaves the Dashboard and \
               Focus, and the Projects list finds it by State. Closing also \
               closes its sub-projects and cancels its open and waiting tasks \
               (a cancelled task gets no completion date); you are shown the \
               list and confirm it first. Only what you can edit is closed. \
               Making the project active again re-opens the project alone. A \
               closed project that still has something open under it says so \
               on its page and in Data health, and offers to close it.",
    },
    Concept {
        title: "Notes",
        body: "Short comments on a Node. A note always belongs to one. Use them \
               for journal-style annotations (\"checked in with the team today\", \
               \"deadline pushed to May 8\"). A note keeps the date it was written; \
               edit it and it says \"edited\", in the same place. A thought that \
               belongs nowhere yet is a capture: press n.",
    },
    Concept {
        title: "History, Versions and Activity",
        body: "Three sections of a Node's page. History is what happened about \
               it, newest first: its notes, and between them each change of its \
               status or state, a Brief that was replaced, what closing a project \
               closed, and when it was published or archived. Versions keeps the \
               earlier texts of the body, and lets you go back to one. Activity is \
               the audit trail: who created, edited, tagged, shared or exported \
               the node.",
    },
    Concept {
        title: "focus_date vs due_date",
        body: "Two completely separate things. focus_date = \"I'm working on this \
               today\" (drives the My Day Kanban — binary in this model: today or \
               not-today). due_date = an external deadline. A task can have either, \
               both, or neither. The Kanban only manipulates focus_date; the task \
               editor (pencil button) is the place to change due_date.",
    },
    Concept {
        title: "Areas → Projects (PARA)",
        body: "An Area \"contains\" Projects via an edge of type Contains. The \
               Dashboard groups Projects under their parent Area. A Project with \
               no Area parent shows up under \"Ungrouped\" — fine for short-lived \
               projects, but adds friction when you have many. Set a Project's \
               home from its own page: Connections \u{2192} Home.",
    },
    Concept {
        title: "Connection rules",
        body: "A node has one home. An Area holds Areas, Projects and Articles; a \
               Project holds sub-Projects; a Reference is never held: link it \
               with References instead. Contains, Depends on and Derived from \
               can't loop back, and nothing depends on an Area or is derived \
               from one. Wiki links come only from [[Title]] in the text. A home \
               needs edit rights on both nodes.",
    },
    Concept {
        title: "Reading a node's Connections",
        body: "Links are listed by what they mean. Sources (an Article's \
               Bibliography) is what the node draws on; Used in is every node \
               that draws on it. Derived from is what it came from; Descendants \
               is what came from it. Mentions and Mentioned in are the [[Title]] \
               links, each way. Nodes that are archived, or Projects that are \
               closed, come last and say so. Archiving or deleting a node that \
               nodes in use still draw on warns you first; it never stops you. \
               Unlinked Mentions finds nodes that name this one in their text \
               without linking to it. If a node you may edit has links to \
               nodes that neither you nor its owner can see, its page says \
               how many (never which) and lets you remove them together.",
    },
    Concept {
        title: "Blocked",
        body: "A node that Depends on something not finished says Blocked, on \
               its page and on its dashboard card. A dependency is met by a \
               complete Project, a Published Article or a Reference that is \
               not archived; each row of Depends on says Met, or what the \
               other node is. Further down the chain lists what those wait \
               for in turn. A task that waits for another task says Blocked \
               too, and the card counts them. Nothing is enforced: a blocked \
               node or task stays where it is and can be worked on. You see \
               only what you can open, so something can read as blocked for \
               one person and not for another.",
    },
    Concept {
        title: "People",
        body: "Your own registry of the people you deal with. Nobody else sees \
               their details; on a Project you share, others see a person's name \
               and role only. An email address belongs to one person. Saving a \
               second person with an address someone already has is refused, and \
               the notice names who has it, with a way to open them. For a new \
               person it can also add what you typed to the one who has the \
               address: their editor opens with it for you to review, and \
               nothing is saved until you save there. On a Project it can put \
               that person on the Project instead, with the role and note you \
               typed. People who shared an address before this rule stay as \
               they are; Data health lists them. Two records of one person can \
               be merged, from either one\u{2019}s page (the merge button), from that \
               notice when you are editing a saved person, or from Data health. \
               You choose which is kept and see what the merge does first: the \
               kept one\u{2019}s details stand, the other\u{2019}s are added where there \
               were none, their places on Projects and their mentions move over, \
               and the other record is deleted. It can\u{2019}t be undone. To mention someone in text, \
               type @ in a node\u{2019}s body or in a note and pick them: the page \
               shows their name as a link to their card, and their card lists \
               where they are mentioned. Someone you share the node with sees \
               the name and nothing else of them.",
    },
    Concept {
        title: "Captures",
        body: "Where input waits to be processed (Tasks \u{2192} Captures). Quick \
               capture (n, the + on that page, the palette, the iOS Share Sheet) \
               sticks a note on the wall: text, not yet a task or a note, kept until you turn it into \
               exactly one thing or delete it on purpose. Convert (the arrow on a \
               capture) makes it a node, a note on a node, or a task in a Project, \
               and the capture goes. Each shows how long it has waited: aim for an \
               empty wall.",
    },
    Concept {
        title: "Carryover",
        body: "A task with focus_date in the past that's still open. The Kanban \
               surfaces these in the Backlog with a \"carried from <date>\" badge — \
               nothing falls into limbo, you just see it sitting and decide whether \
               to bring it back to today (☀ tap or `t` shortcut) or leave it in \
               the backlog.",
    },
    Concept {
        title: "Pinning",
        body: "★ on a Project card on the Dashboard. Pinned projects sort to the \
               top of their Area group; within pinned and within unpinned, recency \
               wins. Use sparingly — 2-4 pins, not 20.",
    },
    Concept {
        title: "Tags vs Areas",
        body: "Tags are flat labels for cross-cutting concerns (\"#urgent\", \
               \"#external\"). Areas are hierarchical containers. If a thing \
               belongs to one parent, it's an Area relationship; if it spans many, \
               it's a tag. Don't recreate Areas as tags or vice-versa.",
    },
    Concept {
        title: "Data health",
        body: "Data health (sidebar, or Cmd-K \"Go to Data health\") lists your \
               data that doesn't fit the data model yet: tasks outside a Project, \
               a node with two homes, links in a loop. Each item links to where \
               it lives and says how to fix it; most have fix buttons, such as \
               turning a contained Reference into a reference link, or removing \
               one link of a loop.",
    },
    Concept {
        title: "Recent + Search",
        body: "Recent (sidebar bottom) is the last 10 nodes you opened or \
               created, kept for your account, so every device shows the same \
               list. Search is the Cmd-K palette: top 5 recent on a blank \
               query, then live-debounced search results, then a \"Create node \
               titled '<query>'\" inline action. The full-page /search route still \
               exists for advanced filtering (tag AND/OR, date range, etc).",
    },
];

// ── Workflow content ─────────────────────────────────────────────────────────

struct WorkflowStep {
    heading: &'static str,
    body: &'static str,
}

const WORKFLOW_STEPS: &[WorkflowStep] = &[
    WorkflowStep {
        heading: "Morning — open My Day",
        body: "Visit /tasks/my-day (or just open the app). The Today zone shows \
               what you've already committed to. Carryovers from previous days show \
               up in the Backlog with a \"carried from\" badge — promote them with \
               ☀ tap or `t` shortcut, or leave them.",
    },
    WorkflowStep {
        heading: "Pick today's work from the Backlog",
        body: "Backlog is sorted by deadline first, then priority. Tap ☀ on any \
               row (or drag it into the Today zone, on desktop) to set its \
               focus_date to today. Aim for a realistic pile — the Today zone \
               should fit on one screen.",
    },
    WorkflowStep {
        heading: "During the day — keyboard or mouse",
        body: "Click a task row to open it in its parent project; click the title \
               to navigate, click the ☀/×/✏️/🗑 buttons to act on it. Or use the \
               keyboard: j/k to move between tasks, Space to toggle done, e to \
               edit inline, t to bounce between Today and Backlog. The whole \
               focus loop fits in seven keys.",
    },
    WorkflowStep {
        heading: "Capture quickly when something interrupts",
        body: "Press n anywhere → one textarea → Cmd+Enter to stick it on the \
               Captures wall. On iPhone, share text or a URL from any app to \"Trove\" \
               via the iOS Share Sheet — the PWA handles it the same way. Turn each \
               capture into one thing at My Day \u{2192} Captures later.",
    },
    WorkflowStep {
        heading: "Find anything — Cmd-K",
        body: "Press ⌘K (or /) anywhere. Empty query shows your top 5 recent \
               nodes; type to live-search. Enter opens the highlighted result; \
               type a new title and pick the bottom \"Create node titled '<query>'\" \
               action to start a new node from scratch.",
    },
    WorkflowStep {
        heading: "End of day — push unfinished tasks back",
        body: "On any task in Today that you didn't finish, hit `t` (or click ×) \
               to remove it from today. Tomorrow it'll appear in the Backlog with \
               a \"carried from <today>\" badge so you remember it slipped. \
               Nothing is lost; nothing falls into limbo.",
    },
    WorkflowStep {
        heading: "Weekly — review the Dashboard",
        body: "Visit /dashboard. Projects are grouped under their parent Area; \
               pinned projects float to the top. The \"Recent activity\" panel \
               at the top shows what changed in the last 48h — a useful re-entry \
               point if you've been away. Use this view to notice projects that \
               have gone quiet (low activity, lots of open tasks) and either \
               re-prioritise or archive them.",
    },
];

// ── HelpModal ────────────────────────────────────────────────────────────────

#[component]
pub fn HelpModal(#[prop(into)] show: Signal<bool>, on_close: Callback<()>) -> impl IntoView {
    let active = RwSignal::new(HelpTab::Shortcuts);

    // Reset to the Shortcuts tab every time the modal opens — the
    // shortcut reference is the most-frequently-needed surface and a
    // good landing tab.
    Effect::new(move |_| {
        if show.get() {
            active.set(HelpTab::Shortcuts);
        }
    });

    view! {
        <ModalShell
            show=show
            on_close=on_close
            label="Help and shortcuts"
            panel_class="w-full max-w-2xl flex flex-col max-h-[85vh] overflow-hidden"
        >
            // Header
            <div class="flex items-center justify-between px-6 pt-5 pb-3 \
                        border-b border-stone-100 dark:border-stone-800">
                <div class="flex items-center gap-3">
                    <div class="flex-shrink-0 w-9 h-9 rounded-full
                                bg-amber-100 dark:bg-amber-900/30
                                flex items-center justify-center">
                        <span class="material-symbols-outlined text-amber-600 dark:text-amber-400"
                              style="font-size: 18px;">"help"</span>
                    </div>
                    <h2 class="text-base font-semibold text-stone-900 dark:text-stone-100">
                        "Help"
                    </h2>
                </div>
                <button
                    title="Close help"
                    aria-label="Close help"
                    type="button"
                    class="text-stone-400 hover:text-stone-600 \
                           dark:hover:text-stone-200 transition-colors"
                    on:click=move |_| on_close.run(())
                >
                    <span aria-hidden="true" class="material-symbols-outlined">"close"</span>
                </button>
            </div>

            // Tab bar
            <div class="flex items-center gap-1 px-4 pt-2 border-b \
                        border-stone-100 dark:border-stone-800">
                {[HelpTab::Shortcuts, HelpTab::Concepts, HelpTab::Workflow].iter()
                    .map(|&tab| {
                        let label = tab.label();
                        let icon  = tab.icon();
                        view! {
                            <button
                                type="button"
                                class="px-3 py-2 text-sm flex items-center gap-1.5 \
                                       transition-colors cursor-pointer \
                                       border-b-2"
                                style=move || if active.get() == tab {
                                    "color:#b45309;border-color:#f59e0b;font-weight:600;"
                                } else {
                                    "color:#78716c;border-color:transparent;"
                                }
                                on:click=move |_| active.set(tab)
                            >
                                <span class="material-symbols-outlined"
                                      style="font-size:16px;">{icon}</span>
                                {label}
                            </button>
                        }
                    }).collect::<Vec<_>>()}
            </div>

            // Tab body — scrolls inside the panel
            <div class="flex-1 overflow-auto px-6 py-4">
                {move || match active.get() {
                    HelpTab::Shortcuts => view! { <ShortcutsTab /> }.into_any(),
                    HelpTab::Concepts  => view! { <ConceptsTab  /> }.into_any(),
                    HelpTab::Workflow  => view! { <WorkflowTab  /> }.into_any(),
                }}
            </div>

            // Footer — version stamp.  Auto-fills from CARGO_PKG_VERSION
            // at compile time; the release checklist is responsible for
            // syncing the *content* above with whatever shipped.
            <div class="px-6 py-2 text-[10px] text-stone-400 \
                        dark:text-stone-500 border-t border-stone-100 \
                        dark:border-stone-800 flex items-center justify-between">
                <span>"Shortcuts disabled while typing in inputs."</span>
                <span class="font-mono">{concat!("Help for v", env!("CARGO_PKG_VERSION"))}</span>
            </div>
        </ModalShell>
    }
}

// ── Tab renderers ────────────────────────────────────────────────────────────

#[component]
fn ShortcutsTab() -> impl IntoView {
    // Build the group list at render time: the "Anywhere" group comes from the
    // shared registry `common::keyboard::GLOBAL` (single source of truth with
    // the dispatcher); the view-specific groups follow from the static consts.
    let mut groups: Vec<(&'static str, Vec<(&'static str, &'static str)>)> = vec![(
        "Anywhere",
        common::keyboard::GLOBAL
            .iter()
            .map(|s| (s.display, s.desc))
            .collect(),
    )];
    groups.extend(SHORTCUT_GROUPS.iter().map(|g| {
        (
            g.title,
            g.items
                .iter()
                .map(|s| (s.key, s.description))
                .collect::<Vec<_>>(),
        )
    }));

    view! {
        <div class="space-y-5">
            {groups.into_iter().map(|(title, rows)| view! {
                <section>
                    <h3 class="text-xs font-semibold uppercase tracking-wide \
                               text-amber-700 dark:text-amber-400 mb-2">
                        {title}
                    </h3>
                    <table class="w-full text-sm border-collapse">
                        <tbody>
                            {rows.into_iter().map(|(key, description)| view! {
                                <tr class="border-b border-stone-100 dark:border-stone-800 last:border-0">
                                    <td class="py-1.5 pr-4 w-28">
                                        <kbd class="inline-flex items-center justify-center
                                                    min-w-[2rem] px-2 py-0.5
                                                    rounded border border-stone-300 dark:border-stone-600
                                                    bg-stone-100 dark:bg-stone-800
                                                    font-mono text-xs text-stone-700 dark:text-stone-300
                                                    shadow-sm">
                                            {key}
                                        </kbd>
                                    </td>
                                    <td class="py-1.5 text-stone-600 dark:text-stone-400">
                                        {description}
                                    </td>
                                </tr>
                            }).collect::<Vec<_>>()}
                        </tbody>
                    </table>
                </section>
            }).collect::<Vec<_>>()}
        </div>
    }
}

#[component]
fn ConceptsTab() -> impl IntoView {
    view! {
        <div class="space-y-4">
            <p class="text-sm text-stone-600 dark:text-stone-400">
                "Definitions of the things this app actually contains. \
                 Read once when you're new; come back when something \
                 surprises you."
            </p>
            {CONCEPTS.iter().map(|c| view! {
                <section>
                    <h3 class="text-sm font-semibold text-amber-700 dark:text-amber-400 mb-1">
                        {c.title}
                    </h3>
                    <p class="text-sm text-stone-600 dark:text-stone-300 leading-relaxed">
                        {c.body}
                    </p>
                </section>
            }).collect::<Vec<_>>()}
        </div>
    }
}

#[component]
fn WorkflowTab() -> impl IntoView {
    view! {
        <div class="space-y-4">
            <p class="text-sm text-stone-600 dark:text-stone-400">
                "How the pieces fit together day to day. None of this is \
                 enforced — these are the loops the app is shaped around, \
                 not rules."
            </p>
            {WORKFLOW_STEPS.iter().enumerate().map(|(idx, s)| view! {
                <section class="flex gap-3">
                    <span class="flex-shrink-0 w-6 h-6 rounded-full
                                 bg-amber-100 dark:bg-amber-900/30
                                 text-amber-700 dark:text-amber-400
                                 text-xs font-semibold
                                 flex items-center justify-center mt-0.5">
                        {(idx + 1).to_string()}
                    </span>
                    <div class="flex-1 min-w-0">
                        <h3 class="text-sm font-semibold text-stone-800 dark:text-stone-200 mb-0.5">
                            {s.heading}
                        </h3>
                        <p class="text-sm text-stone-600 dark:text-stone-300 leading-relaxed">
                            {s.body}
                        </p>
                    </div>
                </section>
            }).collect::<Vec<_>>()}
        </div>
    }
}
