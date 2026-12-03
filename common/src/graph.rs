use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use std::collections::HashSet;

use uuid::Uuid;

use crate::edge::Edge;
use crate::id::{CompanyId, NodeId, PersonId, TagId, TaskId};
use crate::node::{NodeStatus, NodeType};
use crate::task::TaskStatus;

/// Everything the graph view draws, in one response (`GET /api/graph`,
/// performance P1). It replaced paging through `GET /nodes`, whose rows
/// carry every body: 15.7 MB at ten times today's data, for a view that
/// shows a title and a 100-character preview.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GraphData {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<Edge>,
    pub positions: Vec<NodePosition>,
    /// S13 (#390): the caller's **own** People, never another account's
    /// (no admin bypass).
    #[serde(default)]
    pub people: Vec<GraphPerson>,
    /// The caller's own Companies, as for People.
    #[serde(default)]
    pub companies: Vec<GraphCompany>,
    /// Tasks still to do on the nodes drawn, under the nodes' rule of
    /// sight. Never a trashed task.
    #[serde(default)]
    pub tasks: Vec<GraphTask>,
    /// The stored relations, projected (ONTOLOGY §12): memberships of the
    /// caller's people, their links to companies, and tasks to their node.
    #[serde(default)]
    pub links: Vec<GraphLink>,
    /// The caller's own kept places for the vertices above
    /// (`drawn_positions`).
    #[serde(default)]
    pub vertex_positions: Vec<VertexPosition>,
}

/// A person as the graph draws them: their name, nothing of their card.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GraphPerson {
    pub id: PersonId,
    pub name: String,
}

/// A company as the graph draws it: its name.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GraphCompany {
    pub id: CompanyId,
    pub name: String,
}

/// A task as the graph draws it: on its node, with its state.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GraphTask {
    pub id: TaskId,
    pub node_id: NodeId,
    pub title: String,
    pub status: TaskStatus,
}

/// What a link stands for. Each is a row that already exists: nothing is
/// stored as a relation for the graph (§12).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// Person → Project (`node_people`), labelled with the role.
    Member,
    /// Person → company (`person_companies`), labelled with the title.
    WorksAt,
    /// Task → its node (`node_tasks.node_id`).
    TaskOf,
}

impl LinkKind {
    /// The words the graph shows for a link with no label of its own.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Member => "member of",
            Self::WorksAt => "works at",
            Self::TaskOf => "task of",
        }
    }
}

/// A link between two vertices, by id. `from` is the person or the task;
/// `to` the Project, the company or the task's node.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GraphLink {
    pub kind: LinkKind,
    #[schema(value_type = String)]
    pub from: Uuid,
    #[schema(value_type = String)]
    pub to: Uuid,
    /// A role or a title: text its owner typed.
    #[serde(default)]
    pub label: Option<String>,
}

/// Which kind of vertex a kept place is for.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VertexKind {
    Person,
    Company,
    Task,
}

impl VertexKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Company => "company",
            Self::Task => "task",
        }
    }
}

/// A place in one account's graph for a person, a company or a task.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct VertexPosition {
    pub kind: VertexKind,
    #[schema(value_type = String)]
    pub id: Uuid,
    pub x: f64,
    pub y: f64,
}

/// `PUT /graph/vertex-positions`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SaveVertexPositionsRequest {
    pub positions: Vec<VertexPosition>,
}

/// The kept places worth answering: those of a vertex that is drawn. A
/// place kept for a task the reader can no longer see, or one that is done,
/// stays stored (it comes back if the task does) but is not answered.
#[must_use]
pub fn drawn_positions(
    kept: Vec<VertexPosition>,
    people: &[GraphPerson],
    companies: &[GraphCompany],
    tasks: &[GraphTask],
) -> Vec<VertexPosition> {
    let drawn: HashSet<(VertexKind, Uuid)> = people
        .iter()
        .map(|p| (VertexKind::Person, p.id.0))
        .chain(companies.iter().map(|c| (VertexKind::Company, c.id.0)))
        .chain(tasks.iter().map(|t| (VertexKind::Task, t.id.0)))
        .collect();
    kept.into_iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite() && drawn.contains(&(p.kind, p.id)))
        .collect()
}

/// Links whose two ends are both drawn. A membership of a node the reader
/// can't see, or a task whose node is not in the graph, is left out.
#[must_use]
pub fn drawn_links(links: Vec<GraphLink>, data: &GraphData) -> Vec<GraphLink> {
    let nodes: HashSet<Uuid> = data.nodes.iter().map(|n| n.id.0).collect();
    let people: HashSet<Uuid> = data.people.iter().map(|p| p.id.0).collect();
    let companies: HashSet<Uuid> = data.companies.iter().map(|c| c.id.0).collect();
    let tasks: HashSet<Uuid> = data.tasks.iter().map(|t| t.id.0).collect();
    links
        .into_iter()
        .filter(|l| match l.kind {
            LinkKind::Member => people.contains(&l.from) && nodes.contains(&l.to),
            LinkKind::WorksAt => people.contains(&l.from) && companies.contains(&l.to),
            LinkKind::TaskOf => tasks.contains(&l.from) && nodes.contains(&l.to),
        })
        .collect()
}

/// A node as the graph shows it: no body, a short plain-text preview.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GraphNode {
    pub id: NodeId,
    pub title: String,
    pub node_type: NodeType,
    pub status: NodeStatus,
    pub pinned: bool,
    pub tags: Vec<GraphTag>,
    /// `markdown::plain_preview` of the body, at most `GRAPH_PREVIEW_CHARS`.
    pub preview: Option<String>,
}

/// A tag dot: the graph filters by id and draws the colour.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct GraphTag {
    pub id: TagId,
    pub color: String,
}

/// The hover preview's length, in characters.
pub const GRAPH_PREVIEW_CHARS: usize = 100;

/// Which of the new kinds the graph view shows (its legend's toggles).
/// Tasks start hidden (owner decision, #390): a busy graph does not change
/// on upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VertexFilter {
    pub people: bool,
    pub companies: bool,
    pub tasks: bool,
}

impl Default for VertexFilter {
    fn default() -> Self {
        Self {
            people: true,
            companies: true,
            tasks: false,
        }
    }
}

/// A person, a company or a task as the view draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnVertex {
    pub kind: VertexKind,
    pub id: Uuid,
    pub name: String,
    /// Where opening it goes: the person's or the company's page, or the
    /// task's row on its node's page.
    pub href: String,
    /// A task that is waiting (§9.3) says so on its icon.
    pub waiting: bool,
}

impl VertexKind {
    /// The words a screen reader hears before the name.
    #[must_use]
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Company => "Company",
            Self::Task => "Task",
        }
    }
}

/// The vertices the view draws: the kinds the filter shows, and a task only
/// while its node is drawn (`visible_nodes`: the nodes left after the
/// view's own filters). In order: people, companies, tasks.
#[must_use]
pub fn drawn_vertices(
    data: &GraphData,
    filter: VertexFilter,
    visible_nodes: &HashSet<Uuid>,
) -> Vec<DrawnVertex> {
    let people = data
        .people
        .iter()
        .filter(|_| filter.people)
        .map(|p| DrawnVertex {
            kind: VertexKind::Person,
            id: p.id.0,
            name: p.name.clone(),
            href: format!("/people/{}", p.id.0),
            waiting: false,
        });
    let companies = data
        .companies
        .iter()
        .filter(|_| filter.companies)
        .map(|c| DrawnVertex {
            kind: VertexKind::Company,
            id: c.id.0,
            name: c.name.clone(),
            href: format!("/companies/{}", c.id.0),
            waiting: false,
        });
    let tasks = data
        .tasks
        .iter()
        .filter(|t| filter.tasks && visible_nodes.contains(&t.node_id.0))
        .map(|t| DrawnVertex {
            kind: VertexKind::Task,
            id: t.id.0,
            name: t.title.clone(),
            href: format!("/nodes/{}?task={}", t.node_id.0, t.id.0),
            waiting: t.status == TaskStatus::Waiting,
        });
    people.chain(companies).chain(tasks).collect()
}

/// The links the view draws: both ends on screen, nodes or vertices.
#[must_use]
pub fn shown_links<'a>(links: &'a [GraphLink], on_screen: &HashSet<Uuid>) -> Vec<&'a GraphLink> {
    links
        .iter()
        .filter(|l| on_screen.contains(&l.from) && on_screen.contains(&l.to))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NodePosition {
    pub node_id: NodeId,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavePositionRequest {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavePositionsRequest {
    pub positions: Vec<(NodeId, f64, f64)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(n: u128) -> GraphPerson {
        GraphPerson {
            id: PersonId(Uuid::from_u128(n)),
            name: format!("p{n}"),
        }
    }

    fn task(n: u128, node: u128) -> GraphTask {
        GraphTask {
            id: TaskId(Uuid::from_u128(n)),
            node_id: NodeId(Uuid::from_u128(node)),
            title: format!("t{n}"),
            status: TaskStatus::Open,
        }
    }

    fn node(n: u128) -> GraphNode {
        GraphNode {
            id: NodeId(Uuid::from_u128(n)),
            title: format!("n{n}"),
            node_type: NodeType::Project,
            status: NodeStatus::Draft,
            pinned: false,
            tags: vec![],
            preview: None,
        }
    }

    fn at(kind: VertexKind, n: u128) -> VertexPosition {
        VertexPosition {
            kind,
            id: Uuid::from_u128(n),
            x: 1.0,
            y: 2.0,
        }
    }

    #[test]
    fn only_the_places_of_drawn_vertices_are_answered_by_kind() {
        let people = [person(1)];
        let companies = [GraphCompany {
            id: CompanyId(Uuid::from_u128(2)),
            name: "c".into(),
        }];
        let tasks = [task(3, 9)];
        let kept = vec![
            at(VertexKind::Person, 1),
            at(VertexKind::Company, 2),
            at(VertexKind::Task, 3),
            // A task no longer drawn (done, or its node hidden now).
            at(VertexKind::Task, 4),
            // The same id under another kind is not the same vertex.
            at(VertexKind::Company, 1),
            VertexPosition {
                x: f64::NAN,
                ..at(VertexKind::Person, 1)
            },
        ];
        let shown = drawn_positions(kept, &people, &companies, &tasks);
        assert_eq!(
            shown,
            vec![
                at(VertexKind::Person, 1),
                at(VertexKind::Company, 2),
                at(VertexKind::Task, 3)
            ]
        );
    }

    #[test]
    fn a_link_is_drawn_only_when_both_its_ends_are() {
        let data = GraphData {
            nodes: vec![node(10)],
            edges: vec![],
            positions: vec![],
            people: vec![person(1)],
            companies: vec![GraphCompany {
                id: CompanyId(Uuid::from_u128(2)),
                name: "c".into(),
            }],
            tasks: vec![task(3, 10)],
            links: vec![],
            vertex_positions: vec![],
        };
        let link = |kind, from: u128, to: u128| GraphLink {
            kind,
            from: Uuid::from_u128(from),
            to: Uuid::from_u128(to),
            label: None,
        };
        let all = vec![
            link(LinkKind::Member, 1, 10),
            link(LinkKind::Member, 1, 11),
            link(LinkKind::WorksAt, 1, 2),
            link(LinkKind::WorksAt, 5, 2),
            link(LinkKind::TaskOf, 3, 10),
            link(LinkKind::TaskOf, 4, 10),
            // A kind's ends are read as that kind: a person is no node.
            link(LinkKind::Member, 1, 1),
        ];
        assert_eq!(
            drawn_links(all, &data),
            vec![
                link(LinkKind::Member, 1, 10),
                link(LinkKind::WorksAt, 1, 2),
                link(LinkKind::TaskOf, 3, 10),
            ]
        );
    }

    #[test]
    fn an_older_answer_with_nodes_only_still_reads() {
        let json = r#"{"nodes":[],"edges":[],"positions":[]}"#;
        let data: GraphData = serde_json::from_str(json).unwrap();
        assert!(data.people.is_empty() && data.links.is_empty());
        assert_eq!(
            serde_json::to_value(VertexKind::Company).unwrap(),
            serde_json::json!("company")
        );
        assert_eq!(
            serde_json::to_value(LinkKind::WorksAt).unwrap(),
            serde_json::json!("works_at")
        );
    }

    #[test]
    fn the_view_draws_the_kinds_its_legend_shows_and_a_task_only_with_its_node() {
        let mut data = GraphData {
            nodes: vec![node(10), node(11)],
            edges: vec![],
            positions: vec![],
            people: vec![person(1)],
            companies: vec![GraphCompany {
                id: CompanyId(Uuid::from_u128(2)),
                name: "Acme".into(),
            }],
            tasks: vec![task(3, 10), task(4, 11)],
            links: vec![],
            vertex_positions: vec![],
        };
        data.tasks[1].status = TaskStatus::Waiting;
        let both: HashSet<Uuid> = [10, 11].map(Uuid::from_u128).into();
        let ids = |f: VertexFilter, nodes: &HashSet<Uuid>| -> Vec<(VertexKind, u128)> {
            drawn_vertices(&data, f, nodes)
                .into_iter()
                .map(|v| (v.kind, v.id.as_u128()))
                .collect()
        };
        // Tasks start hidden.
        assert_eq!(
            ids(VertexFilter::default(), &both),
            vec![(VertexKind::Person, 1), (VertexKind::Company, 2)]
        );
        let all = VertexFilter {
            tasks: true,
            ..VertexFilter::default()
        };
        assert_eq!(ids(all, &both).len(), 4);
        // A task whose node is filtered out goes with it.
        let one: HashSet<Uuid> = [Uuid::from_u128(10)].into();
        assert_eq!(
            ids(all, &one),
            vec![
                (VertexKind::Person, 1),
                (VertexKind::Company, 2),
                (VertexKind::Task, 3)
            ]
        );
        let none = VertexFilter {
            people: false,
            companies: false,
            tasks: false,
        };
        assert!(ids(none, &both).is_empty());

        let drawn = drawn_vertices(&data, all, &both);
        assert_eq!(drawn[0].href, format!("/people/{}", Uuid::from_u128(1)));
        assert_eq!(drawn[1].href, format!("/companies/{}", Uuid::from_u128(2)));
        assert_eq!(
            drawn[3].href,
            format!("/nodes/{}?task={}", Uuid::from_u128(11), Uuid::from_u128(4))
        );
        assert!(!drawn[2].waiting && drawn[3].waiting);
    }

    #[test]
    fn a_link_is_shown_only_while_both_its_ends_are_on_screen() {
        let links = vec![
            GraphLink {
                kind: LinkKind::Member,
                from: Uuid::from_u128(1),
                to: Uuid::from_u128(10),
                label: None,
            },
            GraphLink {
                kind: LinkKind::TaskOf,
                from: Uuid::from_u128(3),
                to: Uuid::from_u128(10),
                label: None,
            },
        ];
        let on: HashSet<Uuid> = [1, 10].map(Uuid::from_u128).into();
        let shown: Vec<LinkKind> = shown_links(&links, &on).iter().map(|l| l.kind).collect();
        assert_eq!(shown, vec![LinkKind::Member]);
    }
}
