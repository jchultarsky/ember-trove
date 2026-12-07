//! The data-health report (#208): existing data that breaks the data model
//! (`docs/ONTOLOGY.md`), per rule.
//!
//! The report is read-only and computed on read; nothing is stored. Each
//! account sees only its own data, naming only nodes it may read (§14). An
//! admin sees counts per rule across the installation, never titles, ids
//! or content.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// At most this many items per rule are listed; the count stays exact.
pub const ITEM_CAP: usize = 200;

/// At most this many related things per item (a loop can be huge); the
/// rest are counted in [`Violation::more`].
pub const RELATED_CAP: usize = 20;

/// One rule of the data model that existing data can break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleId {
    TaskOnNonProject,
    MembershipOnNonProject,
    StatusOnNonProject,
    /// A Project whose state nobody has declared, with a status label
    /// that reads as a different one (S6a; `project_state::label_disagrees`).
    LabelReadsAsAnotherState,
    /// A complete or cancelled Project with open tasks, or open
    /// sub-Projects, still under it (S6b; §4.1). The cascade closes them
    /// when it is confirmed; a project closed before the cascade existed,
    /// or given an open sub-Project since, is listed here.
    OpenUnderClosedProject,
    ContainedReference,
    ContainmentNotAllowed,
    DependsOnArea,
    /// A `derived_from` link whose origin is an Area (S7a; §6.5). Links
    /// of this shape were made by hand to file a node under an Area,
    /// before a node had a home (owner decision, 2026-11-16). New ones
    /// are refused; these are listed with fixes.
    DerivedFromArea,
    ContainsCycle,
    DependsOnCycle,
    DerivedFromCycle,
    /// Two or more People of one account who list the same email address
    /// (S8a; §7.1: the same address is the same person). A save can't
    /// make such a pair any more; this lists the ones that exist already
    /// (from before the rule, or brought back by a restore). They stay
    /// editable (owner decision, 2026-11-18).
    SharedEmail,
    /// A vault reference this installation can't use (#417, decision 7):
    /// a provider it doesn't know, no secret name, or a `vault:` link that
    /// can't be read. Whether the named secret still exists can't be told
    /// from here, by design.
    VaultReferenceMalformed,
    /// A secret's name written as plain text in the owner's convention
    /// (`zoho:"Name"`), which one click makes a real reference
    /// (decision 5).
    VaultReferenceConvertible,
}

wire_enum!(RuleId {
    TaskOnNonProject => "task_on_non_project",
    MembershipOnNonProject => "membership_on_non_project",
    StatusOnNonProject => "status_on_non_project",
    LabelReadsAsAnotherState => "label_reads_as_another_state",
    OpenUnderClosedProject => "open_under_closed_project",
    ContainedReference => "contained_reference",
    ContainmentNotAllowed => "containment_not_allowed",
    DependsOnArea => "depends_on_area",
    DerivedFromArea => "derived_from_area",
    ContainsCycle => "contains_cycle",
    DependsOnCycle => "depends_on_cycle",
    DerivedFromCycle => "derived_from_cycle",
    SharedEmail => "shared_email",
    VaultReferenceMalformed => "vault_reference_malformed",
    VaultReferenceConvertible => "vault_reference_convertible",
});

impl RuleId {
    /// The section of `docs/ONTOLOGY.md` that states the rule.
    #[must_use]
    pub fn section(self) -> &'static str {
        match self {
            Self::TaskOnNonProject | Self::StatusOnNonProject => "§3.2",
            Self::LabelReadsAsAnotherState | Self::OpenUnderClosedProject => "§4.1",
            Self::MembershipOnNonProject => "§7.2",
            Self::ContainmentNotAllowed => "§3.3",
            Self::ContainedReference | Self::ContainsCycle => "§6.1",
            Self::DependsOnArea | Self::DependsOnCycle => "§6.4",
            Self::DerivedFromArea | Self::DerivedFromCycle => "§6.5",
            Self::SharedEmail => "§7.1",
            Self::VaultReferenceMalformed | Self::VaultReferenceConvertible => "§5.1",
        }
    }

    /// A short heading for the rule.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::TaskOnNonProject => "Tasks outside a Project",
            Self::MembershipOnNonProject => "People outside a Project",
            Self::StatusOnNonProject => "A project status outside a Project",
            Self::LabelReadsAsAnotherState => "A status label that reads as another state",
            Self::OpenUnderClosedProject => "Still open under a closed project",
            Self::ContainedReference => "A Reference inside a home",
            Self::ContainmentNotAllowed => "A home that isn't allowed",
            Self::DependsOnArea => "A dependency on an Area",
            Self::DerivedFromArea => "Derived from an Area",
            Self::ContainsCycle => "Homes in a loop",
            Self::DependsOnCycle => "Dependencies in a loop",
            Self::DerivedFromCycle => "Derivations in a loop",
            Self::SharedEmail => "People who share an email address",
            Self::VaultReferenceMalformed => "Vault references that can't be used",
            Self::VaultReferenceConvertible => "Vault names written as plain text",
        }
    }

    /// The rule, in one sentence.
    #[must_use]
    pub fn explanation(self) -> &'static str {
        match self {
            Self::TaskOnNonProject => "Only Projects have tasks.",
            Self::MembershipOnNonProject => "Only Projects have people.",
            Self::StatusOnNonProject => "Only Projects have a project status.",
            Self::LabelReadsAsAnotherState => {
                "A Project's state is declared, never read from its status label."
            }
            Self::OpenUnderClosedProject => {
                "Closing a Project closes its sub-Projects and cancels its open tasks."
            }
            Self::ContainedReference => {
                "A Reference is never contained: it's shared, and reached by links."
            }
            Self::ContainmentNotAllowed => {
                "An Area holds Areas, Projects and Articles; a Project holds only sub-Projects."
            }
            Self::DependsOnArea => "An Area never completes, so nothing can depend on it.",
            Self::DerivedFromArea => {
                "Nothing is derived from an Area: an Area is where a node belongs, not what it came from."
            }
            Self::ContainsCycle => "Homes can't loop: no node may contain itself, even indirectly.",
            Self::DependsOnCycle => "A dependency loop is a deadlock: nothing in it could finish.",
            Self::DerivedFromCycle => "An origin comes before what was derived from it.",
            Self::SharedEmail => "The same email address means the same person.",
            Self::VaultReferenceMalformed => {
                "A vault reference names a known vault and a secret's name. Trove can't check that the secret still exists."
            }
            Self::VaultReferenceConvertible => {
                "A secret's name in a vault is kept as a vault reference, never as plain text and never as the value."
            }
        }
    }

    /// What to do about it. Most rules also have fix buttons on the page
    /// (#216, #228); this says what they do, or how to fix it by hand.
    #[must_use]
    pub fn fix_hint(self) -> &'static str {
        match self {
            Self::TaskOnNonProject => "Move the task to a Project.",
            Self::MembershipOnNonProject => {
                "Add the person to a related Project, then remove them here."
            }
            Self::StatusOnNonProject => "Clear the status, or keep the note in the body.",
            Self::LabelReadsAsAnotherState => {
                "Declare the state the label means, or keep the state it has."
            }
            Self::OpenUnderClosedProject => {
                "Close what is still open under it, or make the project active again."
            }
            Self::ContainedReference => "Turn the contains link into a references link.",
            Self::ContainmentNotAllowed => "Move it to an allowed home, or link it instead.",
            Self::DependsOnArea => "Depend on a Project in the Area instead.",
            Self::DerivedFromArea => {
                "Make the Area the node's home, link a Reference as a source of the Area, or remove the link."
            }
            Self::ContainsCycle | Self::DependsOnCycle | Self::DerivedFromCycle => {
                "Remove one edge of the loop."
            }
            Self::SharedEmail => {
                "If they are one person, merge them. If not, open them and take the address off all but one."
            }
            Self::VaultReferenceMalformed => {
                "Open the node and give the reference a known vault and the secret's name."
            }
            Self::VaultReferenceConvertible => {
                "Convert them: the text is saved as references, and the old text stays in Versions."
            }
        }
    }
}

/// What a report item points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    Node,
    Task,
    Person,
}

wire_enum!(RefKind {
    Node => "node",
    Task => "task",
    Person => "person",
});

/// One thing a report item names, enough to show and link it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Ref {
    pub kind: RefKind,
    pub id: Uuid,
    pub label: String,
    /// The node is archived (hidden from lists); for a task, its node is.
    #[serde(default)]
    pub archived: bool,
    /// A task's node, for the link; `None` for nodes and people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<Uuid>,
    /// A task that is done or cancelled: lists keep those in a collapsed
    /// "completed" section, where a link to the task itself can't land.
    #[serde(default)]
    pub closed: bool,
}

impl Ref {
    #[must_use]
    pub fn node(id: Uuid, label: impl Into<String>, archived: bool) -> Self {
        Self {
            kind: RefKind::Node,
            id,
            label: label.into(),
            archived,
            node_id: None,
            closed: false,
        }
    }

    /// `archived` is the task's node's: its link leads to a hidden node.
    #[must_use]
    pub fn task(id: Uuid, label: impl Into<String>, node_id: Uuid, archived: bool) -> Self {
        Self {
            kind: RefKind::Task,
            id,
            label: label.into(),
            archived,
            node_id: Some(node_id),
            closed: false,
        }
    }

    /// Marks a task as done or cancelled (see [`Ref::closed`]).
    #[must_use]
    pub fn with_closed(mut self, closed: bool) -> Self {
        self.closed = closed;
        self
    }

    #[must_use]
    pub fn person(id: Uuid, label: impl Into<String>) -> Self {
        Self {
            kind: RefKind::Person,
            id,
            label: label.into(),
            archived: false,
            node_id: None,
            closed: false,
        }
    }
}

/// One piece of data that breaks a rule: the thing itself, and what else is
/// involved (the node a task is on, the other end of an edge, a loop's
/// other members).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Violation {
    pub subject: Ref,
    /// The first [`RELATED_CAP`] related things.
    #[serde(default)]
    pub related: Vec<Ref>,
    /// How many more related things there are beyond `related`.
    #[serde(default)]
    pub more: u64,
    /// The membership behind a person-on-a-non-Project item, which its
    /// "Remove" fix deletes (#216). `None` for every other rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership: Option<MembershipRef>,
    /// The links behind an edge item, which its fixes act on (#228): each
    /// home of a node with two, the one bad `contains` or `depends_on`, or
    /// a loop's links in order. Empty for every other rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRef>,
    /// What a label-reads-as-another-state item is about (S6a): the label,
    /// the state it reads as and the state the project has. `None` for
    /// every other rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_reading: Option<LabelReadingRef>,
    /// What a still-open-under-a-closed-project item is about (S6b): the
    /// project's state and how much is open under it. `None` for every
    /// other rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_open: Option<StillOpenRef>,
    /// What a derived-from-an-Area item's fixes need (S7a): the kind of
    /// the node that was filed, and whether it has a home. `None` for
    /// every other rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filed: Option<FiledRef>,
    /// What a vault-reference item found in the node's body (#417): why
    /// each reference can't be used, or the plain text that would be
    /// converted. Empty for every other rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vault: Vec<String>,
}

/// A node filed under an Area with a `derived_from` link (S7a).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FiledRef {
    /// The kind of the node the link runs from.
    pub kind: crate::node::NodeType,
    /// Whether it already has a home, as far as the reader may be told
    /// (`GET …/home`'s rule): an editor of the node is told of any home,
    /// one they can't see included; anyone else only of a home they can
    /// see. A fix that makes a home is applied with `POST /edges`, which
    /// refuses a second home and a loop, so a premise that has gone
    /// stale is refused, never applied over the home the node has.
    pub has_home: bool,
}

/// What a derived-from-an-Area link should become (S7a).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilingFix {
    /// The Area becomes the node's home (§3.3: an Area holds Areas,
    /// Projects and Articles), then the link is removed.
    MakeHome,
    /// The node is a Reference, which is never contained (§6.1): the
    /// Area "references" it. The link is converted and turned round.
    LinkAsSource,
    /// It already has a home: the link says nothing more, and is removed.
    Remove,
}

impl FilingFix {
    /// The button's words.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::MakeHome => "Make the Area its home",
            Self::LinkAsSource => "Link as a source of the Area",
            Self::Remove => "Remove the link",
        }
    }
}

impl FiledRef {
    /// The fix that fits: the first one "Fix all" applies.
    #[must_use]
    pub fn fix(&self) -> FilingFix {
        use crate::node::NodeType;
        use crate::ontology::containment_violation;
        if self.kind == NodeType::Reference {
            FilingFix::LinkAsSource
        } else if !self.has_home && containment_violation(&NodeType::Area, &self.kind).is_none() {
            FilingFix::MakeHome
        } else {
            FilingFix::Remove
        }
    }
}

/// A closed project and what is still open on or directly under it (S6b).
/// The "Close them" fix declares `state` again with a confirmation, which
/// is the cascade's catch-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StillOpenRef {
    /// The terminal state the project has.
    pub state: crate::project_state::ProjectState,
    /// Its own open and waiting tasks.
    pub tasks: u32,
    /// Its direct sub-Projects that are not closed, of those the reader
    /// can view. Never a count of hidden ones (§14).
    pub sub_projects: u32,
    /// Whether the reader could close any of what is counted here: they
    /// hold a grant of their own on the project (for its tasks) or on
    /// one of those sub-Projects. It looks one level down, as the counts
    /// do; the cascade itself goes all the way.
    pub can_close: bool,
}

/// A project's status label beside its state (S6a): what the item's fix
/// buttons choose between. The label is its owner's own text, shown only
/// to them: this rule reads the reader's own projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LabelReadingRef {
    pub label: String,
    /// The state the label says or hints at.
    pub reads_as: crate::project_state::ProjectState,
    /// The state the project has, which nobody has declared.
    pub state: crate::project_state::ProjectState,
}

/// One link a fix can act on (#228). Both ends are nodes the reader can
/// see: the report loads only such links (§14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkRef {
    pub id: Uuid,
    pub edge_type: crate::edge::EdgeType,
    pub source: Uuid,
    pub target: Uuid,
    /// The reader owns the source, or the target. Fixes are offered by
    /// ownership, the way a membership's Remove is (#216); the API checks
    /// the real rights, shares included.
    pub source_owned: bool,
    pub target_owned: bool,
}

impl LinkRef {
    fn rights(owned: bool) -> crate::edge::EndRights {
        crate::edge::EndRights {
            edit: owned,
            view: true,
        }
    }

    /// The reader may delete the link (the rule of `DELETE /edges/{id}`).
    #[must_use]
    pub fn removable(&self) -> bool {
        // A machine-owned link is never removed by hand (§6.6): the API
        // answers 422, so no button is offered.
        self.edge_type
            .removable_by(self.source_owned, self.target_owned)
    }

    /// The reader may turn the link into `to` (the rule of
    /// `POST /edges/{id}/convert`, [`crate::edge::convert_ends`]).
    #[must_use]
    pub fn convertible_to(&self, to: &crate::edge::EdgeType) -> bool {
        crate::edge::convert_ends(
            &self.edge_type,
            to,
            false,
            Self::rights(self.source_owned),
            Self::rights(self.target_owned),
        )
        .is_ok()
    }

    /// The reader may turn the link into `to` running the other way
    /// (`reverse` on the same route).
    #[must_use]
    pub fn reversible_to(&self, to: &crate::edge::EdgeType) -> bool {
        crate::edge::convert_ends(
            &self.edge_type,
            to,
            true,
            Self::rights(self.source_owned),
            Self::rights(self.target_owned),
        )
        .is_ok()
    }

    /// Whether the reader could apply `fix` to this derived-from-an-Area
    /// link: the calls it makes would pass. Making a home writes on both
    /// ends (§6.1); the source link is written on the Area.
    #[must_use]
    pub fn filing_fix_allowed(&self, fix: FilingFix) -> bool {
        match fix {
            FilingFix::MakeHome => self.source_owned && self.target_owned,
            FilingFix::LinkAsSource => self.reversible_to(&crate::edge::EdgeType::References),
            FilingFix::Remove => self.removable(),
        }
    }
}

/// The membership a person item stands for (#216).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MembershipRef {
    pub id: Uuid,
    /// The reader owns the node. Removing a membership needs the node's
    /// owner, so the fix is offered only then.
    pub node_owned: bool,
}

impl Violation {
    /// Keeps the first [`RELATED_CAP`] related things and counts the rest.
    #[must_use]
    pub fn new(subject: Ref, mut related: Vec<Ref>) -> Self {
        let more = related.len().saturating_sub(RELATED_CAP) as u64;
        related.truncate(RELATED_CAP);
        Self {
            subject,
            related,
            more,
            membership: None,
            links: Vec::new(),
            label_reading: None,
            still_open: None,
            filed: None,
            vault: Vec::new(),
        }
    }

    /// Says what a vault-reference item found (#417).
    #[must_use]
    pub fn with_vault(mut self, found: Vec<String>) -> Self {
        self.vault = found;
        self
    }

    /// Says what a derived-from-an-Area item's fixes need (S7a).
    #[must_use]
    pub fn with_filed(mut self, filed: FiledRef) -> Self {
        self.filed = Some(filed);
        self
    }

    /// Says what a still-open-under-a-closed-project item is about (see
    /// [`Violation::still_open`]).
    #[must_use]
    pub fn with_still_open(mut self, still_open: StillOpenRef) -> Self {
        self.still_open = Some(still_open);
        self
    }

    /// Says what a label-reads-as-another-state item is about (see
    /// [`Violation::label_reading`]).
    #[must_use]
    pub fn with_label_reading(mut self, reading: LabelReadingRef) -> Self {
        self.label_reading = Some(reading);
        self
    }

    /// Names the links behind an edge item (see [`Violation::links`]).
    /// Only links whose two ends the item names are kept, so every link
    /// can be shown and acted on: past [`RELATED_CAP`], a long loop's
    /// unnamed hops and a node's unlisted homes drop out with their nodes.
    #[must_use]
    pub fn with_links(mut self, links: Vec<LinkRef>) -> Self {
        let named = |id: Uuid| id == self.subject.id || self.related.iter().any(|r| r.id == id);
        self.links = links
            .into_iter()
            .filter(|l| named(l.source) && named(l.target))
            .collect();
        self
    }

    /// Names the membership behind a person item and whether the reader
    /// owns its node (see [`Violation::membership`]).
    #[must_use]
    pub fn with_membership(mut self, id: Uuid, node_owned: bool) -> Self {
        self.membership = Some(MembershipRef { id, node_owned });
        self
    }
}

/// One rule's findings for the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RuleReport {
    pub rule: RuleId,
    /// How many items break the rule, exactly.
    pub count: u64,
    /// The first [`ITEM_CAP`] of them.
    pub items: Vec<Violation>,
}

impl RuleReport {
    /// Counts every item and keeps the first [`ITEM_CAP`]: for rules
    /// computed in Rust, which hold every item anyway.
    #[must_use]
    pub fn new(rule: RuleId, mut items: Vec<Violation>) -> Self {
        let count = items.len() as u64;
        items.truncate(ITEM_CAP);
        Self { rule, count, items }
    }

    /// An exact `count` (a SQL `COUNT(*)`) with the items fetched under a
    /// `LIMIT` of [`ITEM_CAP`], so a large rule never loads every row.
    #[must_use]
    pub fn with_count(rule: RuleId, count: u64, mut items: Vec<Violation>) -> Self {
        items.truncate(ITEM_CAP);
        Self { rule, count, items }
    }
}

/// The caller's report: one entry per rule, in [`RuleId::ALL`] order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DataHealthReport {
    pub rules: Vec<RuleReport>,
}

/// One rule's count across the installation, for the admin view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RuleCount {
    pub rule: RuleId,
    pub count: u64,
}

/// What a whole graph breaks, as counts per rule in [`RuleId::ALL`] order,
/// zero counts left out: the restore preview's warning (#224). It holds
/// counts only, never ids or titles. `kinds` maps each node to its kind;
/// an edge with an end missing from it is skipped.
///
/// It counts the way the report does: a loop is one per tangle of edges.
/// A `related_to` stored both ways and a second home are no rule breaks
/// any more: the database can't hold them, and restore folds them
/// (#226, #228).
#[must_use]
pub fn graph_rule_counts(
    kinds: &std::collections::HashMap<Uuid, crate::node::NodeType>,
    edges: &[(Uuid, Uuid, crate::edge::EdgeType)],
) -> Vec<(RuleId, usize)> {
    use crate::edge::EdgeType;
    use crate::node::NodeType;
    use crate::ontology::{ContainmentRule, containment_violation, cyclic_components};
    use std::collections::HashMap;

    let known: Vec<_> = edges
        .iter()
        .filter_map(|(s, t, e)| Some((*s, *t, e, kinds.get(s)?, kinds.get(t)?)))
        .collect();
    let of_type = |want: &EdgeType| -> Vec<(Uuid, Uuid)> {
        known
            .iter()
            .filter(|k| k.2 == want)
            .map(|k| (k.0, k.1))
            .collect()
    };
    let mut counts: HashMap<RuleId, usize> = HashMap::new();
    let mut bump = |rule: RuleId, n: usize| *counts.entry(rule).or_default() += n;

    for (_, _, _, parent_kind, child_kind) in known.iter().filter(|k| *k.2 == EdgeType::Contains) {
        match containment_violation(parent_kind, child_kind) {
            Some(ContainmentRule::ContainedReference) => bump(RuleId::ContainedReference, 1),
            Some(ContainmentRule::NotAllowed) => bump(RuleId::ContainmentNotAllowed, 1),
            None => {}
        }
    }
    bump(
        RuleId::DependsOnArea,
        known
            .iter()
            .filter(|k| *k.2 == EdgeType::DependsOn && *k.4 == NodeType::Area)
            .count(),
    );
    bump(
        RuleId::DerivedFromArea,
        known
            .iter()
            .filter(|k| *k.2 == EdgeType::DerivedFrom && *k.4 == NodeType::Area)
            .count(),
    );
    for (edge_type, rule) in [
        (EdgeType::Contains, RuleId::ContainsCycle),
        (EdgeType::DependsOn, RuleId::DependsOnCycle),
        (EdgeType::DerivedFrom, RuleId::DerivedFromCycle),
    ] {
        bump(rule, cyclic_components(&of_type(&edge_type)).len());
    }

    RuleId::ALL
        .iter()
        .filter_map(|r| counts.get(r).filter(|&&n| n > 0).map(|&n| (*r, n)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: u128) -> Violation {
        Violation::new(
            Ref::node(Uuid::from_u128(n), format!("n{n}"), false),
            vec![],
        )
    }

    #[test]
    fn a_huge_loop_lists_a_few_members_and_counts_the_rest() {
        let members: Vec<Ref> = (0..(RELATED_CAP as u128 + 5))
            .map(|n| Ref::node(Uuid::from_u128(n), "m", false))
            .collect();
        let v = Violation::new(Ref::node(Uuid::nil(), "s", false), members);
        assert_eq!(v.related.len(), RELATED_CAP);
        assert_eq!(v.more, 5);
        let small = Violation::new(Ref::node(Uuid::nil(), "s", false), vec![]);
        assert_eq!(small.more, 0);
    }

    #[test]
    fn a_counted_report_keeps_the_sql_count_and_caps_items() {
        let items: Vec<Violation> = (0..(ITEM_CAP as u128 + 1)).map(item).collect();
        let r = RuleReport::with_count(RuleId::TaskOnNonProject, 9_999, items);
        assert_eq!(r.count, 9_999);
        assert_eq!(r.items.len(), ITEM_CAP);
    }

    /// S5c: a task always has a node (migration 054), so "Tasks with no
    /// Project" is no rule any more. A report an older release cached
    /// still names it, and can't be read: `sw.js` evicts those (v19).
    #[test]
    fn a_task_with_no_project_is_no_longer_a_rule() {
        assert!(serde_json::from_str::<RuleId>(r#""orphan_task""#).is_err());
        assert!(serde_json::from_str::<RuleId>(r#""task_on_non_project""#).is_ok());
        assert!(RuleId::ALL.iter().all(|r| r.as_str() != "orphan_task"));
    }

    #[test]
    fn every_rule_is_explained_with_its_section_and_a_hint() {
        for rule in RuleId::ALL {
            assert!(!rule.title().is_empty(), "{}", rule.as_str());
            assert!(rule.section().starts_with('§'), "{}", rule.as_str());
            assert!(rule.explanation().ends_with('.'), "{}", rule.as_str());
            assert!(rule.fix_hint().ends_with('.'), "{}", rule.as_str());
        }
    }

    #[test]
    fn the_page_and_the_api_refusal_say_the_same_thing() {
        // #216: a 422 and the Data health card for the same rule must not
        // drift apart.
        use crate::ontology::Capability;
        for (rule, cap) in [
            (RuleId::TaskOnNonProject, Capability::Tasks),
            (RuleId::MembershipOnNonProject, Capability::People),
            (RuleId::StatusOnNonProject, Capability::ProjectStatus),
        ] {
            let refusal = cap.refusal();
            let sentence = format!("O{}.", &refusal[1..]);
            assert_eq!(rule.explanation(), sentence, "{}", rule.as_str());
        }
    }

    #[test]
    fn a_long_report_keeps_the_exact_count_and_the_first_items() {
        let items: Vec<Violation> = (0..(ITEM_CAP as u128 + 37)).map(item).collect();
        let report = RuleReport::new(RuleId::TaskOnNonProject, items);
        assert_eq!(report.count, ITEM_CAP as u64 + 37);
        assert_eq!(report.items.len(), ITEM_CAP);
        assert_eq!(report.items[0], item(0), "the first ones, in order");

        let short = RuleReport::new(RuleId::TaskOnNonProject, vec![item(1)]);
        assert_eq!((short.count, short.items.len()), (1, 1));
    }

    #[test]
    fn a_ref_round_trips_and_omits_an_empty_node_link() {
        let task = Ref::task(Uuid::from_u128(1), "t", Uuid::from_u128(2), true);
        let json = serde_json::to_value(&task).expect("ser");
        assert_eq!(json["kind"], "task");
        assert_eq!(json["archived"], true, "the task's node is archived");
        assert_eq!(serde_json::from_value::<Ref>(json).expect("de"), task);
        let node = serde_json::to_value(Ref::node(Uuid::from_u128(3), "n", true)).expect("ser");
        assert!(node.get("node_id").is_none());
        assert_eq!(node["archived"], true);
    }

    #[test]
    fn a_links_fixes_follow_the_apis_rules() {
        use crate::edge::EdgeType::{self, *};
        let link = |edge_type: EdgeType, source_owned: bool, target_owned: bool| LinkRef {
            id: Uuid::nil(),
            edge_type,
            source: Uuid::from_u128(1),
            target: Uuid::from_u128(2),
            source_owned,
            target_owned,
        };
        // The child's owner may free a home and relate it, not reference it.
        let freed = link(Contains, false, true);
        assert!(freed.removable());
        assert!(freed.convertible_to(&RelatedTo));
        assert!(!freed.convertible_to(&References));
        // The parent's owner may do all three.
        let parent = link(Contains, true, false);
        assert!(parent.removable() && parent.convertible_to(&References));
        // A dependency is its source's alone.
        let dep = link(DependsOn, false, true);
        assert!(!dep.removable() && !dep.convertible_to(&RelatedTo));
        assert!(link(DependsOn, true, false).removable());
        // Never to a structural type.
        assert!(!parent.convertible_to(&DependsOn));
        // A wiki link is the machine's (§6.6; #281, 2.1): its owner on both
        // ends still gets no Remove and no Convert.
        let wiki = link(WikiLink, true, true);
        assert!(!wiki.removable());
        assert!(!wiki.convertible_to(&References) && !wiki.convertible_to(&RelatedTo));
    }

    #[test]
    fn an_item_keeps_only_links_whose_ends_it_names() {
        // A loop 0 → 1 → … → n → 0 longer than the cap: the hops past the
        // last listed node can't be named, so they aren't listed either.
        let n = RELATED_CAP as u128 + 3;
        let hop = |i: u128| LinkRef {
            id: Uuid::from_u128(1000 + i),
            edge_type: crate::edge::EdgeType::DependsOn,
            source: Uuid::from_u128(i),
            target: Uuid::from_u128((i + 1) % (n + 1)),
            source_owned: true,
            target_owned: true,
        };
        let members = (1..=n)
            .map(|i| Ref::node(Uuid::from_u128(i), "m", false))
            .collect();
        let v = Violation::new(Ref::node(Uuid::from_u128(0), "s", false), members)
            .with_links((0..=n).map(hop).collect());
        assert_eq!(v.links.len(), RELATED_CAP, "0→1 … 19→20, all named");
        assert!(v.links.iter().all(|l| l.target != Uuid::from_u128(0)));
        // A short loop keeps every hop, the one back included.
        let short = Violation::new(
            Ref::node(Uuid::from_u128(0), "s", false),
            vec![Ref::node(Uuid::from_u128(1), "m", false)],
        )
        .with_links(vec![
            LinkRef {
                target: Uuid::from_u128(1),
                source: Uuid::from_u128(0),
                ..hop(0)
            },
            LinkRef {
                source: Uuid::from_u128(1),
                target: Uuid::from_u128(0),
                ..hop(1)
            },
        ]);
        assert_eq!(short.links.len(), 2);
        let json = serde_json::to_value(item(2)).expect("ser");
        assert!(json.get("links").is_none(), "omitted when empty");
    }

    #[test]
    fn graph_rule_counts_counts_each_rule_like_the_report() {
        use crate::edge::EdgeType::*;
        use crate::node::NodeType::{self, *};
        let id = Uuid::from_u128;
        let kinds: std::collections::HashMap<Uuid, NodeType> = [
            (id(1), Area),
            (id(2), Area),
            (id(3), Project),
            (id(4), Reference),
            (id(5), Article),
            (id(6), Project),
        ]
        .into_iter()
        .collect();
        let edges = vec![
            (id(1), id(3), Contains),  // fine
            (id(2), id(3), Contains),  // a second home: folded on restore, not a rule
            (id(1), id(4), Contains),  // a contained Reference
            (id(5), id(6), Contains),  // an Article can't be a home
            (id(3), id(1), DependsOn), // on an Area
            (id(3), id(6), DependsOn), // fine
            (id(6), id(3), DependsOn), // closes a loop with the line above
            (id(3), id(6), RelatedTo),
            (id(6), id(3), RelatedTo), // both ways: merged on restore, not a rule
            (id(5), id(4), DerivedFrom), // fine
            (id(3), id(1), DerivedFrom), // "from" an Area: filing, not an origin
            (id(4), id(2), DerivedFrom), // and again
            (id(1), id(9), Contains),  // unknown end: skipped
            (id(4), id(5), WikiLink),  // mentions are never a violation
        ];
        assert_eq!(
            graph_rule_counts(&kinds, &edges),
            vec![
                (RuleId::ContainedReference, 1),
                (RuleId::ContainmentNotAllowed, 1),
                (RuleId::DependsOnArea, 1),
                (RuleId::DerivedFromArea, 2),
                (RuleId::DependsOnCycle, 1),
            ]
        );
        assert!(graph_rule_counts(&kinds, &[]).is_empty());
    }

    /// S7a: a "derived from an Area" link was filing. What it becomes
    /// depends on the node that was filed, and each fix is offered only
    /// where its calls would pass.
    #[test]
    fn a_node_filed_under_an_area_gets_the_fix_that_fits() {
        use crate::edge::EdgeType::DerivedFrom;
        use crate::node::NodeType::*;
        let filed = |kind, has_home| FiledRef { kind, has_home };
        // A Reference is never contained: the Area references it.
        assert_eq!(filed(Reference, false).fix(), FilingFix::LinkAsSource);
        assert_eq!(filed(Reference, true).fix(), FilingFix::LinkAsSource);
        // What an Area may hold, with no home yet, goes home.
        for kind in [Project, Article, Area] {
            assert_eq!(
                filed(kind.clone(), false).fix(),
                FilingFix::MakeHome,
                "{kind:?}"
            );
            // One that has a home keeps it: the link is just removed.
            assert_eq!(
                filed(kind.clone(), true).fix(),
                FilingFix::Remove,
                "{kind:?}"
            );
        }

        let link = |source_owned, target_owned| LinkRef {
            id: Uuid::nil(),
            edge_type: DerivedFrom,
            source: Uuid::from_u128(1),
            target: Uuid::from_u128(2),
            source_owned,
            target_owned,
        };
        let both = link(true, true);
        for fix in [
            FilingFix::MakeHome,
            FilingFix::LinkAsSource,
            FilingFix::Remove,
        ] {
            assert!(both.filing_fix_allowed(fix), "{fix:?}");
        }
        // The node's owner alone may remove the link, and nothing that
        // writes on the Area.
        let mine = link(true, false);
        assert!(mine.filing_fix_allowed(FilingFix::Remove));
        assert!(!mine.filing_fix_allowed(FilingFix::MakeHome));
        assert!(!mine.filing_fix_allowed(FilingFix::LinkAsSource));
        // The Area's owner alone has no say over the node's link.
        let theirs = link(false, true);
        for fix in [
            FilingFix::MakeHome,
            FilingFix::LinkAsSource,
            FilingFix::Remove,
        ] {
            assert!(!theirs.filing_fix_allowed(fix), "{fix:?}");
        }
        // The rule says what the refusal says.
        assert!(
            RuleId::DerivedFromArea
                .explanation()
                .starts_with("Nothing is derived from an Area")
        );
        assert!(
            crate::ontology::EdgeRefusal::DerivedFromArea
                .message()
                .starts_with("nothing is derived from an Area")
        );
    }
}
