//! Integration tests for the Axum router.
//!
//! These tests build the full production router (minus a live database) and
//! send requests through it via `tower::ServiceExt::oneshot`, verifying HTTP
//! status codes, JSON shape, and route registration.
//!
//! ## Design constraints
//! * No live database — `PgPool::connect_lazy` defers the TCP dial until the
//!   first query.  Routes that hit the DB return a "degraded" payload rather
//!   than the happy path; we only assert HTTP status codes here.
//! * No OIDC — `state.oidc = None`.  The `require_auth` middleware returns
//!   `500 Internal Server Error` ("OIDC not configured") for every protected
//!   route, which is distinct from `404 Not Found`.  We exploit this to
//!   verify that every route is **registered** without setting up real auth.
//! * Handler-level authorization: `claims_app` mounts one router slice with
//!   injected `AuthClaims`, so the real handlers run against the stub repos.
//!   The "Authorization world" fixture (nodes, roles, permission rows, tasks)
//!   backs the authZ tests; a write a handler should have refused panics in
//!   the stub, so a missing check can't pass on status code alone.
//! * Rate limiter — `SmartIpKeyExtractor` needs at least one of
//!   `X-Real-IP`, `X-Forwarded-For`, or `ConnectInfo<SocketAddr>`.
//!   All requests to rate-limited routes include `X-Forwarded-For: 127.0.0.1`.

use common::when::{Date, Timestamp};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use axum_extra::extract::cookie::Key;
use common::{
    EmberTroveError,
    activity::{ActivityAction, ActivityEntry},
    attachment::Attachment,
    backup::BackupJob,
    edge::{CreateEdgeRequest, Edge, EdgeWithTitles},
    favorite::{CreateFavoriteRequest, Favorite},
    graph::NodePosition,
    id::{AttachmentId, EdgeId, FavoriteId, NodeId, PermissionId, TagId, TaskId, TemplateId},
    id::{NodeLinkId, SearchPresetId, WebhookId},
    node::{
        CreateNodeRequest, Node, NodeListParams, NodeStatus, NodeTitleEntry, NodeType,
        UpdateNodeRequest,
    },
    node_link::{CreateNodeLinkRequest, NodeLink, UpdateNodeLinkRequest},
    note::{CreateNoteRequest, FeedNote, Note},
    permission::{GrantPermissionRequest, Permission, PermissionRole},
    project_state::ProjectState,
    search::{CreateSearchPresetRequest, SearchPreset, SearchQuery, SearchResponse},
    tag::{CreateTagRequest, Tag, UpdateTagRequest},
    task::{
        CreateTaskRequest, MyDayTask, Task, TaskCounts, TaskPriority, TaskStatus, UpdateTaskRequest,
    },
    template::{CreateTemplateRequest, NodeTemplate, UpdateTemplateRequest},
    webhook::{CreateWebhookRequest, UpdateWebhookRequest, Webhook},
};
use http_body_util::BodyExt;
use tower::ServiceExt;
use uuid::Uuid;

use crate::{
    auth::AuthConfig,
    config::Config,
    object_store::NullObjectStore,
    repo::{
        activity::ActivityRepo, attachment::AttachmentRepo, backup::BackupRepo, edge::EdgeRepo,
        favorite::FavoriteRepo, graph::GraphRepo, node::NodeRepo, node_link::NodeLinkRepo,
        node_version::NodeVersionRepo, note::NoteRepo, permission::PermissionRepo, pkce::PkceRepo,
        search::SearchRepo, search_presets::SearchPresetRepo, tag::TagRepo, task::TaskRepo,
        template::TemplateRepo, webhook::WebhookRepo,
    },
    routes::build_router,
    state::AppState,
};

// ── Stub repo implementations ─────────────────────────────────────────────────
// Most methods panic with `unimplemented!()`: they are never reached because
// the auth middleware short-circuits every protected request when oidc = None.
// Handler tests that inject claims (`claims_app`) get canned data instead —
// the restore flow, export, and the "Authorization world"
// below that the authZ tests run against.

struct StubNodeRepo;
#[async_trait]
impl NodeRepo for StubNodeRepo {
    async fn create(&self, _: &str, _: CreateNodeRequest) -> Result<Node, EmberTroveError> {
        unimplemented!()
    }
    async fn duplicate(
        &self,
        _: &str,
        _: CreateNodeRequest,
        _: NodeId,
    ) -> Result<Node, EmberTroveError> {
        unimplemented!()
    }
    async fn restore_body(
        &self,
        _: NodeId,
        _: String,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<Node, EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, id: NodeId) -> Result<Node, EmberTroveError> {
        // Canonical owners for the authz world: the creator of AZ_OWNED_NODE is
        // "creator" (test-sub holds a *granted* Owner row there).
        let (owner, node_type) = match id.0.as_u128() {
            AZ_OWNED_NODE => ("creator", NodeType::Article),
            AZ_EDIT_NODE | AZ_VIEW_NODE | AZ_FOREIGN_NODE => ("someone-else", NodeType::Article),
            AZ_MY_PROJECT | AZ_ARCHIVED_PROJECT | AZ_PARKED_PROJECT | AZ_CLOSED_PROJECT
            | AZ_TASKS_PROJECT => ("test-sub", NodeType::Project),
            AZ_VIEW_PROJECT | AZ_SHARED_PROJECT | AZ_OTHER_SHARED_PROJECT => {
                ("someone-else", NodeType::Project)
            }
            AZ_THIRD_PARTY_PROJECT => ("a-third-party", NodeType::Project),
            AZ_MY_ARTICLE => ("test-sub", NodeType::Article),
            AZ_MY_AREA => ("test-sub", NodeType::Area),
            _ => return Err(EmberTroveError::NotFound(format!("node {id}"))),
        };
        let status = if id.0.as_u128() == AZ_ARCHIVED_PROJECT {
            NodeStatus::Archived
        } else {
            NodeStatus::Published
        };
        // A Project always has a state, and nothing else does (S6a).
        let project_state = (node_type == NodeType::Project).then(|| match id.0.as_u128() {
            AZ_PARKED_PROJECT => ProjectState::Parked,
            AZ_CLOSED_PROJECT => ProjectState::Complete,
            _ => ProjectState::Active,
        });
        Ok(Node {
            id,
            node_type,
            status,
            project_state,
            ..fake_node("authz-node", owner)
        })
    }
    async fn get_by_slug(&self, slug: &str) -> Result<Node, EmberTroveError> {
        // Two slugs exist: a node the caller can't see and one they can view.
        let node = match slug {
            AZ_FOREIGN_SLUG => AZ_FOREIGN_NODE,
            AZ_VIEW_SLUG => AZ_VIEW_NODE,
            _ => {
                return Err(EmberTroveError::NotFound(format!(
                    "node with slug '{slug}' not found"
                )));
            }
        };
        Ok(Node {
            id: az_node(node),
            ..fake_node(slug, "someone-else")
        })
    }
    async fn list(&self, params: NodeListParams) -> Result<(Vec<Node>, u64), EmberTroveError> {
        // One node owned by whoever was asked for (the project dashboard).
        let owner = params.owner_id.as_deref().unwrap_or("anyone");
        Ok((vec![fake_node("listed", owner)], 1))
    }
    async fn update(
        &self,
        _: NodeId,
        req: UpdateNodeRequest,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<Node, EmberTroveError> {
        // A precondition always "fails" here, so a 412 proves the handler
        // got past authorization; anything else must not reach the repo.
        if req.expected_updated_at.is_some() {
            return Err(EmberTroveError::PreconditionFailed("stub".into()));
        }
        unimplemented!()
    }
    async fn set_project_state(
        &self,
        id: NodeId,
        state: ProjectState,
        confirm: Option<&str>,
        actor: &crate::repo::activity::ActivityActor,
        _sees_all: bool,
    ) -> Result<crate::repo::node::StateOutcome, EmberTroveError> {
        // Only a Project the caller may edit reaches the repo: anything
        // else got past authorization or the kind gate.
        match id.0.as_u128() {
            AZ_MY_PROJECT | AZ_PARKED_PROJECT | AZ_CLOSED_PROJECT => {}
            _ => panic!("authorization bypass: a state write reached the repo for {id}"),
        }
        assert_eq!(actor.subject_id, "test-sub", "attributed to the caller");
        // AZ_PARKED_PROJECT has something under it (S6b): closing it needs
        // the stub plan's token, as the real repo needs the real one.
        if id.0.as_u128() == AZ_PARKED_PROJECT
            && state.is_terminal()
            && confirm != Some(AZ_CASCADE_TOKEN)
        {
            return Err(EmberTroveError::PreconditionFailed("confirm it".into()));
        }
        let node = Node {
            id,
            node_type: NodeType::Project,
            project_state: Some(state),
            project_state_at: Some(Timestamp::now()),
            ..fake_node("authz-node", "test-sub")
        };
        Ok(crate::repo::node::StateOutcome {
            node,
            wrote: true,
            closed: Vec::new(),
            cancelled_on: Vec::new(),
        })
    }
    async fn cascade_preview(
        &self,
        id: NodeId,
        state: ProjectState,
        actor: &str,
    ) -> Result<common::cascade::CascadePlan, EmberTroveError> {
        match id.0.as_u128() {
            AZ_MY_PROJECT | AZ_PARKED_PROJECT | AZ_CLOSED_PROJECT => {}
            _ => panic!("authorization bypass: a cascade preview reached the repo for {id}"),
        }
        // The caller's own account, an admin's too: never the admin scope.
        assert!(!actor.is_empty(), "a plan is always for a person");
        assert!(state.is_terminal(), "the route refuses any other state");
        let has_tasks = id.0.as_u128() == AZ_PARKED_PROJECT;
        Ok(common::cascade::CascadePlan {
            master_title: "a project".into(),
            master_state: Some(ProjectState::Active),
            state,
            own_grant: true,
            projects: Vec::new(),
            tasks: if has_tasks {
                vec![common::cascade::CascadeTasks {
                    node_id: id,
                    node_title: "a parked project".into(),
                    tasks: vec![common::cascade::CascadeTask {
                        id: TaskId(Uuid::from_u128(AZ_EDIT_TASK)),
                        title: "still open".into(),
                        others: false,
                    }],
                }]
            } else {
                Vec::new()
            },
            skipped: Vec::new(),
            token: AZ_CASCADE_TOKEN.to_string(),
        })
    }
    async fn visible_titles(
        &self,
        ids: &[Uuid],
        subject: Option<&str>,
    ) -> Result<std::collections::BTreeMap<Uuid, String>, EmberTroveError> {
        // The rule of the real one: what `subject` may view. Here that is
        // whatever the authz world grants them a row on.
        VISIBLE_ASKS.with(|a| {
            let mut asks = a.borrow_mut();
            asks.extend(ids.iter().map(|id| (*id, subject.map(str::to_string))));
        });
        let all = authz_permissions();
        Ok(ids
            .iter()
            .filter(|id| {
                subject.is_none_or(|s| all.iter().any(|p| p.node_id.0 == **id && p.subject_id == s))
            })
            .map(|id| (*id, format!("node {id}")))
            .collect())
    }
    async fn delete(&self, id: NodeId) -> Result<(), EmberTroveError> {
        // Only the node test-sub owns may be deleted; reaching here for any
        // other node is an authorization bypass.
        match id.0.as_u128() {
            AZ_OWNED_NODE => Ok(()),
            _ => panic!("authorization bypass: node delete reached the repo for {id}"),
        }
    }
    async fn deletion_preview(
        &self,
        ids: &[NodeId],
        caller: &str,
        viewer: Option<&str>,
    ) -> Result<common::node::NodeDeletionPreview, EmberTroveError> {
        // Whose view the warning's count was asked for (S7a).
        saw_viewer("deletion_preview", viewer);
        // As for `delete`: only nodes the caller may delete may get here.
        // The answer echoes what arrived, so a test can read it back.
        for id in ids {
            assert!(
                matches!(
                    id.0.as_u128(),
                    AZ_OWNED_NODE | AZ_MY_PROJECT | AZ_MY_ARTICLE
                ) || caller == "admin-sub",
                "authorization bypass: deletion preview reached the repo for {id}"
            );
        }
        Ok(common::node::NodeDeletionPreview {
            nodes: ids.len() as u64,
            tasks: 7,
            others_tasks: 2,
            still_used_by: 3,
            ..Default::default()
        })
    }
    async fn neighbors(&self, _: NodeId, _: Option<&str>) -> Result<Vec<Node>, EmberTroveError> {
        unimplemented!()
    }
    async fn backlinks(&self, _: NodeId, _: Option<&str>) -> Result<Vec<Node>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_titles(&self, _: Option<&str>) -> Result<Vec<NodeTitleEntry>, EmberTroveError> {
        unimplemented!()
    }
    async fn find_ids_by_titles(
        &self,
        owner: &str,
        titles: &[String],
    ) -> Result<std::collections::HashMap<String, NodeId>, EmberTroveError> {
        // SECURITY (#134): resolution must run as the caller, never another
        // subject — a different owner here is a bypass, so fail loudly.
        assert_eq!(
            owner, "test-sub",
            "titles resolved on someone else's behalf"
        );
        Ok(titles
            .iter()
            .filter(|t| t.as_str() != "not visible")
            .map(|t| (t.clone(), NodeId(Uuid::from_u128(t.len() as u128))))
            .collect())
    }
    async fn lookup_titles(
        &self,
        subject: Option<&str>,
        q: &str,
        limit: i64,
        node_type: Option<&NodeType>,
    ) -> Result<Vec<common::node::NodeLookupHit>, EmberTroveError> {
        // Echo the scope, limit and kind back so the handler test can see
        // what it passed (the SQL itself is covered in repo::pg_tests).
        Ok(vec![common::node::NodeLookupHit {
            id: NodeId(Uuid::nil()),
            title: format!("{}|{q}|{limit}", subject.unwrap_or("<admin>")),
            node_type: node_type.cloned().unwrap_or(NodeType::Article),
        }])
    }
    async fn list_all_for_owner(&self, owner: &str) -> Result<Vec<Node>, EmberTroveError> {
        // One node owned by the caller — lets the export test prove
        // owner-scoping against `list_all` (which returns two).
        Ok(vec![fake_node("owned-node", owner)])
    }
    async fn area_for_nodes(
        &self,
        ids: &[NodeId],
        subject: Option<&str>,
    ) -> Result<Vec<(NodeId, NodeId, String)>, EmberTroveError> {
        // Echo the scope so tests can prove the route asks for the caller's.
        Ok(ids
            .iter()
            .map(|id| (*id, *id, format!("area for {subject:?}")))
            .collect())
    }
    async fn link_count(&self, _: NodeId, subject: Option<&str>) -> Result<u32, EmberTroveError> {
        // Whose view the count was made for (#507).
        saw_viewer("link_count", subject);
        Ok(3)
    }
    async fn blocked_by_for_nodes(
        &self,
        ids: &[NodeId],
        subject: Option<&str>,
    ) -> Result<Vec<(NodeId, u32)>, EmberTroveError> {
        // Whose view the count was made for (S7b): the node page's chip
        // and the cards' come from it.
        saw_viewer("blocked_by_for_nodes", subject);
        Ok(ids.iter().map(|id| (*id, 2)).collect())
    }
    async fn project_status_counts(
        &self,
        owner_id: &str,
    ) -> Result<Vec<common::node::ProjectStatusCount>, EmberTroveError> {
        // Echo the owner so tests can prove the route asks for the CALLER's.
        Ok(vec![common::node::ProjectStatusCount {
            status: format!("of {owner_id}"),
            count: 1,
        }])
    }
    async fn set_pinned(&self, _: NodeId, _: bool) -> Result<Node, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<Node>, EmberTroveError> {
        Ok(vec![
            fake_node("owned-node", "test-sub"),
            fake_node("other-users-node", "someone-else"),
        ])
    }
}

struct StubEdgeRepo;
#[async_trait]
impl EdgeRepo for StubEdgeRepo {
    async fn create(&self, req: CreateEdgeRequest) -> Result<Edge, EmberTroveError> {
        // The authz world's AZ_VIEW_NODE is "already linked" (the DB's unique
        // index answers this in production — migration 034, #129).
        if req.target_id == az_node(AZ_VIEW_NODE) {
            return Err(EmberTroveError::AlreadyExists(
                "already linked as references".to_string(),
            ));
        }
        Ok(Edge {
            id: EdgeId(Uuid::new_v4()),
            source_id: req.source_id,
            target_id: req.target_id,
            edge_type: req.edge_type,
            label: req.label,
            created_at: Timestamp::now(),
        })
    }
    async fn get(&self, id: EdgeId) -> Result<Edge, EmberTroveError> {
        // Two edges from a node the caller can't touch into their own
        // Project (#224): a home and a plain link.
        let edge_type = match id.0.as_u128() {
            AZ_FOREIGN_HOME_EDGE | AZ_VISIBLE_HOME_EDGE => common::edge::EdgeType::Contains,
            AZ_FOREIGN_LINK_EDGE | AZ_HIDDEN_EDGE => common::edge::EdgeType::References,
            AZ_MY_WIKI_EDGE | AZ_FOREIGN_WIKI_EDGE => common::edge::EdgeType::WikiLink,
            AZ_FOREIGN_RELATED_EDGE | AZ_STRANGERS_RELATED_EDGE => {
                common::edge::EdgeType::RelatedTo
            }
            AZ_MY_FILED_EDGE | AZ_FILED_ON_VIEWED_EDGE => common::edge::EdgeType::DerivedFrom,
            _ => return Err(EmberTroveError::NotFound(format!("edge {id}"))),
        };
        let target = match id.0.as_u128() {
            AZ_STRANGERS_RELATED_EDGE | AZ_FILED_ON_VIEWED_EDGE => AZ_VIEW_NODE,
            AZ_HIDDEN_EDGE => AZ_FOREIGN_NODE,
            _ => AZ_MY_PROJECT,
        };
        let source = match id.0.as_u128() {
            AZ_VISIBLE_HOME_EDGE => AZ_VIEW_NODE,
            AZ_MY_WIKI_EDGE | AZ_MY_FILED_EDGE | AZ_FILED_ON_VIEWED_EDGE => AZ_MY_ARTICLE,
            _ => AZ_FOREIGN_NODE,
        };
        Ok(Edge {
            id,
            source_id: az_node(source),
            target_id: az_node(target),
            edge_type,
            label: None,
            created_at: Timestamp::now(),
        })
    }
    async fn delete(&self, id: EdgeId) -> Result<(), EmberTroveError> {
        // A wiki link is machine-owned (§6.6): a delete must never get here.
        assert!(
            !matches!(id.0.as_u128(), AZ_MY_WIKI_EDGE | AZ_FOREIGN_WIKI_EDGE),
            "a wiki link reached the repo's delete"
        );
        Ok(())
    }
    async fn convert(
        &self,
        _: EdgeId,
        _: common::edge::EdgeType,
        _: common::edge::EdgeType,
        swap: bool,
    ) -> Result<(), EmberTroveError> {
        // The only allowed conversion in this world runs from the child's
        // side (the caller edits the target only), so the ends must swap.
        assert!(swap, "a related link runs from the end the caller edits");
        Ok(())
    }
    async fn list_for_node(&self, _: NodeId) -> Result<Vec<Edge>, EmberTroveError> {
        unimplemented!()
    }
    async fn home_of(&self, child: NodeId) -> Result<Option<Edge>, EmberTroveError> {
        // See AZ_HIDDEN_HOME_EDGE.
        let (edge, parent) = if child == az_node(AZ_MY_PROJECT) || child == az_node(AZ_VIEW_NODE) {
            (AZ_HIDDEN_HOME_EDGE, AZ_FOREIGN_NODE)
        } else if child == az_node(AZ_EDIT_NODE) {
            (AZ_SEEN_HOME_EDGE, AZ_OWNED_NODE)
        } else {
            return Ok(None);
        };
        Ok(Some(Edge {
            id: EdgeId(Uuid::from_u128(edge)),
            source_id: az_node(parent),
            target_id: child,
            edge_type: common::edge::EdgeType::Contains,
            label: None,
            created_at: Timestamp::now(),
        }))
    }
    async fn set_home(
        &self,
        child: NodeId,
        parent: Option<NodeId>,
    ) -> Result<Option<Edge>, EmberTroveError> {
        // Only a call that passed every route check gets here: freeing the
        // caller's own Project. Anything else is a missing check.
        assert_eq!(
            (child, parent),
            (az_node(AZ_MY_PROJECT), None),
            "set_home reached past the route's checks"
        );
        Ok(None)
    }
    async fn list_for_node_with_titles(
        &self,
        _: NodeId,
        viewer: Option<&str>,
    ) -> Result<Vec<EdgeWithTitles>, EmberTroveError> {
        // Whose view the links were read for (S7a): every group, count
        // and notice the page builds comes from this one answer.
        saw_viewer("list_for_node_with_titles", viewer);
        Ok(Vec::new())
    }
    async fn not_shown(&self, _: NodeId, viewer: Option<&str>) -> Result<u32, EmberTroveError> {
        // Whose view the count was made for (#349). The route asks only
        // for someone who may edit the node: a test checks no call is
        // recorded for anyone else.
        saw_viewer("not_shown", viewer);
        Ok(2)
    }
    async fn remove_not_shown(
        &self,
        _: NodeId,
        viewer: Option<&str>,
    ) -> Result<u64, EmberTroveError> {
        saw_viewer("remove_not_shown", viewer);
        Ok(5)
    }
    async fn blockers(
        &self,
        _: NodeId,
        viewer: Option<&str>,
    ) -> Result<common::blockers::NodeBlockers, EmberTroveError> {
        // Whose view the chain was walked for (S7b). An answer with
        // something in it, so a route that dropped it would show.
        saw_viewer("blockers", viewer);
        let far = NodeId(Uuid::from_u128(AZ_VIEW_NODE));
        Ok(common::blockers::NodeBlockers {
            also: vec![common::blockers::Blocker {
                id: far,
                title: "further on".to_string(),
                node: common::edge::EdgeEnd {
                    node_type: NodeType::Project,
                    status: common::node::NodeStatus::Draft,
                    project_state: Some(common::project_state::ProjectState::Active),
                },
                depth: 2,
                via: far,
                via_title: "the way".to_string(),
            }],
            truncated: true,
        })
    }
    async fn list_all(&self) -> Result<Vec<Edge>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_visible(&self, _: Option<&str>) -> Result<Vec<Edge>, EmberTroveError> {
        Ok(vec![])
    }
    async fn sync_wikilinks(&self, _: NodeId, _: &[NodeId]) -> Result<(), EmberTroveError> {
        // A converted capture's node links its body (#234); nothing to keep.
        Ok(())
    }
}

struct StubTagRepo;
#[async_trait]
impl TagRepo for StubTagRepo {
    async fn create(&self, owner: &str, req: CreateTagRequest) -> Result<Tag, EmberTroveError> {
        Ok(Tag {
            id: TagId(Uuid::from_u128(AZ_MY_TAG)),
            owner_id: owner.to_string(),
            name: req.name,
            color: req.color,
            created_at: Timestamp::now(),
        })
    }
    async fn get(&self, id: TagId) -> Result<Tag, EmberTroveError> {
        let owner = match id.0.as_u128() {
            AZ_MY_TAG => "test-sub",
            AZ_FOREIGN_TAG => "someone-else",
            _ => return Err(EmberTroveError::NotFound(format!("tag {id} not found"))),
        };
        Ok(Tag {
            id,
            owner_id: owner.to_string(),
            name: "private name".to_string(),
            color: "#000000".to_string(),
            created_at: Timestamp::now(),
        })
    }
    async fn list(&self, _: &str) -> Result<Vec<Tag>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<Tag>, EmberTroveError> {
        unimplemented!()
    }
    async fn update(&self, _: TagId, _: UpdateTagRequest) -> Result<Tag, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, _: TagId) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn attach(&self, _: NodeId, tag: TagId) -> Result<(), EmberTroveError> {
        // Only the caller's own tag may get here.
        match tag.0.as_u128() {
            AZ_MY_TAG => Ok(()),
            other => panic!("authorization bypass: tag {other:#x} attached"),
        }
    }
    async fn detach(&self, node: NodeId, tag: TagId) -> Result<(), EmberTroveError> {
        // Someone else's tag comes off only a node the caller owns (#507).
        match (node.0.as_u128(), tag.0.as_u128()) {
            (_, AZ_MY_TAG) | (AZ_OWNED_NODE, _) => Ok(()),
            (node, tag) => panic!("authorization bypass: tag {tag:#x} taken off node {node:#x}"),
        }
    }
    async fn list_for_node(&self, _: NodeId) -> Result<Vec<Tag>, EmberTroveError> {
        unimplemented!()
    }
}

// ── Authorization world ──────────────────────────────────────────────────────
// A fixed set of nodes, permission rows and tasks for the handler-level
// authorization tests: the caller (`fake_claims`, sub "test-sub") holds a
// granted Owner row on AZ_OWNED_NODE (canonical owner "creator"), Editor on
// AZ_EDIT_NODE, Viewer on AZ_VIEW_NODE and nothing on AZ_FOREIGN_NODE.
// Repo writes the handler must refuse panic (see StubTaskRepo::update,
// StubPermissionRepo::revoke), so a missing check fails the test even if the
// response would otherwise look fine.

const AZ_OWNED_NODE: u128 = 0xa2_0001;
const AZ_EDIT_NODE: u128 = 0xa2_0002;
const AZ_VIEW_NODE: u128 = 0xa2_0003;
const AZ_FOREIGN_NODE: u128 = 0xa2_0004;
/// The caller's own Project and own Article (canonical owner "test-sub"),
/// for the §3.2 capability gates (#216). Every other authz node is an
/// Article (`fake_node`).
const AZ_MY_PROJECT: u128 = 0xa2_0005;
const AZ_MY_ARTICLE: u128 = 0xa2_0006;
/// For Focus (#282): the caller's own Project, archived, and someone
/// else's Project the caller may only view.
const AZ_ARCHIVED_PROJECT: u128 = 0xa2_0007;
const AZ_VIEW_PROJECT: u128 = 0xa2_0008;
/// For project states (S6a): the caller's own Projects, one parked and
/// one complete. Every other Project in this world is active.
const AZ_PARKED_PROJECT: u128 = 0xa2_0009;
const AZ_CLOSED_PROJECT: u128 = 0xa2_000a;
/// The caller's own active Project that holds their own tasks in this
/// world (S5c: every task has a node). It is not `AZ_MY_PROJECT`, so
/// moving such a task onto `AZ_MY_PROJECT` is a real move.
const AZ_TASKS_PROJECT: u128 = 0xa2_000b;
/// Two Projects of "someone-else" that the caller edits by a grant, for
/// the task-move rule (#351): a task moves between them on edit rights,
/// and out to another account's Project only by its Project's owner.
const AZ_SHARED_PROJECT: u128 = 0xa2_000d;
const AZ_OTHER_SHARED_PROJECT: u128 = 0xa2_000e;
/// A third account's Project that the caller edits too: a move there
/// from "someone-else"'s Project is between two accounts, neither of
/// them the caller's.
const AZ_THIRD_PARTY_PROJECT: u128 = 0xa2_000f;
/// The token of the stub's cascade plan for AZ_PARKED_PROJECT, the one
/// project in this world with something to close under it (S6b).
const AZ_CASCADE_TOKEN: &str = "the-plan-i-was-shown";
/// Edges from AZ_FOREIGN_NODE into AZ_MY_PROJECT (#224).
const AZ_FOREIGN_HOME_EDGE: u128 = 0xa2_0e30;
const AZ_FOREIGN_LINK_EDGE: u128 = 0xa2_0e31;
/// A link between two nodes the caller can see neither of.
const AZ_HIDDEN_EDGE: u128 = 0xa2_0e3f;
/// Ids and slugs for the "a foreign thing reads as a missing one" test.
const AZ_MISSING: u128 = 0xa2_dead;
const AZ_FOREIGN_SLUG: &str = "someone-elses-node";
const AZ_VIEW_SLUG: &str = "a-node-i-can-view";
const AZ_FOREIGN_ATTACHMENT: u128 = 0xa2_0401;
const AZ_VIEW_ATTACHMENT: u128 = 0xa2_0402;
const AZ_FOREIGN_TEMPLATE: u128 = 0xa2_0501;
const AZ_FOREIGN_RELATED_EDGE: u128 = 0xa2_0e32;
/// A related link between two nodes the caller can't edit.
const AZ_STRANGERS_RELATED_EDGE: u128 = 0xa2_0e33;
/// A home from AZ_VIEW_NODE (seen, not edited) into AZ_MY_PROJECT (#228).
const AZ_VISIBLE_HOME_EDGE: u128 = 0xa2_0e34;
/// `home_of` answers (#228): AZ_MY_PROJECT's home is hidden (AZ_FOREIGN_NODE)
/// and the caller edits the child; AZ_VIEW_NODE's is hidden too, but the
/// caller only views the child; AZ_EDIT_NODE's (AZ_OWNED_NODE) is visible.
const AZ_HIDDEN_HOME_EDGE: u128 = 0xa2_0e35;
/// A wiki link from the caller's own Article into their Project, and one
/// from a node they can't touch (#281, 2.1).
const AZ_MY_WIKI_EDGE: u128 = 0xa2_0e37;
const AZ_FOREIGN_WIKI_EDGE: u128 = 0xa2_0e38;
const AZ_SEEN_HOME_EDGE: u128 = 0xa2_0e36;
/// "Derived from" links out of the caller's own Article (S7a): into their
/// own Project, and into a node they may only view.
const AZ_MY_FILED_EDGE: u128 = 0xa2_0e39;
const AZ_FILED_ON_VIEWED_EDGE: u128 = 0xa2_0e3a;
/// The caller's own Area.
const AZ_MY_AREA: u128 = 0xa2_000c;

/// Someone else's task on a node the caller can't see.
const AZ_FOREIGN_TASK: u128 = 0xa2_0101;
/// Someone else's task on a node the caller can only view.
const AZ_VIEW_TASK: u128 = 0xa2_0102;
/// Someone else's task on a node the caller can edit.
const AZ_EDIT_TASK: u128 = 0xa2_0103;
/// The caller's own task on a node they have no grant on any more.
const AZ_REVOKED_TASK: u128 = 0xa2_0104;
/// The caller's own task on a node they may now only view.
const AZ_DEMOTED_TASK: u128 = 0xa2_0105;
/// A task on the caller's own Project, written by someone who holds
/// nothing on that Project (any more) and never owned it.
const AZ_DEPARTED_TASK: u128 = 0xa2_0106;
/// A task written by "guest" on a node guest may view and the caller owns.
const AZ_GUEST_TASK: u128 = 0xa2_0107;
/// Someone else's task on their Project, which the caller edits (#351).
const AZ_SHARED_TASK: u128 = 0xa2_0108;
/// A task the caller wrote themself, on someone else's Project.
const AZ_MINE_ON_SHARED_TASK: u128 = 0xa2_0109;

/// The caller's own tag, and someone else's.
const AZ_MY_TAG: u128 = 0xa2_0301;
const AZ_FOREIGN_TAG: u128 = 0xa2_0302;

const AZ_PERM_CREATOR: u128 = 0xa2_0201;
const AZ_PERM_GUEST: u128 = 0xa2_0202;
const AZ_PERM_FOREIGN: u128 = 0xa2_0203;

fn az_node(n: u128) -> NodeId {
    NodeId(Uuid::from_u128(n))
}

fn authz_permissions() -> Vec<Permission> {
    let row = |id: u128, node: u128, subject: &str, role: PermissionRole| Permission {
        id: PermissionId(Uuid::from_u128(id)),
        node_id: az_node(node),
        subject_id: subject.to_string(),
        role,
        granted_by: "creator".to_string(),
        created_at: Timestamp::now(),
    };
    vec![
        row(
            AZ_PERM_CREATOR,
            AZ_OWNED_NODE,
            "creator",
            PermissionRole::Owner,
        ),
        row(0xa2_0204, AZ_OWNED_NODE, "test-sub", PermissionRole::Owner),
        row(
            AZ_PERM_GUEST,
            AZ_OWNED_NODE,
            "guest",
            PermissionRole::Viewer,
        ),
        row(0xa2_0205, AZ_EDIT_NODE, "test-sub", PermissionRole::Editor),
        row(0xa2_0207, AZ_MY_PROJECT, "test-sub", PermissionRole::Owner),
        row(0xa2_0208, AZ_MY_ARTICLE, "test-sub", PermissionRole::Owner),
        row(
            0xa2_0209,
            AZ_ARCHIVED_PROJECT,
            "test-sub",
            PermissionRole::Owner,
        ),
        row(
            0xa2_020a,
            AZ_VIEW_PROJECT,
            "test-sub",
            PermissionRole::Viewer,
        ),
        row(
            0xa2_020b,
            AZ_PARKED_PROJECT,
            "test-sub",
            PermissionRole::Owner,
        ),
        row(
            0xa2_020c,
            AZ_CLOSED_PROJECT,
            "test-sub",
            PermissionRole::Owner,
        ),
        row(
            0xa2_020d,
            AZ_TASKS_PROJECT,
            "test-sub",
            PermissionRole::Owner,
        ),
        row(0xa2_0206, AZ_VIEW_NODE, "test-sub", PermissionRole::Viewer),
        row(0xa2_020e, AZ_MY_AREA, "test-sub", PermissionRole::Owner),
        row(
            0xa2_020f,
            AZ_SHARED_PROJECT,
            "test-sub",
            PermissionRole::Editor,
        ),
        row(
            0xa2_0210,
            AZ_OTHER_SHARED_PROJECT,
            "test-sub",
            PermissionRole::Editor,
        ),
        row(
            0xa2_0211,
            AZ_THIRD_PARTY_PROJECT,
            "test-sub",
            PermissionRole::Editor,
        ),
        row(
            AZ_PERM_FOREIGN,
            AZ_FOREIGN_NODE,
            "guest",
            PermissionRole::Viewer,
        ),
    ]
}

fn authz_task(id: TaskId) -> Task {
    let (owner, node) = match id.0.as_u128() {
        AZ_FOREIGN_TASK => ("someone-else", AZ_FOREIGN_NODE),
        AZ_VIEW_TASK => ("someone-else", AZ_VIEW_NODE),
        AZ_EDIT_TASK => ("someone-else", AZ_EDIT_NODE),
        AZ_REVOKED_TASK => ("test-sub", AZ_FOREIGN_NODE),
        AZ_DEMOTED_TASK => ("test-sub", AZ_VIEW_NODE),
        AZ_DEPARTED_TASK => ("departed", AZ_TASKS_PROJECT),
        AZ_GUEST_TASK => ("guest", AZ_OWNED_NODE),
        AZ_SHARED_TASK => ("someone-else", AZ_SHARED_PROJECT),
        AZ_MINE_ON_SHARED_TASK => ("test-sub", AZ_SHARED_PROJECT),
        AZ_WAITING_VIEW_TASK => ("someone-else", AZ_VIEW_NODE),
        // Any other id: the caller's own task on their own Project.
        _ => ("test-sub", AZ_TASKS_PROJECT),
    };
    let status = match id.0.as_u128() {
        AZ_WAITING_TASK | AZ_WAITING_VIEW_TASK => TaskStatus::Waiting,
        _ => TaskStatus::Open,
    };
    Task {
        owner_id: owner.to_string(),
        node_id: az_node(node),
        status,
        ..stub_task(id)
    }
}

/// Canned task for the restore-handler tests: [`fake_claims`]'s own, on
/// their own Project, so the handler's "editor of its node" check passes.
fn stub_task(id: TaskId) -> Task {
    Task {
        id,
        node_id: az_node(AZ_TASKS_PROJECT),
        owner_id: "test-sub".to_string(),
        title: "stub".to_string(),
        status: TaskStatus::Open,
        priority: TaskPriority::Medium,
        focus_date: None,
        due_date: None,
        sort_order: 0,
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
        completed_at: None,
        decision_since: None,
    }
}

struct StubTaskRepo;
#[async_trait]
impl TaskRepo for StubTaskRepo {
    async fn create(
        &self,
        node: NodeId,
        owner: &str,
        req: CreateTaskRequest,
    ) -> Result<Task, EmberTroveError> {
        // Only a task on the caller's Project may get here; anything else
        // is a gate the handler skipped (#216).
        match node.0.as_u128() {
            AZ_MY_PROJECT => Ok(Task {
                owner_id: owner.to_string(),
                node_id: node,
                title: req.title,
                ..stub_task(TaskId(Uuid::new_v4()))
            }),
            other => panic!("capability bypass: task created on node {other:#x}"),
        }
    }
    async fn list_for_node(
        &self,
        _: NodeId,
        viewer: Option<&str>,
    ) -> Result<Vec<common::task::ListedTask>, EmberTroveError> {
        saw_viewer("list_for_node", viewer);
        Ok(Vec::new())
    }
    async fn get(&self, id: TaskId) -> Result<Task, EmberTroveError> {
        if id.0.as_u128() == AZ_MISSING {
            return Err(EmberTroveError::NotFound(format!("task {id} not found")));
        }
        Ok(authz_task(id))
    }
    async fn update(
        &self,
        id: TaskId,
        _saver: &str,
        req: UpdateTaskRequest,
    ) -> Result<Task, EmberTroveError> {
        // A write the handler should have refused fails the test loudly
        // instead of quietly returning 200 (see the authz world below).
        // S5c: a detach is refused from the request alone.
        assert_ne!(req.node_id, Some(None), "a detach reached the repo");
        let dest = req.node_id.flatten().map(|n| n.0.as_u128());
        if matches!(
            id.0.as_u128(),
            AZ_FOREIGN_TASK | AZ_VIEW_TASK | AZ_REVOKED_TASK | AZ_DEMOTED_TASK
        ) || matches!(dest, Some(AZ_VIEW_NODE | AZ_FOREIGN_NODE))
        {
            panic!("authorization bypass: update reached the repo for task {id}");
        }
        if matches!(dest, Some(AZ_MY_ARTICLE | AZ_OWNED_NODE)) {
            panic!("capability bypass: task {id} moved onto an Article");
        }
        // #351: a task on someone else's node leaves for another account's
        // Project only by an admin's hand. (No ordinary caller in this
        // world owns such a node; an admin's request names no Project of
        // theirs, so the tests below tell the two apart by the status.)
        if matches!(
            id.0.as_u128(),
            AZ_SHARED_TASK | AZ_GUEST_TASK | AZ_MINE_ON_SHARED_TASK
        ) && matches!(
            dest,
            Some(AZ_MY_PROJECT | AZ_TASKS_PROJECT | AZ_THIRD_PARTY_PROJECT)
        ) && !MOVED_OUT_BY_AN_ADMIN.with(std::cell::Cell::get)
        {
            panic!("authorization bypass: task {id} was moved to another account's Project");
        }
        let mut task = authz_task(id);
        if let Some(Some(node)) = req.node_id {
            task.node_id = node;
        }
        if let Some(title) = req.title {
            task.title = title;
        }
        Ok(task)
    }
    async fn delete(&self, id: TaskId) -> Result<(), EmberTroveError> {
        // As for `update`: a delete the handler should have refused fails
        // the test loudly.
        if matches!(
            id.0.as_u128(),
            AZ_FOREIGN_TASK | AZ_VIEW_TASK | AZ_REVOKED_TASK | AZ_DEMOTED_TASK | AZ_MISSING
        ) {
            panic!("authorization bypass: delete reached the repo for task {id}");
        }
        Ok(())
    }
    // The restore-flow stubs return canned data (instead of panicking) so the
    // restore-handler tests below can drive the real handler through a bare
    // router slice with injected claims.
    async fn get_deleted(&self, id: TaskId) -> Result<Task, EmberTroveError> {
        match id.0.as_u128() {
            AZ_MISSING => Err(EmberTroveError::NotFound(format!("task {id} not found"))),
            AZ_FOREIGN_TASK | AZ_VIEW_TASK | AZ_REVOKED_TASK | AZ_DEMOTED_TASK => {
                Ok(authz_task(id))
            }
            _ => Ok(stub_task(id)),
        }
    }
    async fn restore(&self, id: TaskId) -> Result<Task, EmberTroveError> {
        if matches!(id.0.as_u128(), AZ_REVOKED_TASK | AZ_DEMOTED_TASK) {
            panic!("authorization bypass: restore reached the repo for task {id}");
        }
        Ok(stub_task(id))
    }
    async fn purge_deleted_before(&self, _: Timestamp) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
    async fn list_my_day(
        &self,
        _: &str,
        _: Option<&str>,
        _: Date,
    ) -> Result<Vec<MyDayTask>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_open_for_owner(
        &self,
        _: &str,
        _: Option<&str>,
    ) -> Result<Vec<MyDayTask>, EmberTroveError> {
        unimplemented!()
    }
    /// Two for an ordinary account, three for an admin, each only when
    /// asked for as themself with the right scope.
    async fn count_done_between(
        &self,
        owner: &str,
        viewer: Option<&str>,
        _: Timestamp,
        _: Timestamp,
    ) -> Result<u32, EmberTroveError> {
        assert_eq!(owner, "test-sub", "counted another account's tasks");
        Ok(if viewer == Some(owner) { 2 } else { 3 })
    }
    async fn counts_for_nodes(
        &self,
        _: &[NodeId],
    ) -> Result<Vec<(NodeId, TaskCounts)>, EmberTroveError> {
        Ok(Vec::new())
    }
    async fn list_open_for_nodes(
        &self,
        _: &[NodeId],
        _: i64,
    ) -> Result<Vec<(NodeId, Vec<common::task::TaskSummary>, bool)>, EmberTroveError> {
        Ok(Vec::new())
    }
    async fn max_task_updated_for_nodes(
        &self,
        _: &[NodeId],
    ) -> Result<Vec<(NodeId, Timestamp)>, EmberTroveError> {
        Ok(Vec::new())
    }
    async fn list_all_for_owner(&self, _: &str) -> Result<Vec<Task>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<Task>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_by_due_range(
        &self,
        _: &str,
        _: Option<&str>,
        _: Date,
        _: Date,
    ) -> Result<Vec<MyDayTask>, EmberTroveError> {
        // No task is due (the notifications' route reads this).
        Ok(vec![])
    }
    async fn reorder(&self, _: &[(TaskId, i32)], _: Option<&str>) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
}

/// Captures (#234): one belongs to "someone-else" (`AZ_OTHERS_CAPTURE`);
/// every call names the owner it was asked for, so a test sees whose
/// captures a route reached. Anyone but the owner gets `NotFound`, as the
/// real repo's `WHERE owner_id = $caller` does.
const AZ_OTHERS_CAPTURE: u128 = 0xa2_0c01;
struct StubCaptureRepo;
#[async_trait]
impl crate::repo::capture::CaptureRepo for StubCaptureRepo {
    async fn list(&self, owner: &str) -> Result<Vec<common::capture::Capture>, EmberTroveError> {
        Ok(vec![stub_capture(Uuid::new_v4(), owner, "mine")])
    }
    async fn create(
        &self,
        owner: &str,
        body: &str,
        color: common::capture::CaptureColor,
    ) -> Result<common::capture::Capture, EmberTroveError> {
        Ok(common::capture::Capture {
            color,
            ..stub_capture(Uuid::new_v4(), owner, body)
        })
    }
    /// Every stub capture is stored as lime (`STUB_STORED_COLOR`), so a
    /// test sees whether an edit kept the paper or changed it.
    async fn update(
        &self,
        id: common::id::CaptureId,
        owner: &str,
        body: &str,
        color: Option<common::capture::CaptureColor>,
    ) -> Result<common::capture::Capture, EmberTroveError> {
        stub_owned(id, owner)?;
        Ok(common::capture::Capture {
            color: color.unwrap_or(STUB_STORED_COLOR),
            ..stub_capture(id.0, owner, body)
        })
    }
    async fn delete(&self, id: common::id::CaptureId, owner: &str) -> Result<(), EmberTroveError> {
        stub_owned(id, owner)
    }
    async fn restore(
        &self,
        id: common::id::CaptureId,
        owner: &str,
    ) -> Result<common::capture::Capture, EmberTroveError> {
        stub_owned(id, owner)?;
        Ok(stub_capture(id.0, owner, "back"))
    }
    async fn purge_deleted_before(&self, _: Timestamp) -> Result<u64, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<common::capture::Capture>, EmberTroveError> {
        unimplemented!()
    }
    async fn convert(
        &self,
        id: common::id::CaptureId,
        owner: &str,
        into: crate::repo::capture::Destination,
    ) -> Result<crate::repo::capture::Made, EmberTroveError> {
        use crate::repo::capture::{Destination, Made};
        stub_owned(id, owner)?;
        // Only destinations the caller may write reach the repo; anything
        // else is a check the handler skipped, so the test fails loudly.
        let editable = |n: NodeId| {
            matches!(
                n.0.as_u128(),
                AZ_OWNED_NODE | AZ_EDIT_NODE | AZ_MY_PROJECT | AZ_MY_ARTICLE
            )
        };
        Ok(match into {
            Destination::Node { req, home } => {
                assert!(home.is_none_or(editable), "home not checked");
                Made::Node(Box::new(Node {
                    node_type: req.node_type,
                    title: req.title,
                    project_status: req.project_status,
                    ..fake_node("converted", owner)
                }))
            }
            Destination::Note { node_id, req } => {
                assert!(editable(node_id), "note's node not checked");
                Made::Note(Note {
                    id: common::id::NoteId(Uuid::new_v4()),
                    node_id,
                    owner_id: owner.to_string(),
                    body: req.body,
                    color: req.color,
                    created_at: Timestamp::now(),
                    updated_at: Timestamp::now(),
                    edited_at: None,
                    dated_at: None,
                    via_token: false,
                    via_token_name: None,
                })
            }
            Destination::Task { node_id, req } => {
                assert_eq!(node_id.0.as_u128(), AZ_MY_PROJECT, "task gates skipped");
                Made::Task {
                    project: node_id,
                    task: Task {
                        node_id,
                        owner_id: owner.to_string(),
                        title: req.title,
                        ..stub_task(TaskId(Uuid::new_v4()))
                    },
                }
            }
            Destination::Event(input) => {
                assert!(
                    input
                        .node_id
                        .is_none_or(|n| matches!(n.0.as_u128(), AZ_MY_PROJECT | AZ_MY_AREA)),
                    "an event's node was not checked"
                );
                Made::Event(stored_event(Uuid::new_v4(), owner, &input))
            }
        })
    }
}

const STUB_STORED_COLOR: common::capture::CaptureColor = common::capture::CaptureColor::Lime;

fn stub_capture(id: Uuid, owner: &str, body: &str) -> common::capture::Capture {
    common::capture::Capture {
        id: common::id::CaptureId(id),
        owner_id: owner.to_string(),
        body: body.to_string(),
        color: STUB_STORED_COLOR,
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
        mentions: Vec::new(),
    }
}

fn stub_owned(id: common::id::CaptureId, owner: &str) -> Result<(), EmberTroveError> {
    if id.0 == Uuid::from_u128(AZ_OTHERS_CAPTURE) && owner != "someone-else" {
        return Err(EmberTroveError::NotFound("capture not found".to_string()));
    }
    Ok(())
}

/// A note whose body says who the route asked the repo for: the list
/// scope (for the feed) and the reader its flags are computed for.
fn echo_note(
    node: NodeId,
    scope: Option<Option<&str>>,
    reader: crate::repo::note::NoteActor<'_>,
) -> common::note::ReaderNote {
    let scope = scope.map_or_else(String::new, |s| format!("scope={} ", s.unwrap_or("all")));
    common::note::ReaderNote {
        mentions: Vec::new(),
        note: Note {
            id: common::id::NoteId(Uuid::from_u128(1)),
            node_id: node,
            owner_id: "someone".to_string(),
            body: format!("{scope}reader={} admin={}", reader.subject, reader.admin),
            color: "default".to_string(),
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
            edited_at: None,
            dated_at: None,
            via_token: false,
            via_token_name: None,
        },
        may_edit: false,
        may_remove: reader.admin,
    }
}

/// The trash as the stub gives it: one note, whose body says who it was
/// read for. The author is someone else, which no real read gives, so a
/// route that forgot `for_reader` would show the token's name.
fn echo_trash(reader: crate::repo::note::NoteActor<'_>) -> common::note::NoteTrash {
    let mut note = echo_note(NodeId(Uuid::nil()), None, reader).note;
    note.via_token = true;
    note.via_token_name = Some("a name".to_string());
    common::note::NoteTrash {
        notes: vec![common::note::TrashedNote {
            note,
            node_title: "Journal".to_string(),
            deleted_at: Timestamp::now(),
        }],
        more: false,
    }
}

struct StubNoteRepo;
#[async_trait]
impl NoteRepo for StubNoteRepo {
    async fn create(
        &self,
        _: NodeId,
        _: &str,
        _: CreateNoteRequest,
    ) -> Result<Note, EmberTroveError> {
        unimplemented!()
    }
    async fn update(
        &self,
        _: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        _: common::note::UpdateNoteRequest,
    ) -> Result<Note, EmberTroveError> {
        unimplemented!()
    }
    async fn correct(
        &self,
        _: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        _: &str,
        _: Option<Option<Timestamp>>,
        _: Timestamp,
        _: &common::note::ViaToken,
    ) -> Result<Note, EmberTroveError> {
        unimplemented!()
    }
    async fn list_for_node(
        &self,
        node: NodeId,
        reader: crate::repo::note::NoteActor<'_>,
    ) -> Result<Vec<common::note::ReaderNote>, EmberTroveError> {
        // Only a node the caller may view reaches the repo.
        assert!(
            matches!(
                node.0.as_u128(),
                AZ_OWNED_NODE | AZ_EDIT_NODE | AZ_VIEW_NODE | AZ_FOREIGN_NODE
            ),
            "unexpected node {node}"
        );
        // The body says who the route read it for.
        Ok(vec![echo_note(node, None, reader)])
    }
    async fn delete(
        &self,
        _: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn delete_at(
        &self,
        _: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        _: Timestamp,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn restore(
        &self,
        id: common::id::NoteId,
        actor: crate::repo::note::NoteActor<'_>,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<Note, EmberTroveError> {
        Ok(Note {
            id,
            node_id: NodeId(Uuid::nil()),
            // Someone else's note, restored by `actor` (a node's owner
            // may): what a route reads for its caller must not be read
            // for this author.
            owner_id: format!("author-not-{}", actor.subject),
            body: "restored".to_string(),
            color: "yellow".to_string(),
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
            edited_at: None,
            dated_at: None,
            via_token: false,
            via_token_name: None,
        })
    }
    async fn purge_deleted_before(&self, _: Timestamp) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
    async fn feed(
        &self,
        scope: Option<&str>,
        reader: crate::repo::note::NoteActor<'_>,
        _: &crate::repo::note::NoteFeedFilter,
    ) -> Result<Vec<FeedNote>, EmberTroveError> {
        Ok(vec![FeedNote {
            note: echo_note(NodeId(Uuid::nil()), Some(scope), reader),
            node_title: None,
        }])
    }
    async fn list_all(&self) -> Result<Vec<Note>, EmberTroveError> {
        unimplemented!()
    }
    async fn trash(
        &self,
        reader: crate::repo::note::NoteActor<'_>,
    ) -> Result<common::note::NoteTrash, EmberTroveError> {
        Ok(echo_trash(reader))
    }
}

struct StubAttachmentRepo;
#[async_trait]
impl AttachmentRepo for StubAttachmentRepo {
    async fn create(
        &self,
        _: NodeId,
        _: &str,
        _: &str,
        _: i64,
        _: &str,
    ) -> Result<Attachment, EmberTroveError> {
        unimplemented!()
    }
    async fn list(&self, _: NodeId) -> Result<Vec<Attachment>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<Attachment>, EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, id: AttachmentId) -> Result<Attachment, EmberTroveError> {
        // Two files exist: one on a node the caller can't see and one on a
        // node they can only view. Anything else is a 404 before any
        // permission or S3 work.
        let node = match id.0.as_u128() {
            AZ_FOREIGN_ATTACHMENT => AZ_FOREIGN_NODE,
            AZ_VIEW_ATTACHMENT => AZ_VIEW_NODE,
            _ => {
                return Err(EmberTroveError::NotFound(format!(
                    "attachment {id} not found"
                )));
            }
        };
        Ok(Attachment {
            id,
            node_id: az_node(node),
            filename: "private.pdf".to_string(),
            content_type: "application/pdf".to_string(),
            size_bytes: 1,
            s3_key: "k".to_string(),
            created_at: Timestamp::now(),
        })
    }
    async fn delete(
        &self,
        _: AttachmentId,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<String, EmberTroveError> {
        unimplemented!()
    }
}

struct StubPermissionRepo;
#[async_trait]
impl PermissionRepo for StubPermissionRepo {
    async fn grant(
        &self,
        node: NodeId,
        granted_by: &str,
        req: GrantPermissionRequest,
    ) -> Result<Permission, EmberTroveError> {
        // Only the account an admin's invite has just made (#invite tests).
        assert_eq!(req.subject_id, NEW_ACCOUNT, "an unexpected grant");
        Ok(Permission {
            id: PermissionId(Uuid::new_v4()),
            node_id: node,
            subject_id: req.subject_id,
            role: req.role,
            granted_by: granted_by.to_string(),
            created_at: Timestamp::now(),
        })
    }
    async fn revoke(&self, id: PermissionId, node: NodeId) -> Result<(), EmberTroveError> {
        match authz_permissions().into_iter().find(|p| p.id == id) {
            Some(p) if p.node_id == node && p.subject_id != "creator" => Ok(()),
            _ => panic!("authorization bypass: revoke reached the repo for {id}"),
        }
    }
    async fn list(&self, node: NodeId) -> Result<Vec<Permission>, EmberTroveError> {
        Ok(authz_permissions()
            .into_iter()
            .filter(|p| p.node_id == node)
            .collect())
    }
    async fn find(&self, node: NodeId, sub: &str) -> Result<Option<Permission>, EmberTroveError> {
        Ok(authz_permissions()
            .into_iter()
            .find(|p| p.node_id == node && p.subject_id == sub))
    }
    async fn list_all(&self, _: Option<NodeId>) -> Result<Vec<Permission>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_visible(
        &self,
        node: Option<NodeId>,
        subject: Option<&str>,
    ) -> Result<Vec<Permission>, EmberTroveError> {
        // The rule of `PgPermissionRepo::list_visible`: one's own rows, and
        // every row on a node one holds Owner on. `None` is an admin.
        let all = authz_permissions();
        let owns = |n: NodeId| {
            all.iter().any(|p| {
                p.node_id == n
                    && Some(p.subject_id.as_str()) == subject
                    && p.role == PermissionRole::Owner
            })
        };
        Ok(all
            .iter()
            .filter(|p| node.is_none_or(|n| p.node_id == n))
            .filter(|p| {
                subject.is_none() || Some(p.subject_id.as_str()) == subject || owns(p.node_id)
            })
            .cloned()
            .collect())
    }
    async fn find_by_id(&self, id: PermissionId) -> Result<Option<Permission>, EmberTroveError> {
        Ok(authz_permissions().into_iter().find(|p| p.id == id))
    }
    async fn update(
        &self,
        _: PermissionId,
        _: PermissionRole,
        _: &str,
    ) -> Result<Permission, EmberTroveError> {
        unimplemented!()
    }
}

struct StubSearchRepo;
#[async_trait]
impl SearchRepo for StubSearchRepo {
    async fn search(
        &self,
        query: &SearchQuery,
        subject: Option<&str>,
    ) -> Result<SearchResponse, EmberTroveError> {
        SEARCHED
            .lock()
            .unwrap()
            .push((query.q.clone(), subject.map(str::to_string)));
        Ok(SearchResponse {
            results: vec![],
            total: 0,
            page: 1,
            per_page: 20,
        })
    }
}

/// The graph's stub (S13) records whose view each read and write was
/// made for: `("people", Some("test-sub"))` and the like.
#[derive(Default)]
struct StubGraphRepo {
    asked: std::sync::Mutex<Vec<(&'static str, Option<String>)>>,
    saved: std::sync::Mutex<Vec<common::graph::VertexPosition>>,
}

impl StubGraphRepo {
    fn ask(&self, call: &'static str, who: Option<&str>) {
        self.asked
            .lock()
            .unwrap()
            .push((call, who.map(str::to_string)));
    }
}

const GRAPH_NODE: u128 = 0x6_0001;
const GRAPH_PERSON: u128 = 0x6_0002;
const GRAPH_TASK: u128 = 0x6_0003;
const GRAPH_HIDDEN: u128 = 0x6_0009;

#[async_trait]
impl GraphRepo for StubGraphRepo {
    async fn list_nodes(
        &self,
        subject: Option<&str>,
    ) -> Result<Vec<common::graph::GraphNode>, EmberTroveError> {
        self.ask("nodes", subject);
        Ok(vec![common::graph::GraphNode {
            id: NodeId(Uuid::from_u128(GRAPH_NODE)),
            title: "Project".into(),
            node_type: NodeType::Project,
            status: common::node::NodeStatus::Draft,
            pinned: false,
            tags: vec![],
            preview: None,
        }])
    }
    async fn list_positions(&self, _: Option<&str>) -> Result<Vec<NodePosition>, EmberTroveError> {
        Ok(vec![])
    }
    async fn save_positions(
        &self,
        _: &[(Uuid, f64, f64)],
        _: Option<&str>,
    ) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn list_people(
        &self,
        owner: &str,
    ) -> Result<Vec<common::graph::GraphPerson>, EmberTroveError> {
        self.ask("people", Some(owner));
        Ok(vec![common::graph::GraphPerson {
            id: common::id::PersonId(Uuid::from_u128(GRAPH_PERSON)),
            name: "Ada".into(),
        }])
    }
    async fn list_companies(
        &self,
        owner: &str,
    ) -> Result<Vec<common::graph::GraphCompany>, EmberTroveError> {
        self.ask("companies", Some(owner));
        Ok(vec![])
    }
    async fn list_tasks(
        &self,
        subject: Option<&str>,
    ) -> Result<Vec<common::graph::GraphTask>, EmberTroveError> {
        self.ask("tasks", subject);
        let task = |id: u128, node: u128| common::graph::GraphTask {
            id: TaskId(Uuid::from_u128(id)),
            node_id: NodeId(Uuid::from_u128(node)),
            title: "Ship".into(),
            status: common::task::TaskStatus::Open,
        };
        // The second is on a node this answer does not draw.
        Ok(vec![
            task(GRAPH_TASK, GRAPH_NODE),
            task(0x6_0004, GRAPH_HIDDEN),
        ])
    }
    async fn list_links(
        &self,
        owner: &str,
        subject: Option<&str>,
    ) -> Result<Vec<common::graph::GraphLink>, EmberTroveError> {
        self.ask("links.owner", Some(owner));
        self.ask("links.nodes", subject);
        let member = |to: u128| common::graph::GraphLink {
            kind: common::graph::LinkKind::Member,
            from: Uuid::from_u128(GRAPH_PERSON),
            to: Uuid::from_u128(to),
            label: Some("Lead".into()),
        };
        Ok(vec![member(GRAPH_NODE), member(GRAPH_HIDDEN)])
    }
    async fn list_vertex_positions(
        &self,
        owner: &str,
    ) -> Result<Vec<common::graph::VertexPosition>, EmberTroveError> {
        self.ask("kept", Some(owner));
        let at = |kind, id: u128| common::graph::VertexPosition {
            kind,
            id: Uuid::from_u128(id),
            x: 5.0,
            y: 6.0,
        };
        Ok(vec![
            at(common::graph::VertexKind::Person, GRAPH_PERSON),
            // A task that is no longer drawn keeps its row, unanswered.
            at(common::graph::VertexKind::Task, 0x6_0005),
        ])
    }
    async fn save_vertex_positions(
        &self,
        owner: &str,
        subject: Option<&str>,
        positions: &[common::graph::VertexPosition],
    ) -> Result<(), EmberTroveError> {
        self.ask("save.owner", Some(owner));
        self.ask("save.tasks", subject);
        self.saved.lock().unwrap().extend_from_slice(positions);
        Ok(())
    }
}

struct StubBackupRepo;
#[async_trait]
impl BackupRepo for StubBackupRepo {
    async fn create(
        &self,
        _: &str,
        _: &str,
        _: i64,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: Option<&str>,
    ) -> Result<BackupJob, EmberTroveError> {
        unimplemented!()
    }
    async fn list_for_owner(&self, _: &str) -> Result<Vec<BackupJob>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<BackupJob>, EmberTroveError> {
        // No backup yet: nothing is overdue (the notifications' route).
        Ok(vec![])
    }
    async fn get(&self, _: Uuid) -> Result<BackupJob, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, _: Uuid) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn automatic_kept(&self) -> Result<Option<i32>, EmberTroveError> {
        unimplemented!()
    }
    async fn set_automatic_kept(&self, _: Option<u16>) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
}

struct StubFavoriteRepo;
#[async_trait]
impl FavoriteRepo for StubFavoriteRepo {
    async fn list_all(&self) -> Result<Vec<Favorite>, EmberTroveError> {
        unimplemented!()
    }
    async fn list(&self, _: &str) -> Result<Vec<Favorite>, EmberTroveError> {
        unimplemented!()
    }
    async fn create(
        &self,
        owner: &str,
        req: CreateFavoriteRequest,
    ) -> Result<Favorite, EmberTroveError> {
        Ok(Favorite {
            id: FavoriteId(Uuid::new_v4()),
            owner_id: owner.to_string(),
            node_id: req.node_id.map(NodeId),
            url: req.url,
            label: req.label,
            position: 0,
            created_at: Timestamp::now(),
        })
    }
    async fn delete(&self, _: FavoriteId, _: &str) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn reorder(&self, _: &str, _: &[FavoriteId]) -> Result<Vec<Favorite>, EmberTroveError> {
        unimplemented!()
    }
}

/// A minimal well-formed node for stubs that must return data (export tests).
fn fake_node(slug: &str, owner: &str) -> Node {
    Node {
        id: NodeId(Uuid::new_v4()),
        owner_id: owner.to_string(),
        node_type: NodeType::Article,
        title: format!("Title of {slug}"),
        slug: slug.to_string(),
        // A vault reference (#417): the export writes it as plain text.
        body: Some("body text, pw: [Example Admin](vault:zoho-vault)".to_string()),
        metadata: serde_json::json!({}),
        status: NodeStatus::Published,
        project_status: None,
        project_state: None,
        project_state_at: None,
        tags: vec![],
        pinned: false,
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
        edge_count: 0,
    }
}

/// People stub for the handler tests (#147). The "registry" holds one
/// person, `AZ_PERSON`, owned by `test-sub`; any other id is a 404, the way
/// another owner's person is.
const AZ_PERSON: u128 = 0xa2_0e01;
/// A second person of the caller's (S8a): one to give Ada's address to.
const AZ_SECOND_PERSON: u128 = 0xa2_0e02;
/// The membership `add_membership` writes on AZ_MY_PROJECT (#216).
const AZ_NEW_MEMBERSHIP: u128 = 0xa2_0e10;

struct StubBriefRepo;

/// Project Briefs (#282) in the authz world: writes reach the repo only for
/// the caller's own Project (saves) or a node they edit (removals); any
/// other write panics, so a missing check fails the test.
#[async_trait]
impl crate::repo::brief::BriefRepo for StubBriefRepo {
    async fn get(&self, _: NodeId) -> Result<Option<common::brief::ProjectBrief>, EmberTroveError> {
        Ok(None)
    }
    async fn for_nodes(
        &self,
        _: &[NodeId],
    ) -> Result<Vec<common::brief::ProjectBrief>, EmberTroveError> {
        Ok(vec![])
    }
    async fn save(
        &self,
        node: NodeId,
        fields: &common::brief::BriefFields,
        expected: Option<Timestamp>,
        actor: &crate::repo::activity::ActivityActor,
    ) -> Result<(common::brief::ProjectBrief, common::brief::BriefSave), EmberTroveError> {
        assert_eq!(
            node.0.as_u128(),
            AZ_MY_PROJECT,
            "authorization bypass: brief save reached the repo for {node}"
        );
        // A precondition always "fails" here: a 412 proves the route got
        // past authorization and the gates.
        if expected.is_some() {
            return Err(EmberTroveError::PreconditionFailed("stub".into()));
        }
        let now = Timestamp::now();
        Ok((
            common::brief::ProjectBrief {
                node_id: node,
                headline: fields.headline.clone(),
                pitch: fields.pitch.clone(),
                points: fields.points.clone(),
                author_id: actor.subject_id.clone(),
                stated_at: now,
                updated_at: now,
                via_token: false,
                via_token_name: None,
                mentions: vec![],
            },
            common::brief::BriefSave::Create,
        ))
    }
    async fn delete(
        &self,
        node: NodeId,
        _: Option<Timestamp>,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<(), EmberTroveError> {
        match node.0.as_u128() {
            AZ_MY_PROJECT => Err(EmberTroveError::NotFound("brief not found".into())),
            AZ_OWNED_NODE | AZ_EDIT_NODE | AZ_MY_ARTICLE => Ok(()),
            _ => panic!("authorization bypass: brief delete reached the repo for {node}"),
        }
    }
    async fn list_all(&self) -> Result<Vec<common::brief::ProjectBrief>, EmberTroveError> {
        Ok(vec![])
    }
}

struct StubFocusRepo;

/// An admin with an account of their own, for the Focus tests: the stub
/// expects `sees_all` for this subject and for no other.
const AZ_FOCUS_ADMIN: &str = "focus-admin";
/// The why-line of someone else's Focus. No response may ever carry it.
const AZ_OTHERS_WHY: &str = "their-private-reason";

/// Focus (#282) in the authz world. "test-sub" has AZ_MY_PROJECT in Focus;
/// "someone-else" has an entry too, which no test caller may reach: a call
/// made for that account panics. `sees_all` must be true for the admin
/// only. A `put` reaches the repo only for a Project the caller can see.
fn stub_focus_reader(subject: &str, sees_all: bool) {
    stub_focus_owner(subject);
    assert_eq!(
        sees_all,
        subject == AZ_FOCUS_ADMIN,
        "only an admin reads every node"
    );
}

fn stub_focus_owner(subject: &str) {
    assert_ne!(
        subject, "someone-else",
        "privacy bypass: another account's Focus reached the repo"
    );
}

fn stub_focus_item(node: NodeId, why_now: Option<&str>) -> common::project_focus::FocusItem {
    common::project_focus::FocusItem {
        node_id: node,
        why_now: why_now.map(str::to_string),
        added_at: Timestamp::now(),
    }
}

#[async_trait]
impl crate::repo::project_focus::FocusRepo for StubFocusRepo {
    async fn list(
        &self,
        subject: &str,
        sees_all: bool,
    ) -> Result<Vec<crate::repo::project_focus::FocusedProject>, EmberTroveError> {
        stub_focus_reader(subject, sees_all);
        if subject != "test-sub" {
            return Ok(vec![]);
        }
        let node = az_node(AZ_MY_PROJECT);
        Ok(vec![crate::repo::project_focus::FocusedProject {
            item: stub_focus_item(node, Some("mine")),
            node: Node {
                id: node,
                node_type: NodeType::Project,
                ..fake_node("focused", "test-sub")
            },
        }])
    }
    async fn get(
        &self,
        subject: &str,
        sees_all: bool,
        node: NodeId,
    ) -> Result<Option<common::project_focus::FocusItem>, EmberTroveError> {
        stub_focus_reader(subject, sees_all);
        Ok((subject == "test-sub" && node == az_node(AZ_MY_PROJECT))
            .then(|| stub_focus_item(node, Some("mine"))))
    }
    async fn put(
        &self,
        subject: &str,
        node: NodeId,
        why: &common::project_focus::WhyChange,
    ) -> Result<common::project_focus::FocusItem, EmberTroveError> {
        use common::project_focus::WhyChange;
        stub_focus_owner(subject);
        // The stored why-line is "mine": a put that keeps it answers it.
        let why_now = match why {
            WhyChange::Keep => Some("mine"),
            WhyChange::Set(text) => text.as_deref(),
        };
        match node.0.as_u128() {
            AZ_MY_PROJECT | AZ_VIEW_PROJECT => Ok(stub_focus_item(node, why_now)),
            _ => panic!("authorization bypass: focus put reached the repo for {node}"),
        }
    }
    async fn set_why(
        &self,
        subject: &str,
        node: NodeId,
        why_now: Option<&str>,
    ) -> Result<common::project_focus::FocusItem, EmberTroveError> {
        stub_focus_owner(subject);
        // Only "test-sub" has an entry, for AZ_MY_PROJECT.
        if subject == "test-sub" && node == az_node(AZ_MY_PROJECT) {
            Ok(stub_focus_item(node, why_now))
        } else {
            Err(EmberTroveError::NotFound("project not found".into()))
        }
    }
    async fn reorder(&self, subject: &str, nodes: &[NodeId]) -> Result<(), EmberTroveError> {
        stub_focus_owner(subject);
        assert!(
            nodes.len() <= common::project_focus::MAX_ORDER,
            "an over-long order reached the repo"
        );
        Ok(())
    }
    async fn remove(&self, subject: &str, _: NodeId) -> Result<(), EmberTroveError> {
        stub_focus_owner(subject);
        Ok(())
    }
    async fn list_all(&self) -> Result<Vec<common::backup::BackupFocus>, EmberTroveError> {
        Ok(vec![common::backup::BackupFocus {
            subject_id: "someone-else".to_string(),
            node_id: az_node(AZ_FOREIGN_NODE),
            position: 0,
            why_now: Some(AZ_OTHERS_WHY.to_string()),
            added_at: Timestamp::now(),
        }])
    }
}

/// The one address someone in the stub's registry has (Ada).
const STUB_TAKEN: &str = "taken@example.com";
/// An address that is free when the route looks and taken when it writes:
/// another save landed in between. The stub's write refuses it as the
/// database would, and from then on the collision read finds Ada.
const STUB_RACED: &str = "raced@example.com";
/// As `STUB_RACED`, but whoever took it is gone again by the second look.
const STUB_VANISHED: &str = "vanished@example.com";

thread_local! {
    static PERSON_WRITE_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A person write as the database would answer it (migration 056).
/// A write of `taken@` by anyone but Ada means the route skipped the
/// check: it fails the test loudly.
fn stub_person_write(
    owner: &str,
    id: common::id::PersonId,
    input: &common::person::PersonInput,
) -> Result<common::person::Person, EmberTroveError> {
    let keys: Vec<String> = input
        .emails
        .iter()
        .map(|e| common::person::email_key(&e.value))
        .collect();
    let is_ada = id.0.as_u128() == AZ_PERSON;
    if !is_ada && keys.iter().any(|k| k == STUB_TAKEN) {
        panic!("a save that collides reached the repo");
    }
    if keys.iter().any(|k| k == STUB_RACED || k == STUB_VANISHED) {
        PERSON_WRITE_REFUSED.with(|r| r.set(true));
        return Err(EmberTroveError::AlreadyExists(
            crate::repo::person::EMAIL_TAKEN.to_string(),
        ));
    }
    let now = Timestamp::now();
    Ok(common::person::Person {
        id,
        owner_id: owner.into(),
        display_name: input.display_name.clone(),
        company: input.company.clone(),
        position: input.position.clone(),
        emails: input.emails.clone(),
        phones: input.phones.clone(),
        addresses: input.addresses.clone(),
        notes: input.notes.clone(),
        birthday: input.birthday,
        created_at: now,
        updated_at: now,
    })
}

/// The birthday the stub's Ada is stored with (S11b).
const STUB_BORN: common::birthday::Birthday = common::birthday::Birthday {
    month: 12,
    day: 10,
    year: Some(1815),
};

thread_local! {
    /// Whose birthdays were asked for, and over which days (S11b).
    static BIRTHDAY_READS: std::cell::RefCell<Vec<(String, Date, Date)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// The reader each mention read was made for (S9), in order. Its own
    /// list: `GET /nodes/{id}` reads names on every call, and the other
    /// tests' `VIEWERS` must not see that.
    static MENTION_READERS: std::cell::RefCell<Vec<(&'static str, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The mention reads since the last look, emptied.
fn mention_reads() -> Vec<(&'static str, String)> {
    MENTION_READERS.with(|v| std::mem::take(&mut *v.borrow_mut()))
}

/// The token the stub's merge plan carries, and the merges it was asked
/// to make (by whom, kept, gone).
const STUB_MERGE_TOKEN: &str = "stub-merge-token";
thread_local! {
    static MERGES: std::cell::RefCell<Vec<(String, common::id::PersonId, common::id::PersonId)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Names one person, Ada, for whatever text it is asked about, and
/// records for whom. `mentioned_in` panics for any person but the
/// caller's own (`AZ_PERSON`): a route that asked where someone else's
/// person is mentioned must not pass on its status code alone.
struct StubMentionRepo;
impl StubMentionRepo {
    fn ada(reader: &str) -> common::mention::MentionName {
        common::mention::MentionName {
            person_id: common::id::PersonId(Uuid::from_u128(AZ_PERSON)),
            display_name: "Ada".into(),
            mine: reader == "test-sub",
            links_to: None,
        }
    }
}
#[async_trait]
impl crate::repo::mention::MentionRepo for StubMentionRepo {
    async fn for_node(
        &self,
        _: NodeId,
        reader: &str,
        _: &[common::id::PersonId],
    ) -> Result<Vec<common::mention::MentionName>, EmberTroveError> {
        MENTION_READERS.with(|v| v.borrow_mut().push(("for_node", reader.to_string())));
        Ok(vec![Self::ada(reader)])
    }
    async fn for_brief(
        &self,
        _: NodeId,
        reader: &str,
        held: &[common::id::PersonId],
    ) -> Result<Vec<common::mention::MentionName>, EmberTroveError> {
        MENTION_READERS.with(|v| v.borrow_mut().push(("for_brief", reader.to_string())));
        Ok(if held.is_empty() {
            vec![]
        } else {
            vec![Self::ada(reader)]
        })
    }
    async fn own_names(
        &self,
        reader: &str,
        held: &[common::id::PersonId],
    ) -> Result<Vec<common::mention::MentionName>, EmberTroveError> {
        MENTION_READERS.with(|v| v.borrow_mut().push(("own_names", reader.to_string())));
        Ok(if held.is_empty() {
            vec![]
        } else {
            vec![Self::ada(reader)]
        })
    }
    async fn for_notes(
        &self,
        notes: &[(common::id::NoteId, Vec<common::id::PersonId>)],
        reader: &str,
    ) -> Result<
        std::collections::HashMap<common::id::NoteId, Vec<common::mention::MentionName>>,
        EmberTroveError,
    > {
        MENTION_READERS.with(|v| v.borrow_mut().push(("for_notes", reader.to_string())));
        Ok(notes
            .iter()
            .map(|(n, _)| (*n, vec![Self::ada(reader)]))
            .collect())
    }
    async fn for_tasks(
        &self,
        tasks: &[(TaskId, Vec<common::id::PersonId>)],
        reader: &str,
    ) -> Result<std::collections::HashMap<TaskId, Vec<common::mention::MentionName>>, EmberTroveError>
    {
        MENTION_READERS.with(|v| v.borrow_mut().push(("for_tasks", reader.to_string())));
        Ok(tasks
            .iter()
            .map(|(t, _)| (*t, vec![Self::ada(reader)]))
            .collect())
    }
    async fn mentioned_in(
        &self,
        person: common::id::PersonId,
        reader: Option<&str>,
    ) -> Result<Vec<common::mention::PersonMention>, EmberTroveError> {
        assert!(
            matches!(person.0.as_u128(), AZ_PERSON | AZ_SECOND_PERSON),
            "asked where a person who is not the caller's is mentioned"
        );
        saw_viewer("mentions.mentioned_in", reader);
        Ok(vec![common::mention::PersonMention {
            node_id: NodeId(Uuid::from_u128(AZ_OWNED_NODE)),
            node_title: "A node".into(),
            node_type: common::node::NodeType::Article,
            in_body: true,
            notes: 2,
            tasks: 0,
            in_brief: false,
        }])
    }
}

struct StubPersonRepo;
#[async_trait]
impl crate::repo::person::PersonRepo for StubPersonRepo {
    async fn list(
        &self,
        owner: &str,
        q: Option<&str>,
        limit: i64,
    ) -> Result<Vec<common::person::Person>, EmberTroveError> {
        PEOPLE_LISTED
            .lock()
            .unwrap()
            .push((owner.to_string(), q.map(str::to_string), limit));
        Ok(vec![])
    }
    async fn get(
        &self,
        owner: &str,
        id: common::id::PersonId,
    ) -> Result<common::person::Person, EmberTroveError> {
        if owner == "test-sub" && matches!(id.0.as_u128(), AZ_PERSON | AZ_SECOND_PERSON) {
            let now = Timestamp::now();
            Ok(common::person::Person {
                id,
                owner_id: owner.into(),
                display_name: if id.0.as_u128() == AZ_PERSON {
                    "Ada"
                } else {
                    "Bea"
                }
                .into(),
                company: None,
                position: None,
                emails: vec![],
                phones: vec![],
                addresses: vec![],
                notes: None,
                birthday: (id.0.as_u128() == AZ_PERSON).then_some(STUB_BORN),
                created_at: now,
                // The version the stub's people are at.
                updated_at: Timestamp::UNIX_EPOCH,
            })
        } else {
            Err(EmberTroveError::NotFound(format!("person {id} not found")))
        }
    }
    async fn create(
        &self,
        owner: &str,
        input: &common::person::PersonInput,
    ) -> Result<common::person::Person, EmberTroveError> {
        stub_person_write(owner, common::id::PersonId(Uuid::new_v4()), input)
    }
    async fn update(
        &self,
        owner: &str,
        id: common::id::PersonId,
        input: &common::person::PersonInput,
        expected: Option<Timestamp>,
    ) -> Result<common::person::Person, EmberTroveError> {
        // Only the caller's own two people exist.
        self.get(owner, id).await?;
        // A version that is not the stored one (the stub's people are at
        // the epoch) is the real repo's 412.
        if expected.is_some_and(|at| at != Timestamp::UNIX_EPOCH) {
            return Err(EmberTroveError::PreconditionFailed(
                crate::repo::person::PERSON_CHANGED.into(),
            ));
        }
        stub_person_write(owner, id, input)
    }
    async fn birthdays(
        &self,
        owner: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<common::birthday::BirthdayOn>, EmberTroveError> {
        BIRTHDAY_READS.with(|r| r.borrow_mut().push((owner.to_string(), from, to)));
        Ok(common::birthday::in_window(
            [(
                common::id::PersonId(Uuid::from_u128(AZ_PERSON)),
                "Ada",
                STUB_BORN,
            )],
            from,
            to,
        ))
    }
    async fn merge_plan(
        &self,
        owner: &str,
        kept: common::id::PersonId,
        gone: common::id::PersonId,
    ) -> Result<common::person_merge::MergePlan, EmberTroveError> {
        // SECURITY: as the real read, both must be the caller's own, and
        // either one missing is one answer that names neither.
        let none = |_| EmberTroveError::NotFound("person not found".into());
        let kept_person = self.get(owner, kept).await.map_err(none)?;
        let gone_person = self.get(owner, gone).await.map_err(none)?;
        let planned = common::person_merge::plan(&kept_person, &gone_person, &[], &[], &[]);
        Ok(common::person_merge::MergePlan {
            kept,
            gone,
            kept_name: kept_person.display_name,
            gone_name: gone_person.display_name,
            result: planned.result,
            report: planned.report,
            notes_line: planned.notes_line,
            moved: 0,
            joined: Vec::new(),
            mentioned_in: 0,
            companies_moved: 0,
            companies_joined: Vec::new(),
            refusals: planned.refusals,
            token: STUB_MERGE_TOKEN.into(),
        })
    }
    async fn merge(
        &self,
        owner: &str,
        kept: common::id::PersonId,
        gone: common::id::PersonId,
        confirm: &str,
    ) -> Result<common::person::Person, EmberTroveError> {
        let none = |_| EmberTroveError::NotFound("person not found".into());
        let kept_person = self.get(owner, kept).await.map_err(none)?;
        self.get(owner, gone).await.map_err(none)?;
        if confirm != STUB_MERGE_TOKEN {
            return Err(EmberTroveError::PreconditionFailed(
                crate::repo::person_merge::PLAN_CHANGED.into(),
            ));
        }
        MERGES.with(|m| m.borrow_mut().push((owner.to_string(), kept, gone)));
        Ok(kept_person)
    }
    async fn delete(&self, _: &str, _: common::id::PersonId) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn email_collisions(
        &self,
        owner: &str,
        id: Option<common::id::PersonId>,
        emails: &[common::person::ContactPoint],
    ) -> Result<Vec<common::person::DuplicateMatch>, EmberTroveError> {
        // The real read's rule: the owner's own people only, and an id
        // that isn't theirs finds nothing.
        let known = id.is_none_or(|id| matches!(id.0.as_u128(), AZ_PERSON | AZ_SECOND_PERSON));
        if owner != "test-sub" || !known {
            return Ok(Vec::new());
        }
        let ada = common::id::PersonId(Uuid::from_u128(AZ_PERSON));
        Ok(emails
            .iter()
            .map(|e| common::person::email_key(&e.value))
            // Ada has `taken@`, and it is not a collision with herself.
            // `raced@` is hers too, from the moment a write was refused.
            .filter(|key| {
                id != Some(ada)
                    && (key == STUB_TAKEN
                        || (key == STUB_RACED && PERSON_WRITE_REFUSED.with(std::cell::Cell::get)))
            })
            .map(|_| common::person::DuplicateMatch {
                id: ada,
                display_name: "Ada".into(),
                email: "Taken@Example.com".into(),
            })
            .collect())
    }
    async fn usages(
        &self,
        _: &str,
        _: common::id::PersonId,
    ) -> Result<Vec<common::person::PersonUsage>, EmberTroveError> {
        unimplemented!()
    }
    async fn role_counts(
        &self,
        _: &str,
    ) -> Result<Vec<common::person::RoleCount>, EmberTroveError> {
        Ok(vec![])
    }
    async fn memberships_for_node(
        &self,
        node: NodeId,
    ) -> Result<Vec<common::person::Membership>, EmberTroveError> {
        if node.0.as_u128() != AZ_MY_PROJECT {
            return Ok(vec![]);
        }
        let person = self
            .get("test-sub", common::id::PersonId(Uuid::from_u128(AZ_PERSON)))
            .await?;
        Ok(vec![common::person::Membership {
            id: common::id::MembershipId(Uuid::from_u128(AZ_NEW_MEMBERSHIP)),
            node_id: node,
            person,
            role: None,
            note: None,
            created_at: Timestamp::now(),
        }])
    }
    async fn add_membership(
        &self,
        node: NodeId,
        _: common::id::PersonId,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<common::id::MembershipId, EmberTroveError> {
        match node.0.as_u128() {
            AZ_MY_PROJECT => Ok(common::id::MembershipId(Uuid::from_u128(AZ_NEW_MEMBERSHIP))),
            other => panic!("capability bypass: membership added on node {other:#x}"),
        }
    }
    async fn update_membership(
        &self,
        _: NodeId,
        _: common::id::MembershipId,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn remove_membership(
        &self,
        _: NodeId,
        _: common::id::MembershipId,
    ) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(
        &self,
    ) -> Result<
        (
            Vec<common::person::Person>,
            Vec<common::person::MembershipRecord>,
        ),
        EmberTroveError,
    > {
        Ok((vec![], vec![]))
    }
}

/// A project's stored History after two cascades (S6b), as the database
/// holds it: other nodes by id. The first closed a sub-Project `test-sub`
/// may view and one they may not; the second closed only one they may
/// not, and cancelled no task here.
fn cascade_history(node: NodeId) -> Vec<ActivityEntry> {
    let entry = |n: u128, sub_projects: &[u128]| ActivityEntry {
        id: common::id::ActivityId(Uuid::from_u128(n)),
        node_id: node,
        subject_id: "test-sub".to_string(),
        action: ActivityAction::CascadeClosed,
        metadata: common::cascade::recorded(
            ProjectState::Complete,
            None,
            &sub_projects
                .iter()
                .map(|id| az_node(*id))
                .collect::<Vec<_>>(),
            &[],
        ),
        created_at: Timestamp::now(),
    };
    vec![
        entry(1, &[AZ_VIEW_PROJECT, AZ_FOREIGN_NODE]),
        entry(2, &[AZ_FOREIGN_NODE]),
    ]
}

struct StubActivityRepo;
#[async_trait]
impl ActivityRepo for StubActivityRepo {
    async fn record(
        &self,
        _: NodeId,
        _: &str,
        _: ActivityAction,
        _: serde_json::Value,
    ) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn list(
        &self,
        node: NodeId,
        limit: i64,
        scope: Option<common::activity::ActivityScope>,
    ) -> Result<Vec<ActivityEntry>, EmberTroveError> {
        // What the real one does: only the actions of the scope asked for.
        let in_scope = |e: &ActivityEntry| scope.is_none_or(|s| s.holds(&e.action));
        // AZ_MY_PROJECT has exactly three History entries, and gives as
        // many of them as it is asked for.
        if node.0.as_u128() == AZ_MY_PROJECT {
            return Ok((1..=3u128)
                .map(|n| ActivityEntry {
                    id: common::id::ActivityId(Uuid::from_u128(n)),
                    node_id: node,
                    subject_id: "test-sub".to_string(),
                    action: ActivityAction::StatusChanged,
                    metadata: serde_json::json!({ "from": "a", "to": "b" }),
                    created_at: Timestamp::now(),
                })
                .filter(in_scope)
                .take(usize::try_from(limit).unwrap_or(0))
                .collect());
        }
        if node.0.as_u128() == AZ_PARKED_PROJECT {
            return Ok(cascade_history(node).into_iter().filter(in_scope).collect());
        }
        let entry = |n: u128, action: ActivityAction, metadata: serde_json::Value| ActivityEntry {
            id: common::id::ActivityId(Uuid::from_u128(n)),
            node_id: node,
            subject_id: "creator".to_string(),
            action,
            metadata,
            created_at: Timestamp::now(),
        };
        // One audit line first (older tests read `body[0]`), then one
        // History line.
        let entries = vec![
            entry(
                1,
                ActivityAction::PermissionGranted,
                serde_json::json!({
                    "actor_name": "Cre Ator",
                    "actor_email": "creator@example.com",
                    "invited_email": "guest@example.com",
                    "role": "viewer",
                }),
            ),
            entry(
                2,
                ActivityAction::StatusChanged,
                serde_json::json!({
                    "actor_name": "Cre Ator",
                    "actor_email": "creator@example.com",
                    "from": "Active",
                    "to": "Blocked",
                }),
            ),
        ];
        Ok(entries.into_iter().filter(in_scope).collect())
    }
    async fn list_recent_for_owner(
        &self,
        _: &str,
        _: Timestamp,
        _: i64,
    ) -> Result<Vec<common::activity::RecentActivityEntry>, EmberTroveError> {
        Ok(cascade_history(az_node(AZ_PARKED_PROJECT))
            .into_iter()
            .map(|entry| common::activity::RecentActivityEntry {
                entry,
                node_title: "a parked project".to_string(),
            })
            .collect())
    }
    async fn list_all(&self) -> Result<Vec<common::activity::ActivityRecord>, EmberTroveError> {
        Ok(vec![])
    }
    async fn latest_of(
        &self,
        _: NodeId,
        _: ActivityAction,
    ) -> Result<Option<ActivityEntry>, EmberTroveError> {
        Ok(None)
    }
}

/// Records whose report was asked for, to prove the route never widens it.
#[derive(Default)]
struct StubDataHealthRepo(std::sync::Mutex<Vec<String>>);
#[async_trait]
impl crate::repo::data_health::DataHealthRepo for StubDataHealthRepo {
    async fn report_for(
        &self,
        owner: &str,
    ) -> Result<Vec<common::data_health::RuleReport>, EmberTroveError> {
        self.0.lock().expect("lock").push(owner.to_string());
        Ok(vec![])
    }
    async fn counts_all(&self) -> Result<Vec<common::data_health::RuleCount>, EmberTroveError> {
        Ok(vec![common::data_health::RuleCount {
            rule: common::data_health::RuleId::TaskOnNonProject,
            count: 3,
        }])
    }
}

struct StubNodeVersionRepo;
#[async_trait]
impl NodeVersionRepo for StubNodeVersionRepo {
    async fn list_all(&self) -> Result<Vec<common::node_version::NodeVersion>, EmberTroveError> {
        unimplemented!()
    }
    async fn record(&self, _: NodeId, _: &str, _: &str) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn list(
        &self,
        _: NodeId,
        _: i64,
        _: i64,
    ) -> Result<Vec<common::node_version::NodeVersion>, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(
        &self,
        _: NodeId,
        _: crate::repo::node_version::Which,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<u64, EmberTroveError> {
        unimplemented!()
    }
    async fn get(
        &self,
        _: common::id::NodeVersionId,
    ) -> Result<common::node_version::NodeVersion, EmberTroveError> {
        unimplemented!()
    }
}

struct StubTemplateRepo;
#[async_trait]
impl TemplateRepo for StubTemplateRepo {
    async fn list(&self, _: Option<&str>) -> Result<Vec<NodeTemplate>, EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, id: TemplateId) -> Result<NodeTemplate, EmberTroveError> {
        if id.0.as_u128() != AZ_FOREIGN_TEMPLATE {
            return Err(EmberTroveError::NotFound("template not found".to_string()));
        }
        Ok(NodeTemplate {
            id,
            name: "private template".to_string(),
            description: None,
            node_type: NodeType::Article,
            body: "private body".to_string(),
            is_default: false,
            created_by: "someone-else".to_string(),
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
            mentions: Vec::new(),
        })
    }
    async fn create(
        &self,
        _: &str,
        _: CreateTemplateRequest,
    ) -> Result<NodeTemplate, EmberTroveError> {
        unimplemented!()
    }
    async fn update(
        &self,
        id: TemplateId,
        _: UpdateTemplateRequest,
    ) -> Result<NodeTemplate, EmberTroveError> {
        panic!("a write reached another account's template {id:?}");
    }
    async fn delete(&self, id: TemplateId) -> Result<(), EmberTroveError> {
        panic!("a delete reached another account's template {id:?}");
    }
    async fn set_default(&self, _: TemplateId, _: &str) -> Result<NodeTemplate, EmberTroveError> {
        // The repo's own rule: not yours and not there are one answer.
        Err(EmberTroveError::NotFound(
            "template not found or not owned by current user".to_string(),
        ))
    }
}

struct StubNodeLinkRepo;
#[async_trait]
impl NodeLinkRepo for StubNodeLinkRepo {
    async fn list_all(&self) -> Result<Vec<NodeLink>, EmberTroveError> {
        unimplemented!()
    }
    async fn list(&self, _: NodeId) -> Result<Vec<NodeLink>, EmberTroveError> {
        unimplemented!()
    }
    async fn create(
        &self,
        _: NodeId,
        _: CreateNodeLinkRequest,
    ) -> Result<NodeLink, EmberTroveError> {
        unimplemented!()
    }
    async fn update(
        &self,
        _: NodeId,
        _: NodeLinkId,
        _: UpdateNodeLinkRequest,
    ) -> Result<NodeLink, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, _: NodeId, _: NodeLinkId) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
}

struct StubSearchPresetRepo;
#[async_trait]
impl SearchPresetRepo for StubSearchPresetRepo {
    async fn list(&self, _: &str) -> Result<Vec<SearchPreset>, EmberTroveError> {
        unimplemented!()
    }
    async fn create(
        &self,
        _: &str,
        _: CreateSearchPresetRequest,
    ) -> Result<SearchPreset, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, _: SearchPresetId, _: &str) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
}

/// The account whose webhook list is full (`StubWebhookRepo::list`).
const HOOK_HOARDER: &str = "hook-hoarder";

thread_local! {
    /// The events whose dispatch reached the webhook list, each with the
    /// account whose hooks it was for, in order. Each test runs on its
    /// own thread.
    static HOOK_EVENTS: std::cell::RefCell<Vec<(String, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Each "may this account view these nodes" asked of the stub
    /// (`visible_titles`): the node, and for whom.
    static VISIBLE_ASKS: std::cell::RefCell<Vec<(Uuid, Option<String>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Who was asked about since the last look.
fn visible_asks() -> Vec<(Uuid, Option<String>)> {
    VISIBLE_ASKS.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

/// The events dispatched since the last look, with whose hooks each was
/// for, once the spawned dispatch tasks have had their turn.
async fn hook_events() -> Vec<(String, String)> {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    HOOK_EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

struct StubWebhookRepo;
#[async_trait]
impl WebhookRepo for StubWebhookRepo {
    async fn list(&self, owner: &str) -> Result<Vec<Webhook>, EmberTroveError> {
        // One account is at the cap; everyone else has none.
        let count = if owner == HOOK_HOARDER {
            common::webhook::MAX_WEBHOOKS_PER_OWNER
        } else {
            0
        };
        Ok((0..count)
            .map(|_| Webhook {
                id: WebhookId(Uuid::new_v4()),
                owner_id: owner.to_string(),
                url: "https://hooks.example/h".to_string(),
                secret: None,
                events: vec![],
                is_active: true,
                created_at: Timestamp::now(),
                updated_at: Timestamp::now(),
            })
            .collect())
    }
    async fn list_active_for_event(
        &self,
        event: &str,
        owner: &str,
    ) -> Result<Vec<Webhook>, EmberTroveError> {
        // Handlers fire-and-forget webhook dispatch; nothing is subscribed.
        // The event and whose hooks were asked for are noted: a dispatch
        // that got this far was let through, to that account.
        HOOK_EVENTS.with(|e| e.borrow_mut().push((event.to_string(), owner.to_string())));
        Ok(vec![])
    }
    async fn create(&self, _: &str, _: CreateWebhookRequest) -> Result<Webhook, EmberTroveError> {
        unimplemented!()
    }
    async fn update(
        &self,
        _: WebhookId,
        _: &str,
        _: UpdateWebhookRequest,
    ) -> Result<Webhook, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, _: WebhookId, _: &str) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
}

/// Records what the usage route would store, and answers a fixed report.
#[derive(Default, Clone)]
struct StubUsageRepo {
    recorded: Arc<std::sync::Mutex<Vec<common::usage::Tally>>>,
}

#[async_trait::async_trait]
impl crate::repo::usage::UsageRepo for StubUsageRepo {
    async fn record(&self, tally: &common::usage::Tally) -> Result<(), EmberTroveError> {
        self.recorded.lock().unwrap().push(tally.clone());
        Ok(())
    }
    async fn report(&self, days: i32) -> Result<common::usage::UsageReport, EmberTroveError> {
        Ok(common::usage::UsageReport {
            days,
            ..Default::default()
        })
    }
    async fn sweep(&self) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
}

/// One stored token of the stub: its auth row, its hash and its summary.
type StubToken = (
    crate::repo::api_token::TokenAuth,
    [u8; 32],
    common::api_token::TokenSummary,
);

/// In-memory tokens: what the token routes and the auth path need.
#[derive(Default, Clone)]
struct StubTokenRepo {
    rows: Arc<std::sync::Mutex<Vec<StubToken>>>,
    touched: Arc<std::sync::Mutex<Vec<(Uuid, String, i32)>>>,
}

impl StubTokenRepo {
    /// Add a token for `owner` with `secret`, expiring at `expires_at`.
    fn add(&self, owner: &str, secret: &str, expires_at: Timestamp, revoked: bool) -> Uuid {
        self.add_scoped(
            owner,
            secret,
            expires_at,
            revoked,
            &[common::api_token::Scope::NodesRead],
        )
    }

    /// [`Self::add`] with the given scopes.
    fn add_scoped(
        &self,
        owner: &str,
        secret: &str,
        expires_at: Timestamp,
        revoked: bool,
        scopes: &[common::api_token::Scope],
    ) -> Uuid {
        use common::api_token::{TokenStatus, TokenSummary};
        let id = Uuid::new_v4();
        let now = Timestamp::now();
        let revoked_at = revoked.then_some(now);
        self.rows.lock().unwrap().push((
            crate::repo::api_token::TokenAuth {
                id,
                owner_id: owner.into(),
                name: "stub".into(),
                scopes: scopes.to_vec(),
                expires_at,
                revoked_at,
            },
            crate::auth::api_token::hash(secret),
            TokenSummary {
                id,
                name: "stub".into(),
                note: None,
                prefix: common::api_token::display_prefix(secret),
                scopes: scopes.to_vec(),
                status: TokenStatus::Active,
                created_at: now,
                expires_at,
                revoked_at,
                last_used_at: None,
                last_used_route: None,
                last_used_status: None,
            },
        ));
        id
    }
}

#[async_trait]
impl crate::repo::api_token::ApiTokenRepo for StubTokenRepo {
    async fn create(
        &self,
        owner: &str,
        id: Uuid,
        new: &common::api_token::NewToken,
        prefix: &str,
        hash: &[u8; 32],
    ) -> Result<common::api_token::TokenSummary, EmberTroveError> {
        let now = Timestamp::now();
        let expires_at = now + common::when::Duration::days(i64::from(new.days));
        let summary = common::api_token::TokenSummary {
            id,
            name: new.name.clone(),
            note: new.note.clone(),
            prefix: prefix.into(),
            scopes: new.scopes.clone(),
            status: common::api_token::TokenStatus::Active,
            created_at: now,
            expires_at,
            revoked_at: None,
            last_used_at: None,
            last_used_route: None,
            last_used_status: None,
        };
        self.rows.lock().unwrap().push((
            crate::repo::api_token::TokenAuth {
                id,
                owner_id: owner.into(),
                name: new.name.clone(),
                scopes: new.scopes.clone(),
                expires_at,
                revoked_at: None,
            },
            *hash,
            summary.clone(),
        ));
        Ok(summary)
    }
    async fn list(
        &self,
        owner: &str,
    ) -> Result<Vec<common::api_token::TokenSummary>, EmberTroveError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.0.owner_id == owner)
            .map(|r| r.2.clone())
            .collect())
    }
    async fn get(
        &self,
        owner: &str,
        id: Uuid,
    ) -> Result<Option<common::api_token::TokenSummary>, EmberTroveError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.0.owner_id == owner && r.0.id == id)
            .map(|r| r.2.clone()))
    }
    async fn revoke(
        &self,
        owner: &str,
        id: Uuid,
    ) -> Result<Option<common::api_token::TokenSummary>, EmberTroveError> {
        let mut rows = self.rows.lock().unwrap();
        Ok(rows
            .iter_mut()
            .find(|r| r.0.owner_id == owner && r.0.id == id)
            .map(|r| {
                let now = Timestamp::now();
                r.0.revoked_at.get_or_insert(now);
                r.2.revoked_at = r.0.revoked_at;
                r.2.status = common::api_token::TokenStatus::Revoked;
                r.2.clone()
            }))
    }
    async fn renew(
        &self,
        owner: &str,
        old: Uuid,
        new_id: Uuid,
        days: u16,
        new_scopes: Option<&[common::api_token::Scope]>,
        prefix: &str,
        hash: &[u8; 32],
    ) -> Result<crate::repo::api_token::Renewed, EmberTroveError> {
        use crate::repo::api_token::Renewed;
        let (name, note, scopes) = {
            let mut rows = self.rows.lock().unwrap();
            let Some(r) = rows
                .iter_mut()
                .find(|r| r.0.owner_id == owner && r.0.id == old)
            else {
                return Ok(Renewed::Missing);
            };
            if r.0.revoked_at.is_some() {
                return Ok(Renewed::Revoked);
            }
            let now = Timestamp::now();
            r.0.revoked_at = Some(now);
            r.2.revoked_at = Some(now);
            r.2.status = common::api_token::TokenStatus::Revoked;
            (
                r.2.name.clone(),
                r.2.note.clone(),
                new_scopes.map_or_else(|| r.2.scopes.clone(), <[_]>::to_vec),
            )
        };
        let new = common::api_token::NewToken {
            name,
            note,
            scopes,
            days,
        };
        let made = self.create(owner, new_id, &new, prefix, hash).await?;
        Ok(Renewed::Yes(Box::new(made)))
    }
    async fn revoke_all(&self, owner: &str) -> Result<u64, EmberTroveError> {
        let mut n = 0;
        for r in self
            .rows
            .lock()
            .unwrap()
            .iter_mut()
            .filter(|r| r.0.owner_id == owner && r.0.revoked_at.is_none())
        {
            r.0.revoked_at = Some(Timestamp::now());
            r.2.status = common::api_token::TokenStatus::Revoked;
            n += 1;
        }
        Ok(n)
    }
    async fn delete(
        &self,
        owner: &str,
        id: Uuid,
    ) -> Result<crate::repo::api_token::Deleted, EmberTroveError> {
        use crate::repo::api_token::Deleted;
        let mut rows = self.rows.lock().unwrap();
        let Some(i) = rows
            .iter()
            .position(|r| r.0.owner_id == owner && r.0.id == id)
        else {
            return Ok(Deleted::Missing);
        };
        if rows[i].0.revoked_at.is_none() && rows[i].0.expires_at > Timestamp::now() {
            return Ok(Deleted::StillActive);
        }
        rows.remove(i);
        Ok(Deleted::Yes)
    }
    async fn authenticate(
        &self,
        hash: &[u8; 32],
    ) -> Result<Option<crate::repo::api_token::TokenAuth>, EmberTroveError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| &r.1 == hash)
            .map(|r| r.0.clone()))
    }
    async fn touch(&self, id: Uuid, route: &str, status: i32) -> Result<(), EmberTroveError> {
        self.touched
            .lock()
            .unwrap()
            .push((id, route.into(), status));
        Ok(())
    }
}

struct StubEditorPrefRepo;
#[async_trait]
impl crate::repo::editor_pref::EditorPrefRepo for StubEditorPrefRepo {
    async fn list_for_owner(
        &self,
        _: &str,
    ) -> Result<Vec<common::editor_pref::EditorPref>, EmberTroveError> {
        Ok(vec![])
    }
    async fn set(
        &self,
        _: &str,
        _: &str,
        _: Uuid,
        _: Option<i32>,
        _: Option<bool>,
    ) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn set_collapsed_many(
        &self,
        _: &str,
        _: &str,
        _: &[Uuid],
        _: bool,
    ) -> Result<(), EmberTroveError> {
        Ok(())
    }
}

/// One recorded call: (what, subject, scope, nodes).
type RecentCall = (String, String, Option<String>, Vec<NodeId>);

/// Records every call as (what, subject, scope, nodes), so a test can
/// check whose list was read or written and how far it saw.
#[derive(Clone, Default)]
struct StubRecentRepo {
    calls: Arc<std::sync::Mutex<Vec<RecentCall>>>,
}

impl StubRecentRepo {
    fn calls(&self) -> Vec<RecentCall> {
        self.calls.lock().unwrap().clone()
    }
    fn note(&self, what: &str, subject: &str, scope: Option<&str>, nodes: &[NodeId]) {
        self.calls.lock().unwrap().push((
            what.into(),
            subject.into(),
            scope.map(str::to_string),
            nodes.to_vec(),
        ));
    }
}

#[async_trait]
impl crate::repo::recent::RecentRepo for StubRecentRepo {
    async fn list(
        &self,
        subject: &str,
        scope: Option<&str>,
    ) -> Result<Vec<common::recent::RecentNode>, EmberTroveError> {
        self.note("list", subject, scope, &[]);
        Ok(vec![])
    }
    async fn record(
        &self,
        subject: &str,
        node: NodeId,
        scope: Option<&str>,
    ) -> Result<Vec<common::recent::RecentNode>, EmberTroveError> {
        self.note("record", subject, scope, &[node]);
        Ok(vec![])
    }
    async fn seed(
        &self,
        subject: &str,
        nodes: &[NodeId],
        scope: Option<&str>,
    ) -> Result<Vec<common::recent::RecentNode>, EmberTroveError> {
        self.note("seed", subject, scope, nodes);
        Ok(vec![])
    }
}

/// "Keep undated" (#467): each subject's own tasks, and the keeps made.
#[derive(Clone, Default)]
struct StubReviewKeptRepo {
    own: Arc<std::sync::Mutex<Vec<(String, TaskId)>>>,
    kept: Arc<std::sync::Mutex<Vec<(String, common::review::KeptTask)>>>,
}

#[async_trait]
impl crate::repo::review_kept::ReviewKeptRepo for StubReviewKeptRepo {
    async fn list(&self, subject: &str) -> Result<Vec<common::review::KeptTask>, EmberTroveError> {
        Ok(self
            .kept
            .lock()
            .unwrap()
            .iter()
            .filter(|(s, _)| s == subject)
            .map(|(_, k)| k.clone())
            .collect())
    }
    async fn keep(&self, subject: &str, task: TaskId) -> Result<bool, EmberTroveError> {
        let mine = self
            .own
            .lock()
            .unwrap()
            .iter()
            .any(|(s, t)| s == subject && *t == task);
        if mine {
            self.kept.lock().unwrap().push((
                subject.to_string(),
                common::review::KeptTask {
                    task_id: task,
                    kept_at: common::when::Timestamp::now(),
                },
            ));
        }
        Ok(mine)
    }
}

/// Quiet-project candidates per owner (#443), and the keeps made.
#[derive(Clone, Default)]
struct StubQuietRepo {
    candidates: Arc<std::sync::Mutex<Vec<(String, common::quiet::Candidate)>>>,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
}

#[async_trait]
impl crate::repo::quiet::QuietRepo for StubQuietRepo {
    async fn candidates(
        &self,
        owner: &str,
    ) -> Result<Vec<common::quiet::Candidate>, EmberTroveError> {
        self.asked.lock().unwrap().push(owner.to_string());
        Ok(self
            .candidates
            .lock()
            .unwrap()
            .iter()
            .filter(|(o, _)| o == owner)
            .map(|(_, c)| c.clone())
            .collect())
    }
    async fn keep(&self, owner: &str, node: NodeId) -> Result<bool, EmberTroveError> {
        let mut rows = self.candidates.lock().unwrap();
        let Some((_, c)) = rows
            .iter_mut()
            .find(|(o, c)| o == owner && c.node_id == node)
        else {
            return Ok(false);
        };
        c.kept_at = Some(common::when::Timestamp::now());
        Ok(true)
    }
}

/// What people did with their notifications (#433), in memory, per account.
#[derive(Clone, Default)]
struct StubNotificationRepo {
    rows: Arc<std::sync::Mutex<Vec<(String, common::notification::Mark)>>>,
    /// Review days (#460), per account.
    days: Arc<std::sync::Mutex<Vec<(String, common::review::ReviewSettings)>>>,
}

#[async_trait]
impl crate::repo::notification::NotificationRepo for StubNotificationRepo {
    async fn marks(
        &self,
        subject: &str,
        keys: &[String],
    ) -> Result<Vec<common::notification::Mark>, EmberTroveError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|(s, m)| s == subject && keys.contains(&m.key))
            .map(|(_, m)| m.clone())
            .collect())
    }
    async fn mark_read(&self, subject: &str, keys: &[String]) -> Result<(), EmberTroveError> {
        for key in keys {
            self.put(subject, key, false);
        }
        Ok(())
    }
    async fn dismiss(&self, subject: &str, key: &str) -> Result<(), EmberTroveError> {
        self.put(subject, key, true);
        Ok(())
    }
    async fn prune(&self, _: i64) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
    async fn review_settings(
        &self,
        subject: &str,
    ) -> Result<common::review::ReviewSettings, EmberTroveError> {
        Ok(self
            .days
            .lock()
            .unwrap()
            .iter()
            .find(|(s, _)| s == subject)
            .map(|(_, d)| *d)
            .unwrap_or_default())
    }
    async fn set_review_settings(
        &self,
        subject: &str,
        settings: common::review::ReviewSettings,
    ) -> Result<(), EmberTroveError> {
        let mut days = self.days.lock().unwrap();
        days.retain(|(s, _)| s != subject);
        days.push((subject.to_string(), settings));
        Ok(())
    }
}

impl StubNotificationRepo {
    fn put(&self, subject: &str, key: &str, dismissed: bool) {
        let mut rows = self.rows.lock().unwrap();
        match rows.iter_mut().find(|(s, m)| s == subject && m.key == key) {
            Some((_, m)) => {
                m.read = true;
                m.dismissed |= dismissed;
            }
            None => rows.push((
                subject.to_string(),
                common::notification::Mark {
                    key: key.to_string(),
                    read: true,
                    dismissed,
                },
            )),
        }
    }
    fn keys_of(&self, subject: &str) -> Vec<String> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .filter(|(s, _)| s == subject)
            .map(|(_, m)| m.key.clone())
            .collect()
    }
}

/// The account's vaults (#417, part B), in memory, with the rules of the
/// real repo (`checked_vault`), so a route test sees whose vaults were
/// read and written.
#[derive(Clone, Default)]
struct StubVaultRepo {
    rows: Arc<std::sync::Mutex<Vec<(String, common::vault::UserVault)>>>,
}

impl StubVaultRepo {
    fn own(&self, owner: &str) -> Vec<common::vault::UserVault> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .filter(|(o, _)| o == owner)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

#[async_trait]
impl crate::repo::vault::VaultRepo for StubVaultRepo {
    async fn list(&self, owner: &str) -> Result<Vec<common::vault::UserVault>, EmberTroveError> {
        Ok(self.own(owner))
    }
    async fn create(
        &self,
        owner: &str,
        input: &common::vault::VaultInput,
    ) -> Result<common::vault::UserVault, EmberTroveError> {
        let checked = common::vault::checked_vault(input, &self.own(owner), None)
            .map_err(|e| EmberTroveError::Validation(e.to_string()))?;
        let now = Timestamp::now();
        let vault = common::vault::UserVault {
            id: Uuid::new_v4(),
            slug: checked.slug,
            name: checked.name,
            url: checked.url,
            created_at: now,
            updated_at: now,
        };
        self.rows
            .lock()
            .unwrap()
            .push((owner.to_string(), vault.clone()));
        Ok(vault)
    }
    async fn update(
        &self,
        owner: &str,
        id: Uuid,
        input: &common::vault::VaultInput,
    ) -> Result<common::vault::UserVault, EmberTroveError> {
        let Some(expected) = input.expected_updated_at else {
            return Err(EmberTroveError::Validation("version".into()));
        };
        let own = self.own(owner);
        let Some(stored) = own.iter().find(|v| v.id == id) else {
            return Err(EmberTroveError::NotFound("vault not found".into()));
        };
        if stored.updated_at != expected {
            return Err(EmberTroveError::PreconditionFailed("changed".into()));
        }
        let checked = common::vault::checked_vault(input, &own, Some(id))
            .map_err(|e| EmberTroveError::Validation(e.to_string()))?;
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|(o, v)| o == owner && v.id == id)
            .unwrap();
        row.1.name = checked.name;
        row.1.url = checked.url;
        row.1.updated_at = Timestamp::now();
        Ok(row.1.clone())
    }
    async fn delete(&self, owner: &str, id: Uuid) -> Result<(), EmberTroveError> {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|(o, v)| !(o == owner && v.id == id));
        if rows.len() == before {
            return Err(EmberTroveError::NotFound("vault not found".into()));
        }
        Ok(())
    }
}

struct StubPkceRepo;
#[async_trait]
impl PkceRepo for StubPkceRepo {
    async fn store(&self, _: &str, _: &str) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn take(&self, _: &str, _: Duration) -> Result<Option<String>, EmberTroveError> {
        Ok(None)
    }
    async fn sweep_expired(&self, _: Duration) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
}

// ── Test helpers ──────────────────────────────────────────────────────────────

fn test_state() -> AppState {
    // Short acquire_timeout ensures the health-check DB query fails fast (~50 ms)
    // rather than blocking until the 30-second TimeoutLayer fires.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(50))
        .connect_lazy("postgres://test:test@127.0.0.1:5432/test")
        .expect("lazy pool from valid URL");

    AppState {
        pool,
        nodes: Arc::new(StubNodeRepo),
        edges: Arc::new(StubEdgeRepo),
        tags: Arc::new(StubTagRepo),
        tasks: Arc::new(StubTaskRepo),
        notes: Arc::new(StubNoteRepo),
        captures: Arc::new(StubCaptureRepo),
        attachments: Arc::new(StubAttachmentRepo),
        permissions: Arc::new(StubPermissionRepo),
        search: Arc::new(StubSearchRepo),
        graph: Arc::new(StubGraphRepo::default()),
        backup: Arc::new(StubBackupRepo),
        favorites: Arc::new(StubFavoriteRepo),
        activity: Arc::new(StubActivityRepo),
        data_health: Arc::new(StubDataHealthRepo::default()),
        people: Arc::new(StubPersonRepo),
        companies: Arc::new(StubCompanyRepo),
        company_links: Arc::new(StubCompanyLinkRepo),
        company_accounts: Arc::new(StubCompanyAccountRepo::default()),
        data_key: Some(Arc::new(account_key(ACCOUNT_KEY_A))),
        events: Arc::new(StubEventRepo::default()),
        mentions: Arc::new(StubMentionRepo),
        briefs: Arc::new(StubBriefRepo),
        focus: Arc::new(StubFocusRepo),
        task_dependencies: Arc::new(StubTaskDependencyRepo),
        task_waiting: Arc::new(StubTaskWaitingRepo),
        debriefs: Arc::new(StubDebriefRepo::default()),
        node_versions: Arc::new(StubNodeVersionRepo),
        templates: Arc::new(StubTemplateRepo),
        search_presets: Arc::new(StubSearchPresetRepo),
        node_links: Arc::new(StubNodeLinkRepo),
        webhooks: Arc::new(StubWebhookRepo),
        editor_prefs: Arc::new(StubEditorPrefRepo),
        recent: Arc::new(StubRecentRepo::default()),
        quiet: Arc::new(StubQuietRepo::default()),
        review_kept: Arc::new(StubReviewKeptRepo::default()),
        vaults: Arc::new(StubVaultRepo::default()),
        notifications: Arc::new(StubNotificationRepo::default()),
        usage: Arc::new(StubUsageRepo::default()),
        api_usage: Arc::default(),
        api_tokens: Arc::new(StubTokenRepo::default()),
        accounts: Arc::new(StubAccountRepo::default()),
        suspended: crate::auth::suspended::SuspendedSet::default(),
        demoted: crate::auth::demoted::DemotedSet::default(),
        object_store: Arc::new(NullObjectStore),
        object_deletions: Arc::new(StubObjectDeletionRepo),
        draining: Arc::default(),
        oidc: None,
        cognito_admin: None,
        notifier: None,
        cookie_key: Key::generate(),
        auth: AuthConfig {
            issuer: "https://example.com".to_string(),
            client_id: "test-client".to_string(),
            client_secret: "test-secret".to_string(),
            frontend_url: "http://localhost:3000".to_string(),
            api_external_url: "http://localhost:3003".to_string(),
            cookie_secure: false,
        },
        config: Config {
            database_url: "postgres://test:test@127.0.0.1:5432/test".to_string(),
            ..Config::default()
        },
        started_at: Instant::now(),
        request_metrics: Arc::new(crate::routes::metrics::RequestMetrics::default()),
        pkce: Arc::new(StubPkceRepo),
    }
}

fn test_app() -> Router {
    build_router(test_state()).expect("test router must build successfully")
}

async fn body_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).expect("response body must be valid JSON")
}

/// Verify a route is registered: build a request and assert the status is not 404.
/// With oidc = None the auth middleware returns 500 before any handler runs, so:
///   - 404 → route not registered
///   - anything else → route exists
async fn assert_route_registered(method: &str, uri: &str) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-forwarded-for", "127.0.0.1")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let status = test_app().oneshot(req).await.unwrap().status();
    assert_ne!(
        status,
        StatusCode::NOT_FOUND,
        "{method} {uri} must be registered (got {status})"
    );
}

// ── Health endpoint ───────────────────────────────────────────────────────────

#[tokio::test]
async fn health_returns_200() {
    let resp = test_app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn request_metrics_middleware_counts_responses() {
    // Inject a shared counter so we can read it after driving requests through
    // the real router — proves the track_requests middleware is wired in.
    let metrics = Arc::new(crate::routes::metrics::RequestMetrics::default());
    let mut state = test_state();
    state.request_metrics = metrics.clone();
    let app = build_router(state).expect("router builds");

    for _ in 0..3 {
        let _ = app
            .clone()
            .oneshot(Request::get("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
    }

    let snap = metrics.snapshot();
    assert_eq!(snap.total, 3, "all three /health responses must be counted");
    assert_eq!(snap.status_2xx, 3, "/health returns 200 → 2xx bucket");
}

#[tokio::test]
async fn request_latency_is_kept_per_route_pattern_never_per_path() {
    // Performance phase P0: the per-route latency and the request log name
    // the matched pattern. An id or a search term in the URL must never
    // become a label (that would keep user content, and grow without bound).
    let metrics = Arc::new(crate::routes::metrics::RequestMetrics::default());
    let mut state = test_state();
    state.request_metrics = metrics.clone();
    // Nested under /api, as main.rs serves it: an unknown /api path must
    // still reach the layers (it used to fall through to the outer router).
    let app = Router::new().nest("/api", build_router(state).expect("router builds"));
    let id = "3f2a1c9e-8b7d-4e6f-9a0b-1c2d3e4f5a6b";
    for uri in [
        format!("/api/nodes/{id}?q=topsecret"),
        format!("/api/nodes/{id}"),
        "/api/no-such-route/abc".to_string(),
    ] {
        let resp = app
            .clone()
            .oneshot(Request::get(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        if uri.contains("no-such-route") {
            assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        }
    }
    // A made-up method can't mint a label either (any token is a valid
    // method to http, and a 405 is still matched to its route).
    for m in ["FOO123", "BAR456"] {
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(m)
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    }
    let routes = metrics.routes_snapshot();
    let labels: Vec<&str> = routes.iter().map(|r| r.route.as_str()).collect();
    assert!(
        labels
            .iter()
            .any(|l| l.starts_with("GET ") && l.contains("/nodes/{")),
        "the node route is counted under its pattern: {labels:?}"
    );
    let node = routes
        .iter()
        .find(|r| r.route.contains("/nodes/{"))
        .unwrap();
    assert_eq!(node.count, 2, "both node requests share one label");
    for l in &labels {
        assert!(
            !l.contains(id) && !l.contains("topsecret") && !l.contains('?'),
            "{l}"
        );
        assert!(!l.contains("FOO123") && !l.contains("BAR456"), "{l}");
    }
    assert!(labels.contains(&"GET (unmatched)"), "{labels:?}");
    let other = routes
        .iter()
        .find(|r| r.route.starts_with("OTHER "))
        .unwrap();
    assert_eq!(
        other.count, 2,
        "both made-up methods share one label: {labels:?}"
    );
}

#[tokio::test]
async fn health_body_has_required_fields() {
    let resp = test_app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = body_json(resp).await;
    for field in ["status", "service", "version", "database"] {
        assert!(body.get(field).is_some(), "health body must have '{field}'");
    }
}

#[tokio::test]
async fn health_version_matches_cargo_pkg() {
    let resp = test_app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = body_json(resp).await;
    assert_eq!(
        body["version"].as_str().unwrap(),
        env!("CARGO_PKG_VERSION"),
        "health 'version' must equal CARGO_PKG_VERSION"
    );
}

#[tokio::test]
async fn health_service_field_is_correct() {
    let resp = test_app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = body_json(resp).await;
    assert_eq!(body["service"], "ember-trove-api");
}

// ── Routing fallthrough ───────────────────────────────────────────────────────
// In Axum 0.8, `Router::layer()` wraps the entire router service, so the
// `require_auth` middleware fires even for unmatched routes.  With oidc = None
// unmatched requests return 500 (OIDC not configured), not 404.  The important
// invariant is that the health endpoint is unaffected and still returns 200.

#[tokio::test]
async fn unknown_route_does_not_return_success() {
    let resp = test_app()
        .oneshot(
            Request::get("/this-path-does-not-exist")
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        !resp.status().is_success(),
        "unknown route must not return a 2xx status; got {}",
        resp.status()
    );
}

// ── Auth guard ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn protected_route_without_oidc_returns_500_with_error_field() {
    let resp = test_app()
        .oneshot(
            Request::get("/nodes")
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = body_json(resp).await;
    assert!(
        body.get("error").is_some(),
        "auth-guard error response must have 'error' field; got: {body}"
    );
}

// ── Node routes ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn nodes_list_route_registered() {
    assert_route_registered("GET", "/nodes").await;
    assert_route_registered("GET", "/nodes/project-statuses").await;
}
#[tokio::test]
async fn node_create_route_registered() {
    assert_route_registered("POST", "/nodes").await;
}
#[tokio::test]
async fn node_get_route_registered() {
    assert_route_registered("GET", &format!("/nodes/{}", Uuid::new_v4())).await;
}
#[tokio::test]
async fn node_update_route_registered() {
    assert_route_registered("PUT", &format!("/nodes/{}", Uuid::new_v4())).await;
}
#[tokio::test]
async fn node_delete_route_registered() {
    assert_route_registered("DELETE", &format!("/nodes/{}", Uuid::new_v4())).await;
}

// ── Per-node permission routes ────────────────────────────────────────────────

#[tokio::test]
async fn node_permissions_list_route_registered() {
    let nid = Uuid::new_v4();
    assert_route_registered("GET", &format!("/nodes/{nid}/permissions")).await;
}
#[tokio::test]
async fn node_permissions_grant_route_registered() {
    let nid = Uuid::new_v4();
    assert_route_registered("POST", &format!("/nodes/{nid}/permissions")).await;
}
#[tokio::test]
async fn node_permissions_revoke_route_registered() {
    let nid = Uuid::new_v4();
    let pid = Uuid::new_v4();
    assert_route_registered("DELETE", &format!("/nodes/{nid}/permissions/{pid}")).await;
}

// ── Standalone permission routes (v1.21.0) ────────────────────────────────────

#[tokio::test]
async fn standalone_permissions_list_route_registered() {
    assert_route_registered("GET", "/permissions").await;
}
#[tokio::test]
async fn standalone_permission_update_route_registered() {
    assert_route_registered("PUT", &format!("/permissions/{}", Uuid::new_v4())).await;
}
#[tokio::test]
async fn standalone_permission_delete_route_registered() {
    assert_route_registered("DELETE", &format!("/permissions/{}", Uuid::new_v4())).await;
}

// ── Other domain routes ───────────────────────────────────────────────────────

#[tokio::test]
async fn tags_list_route_registered() {
    assert_route_registered("GET", "/tags").await;
}
#[tokio::test]
async fn search_route_registered() {
    assert_route_registered("POST", "/search").await;
}
#[tokio::test]
async fn graph_route_registered() {
    // `/graph` itself has no route; the old path passed only because an
    // unknown path behind the auth layer answered 401 (found with the P0
    // fallback, which now answers 404).
    assert_route_registered("GET", "/graph/positions").await;
}
#[tokio::test]
async fn graph_data_route_registered() {
    // Performance P1: the graph's one request.
    assert_route_registered("GET", "/graph").await;
}
#[tokio::test]
async fn favorites_list_route_registered() {
    assert_route_registered("GET", "/favorites").await;
}
#[tokio::test]
async fn notes_feed_route_registered() {
    assert_route_registered("GET", "/notes").await;
}
#[tokio::test]
async fn edges_list_route_registered() {
    assert_route_registered("GET", "/edges").await;
}

// ── Template routes ───────────────────────────────────────────────────────────

#[tokio::test]
async fn templates_list_route_registered() {
    assert_route_registered("GET", "/templates").await;
}
#[tokio::test]
async fn template_create_route_registered() {
    assert_route_registered("POST", "/templates").await;
}
#[tokio::test]
async fn template_get_route_registered() {
    assert_route_registered("GET", &format!("/templates/{}", Uuid::new_v4())).await;
}
#[tokio::test]
async fn template_update_route_registered() {
    assert_route_registered("PUT", &format!("/templates/{}", Uuid::new_v4())).await;
}
#[tokio::test]
async fn template_delete_route_registered() {
    assert_route_registered("DELETE", &format!("/templates/{}", Uuid::new_v4())).await;
}

// ── Node pin route ─────────────────────────────────────────────────────────────
#[tokio::test]
async fn node_pin_route_registered() {
    assert_route_registered("PUT", &format!("/nodes/{}/pin", Uuid::new_v4())).await;
}

// ── Permission DTO unit tests ─────────────────────────────────────────────────

#[test]
fn update_permission_request_serializes_role() {
    use common::permission::UpdatePermissionRequest;
    let req = UpdatePermissionRequest {
        role: PermissionRole::Editor,
    };
    let json = serde_json::to_value(&req).unwrap();
    assert_eq!(json["role"], "editor");
}

#[test]
fn permission_role_roundtrip_all_variants() {
    for (variant, expected) in [
        (PermissionRole::Owner, "owner"),
        (PermissionRole::Editor, "editor"),
        (PermissionRole::Viewer, "viewer"),
    ] {
        let s = serde_json::to_string(&variant).unwrap();
        assert_eq!(s, format!("\"{expected}\""), "serialize {expected}");
        let back: PermissionRole = serde_json::from_str(&s).unwrap();
        assert_eq!(back, variant, "deserialize {expected}");
    }
}

// ── Search presets routes ──────────────────────────────────────────────────────

#[tokio::test]
async fn search_preset_list_route_registered() {
    assert_route_registered("GET", "/search-presets").await;
}

#[tokio::test]
async fn search_preset_create_route_registered() {
    // The test app isn't nested under /api (that was a false pass: see
    // `graph_route_registered`).
    assert_route_registered("POST", "/search-presets").await;
}

#[tokio::test]
async fn search_preset_delete_route_registered() {
    let id = Uuid::new_v4();
    assert_route_registered("DELETE", &format!("/search-presets/{id}")).await;
}

// ── Quick capture (Phase 1 / iOS Web Share Target) ───────────────────────────

#[tokio::test]
async fn inbox_quick_route_registered() {
    assert_route_registered("POST", "/inbox/quick").await;
}

// ── My Day Kanban backlog feed (Phase 4 / v2.6.0) ────────────────────────────

#[tokio::test]
async fn tasks_all_open_route_registered() {
    assert_route_registered("GET", "/tasks/all").await;
}

/// The count of tasks completed today is the caller's own, an admin's
/// included, and is answered for one day at most.
#[tokio::test]
async fn the_done_count_is_the_callers_own_and_for_one_day() {
    let app = |who| {
        Router::new()
            .nest("/tasks", crate::routes::tasks::task_router())
            .layer(axum::Extension(who))
            .with_state(test_state())
    };
    let day = "/tasks/done-count?from=2026-12-26T05:00:00Z&to=2026-12-27T05:00:00Z";
    let (status, body) = vault_call(&app(fake_claims()), "GET", day, "").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, r#"{"count":2}"#));
    let (status, body) = vault_call(&app(admin_claims()), "GET", day, "").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, r#"{"count":3}"#));

    for refused in [
        "/tasks/done-count?from=2026-12-26T05:00:00Z&to=2026-12-28T05:00:00Z",
        "/tasks/done-count?from=2026-12-27T05:00:00Z&to=2026-12-26T05:00:00Z",
    ] {
        let (status, _) = vault_call(&app(fake_claims()), "GET", refused, "").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    }
}

// ── Soft delete + undo (restore endpoints) ────────────────────────────────────
// `assert_route_registered` is vacuous for nested paths: the auth layer answers
// 500 before route matching, so even an unregistered path passes the !=404
// assertion (verified 2026-06-10; see .claude/ERRORS.md). These tests instead
// drive the real handlers through a bare router slice with claims injected.

fn fake_claims() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        sub: "test-sub".to_string(),
        email: None,
        name: None,
        roles: vec![],
        exp: i64::MAX,
    }
}

#[tokio::test]
async fn task_restore_returns_restored_task_for_an_editor_of_its_project() {
    let app = Router::new()
        .nest("/tasks", crate::routes::tasks::task_router())
        .layer(axum::Extension(fake_claims()))
        .with_state(test_state());
    let id = Uuid::new_v4();
    let resp = app
        .oneshot(
            Request::post(format!("/tasks/{id}/restore"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["id"], id.to_string());
}

#[tokio::test]
async fn note_restore_returns_restored_note_for_owner() {
    let app = Router::new()
        .nest("/notes", crate::routes::notes::note_router())
        .layer(axum::Extension(fake_claims()))
        .with_state(test_state());
    let id = Uuid::new_v4();
    let resp = app
        .oneshot(
            Request::post(format!("/notes/{id}/restore"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["id"], id.to_string());
    // Restore is scoped to its caller: the stub's note names the actor the
    // handler passed (as someone else's note, restored by them), which
    // must be the caller's sub.
    assert_eq!(json["owner_id"], "author-not-test-sub");
}

// ── Dashboard recent activity recap (Phase 7 / v2.9.0) ───────────────────────

#[tokio::test]
async fn dashboard_activity_route_registered() {
    assert_route_registered("GET", "/dashboard/activity").await;
}

// ── OAuth callback failure handling ───────────────────────────────────────────
// /auth/callback is a browser-navigation endpoint: Cognito redirects the user's
// browser there after login. On failure (missing PKCE verifier, Cognito reject,
// OIDC misconfig) the handler must respond with a 303 redirect to the frontend
// — NOT the shared `ApiError` JSON response, which a browser would render as
// the page itself. See feedback_browser_navigation_endpoints.md.

#[tokio::test]
async fn auth_callback_redirects_on_misconfig_instead_of_json_500() {
    // test_state() has oidc = None, which would make try_callback return
    // ApiError::Internal. The outer handler must turn that into a 303 redirect.
    let resp = test_app()
        .oneshot(
            Request::get("/auth/callback?code=anything&state=missing")
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::SEE_OTHER,
        "callback failures must redirect (303), not return a JSON error page"
    );
    let location = resp
        .headers()
        .get(axum::http::header::LOCATION)
        .expect("303 must include a Location header");
    assert_eq!(
        location, "http://localhost:3000",
        "redirect target must be the frontend root (test AuthConfig.frontend_url)"
    );
    assert_ne!(
        resp.headers()
            .get(axum::http::header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap_or("")),
        Some("application/json"),
        "callback failure response must not be JSON"
    );
}

#[tokio::test]
async fn auth_callback_redirects_when_state_param_missing() {
    // No `state` query param at all → no PKCE lookup possible → must redirect.
    let resp = test_app()
        .oneshot(
            Request::get("/auth/callback?code=anything")
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
}

// ── Share-token security (v2.22.4 hardening) ─────────────────────────────────

fn admin_claims() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        roles: vec!["admin".to_string()],
        ..fake_claims()
    }
}

// ── Public share links are gone (#147) ────────────────────────────────────────

/// Owner decision (#147): public share links were removed entirely. They
/// were unauthenticated read access to a node, and too easy to publish by
/// accident. No old URL may reach a handler: each is either unrouted (404)
/// or stopped by the auth layer that wraps everything that isn't public. In
/// this harness that layer answers 500, because there is no OIDC, and in
/// production it answers 401. Neither has a share handler's body.
#[tokio::test]
async fn public_share_link_routes_are_gone() {
    let node = Uuid::new_v4();
    let token = Uuid::new_v4();
    for (method, uri) in [
        ("GET", format!("/share/{token}")),
        ("GET", format!("/nodes/{node}/share")),
        ("POST", format!("/nodes/{node}/share")),
        ("DELETE", format!("/nodes/{node}/share/{token}")),
        ("DELETE", format!("/share/{token}")),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(&uri)
            .header("x-forwarded-for", "127.0.0.1")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let resp = test_app().oneshot(req).await.unwrap();
        let status = resp.status();
        assert!(
            status == StatusCode::NOT_FOUND || status == StatusCode::INTERNAL_SERVER_ERROR,
            "{method} {uri} must be unrouted or behind auth, got {status}"
        );
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&body).to_lowercase();
        assert!(
            !body.contains("share"),
            "{method} {uri} reached a share handler: {body}"
        );
    }
}

// ── Privileged & previously-untested route groups (v2.23.0) ──────────────────
// admin, backup, metrics, export, attachments, editor-prefs had no tests at
// all — the most privileged surfaces in the app. Registration first, then
// behavior where the stubs allow it.

#[tokio::test]
async fn admin_routes_registered() {
    assert_route_registered("GET", "/admin/users").await;
    assert_route_registered("POST", "/admin/users").await;
    assert_route_registered("GET", "/admin/users/roles").await;
    let id = Uuid::new_v4();
    assert_route_registered("DELETE", &format!("/admin/users/{id}")).await;
    assert_route_registered("PUT", &format!("/admin/users/{id}/roles")).await;
}

#[tokio::test]
async fn backup_routes_registered() {
    assert_route_registered("GET", "/admin/backups").await;
    assert_route_registered("POST", "/admin/backups").await;
    let id = Uuid::new_v4();
    assert_route_registered("DELETE", &format!("/admin/backups/{id}")).await;
    assert_route_registered("GET", &format!("/admin/backups/{id}/download")).await;
    assert_route_registered("GET", &format!("/admin/backups/{id}/preview")).await;
    assert_route_registered("POST", &format!("/admin/backups/{id}/restore")).await;
    assert_route_registered("GET", "/admin/backups/settings").await;
    assert_route_registered("PUT", "/admin/backups/settings").await;
}

#[tokio::test]
async fn metrics_export_attachments_editor_prefs_routes_registered() {
    assert_route_registered("GET", "/metrics").await;
    assert_route_registered("GET", "/metrics/db").await;
    assert_route_registered("GET", "/export").await;
    assert_route_registered("GET", "/data-health").await;
    let id = Uuid::new_v4();
    assert_route_registered("GET", &format!("/attachments/{id}/download")).await;
    assert_route_registered("DELETE", &format!("/attachments/{id}")).await;
    assert_route_registered("GET", "/editor-prefs").await;
    assert_route_registered("PUT", "/editor-prefs").await;
}

/// Mini-router around one protected sub-router with injected (non-admin) claims.
fn claims_app(path: &str, router: Router<crate::state::AppState>) -> Router {
    Router::new()
        .nest(path, router)
        .layer(axum::Extension(fake_claims()))
        .with_state(test_state())
}

#[tokio::test]
async fn admin_users_rejects_non_admin() {
    let resp = claims_app("/admin", crate::routes::admin::router())
        .oneshot(Request::get("/admin/users").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn backup_list_and_restore_reject_non_admin() {
    // The two most dangerous backup endpoints: read the archive list and
    // execute a restore. Both must 403 for a non-admin before any work runs.
    let app = claims_app("/admin/backups", crate::routes::backup::router());
    let resp = app
        .clone()
        .oneshot(Request::get("/admin/backups").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let id = Uuid::new_v4();
    let resp = app
        .oneshot(
            Request::post(format!("/admin/backups/{id}/restore"))
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

/// The backup settings alone: what an admin chose, if anything.
struct SettingsBackupRepo(std::sync::Mutex<Option<i32>>);

#[async_trait]
impl BackupRepo for SettingsBackupRepo {
    async fn create(
        &self,
        _: &str,
        _: &str,
        _: i64,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: Option<&str>,
    ) -> Result<BackupJob, EmberTroveError> {
        unimplemented!()
    }
    async fn list_for_owner(&self, _: &str) -> Result<Vec<BackupJob>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<BackupJob>, EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, _: Uuid) -> Result<BackupJob, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, _: Uuid) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn automatic_kept(&self) -> Result<Option<i32>, EmberTroveError> {
        Ok(*self.0.lock().unwrap())
    }
    async fn set_automatic_kept(&self, kept: Option<u16>) -> Result<(), EmberTroveError> {
        *self.0.lock().unwrap() = kept.map(i32::from);
        Ok(())
    }
}

/// Only an admin reads or changes how many automatic backups are kept,
/// and the store is not touched before the role is checked (the stub
/// behind a non-admin panics on any call).
#[tokio::test]
async fn the_backup_settings_are_an_admins_alone() {
    let app = claims_app("/admin/backups", crate::routes::backup::router());
    let resp = app
        .clone()
        .oneshot(
            Request::get("/admin/backups/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let resp = app
        .oneshot(
            Request::put("/admin/backups/settings")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"automatic_kept":1}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

/// An admin sees the default until they choose; a number outside 1..=100
/// is refused and changes nothing; `null` goes back to the default.
#[tokio::test]
async fn an_admin_chooses_how_many_automatic_backups_are_kept() {
    let repo = Arc::new(SettingsBackupRepo(std::sync::Mutex::new(None)));
    let app = Router::new()
        .nest("/admin/backups", crate::routes::backup::router())
        .layer(axum::Extension(admin_claims()))
        .with_state(AppState {
            backup: repo.clone(),
            ..test_state()
        });
    let call = |method: &str, body: Option<&str>| {
        let app = app.clone();
        let req = Request::builder()
            .method(method)
            .uri("/admin/backups/settings")
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        async move {
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
            )
        }
    };
    let (status, body) = call("GET", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body.unwrap(),
        serde_json::json!({ "automatic_kept": 10, "chosen": false, "default_kept": 10 })
    );
    let (status, body) = call("PUT", Some(r#"{"automatic_kept":3}"#)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body.unwrap(),
        serde_json::json!({ "automatic_kept": 3, "chosen": true, "default_kept": 10 })
    );
    assert_eq!(*repo.0.lock().unwrap(), Some(3));
    for bad in ["0", "101"] {
        let (status, _) = call("PUT", Some(&format!(r#"{{"automatic_kept":{bad}}}"#))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        assert_eq!(*repo.0.lock().unwrap(), Some(3), "a refusal stores nothing");
    }
    let (status, body) = call("PUT", Some(r#"{"automatic_kept":null}"#)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["chosen"], serde_json::json!(false));
    assert_eq!(*repo.0.lock().unwrap(), None);
}

/// One stored backup job (#222 restore-order test).
struct OneJobBackupRepo(BackupJob);

#[async_trait]
impl BackupRepo for OneJobBackupRepo {
    async fn create(
        &self,
        _: &str,
        _: &str,
        _: i64,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: Option<&str>,
    ) -> Result<BackupJob, EmberTroveError> {
        panic!("the pre-restore snapshot ran for an archive restore refuses")
    }
    async fn list_for_owner(&self, _: &str) -> Result<Vec<BackupJob>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<BackupJob>, EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, _: Uuid) -> Result<BackupJob, EmberTroveError> {
        Ok(self.0.clone())
    }
    async fn delete(&self, _: Uuid) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn automatic_kept(&self) -> Result<Option<i32>, EmberTroveError> {
        unimplemented!()
    }
    async fn set_automatic_kept(&self, _: Option<u16>) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
}

/// Serves one archive for every key and records every upload.
struct ArchiveStore {
    archive: bytes::Bytes,
    puts: std::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl crate::object_store::ObjectStore for ArchiveStore {
    async fn put(&self, key: &str, _: bytes::Bytes, _: &str) -> Result<(), EmberTroveError> {
        self.puts.lock().unwrap().push(key.to_string());
        Ok(())
    }
    async fn get(&self, _: &str) -> Result<bytes::Bytes, EmberTroveError> {
        Ok(self.archive.clone())
    }
    async fn delete(&self, _: &str) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn presigned_url(&self, _: &str, _: u32) -> Result<String, EmberTroveError> {
        unimplemented!()
    }
}

/// A tar.gz holding `manifest.json` at `version` and a `data.json` that
/// isn't JSON, so reaching the parser would fail differently.
fn archive_at(version: u32) -> bytes::Bytes {
    let manifest = serde_json::json!({
        "schema_version": version,
        "created_at": "2026-10-01T00:00:00Z",
        "created_by": "admin",
        "entity_counts": {"nodes": 1, "edges": 0, "tags": 0, "notes": 0, "tasks": 0, "attachments": 0}
    })
    .to_string();
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (path, data) in [
        ("manifest.json", manifest.as_bytes()),
        ("data.json", b"not json".as_slice()),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, path, data).unwrap();
    }
    bytes::Bytes::from(builder.into_inner().unwrap().finish().unwrap())
}

#[tokio::test]
async fn restore_refuses_an_old_backup_before_the_snapshot() {
    // #222: a format-2 archive is refused with a 422 before the pre-restore
    // snapshot (the repo's create panics, the store records no upload) and
    // before data.json is parsed (it isn't JSON here).
    let store = Arc::new(ArchiveStore {
        archive: archive_at(2),
        puts: std::sync::Mutex::new(Vec::new()),
    });
    let job = BackupJob {
        id: Uuid::new_v4(),
        created_by: "admin".into(),
        created_at: Timestamp::now(),
        size_bytes: 0,
        s3_key: "backups/old.tar.gz".into(),
        node_count: 1,
        edge_count: 0,
        tag_count: 0,
        note_count: 0,
        task_count: 0,
        attachment_count: 0,
        comment: None,
    };
    let state = AppState {
        backup: Arc::new(OneJobBackupRepo(job.clone())),
        object_store: store.clone(),
        ..test_state()
    };
    let res = crate::backup::execute_restore(&state, job.id, "admin").await;
    assert!(
        matches!(&res, Err(crate::error::ApiError::Validation(m)) if m.contains("older version")),
        "got {res:?}"
    );
    let preview = crate::backup::preview_restore(&state, job.id, "admin").await;
    assert!(
        matches!(&preview, Err(crate::error::ApiError::Validation(m)) if m.contains("format 2")),
        "the preview says so up front: {preview:?}"
    );
    assert!(
        store.puts.lock().unwrap().is_empty(),
        "no snapshot uploaded"
    );
}

#[tokio::test]
async fn metrics_rejects_non_admin() {
    let resp = claims_app("/metrics", crate::routes::metrics::router())
        .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

/// The database statements are admin-only too, and the role is checked
/// before the database is touched: the test pool has no database behind it,
/// so a query first would answer 500, not 403.
#[tokio::test]
async fn metrics_db_rejects_non_admin_before_any_query() {
    let resp = claims_app("/metrics", crate::routes::metrics::router())
        .oneshot(Request::get("/metrics/db").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

/// Count the entries in a ZIP body and return their names.
fn zip_entry_names(bytes: &[u8]) -> Vec<String> {
    let cursor = std::io::Cursor::new(bytes.to_vec());
    let mut archive = zip::ZipArchive::new(cursor).expect("valid zip archive");
    (0..archive.len())
        .map(|i| {
            archive
                .by_index(i)
                .expect("zip entry")
                .name()
                .expect("valid entry name") // zip 9: name() validates and returns Result
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn export_scopes_to_owned_nodes_for_non_admin() {
    // The stub returns 1 node for the owner and 2 for list_all — a non-admin
    // export must contain exactly the owner's node.
    let resp = claims_app("/export", crate::routes::export::router())
        .oneshot(Request::get("/export").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(axum::http::header::CONTENT_TYPE)
            .unwrap(),
        "application/zip"
    );
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(zip_entry_names(&body), vec!["owned-node.md"]);
    // #417, decision 6: a vault reference is the owner's own convention.
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(body.to_vec())).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut archive.by_index(0).unwrap(), &mut text).unwrap();
    assert!(
        text.ends_with("body text, pw: Zoho Vault: \"Example Admin\""),
        "{text}"
    );
}

/// The node page's download (#417): its Markdown writes a vault reference
/// as plain text, as the full export does. Its JSON is the node as stored,
/// like a backup.
#[tokio::test]
async fn a_nodes_markdown_download_writes_a_vault_reference_as_text() {
    let id = az_node(AZ_MY_ARTICLE);
    let get = |format: &'static str| {
        claims_app("/nodes", crate::routes::nodes::router()).oneshot(
            Request::get(format!("/nodes/{id}/export?format={format}"))
                .body(Body::empty())
                .unwrap(),
        )
    };
    let resp = get("markdown").await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = String::from_utf8(
        resp.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(
        text.ends_with("body text, pw: Zoho Vault: \"Example Admin\""),
        "{text}"
    );

    let resp = get("json").await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(
        json["body"],
        "body text, pw: [Example Admin](vault:zoho-vault)"
    );
}

#[tokio::test]
async fn export_includes_all_nodes_for_admin() {
    let app = Router::new()
        .nest("/export", crate::routes::export::router())
        .layer(axum::Extension(admin_claims()))
        .with_state(test_state());
    let resp = app
        .oneshot(Request::get("/export").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let names = zip_entry_names(&body);
    assert_eq!(names.len(), 2, "admin export must include all nodes");
    assert!(names.contains(&"other-users-node.md".to_string()));
}

#[tokio::test]
async fn attachment_download_and_delete_unknown_id_return_not_found() {
    // The stub holds no attachments: both handlers must 404 from the lookup,
    // before permissions or S3 are consulted.
    let app = claims_app("/attachments", crate::routes::attachments::router());
    let id = Uuid::new_v4();
    let resp = app
        .clone()
        .oneshot(
            Request::get(format!("/attachments/{id}/download"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let resp = app
        .oneshot(
            Request::delete(format!("/attachments/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn editor_prefs_list_returns_json_array() {
    let resp = claims_app("/editor-prefs", crate::routes::editor_prefs::router())
        .oneshot(Request::get("/editor-prefs").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json.is_array());
}

#[tokio::test]
async fn editor_prefs_set_validates_and_accepts() {
    let app = claims_app("/editor-prefs", crate::routes::editor_prefs::router());
    let put = |body: &str| {
        Request::put("/editor-prefs")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let id = Uuid::new_v4();
    // Valid task pref → 204.
    let resp = app
        .clone()
        .oneshot(put(&format!(
            r#"{{"entity_kind":"task","entity_id":"{id}","height":240}}"#
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    // Unknown entity kind → 422 (ApiError::Validation).
    let resp = app
        .clone()
        .oneshot(put(&format!(
            r#"{{"entity_kind":"widget","entity_id":"{id}","height":240}}"#
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Height outside the 60–4000 clamp → 422.
    let resp = app
        .oneshot(put(&format!(
            r#"{{"entity_kind":"note","entity_id":"{id}","height":12}}"#
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn editor_prefs_set_collapse_needs_a_field_and_a_note() {
    let app = claims_app("/editor-prefs", crate::routes::editor_prefs::router());
    let put = |body: String| {
        Request::put("/editor-prefs")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let id = Uuid::new_v4();
    // Collapse-only pref for a note (no height) → 204.
    let resp = app
        .clone()
        .oneshot(put(format!(
            r#"{{"entity_kind":"note","entity_id":"{id}","collapsed":true}}"#
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    // Neither height nor collapsed → 422 (nothing to save).
    let resp = app
        .clone()
        .oneshot(put(format!(
            r#"{{"entity_kind":"note","entity_id":"{id}"}}"#
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Collapse is a note-only pref → 422 for tasks.
    let resp = app
        .oneshot(put(format!(
            r#"{{"entity_kind":"task","entity_id":"{id}","collapsed":true}}"#
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn editor_prefs_bulk_collapse_validates_batch() {
    let app = claims_app("/editor-prefs", crate::routes::editor_prefs::router());
    let put = |body: String| {
        Request::put("/editor-prefs/collapsed")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let ids = |n: usize| {
        (0..n)
            .map(|_| format!("\"{}\"", Uuid::new_v4()))
            .collect::<Vec<_>>()
            .join(",")
    };
    // A normal batch of notes → 204.
    let resp = app
        .clone()
        .oneshot(put(format!(
            r#"{{"entity_kind":"note","entity_ids":[{}],"collapsed":true}}"#,
            ids(3)
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    // Empty batch → 422.
    let resp = app
        .clone()
        .oneshot(put(
            r#"{"entity_kind":"note","entity_ids":[],"collapsed":false}"#.to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Over the MAX_BULK_COLLAPSE cap → 422.
    let resp = app
        .clone()
        .oneshot(put(format!(
            r#"{{"entity_kind":"note","entity_ids":[{}],"collapsed":true}}"#,
            ids(common::editor_pref::MAX_BULK_COLLAPSE + 1)
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Collapse is note-only → 422 for tasks.
    let resp = app
        .oneshot(put(format!(
            r#"{{"entity_kind":"task","entity_ids":[{}],"collapsed":true}}"#,
            ids(1)
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

// ── Handler-level authorization (v2.31.1 fixes) ──────────────────────────────
// The repo-level fixes have Postgres tests; these prove the *handlers* make
// the right decision before any write (see "Authorization world" above).

fn patch_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::patch(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn task_patch(task: u128, body: serde_json::Value) -> StatusCode {
    claims_app("/tasks", crate::routes::tasks::task_router())
        .oneshot(patch_json(
            &format!("/tasks/{}", Uuid::from_u128(task)),
            body,
        ))
        .await
        .unwrap()
        .status()
}

/// SECURITY (owner decision, 2026-11-16): a task event goes to the hooks
/// of the task's author only while that person can still see the task's
/// node. It used to go to them whatever their rights: someone whose share
/// had ended kept hearing about every change to the tasks they wrote
/// there, against the ruling that a task follows its node's rights.
#[tokio::test]
async fn a_task_event_goes_to_its_authors_hooks_only_while_they_see_the_node() {
    let project = Uuid::from_u128(AZ_TASKS_PROJECT);
    let asked_for = |who: &str| vec![(project, Some(who.to_string()))];
    hook_events().await;
    visible_asks();

    // The caller's own task on their own Project: the question is asked
    // for them, and the event goes to their hooks.
    assert_eq!(
        task_patch(0xa2_0199, serde_json::json!({ "title": "renamed" })).await,
        StatusCode::OK
    );
    let sent = hook_events().await;
    assert_eq!(visible_asks(), asked_for("test-sub"));
    assert_eq!(sent, [("task.updated".to_string(), "test-sub".to_string())]);

    // A task on the same Project written by someone who holds nothing on
    // it. The change is made; the question is asked for **them**, not
    // for the caller; and nothing is sent, to them or to anyone.
    assert_eq!(
        task_patch(AZ_DEPARTED_TASK, serde_json::json!({ "title": "renamed" })).await,
        StatusCode::OK
    );
    let sent = hook_events().await;
    assert_eq!(visible_asks(), asked_for("departed"), "the check ran");
    assert_eq!(sent, Vec::<(String, String)>::new());

    // A task written by someone who does still see its node, changed by
    // the caller: it goes to the author's hooks, not the caller's.
    assert_eq!(
        task_patch(AZ_GUEST_TASK, serde_json::json!({ "title": "renamed" })).await,
        StatusCode::OK
    );
    let sent = hook_events().await;
    assert_eq!(
        visible_asks(),
        [(Uuid::from_u128(AZ_OWNED_NODE), Some("guest".to_string()))]
    );
    assert_eq!(sent, [("task.updated".to_string(), "guest".to_string())]);
}

/// A task event has one way out, `dispatch_task_event`, which asks who
/// still sees the node. The node dispatch refuses one, so a call site
/// that passes it there (by a variable, a literal, a helper) sends
/// nothing: it can't skip the question.
#[tokio::test]
async fn the_node_dispatch_refuses_a_task_event() {
    use common::webhook::{EVENT_NODE_UPDATED, EVENT_TASK_DELETED, EVENT_TASK_UPDATED};
    let send = |event: &'static str| {
        crate::webhook_dispatch::dispatch(
            Arc::new(StubWebhookRepo),
            event,
            Some(az_node(AZ_TASKS_PROJECT)),
            "test-sub",
            "test-sub",
        );
    };
    hook_events().await;
    send(EVENT_NODE_UPDATED);
    assert_eq!(
        hook_events().await,
        [(EVENT_NODE_UPDATED.to_string(), "test-sub".to_string())]
    );
    for event in [EVENT_TASK_UPDATED, EVENT_TASK_DELETED, "task.anything"] {
        send(event);
        assert_eq!(
            hook_events().await,
            Vec::<(String, String)>::new(),
            "{event}"
        );
    }
}

#[tokio::test]
async fn update_task_an_editor_of_its_project_can_edit_a_task() {
    let status = task_patch(0xa2_0199, serde_json::json!({ "title": "renamed" })).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_repeat_rule_from_an_older_tab_is_ignored_not_refused() {
    // S5b (ONTOLOGY §9): tasks no longer repeat. A tab left open across the
    // release still sends `recurrence`, and `today` with a completion. The
    // request is read without them, whatever they hold, and the answer
    // names no rule.
    for (rule, today) in [("weekly", "2026-11-15"), ("fortnightly", "x")] {
        let status = task_patch(
            0xa2_0199,
            serde_json::json!({ "status": "done", "recurrence": rule, "today": today }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "update with {rule:?}");

        let resp = claims_app("/tasks", crate::routes::tasks::task_router())
            .oneshot(post_json(
                "/tasks",
                serde_json::json!({
                    "title": "t",
                    "node_id": Uuid::from_u128(AZ_MY_PROJECT),
                    "recurrence": rule,
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED, "create with {rule:?}");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let task: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(task["title"], "t");
        assert!(task.get("recurrence").is_none(), "{task}");
    }
}

#[tokio::test]
async fn update_task_refuses_a_blank_or_overlong_title_as_422() {
    // #281, 1.5: PATCH skipped validation, so these reached the database's
    // CHECK and answered 500.
    for title in ["", "   ", &"a".repeat(501)] {
        let status = task_patch(0xa2_0199, serde_json::json!({ "title": title })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "title {title:?}");
    }
}

#[tokio::test]
async fn update_task_cannot_move_a_task_onto_a_node_without_access() {
    // Regression (v2.31.1): only the task's *current* node was checked, so
    // an owner could re-parent their task onto any node id.
    let dest = Uuid::from_u128(AZ_FOREIGN_NODE);
    let status = task_patch(0xa2_0199, serde_json::json!({ "node_id": dest })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn update_task_cannot_move_a_task_onto_a_view_only_node() {
    let dest = Uuid::from_u128(AZ_VIEW_NODE);
    let status = task_patch(0xa2_0199, serde_json::json!({ "node_id": dest })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// #467: only an Open task carries the decision flag. A request that
/// sets it beside another state is refused from the request alone; on a
/// stored task that isn't Open, only after the rights check, so a viewer
/// is told 403 whatever the task's state.
#[tokio::test]
async fn the_decision_flag_is_for_open_tasks_and_rights_come_first() {
    let on = serde_json::json!({ "decision": true });
    assert_eq!(task_patch(0xa2_0199, on.clone()).await, StatusCode::OK);
    assert_eq!(
        task_patch(0xa2_0199, serde_json::json!({ "decision": false })).await,
        StatusCode::OK
    );
    assert_eq!(
        task_patch(
            0xa2_0199,
            serde_json::json!({ "status": "waiting", "decision": true })
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "refused from the request alone"
    );
    assert_eq!(
        task_patch(
            0xa2_0199,
            serde_json::json!({ "status": "waiting", "decision": false })
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        task_patch(AZ_WAITING_TASK, on.clone()).await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the stored task is Waiting"
    );
    assert_eq!(
        task_patch(
            AZ_WAITING_TASK,
            serde_json::json!({ "status": "open", "decision": true })
        )
        .await,
        StatusCode::OK,
        "reopened and flagged in one save"
    );
    // A viewer: 403, never the 422 that would tell the task's state.
    assert_eq!(
        task_patch(AZ_WAITING_VIEW_TASK, on.clone()).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(task_patch(AZ_VIEW_TASK, on).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn update_task_can_move_a_task_onto_an_editable_project() {
    let dest = Uuid::from_u128(AZ_MY_PROJECT);
    let status = task_patch(0xa2_0199, serde_json::json!({ "node_id": dest })).await;
    assert_eq!(status, StatusCode::OK);
}

thread_local! {
    /// Set by the one test that moves a task out as an admin, so the stub
    /// lets that write through and still panics on anyone else's.
    static MOVED_OUT_BY_AN_ADMIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// SECURITY (#351, owner decision 2026-11-18): edit rights on both
/// Projects move a task between Projects of one account. Out to another
/// account's Project, only the owner of the Project it leaves moves it.
/// An editor who could do that kept the task after the share ended, and
/// as its new Project's owner was told how many of its prerequisites they
/// can't see. The stub panics if such a write reaches it.
#[tokio::test]
async fn only_its_projects_owner_moves_a_task_to_another_accounts_project() {
    let to = |node: u128| serde_json::json!({ "node_id": Uuid::from_u128(node) });
    let patch = |task: u128, body: serde_json::Value| async move {
        let resp = claims_app("/tasks", crate::routes::tasks::task_router())
            .oneshot(patch_json(
                &format!("/tasks/{}", Uuid::from_u128(task)),
                body,
            ))
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    };

    // An editor of someone's Project takes its task to their own Project:
    // refused, in words, and nothing is written.
    for dest in [AZ_MY_PROJECT, AZ_TASKS_PROJECT] {
        let (status, body) = patch(AZ_SHARED_TASK, to(dest)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{dest:#x}: {body}");
        assert!(
            body.contains("only the owner of a task's Project"),
            "{body}"
        );
    }
    // Someone holding an owner's rights by a grant is not the account the
    // node belongs to: the same refusal.
    let (status, body) = patch(AZ_GUEST_TASK, to(AZ_MY_PROJECT)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // To a third account's Project the caller edits: refused as well. It
    // is the two accounts that count, not whether the Project it goes to
    // is the caller's own (a second account of theirs would do as well).
    let (status, body) = patch(AZ_SHARED_TASK, to(AZ_THIRD_PARTY_PROJECT)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // Having written the task is not owning its Project (the ruling of
    // 2026-11-10: owning a task on a node is not a way in).
    let (status, body) = patch(AZ_MINE_ON_SHARED_TASK, to(AZ_MY_PROJECT)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // And the other way round: on the caller's own Project, a task that
    // someone else wrote is the caller's to take elsewhere.
    let (status, body) = patch(AZ_DEPARTED_TASK, to(AZ_SHARED_PROJECT)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Between two Projects of the same account: edit rights are enough.
    let (status, body) = patch(AZ_SHARED_TASK, to(AZ_OTHER_SHARED_PROJECT)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Everything else about the task is still an editor's to change, and
    // naming the Project it is already on is not a move.
    let (status, body) = patch(AZ_SHARED_TASK, serde_json::json!({ "title": "x" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = patch(AZ_SHARED_TASK, to(AZ_SHARED_PROJECT)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The owner of the Project it leaves takes their own task anywhere
    // they may edit, someone else's Project included.
    let (status, body) = patch(0xa2_0199, to(AZ_SHARED_PROJECT)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // An admin moves any task.
    MOVED_OUT_BY_AN_ADMIN.with(|m| m.set(true));
    let resp = Router::new()
        .nest("/tasks", crate::routes::tasks::task_router())
        .layer(axum::Extension(admin_claims()))
        .with_state(test_state())
        .oneshot(patch_json(
            &format!("/tasks/{}", Uuid::from_u128(AZ_SHARED_TASK)),
            to(AZ_MY_PROJECT),
        ))
        .await
        .unwrap();
    MOVED_OUT_BY_AN_ADMIN.with(|m| m.set(false));
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn update_task_refuses_a_move_onto_an_editable_non_project() {
    // §3.2 (#216): editor access isn't enough; only a Project takes tasks.
    let dest = Uuid::from_u128(AZ_EDIT_NODE);
    let status = task_patch(0xa2_0199, serde_json::json!({ "node_id": dest })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn update_task_refuses_someone_elses_task_on_a_node_the_caller_cannot_see() {
    // Refused as "no such task": the caller has no way to know it exists
    // (`a_foreign_thing_reads_exactly_like_a_missing_one`).
    let status = task_patch(AZ_FOREIGN_TASK, serde_json::json!({ "title": "x" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn update_task_on_a_shared_node_needs_editor_not_viewer() {
    let viewer = task_patch(AZ_VIEW_TASK, serde_json::json!({ "title": "x" })).await;
    assert_eq!(viewer, StatusCode::FORBIDDEN);
    let editor = task_patch(AZ_EDIT_TASK, serde_json::json!({ "title": "x" })).await;
    assert_eq!(editor, StatusCode::OK);
}

/// SECURITY (owner decision, 2026-11-10): the caller created these tasks
/// while a node was shared with them. Owning the task used to be enough to
/// change, delete or restore it for good. Now the node's rights decide:
/// with no grant left the task reads as missing, and a viewer is told no.
/// The stub repo panics if a write is reached.
#[tokio::test]
async fn owning_a_task_is_no_way_back_onto_a_node_after_a_revoke() {
    for (task, want) in [
        (AZ_REVOKED_TASK, StatusCode::NOT_FOUND),
        (AZ_DEMOTED_TASK, StatusCode::FORBIDDEN),
    ] {
        let id = Uuid::from_u128(task);
        for (method, uri, body) in [
            (
                "PATCH",
                format!("/tasks/{id}"),
                serde_json::json!({ "title": "still mine?" }),
            ),
            ("DELETE", format!("/tasks/{id}"), serde_json::json!({})),
            (
                "POST",
                format!("/tasks/{id}/restore"),
                serde_json::json!({}),
            ),
        ] {
            let (status, body) = by_id(
                "/tasks",
                crate::routes::tasks::task_router(),
                method,
                uri.clone(),
                body,
            )
            .await;
            assert_eq!(status, want, "{method} {uri}: {body}");
        }
    }
    // With no grant left, the answer is the one for a task that isn't there.
    let gone = by_id(
        "/tasks",
        crate::routes::tasks::task_router(),
        "DELETE",
        format!("/tasks/{}", Uuid::from_u128(AZ_REVOKED_TASK)),
        serde_json::json!({}),
    )
    .await;
    let absent = by_id(
        "/tasks",
        crate::routes::tasks::task_router(),
        "DELETE",
        format!("/tasks/{}", Uuid::from_u128(AZ_MISSING)),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(gone, absent);
}

async fn nested_revoke(node: u128, perm: u128) -> StatusCode {
    claims_app("/nodes", crate::routes::nodes::router())
        .oneshot(
            Request::delete(format!(
                "/nodes/{}/permissions/{}",
                Uuid::from_u128(node),
                Uuid::from_u128(perm)
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn revoke_permission_removes_a_grant_on_the_callers_node() {
    assert_eq!(
        nested_revoke(AZ_OWNED_NODE, AZ_PERM_GUEST).await,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn revoke_permission_is_scoped_to_the_path_node() {
    // Regression (v2.31.1, permission revoke IDOR): an owner of one node could
    // revoke a permission row of any other node by id.
    assert_eq!(
        nested_revoke(AZ_OWNED_NODE, AZ_PERM_FOREIGN).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn revoke_permission_cannot_remove_the_canonical_owner() {
    // A *granted* Owner must not lock the node's creator out.
    assert_eq!(
        nested_revoke(AZ_OWNED_NODE, AZ_PERM_CREATOR).await,
        StatusCode::FORBIDDEN
    );
}

/// SECURITY: inviting by email is a grant like any other. A *granted* Owner
/// used to be able to invite the creator's own address as a viewer, which
/// rewrote the creator's Owner row and locked them out of their node.
#[tokio::test]
async fn an_invite_cannot_downgrade_the_canonical_owner() {
    let mut state = test_state();
    state.cognito_admin = Some(Arc::new(FakeDirectory {
        by_email: Some("creator"),
        ..FakeDirectory::default()
    }));
    let invite = |role: &'static str| {
        let state = state.clone();
        async move {
            Router::new()
                .nest("/nodes", crate::routes::nodes::router())
                .layer(axum::Extension(fake_claims()))
                .with_state(state)
                .oneshot(
                    Request::post(format!("/nodes/{}/invite", Uuid::from_u128(AZ_OWNED_NODE)))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({ "email": "creator@example.com", "role": role })
                                .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
        }
    };
    // The stub repo's `grant` is unimplemented: reaching it fails the test.
    assert_eq!(invite("viewer").await, StatusCode::FORBIDDEN);
    assert_eq!(invite("editor").await, StatusCode::FORBIDDEN);
}

/// SECURITY (owner decision, 2026-11-10): sharing with an address that has
/// no account used to create one, for any owner of a node: an account and
/// an email to a stranger per request. Now only an admin's invite does.
#[tokio::test]
async fn only_an_admin_invites_an_address_that_has_no_account() {
    let invite = |claims: common::auth::AuthClaims| async move {
        let log = StepLog::default();
        let mut state = test_state();
        state.cognito_admin = Some(Arc::new(FakeDirectory {
            log: log.clone(),
            by_email: None,
            ..FakeDirectory::default()
        }));
        let resp = Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .layer(axum::Extension(claims))
            .with_state(state)
            .oneshot(
                Request::post(format!("/nodes/{}/invite", Uuid::from_u128(AZ_OWNED_NODE)))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "email": "stranger@example.com", "role": "viewer" })
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let steps = log.lock().unwrap().clone();
        (status, String::from_utf8_lossy(&bytes).into_owned(), steps)
    };

    // An owner of the node who is not an admin: refused, and no account.
    let (status, body, steps) = invite(fake_claims()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("No account uses that address"), "{body}");
    assert!(steps.is_empty(), "nothing was asked of Cognito: {steps:?}");

    // An admin: the account is made and the node shared with it.
    let (status, body, steps) = invite(admin_claims()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(steps, ["create stranger@example.com"]);
}

/// GET a nested node route as the test caller, returning status and JSON.
async fn nested_get(node: u128, tail: &str) -> (StatusCode, serde_json::Value) {
    let resp = claims_app("/nodes", crate::routes::nodes::router())
        .oneshot(
            Request::get(format!("/nodes/{}/{tail}", Uuid::from_u128(node)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// SECURITY: a node's grants are its owners' to list. A viewer used to get
/// every collaborator's id and role from the nested route, while
/// `GET /permissions?node_id=` already gave them only their own row.
#[tokio::test]
async fn the_nested_permission_list_shows_a_viewer_only_their_own_grant() {
    let subjects = |body: &serde_json::Value| -> Vec<String> {
        body.as_array()
            .unwrap()
            .iter()
            .map(|p| p["subject_id"].as_str().unwrap().to_string())
            .collect()
    };
    let (status, body) = nested_get(AZ_VIEW_NODE, "permissions").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(subjects(&body), ["test-sub"]);
    // An owner of the node still sees them all.
    let (status, body) = nested_get(AZ_OWNED_NODE, "permissions").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(subjects(&body), ["creator", "test-sub", "guest"]);
    // A stranger is refused before anything is read.
    let (status, _) = nested_get(AZ_FOREIGN_NODE, "permissions").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// SECURITY: History names who did what to everyone who can read the node,
/// and shows email addresses (actors' and invitees') to its owners only.
#[tokio::test]
async fn history_shows_email_addresses_to_owners_only() {
    let (status, body) = nested_get(AZ_VIEW_NODE, "activity").await;
    assert_eq!(status, StatusCode::OK);
    let meta = &body[0]["metadata"];
    assert_eq!(meta["actor_name"], "Cre Ator");
    assert_eq!(meta["role"], "viewer");
    assert!(meta.get("actor_email").is_none(), "{meta}");
    assert!(meta.get("invited_email").is_none(), "{meta}");
    assert!(!body.to_string().contains("@example.com"), "{body}");

    let (_, body) = nested_get(AZ_EDIT_NODE, "activity").await;
    assert!(
        !body.to_string().contains("@example.com"),
        "an editor: {body}"
    );

    let (status, body) = nested_get(AZ_OWNED_NODE, "activity").await;
    assert_eq!(status, StatusCode::OK);
    let meta = &body[0]["metadata"];
    assert_eq!(meta["actor_email"], "creator@example.com");
    assert_eq!(meta["invited_email"], "guest@example.com");
}

/// S6d: `scope` splits a node's log into its History and its audit trail.
/// SECURITY: rights come first (a stranger gets 403 whatever they send),
/// and the email rule holds in every scope.
#[tokio::test]
async fn the_activity_scope_is_read_after_the_rights_check() {
    let actions = |body: &serde_json::Value| -> Vec<String> {
        body.as_array()
            .into_iter()
            .flatten()
            .map(|e| e["action"].as_str().unwrap_or("?").to_string())
            .collect()
    };
    // A stranger: 403 for a good scope and for nonsense alike.
    for tail in ["activity?scope=history", "activity?scope=nonsense"] {
        let (status, _) = nested_get(AZ_FOREIGN_NODE, tail).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{tail}");
    }
    // A viewer: nonsense is a 422, and each scope is its own list.
    let (status, _) = nested_get(AZ_VIEW_NODE, "activity?scope=nonsense").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = nested_get(AZ_VIEW_NODE, "activity?scope=").await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "empty is not a scope"
    );
    let (status, history) = nested_get(AZ_VIEW_NODE, "activity?scope=history").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(actions(&history), ["status_changed"]);
    let (_, audit) = nested_get(AZ_VIEW_NODE, "activity?scope=audit").await;
    assert_eq!(actions(&audit), ["permission_granted"]);
    // No scope: everything, as an older page asks. Not the audit trail
    // alone.
    let (_, all) = nested_get(AZ_VIEW_NODE, "activity").await;
    assert_eq!(actions(&all), ["permission_granted", "status_changed"]);

    // Emails: owners only, in History as in the audit trail.
    assert!(!history.to_string().contains("@example.com"), "{history}");
    assert_eq!(history[0]["metadata"]["actor_name"], "Cre Ator");
    assert_eq!(history[0]["metadata"]["to"], "Blocked");
    assert!(!audit.to_string().contains("@example.com"), "{audit}");
    let (_, owners) = nested_get(AZ_OWNED_NODE, "activity?scope=history").await;
    assert_eq!(owners[0]["metadata"]["actor_email"], "creator@example.com");
}

/// The answer says when the node has more entries than it holds, in a
/// header: the page can't tell from the count (an entry its reader may
/// not see is left out after the limit).
#[tokio::test]
async fn the_activity_read_says_when_there_are_more() {
    let read = |tail: &'static str| async move {
        let resp = claims_app("/nodes", crate::routes::nodes::router())
            .oneshot(
                Request::get(format!("/nodes/{}/{tail}", Uuid::from_u128(AZ_MY_PROJECT)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let more = resp
            .headers()
            .get(common::activity::MORE_HEADER)
            .map(|v| v.to_str().unwrap_or("?").to_string());
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        (json.as_array().map_or(0, Vec::len), more)
    };
    // Three exist. Asked for two: two, and "more".
    assert_eq!(
        read("activity?scope=history&limit=2").await,
        (2, Some("1".to_string()))
    );
    // Asked for three or more: all three, and no header.
    assert_eq!(read("activity?scope=history&limit=3").await, (3, None));
    assert_eq!(read("activity?scope=history").await, (3, None));
    // The audit scope of the same node has none, so nothing more.
    assert_eq!(read("activity?scope=audit&limit=1").await, (0, None));
}

/// S6d: the notes a node's page reads carry what the caller may do to each
/// one, so the repo must be asked as the caller. SECURITY: a stranger is
/// refused before any note is read; the feed's flags are for the caller
/// even when an admin's list has no owner scope.
#[tokio::test]
async fn the_note_reads_ask_as_the_caller() {
    let get = |claims: common::auth::AuthClaims, path: String| async move {
        let resp = Router::new()
            .nest(
                "/nodes/{node_id}/notes",
                crate::routes::notes::node_note_router(),
            )
            .nest("/notes", crate::routes::notes::note_router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    };
    let notes_of = |node: u128| format!("/nodes/{}/notes", Uuid::from_u128(node));

    let (status, body) = get(fake_claims(), notes_of(AZ_VIEW_NODE)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body[0]["body"], "reader=test-sub admin=false");
    // The flags are on the wire, beside the note's own fields.
    assert_eq!(body[0]["may_edit"], false);
    assert_eq!(body[0]["may_remove"], false);
    assert!(body[0].get("edited_at").is_some());
    // A stranger: refused, and nothing of a note in the answer.
    let (status, body) = get(fake_claims(), notes_of(AZ_FOREIGN_NODE)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!body.to_string().contains("reader="), "{body}");
    // An admin reads any node, as themself.
    let admin = common::auth::AuthClaims {
        sub: "the-admin".to_string(),
        ..admin_claims()
    };
    let (status, body) = get(admin, notes_of(AZ_FOREIGN_NODE)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["body"], "reader=the-admin admin=true");

    // The feed: an admin's list has no owner scope, and its flags are
    // still read for the admin's own subject, never for "nobody".
    // The feed: `the_posted_notes_feed_keeps_the_callers_scope`.
}

/// SECURITY: a tag is its owner's. Attaching someone else's by id and
/// reading the node's tags back showed its name, colour and owner; ids
/// leak through History. A foreign tag answers exactly like a missing one.
#[tokio::test]
async fn only_ones_own_tag_can_be_attached() {
    let attach = |node: u128, tag: u128| async move {
        let resp = claims_app("/nodes", crate::routes::nodes::router())
            .oneshot(
                Request::post(format!(
                    "/nodes/{}/tags/{}",
                    Uuid::from_u128(node),
                    Uuid::from_u128(tag)
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        // The message names the id asked for; compare without it.
        let body =
            String::from_utf8_lossy(&bytes).replace(&Uuid::from_u128(tag).to_string(), "<id>");
        (status, body)
    };
    assert_eq!(
        attach(AZ_EDIT_NODE, AZ_MY_TAG).await.0,
        StatusCode::NO_CONTENT
    );
    let foreign = attach(AZ_EDIT_NODE, AZ_FOREIGN_TAG).await;
    let missing = attach(AZ_EDIT_NODE, 0xdead).await;
    assert_eq!(foreign.0, StatusCode::NOT_FOUND);
    assert_eq!(foreign, missing, "a foreign tag reads as a missing one");
    // The node's rights still come first.
    assert_eq!(
        attach(AZ_VIEW_NODE, AZ_MY_TAG).await.0,
        StatusCode::FORBIDDEN
    );
}

/// POST JSON to a route as `claims`, returning status and body text.
async fn post_as(
    claims: common::auth::AuthClaims,
    mount: &str,
    router: Router<crate::state::AppState>,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let resp = Router::new()
        .nest(mount, router)
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(
            Request::post(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// SECURITY: every change is posted to each of an account's webhooks, so
/// their number is capped, and a request is checked before any DNS lookup
/// or write (the stub's `create` is unimplemented: reaching it fails).
#[tokio::test]
async fn webhooks_are_capped_per_account_and_validated_first() {
    let hook = |events: serde_json::Value| serde_json::json!({ "url": "https://hooks.example/h", "events": events });
    let hoarder = common::auth::AuthClaims {
        sub: HOOK_HOARDER.to_string(),
        ..fake_claims()
    };
    let (status, body) = post_as(
        hoarder,
        "/webhooks",
        crate::routes::webhooks::router(),
        "/webhooks",
        hook(serde_json::json!(["node.created"])),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("at most 20"), "{body}");

    // An event that doesn't exist, and an over-long URL: refused as given.
    for bad in [
        hook(serde_json::json!(["node.exploded"])),
        serde_json::json!({ "url": format!("https://hooks.example/{}", "a".repeat(3000)) }),
    ] {
        let (status, body) = post_as(
            fake_claims(),
            "/webhooks",
            crate::routes::webhooks::router(),
            "/webhooks",
            bad,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
}

/// SECURITY: a link the app will open is http or https, checked by the API
/// and not only by the form that sends it.
#[tokio::test]
async fn a_favourite_link_must_be_a_web_address() {
    let fav = |url: &str| serde_json::json!({ "url": url, "label": "x" });
    for bad in [
        "javascript:alert(1)",
        " javascript:alert(1)",
        "data:text/html,x",
        "example.com",
    ] {
        let (status, body) = post_as(
            fake_claims(),
            "/favorites",
            crate::routes::favorites::router(),
            "/favorites",
            fav(bad),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}: {body}");
    }
    let (status, _) = post_as(
        fake_claims(),
        "/favorites",
        crate::routes::favorites::router(),
        "/favorites",
        fav("https://example.com/a"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

/// Send one request as the test caller through the whole router of a
/// resource, returning status and body text.
async fn by_id(
    mount: &str,
    router: Router<crate::state::AppState>,
    method: &str,
    uri: String,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let resp = claims_app(mount, router)
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// SECURITY: a route that takes a thing's own id must not say whether the
/// id is real to someone who may not see the thing. These routes answered
/// 404 for an id that doesn't exist and 403 for one that does. Each pair
/// below is the same request for a foreign id and for a missing one: the
/// status and the body must match, and nothing may be written (a stub
/// write reached by a foreign id panics or is unimplemented).
#[tokio::test]
async fn a_foreign_thing_reads_exactly_like_a_missing_one() {
    use crate::routes::{
        attachments, edges, nodes, permissions, project_focus, tags, tasks, templates,
    };
    let id = |n: u128| Uuid::from_u128(n);
    let none = || serde_json::json!({});
    let title = || serde_json::json!({ "title": "x" });
    let tag = || serde_json::json!({ "name": "x", "color": "#000000" });
    let template = || serde_json::json!({ "name": "x", "node_type": "article", "body": "b" });
    let role = || serde_json::json!({ "role": "viewer" });
    let convert = || serde_json::json!({ "edge_type": "related_to" });
    type Case = (
        &'static str,
        fn() -> Router<crate::state::AppState>,
        &'static str,
        String,
        String,
        serde_json::Value,
    );
    let cases: Vec<Case> = vec![
        (
            "/tasks",
            tasks::task_router,
            "PATCH",
            format!("/tasks/{}", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}", id(AZ_MISSING)),
            title(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "DELETE",
            format!("/tasks/{}", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "POST",
            format!("/tasks/{}/restore", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/restore", id(AZ_MISSING)),
            none(),
        ),
        // Who a task waits on (#455).
        (
            "/tasks",
            tasks::task_router,
            "GET",
            format!("/tasks/{}/waiting", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/waiting", id(AZ_MISSING)),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "PUT",
            format!("/tasks/{}/waiting", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/waiting", id(AZ_MISSING)),
            serde_json::json!({ "on": null, "since": "2026-12-01", "today": "2026-12-09" }),
        ),
        // Task dependencies (S5d): the task in the path. (The task named
        // in the body has its own test: both URIs here get one body.)
        (
            "/tasks",
            tasks::task_router,
            "GET",
            format!("/tasks/{}/dependencies", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/dependencies", id(AZ_MISSING)),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "POST",
            format!("/tasks/{}/dependencies", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/dependencies", id(AZ_MISSING)),
            serde_json::json!({ "depends_on": id(AZ_MY_TASK) }),
        ),
        (
            "/tasks",
            tasks::task_router,
            "DELETE",
            format!(
                "/tasks/{}/dependencies/{}",
                id(AZ_FOREIGN_TASK),
                id(AZ_MY_TASK)
            ),
            format!("/tasks/{}/dependencies/{}", id(AZ_MISSING), id(AZ_MY_TASK)),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "POST",
            format!("/tasks/{}/dependencies/candidates", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/dependencies/candidates", id(AZ_MISSING)),
            serde_json::json!({ "q": "" }),
        ),
        (
            "/tasks",
            tasks::task_router,
            "DELETE",
            format!("/tasks/{}/dependencies/not-shown", id(AZ_FOREIGN_TASK)),
            format!("/tasks/{}/dependencies/not-shown", id(AZ_MISSING)),
            none(),
        ),
        (
            "/attachments",
            attachments::router,
            "GET",
            format!("/attachments/{}/download", id(AZ_FOREIGN_ATTACHMENT)),
            format!("/attachments/{}/download", id(AZ_MISSING)),
            none(),
        ),
        (
            "/attachments",
            attachments::router,
            "DELETE",
            format!("/attachments/{}", id(AZ_FOREIGN_ATTACHMENT)),
            format!("/attachments/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/edges",
            edges::router,
            "DELETE",
            format!("/edges/{}", id(AZ_HIDDEN_EDGE)),
            format!("/edges/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/edges",
            edges::router,
            "POST",
            format!("/edges/{}/convert", id(AZ_HIDDEN_EDGE)),
            format!("/edges/{}/convert", id(AZ_MISSING)),
            convert(),
        ),
        (
            "/permissions",
            permissions::router,
            "PUT",
            format!("/permissions/{}", id(AZ_PERM_FOREIGN)),
            format!("/permissions/{}", id(AZ_MISSING)),
            role(),
        ),
        (
            "/permissions",
            permissions::router,
            "DELETE",
            format!("/permissions/{}", id(AZ_PERM_FOREIGN)),
            format!("/permissions/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/tags",
            tags::router,
            "PUT",
            format!("/tags/{}", id(AZ_FOREIGN_TAG)),
            format!("/tags/{}", id(AZ_MISSING)),
            tag(),
        ),
        (
            "/tags",
            tags::router,
            "DELETE",
            format!("/tags/{}", id(AZ_FOREIGN_TAG)),
            format!("/tags/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/templates",
            templates::router,
            "GET",
            format!("/templates/{}", id(AZ_FOREIGN_TEMPLATE)),
            format!("/templates/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/templates",
            templates::router,
            "PUT",
            format!("/templates/{}", id(AZ_FOREIGN_TEMPLATE)),
            format!("/templates/{}", id(AZ_MISSING)),
            template(),
        ),
        (
            "/templates",
            templates::router,
            "DELETE",
            format!("/templates/{}", id(AZ_FOREIGN_TEMPLATE)),
            format!("/templates/{}", id(AZ_MISSING)),
            none(),
        ),
        (
            "/templates",
            templates::router,
            "PUT",
            format!("/templates/{}/set-default", id(AZ_FOREIGN_TEMPLATE)),
            format!("/templates/{}/set-default", id(AZ_MISSING)),
            none(),
        ),
        (
            "/nodes",
            nodes::router,
            "GET",
            format!("/nodes/slug/{AZ_FOREIGN_SLUG}"),
            "/nodes/slug/no-such-slug".to_string(),
            none(),
        ),
        // Focus (#282): putting a project you can't see in your Focus.
        (
            "/focus",
            project_focus::router,
            "PUT",
            format!("/focus/{}", id(AZ_FOREIGN_NODE)),
            format!("/focus/{}", id(AZ_MISSING)),
            none(),
        ),
    ];
    for (mount, router, method, foreign, absent, body) in cases {
        let got = by_id(mount, router(), method, foreign.clone(), body.clone()).await;
        let want = by_id(mount, router(), method, absent, body).await;
        assert_eq!(
            got.0,
            StatusCode::NOT_FOUND,
            "{method} {foreign}: {}",
            got.1
        );
        assert_eq!(got, want, "{method} {foreign}");
        assert!(!got.1.contains("private"), "{method} {foreign}: {}", got.1);
    }
}

/// SECURITY (#426, slice 3): an admin reads someone else's template, but
/// may not change or delete it. A plain 403 (they can see it), and the
/// stub panics if a write reaches the repo.
#[tokio::test]
async fn an_admin_reads_another_accounts_template_and_cannot_write_it() {
    use crate::routes::templates;
    let uri = format!("/templates/{}", Uuid::from_u128(AZ_FOREIGN_TEMPLATE));
    let body = serde_json::json!({ "name": "t", "node_type": "article", "body": "b" });
    for (method, want) in [
        ("GET", StatusCode::OK),
        ("PUT", StatusCode::FORBIDDEN),
        ("DELETE", StatusCode::FORBIDDEN),
    ] {
        let resp = Router::new()
            .nest("/templates", templates::router())
            .layer(axum::Extension(admin_claims()))
            .with_state(test_state())
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(&uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), want, "{method}");
    }
}

/// The other half: someone who can already see the thing is told plainly
/// that they may not change it, and may read what a viewer may read.
#[tokio::test]
async fn a_viewer_is_still_told_no_rather_than_not_found() {
    use crate::routes::{attachments, edges, nodes, tasks};
    let id = |n: u128| Uuid::from_u128(n);
    let none = || serde_json::json!({});
    for (mount, router, method, uri, body) in [
        (
            "/tasks",
            tasks::task_router as fn() -> _,
            "PATCH",
            format!("/tasks/{}", id(AZ_VIEW_TASK)),
            serde_json::json!({ "title": "x" }),
        ),
        (
            "/tasks",
            tasks::task_router,
            "DELETE",
            format!("/tasks/{}", id(AZ_VIEW_TASK)),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "POST",
            format!("/tasks/{}/dependencies", id(AZ_VIEW_TASK)),
            serde_json::json!({ "depends_on": id(AZ_MY_TASK) }),
        ),
        (
            "/tasks",
            tasks::task_router,
            "DELETE",
            format!(
                "/tasks/{}/dependencies/{}",
                id(AZ_VIEW_TASK),
                id(AZ_MY_TASK)
            ),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "POST",
            format!("/tasks/{}/dependencies/candidates", id(AZ_VIEW_TASK)),
            serde_json::json!({ "q": "" }),
        ),
        (
            "/nodes",
            nodes::router,
            "DELETE",
            format!("/nodes/{}/edges/not-shown", id(AZ_VIEW_NODE)),
            none(),
        ),
        (
            "/tasks",
            tasks::task_router,
            "DELETE",
            format!("/tasks/{}/dependencies/not-shown", id(AZ_VIEW_TASK)),
            none(),
        ),
        (
            "/attachments",
            attachments::router,
            "DELETE",
            format!("/attachments/{}", id(AZ_VIEW_ATTACHMENT)),
            none(),
        ),
        (
            "/edges",
            edges::router,
            "DELETE",
            format!("/edges/{}", id(AZ_STRANGERS_RELATED_EDGE)),
            none(),
        ),
    ] {
        let (status, body) = by_id(mount, router(), method, uri.clone(), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
    }
    let (status, body) = by_id(
        "/nodes",
        nodes::router(),
        "GET",
        format!("/nodes/slug/{AZ_VIEW_SLUG}"),
        none(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn standalone_permission_delete_applies_the_same_checks() {
    let delete = |perm: u128| async move {
        claims_app("/permissions", crate::routes::permissions::router())
            .oneshot(
                Request::delete(format!("/permissions/{}", Uuid::from_u128(perm)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    };
    // Someone else's grant on a node the caller doesn't own: no such grant.
    assert_eq!(delete(AZ_PERM_FOREIGN).await, StatusCode::NOT_FOUND);
    // The caller's own grant on a node they only view: they know it is
    // there, so the refusal says so.
    assert_eq!(delete(0xa2_0206).await, StatusCode::FORBIDDEN);
    // Canonical-owner backstop (the standalone route used to skip it).
    assert_eq!(delete(AZ_PERM_CREATOR).await, StatusCode::FORBIDDEN);
    assert_eq!(delete(AZ_PERM_GUEST).await, StatusCode::NO_CONTENT);
}

// ── POST /edges duplicate (#129) ─────────────────────────────────────────────

async fn post_edge(target: u128) -> (StatusCode, serde_json::Value) {
    post_typed_edge(AZ_EDIT_NODE, target, "references").await
}

async fn post_typed_edge(
    source: u128,
    target: u128,
    edge_type: &str,
) -> (StatusCode, serde_json::Value) {
    let resp = claims_app("/edges", crate::routes::edges::router())
        .oneshot(
            Request::post("/edges")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "source_id": Uuid::from_u128(source),
                        "target_id": Uuid::from_u128(target),
                        "edge_type": edge_type,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn create_edge_reports_a_duplicate_as_409() {
    let (status, _) = post_edge(AZ_OWNED_NODE).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = post_edge(AZ_VIEW_NODE).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "already linked as references");
}

// ── POST /edges ontology rules (#224) ────────────────────────────────────────

#[tokio::test]
async fn contains_needs_edit_rights_on_the_child_too() {
    // §14: a home claims the child, so viewing it isn't enough. The pair
    // (an Article as a home) breaks the containment table as well: the 403
    // comes first, so the kinds stay hidden.
    let (status, _) = post_typed_edge(AZ_EDIT_NODE, AZ_VIEW_NODE, "contains").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn edge_rules_never_answer_a_stranger() {
    // No access to the target: the authZ answer, never the rule's 422.
    for edge_type in ["contains", "wiki_link", "depends_on"] {
        let (status, _) = post_typed_edge(AZ_EDIT_NODE, AZ_FOREIGN_NODE, edge_type).await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
            "{edge_type}: {status}"
        );
    }
}

#[tokio::test]
async fn a_home_can_be_released_from_the_childs_side() {
    let delete = |edge: u128| async move {
        claims_app("/edges", crate::routes::edges::router())
            .oneshot(
                Request::delete(format!("/edges/{}", Uuid::from_u128(edge)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    };
    // The caller edits the child (their Project) but not the home.
    assert_eq!(delete(AZ_FOREIGN_HOME_EDGE).await, StatusCode::NO_CONTENT);
    // `related_to` has no direction: either end's editor (§14, #226).
    assert_eq!(
        delete(AZ_FOREIGN_RELATED_EDGE).await,
        StatusCode::NO_CONTENT
    );
    // An editor of neither end (a stranger to one, a viewer of the other)
    // still may not.
    assert_eq!(
        delete(AZ_STRANGERS_RELATED_EDGE).await,
        StatusCode::FORBIDDEN
    );
    // Any other link still belongs to its source's editors.
    assert_eq!(delete(AZ_FOREIGN_LINK_EDGE).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_wiki_link_cannot_be_deleted_by_hand() {
    // #281, 2.1 (ONTOLOGY §6.6): the edge mirrors `[[Title]]` in the text.
    // Deleted by hand it came back on the next save. The stub's delete
    // panics if a wiki link reaches it.
    let delete = |edge: u128| async move {
        let resp = claims_app("/edges", crate::routes::edges::router())
            .oneshot(
                Request::delete(format!("/edges/{}", Uuid::from_u128(edge)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    };
    // The caller edits the source: refused for what the link is.
    let (status, body) = delete(AZ_MY_WIKI_EDGE).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("can't be added or removed by hand"), "{body}");
    // Rights still come first: a stranger to the source gets the same 403
    // as for any link, and learns nothing about its type.
    let (status, body) = delete(AZ_FOREIGN_WIKI_EDGE).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!body.contains("wiki"), "{body}");
}

/// `POST /edges/{id}/convert` (#228): rights first (to delete the old link
/// and create the new one), then which conversions exist.
#[tokio::test]
async fn a_link_converts_only_for_someone_who_could_delete_and_recreate_it() {
    let convert = |edge: u128, to: &'static str| async move {
        claims_app("/edges", crate::routes::edges::router())
            .oneshot(
                Request::post(format!("/edges/{}/convert", Uuid::from_u128(edge)))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "edge_type": to }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    };
    // The child's editor may turn a home they can see into a related link,
    // which then runs from their own node (the stub asserts the swap).
    assert_eq!(
        convert(AZ_VISIBLE_HOME_EDGE, "related_to").await,
        StatusCode::NO_CONTENT
    );
    // ... but not into a references link, which belongs to the parent.
    assert_eq!(
        convert(AZ_VISIBLE_HOME_EDGE, "references").await,
        StatusCode::FORBIDDEN
    );
    // A related link needs a parent they can see.
    assert_eq!(
        convert(AZ_FOREIGN_HOME_EDGE, "related_to").await,
        StatusCode::FORBIDDEN
    );
    // Only after the rights: a structural target is no conversion.
    assert_eq!(
        convert(AZ_VISIBLE_HOME_EDGE, "depends_on").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // A stranger is refused before anything is judged, and a directed link
    // belongs to its source's editors.
    assert_eq!(
        convert(AZ_STRANGERS_RELATED_EDGE, "wiki_link").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        convert(AZ_FOREIGN_LINK_EDGE, "related_to").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(convert(0xdead, "related_to").await, StatusCode::NOT_FOUND);

    // S7a: a link can be turned round as it is converted. The new link
    // runs from the old target, so that end must be the caller's to edit.
    let turn = |edge: u128, to: &'static str| async move {
        claims_app("/edges", crate::routes::edges::router())
            .oneshot(
                Request::post(format!("/edges/{}/convert", Uuid::from_u128(edge)))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "edge_type": to, "reverse": true }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    };
    // Their Article "derived from" their Project becomes "the Project
    // references the Article" (the stub asserts the swap).
    assert_eq!(
        turn(AZ_MY_FILED_EDGE, "references").await,
        StatusCode::NO_CONTENT
    );
    // Onto a node they may only view: they could delete the old link, but
    // may not write the new one there.
    assert_eq!(
        turn(AZ_FILED_ON_VIEWED_EDGE, "references").await,
        StatusCode::FORBIDDEN
    );
    // A related link has no direction to turn; nothing else opens up.
    assert_eq!(
        turn(AZ_MY_FILED_EDGE, "related_to").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        turn(AZ_MY_FILED_EDGE, "contains").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // A link the caller has no say over is refused before it is judged.
    assert_eq!(
        turn(AZ_FOREIGN_LINK_EDGE, "references").await,
        StatusCode::FORBIDDEN
    );
}

/// `GET /nodes/{id}/edges` (S7a): the page builds every group, count and
/// notice from this one answer, so it must be read for its reader: an
/// ordinary account as itself, an admin as someone who reads every node.
/// Someone who can't view the node gets nothing, and the repo is not
/// asked.
#[tokio::test]
async fn a_nodes_links_are_read_for_their_reader() {
    let links = |claims: common::auth::AuthClaims, node: u128| async move {
        Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(
                Request::get(format!("/nodes/{}/edges", Uuid::from_u128(node)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    };
    viewers_seen();
    for node in [AZ_OWNED_NODE, AZ_EDIT_NODE, AZ_VIEW_NODE] {
        assert_eq!(
            links(fake_claims(), node).await,
            StatusCode::OK,
            "{node:#x}"
        );
    }
    assert_all_seen_as(Some("test-sub"));
    assert_eq!(links(admin_claims(), AZ_FOREIGN_NODE).await, StatusCode::OK);
    assert_all_seen_as(None);
    assert_eq!(
        links(fake_claims(), AZ_FOREIGN_NODE).await,
        StatusCode::FORBIDDEN
    );
    assert!(viewers_seen().is_empty(), "the repo was not asked");
}

/// S7b: a node's "Blocked" count (`GET /nodes/{id}`) and its chain
/// (`GET /nodes/{id}/blockers`) are read for their reader: an ordinary
/// account as itself, an admin as someone who reads every node. Someone
/// who can't view the node gets nothing, and the repo is not asked.
/// SECURITY: read as "everyone", either would count or name a
/// dependency on a node its reader can't see, with every status
/// unchanged.
#[tokio::test]
async fn a_nodes_blockers_are_read_for_their_reader() {
    let read = |claims: common::auth::AuthClaims, node: u128, path: &'static str| async move {
        let resp = Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(
                Request::get(format!("/nodes/{}{path}", Uuid::from_u128(node)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    };
    for (path, call) in [("", "blocked_by_for_nodes"), ("/blockers", "blockers")] {
        viewers_seen();
        for node in [AZ_OWNED_NODE, AZ_EDIT_NODE, AZ_VIEW_NODE] {
            let (status, body) = read(fake_claims(), node, path).await;
            assert_eq!(status, StatusCode::OK, "{path} {node:#x}: {body}");
        }
        // Every call the three reads made, and nothing else. The node's
        // own read also counts its links not shown, for the two nodes
        // the caller may edit and not for the one they only view (#349).
        let seen = viewers_seen();
        let mut names: Vec<&str> = seen.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        let mut expected = vec![call; 3];
        if path.is_empty() {
            expected.extend(["not_shown"; 2]);
            // And its link count, for each reader (#507).
            expected.extend(["link_count"; 3]);
        }
        expected.sort_unstable();
        assert_eq!(names, expected, "{path}");
        for (name, viewer) in &seen {
            assert_eq!(viewer.as_deref(), Some("test-sub"), "{path} {name}");
        }
        let (status, _) = read(admin_claims(), AZ_FOREIGN_NODE, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_all_seen_as(None);
        // A node the caller can't view, and one that doesn't exist: the
        // same refusal, before anything is read.
        for node in [AZ_FOREIGN_NODE, AZ_MISSING] {
            let (status, _) = read(fake_claims(), node, path).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path} {node:#x}");
        }
        assert!(viewers_seen().is_empty(), "{path}: the repo was not asked");
    }
    // The chain's answer is the repo's, whole.
    let (_, body) = read(fake_claims(), AZ_OWNED_NODE, "/blockers").await;
    let chain: common::blockers::NodeBlockers = serde_json::from_str(&body).expect("the chain");
    assert!(chain.truncated, "{body}");
    assert_eq!(chain.also.len(), 1, "{body}");
    assert_eq!(chain.also[0].title, "further on");
    assert_eq!(chain.also[0].via_title, "the way");
    assert_eq!(chain.also[0].depth, 2);
    // The node's own answer carries the count beside the node's fields.
    let (_, body) = read(fake_claims(), AZ_OWNED_NODE, "").await;
    let node: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(node["blocked_by"], 2, "{body}");
    // And its link count, which read 0 here whatever the node had (#507).
    assert_eq!(node["edge_count"], 3, "{body}");
    assert_eq!(
        node["id"],
        serde_json::json!(Uuid::from_u128(AZ_OWNED_NODE))
    );
    // An older client reads it as a plain node.
    let plain: Node = serde_json::from_str(&body).expect("still a node");
    assert_eq!(plain.id.0, Uuid::from_u128(AZ_OWNED_NODE));
}

/// Hidden links (#349, §14): how many of a node's links are not shown is
/// told only to someone who may edit it, and only they may clear them;
/// both are read as the caller. SECURITY: a viewer told the count, or a
/// count made as "everyone", would say more than the rule allows with
/// every status unchanged, so the stub records each call.
#[tokio::test]
async fn links_not_shown_are_told_to_and_cleared_by_an_editor_alone() {
    let call = |claims: common::auth::AuthClaims,
                method: &'static str,
                node: u128,
                path: &'static str| async move {
        let resp = Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("/nodes/{}{path}", Uuid::from_u128(node)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default(),
        )
    };
    let asked = |seen: &[(&'static str, Option<String>)], name: &str| -> Vec<Option<String>> {
        seen.iter()
            .filter(|(call, _)| *call == name)
            .map(|(_, viewer)| viewer.clone())
            .collect()
    };
    let me = || Some("test-sub".to_string());

    // The node's own answer: the count for an owner and an editor ...
    for node in [AZ_OWNED_NODE, AZ_EDIT_NODE] {
        viewers_seen();
        let (status, body) = call(fake_claims(), "GET", node, "").await;
        assert_eq!(status, StatusCode::OK, "{node:#x}");
        assert_eq!(body["links_not_shown"], 2, "{node:#x}: {body}");
        assert_eq!(body["may_edit"], true, "{node:#x}: {body}");
        assert_eq!(asked(&viewers_seen(), "not_shown"), vec![me()], "{node:#x}");
    }
    // ... and nothing for a viewer: 0, and the repo is not asked.
    viewers_seen();
    let (status, body) = call(fake_claims(), "GET", AZ_VIEW_NODE, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["links_not_shown"], 0, "{body}");
    assert!(asked(&viewers_seen(), "not_shown").is_empty());
    // A viewer may not write on it, so no control to (an add-note box).
    assert_eq!(body["may_edit"], false, "{body}");
    // An admin reads every node: asked as nobody in particular (the real
    // repo then finds nothing hidden).
    let (status, body) = call(admin_claims(), "GET", AZ_FOREIGN_NODE, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(asked(&viewers_seen(), "not_shown"), vec![None]);
    assert_eq!(body["may_edit"], true, "an admin may write on every node");

    // The remove: an editor's, as themself, and the fresh count after it.
    for node in [AZ_OWNED_NODE, AZ_EDIT_NODE] {
        viewers_seen();
        let (status, body) = call(fake_claims(), "DELETE", node, "/edges/not-shown").await;
        assert_eq!(status, StatusCode::OK, "{node:#x}: {body}");
        assert_eq!(
            body,
            serde_json::json!({ "removed": 5, "links_not_shown": 2 }),
            "{node:#x}"
        );
        let seen = viewers_seen();
        let order: Vec<&str> = seen.iter().map(|(name, _)| *name).collect();
        assert_eq!(order, ["remove_not_shown", "not_shown"], "{node:#x}");
        assert!(seen.iter().all(|(_, v)| *v == me()), "{seen:?}");
    }
    // A viewer, a stranger, and a node that doesn't exist: refused, and
    // the two the caller can't see answer alike, before anything is read
    // or removed.
    let mut refusals = Vec::new();
    for node in [AZ_VIEW_NODE, AZ_FOREIGN_NODE, AZ_MISSING] {
        viewers_seen();
        let (status, body) = call(fake_claims(), "DELETE", node, "/edges/not-shown").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{node:#x}");
        assert!(
            viewers_seen().is_empty(),
            "{node:#x}: the repo was not asked"
        );
        refusals.push(body);
    }
    assert_eq!(refusals[1], refusals[2], "foreign and missing read alike");
    // An admin's remove is made as someone who is shown every link.
    viewers_seen();
    let (status, _) = call(
        admin_claims(),
        "DELETE",
        AZ_FOREIGN_NODE,
        "/edges/not-shown",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(viewers_seen().iter().all(|(_, v)| v.is_none()));
}

/// S7b: a card's "Blocked" chip and its count of blocked tasks, on the
/// dashboard and in Focus, are counted for the caller. A Focus card may
/// be someone else's Project.
#[tokio::test]
async fn the_cards_blocked_counts_are_read_for_the_caller() {
    async fn dashboard(claims: common::auth::AuthClaims) -> serde_json::Value {
        let resp = Router::new()
            .nest("/dashboard", crate::routes::tasks::dashboard_router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(Request::get("/dashboard").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        serde_json::from_slice(
            &axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap()
    }
    let counts = |seen: &[(&'static str, Option<String>)]| -> Vec<(&'static str, Option<String>)> {
        seen.iter()
            .filter(|(call, _)| call.starts_with("blocked_"))
            .cloned()
            .collect()
    };
    let both = |viewer: Option<&str>| {
        vec![
            ("blocked_by_for_nodes", viewer.map(str::to_string)),
            ("blocked_tasks_for_nodes", viewer.map(str::to_string)),
        ]
    };
    viewers_seen();
    let cards = dashboard(fake_claims()).await;
    assert_eq!(cards[0]["blocked_by"], 2, "{cards}");
    assert_eq!(cards[0]["blocked_tasks"], 3, "{cards}");
    let mut seen = counts(&viewers_seen());
    seen.sort();
    assert_eq!(seen, both(Some("test-sub")));

    dashboard(admin_claims()).await;
    let mut seen = counts(&viewers_seen());
    seen.sort();
    assert_eq!(seen, both(None), "an admin reads every node");

    // Focus reuses the dashboard's cards.
    let (status, body) = focus_call(fake_claims(), "GET", "", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let list: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(list[0]["project"]["blocked_by"], 2, "{body}");
    assert_eq!(list[0]["project"]["blocked_tasks"], 3, "{body}");
    let mut seen = counts(&viewers_seen());
    seen.sort();
    assert_eq!(seen, both(Some("test-sub")));
}

/// S12b: a card's next milestone, on the dashboard and in Focus, is read
/// from the day the caller called today, and not at all without one: the
/// server never puts its own day in a reader's place.
#[tokio::test]
async fn a_cards_next_milestone_is_read_from_the_readers_own_today() {
    let day = |d: u32| common::when::ymd(2026, 12, d).unwrap();
    let repo = Arc::new(StubEventRepo::default());
    let state = AppState {
        events: repo.clone(),
        ..test_state()
    };
    let seed = |title: &str, on: Date, label: Option<&str>, node: Option<u128>| {
        repo.rows.lock().unwrap().push(stored_event(
            Uuid::new_v4(),
            "test-sub",
            &common::event::EventInput {
                title: title.to_string(),
                on_day: on,
                at_time: None,
                label: label.map(str::to_string),
                body: None,
                node_id: node.map(|n| NodeId(Uuid::from_u128(n))),
            },
        ));
    };
    seed("Past", day(1), Some("milestone"), Some(AZ_MY_PROJECT));
    seed("Launch", day(20), Some("Milestone"), Some(AZ_MY_PROJECT));
    seed("Beta", day(10), Some("milestone"), Some(AZ_MY_PROJECT));
    seed("Review", day(6), None, Some(AZ_MY_PROJECT));
    // On no node, and on a node that is no card of this call.
    seed("Private", day(6), Some("milestone"), None);
    seed(
        "Elsewhere",
        day(6),
        Some("milestone"),
        Some(AZ_FOREIGN_NODE),
    );
    let call = |path: &'static str| {
        let state = state.clone();
        async move {
            let resp = Router::new()
                .nest("/dashboard", crate::routes::tasks::dashboard_router())
                .nest("/focus", crate::routes::project_focus::router())
                .layer(axum::Extension(fake_claims()))
                .with_state(state)
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default(),
            )
        }
    };
    let asked = || std::mem::take(&mut *repo.milestones_from.lock().unwrap());

    // Focus: the card of a real project of the caller's.
    // No day named (an older tab): nothing is read, nothing is guessed.
    let (status, list) = call("/focus").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        list[0]["project"]["node_id"],
        serde_json::json!(Uuid::from_u128(AZ_MY_PROJECT))
    );
    assert!(list[0]["project"]["next_milestone"].is_null(), "{list}");
    assert!(asked().is_empty(), "the repo was not asked");

    // From the reader's today: the earliest milestone on it or after.
    let (status, list) = call("/focus?today=2026-12-05").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        list[0]["project"]["next_milestone"],
        serde_json::json!({ "title": "Beta", "on_day": "2026-12-10", "at_time": null }),
        "{list}"
    );
    // Nothing of another node's, and nothing on no node.
    let said = list.to_string();
    assert!(
        !said.contains("Private") && !said.contains("Elsewhere"),
        "{said}"
    );
    let (_, list) = call("/focus?today=2026-12-10").await;
    assert_eq!(list[0]["project"]["next_milestone"]["title"], "Beta");
    let (_, list) = call("/focus?today=2026-12-11").await;
    assert_eq!(list[0]["project"]["next_milestone"]["title"], "Launch");
    let (_, list) = call("/focus?today=2026-12-21").await;
    assert!(list[0]["project"]["next_milestone"].is_null());
    assert_eq!(asked(), [day(5), day(10), day(11), day(21)]);

    // The dashboard builds its cards the same way (the stub lists a
    // project of its own making, with no events): asked only with a day,
    // and from that day.
    let (status, cards) = call("/dashboard").await;
    assert_eq!(status, StatusCode::OK);
    assert!(cards[0]["next_milestone"].is_null(), "{cards}");
    assert!(asked().is_empty(), "the repo was not asked");
    let (status, _) = call("/dashboard?today=2026-12-05").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(asked(), [day(5)]);

    // A day that is no day is refused, not read as "no day".
    let (status, _) = call("/dashboard?today=tomorrow").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// `GET /nodes/{id}/home` (#228): a home is named only to someone who can
/// see it; the child's editors learn a hidden one exists, nothing more.
#[tokio::test]
async fn a_hidden_home_is_shown_to_editors_only_and_never_named() {
    let home = |node: u128| async move {
        let resp = claims_app("/nodes", crate::routes::nodes::router())
            .oneshot(
                Request::get(format!("/nodes/{}/home", Uuid::from_u128(node)))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default(),
        )
    };
    // The caller edits their Project: the hidden home exists, unnamed.
    let (status, body) = home(AZ_MY_PROJECT).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({ "home": {
            "edge_id": Uuid::from_u128(AZ_HIDDEN_HOME_EDGE), "node": null } })
    );
    // A viewer of the child isn't told.
    assert_eq!(
        home(AZ_VIEW_NODE).await.1,
        serde_json::json!({ "home": null })
    );
    // A home they can see is named.
    let (_, body) = home(AZ_EDIT_NODE).await;
    assert_eq!(
        body["home"]["node"]["id"],
        serde_json::json!(Uuid::from_u128(AZ_OWNED_NODE))
    );
    // A stranger gets nothing at all.
    assert_eq!(home(AZ_FOREIGN_NODE).await.0, StatusCode::FORBIDDEN);
}

/// `PUT /nodes/{id}/home` (#228): edit rights on the child, and on the new
/// home, before any rule; the stub panics if a refused call gets through.
#[tokio::test]
async fn setting_a_home_needs_both_ends_and_an_allowed_pair() {
    let put = |node: u128, parent: Option<u128>| async move {
        claims_app("/nodes", crate::routes::nodes::router())
            .oneshot(
                Request::put(format!("/nodes/{}/home", Uuid::from_u128(node)))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "parent_id": parent.map(Uuid::from_u128) }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    };
    // Only viewing the child: refused before anything else.
    assert_eq!(put(AZ_VIEW_NODE, None).await, StatusCode::FORBIDDEN);
    // A home they only view can't be claimed.
    assert_eq!(
        put(AZ_MY_PROJECT, Some(AZ_VIEW_NODE)).await,
        StatusCode::FORBIDDEN
    );
    // Rules after rights: itself, and an Article as a Project's home.
    assert_eq!(
        put(AZ_MY_PROJECT, Some(AZ_MY_PROJECT)).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        put(AZ_MY_PROJECT, Some(AZ_MY_ARTICLE)).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // The child's editor frees it, even from a home they can't see (§6.1).
    assert_eq!(put(AZ_MY_PROJECT, None).await, StatusCode::OK);
}

#[tokio::test]
async fn edge_kind_rules_refuse_with_the_reason() {
    let (status, body) = post_typed_edge(AZ_EDIT_NODE, AZ_OWNED_NODE, "wiki_link").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with("wiki links come from"),
        "{body}"
    );
    let (status, body) = post_typed_edge(AZ_MY_PROJECT, AZ_MY_ARTICLE, "contains").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with("a Project can't contain an Article"),
        "{body}"
    );
    // Allowed kinds reach the repo.
    let (status, _) = post_typed_edge(AZ_MY_ARTICLE, AZ_MY_PROJECT, "references").await;
    assert_eq!(status, StatusCode::CREATED);

    // S7a (§6.5): nothing is derived from an Area.
    let (status, body) = post_typed_edge(AZ_MY_ARTICLE, AZ_MY_AREA, "derived_from").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with("nothing is derived from an Area"),
        "{body}"
    );
    // An Area may itself come from something.
    let (status, _) = post_typed_edge(AZ_MY_AREA, AZ_MY_PROJECT, "derived_from").await;
    assert_eq!(status, StatusCode::CREATED);
    // The kind is judged only after the rights: someone who may not write
    // on the source is told that, not what kind the target is.
    let (status, _) = post_typed_edge(AZ_VIEW_NODE, AZ_MY_AREA, "derived_from").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ── e2e test-identity header is inert outside e2e builds (#135) ──────────────

/// SECURITY: in a build without the `e2e-bypass` feature (every release
/// image) the `x-e2e-subject` header must not authenticate anyone: the
/// request still meets the real auth path (here: no OIDC configured → 500).
#[cfg(not(feature = "e2e-bypass"))]
#[tokio::test]
async fn e2e_subject_header_is_ignored_without_the_bypass_feature() {
    let resp = test_app()
        .oneshot(
            Request::get("/nodes")
                .header("x-e2e-subject", "other")
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // Not authenticated: the same answer as with no header at all (the
    // detail "OIDC not configured" is logged, never sent).
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(resp).await["error"], "internal error");
}

// ── Project status (#143) ─────────────────────────────────────────────────────

async fn node_put(node: u128, body: serde_json::Value) -> StatusCode {
    claims_app("/nodes", crate::routes::nodes::router())
        .oneshot(
            Request::put(format!("/nodes/{}", Uuid::from_u128(node)))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn a_viewer_cannot_set_a_project_status() {
    let status = node_put(
        AZ_VIEW_NODE,
        serde_json::json!({ "project_status": "Done" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ── Save precondition (#161) ──────────────────────────────────────────────────

fn versioned_put() -> serde_json::Value {
    serde_json::json!({ "body": "x", "expected_updated_at": "2026-10-26T12:00:00Z" })
}

#[tokio::test]
async fn a_stale_save_version_is_a_412_for_an_editor() {
    assert_eq!(
        node_put(AZ_EDIT_NODE, versioned_put()).await,
        StatusCode::PRECONDITION_FAILED
    );
}

#[tokio::test]
async fn the_version_check_never_runs_for_a_viewer_or_a_stranger() {
    // Authorization comes first: a viewer or a stranger gets the same
    // answer as without a precondition, so the version check can't be used
    // to probe a node they may not edit (the stub 412s if it is reached).
    assert_eq!(
        node_put(AZ_VIEW_NODE, versioned_put()).await,
        StatusCode::FORBIDDEN
    );
    let stranger = node_put(AZ_FOREIGN_NODE, versioned_put()).await;
    assert!(
        stranger == StatusCode::FORBIDDEN || stranger == StatusCode::NOT_FOUND,
        "{stranger}"
    );
}

#[tokio::test]
async fn an_invalid_project_status_is_rejected_before_any_write() {
    // The stub's `update` is unimplemented: reaching it would panic, so a
    // 422 proves validation runs first.
    for bad in ["x".repeat(41), "two\nlines".to_string()] {
        let status = node_put(AZ_EDIT_NODE, serde_json::json!({ "project_status": bad })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn project_status_suggestions_are_the_callers_own() {
    let resp = claims_app("/nodes", crate::routes::nodes::router())
        .oneshot(
            Request::get("/nodes/project-statuses")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    // The stub echoes the owner it was asked for: the caller.
    assert_eq!(
        body,
        serde_json::json!([{ "status": "of test-sub", "count": 1 }])
    );
}

/// The dashboard asks for Areas in the caller's scope (#228): a non-admin
/// never gets the unfiltered admin scope.
#[tokio::test]
async fn the_dashboard_asks_for_areas_the_caller_can_see() {
    async fn area_title(claims: common::auth::AuthClaims) -> serde_json::Value {
        let resp = Router::new()
            .nest("/dashboard", crate::routes::tasks::dashboard_router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(Request::get("/dashboard").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        body[0]["area_title"].clone()
    }
    assert_eq!(
        area_title(fake_claims()).await,
        serde_json::json!("area for Some(\"test-sub\")")
    );
    assert_eq!(
        area_title(admin_claims()).await,
        serde_json::json!("area for None")
    );
}

/// A node favorite needs view rights (#228): its list shows the node's
/// live title. A node the caller can't see, or that doesn't exist, is a
/// 403 before anything is stored.
#[tokio::test]
async fn a_favorite_needs_view_rights_on_its_node() {
    async fn post(node: Option<u128>) -> StatusCode {
        let body = serde_json::json!({
            "node_id": node.map(az_node),
            "url": node.is_none().then_some("https://example.com"),
            "label": "x",
        });
        claims_app("/favorites", crate::routes::favorites::router())
            .oneshot(
                Request::post("/favorites")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }
    assert_eq!(post(Some(AZ_FOREIGN_NODE)).await, StatusCode::FORBIDDEN);
    assert_eq!(post(Some(0xdead_beef)).await, StatusCode::FORBIDDEN);
    assert_eq!(post(Some(AZ_VIEW_NODE)).await, StatusCode::CREATED);
    assert_eq!(post(None).await, StatusCode::CREATED, "a URL needs no node");
}

// ── Captures (#234) ───────────────────────────────────────────────────────────

async fn capture_call(
    claims: common::auth::AuthClaims,
    req: Request<Body>,
) -> (StatusCode, serde_json::Value) {
    let resp = Router::new()
        .nest("/captures", crate::routes::captures::router())
        .nest("/inbox", crate::routes::inbox::router())
        .nest("/notes", crate::routes::notes::note_router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn json_req(method: &str, uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// Captures are owner-only with no admin bypass (owner decision): the
/// routes always ask for the caller's own, so an admin reaches only theirs
/// and gets 404 for anyone else's.
#[tokio::test]
async fn an_admin_cannot_reach_someone_elses_capture() {
    let others = Uuid::from_u128(AZ_OTHERS_CAPTURE);
    let (status, list) = capture_call(
        admin_claims(),
        Request::get("/captures").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list[0]["owner_id"], serde_json::json!(admin_claims().sub));
    for req in [
        json_req(
            "PATCH",
            &format!("/captures/{others}"),
            serde_json::json!({ "body": "x" }),
        ),
        Request::delete(format!("/captures/{others}"))
            .body(Body::empty())
            .unwrap(),
        Request::post(format!("/captures/{others}/restore"))
            .body(Body::empty())
            .unwrap(),
    ] {
        assert_eq!(
            capture_call(admin_claims(), req).await.0,
            StatusCode::NOT_FOUND
        );
    }
}

/// #426, slice 3: a capture's mentions ride on its answer, read for the
/// caller among their own People; a capture with no token is not asked.
#[tokio::test]
async fn a_captures_names_are_read_for_its_owner() {
    mention_reads();
    let ada =
        common::mention::mention_token("Ada", common::id::PersonId(Uuid::from_u128(AZ_PERSON)));
    let (status, body) = capture_call(
        fake_claims(),
        json_req(
            "POST",
            "/captures",
            serde_json::json!({ "body": format!("Call {ada}") }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["mentions"][0]["display_name"], "Ada");
    assert_eq!(mention_reads(), [("own_names", "test-sub".to_string())]);

    let (status, list) = capture_call(
        fake_claims(),
        Request::get("/captures").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(list[0].get("mentions").is_none(), "{list}");
    assert_eq!(mention_reads(), []);
}

#[tokio::test]
async fn quick_capture_lands_a_capture_for_the_caller() {
    let (status, body) = capture_call(
        fake_claims(),
        json_req(
            "POST",
            "/inbox/quick",
            serde_json::json!({ "title": "an idea", "priority": "high" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(body["id"].is_string());
    assert_eq!(body["truncated"], serde_json::json!(false));
    // Nothing to capture.
    let (status, _) = capture_call(
        fake_claims(),
        json_req("POST", "/inbox/quick", serde_json::json!({ "title": "  " })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = capture_call(
        fake_claims(),
        json_req("POST", "/captures", serde_json::json!({ "body": " \n " })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// #273: a capture takes a paper colour from the notes' palette when it is
/// made (by the wall or the quick-capture composer) and when it is edited.
/// An edit that names no colour keeps the stored one, and an unknown key
/// is refused rather than stored.
#[tokio::test]
async fn a_capture_keeps_or_changes_its_colour() {
    let mine = Uuid::new_v4();
    let call = |method: &str, uri: String, body: serde_json::Value| {
        capture_call(fake_claims(), json_req(method, &uri, body))
    };
    let (status, made) = call(
        "POST",
        "/captures".into(),
        serde_json::json!({ "body": "x", "color": "rose" }),
    )
    .await;
    assert_eq!(
        (status, &made["color"]),
        (StatusCode::CREATED, &serde_json::json!("rose"))
    );
    let (_, made) = call(
        "POST",
        "/captures".into(),
        serde_json::json!({ "body": "x" }),
    )
    .await;
    assert_eq!(made["color"], "default", "an old client gets the yellow");

    let (status, quick) = call(
        "POST",
        "/inbox/quick".into(),
        serde_json::json!({ "body": "x", "color": "sky" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(quick["id"].is_string());

    let (_, kept) = call(
        "PATCH",
        format!("/captures/{mine}"),
        serde_json::json!({ "body": "reworded" }),
    )
    .await;
    assert_eq!(
        kept["color"],
        STUB_STORED_COLOR.as_str(),
        "a reword keeps the paper"
    );
    let (_, changed) = call(
        "PATCH",
        format!("/captures/{mine}"),
        serde_json::json!({ "body": "x", "color": "violet" }),
    )
    .await;
    assert_eq!(changed["color"], "violet");

    for (method, uri) in [
        ("POST", "/captures".to_string()),
        ("PATCH", format!("/captures/{mine}")),
        ("POST", "/inbox/quick".to_string()),
    ] {
        let (status, _) = call(
            method,
            uri.clone(),
            serde_json::json!({ "body": "x", "color": "url(x)" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {uri}");
    }
}

fn convert_req(capture: Uuid, body: serde_json::Value) -> Request<Body> {
    json_req("POST", &format!("/captures/{capture}/convert"), body)
}

/// A capture becomes exactly one thing (#234, §9.1), in the caller's name.
#[tokio::test]
async fn a_capture_converts_into_a_node_a_note_or_a_task() {
    let mine = Uuid::new_v4();
    for (body, into) in [
        (
            serde_json::json!({ "into": "node", "node_type": "project", "title": " Plan " }),
            "node",
        ),
        (
            serde_json::json!({
                "into": "node", "node_type": "project", "title": "Sub",
                "home": Uuid::from_u128(AZ_MY_PROJECT),
            }),
            "node",
        ),
        (
            serde_json::json!({
                "into": "note", "node_id": Uuid::from_u128(AZ_EDIT_NODE), "body": "met Ana",
            }),
            "note",
        ),
        (
            serde_json::json!({
                "into": "task", "node_id": Uuid::from_u128(AZ_MY_PROJECT),
                "title": "call the bank", "due_date": "2026-11-07",
            }),
            "task",
        ),
    ] {
        let (status, out) = capture_call(fake_claims(), convert_req(mine, body)).await;
        assert_eq!(status, StatusCode::CREATED, "{into}: {out}");
        assert_eq!(out["into"], into);
    }
}

/// Someone else's capture is a 404, an admin's request included, even
/// with a destination the admin may write: never a hint it exists.
#[tokio::test]
async fn nobody_converts_someone_elses_capture() {
    let others = Uuid::from_u128(AZ_OTHERS_CAPTURE);
    let note = serde_json::json!({
        "into": "note", "node_id": Uuid::from_u128(AZ_OWNED_NODE), "body": "x",
    });
    for claims in [fake_claims(), admin_claims()] {
        let (status, _) = capture_call(claims, convert_req(others, note.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

/// The destination's rules come before anything is made: editor rights
/// (403), then the kinds and the text (422). The stub repo panics if a
/// refused destination reaches it.
#[tokio::test]
async fn a_conversion_is_refused_before_anything_is_made() {
    let mine = Uuid::new_v4();
    let view = Uuid::from_u128(AZ_VIEW_NODE);
    let project = Uuid::from_u128(AZ_MY_PROJECT);
    let article = Uuid::from_u128(AZ_MY_ARTICLE);
    for (body, want) in [
        (
            serde_json::json!({ "into": "note", "node_id": view, "body": "x" }),
            StatusCode::FORBIDDEN,
        ),
        (
            serde_json::json!({ "into": "task", "node_id": view, "title": "x" }),
            StatusCode::FORBIDDEN,
        ),
        (
            serde_json::json!({
                "into": "node", "node_type": "article", "title": "x", "home": view,
            }),
            StatusCode::FORBIDDEN,
        ),
        // A Task needs a Project (§9.3).
        (
            serde_json::json!({ "into": "task", "node_id": article, "title": "x" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        // A Project holds only Projects (§3.3).
        (
            serde_json::json!({
                "into": "node", "node_type": "article", "title": "x", "home": project,
            }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        // A Task's title must fit (owner decision): reworded, never cut.
        (
            serde_json::json!({
                "into": "task", "node_id": project, "title": "x".repeat(501),
            }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            serde_json::json!({ "into": "note", "node_id": project, "body": "  " }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        // A node keeps create_node's limit (500 bytes): 300 Cyrillic
        // letters fit a Task, not a node the editor could save again.
        (
            serde_json::json!({
                "into": "node", "node_type": "article", "title": "ж".repeat(300),
            }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, out) = capture_call(fake_claims(), convert_req(mine, body.clone())).await;
        assert_eq!(status, want, "{body}: {out}");
    }
}

/// Every note has a node (§9.2): the Notes page can't make one without.
#[tokio::test]
async fn a_note_needs_a_node() {
    let (status, _) = capture_call(
        fake_claims(),
        json_req("POST", "/notes", serde_json::json!({ "body": "loose" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // With a node, its editor rights come first.
    let (status, _) = capture_call(
        fake_claims(),
        json_req(
            "POST",
            "/notes",
            serde_json::json!({ "body": "on it", "node_id": Uuid::from_u128(AZ_VIEW_NODE) }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ── People (#147) ─────────────────────────────────────────────────────────────

fn people_app() -> Router {
    Router::new()
        .nest("/people", crate::routes::people::router())
        .nest(
            "/nodes/{node_id}/people",
            crate::routes::people::node_router(),
        )
        .layer(axum::Extension(fake_claims()))
        .with_state(test_state())
}

async fn people_call(
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let resp = people_app()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// One request through the people router as `claims`.
async fn people_call_as(
    claims: common::auth::AuthClaims,
    uri: &str,
) -> (StatusCode, serde_json::Value) {
    let resp = Router::new()
        .nest("/people", crate::routes::people::router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// S11b (#383; ONTOLOGY §11, §14): birthdays are read for the caller's own
/// People and nobody else's. An admin's are not widened: the repo is asked
/// with the admin's own subject, as for anyone.
#[tokio::test]
async fn birthdays_are_read_for_the_caller_alone_an_admin_included() {
    let uri = "/people/birthdays?from=2026-12-01&to=2026-12-31";
    BIRTHDAY_READS.with(|r| r.borrow_mut().clear());
    let (status, body) = people_call_as(fake_claims(), uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The day it falls on that year and the age, worked out by the rule.
    assert_eq!(
        body,
        serde_json::json!([{
            "person_id": Uuid::from_u128(AZ_PERSON),
            "display_name": "Ada",
            "on_day": "2026-12-10",
            "age": 211,
        }])
    );
    let admin = common::auth::AuthClaims {
        sub: "an-admin".to_string(),
        ..admin_claims()
    };
    let (status, _) = people_call_as(admin, uri).await;
    assert_eq!(status, StatusCode::OK);
    let day = |d| common::when::ymd(2026, 12, d).unwrap();
    BIRTHDAY_READS.with(|r| {
        assert_eq!(
            *r.borrow(),
            vec![
                (fake_claims().sub, day(1), day(31)),
                ("an-admin".to_string(), day(1), day(31)),
            ]
        );
    });
}

/// The window is bounded as the events one is, and a refused one reads
/// nothing.
#[tokio::test]
async fn a_birthday_window_out_of_order_or_too_long_reads_nothing() {
    BIRTHDAY_READS.with(|r| r.borrow_mut().clear());
    for uri in [
        "/people/birthdays?from=2026-12-31&to=2026-12-01",
        "/people/birthdays?from=2020-01-01&to=2026-12-01",
    ] {
        let (status, _) = people_call_as(fake_claims(), uri).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
    }
    // No days at all is a bad request, not a read of everything.
    let (status, _) = people_call_as(fake_claims(), "/people/birthdays").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    BIRTHDAY_READS.with(|r| assert!(r.borrow().is_empty()));
    // One day is a window.
    let (status, body) = people_call_as(
        fake_claims(),
        "/people/birthdays?from=2026-12-10&to=2026-12-10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().map(Vec::len), Some(1));
}

/// A tab opened before S11b never saw a birthday and sends none: its save
/// keeps the stored one. `null` clears it, and a value replaces it.
#[tokio::test]
async fn a_save_without_a_birthday_key_keeps_the_stored_birthday() {
    let ada = format!("/people/{}", Uuid::from_u128(AZ_PERSON));
    let stored = serde_json::json!({ "month": 12, "day": 10, "year": 1815 });
    // Neither an older body (no address list either) nor a current one
    // without the key touches it.
    for body in [
        serde_json::json!({ "display_name": "Ada" }),
        serde_json::json!({ "display_name": "Ada", "addresses": [] }),
    ] {
        let (status, saved) = people_call("PUT", &ada, body).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved["birthday"], stored);
    }
    let (status, saved) = people_call(
        "PUT",
        &ada,
        serde_json::json!({ "display_name": "Ada", "addresses": [], "birthday": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["birthday"], serde_json::Value::Null);
    let (_, saved) = people_call(
        "PUT",
        &ada,
        serde_json::json!({
            "display_name": "Ada", "addresses": [], "birthday": { "month": 2, "day": 29 },
        }),
    )
    .await;
    assert_eq!(
        saved["birthday"],
        serde_json::json!({ "month": 2, "day": 29, "year": null })
    );
    // Another account's person is a 404 whatever the body leaves out.
    let (status, _) = people_call(
        "PUT",
        &format!("/people/{}", Uuid::from_u128(0x5e_0f01)),
        serde_json::json!({ "display_name": "Ada" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A birthday that is no day is a 422 that names no value, and nothing is
/// written.
#[tokio::test]
async fn a_birthday_that_is_no_day_is_a_422_that_names_nothing() {
    for (born, said) in [
        (serde_json::json!({ "month": 2, "day": 30 }), "not a day"),
        (serde_json::json!({ "month": 13, "day": 1 }), "not a day"),
        (
            serde_json::json!({ "month": 2, "day": 29, "year": 1997 }),
            "not a day",
        ),
        (
            serde_json::json!({ "month": 1, "day": 1, "year": 1066 }),
            "year",
        ),
    ] {
        let resp = people_app()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/people")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "display_name": "Ada", "birthday": born }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY, "{born}");
        let text = String::from_utf8_lossy(&resp.into_body().collect().await.unwrap().to_bytes())
            .into_owned();
        assert!(text.contains(said), "{text}");
        assert!(!text.contains("1997") && !text.contains("1066"), "{text}");
    }
}

#[tokio::test]
async fn people_routes_registered() {
    assert_route_registered("GET", "/people").await;
    assert_route_registered("GET", "/people/roles").await;
    assert_route_registered("GET", &format!("/nodes/{}/people", Uuid::new_v4())).await;
}

#[tokio::test]
async fn someone_elses_person_is_a_404_like_a_missing_one() {
    let (status, _) = people_call(
        "GET",
        &format!("/people/{}", Uuid::new_v4()),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = people_call(
        "GET",
        &format!("/people/{}", Uuid::from_u128(AZ_PERSON)),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(
        (status, body["display_name"].as_str()),
        (StatusCode::OK, Some("Ada"))
    );
}

/// S8c (#363; ONTOLOGY §7.1): merging two people is their owner's alone.
/// Either id being another account's, or nobody's, is the same 404, for
/// the preview and for the merge, and nothing is merged.
#[tokio::test]
async fn a_merge_is_for_the_owner_of_both_people() {
    let ada = Uuid::from_u128(AZ_PERSON);
    let bea = Uuid::from_u128(AZ_SECOND_PERSON);
    // Any id the stub registry doesn't hold for this account.
    let foreign = Uuid::from_u128(0x5e_0f01);
    let missing = Uuid::new_v4();
    MERGES.with(|m| m.borrow_mut().clear());
    let words = |body: &serde_json::Value| body["error"].as_str().unwrap_or_default().to_string();
    let mut answers = Vec::new();
    for (kept, gone) in [
        (ada, foreign),
        (foreign, ada),
        (ada, missing),
        (missing, ada),
    ] {
        let preview = people_call(
            "GET",
            &format!("/people/{kept}/merge?from={gone}"),
            serde_json::json!({}),
        )
        .await;
        let merge = people_call(
            "POST",
            &format!("/people/{kept}/merge"),
            serde_json::json!({ "from": gone, "confirm": STUB_MERGE_TOKEN }),
        )
        .await;
        assert_eq!(preview.0, StatusCode::NOT_FOUND, "{kept} <- {gone}");
        assert_eq!(merge.0, StatusCode::NOT_FOUND, "{kept} <- {gone}");
        // No id in the words: what is said can't tell the cases apart.
        for said in [words(&preview.1), words(&merge.1)] {
            assert!(
                said.split(' ').all(|w| Uuid::parse_str(w).is_err()),
                "names an id: {said}"
            );
            answers.push(said);
        }
    }
    answers.dedup();
    assert_eq!(answers.len(), 1, "one answer for all of them: {answers:?}");
    assert!(MERGES.with(|m| m.borrow().is_empty()));

    // A person and themself: refused before anything is read.
    for (method, uri, body) in [
        (
            "GET",
            format!("/people/{ada}/merge?from={ada}"),
            serde_json::json!({}),
        ),
        (
            "POST",
            format!("/people/{ada}/merge"),
            serde_json::json!({ "from": ada, "confirm": STUB_MERGE_TOKEN }),
        ),
    ] {
        let (status, _) = people_call(method, &uri, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {uri}");
    }
    // A token that is not the plan's: 412, and nothing is merged. One
    // that is no token at all is not passed on.
    let (status, _) = people_call(
        "POST",
        &format!("/people/{ada}/merge"),
        serde_json::json!({ "from": bea, "confirm": "another-plan" }),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    let (status, _) = people_call(
        "POST",
        &format!("/people/{ada}/merge"),
        serde_json::json!({ "from": bea, "confirm": "x".repeat(65) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(MERGES.with(|m| m.borrow().is_empty()));

    // The owner's own two: the plan, with how many nodes mention the one
    // who goes (as their "Mentioned in" list counts them), and the merge.
    viewers_seen();
    let (status, plan) = people_call(
        "GET",
        &format!("/people/{ada}/merge?from={bea}"),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["kept_name"], "Ada");
    assert_eq!(plan["gone_name"], "Bea");
    assert_eq!(plan["token"], STUB_MERGE_TOKEN);
    assert_eq!(plan["notes_line"], "Merged in: name \u{201c}Bea\u{201d}.");
    // SECURITY: the count is the caller's own view, never everyone's.
    assert_eq!(plan["mentioned_in"], 1);
    assert_all_seen_as(Some("test-sub"));
    let (status, kept) = people_call(
        "POST",
        &format!("/people/{ada}/merge"),
        serde_json::json!({ "from": bea, "confirm": STUB_MERGE_TOKEN }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(kept["id"], ada.to_string());
    // SECURITY: asked of the repo as the caller in person.
    assert_eq!(
        MERGES.with(|m| m.borrow().clone()),
        [(
            "test-sub".to_string(),
            common::id::PersonId(ada),
            common::id::PersonId(bea)
        )]
    );
}

/// S8c: a save of a person carries the version it was based on, so a tab
/// that is out of date can't undo a merge (or any other change).
#[tokio::test]
async fn a_person_save_from_an_older_version_is_refused() {
    let ada = Uuid::from_u128(AZ_PERSON);
    let body = |version: Option<&str>| {
        let mut body = serde_json::json!({ "display_name": "Ada", "addresses": [] });
        if let Some(at) = version {
            body["expected_updated_at"] = at.into();
        }
        body
    };
    let (status, _) = people_call(
        "PUT",
        &format!("/people/{ada}"),
        body(Some("2026-11-19T10:00:00Z")),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    // At the version the person is at, and from a page that sends none.
    for version in [Some("1970-01-01T00:00:00Z"), None] {
        let (status, saved) = people_call("PUT", &format!("/people/{ada}"), body(version)).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    // Another account's person is a 404 whatever version is sent.
    let (status, _) = people_call(
        "PUT",
        &format!("/people/{}", Uuid::from_u128(0x5e_0f01)),
        body(Some("2026-11-19T10:00:00Z")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// S9 (#360; ONTOLOGY §7.3, §14): "Mentioned in" is the person's owner's
/// alone. Another account's person reads exactly like a missing one, and
/// the mention repo is not asked (its stub panics for a foreign person).
#[tokio::test]
async fn mentioned_in_is_for_the_persons_owner_only() {
    let missing = people_call(
        "GET",
        &format!("/people/{}/mentions", Uuid::new_v4()),
        serde_json::json!({}),
    )
    .await;
    let foreign = people_call(
        "GET",
        // Any id the stub registry doesn't hold for this account.
        &format!("/people/{}/mentions", Uuid::from_u128(0x5e_0f01)),
        serde_json::json!({}),
    )
    .await;
    // The same status and the same words (the message names the id that
    // was asked for, nothing of the person).
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(foreign.0, missing.0);
    let words = |body: &serde_json::Value| {
        body["error"]
            .as_str()
            .unwrap_or_default()
            .split(' ')
            .filter(|w| Uuid::parse_str(w).is_err())
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(
        words(&foreign.1),
        words(&missing.1),
        "a foreign person reads like a missing one"
    );

    viewers_seen();
    let (status, body) = people_call(
        "GET",
        &format!("/people/{}/mentions", Uuid::from_u128(AZ_PERSON)),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!([{
            "node_id": Uuid::from_u128(AZ_OWNED_NODE),
            "node_title": "A node",
            "node_type": "article",
            "in_body": true,
            "notes": 2,
            "tasks": 0,
            "in_brief": false,
        }])
    );
    // Listed among what this account can open, not among everything.
    assert_all_seen_as(Some("test-sub"));
}

/// S9: the names of the people a text mentions travel with the text, are
/// read only after the route's own access check, and are read for the
/// caller in person. What another reader gets of a person is the id, the
/// name and "mine": never a contact detail.
#[tokio::test]
async fn mention_names_come_with_the_text_and_only_to_its_reader() {
    let call = |uri: String| async move {
        let resp = Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .nest(
                "/nodes/{node_id}/notes",
                crate::routes::notes::node_note_router(),
            )
            .layer(axum::Extension(fake_claims()))
            .with_state(test_state())
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default(),
        )
    };
    mention_reads();
    // A node the caller can't view: refused, and no name was read.
    for path in ["", "/notes"] {
        let (status, _) = call(format!("/nodes/{}{path}", Uuid::from_u128(AZ_FOREIGN_NODE))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(mention_reads(), [], "names were read before the check");

    let keys = |name: &serde_json::Value| {
        let mut keys: Vec<String> = name
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    let (status, node) = call(format!("/nodes/{}", Uuid::from_u128(AZ_VIEW_NODE))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(node["mentions"][0]["display_name"], "Ada");
    assert_eq!(
        keys(&node["mentions"][0]),
        ["display_name", "mine", "person_id"]
    );
    let (status, notes) = call(format!("/nodes/{}/notes", Uuid::from_u128(AZ_VIEW_NODE))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(notes[0]["mentions"][0]["display_name"], "Ada");
    assert_eq!(
        keys(&notes[0]["mentions"][0]),
        ["display_name", "mine", "person_id"]
    );
    assert_eq!(
        mention_reads(),
        [
            ("for_node", "test-sub".to_string()),
            ("for_notes", "test-sub".to_string())
        ]
    );
}

/// S9: a note write answers with the people the note mentions **as the
/// caller may know them**, not as its author does. A note can be restored
/// by its node's owner or an admin, who is not its author: read for the
/// author, they would be told "mine" and names the author alone may know.
#[tokio::test]
async fn a_written_notes_mentions_are_named_for_the_caller() {
    mention_reads();
    let resp = Router::new()
        .nest("/notes", crate::routes::notes::note_router())
        .layer(axum::Extension(fake_claims()))
        .with_state(test_state())
        .oneshot(
            Request::post(format!("/notes/{}/restore", Uuid::from_u128(1)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let note: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    // The stub's note is someone else's; the names are the caller's view.
    assert_ne!(note["owner_id"], "test-sub");
    assert_eq!(note["mentions"][0]["display_name"], "Ada");
    assert_eq!(mention_reads(), [("for_notes", "test-sub".to_string())]);
}

#[tokio::test]
async fn an_invalid_person_is_rejected_before_any_write() {
    // The stub's `create` is unimplemented: reaching it would panic.
    for bad in [
        serde_json::json!({ "display_name": "   " }),
        serde_json::json!({ "display_name": "Ada", "emails": [{ "value": "not-an-email" }] }),
    ] {
        let (status, _) = people_call("POST", "/people", bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

/// S8a (#353; ONTOLOGY §7.1): email is identity. A save that would give a
/// second person an address is refused with the people who have it, and
/// nothing is written: the stub's write panics on such a save. It was a
/// warning with "Save anyway" (`?confirm=true`), which is ignored now.
#[tokio::test]
async fn a_save_that_would_share_an_address_is_refused_and_nothing_is_written() {
    let ada = serde_json::json!(Uuid::from_u128(AZ_PERSON));
    let taken = || {
        serde_json::json!({
            "display_name": "Ada L.",
            "emails": [{ "value": " Taken@Example.com" }],
            "addresses": [],
        })
    };
    let second = format!("/people/{}", Uuid::from_u128(AZ_SECOND_PERSON));
    for (method, uri) in [
        ("POST", "/people".to_string()),
        ("POST", "/people?confirm=true".to_string()),
        ("PUT", second.clone()),
        ("PUT", format!("{second}?confirm=true")),
    ] {
        let (status, body) = people_call(method, &uri, taken()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {uri}: {body}");
        assert_eq!(body["matches"][0]["id"], ada, "{method} {uri}");
        assert_eq!(body["matches"][0]["display_name"], "Ada", "{method} {uri}");
        assert_eq!(body["matches"].as_array().map(Vec::len), Some(1));
    }
    // The person who has the address keeps it: not a collision with
    // herself.
    let (status, body) = people_call(
        "PUT",
        &format!("/people/{}", Uuid::from_u128(AZ_PERSON)),
        taken(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // An address nobody has saves.
    let free =
        serde_json::json!({ "display_name": "Cy", "emails": [{ "value": "cy@example.com" }] });
    let (status, body) = people_call("POST", "/people", free).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

/// SECURITY: an id that is not the caller's says nothing, whatever it is
/// sent: 404, never the 409 that would mean "one of your people has this".
#[tokio::test]
async fn a_taken_address_sent_to_someone_elses_person_is_a_404() {
    let (status, body) = people_call(
        "PUT",
        &format!("/people/{}", Uuid::new_v4()),
        serde_json::json!({
            "display_name": "Ada L.",
            "emails": [{ "value": "taken@example.com" }],
            "addresses": [],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.get("matches").is_none(), "{body}");
}

/// The same address twice on one person is refused in words that name no
/// address (the message reaches a log), before anything is read.
#[tokio::test]
async fn the_same_address_twice_on_one_person_is_a_422() {
    let (status, body) = people_call(
        "POST",
        "/people",
        serde_json::json!({
            "display_name": "Ada",
            "emails": [{ "value": "twice@example.com" }, { "value": "TWICE@example.com " }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let said = body["error"].as_str().unwrap_or_default();
    assert!(said.contains("listed twice"), "{body}");
    assert!(!said.contains('@'), "{body}");
}

/// The check and the write are two steps; the database's own refusal is
/// what closes the gap between them (migration 056). A save it refuses is
/// answered like any collision, with whoever has the address now. If they
/// are gone again the answer is still a 409 with `matches`, empty: the app
/// reads every 409 on a person save as that body.
#[tokio::test]
async fn a_save_the_database_refuses_is_answered_as_a_collision() {
    for (address, named) in [(STUB_RACED, 1), (STUB_VANISHED, 0)] {
        PERSON_WRITE_REFUSED.with(|r| r.set(false));
        let (status, body) = people_call(
            "POST",
            "/people",
            serde_json::json!({ "display_name": "Bea", "emails": [{ "value": address }] }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{address}: {body}");
        assert_eq!(
            body["matches"].as_array().map(Vec::len),
            Some(named),
            "{address}: {body}"
        );
        assert!(
            PERSON_WRITE_REFUSED.with(std::cell::Cell::get),
            "the write was tried"
        );
    }
    PERSON_WRITE_REFUSED.with(|r| r.set(false));
}

#[tokio::test]
async fn a_pre_155_edit_reads_the_stored_addresses_owner_scoped() {
    // A stale tab's body has no `addresses`, so the route reads the stored
    // list first. That read is owner-scoped: another owner's person (or a
    // missing one) is a 404, before the duplicate check or any write.
    let (status, _) = people_call(
        "PUT",
        &format!("/people/{}", Uuid::new_v4()),
        serde_json::json!({ "display_name": "Ada L.", "address": "1 Main St" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_address_entry_is_validated_like_emails_and_phones() {
    let (status, _) = people_call(
        "POST",
        "/people",
        serde_json::json!({
            "display_name": "Ada",
            "addresses": [
                { "label": "home", "value": "1 Main St", "preferred": true },
                { "label": "office", "value": "2 Elm St", "preferred": true },
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_node_viewer_can_list_its_people_and_a_stranger_cannot() {
    let (status, _) = people_call(
        "GET",
        &format!("/nodes/{}/people", Uuid::from_u128(AZ_VIEW_NODE)),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = people_call(
        "GET",
        &format!("/nodes/{}/people", Uuid::from_u128(AZ_FOREIGN_NODE)),
        serde_json::json!({}),
    )
    .await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "{status}"
    );
}

#[tokio::test]
async fn only_the_nodes_owner_can_change_its_people() {
    let body = serde_json::json!({ "person_id": Uuid::from_u128(AZ_PERSON) });
    // A viewer, an editor who isn't the owner, and a stranger: all refused
    // before anything is written (the stub's add_membership would panic).
    for node in [AZ_VIEW_NODE, AZ_EDIT_NODE, AZ_FOREIGN_NODE, AZ_OWNED_NODE] {
        let (status, _) = people_call(
            "POST",
            &format!("/nodes/{}/people", Uuid::from_u128(node)),
            body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "node {node:#x}");
    }
}

#[tokio::test]
async fn a_role_and_note_on_attach_are_validated_and_still_owner_only() {
    // #162 sends Role and Note with the attach. A bad one is refused before
    // any write (the stub's add_membership would panic)...
    let person = Uuid::from_u128(AZ_PERSON);
    for bad in [
        serde_json::json!({ "person_id": person, "role": "lead\nreviewer" }),
        serde_json::json!({ "person_id": person, "role": "x".repeat(101) }),
        serde_json::json!({ "person_id": person, "note": "n".repeat(2001) }),
    ] {
        let (status, _) = people_call(
            "POST",
            &format!("/nodes/{}/people", Uuid::from_u128(AZ_OWNED_NODE)),
            bad,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    // ...and a valid one doesn't widen who may attach: a viewer, an editor
    // who isn't the canonical owner, and a stranger are all still refused.
    let body =
        serde_json::json!({ "person_id": person, "role": "Sponsor", "note": "met at kickoff" });
    for node in [AZ_VIEW_NODE, AZ_EDIT_NODE, AZ_FOREIGN_NODE, AZ_OWNED_NODE] {
        let (status, _) = people_call(
            "POST",
            &format!("/nodes/{}/people", Uuid::from_u128(node)),
            body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "node {node:#x}");
    }
}

/// Records every activity write, so a test can assert what a handler logged.
#[derive(Default)]
struct RecordingActivityRepo(std::sync::Mutex<Vec<ActivityAction>>);
#[async_trait]
impl ActivityRepo for RecordingActivityRepo {
    async fn record(
        &self,
        _: NodeId,
        _: &str,
        action: ActivityAction,
        _: serde_json::Value,
    ) -> Result<(), EmberTroveError> {
        self.0.lock().expect("lock").push(action);
        Ok(())
    }
    async fn list(
        &self,
        _: NodeId,
        _: i64,
        _: Option<common::activity::ActivityScope>,
    ) -> Result<Vec<ActivityEntry>, EmberTroveError> {
        Ok(vec![])
    }
    async fn list_recent_for_owner(
        &self,
        _: &str,
        _: Timestamp,
        _: i64,
    ) -> Result<Vec<common::activity::RecentActivityEntry>, EmberTroveError> {
        Ok(vec![])
    }
    async fn list_all(&self) -> Result<Vec<common::activity::ActivityRecord>, EmberTroveError> {
        Ok(vec![])
    }
    async fn latest_of(
        &self,
        _: NodeId,
        _: ActivityAction,
    ) -> Result<Option<ActivityEntry>, EmberTroveError> {
        Ok(None)
    }
}

#[tokio::test]
async fn deleting_a_node_writes_no_activity_entry() {
    // Regression (#208): the handler logged "deleted" after the delete, when
    // the per-node log (FK, ON DELETE CASCADE) could no longer take the row,
    // so every delete failed that write and logged an FK warning.
    let activity = Arc::new(RecordingActivityRepo::default());
    let mut state = test_state();
    state.activity = activity.clone();
    let app = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(fake_claims()))
        .with_state(state);

    let resp = app
        .oneshot(
            Request::delete(format!("/nodes/{}", Uuid::from_u128(AZ_OWNED_NODE)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert!(
        activity.0.lock().expect("lock").is_empty(),
        "no activity write after the node is gone"
    );
}

/// `GET /nodes/deletion-preview?ids=…` as `claims`: status and JSON body.
async fn deletion_preview_call(
    claims: common::auth::AuthClaims,
    ids: &str,
) -> (StatusCode, serde_json::Value) {
    let app = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(claims))
        .with_state(test_state());
    let resp = app
        .oneshot(
            Request::get(format!("/nodes/deletion-preview?ids={ids}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn the_deletion_preview_counts_only_nodes_the_caller_may_delete() {
    // #281 (owner decision): the confirmation counts what a delete
    // destroys. A node the caller edits, views, can't see, or that doesn't
    // exist is left out before the repo is asked: the stub panics if one
    // reaches it.
    let ids = [
        AZ_OWNED_NODE,
        AZ_EDIT_NODE,
        AZ_VIEW_NODE,
        AZ_FOREIGN_NODE,
        0xdead_beef,
    ]
    .map(|n| Uuid::from_u128(n).to_string())
    .join(",");
    let (status, body) = deletion_preview_call(fake_claims(), &ids).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["nodes"], 1, "only the node the caller owns");
    assert_eq!(body["tasks"], 7);
    assert_eq!(body["others_tasks"], 2);
    // S7a: the warning's count comes with it, read for the caller.
    assert_eq!(body["still_used_by"], 3);
    assert_all_seen_as(Some("test-sub"));
    // An admin reads every node, so their count is of every link.
    let (status, _) =
        deletion_preview_call(admin_claims(), &Uuid::from_u128(AZ_OWNED_NODE).to_string()).await;
    assert_eq!(status, StatusCode::OK);
    assert_all_seen_as(None);
}

#[tokio::test]
async fn a_deletion_preview_of_nothing_deletable_is_all_zeroes() {
    // Someone else's node and a missing one answer alike: nothing to probe.
    for id in [AZ_FOREIGN_NODE, AZ_VIEW_NODE, 0xdead_beef] {
        let (status, body) =
            deletion_preview_call(fake_claims(), &Uuid::from_u128(id).to_string()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            serde_json::from_value::<common::node::NodeDeletionPreview>(body).unwrap(),
            common::node::NodeDeletionPreview::default()
        );
    }
}

#[tokio::test]
async fn a_deletion_preview_refuses_bad_ids_and_too_many() {
    let (status, _) = deletion_preview_call(fake_claims(), "not-a-uuid").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let many = (0..=common::node::DELETION_PREVIEW_MAX_NODES as u128)
        .map(|n| Uuid::from_u128(0xbb00_0000 + n).to_string())
        .collect::<Vec<_>>()
        .join(",");
    let (status, _) = deletion_preview_call(fake_claims(), &many).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // A repeated id counts once, and blanks are skipped.
    let owned = Uuid::from_u128(AZ_OWNED_NODE);
    let (status, body) =
        deletion_preview_call(fake_claims(), &format!("{owned},,{owned},%20")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["nodes"], 1);
}

#[tokio::test]
async fn the_data_health_report_is_the_callers_own_even_for_an_admin() {
    // §14: an admin's report is their own data like anyone's. The route
    // must pass `claims.sub`, never the admin's "everything" scope.
    let repo = Arc::new(StubDataHealthRepo::default());
    let mut state = test_state();
    state.data_health = repo.clone();
    let app = Router::new()
        .nest("/data-health", crate::routes::data_health::router())
        .layer(axum::Extension(admin_claims()))
        .with_state(state);

    let resp = app
        .oneshot(Request::get("/data-health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert!(body["rules"].is_array());
    assert_eq!(*repo.0.lock().expect("lock"), vec![admin_claims().sub]);
}

#[tokio::test]
async fn admin_data_health_counts_are_admin_only_and_carry_no_content() {
    let app = |claims: common::auth::AuthClaims| {
        Router::new()
            .nest("/admin", crate::routes::admin::router())
            .layer(axum::Extension(claims))
            .with_state(test_state())
    };
    let denied = app(fake_claims())
        .oneshot(
            Request::get("/admin/data-health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);

    let ok = app(admin_claims())
        .oneshot(
            Request::get("/admin/data-health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    let body = body_json(ok).await;
    assert_eq!(
        body,
        serde_json::json!([{ "rule": "task_on_non_project", "count": 3 }])
    );
}

// ── §3.2 capability gates (#216) ──────────────────────────────────────────────

fn post_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn status_and_error(resp: axum::response::Response) -> (StatusCode, String) {
    let status = resp.status();
    let body = body_json(resp).await;
    (
        status,
        body["error"].as_str().unwrap_or_default().to_string(),
    )
}

async fn node_task_post(node: u128, claims: common::auth::AuthClaims) -> (StatusCode, String) {
    let app = Router::new()
        .nest(
            "/nodes/{node_id}/tasks",
            crate::routes::tasks::node_task_router(),
        )
        .layer(axum::Extension(claims))
        .with_state(test_state());
    let resp = app
        .oneshot(post_json(
            &format!("/nodes/{}/tasks", Uuid::from_u128(node)),
            serde_json::json!({ "title": "t" }),
        ))
        .await
        .unwrap();
    status_and_error(resp).await
}

#[tokio::test]
async fn a_task_can_be_added_only_to_a_project() {
    let (ok, _) = node_task_post(AZ_MY_PROJECT, fake_claims()).await;
    assert_eq!(ok, StatusCode::CREATED);
    let (refused, why) = node_task_post(AZ_MY_ARTICLE, fake_claims()).await;
    assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(why, "only Projects have tasks");
}

#[tokio::test]
async fn the_task_gate_never_tells_a_stranger_a_nodes_kind() {
    // Authorization runs first: a viewer and a stranger get 403, never 422.
    assert_eq!(
        node_task_post(AZ_VIEW_NODE, fake_claims()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        node_task_post(AZ_FOREIGN_NODE, fake_claims()).await.0,
        StatusCode::FORBIDDEN
    );
    // A missing node: 403 for anyone without a permission row, 404 for an
    // admin (who passes authorization and used to reach the FK insert).
    assert_eq!(
        node_task_post(0xdead, fake_claims()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        node_task_post(0xdead, admin_claims()).await.0,
        StatusCode::NOT_FOUND
    );
}

/// S5c (ONTOLOGY §9.3): `POST /tasks` names the task's Project in its
/// body. Without one there is no task: the loose thing is a capture.
#[tokio::test]
async fn a_task_must_name_its_project() {
    let post = |body: serde_json::Value| async move {
        let resp = claims_app("/tasks", crate::routes::tasks::task_router())
            .oneshot(post_json("/tasks", body))
            .await
            .unwrap();
        status_and_error(resp).await
    };
    let on = |node: u128| serde_json::json!({ "title": "t", "node_id": Uuid::from_u128(node) });
    // No Project, or an explicit null: refused, and the stub repo (which
    // takes a node) is never asked.
    for body in [
        serde_json::json!({ "title": "t" }),
        serde_json::json!({ "title": "t", "node_id": null }),
    ] {
        let (status, why) = post(body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(why, common::task::A_TASK_NEEDS_A_PROJECT, "{body}");
    }
    assert_eq!(post(on(AZ_MY_PROJECT)).await.0, StatusCode::CREATED);
    let (status, why) = post(on(AZ_MY_ARTICLE)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(why, "only Projects have tasks");
}

/// S5c: a task may be moved, never taken off its Project. The refusal is
/// decided from the request alone, before any task is looked up, so it is
/// the same answer for the caller's own task, one on a node they may only
/// view, someone else's on a node they can't see, and one that isn't there.
#[tokio::test]
async fn a_task_cannot_be_taken_off_its_project_and_the_refusal_names_no_task() {
    let mut answers = Vec::new();
    for task in [0xa2_0199, AZ_VIEW_TASK, AZ_FOREIGN_TASK, AZ_MISSING] {
        let resp = claims_app("/tasks", crate::routes::tasks::task_router())
            .oneshot(patch_json(
                &format!("/tasks/{}", Uuid::from_u128(task)),
                serde_json::json!({ "title": "renamed", "node_id": null }),
            ))
            .await
            .unwrap();
        answers.push(status_and_error(resp).await);
    }
    let (status, why) = &answers[0];
    assert_eq!(*status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(why.contains(common::task::A_TASK_NEEDS_A_PROJECT), "{why}");
    assert!(answers.iter().all(|a| a == &answers[0]), "{answers:?}");
}

// ── Task dependencies (S5d) ───────────────────────────────────────────────────

/// Prerequisites the stub answers specially: one that would close a loop,
/// one already linked, and one deleted for good between the route's read
/// and the insert. Each is the caller's own task (`authz_task`'s default).
const AZ_DEP_LOOP: u128 = 0xa2_0d01;
const AZ_DEP_REPEAT: u128 = 0xa2_0d02;
const AZ_DEP_GONE: u128 = 0xa2_0d03;
/// The caller's own tasks, for "this task" and "the other one".
const AZ_MY_TASK: u128 = 0xa2_0d10;
const AZ_MY_OTHER_TASK: u128 = 0xa2_0d11;
/// #455: Waiting tasks, the caller's own and one on a node they view.
const AZ_WAITING_TASK: u128 = 0xa2_0e10;
const AZ_WAITING_VIEW_TASK: u128 = 0xa2_0e11;
/// The caller's own person and company, for a task's "waiting on". Any
/// other id is someone else's or missing: the stub can't tell, like the
/// route.
const AZ_MY_PARTY: u128 = 0xa2_0e20;

/// Whether a task in the authorization world is one its caller may edit:
/// what `require_task_editor` must have settled before a write gets here.
fn az_task_is_editable(task: TaskId) -> bool {
    !matches!(
        task.0.as_u128(),
        AZ_FOREIGN_TASK
            | AZ_VIEW_TASK
            | AZ_REVOKED_TASK
            | AZ_DEMOTED_TASK
            | AZ_MISSING
            | AZ_WAITING_VIEW_TASK
    )
}

/// Whether the caller may see a task at all (its node is one they view).
fn az_task_is_visible(task: TaskId) -> bool {
    !matches!(
        task.0.as_u128(),
        AZ_FOREIGN_TASK | AZ_REVOKED_TASK | AZ_MISSING
    )
}

thread_local! {
    /// The reader each stub call was made for, in order: what the route
    /// passed as "whose view". Each test runs on its own thread.
    static VIEWERS: std::cell::RefCell<Vec<(&'static str, Option<String>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn saw_viewer(call: &'static str, viewer: Option<&str>) {
    VIEWERS.with(|v| v.borrow_mut().push((call, viewer.map(str::to_string))));
}

/// The readers recorded since the last look, emptied.
fn viewers_seen() -> Vec<(&'static str, Option<String>)> {
    VIEWERS.with(|v| std::mem::take(&mut *v.borrow_mut()))
}

/// Every stub call so far was made for `expected`, and there was one.
/// SECURITY: a route that passed `None` (everyone's view) for an ordinary
/// account would show and remove what that account can't see, with every
/// status code unchanged.
fn assert_all_seen_as(expected: Option<&str>) {
    let seen = viewers_seen();
    assert!(!seen.is_empty(), "no call recorded its reader");
    for (call, viewer) in &seen {
        assert_eq!(viewer.as_deref(), expected, "{call} was read as {viewer:?}");
    }
}

thread_local! {
    /// #455: each call to the waiting stub, with the reader or setter.
    static WAITING_CALLS: std::cell::RefCell<Vec<(&'static str, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Answers every Waiting task as waiting on the caller's own Ada; a write
/// the route should have refused panics.
struct StubTaskWaitingRepo;
#[async_trait]
impl crate::repo::task_waiting::TaskWaitingRepo for StubTaskWaitingRepo {
    async fn for_tasks(
        &self,
        tasks: &[TaskId],
        reader: &str,
    ) -> Result<std::collections::HashMap<TaskId, common::task_waiting::Waiting>, EmberTroveError>
    {
        WAITING_CALLS.with(|v| v.borrow_mut().push(("for_tasks", reader.to_string())));
        Ok(tasks
            .iter()
            .map(|t| {
                (
                    *t,
                    common::task_waiting::Waiting {
                        since: common::when::ymd(2026, 12, 1).unwrap(),
                        on: Some(common::task_waiting::WaitingParty::Person {
                            id: Some(common::id::PersonId(Uuid::from_u128(AZ_MY_PARTY))),
                            name: "Ada".into(),
                        }),
                    },
                )
            })
            .collect())
    }
    async fn set(
        &self,
        task: TaskId,
        on: Option<common::task_waiting::PartyRef>,
        _since: common::when::Date,
        setter: &str,
    ) -> Result<(), EmberTroveError> {
        assert!(
            az_task_is_editable(task),
            "a write the route should have refused"
        );
        assert_eq!(
            task.0.as_u128(),
            AZ_WAITING_TASK,
            "only a Waiting task is written"
        );
        WAITING_CALLS.with(|v| v.borrow_mut().push(("set", setter.to_string())));
        use crate::repo::task_waiting::{COMPANY_NOT_FOUND, PERSON_NOT_FOUND};
        use common::task_waiting::PartyRef;
        match on {
            None => Ok(()),
            Some(PartyRef::Person(p)) if p.0.as_u128() == AZ_MY_PARTY => Ok(()),
            Some(PartyRef::Company(c)) if c.0.as_u128() == AZ_MY_PARTY => Ok(()),
            Some(PartyRef::Person(_)) => Err(EmberTroveError::NotFound(PERSON_NOT_FOUND.into())),
            Some(PartyRef::Company(_)) => Err(EmberTroveError::NotFound(COMPANY_NOT_FOUND.into())),
        }
    }
}

/// Panics on any call a route should have refused, so a missing check
/// can't pass on its status code alone.
struct StubTaskDependencyRepo;
#[async_trait]
impl crate::repo::task_dependency::TaskDependencyRepo for StubTaskDependencyRepo {
    async fn list(
        &self,
        task: TaskId,
        viewer: Option<&str>,
    ) -> Result<
        (
            Vec<common::task_dependency::TaskLink>,
            Vec<common::task_dependency::TaskLink>,
        ),
        EmberTroveError,
    > {
        assert!(
            az_task_is_visible(task),
            "dependencies read for a task its caller can't see: {task}"
        );
        saw_viewer("list", viewer);
        let link = common::task_dependency::TaskLink {
            id: TaskId(Uuid::from_u128(AZ_MY_OTHER_TASK)),
            title: "the other one".to_string(),
            status: TaskStatus::Open,
            node_id: az_node(AZ_TASKS_PROJECT),
            node_title: "tasks".to_string(),
        };
        Ok((vec![link], Vec::new()))
    }
    async fn add(&self, task: TaskId, depends_on: TaskId) -> Result<(), EmberTroveError> {
        assert!(
            az_task_is_editable(task),
            "authorization bypass: a dependency was added to task {task}"
        );
        assert!(
            az_task_is_visible(depends_on),
            "a hidden or missing prerequisite reached the repo: {depends_on}"
        );
        assert_ne!(
            task, depends_on,
            "a task waiting for itself reached the repo"
        );
        match depends_on.0.as_u128() {
            AZ_DEP_LOOP => Err(EmberTroveError::Validation(
                common::task_dependency::DependencyRefusal::Loop.message(),
            )),
            AZ_DEP_REPEAT => Err(EmberTroveError::AlreadyExists(
                "this task already waits for that one".to_string(),
            )),
            AZ_DEP_GONE => Err(EmberTroveError::NotFound("task not found".to_string())),
            _ => Ok(()),
        }
    }
    async fn not_shown(&self, task: TaskId, viewer: Option<&str>) -> Result<u32, EmberTroveError> {
        // An admin (who reads as `None`) may edit every task.
        assert!(
            az_task_is_editable(task) || viewer.is_none(),
            "someone who may not edit task {task} was told what they aren't shown"
        );
        saw_viewer("not_shown", viewer);
        Ok(3)
    }
    async fn remove_not_shown(
        &self,
        task: TaskId,
        viewer: Option<&str>,
    ) -> Result<u64, EmberTroveError> {
        assert!(
            az_task_is_editable(task),
            "authorization bypass: hidden dependencies were removed from task {task}"
        );
        saw_viewer("remove_not_shown", viewer);
        Ok(3)
    }
    async fn remove(
        &self,
        task: TaskId,
        depends_on: TaskId,
        viewer: Option<&str>,
    ) -> Result<(), EmberTroveError> {
        assert!(
            az_task_is_editable(task),
            "authorization bypass: a dependency was removed from task {task}"
        );
        saw_viewer("remove", viewer);
        // As the real repo: a link to a task the caller isn't shown, and
        // no link at all, are the same "not found".
        if az_task_is_visible(depends_on) {
            Ok(())
        } else {
            Err(EmberTroveError::NotFound(format!(
                "no link from {task} to {depends_on}"
            )))
        }
    }
    async fn chain(
        &self,
        task: TaskId,
        viewer: Option<&str>,
    ) -> Result<(Vec<common::task_dependency::ChainedTask>, bool), EmberTroveError> {
        assert!(
            az_task_is_visible(task),
            "a chain walked for a task its caller can't see: {task}"
        );
        saw_viewer("chain", viewer);
        // Something in it, and "more": a route that dropped either
        // would show.
        let link = common::task_dependency::TaskLink {
            id: task,
            title: "further on".to_string(),
            status: common::task::TaskStatus::Open,
            node_id: NodeId(Uuid::from_u128(AZ_OWNED_NODE)),
            node_title: "a project".to_string(),
        };
        Ok((
            vec![common::task_dependency::ChainedTask {
                task: link,
                via: task,
                via_title: "the way".to_string(),
            }],
            true,
        ))
    }
    async fn blocked_tasks_for_nodes(
        &self,
        ids: &[NodeId],
        viewer: Option<&str>,
    ) -> Result<Vec<(NodeId, u32)>, EmberTroveError> {
        saw_viewer("blocked_tasks_for_nodes", viewer);
        Ok(ids.iter().map(|id| (*id, 3)).collect())
    }
    async fn candidates(
        &self,
        task: TaskId,
        subject: &str,
        _q: &str,
    ) -> Result<Vec<common::task_dependency::TaskLink>, EmberTroveError> {
        assert!(
            az_task_is_editable(task),
            "authorization bypass: candidates listed for task {task}"
        );
        // The person, even for an admin: the picker is never widened.
        assert_eq!(subject, "test-sub");
        Ok(Vec::new())
    }
}

fn dep_uri(task: u128) -> String {
    format!("/tasks/{}/dependencies", Uuid::from_u128(task))
}

async fn dep_request(
    claims: common::auth::AuthClaims,
    method: &str,
    uri: String,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let resp = Router::new()
        .nest("/tasks", crate::routes::tasks::task_router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn add_dep(task: u128, depends_on: u128) -> (StatusCode, String) {
    dep_request(
        fake_claims(),
        "POST",
        dep_uri(task),
        serde_json::json!({ "depends_on": Uuid::from_u128(depends_on) }),
    )
    .await
}

async fn remove_dep(task: u128, depends_on: u128) -> (StatusCode, String) {
    dep_request(
        fake_claims(),
        "DELETE",
        format!("{}/{}", dep_uri(task), Uuid::from_u128(depends_on)),
        serde_json::json!({}),
    )
    .await
}

async fn put_waiting(task: u128, body: serde_json::Value) -> (StatusCode, String) {
    dep_request(
        fake_claims(),
        "PUT",
        format!("/tasks/{}/waiting", Uuid::from_u128(task)),
        body,
    )
    .await
}

fn waiting_body(on: serde_json::Value, since: &str) -> serde_json::Value {
    serde_json::json!({ "on": on, "since": since, "today": "2026-12-09" })
}

/// #455: the order of the checks on `PUT /tasks/{id}/waiting`. The day is
/// settled from the request alone; then the task and edit rights on it;
/// then that it is Waiting; then the party, one of the caller's own. A
/// write that got past a check panics in the stub.
#[tokio::test]
async fn a_tasks_waiting_on_is_set_only_by_an_editor_to_a_party_of_their_own() {
    let mine = serde_json::json!({ "person": Uuid::from_u128(AZ_MY_PARTY) });
    let company = serde_json::json!({ "company": Uuid::from_u128(AZ_MY_PARTY) });
    let theirs = serde_json::json!({ "person": Uuid::from_u128(AZ_FOREIGN_NODE) });

    // The day, before anything is looked at: the same for any task.
    let future = put_waiting(AZ_WAITING_TASK, waiting_body(mine.clone(), "2026-12-10")).await;
    assert_eq!(future.0, StatusCode::UNPROCESSABLE_ENTITY, "{}", future.1);
    assert!(future.1.contains(common::task_waiting::SINCE_IN_THE_FUTURE));
    assert_eq!(
        put_waiting(AZ_MISSING, waiting_body(mine.clone(), "2026-12-10")).await,
        future
    );

    for on in [mine.clone(), company, serde_json::Value::Null] {
        let (status, body) = put_waiting(AZ_WAITING_TASK, waiting_body(on, "2026-12-01")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body.contains("\"Ada\""),
            "the answer is the caller's view: {body}"
        );
    }
    // Someone else's person, or none at all: one 404, naming no id.
    let (status, body) = put_waiting(AZ_WAITING_TASK, waiting_body(theirs, "2026-12-01")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(
        body.contains("person not found")
            && !body.contains(&Uuid::from_u128(AZ_FOREIGN_NODE).to_string())
    );
    WAITING_CALLS.with(|v| {
        assert!(
            v.borrow().iter().all(|(_, who)| who == "test-sub"),
            "{:?}",
            v.borrow()
        );
    });

    // A task that is not Waiting.
    let (status, body) = put_waiting(AZ_MY_TASK, waiting_body(mine.clone(), "2026-12-01")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains(common::task_waiting::NOT_WAITING));
    // A viewer is told no; a task they can't see reads as missing.
    let viewed = put_waiting(
        AZ_WAITING_VIEW_TASK,
        waiting_body(mine.clone(), "2026-12-01"),
    )
    .await;
    assert_eq!(viewed.0, StatusCode::FORBIDDEN, "{}", viewed.1);
    for task in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK, AZ_MISSING] {
        let (status, body) = put_waiting(task, waiting_body(mine.clone(), "2026-12-01")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{task:#x}: {body}");
    }
}

/// #455: a viewer is told who a task waits on (by the repo's rule), and
/// always as themself; a task they can't see is the same 404 as a
/// missing one.
#[tokio::test]
async fn a_tasks_waiting_on_is_read_by_its_viewers_as_themselves() {
    let get = |task: u128| {
        dep_request(
            fake_claims(),
            "GET",
            format!("/tasks/{}/waiting", Uuid::from_u128(task)),
            serde_json::Value::Null,
        )
    };
    let (status, body) = get(AZ_WAITING_VIEW_TASK).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("\"since\":\"2026-12-01\""), "{body}");
    // Not Waiting: null, and the repo is not asked.
    WAITING_CALLS.with(|v| v.borrow_mut().clear());
    assert_eq!(get(AZ_MY_TASK).await, (StatusCode::OK, "null".to_string()));
    WAITING_CALLS.with(|v| assert!(v.borrow().is_empty()));
    let missing = get(AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    for task in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK] {
        assert_eq!(get(task).await, missing, "{task:#x}");
    }
}

/// S5d: a task can't wait for itself. Settled from the request alone,
/// before any task is looked up, so the answer is the same for the
/// caller's own task, one they can't see and one that isn't there.
#[tokio::test]
async fn a_task_cannot_wait_for_itself_and_nothing_is_looked_up() {
    let mut answers = Vec::new();
    for task in [AZ_MY_TASK, AZ_VIEW_TASK, AZ_FOREIGN_TASK, AZ_MISSING] {
        answers.push(add_dep(task, task).await);
    }
    assert_eq!(answers[0].0, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        answers[0].1.contains("can't wait for itself"),
        "{answers:?}"
    );
    assert!(answers.iter().all(|a| a == &answers[0]), "{answers:?}");
}

/// The order of the checks on `POST /tasks/{id}/dependencies`: the task
/// and edit rights on it first, the other task only then. A write the
/// route should have refused panics in the stub.
#[tokio::test]
async fn a_dependency_is_added_only_by_an_editor_onto_a_task_they_can_see() {
    // An editor of the task, onto a task they can see: their own, and one
    // on a node they may only view (view rights are enough on that end).
    for other in [
        AZ_MY_OTHER_TASK,
        AZ_VIEW_TASK,
        AZ_DEMOTED_TASK,
        AZ_EDIT_TASK,
    ] {
        let (status, body) = add_dep(AZ_MY_TASK, other).await;
        assert_eq!(status, StatusCode::CREATED, "{other:#x}: {body}");
        let fresh: common::task_dependency::TaskDependencies =
            serde_json::from_str(&body).expect("the fresh lists");
        assert!(fresh.may_edit);
        assert_eq!(fresh.blocked_by.len(), 1);
    }
    // What came back was read as the caller, never as "everyone".
    assert_all_seen_as(Some("test-sub"));
    // Someone else's task on a node the caller edits is theirs to change.
    assert_eq!(
        add_dep(AZ_EDIT_TASK, AZ_MY_TASK).await.0,
        StatusCode::CREATED
    );

    // A viewer of the task is told no, whatever the other task is: it is
    // never looked at, so the answer can't say whether it exists.
    let mut refused = Vec::new();
    for other in [AZ_MY_TASK, AZ_FOREIGN_TASK, AZ_MISSING] {
        for task in [AZ_VIEW_TASK, AZ_DEMOTED_TASK] {
            refused.push(add_dep(task, other).await);
        }
    }
    assert_eq!(refused[0].0, StatusCode::FORBIDDEN, "{refused:?}");
    assert!(refused.iter().all(|a| a == &refused[0]), "{refused:?}");

    // A task the caller can't see reads as missing.
    for task in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK, AZ_MISSING] {
        let (status, body) = add_dep(task, AZ_MY_TASK).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{task:#x}: {body}");
    }
}

/// SECURITY: the other task is named in the body, where the shared
/// "foreign reads like missing" test can't put it. One on a node the
/// caller can't see, their own on a node they lost, and one that doesn't
/// exist answer the same 404, and none reaches the repo.
#[tokio::test]
async fn a_prerequisite_the_caller_cannot_see_reads_exactly_like_a_missing_one() {
    let missing = add_dep(AZ_MY_TASK, AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND, "{}", missing.1);
    assert!(missing.1.contains("task not found"), "{}", missing.1);
    for hidden in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK] {
        assert_eq!(add_dep(AZ_MY_TASK, hidden).await, missing, "{hidden:#x}");
    }
    // So does one deleted for good between the read and the insert.
    assert_eq!(add_dep(AZ_MY_TASK, AZ_DEP_GONE).await, missing);
}

#[tokio::test]
async fn a_loop_and_a_repeat_are_refused_with_the_reason() {
    let (status, why) = add_dep(AZ_MY_TASK, AZ_DEP_LOOP).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(why.contains("loop"), "{why}");
    let (status, why) = add_dep(AZ_MY_TASK, AZ_DEP_REPEAT).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(why.contains("already waits"), "{why}");
}

/// `DELETE /tasks/{id}/dependencies/{other}`: edit rights on the task,
/// and a link the caller isn't shown reads like no link.
#[tokio::test]
async fn a_dependency_is_removed_only_by_an_editor_and_a_hidden_one_reads_as_none() {
    let (status, body) = remove_dep(AZ_MY_TASK, AZ_MY_OTHER_TASK).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fresh: common::task_dependency::TaskDependencies =
        serde_json::from_str(&body).expect("the fresh lists");
    assert!(fresh.may_edit);
    // The delete was made for the caller: it removes only what they are
    // shown. Passed as "everyone", it would remove a hidden link.
    assert_all_seen_as(Some("test-sub"));

    for task in [AZ_VIEW_TASK, AZ_DEMOTED_TASK] {
        assert_eq!(
            remove_dep(task, AZ_MY_TASK).await.0,
            StatusCode::FORBIDDEN,
            "{task:#x}"
        );
    }
    for task in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK, AZ_MISSING] {
        assert_eq!(
            remove_dep(task, AZ_MY_TASK).await.0,
            StatusCode::NOT_FOUND,
            "{task:#x}"
        );
    }
    let none = remove_dep(AZ_MY_TASK, AZ_MISSING).await;
    assert_eq!(none.0, StatusCode::NOT_FOUND);
    assert!(none.1.contains("dependency not found"), "{}", none.1);
    for hidden in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK] {
        assert_eq!(remove_dep(AZ_MY_TASK, hidden).await, none, "{hidden:#x}");
    }
}

/// `GET /tasks/{id}/dependencies`: anyone who can view the task's node
/// reads it, and is told whether add and remove would pass for them.
#[tokio::test]
async fn dependencies_are_read_by_viewers_and_say_who_may_change_them() {
    for (task, may_edit) in [
        (AZ_MY_TASK, true),
        (AZ_EDIT_TASK, true),
        (AZ_VIEW_TASK, false),
        (AZ_DEMOTED_TASK, false),
    ] {
        let (status, body) =
            dep_request(fake_claims(), "GET", dep_uri(task), serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{task:#x}: {body}");
        let deps: common::task_dependency::TaskDependencies =
            serde_json::from_str(&body).expect("the lists");
        assert_eq!(deps.may_edit, may_edit, "{task:#x}");
        // How many prerequisites they aren't shown is for someone who may
        // edit the task, and nobody else (the stub panics if a viewer's
        // read reaches it).
        assert_eq!(deps.not_shown, if may_edit { 3 } else { 0 }, "{task:#x}");
        // The chain (S7b) reaches a viewer too, whole, with its "more".
        assert_eq!(deps.also.len(), 1, "{task:#x}");
        assert_eq!(deps.also[0].task.title, "further on", "{task:#x}");
        assert_eq!(deps.also[0].via_title, "the way", "{task:#x}");
        assert!(deps.also_truncated, "{task:#x}");
    }
    // The chain (S7b) is walked for each of them, as themself, a viewer
    // of the task included.
    let seen = viewers_seen();
    assert_eq!(
        seen.iter().filter(|(call, _)| *call == "chain").count(),
        4,
        "{seen:?}"
    );
    assert!(
        seen.iter().all(|(_, v)| v.as_deref() == Some("test-sub")),
        "{seen:?}"
    );
    // An admin reads and changes every task.
    let (status, body) = dep_request(
        admin_claims(),
        "GET",
        dep_uri(AZ_VIEW_TASK),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(r#""may_edit":true"#), "{body}");
    // An admin reads every node: `None`. Nobody else ever does.
    assert_all_seen_as(None);
}

/// `DELETE /tasks/{id}/dependencies/not-shown`: an editor of the task
/// removes the prerequisites they aren't shown, in one go, as themself.
#[tokio::test]
async fn hidden_prerequisites_are_removed_only_by_an_editor_of_the_task() {
    let clear = |task: u128| {
        dep_request(
            fake_claims(),
            "DELETE",
            format!("{}/not-shown", dep_uri(task)),
            serde_json::json!({}),
        )
    };
    let (status, body) = clear(AZ_MY_TASK).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fresh: common::task_dependency::TaskDependencies =
        serde_json::from_str(&body).expect("the fresh lists");
    assert!(fresh.may_edit);
    let seen = viewers_seen();
    assert_eq!(seen[0].0, "remove_not_shown", "{seen:?}");
    assert!(
        seen.iter().all(|(_, v)| v.as_deref() == Some("test-sub")),
        "{seen:?}"
    );

    for task in [AZ_VIEW_TASK, AZ_DEMOTED_TASK] {
        assert_eq!(clear(task).await.0, StatusCode::FORBIDDEN, "{task:#x}");
    }
    let missing = clear(AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    for task in [AZ_FOREIGN_TASK, AZ_REVOKED_TASK] {
        assert_eq!(clear(task).await, missing, "{task:#x}");
    }
}

/// `GET /nodes/{id}/tasks` counts what holds each task back for its
/// reader: an ordinary account as itself, an admin as someone who reads
/// every node.
#[tokio::test]
async fn a_nodes_task_list_is_read_for_its_reader() {
    for (claims, expected) in [(fake_claims(), Some("test-sub")), (admin_claims(), None)] {
        let resp = Router::new()
            .nest(
                "/nodes/{node_id}/tasks",
                crate::routes::tasks::node_task_router(),
            )
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(
                Request::get(format!(
                    "/nodes/{}/tasks",
                    Uuid::from_u128(AZ_TASKS_PROJECT)
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_all_seen_as(expected);
    }
}

#[tokio::test]
async fn a_task_already_on_a_non_project_stays_editable() {
    // AZ_EDIT_TASK sits on an Article: editing it isn't a move, so §3.2
    // doesn't block it (it's listed on Data health instead).
    let status = task_patch(AZ_EDIT_TASK, serde_json::json!({ "title": "renamed" })).await;
    assert_eq!(status, StatusCode::OK);
    let same_node = Uuid::from_u128(AZ_EDIT_NODE);
    let status = task_patch(AZ_EDIT_TASK, serde_json::json!({ "node_id": same_node })).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "naming its own node again isn't a move"
    );
}

async fn member_post(node: u128) -> (StatusCode, String) {
    let resp = people_app()
        .oneshot(post_json(
            &format!("/nodes/{}/people", Uuid::from_u128(node)),
            serde_json::json!({ "person_id": Uuid::from_u128(AZ_PERSON) }),
        ))
        .await
        .unwrap();
    status_and_error(resp).await
}

#[tokio::test]
async fn a_person_can_be_added_only_to_a_project() {
    let (refused, why) = member_post(AZ_MY_ARTICLE).await;
    assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(why, "only Projects have people");
    // On the Project the membership is written (the stub panics on any
    // other node) and read back.
    assert_eq!(member_post(AZ_MY_PROJECT).await.0, StatusCode::CREATED);
    // Not the node's owner: 403 before any kind check.
    assert_eq!(member_post(AZ_EDIT_NODE).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_project_status_can_be_set_only_on_a_project_but_always_cleared() {
    let stale = Timestamp::now().rfc3339();
    // A precondition makes the stub answer 412, which proves the request got
    // past the gate without needing a real update.
    let set = |node: u128, value: serde_json::Value| {
        let stale = stale.clone();
        async move {
            node_put(
                node,
                serde_json::json!({ "project_status": value, "expected_updated_at": stale }),
            )
            .await
        }
    };
    assert_eq!(
        set(AZ_MY_ARTICLE, "Active".into()).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        set(AZ_MY_PROJECT, "Active".into()).await,
        StatusCode::PRECONDITION_FAILED
    );
    assert_eq!(
        set(AZ_MY_ARTICLE, serde_json::Value::Null).await,
        StatusCode::PRECONDITION_FAILED,
        "clearing is the Data health fix: always allowed"
    );
    assert_eq!(
        set(AZ_MY_ARTICLE, "  ".into()).await,
        StatusCode::PRECONDITION_FAILED,
        "blank is a clear"
    );
    assert_eq!(
        set(AZ_VIEW_NODE, "Active".into()).await,
        StatusCode::FORBIDDEN
    );
}

// ── Project state (S6a) ──────────────────────────────────────────────────────

/// `PUT /nodes/{id}/project-state` as `claims`: status and body text.
async fn state_put(
    claims: common::auth::AuthClaims,
    node: u128,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let resp = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(json_req(
            "PUT",
            &format!("/nodes/{}/project-state", Uuid::from_u128(node)),
            body,
        ))
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn an_editor_declares_a_projects_state_and_gets_the_node_back() {
    for state in ["active", "parked", "complete", "cancelled"] {
        let (status, body) = state_put(
            fake_claims(),
            AZ_MY_PROJECT,
            serde_json::json!({ "state": state }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{state}: {body}");
        let node: Node = serde_json::from_str(&body).expect("a node");
        assert_eq!(node.project_state.map(|s| s.as_str()), Some(state));
        assert!(node.project_state_at.is_some(), "declared");
    }
}

#[tokio::test]
async fn only_a_project_has_a_state_to_declare() {
    let (status, body) = state_put(
        fake_claims(),
        AZ_MY_ARTICLE,
        serde_json::json!({ "state": "parked" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body.contains("only Projects have a project status"),
        "{body}"
    );
}

#[tokio::test]
async fn the_state_gate_never_tells_a_viewer_or_a_stranger_a_nodes_kind() {
    // Rights first. A Project and an Article the caller may only view, and
    // a node they can't see at all, answer alike: 403, never the kind's 422.
    let parked = serde_json::json!({ "state": "parked" });
    for node in [AZ_VIEW_PROJECT, AZ_VIEW_NODE, AZ_FOREIGN_NODE, AZ_MISSING] {
        let (status, _) = state_put(fake_claims(), node, parked.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{node:#x}");
    }
    // An admin passes the rights check, so a missing node is a plain 404.
    let (status, _) = state_put(admin_claims(), AZ_MISSING, parked).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_state_request_names_one_of_the_four_states() {
    // Refused while reading the body, before any node is looked at: the
    // answer is the same for the caller's own project and a stranger's.
    for body in [
        serde_json::json!({ "state": "toggle" }),
        serde_json::json!({ "state": "in_progress" }),
        serde_json::json!({ "state": null }),
        serde_json::json!({}),
    ] {
        let mine = state_put(fake_claims(), AZ_MY_PROJECT, body.clone())
            .await
            .0;
        let theirs = state_put(fake_claims(), AZ_FOREIGN_NODE, body.clone())
            .await
            .0;
        // 422 for a word that is not a state, 400 where serde calls the
        // body malformed (a null for an enum).
        assert!(
            mine == StatusCode::UNPROCESSABLE_ENTITY || mine == StatusCode::BAD_REQUEST,
            "{body}: {mine}"
        );
        assert_eq!(theirs, mine, "{body}");
    }
}

// ── The cascade (S6b) ────────────────────────────────────────────────────────

/// `GET /nodes/{id}/project-state/cascade?state=…` as `claims`.
async fn cascade_get(
    claims: common::auth::AuthClaims,
    node: u128,
    state: &str,
) -> (StatusCode, String) {
    let resp = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(
            Request::get(format!(
                "/nodes/{}/project-state/cascade?state={state}",
                Uuid::from_u128(node)
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn closing_a_project_with_something_under_it_needs_the_plans_token() {
    let complete = serde_json::json!({ "state": "complete" });
    // Nothing under it: closes as it always did, no confirmation.
    let (status, _) = state_put(fake_claims(), AZ_MY_PROJECT, complete.clone()).await;
    assert_eq!(status, StatusCode::OK);
    // Something under it: 412 without the token, or with another one.
    let (status, body) = state_put(fake_claims(), AZ_PARKED_PROJECT, complete).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{body}");
    let (status, _) = state_put(
        fake_claims(),
        AZ_PARKED_PROJECT,
        serde_json::json!({ "state": "complete", "confirm": "some-other-plan" }),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);

    // The plan the caller is shown carries the token that confirms it.
    let (status, body) = cascade_get(fake_claims(), AZ_PARKED_PROJECT, "complete").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let plan: common::cascade::CascadePlan = serde_json::from_str(&body).expect("a plan");
    assert!(plan.closes_something());
    assert_eq!(plan.task_count(), 1);
    let (status, body) = state_put(
        fake_claims(),
        AZ_PARKED_PROJECT,
        serde_json::json!({ "state": "complete", "confirm": plan.token }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A state that closes nothing needs none, whatever is under it.
    let (status, _) = state_put(
        fake_claims(),
        AZ_PARKED_PROJECT,
        serde_json::json!({ "state": "active" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn nothing_about_a_cascade_reaches_someone_who_may_not_edit_the_project() {
    // Rights first, on both routes: a viewer of a Project, a viewer of an
    // Article, a stranger and a missing id all get the same 403. Never a
    // 412 (which would say "this is a project with something under it"),
    // never the kind's 422, and never a plan.
    let confirmed = serde_json::json!({ "state": "complete", "confirm": AZ_CASCADE_TOKEN });
    for node in [AZ_VIEW_PROJECT, AZ_VIEW_NODE, AZ_FOREIGN_NODE, AZ_MISSING] {
        let (status, _) = state_put(fake_claims(), node, confirmed.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "PUT {node:#x}");
        let (status, body) = cascade_get(fake_claims(), node, "complete").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "GET {node:#x}");
        assert!(!body.contains("token"), "{body}");
    }
    // Then the kind: an Article the caller owns has no state to close.
    let (status, body) = cascade_get(fake_claims(), AZ_MY_ARTICLE, "complete").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body.contains("only Projects have a project status"),
        "{body}"
    );
    // An admin passes the rights check, so a missing node is a plain 404.
    let (status, _) = cascade_get(admin_claims(), AZ_MISSING, "complete").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Both routes that send History out show a cascade's entry as its reader
/// may see it: a sub-Project they can view by title, one they can't not
/// at all (no id, no empty list), and an entry with nothing left for
/// them not at all. An admin reads every node, so every entry.
#[tokio::test]
async fn history_routes_show_a_cascade_as_its_reader_may_see_it() {
    let get = |claims: common::auth::AuthClaims, path: String| async move {
        let resp = Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .nest(
                "/dashboard/activity",
                crate::routes::tasks::dashboard_activity_router(),
            )
            .layer(axum::Extension(claims))
            .with_state(test_state())
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        (json, text)
    };
    let viewable = az_node(AZ_VIEW_PROJECT).to_string();
    let hidden = az_node(AZ_FOREIGN_NODE).to_string();
    for path in [
        format!("/nodes/{}/activity", az_node(AZ_PARKED_PROJECT)),
        "/dashboard/activity".to_string(),
    ] {
        let (json, text) = get(fake_claims(), path.clone()).await;
        let entries = json.as_array().expect("a list");
        assert_eq!(
            entries.len(),
            1,
            "{path}: the second entry has nothing for them"
        );
        assert_eq!(
            entries[0]["metadata"]["sub_projects"],
            serde_json::json!([{ "id": viewable, "title": format!("node {viewable}") }]),
            "{path}"
        );
        assert!(!text.contains(&hidden), "{path}: {text}");

        let (json, text) = get(admin_claims(), path.clone()).await;
        assert_eq!(json.as_array().map(Vec::len), Some(2), "{path}");
        assert!(text.contains(&hidden), "{path}: an admin reads every node");
    }
    // S6d: the same holds when the page asks for the History scope, which
    // is how it reads a cascade from now on. The audit scope has none.
    let node = format!("/nodes/{}/activity", az_node(AZ_PARKED_PROJECT));
    let (json, text) = get(fake_claims(), format!("{node}?scope=history")).await;
    assert_eq!(json.as_array().map(Vec::len), Some(1));
    assert!(
        text.contains(&viewable) && !text.contains(&hidden),
        "{text}"
    );
    let (json, _) = get(fake_claims(), format!("{node}?scope=audit")).await;
    assert_eq!(json.as_array().map(Vec::len), Some(0));
}

#[tokio::test]
async fn only_a_terminal_state_has_a_cascade_to_preview() {
    for state in ["active", "parked"] {
        let (status, body) = cascade_get(fake_claims(), AZ_MY_PROJECT, state).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{state}: {body}");
    }
    // Not one of the four states, or none: refused while reading the query.
    for query in ["on_hold", ""] {
        let (status, _) = cascade_get(fake_claims(), AZ_MY_PROJECT, query).await;
        assert!(status.is_client_error(), "{query:?}: {status}");
    }
    for state in ["complete", "cancelled"] {
        let (status, body) = cascade_get(fake_claims(), AZ_MY_PROJECT, state).await;
        assert_eq!(status, StatusCode::OK, "{state}: {body}");
        let plan: common::cascade::CascadePlan = serde_json::from_str(&body).expect("a plan");
        assert!(!plan.closes_something());
        assert_eq!(plan.state.as_str(), state);
    }
}

// ── Account lifecycle (#239) ─────────────────────────────────────────────────

const ADMIN_SUB: &str = "0a0a0a0a-0000-4000-8000-00000000000a";
const U1: &str = "00000000-0000-4000-8000-000000000001";
const U2: &str = "00000000-0000-4000-8000-000000000002";

/// An admin whose `sub` is a real account id, as Cognito issues them.
fn uuid_admin() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        sub: ADMIN_SUB.to_string(),
        ..admin_claims()
    }
}

/// One log shared by the account repo and the directory fake, so a test can
/// assert the order of the steps across both.
type StepLog = Arc<std::sync::Mutex<Vec<String>>>;

fn steps(log: &StepLog) -> Vec<String> {
    log.lock().unwrap().clone()
}

struct StubObjectDeletionRepo;

#[async_trait]
impl crate::repo::object_deletion::ObjectDeletionRepo for StubObjectDeletionRepo {
    async fn enqueue(&self, _: &str) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn due(&self, _: i64) -> Result<Vec<String>, EmberTroveError> {
        Ok(vec![])
    }
    async fn done(&self, _: &str) -> Result<(), EmberTroveError> {
        Ok(())
    }
    async fn failed(&self, _: &str) -> Result<(), EmberTroveError> {
        Ok(())
    }
}

/// When the stub account repo says a demotion happened (Unix seconds).
const STUB_DEMOTED_AT: i64 = 1_800_000_000;

#[derive(Default)]
struct StubAccountRepo {
    rows: std::sync::Mutex<std::collections::HashSet<String>>,
    log: StepLog,
    /// Make `purge` fail.
    purge_fails: bool,
}

#[async_trait]
impl crate::repo::account::AccountRepo for StubAccountRepo {
    async fn suspended(&self) -> Result<std::collections::HashSet<String>, EmberTroveError> {
        Ok(self.rows.lock().unwrap().clone())
    }
    async fn suspend(&self, subject_id: &str, _by: &str) -> Result<(), EmberTroveError> {
        self.log.lock().unwrap().push(format!("row+ {subject_id}"));
        self.rows.lock().unwrap().insert(subject_id.to_string());
        Ok(())
    }
    async fn unsuspend(&self, subject_id: &str) -> Result<(), EmberTroveError> {
        self.log.lock().unwrap().push(format!("row- {subject_id}"));
        self.rows.lock().unwrap().remove(subject_id);
        Ok(())
    }
    async fn demotions(&self) -> Result<std::collections::HashMap<String, i64>, EmberTroveError> {
        Ok(std::collections::HashMap::new())
    }
    async fn record_demotion(&self, subject_id: &str) -> Result<i64, EmberTroveError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("demoted {subject_id}"));
        Ok(STUB_DEMOTED_AT)
    }
    async fn purge_demotions_before(&self, _: Timestamp) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
    async fn mark_deleted(&self, subject_id: &str, _by: &str) -> Result<(), EmberTroveError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("row deleted {subject_id}"));
        self.rows.lock().unwrap().insert(subject_id.to_string());
        Ok(())
    }
    async fn purge_deleted_before(&self, _: Timestamp) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
    async fn deleted(&self) -> Result<Vec<String>, EmberTroveError> {
        Ok(vec![])
    }
    async fn deletion_preview(
        &self,
        _: &str,
    ) -> Result<common::admin::PurgeCounts, EmberTroveError> {
        Ok(common::admin::PurgeCounts {
            nodes: 3,
            ..Default::default()
        })
    }
    async fn purge(
        &self,
        subject_id: &str,
        email: Option<&str>,
    ) -> Result<common::admin::PurgeCounts, EmberTroveError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("purge {subject_id} {}", email.unwrap_or("-")));
        if self.purge_fails {
            return Err(EmberTroveError::Internal("account purge failed".into()));
        }
        Ok(common::admin::PurgeCounts {
            nodes: 3,
            ..Default::default()
        })
    }
}

/// The id `FakeDirectory::create_user` gives the account it makes. The
/// stub permission repo accepts a grant to it and to nobody else.
const NEW_ACCOUNT: &str = "new-account";

/// A Cognito stand-in that records every call. `fail` names an operation
/// that errors; `missing` makes every per-user call answer "not found".
#[derive(Default)]
struct FakeDirectory {
    log: StepLog,
    fail: Option<&'static str>,
    missing: bool,
    /// The account id `find_user_by_email` answers with, for any email.
    by_email: Option<&'static str>,
}

impl FakeDirectory {
    fn call(&self, op: &str, user: &str) -> Result<(), crate::error::ApiError> {
        self.log.lock().unwrap().push(format!("{op} {user}"));
        if self.missing {
            return Err(crate::error::ApiError::NotFound("user not found".into()));
        }
        if self.fail == Some(op) {
            return Err(crate::error::ApiError::Internal(
                "identity provider operation failed".into(),
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl crate::admin::UserDirectory for FakeDirectory {
    async fn list_users(&self) -> Result<Vec<common::admin::AdminUser>, crate::error::ApiError> {
        Ok([ADMIN_SUB, U1, U2]
            .into_iter()
            .map(|id| common::admin::AdminUser {
                id: id.to_string(),
                username: format!("{id}@example.com"),
                email: Some(format!("{id}@example.com")),
                first_name: None,
                last_name: None,
                enabled: true,
                realm_roles: vec![],
                suspended: false,
            })
            .collect())
    }
    async fn create_user(
        &self,
        req: &common::admin::CreateAdminUserRequest,
    ) -> Result<common::admin::AdminUser, crate::error::ApiError> {
        self.call("create", &req.email)?;
        Ok(common::admin::AdminUser {
            id: NEW_ACCOUNT.to_string(),
            username: req.email.clone(),
            email: Some(req.email.clone()),
            first_name: None,
            last_name: None,
            enabled: true,
            realm_roles: vec![],
            suspended: false,
        })
    }
    async fn find_user_by_email(
        &self,
        email: &str,
    ) -> Result<Option<common::admin::AdminUser>, crate::error::ApiError> {
        Ok(self.by_email.map(|id| common::admin::AdminUser {
            id: id.to_string(),
            username: email.to_string(),
            email: Some(email.to_string()),
            first_name: None,
            last_name: None,
            enabled: true,
            realm_roles: vec![],
            suspended: false,
        }))
    }
    async fn email_of(&self, user: &str) -> Result<Option<String>, crate::error::ApiError> {
        self.log.lock().unwrap().push(format!("email {user}"));
        if self.missing {
            return Ok(None);
        }
        if self.fail == Some("email") {
            return Err(crate::error::ApiError::Internal("lookup failed".into()));
        }
        Ok(Some(format!("{user}@example.com")))
    }
    async fn delete_user(&self, user: &str) -> Result<(), crate::error::ApiError> {
        self.call("delete", user)
    }
    async fn list_groups(&self) -> Result<Vec<String>, crate::error::ApiError> {
        Ok(vec!["admin".into()])
    }
    async fn set_user_groups(
        &self,
        user: &str,
        _: &[String],
    ) -> Result<(), crate::error::ApiError> {
        self.call("groups", user)
    }
    async fn disable_user(&self, user: &str) -> Result<(), crate::error::ApiError> {
        self.call("disable", user)
    }
    async fn enable_user(&self, user: &str) -> Result<(), crate::error::ApiError> {
        self.call("enable", user)
    }
    async fn sign_out_everywhere(&self, user: &str) -> Result<(), crate::error::ApiError> {
        self.call("sign-out", user)
    }
}

/// A state whose account repo and directory share one step log.
fn lifecycle_state(mut directory: FakeDirectory) -> (AppState, StepLog) {
    let log = StepLog::default();
    directory.log = log.clone();
    let mut state = test_state();
    state.accounts = Arc::new(StubAccountRepo {
        log: log.clone(),
        ..StubAccountRepo::default()
    });
    state.cognito_admin = Some(Arc::new(directory));
    (state, log)
}

fn admin_app_with(state: AppState, claims: common::auth::AuthClaims) -> Router {
    Router::new()
        .nest("/admin", crate::routes::admin::router())
        .layer(axum::Extension(claims))
        .with_state(state)
}

async fn admin_call(app: &Router, method: &str, uri: &str, body: &str) -> (StatusCode, String) {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn account_lifecycle_routes_are_admin_only() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), fake_claims());
    for (method, uri) in [
        ("POST", format!("/admin/users/{U1}/suspend")),
        ("POST", format!("/admin/users/{U1}/reactivate")),
        ("DELETE", format!("/admin/users/{U1}")),
        ("PUT", format!("/admin/users/{U1}/roles")),
    ] {
        let (status, _) = admin_call(&app, method, &uri, r#"{"roles":[]}"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    assert!(steps(&log).is_empty(), "nothing may run for a non-admin");
    assert!(!state.suspended.contains(U1).await);
}

/// SECURITY (#239): the last admin can't remove the only way back in.
#[tokio::test]
async fn an_admin_cannot_suspend_delete_or_demote_themselves() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), uuid_admin());
    let me = ADMIN_SUB;
    for (method, uri, body) in [
        ("POST", format!("/admin/users/{me}/suspend"), "{}"),
        ("DELETE", format!("/admin/users/{me}"), "{}"),
        (
            "PUT",
            format!("/admin/users/{me}/roles"),
            r#"{"roles":["user"]}"#,
        ),
    ] {
        let (status, _) = admin_call(&app, method, &uri, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {uri}");
    }
    assert!(steps(&log).is_empty());
    assert!(!state.suspended.contains(me).await);

    // Changing your own roles while keeping admin is fine.
    let (status, _) = admin_call(
        &app,
        "PUT",
        &format!("/admin/users/{me}/roles"),
        r#"{"roles":["admin","user"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// SECURITY: a token already out lists the admin group until it expires.
/// Removing the role must take it from those tokens at once, or the demoted
/// admin keeps full rights for up to an hour, and can use them to give the
/// role back to themselves.
#[tokio::test]
async fn removing_the_admin_role_takes_effect_before_cognito_is_asked() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), uuid_admin());
    let admin = vec!["admin".to_string(), "user".to_string()];
    let before = Some(STUB_DEMOTED_AT - 60);
    assert_eq!(
        state.demoted.roles_for(U1, before, admin.clone()).await,
        admin,
        "still an admin before the change"
    );

    let (status, _) = admin_call(
        &app,
        "PUT",
        &format!("/admin/users/{U1}/roles"),
        r#"{"roles":["user"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        steps(&log),
        [format!("demoted {U1}"), format!("groups {U1}")],
        "the demotion lands before Cognito is asked"
    );
    // The token from before the change is no longer an admin's; one issued
    // afterwards is believed again (it carries the account's real groups).
    assert_eq!(
        state.demoted.roles_for(U1, before, admin.clone()).await,
        ["user"]
    );
    assert_eq!(
        state
            .demoted
            .roles_for(U1, Some(STUB_DEMOTED_AT + 1), admin.clone())
            .await,
        admin
    );
    // Nobody else is touched.
    assert_eq!(
        state.demoted.roles_for(U2, before, admin.clone()).await,
        admin
    );
}

#[tokio::test]
async fn a_demotion_stands_when_cognito_fails_and_granting_admin_records_none() {
    // Cognito fails after the demotion was recorded: the account is held
    // to its newer tokens anyway (fails closed).
    let (state, log) = lifecycle_state(FakeDirectory {
        fail: Some("groups"),
        ..FakeDirectory::default()
    });
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(
        &app,
        "PUT",
        &format!("/admin/users/{U1}/roles"),
        r#"{"roles":[]}"#,
    )
    .await;
    assert!(status.is_server_error(), "{status}");
    assert_eq!(
        steps(&log),
        [format!("demoted {U1}"), format!("groups {U1}")]
    );
    let admin = vec!["admin".to_string()];
    assert!(
        state
            .demoted
            .roles_for(U1, Some(STUB_DEMOTED_AT - 1), admin.clone())
            .await
            .is_empty()
    );

    // Giving the role records nothing.
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(
        &app,
        "PUT",
        &format!("/admin/users/{U2}/roles"),
        r#"{"roles":["admin"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(steps(&log), [format!("groups {U2}")]);
}

#[tokio::test]
async fn suspend_blocks_the_api_before_asking_cognito() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(&app, "POST", &format!("/admin/users/{U1}/suspend"), "").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        steps(&log),
        [
            format!("row+ {U1}"),
            format!("disable {U1}"),
            format!("sign-out {U1}")
        ],
        "the row lands before Cognito is asked"
    );
    assert!(state.suspended.contains(U1).await);

    let (status, body) = admin_call(&app, "GET", "/admin/users", "").await;
    assert_eq!(status, StatusCode::OK);
    let users: Vec<common::admin::AdminUser> = serde_json::from_str(&body).unwrap();
    let flags: Vec<(String, bool)> = users.into_iter().map(|u| (u.id, u.suspended)).collect();
    assert_eq!(
        flags,
        [
            (ADMIN_SUB.to_string(), false),
            (U1.to_string(), true),
            (U2.to_string(), false)
        ]
    );
}

/// Fails closed: a Cognito failure leaves the account refused by the API,
/// and the admin is told it didn't fully land.
#[tokio::test]
async fn a_cognito_failure_leaves_the_account_suspended() {
    for op in ["disable", "sign-out"] {
        let (state, _) = lifecycle_state(FakeDirectory {
            fail: Some(op),
            ..FakeDirectory::default()
        });
        let app = admin_app_with(state.clone(), uuid_admin());
        let (status, body) =
            admin_call(&app, "POST", &format!("/admin/users/{U1}/suspend"), "").await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{op}");
        assert!(body.contains("suspended in Ember Trove"), "{body}");
        assert!(state.suspended.contains(U1).await, "{op}");
    }
}

#[tokio::test]
async fn suspending_an_account_cognito_lacks_keeps_it_refused() {
    let (state, _) = lifecycle_state(FakeDirectory {
        missing: true,
        ..FakeDirectory::default()
    });
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(&app, "POST", &format!("/admin/users/{U1}/suspend"), "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(state.suspended.contains(U1).await);
}

#[tokio::test]
async fn reactivate_unblocks_only_after_cognito() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    state.accounts.suspend(U1, "admin").await.unwrap();
    state.suspended.insert(U1).await;
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(&app, "POST", &format!("/admin/users/{U1}/reactivate"), "").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        steps(&log),
        [
            format!("row+ {U1}"),
            format!("enable {U1}"),
            format!("row- {U1}")
        ]
    );
    assert!(!state.suspended.contains(U1).await);
}

#[tokio::test]
async fn a_failed_reactivation_stays_suspended() {
    for directory in [
        FakeDirectory {
            fail: Some("enable"),
            ..FakeDirectory::default()
        },
        FakeDirectory {
            missing: true,
            ..FakeDirectory::default()
        },
    ] {
        let (state, log) = lifecycle_state(directory);
        state.suspended.insert(U1).await;
        let app = admin_app_with(state.clone(), uuid_admin());
        let (status, _) =
            admin_call(&app, "POST", &format!("/admin/users/{U1}/reactivate"), "").await;
        assert!(status.is_client_error() || status.is_server_error());
        assert!(state.suspended.contains(U1).await);
        assert!(!steps(&log).iter().any(|s| s.starts_with("row-")));
    }
}

/// A router with the real `reject_suspended` layer, as `build_router`
/// stacks it inside `require_auth`, and `claims` standing in for a valid
/// token.
fn session_app(state: AppState, claims: common::auth::AuthClaims) -> Router {
    Router::new()
        .merge(crate::routes::auth::protected_router())
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::suspended::reject_suspended,
        ))
        .layer(axum::Extension(claims))
        .with_state(state)
}

/// SECURITY (#239): a token issued before the suspension stops working at
/// once, with the same answer as a bad token.
#[tokio::test]
async fn a_suspended_account_s_valid_token_gets_401() {
    let state = test_state();
    let app = session_app(state.clone(), fake_claims());
    for uri in ["/auth/me", "/nodes"] {
        let resp = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{uri} before suspension");
    }

    state.suspended.insert(&fake_claims().sub).await;
    for uri in ["/auth/me", "/nodes"] {
        let resp = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(body_json(resp).await["error"], "invalid token");
    }

    // Someone else's session is untouched.
    let other = common::auth::AuthClaims {
        sub: "someone-else".into(),
        ..fake_claims()
    };
    let resp = session_app(state, other)
        .oneshot(Request::get("/auth/me").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

/// SECURITY (#239): Cognito accepts an email alias, or the UUID in another
/// case, as a username. Such an id would miss the self-guard and the
/// suspended list, so only the canonical id is accepted.
#[tokio::test]
async fn only_the_canonical_account_id_is_accepted() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), uuid_admin());
    let upper = ADMIN_SUB.to_uppercase();
    for id in [
        upper.as_str(),
        "admin@example.com",
        "0a0a0a0a00004000800000000000000a",
        "{0a0a0a0a-0000-4000-8000-00000000000a}",
        "not-an-id",
    ] {
        for (method, uri, body) in [
            ("POST", format!("/admin/users/{id}/suspend"), ""),
            ("POST", format!("/admin/users/{id}/reactivate"), ""),
            ("DELETE", format!("/admin/users/{id}"), ""),
            ("PUT", format!("/admin/users/{id}/roles"), r#"{"roles":[]}"#),
        ] {
            let (status, _) = admin_call(&app, method, &uri, body).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {uri}");
        }
    }
    assert!(
        steps(&log).is_empty(),
        "nothing may run for a non-canonical id"
    );
}

#[tokio::test]
async fn delete_locks_the_account_out_first_and_keeps_it_refused() {
    let (state, log) = lifecycle_state(FakeDirectory::default());
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, body) = admin_call(&app, "DELETE", &format!("/admin/users/{U1}"), "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        steps(&log),
        [
            format!("row+ {U1}"),
            format!("email {U1}"),
            format!("purge {U1} {U1}@example.com"),
            format!("delete {U1}"),
            format!("row deleted {U1}")
        ],
        "suspend, then purge, and only then delete in Cognito"
    );
    let counts: common::admin::PurgeCounts = serde_json::from_str(&body).unwrap();
    assert_eq!(counts.nodes, 3);
    // An ID token issued before the deletion is still refused.
    assert!(state.suspended.contains(U1).await);
}

/// A retry after Cognito already deleted the account still finishes.
#[tokio::test]
async fn deleting_an_account_cognito_lacks_still_finishes() {
    let (state, log) = lifecycle_state(FakeDirectory {
        missing: true,
        ..FakeDirectory::default()
    });
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(&app, "DELETE", &format!("/admin/users/{U1}"), "").await;
    assert_eq!(status, StatusCode::OK);
    // No email to match invites by, but the purge still runs.
    assert!(steps(&log).contains(&format!("purge {U1} -")));
    assert!(steps(&log).contains(&format!("row deleted {U1}")));
    assert!(state.suspended.contains(U1).await);
}

#[tokio::test]
async fn a_failed_cognito_delete_leaves_the_account_suspended() {
    let (state, log) = lifecycle_state(FakeDirectory {
        fail: Some("delete"),
        ..FakeDirectory::default()
    });
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(&app, "DELETE", &format!("/admin/users/{U1}"), "").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(state.suspended.contains(U1).await);
    assert!(!steps(&log).iter().any(|s| s.starts_with("row deleted")));
}

/// Without a configured directory nothing is written: the route can't
/// finish, so it mustn't half-start.
#[tokio::test]
async fn suspend_without_a_directory_writes_nothing() {
    let state = test_state();
    let app = admin_app_with(state.clone(), uuid_admin());
    let (status, _) = admin_call(&app, "POST", &format!("/admin/users/{U1}/suspend"), "").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(state.accounts.suspended().await.unwrap().is_empty());
    assert!(!state.suspended.contains(U1).await);
}

/// The suspended check fails closed: with no claims in place (the layers
/// stacked the wrong way round) every request is refused.
#[tokio::test]
async fn reject_suspended_refuses_a_request_without_claims() {
    let state = test_state();
    let app = Router::new()
        .merge(crate::routes::auth::protected_router())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::suspended::reject_suspended,
        ))
        .with_state(state);
    let resp = app
        .oneshot(Request::get("/auth/me").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// A failed purge leaves the account in Cognito, suspended, so the admin
/// can retry; nothing after the purge runs.
#[tokio::test]
async fn a_failed_purge_keeps_the_account_to_retry() {
    for (purge_fails, fail) in [(true, None), (false, Some("email"))] {
        let log = StepLog::default();
        let mut state = test_state();
        state.accounts = Arc::new(StubAccountRepo {
            log: log.clone(),
            purge_fails,
            ..StubAccountRepo::default()
        });
        state.cognito_admin = Some(Arc::new(FakeDirectory {
            log: log.clone(),
            fail,
            ..FakeDirectory::default()
        }));
        let app = admin_app_with(state.clone(), uuid_admin());
        let (status, _) = admin_call(&app, "DELETE", &format!("/admin/users/{U1}"), "").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        let steps = steps(&log);
        if fail.is_some() {
            assert!(!steps.iter().any(|s| s.starts_with("purge")), "{steps:?}");
        }
        assert!(!steps.contains(&format!("delete {U1}")), "{steps:?}");
        assert!(
            !steps.iter().any(|s| s.starts_with("row deleted")),
            "{steps:?}"
        );
        assert!(state.suspended.contains(U1).await);
    }
}

#[tokio::test]
async fn the_deletion_preview_is_admin_only_and_counts_only() {
    let (state, _) = lifecycle_state(FakeDirectory::default());
    let uri = format!("/admin/users/{U1}/deletion-preview");
    let (status, _) = admin_call(
        &admin_app_with(state.clone(), fake_claims()),
        "GET",
        &uri,
        "",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let app = admin_app_with(state, uuid_admin());
    let (status, body) = admin_call(&app, "GET", &uri, "").await;
    assert_eq!(status, StatusCode::OK);
    let counts: common::admin::PurgeCounts = serde_json::from_str(&body).unwrap();
    assert_eq!(counts.nodes, 3);
    let (status, _) = admin_call(
        &app,
        "GET",
        "/admin/users/someone@example.com/deletion-preview",
        "",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

// ── Project Brief (#282) ──────────────────────────────────────────────────────

fn brief_app(claims: common::auth::AuthClaims) -> Router {
    Router::new()
        .nest(
            "/nodes/{node_id}/brief",
            crate::routes::briefs::node_router(),
        )
        .layer(axum::Extension(claims))
        .with_state(test_state())
}

async fn brief_call(
    claims: common::auth::AuthClaims,
    method: &str,
    node: u128,
    query: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let resp = brief_app(claims)
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/nodes/{}/brief{query}", Uuid::from_u128(node)))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn brief_routes_registered() {
    assert_route_registered("GET", &format!("/nodes/{}/brief", Uuid::new_v4())).await;
}

#[tokio::test]
async fn a_viewer_reads_a_brief_and_a_stranger_cannot() {
    let (status, body) = brief_call(
        fake_claims(),
        "GET",
        AZ_VIEW_NODE,
        "",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_null(), "no brief reads as null: {body}");
    let (status, _) = brief_call(
        fake_claims(),
        "GET",
        AZ_FOREIGN_NODE,
        "",
        serde_json::json!({}),
    )
    .await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "{status}"
    );
}

#[tokio::test]
async fn only_an_editor_saves_a_brief_and_authz_comes_before_validation() {
    // An invalid body to a node the caller can't edit is still 403/404:
    // nothing about the node or the rules leaks (the stub panics on a write).
    for node in [AZ_VIEW_NODE, AZ_FOREIGN_NODE] {
        for body in [
            serde_json::json!({ "pitch": "p" }),
            serde_json::json!({ "pitch": "" }),
        ] {
            let (status, _) = brief_call(fake_claims(), "PUT", node, "", body).await;
            assert!(
                status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
                "node {node:#x}: {status}"
            );
        }
    }
}

#[tokio::test]
async fn only_a_project_takes_a_brief() {
    let (status, body) = brief_call(
        fake_claims(),
        "PUT",
        AZ_MY_ARTICLE,
        "",
        serde_json::json!({ "pitch": "p" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body.to_string().contains("only Projects have a brief"),
        "{body}"
    );
}

#[tokio::test]
async fn a_projects_editor_saves_a_tidied_brief() {
    let (status, body) = brief_call(
        fake_claims(),
        "PUT",
        AZ_MY_PROJECT,
        "",
        serde_json::json!({ "headline": "  On track ", "pitch": "We ship.", "points": ["a", " "] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["headline"], "On track");
    assert_eq!(body["points"], serde_json::json!(["a"]));
    assert_eq!(body["author_id"], "test-sub");
}

/// #426, slice 2: a saved Brief's mentions ride on its answer, read for
/// the caller and with the ids its text holds; a Brief with no token is
/// not asked about.
#[tokio::test]
async fn a_saved_briefs_names_are_read_for_the_caller() {
    mention_reads();
    let ada =
        common::mention::mention_token("Ada", common::id::PersonId(Uuid::from_u128(AZ_PERSON)));
    let (status, body) = brief_call(
        fake_claims(),
        "PUT",
        AZ_MY_PROJECT,
        "",
        serde_json::json!({ "pitch": "We ship.", "points": [format!("Ask {ada}")] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mentions"][0]["display_name"], "Ada");
    assert_eq!(body["mentions"][0]["mine"], true);
    assert_eq!(mention_reads(), [("for_brief", "test-sub".to_string())]);

    let (status, body) = brief_call(
        fake_claims(),
        "PUT",
        AZ_MY_PROJECT,
        "",
        serde_json::json!({ "pitch": "No one." }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("mentions").is_none(), "{body}");
    assert_eq!(mention_reads(), []);
}

#[tokio::test]
async fn an_invalid_brief_is_refused_before_the_repo() {
    for bad in [
        serde_json::json!({ "pitch": "  " }),
        serde_json::json!({ "headline": "a\nb" }),
        serde_json::json!({ "pitch": "p".repeat(common::brief::MAX_PITCH + 1) }),
        serde_json::json!({ "points": vec!["x"; common::brief::MAX_POINTS + 1] }),
    ] {
        let (status, _) = brief_call(fake_claims(), "PUT", AZ_MY_PROJECT, "", bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn a_stale_brief_save_is_a_412() {
    let (status, _) = brief_call(
        fake_claims(),
        "PUT",
        AZ_MY_PROJECT,
        "",
        serde_json::json!({ "pitch": "p", "expected_updated_at": "2026-01-01T00:00:00Z" }),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
}

/// SECURITY: someone with no rights on a node gets, for every Brief route,
/// exactly what they get for a node that doesn't exist: same status, same
/// body. Otherwise the answer says whether an id is a real node.
#[tokio::test]
async fn a_stranger_cannot_tell_a_node_from_a_missing_one_through_its_brief() {
    let missing = Uuid::new_v4().as_u128();
    for (method, query, body) in [
        ("GET", "", serde_json::json!({})),
        ("PUT", "", serde_json::json!({ "pitch": "p" })),
        (
            "PUT",
            "",
            serde_json::json!({ "pitch": "p", "expected_updated_at": "2026-01-01T00:00:00Z" }),
        ),
        ("DELETE", "", serde_json::json!({})),
        (
            "DELETE",
            "?expected_updated_at=2026-01-01T00:00:00Z",
            serde_json::json!({}),
        ),
    ] {
        let foreign = brief_call(fake_claims(), method, AZ_FOREIGN_NODE, query, body.clone()).await;
        let absent = brief_call(fake_claims(), method, missing, query, body).await;
        assert_eq!(foreign, absent, "{method} {query}");
        assert_eq!(foreign.0, StatusCode::FORBIDDEN, "{method} {query}");
    }
}

#[tokio::test]
async fn only_an_editor_removes_a_brief() {
    for node in [AZ_VIEW_NODE, AZ_FOREIGN_NODE] {
        let (status, _) =
            brief_call(fake_claims(), "DELETE", node, "", serde_json::json!({})).await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
            "node {node:#x}: {status}"
        );
    }
    let (status, _) = brief_call(
        fake_claims(),
        "DELETE",
        AZ_EDIT_NODE,
        "",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = brief_call(
        fake_claims(),
        "DELETE",
        AZ_MY_PROJECT,
        "",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── Focus (#282, proposal B) ──────────────────────────────────────────────────

fn focus_admin() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        sub: AZ_FOCUS_ADMIN.to_string(),
        roles: vec!["admin".to_string()],
        ..fake_claims()
    }
}

/// One request through the Focus router as `claims`: status and body text.
async fn focus_call(
    claims: common::auth::AuthClaims,
    method: &str,
    path: &str,
    body: serde_json::Value,
) -> (StatusCode, String) {
    let resp = Router::new()
        .nest("/focus", crate::routes::project_focus::router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(json_req(method, &format!("/focus{path}"), body))
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn focus_path(node: u128) -> String {
    format!("/{}", Uuid::from_u128(node))
}

#[tokio::test]
async fn the_caller_reads_their_own_focus_with_its_card() {
    let (status, body) = focus_call(fake_claims(), "GET", "", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let list: serde_json::Value = serde_json::from_str(&body).expect("json");
    let mine = serde_json::json!(Uuid::from_u128(AZ_MY_PROJECT));
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{body}");
    assert_eq!(list[0]["focus"]["node_id"], mine);
    assert_eq!(list[0]["focus"]["why_now"], "mine");
    assert_eq!(
        list[0]["project"]["node_id"], mine,
        "the card is the project's"
    );

    let (status, body) = focus_call(
        fake_claims(),
        "GET",
        &focus_path(AZ_MY_PROJECT),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"mine\""), "{body}");
}

/// SECURITY: Focus is private with no admin bypass (owner decision). Every
/// route asks for the caller's own; the stub panics if another account's is
/// asked for, and holds `sees_all` to the admin alone. An admin with their
/// own account reads an empty Focus, never someone else's.
#[tokio::test]
async fn an_admin_reads_and_changes_only_their_own_focus() {
    let (status, body) = focus_call(focus_admin(), "GET", "", serde_json::json!({})).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "[]"));
    for node in [AZ_MY_PROJECT, AZ_FOREIGN_NODE, AZ_MISSING] {
        let (status, body) = focus_call(
            focus_admin(),
            "GET",
            &focus_path(node),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(
            (status, body.as_str()),
            (StatusCode::OK, "null"),
            "{node:#x}"
        );
        let (status, body) = focus_call(
            focus_admin(),
            "DELETE",
            &focus_path(node),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{node:#x}");
        assert!(!body.contains(AZ_OTHERS_WHY));
    }
    let (status, _) = focus_call(
        focus_admin(),
        "PUT",
        "/order",
        serde_json::json!({ "node_ids": [Uuid::from_u128(AZ_FOREIGN_NODE)] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // An admin can view any node, so theirs is refused on its kind; a node
    // that doesn't exist is the same 404 everyone gets.
    let (status, _) = focus_call(
        focus_admin(),
        "PUT",
        &focus_path(AZ_FOREIGN_NODE),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let as_admin = focus_call(
        focus_admin(),
        "PUT",
        &focus_path(AZ_MISSING),
        serde_json::json!({}),
    )
    .await;
    let as_anyone = focus_call(
        fake_claims(),
        "PUT",
        &focus_path(AZ_MISSING),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(as_admin.0, StatusCode::NOT_FOUND);
    assert_eq!(as_admin, as_anyone);
}

/// SECURITY: the rights check comes first. For a node the caller can't see,
/// no body changes the answer: not a why-line that is too long, not the
/// node being an Article. It is the 404 a missing node gets, word for word.
#[tokio::test]
async fn rights_come_before_the_kind_and_the_why_line() {
    let too_long = "x".repeat(common::project_focus::MAX_WHY_NOW + 1);
    for body in [
        serde_json::json!({}),
        serde_json::json!({ "why_now": "Decision needed Friday" }),
        serde_json::json!({ "why_now": too_long }),
        serde_json::json!({ "why_now": "two\nlines" }),
    ] {
        let foreign = focus_call(
            fake_claims(),
            "PUT",
            &focus_path(AZ_FOREIGN_NODE),
            body.clone(),
        )
        .await;
        let absent = focus_call(fake_claims(), "PUT", &focus_path(AZ_MISSING), body.clone()).await;
        assert_eq!(foreign.0, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(foreign, absent, "{body}");
    }
    // The reads and the remove never look at the node at all.
    for method in ["GET", "DELETE"] {
        let foreign = focus_call(
            fake_claims(),
            method,
            &focus_path(AZ_FOREIGN_NODE),
            serde_json::json!({}),
        )
        .await;
        let absent = focus_call(
            fake_claims(),
            method,
            &focus_path(AZ_MISSING),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(foreign, absent, "{method}");
    }
}

#[tokio::test]
async fn only_a_project_that_shows_can_be_put_in_focus() {
    // An Article the caller can see: the kind is said, after the rights.
    for node in [AZ_VIEW_NODE, AZ_MY_ARTICLE] {
        let (status, body) = focus_call(
            fake_claims(),
            "PUT",
            &focus_path(node),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{node:#x}");
        assert!(
            body.contains("only Projects have a place in Focus"),
            "{body}"
        );
    }
    // An archived Project never shows in Focus, so it can't be added.
    let (status, body) = focus_call(
        fake_claims(),
        "PUT",
        &focus_path(AZ_ARCHIVED_PROJECT),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("archived"), "{body}");
    // Nor does a parked or a closed one (S6a): each is told its reason.
    for (node, reason) in [
        (AZ_PARKED_PROJECT, "a parked project can't be in Focus"),
        (AZ_CLOSED_PROJECT, "a closed project can't be in Focus"),
    ] {
        let (status, body) = focus_call(
            fake_claims(),
            "PUT",
            &focus_path(node),
            serde_json::json!({ "why_now": "now" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{node:#x}");
        assert!(body.contains(reason), "{body}");
    }
}

#[tokio::test]
async fn an_owner_and_a_viewer_can_each_put_a_project_in_their_focus() {
    for node in [AZ_MY_PROJECT, AZ_VIEW_PROJECT] {
        let (status, body) = focus_call(
            fake_claims(),
            "PUT",
            &focus_path(node),
            serde_json::json!({ "why_now": "  Blocked on me  " }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{node:#x}: {body}");
        let item: common::project_focus::FocusItem = serde_json::from_str(&body).expect("item");
        assert_eq!(item.node_id, az_node(node));
        assert_eq!(item.why_now.as_deref(), Some("Blocked on me"), "tidied");
    }
    // A body without a why-line keeps the one there (a stale page's "add"
    // must not wipe it); null and a blank one clear it.
    for (body, kept) in [
        (serde_json::json!({}), Some("mine")),
        (serde_json::json!({ "why_now": null }), None),
        (serde_json::json!({ "why_now": "   " }), None),
    ] {
        let (status, text) = focus_call(
            fake_claims(),
            "PUT",
            &focus_path(AZ_MY_PROJECT),
            body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let item: common::project_focus::FocusItem = serde_json::from_str(&text).expect("item");
        assert_eq!(item.why_now.as_deref(), kept, "{body}");
    }
}

#[tokio::test]
async fn a_bad_why_line_is_refused_without_repeating_it() {
    let secret = "s3cret ".repeat(40);
    // A NUL used to reach the database and answer as a 500.
    for why in [secret.as_str(), "s3cret\nsecond line", "s3cret\u{0}"] {
        // On the entry, and on the why-line's own route.
        for path in [
            focus_path(AZ_MY_PROJECT),
            format!("{}/why", focus_path(AZ_MY_PROJECT)),
        ] {
            let (status, body) = focus_call(
                fake_claims(),
                "PUT",
                &path,
                serde_json::json!({ "why_now": why }),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {body}");
            assert!(body.contains("why-line"), "{body}");
            assert!(!body.contains("s3cret"), "{body}");
        }
    }
}

/// The why-line's own route changes an entry that is there and never adds
/// one: a why-line saved from a page that is out of date can't put a
/// removed project back in Focus.
#[tokio::test]
async fn a_why_line_is_changed_only_where_the_project_is_in_focus() {
    let why_path = |node: u128| format!("{}/why", focus_path(node));
    let (status, body) = focus_call(
        fake_claims(),
        "PUT",
        &why_path(AZ_MY_PROJECT),
        serde_json::json!({ "why_now": "  Decision Friday " }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let item: common::project_focus::FocusItem = serde_json::from_str(&body).unwrap();
    assert_eq!(item.why_now.as_deref(), Some("Decision Friday"), "tidied");

    // `null`, a blank and an absent field all clear it.
    for cleared in [
        serde_json::json!({ "why_now": null }),
        serde_json::json!({ "why_now": "   " }),
        serde_json::json!({}),
    ] {
        let (status, body) =
            focus_call(fake_claims(), "PUT", &why_path(AZ_MY_PROJECT), cleared).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let item: common::project_focus::FocusItem = serde_json::from_str(&body).unwrap();
        assert_eq!(item.why_now, None);
    }

    // Not in the caller's Focus: one answer, whatever the node is. A
    // project they can see but never added, someone else's node, and an
    // id that doesn't exist read exactly alike.
    let answers = [AZ_VIEW_PROJECT, AZ_FOREIGN_NODE, AZ_MISSING].map(|node| {
        focus_call(
            fake_claims(),
            "PUT",
            Box::leak(why_path(node).into_boxed_str()),
            serde_json::json!({ "why_now": "x" }),
        )
    });
    let mut seen = Vec::new();
    for answer in answers {
        let (status, body) = answer.await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        seen.push(body);
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");

    // An admin has no bypass here either: their own Focus is empty.
    let (status, _) = focus_call(
        focus_admin(),
        "PUT",
        &why_path(AZ_MY_PROJECT),
        serde_json::json!({ "why_now": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_order_is_capped_and_is_never_read_as_a_node() {
    let ids = |n: usize| -> Vec<Uuid> { (0..n).map(|_| Uuid::new_v4()).collect() };
    // 204 comes from the order route only: a put on a node answers 200.
    let (status, _) = focus_call(
        fake_claims(),
        "PUT",
        "/order",
        serde_json::json!({ "node_ids": ids(common::project_focus::MAX_ORDER) }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = focus_call(
        fake_claims(),
        "PUT",
        "/order",
        serde_json::json!({ "node_ids": ids(common::project_focus::MAX_ORDER + 1) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // Ids that are not the caller's (foreign, missing) are not an error:
    // the repo skips them, and the answer says nothing about them.
    let (status, _) = focus_call(
        fake_claims(),
        "PUT",
        "/order",
        serde_json::json!({ "node_ids": [
            Uuid::from_u128(AZ_FOREIGN_NODE), Uuid::from_u128(AZ_MISSING),
        ] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn removing_is_a_204_whether_or_not_it_was_there() {
    for node in [AZ_MY_PROJECT, AZ_VIEW_NODE, AZ_FOREIGN_NODE, AZ_MISSING] {
        let (status, body) = focus_call(
            fake_claims(),
            "DELETE",
            &focus_path(node),
            serde_json::json!({}),
        )
        .await;
        assert_eq!(
            (status, body.as_str()),
            (StatusCode::NO_CONTENT, ""),
            "{node:#x}"
        );
    }
}

// ── Companies (S10a, #368) ────────────────────────────────────────────────────

/// One company belongs to "someone-else". The stub answers as the real
/// repo's `WHERE owner_id = $caller` does: anyone but its owner gets
/// `NotFound`, in the words a missing one gets. Everything it returns says
/// which owner the route asked for, so a test sees whose registry a route
/// reached.
const AZ_OTHERS_COMPANY: u128 = 0xa2_0d01;
/// The version every stub company is at.
const STUB_COMPANY_VERSION: &str = "2026-11-28T10:00:00Z";

fn stub_company_version() -> Timestamp {
    STUB_COMPANY_VERSION.parse().expect("a date")
}

fn stub_company(id: common::id::CompanyId, owner: &str, name: &str) -> common::company::Company {
    common::company::Company {
        id,
        owner_id: owner.to_string(),
        name: name.to_string(),
        legal_name: None,
        alternate_names: vec![],
        website: Some("https://www.acme.example/about".to_string()),
        industry: None,
        description: None,
        emails: vec![],
        phones: vec![],
        addresses: vec![],
        time_zone: None,
        key_links: vec![],
        body: None,
        created_at: stub_company_version(),
        updated_at: stub_company_version(),
    }
}

fn stub_company_owned(id: common::id::CompanyId, owner: &str) -> Result<(), EmberTroveError> {
    let n = id.0.as_u128();
    if n == AZ_MISSING || (n == AZ_OTHERS_COMPANY && owner != "someone-else") {
        return Err(EmberTroveError::NotFound("company not found".to_string()));
    }
    Ok(())
}

struct StubCompanyRepo;
#[async_trait]
impl crate::repo::company::CompanyRepo for StubCompanyRepo {
    async fn list(
        &self,
        owner: &str,
    ) -> Result<Vec<common::company::CompanySummary>, EmberTroveError> {
        Ok(vec![
            stub_company(common::id::CompanyId(Uuid::from_u128(1)), owner, owner).summary(),
        ])
    }
    async fn get(
        &self,
        owner: &str,
        id: common::id::CompanyId,
    ) -> Result<common::company::Company, EmberTroveError> {
        stub_company_owned(id, owner)?;
        Ok(stub_company(id, owner, "stored"))
    }
    async fn create(
        &self,
        owner: &str,
        input: &common::company::CompanyInput,
    ) -> Result<common::company::Company, EmberTroveError> {
        Ok(common::company::Company {
            website: input.website.clone(),
            ..stub_company(common::id::CompanyId(Uuid::new_v4()), owner, &input.name)
        })
    }
    async fn update(
        &self,
        owner: &str,
        id: common::id::CompanyId,
        input: &common::company::CompanyInput,
        expected: Timestamp,
    ) -> Result<common::company::Company, EmberTroveError> {
        stub_company_owned(id, owner)?;
        if expected != stub_company_version() {
            return Err(EmberTroveError::PreconditionFailed(
                crate::repo::company::COMPANY_CHANGED.to_string(),
            ));
        }
        Ok(stub_company(id, owner, &input.name))
    }
    async fn delete(&self, owner: &str, id: common::id::CompanyId) -> Result<(), EmberTroveError> {
        stub_company_owned(id, owner)
    }
    /// One other company, named for who was asked and what for.
    async fn same_domain(
        &self,
        owner: &str,
        key: &str,
        exclude: Option<common::id::CompanyId>,
    ) -> Result<Vec<common::company::CompanyRef>, EmberTroveError> {
        let excluded = exclude.map_or_else(|| "nobody".to_string(), |id| id.0.to_string());
        Ok(vec![common::company::CompanyRef {
            id: common::id::CompanyId(Uuid::from_u128(2)),
            name: format!("{owner} at {key} without {excluded}"),
        }])
    }
    /// The backup's read. No route may reach it.
    async fn list_all(&self) -> Result<Vec<common::company::Company>, EmberTroveError> {
        unimplemented!("a route asked for every account's companies")
    }
}

/// One request through the companies router as `claims`.
async fn company_call(
    claims: common::auth::AuthClaims,
    req: Request<Body>,
) -> (StatusCode, serde_json::Value) {
    let resp = Router::new()
        .nest("/companies", crate::routes::companies::router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn company_path(id: u128) -> String {
    format!("/companies/{}", Uuid::from_u128(id))
}

fn company_update(name: &str, version: &str) -> serde_json::Value {
    serde_json::json!({ "name": name, "expected_updated_at": version })
}

#[tokio::test]
async fn company_routes_registered() {
    assert_route_registered("GET", "/companies").await;
    assert_route_registered("POST", "/companies").await;
    assert_route_registered("POST", "/companies/same-domain").await;
    let id = Uuid::new_v4();
    assert_route_registered("GET", &format!("/companies/{id}")).await;
    assert_route_registered("PUT", &format!("/companies/{id}")).await;
    assert_route_registered("DELETE", &format!("/companies/{id}")).await;
}

/// SECURITY (ONTOLOGY §14): a company is its owner's alone, and the admin
/// role is no exception. Every route asks for the caller's own registry,
/// so someone else's company answers exactly as a missing one does, to an
/// ordinary account and to an admin alike: same status, same body.
#[tokio::test]
async fn someone_elses_company_reads_exactly_like_a_missing_one_to_an_admin_too() {
    for claims in [fake_claims, admin_claims] {
        let (status, list) = company_call(
            claims(),
            Request::get("/companies").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list.as_array().map(Vec::len), Some(1));
        assert_eq!(list[0]["name"], serde_json::json!(claims().sub));

        let calls: [fn(u128) -> Request<Body>; 3] = [
            |id| Request::get(company_path(id)).body(Body::empty()).unwrap(),
            |id| {
                json_req(
                    "PUT",
                    &company_path(id),
                    company_update("renamed", STUB_COMPANY_VERSION),
                )
            },
            |id| {
                Request::delete(company_path(id))
                    .body(Body::empty())
                    .unwrap()
            },
        ];
        for call in calls {
            let foreign = company_call(claims(), call(AZ_OTHERS_COMPANY)).await;
            let missing = company_call(claims(), call(AZ_MISSING)).await;
            assert_eq!(foreign.0, StatusCode::NOT_FOUND);
            assert_eq!(foreign, missing, "a foreign company is told apart");
            assert!(
                !foreign.1.to_string().contains("a20d01"),
                "the refusal names the id: {}",
                foreign.1
            );
        }
    }
}

#[tokio::test]
async fn a_company_is_created_for_the_caller_from_tidied_fields() {
    let (status, body) = company_call(
        fake_claims(),
        json_req(
            "POST",
            "/companies",
            serde_json::json!({ "name": "  Acme  ", "website": " https://acme.example " }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["owner_id"], serde_json::json!("test-sub"));
    assert_eq!(body["name"], serde_json::json!("Acme"));
    assert_eq!(body["website"], serde_json::json!("https://acme.example"));
}

/// SECURITY: the page puts a website and a key link in an `href`, so
/// neither may be anything but a web address. And a refusal quotes no
/// value: its text reaches a log.
#[tokio::test]
async fn a_company_save_refuses_what_is_not_valid_and_quotes_none_of_it() {
    for bad in [
        serde_json::json!({ "name": "   " }),
        serde_json::json!({ "name": "Acme", "website": "javascript:alert(document.cookie)" }),
        serde_json::json!({ "name": "Acme", "website": "acme.example" }),
        serde_json::json!({
            "name": "Acme",
            "key_links": [{ "label": "Payroll", "url": "javascript:alert(document.cookie)" }],
        }),
        serde_json::json!({ "name": "Acme", "emails": [{ "value": "<help@acme.example>" }] }),
        serde_json::json!({ "name": "Acme", "time_zone": "<script>" }),
    ] {
        let (status, body) =
            company_call(fake_claims(), json_req("POST", "/companies", bad.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        let said = body.to_string();
        for typed in [
            "javascript",
            "document.cookie",
            "help@",
            "script",
            "acme.example",
        ] {
            assert!(
                !said.contains(typed),
                "the refusal quotes {typed:?}: {said}"
            );
        }
        // The same on an edit, and decided from the request alone: for
        // someone else's company it is the same 422, not a 404.
        let mut edit = bad.clone();
        edit["expected_updated_at"] = serde_json::json!(STUB_COMPANY_VERSION);
        for id in [1, AZ_OTHERS_COMPANY] {
            let (status, _) = company_call(
                fake_claims(),
                json_req("PUT", &company_path(id), edit.clone()),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad} on {id:x}");
        }
    }
}

/// A save carries the version it was made from. Without one it is not
/// read at all; from an older version it is a 412 and the stub's write is
/// never reached with it.
#[tokio::test]
async fn a_company_save_needs_the_version_it_was_made_from() {
    let (status, _) = company_call(
        fake_claims(),
        json_req(
            "PUT",
            &company_path(1),
            serde_json::json!({ "name": "Acme" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "no version");

    let (status, body) = company_call(
        fake_claims(),
        json_req(
            "PUT",
            &company_path(1),
            company_update("Acme", "2026-11-27T10:00:00Z"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{body}");

    let (status, body) = company_call(
        fake_claims(),
        json_req(
            "PUT",
            &company_path(1),
            company_update("Acme Two", STUB_COMPANY_VERSION),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["name"], serde_json::json!("Acme Two"));
    assert_eq!(body["owner_id"], serde_json::json!("test-sub"));

    // A stale version on someone else's company is still "not found":
    // the 412 is told apart from the 404 only for the owner.
    let (status, _) = company_call(
        admin_claims(),
        json_req(
            "PUT",
            &company_path(AZ_OTHERS_COMPANY),
            company_update("Acme", "2026-11-27T10:00:00Z"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The domain is a warning (ONTOLOGY §8.1): a company's answer names the
/// caller's other companies at its website's domain, asked for the caller
/// and without the company itself. No save is ever answered 409 for it.
#[tokio::test]
async fn a_company_comes_with_the_callers_others_at_its_domain() {
    let (status, body) = company_call(
        fake_claims(),
        Request::get(company_path(7)).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["company"]["owner_id"], serde_json::json!("test-sub"));
    assert_eq!(
        body["same_domain"][0]["name"],
        serde_json::json!(format!(
            "test-sub at acme.example without {}",
            Uuid::from_u128(7)
        )),
        "asked for the caller, by the website's domain, leaving itself out"
    );

    // The route never asks who is at a domain before it writes (the stub
    // would say "someone", for every domain): a create goes straight
    // through. That no real save is refused for a domain is the Postgres
    // test's to hold (`migration_059_…`: no unique rule).
    let (status, _) = company_call(
        fake_claims(),
        json_req(
            "POST",
            "/companies",
            serde_json::json!({ "name": "Acme Two", "website": "https://acme.example" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

/// The editor's check before a save: the website is in the body, the
/// answer is the caller's own companies, and an address with no domain
/// to read answers nothing rather than an error.
#[tokio::test]
async fn the_domain_check_reads_a_typed_website_from_the_body_for_the_caller() {
    for claims in [fake_claims, admin_claims] {
        let (status, body) = company_call(
            claims(),
            json_req(
                "POST",
                "/companies/same-domain",
                serde_json::json!({ "website": "WWW.Acme.Example/contact" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body[0]["name"],
            serde_json::json!(format!("{} at acme.example without nobody", claims().sub))
        );
    }
    let exclude = Uuid::from_u128(AZ_OTHERS_COMPANY);
    let (_, body) = company_call(
        fake_claims(),
        json_req(
            "POST",
            "/companies/same-domain",
            serde_json::json!({ "website": "https://acme.example", "exclude": exclude }),
        ),
    )
    .await;
    assert_eq!(
        body[0]["name"],
        serde_json::json!(format!("test-sub at acme.example without {exclude}")),
        "still the caller's registry, whatever id is left out"
    );
    for none in ["", "   ", "https://", &"a".repeat(3000)] {
        let (status, body) = company_call(
            fake_claims(),
            json_req(
                "POST",
                "/companies/same-domain",
                serde_json::json!({ "website": none }),
            ),
        )
        .await;
        assert_eq!((status, body), (StatusCode::OK, serde_json::json!([])));
    }
}

// ── People's links to companies (S10b, #373) ─────────────────────────────────

/// As the real repo's `owner_id = $caller`: a person is the caller's only
/// if the stub people say so, and a company by the companies' own rule.
/// Everything it answers says which owner the route asked for.
struct StubCompanyLinkRepo;

fn stub_link_person(owner: &str, person: common::id::PersonId) -> Result<(), EmberTroveError> {
    if owner == "test-sub" && matches!(person.0.as_u128(), AZ_PERSON | AZ_SECOND_PERSON) {
        Ok(())
    } else {
        Err(EmberTroveError::NotFound("person not found".to_string()))
    }
}

fn stub_person_company(owner: &str, title: Option<&str>) -> common::company_link::PersonCompany {
    common::company_link::PersonCompany {
        company: common::company::CompanyRef {
            id: common::id::CompanyId(Uuid::from_u128(1)),
            name: format!("{owner}'s company"),
        },
        title: title.map(str::to_string),
    }
}

#[async_trait]
impl crate::repo::company_link::CompanyLinkRepo for StubCompanyLinkRepo {
    async fn for_person(
        &self,
        owner: &str,
        person: common::id::PersonId,
    ) -> Result<Vec<common::company_link::PersonCompany>, EmberTroveError> {
        stub_link_person(owner, person)?;
        Ok(vec![stub_person_company(owner, None)])
    }
    async fn for_company(
        &self,
        owner: &str,
        company: common::id::CompanyId,
    ) -> Result<Vec<common::company_link::CompanyPerson>, EmberTroveError> {
        assert!(
            stub_company_owned(company, owner).is_ok(),
            "asked for the people of a company that is not the caller's"
        );
        Ok(vec![common::company_link::CompanyPerson {
            person: common::company_link::PersonName {
                id: common::id::PersonId(Uuid::from_u128(AZ_PERSON)),
                display_name: format!("{owner}'s person"),
            },
            title: None,
        }])
    }
    async fn all(
        &self,
        owner: &str,
    ) -> Result<Vec<common::company_link::CompanyLink>, EmberTroveError> {
        Ok(vec![common::company_link::CompanyLink {
            person_id: common::id::PersonId(Uuid::from_u128(AZ_PERSON)),
            company: stub_person_company(owner, None).company,
            title: None,
        }])
    }
    async fn put(
        &self,
        owner: &str,
        person: common::id::PersonId,
        company: common::id::CompanyId,
        title: Option<&str>,
    ) -> Result<Vec<common::company_link::PersonCompany>, EmberTroveError> {
        assert!(
            title.is_none_or(|t| t == t.trim() && !t.is_empty() && !t.contains('\n')),
            "a title reached the repo untidied"
        );
        stub_link_person(owner, person)?;
        stub_company_owned(company, owner)?;
        Ok(vec![stub_person_company(owner, title)])
    }
    async fn remove(
        &self,
        owner: &str,
        person: common::id::PersonId,
        company: common::id::CompanyId,
    ) -> Result<(), EmberTroveError> {
        let none = |_| EmberTroveError::NotFound("link not found".to_string());
        stub_link_person(owner, person).map_err(none)?;
        stub_company_owned(company, owner).map_err(none)
    }
    async fn suggestions(
        &self,
        owner: &str,
    ) -> Result<Vec<common::company_link::LineSuggestion>, EmberTroveError> {
        Ok(vec![common::company_link::LineSuggestion {
            line: format!("{owner}'s line"),
            people: vec![],
            matches: vec![],
        }])
    }
    async fn link_line(
        &self,
        owner: &str,
        line: &str,
        company: Option<common::id::CompanyId>,
    ) -> Result<common::company_link::LinkedLine, EmberTroveError> {
        assert_eq!(line, line.trim(), "a line reached the repo untrimmed");
        if let Some(id) = company {
            stub_company_owned(id, owner)?;
        }
        Ok(common::company_link::LinkedLine {
            company: common::company::CompanyRef {
                id: company.unwrap_or(common::id::CompanyId(Uuid::from_u128(7))),
                name: format!("{owner}: {line}"),
            },
            linked: 3,
        })
    }
    /// The backup's read. No route may reach it.
    async fn list_all(&self) -> Result<Vec<common::company_link::LinkRecord>, EmberTroveError> {
        unimplemented!("a route asked for every account's company links")
    }
}

/// One request through the people router as `claims`.
async fn link_call(
    claims: common::auth::AuthClaims,
    req: Request<Body>,
) -> (StatusCode, serde_json::Value) {
    let resp = Router::new()
        .nest("/people", crate::routes::people::router())
        .layer(axum::Extension(claims))
        .with_state(test_state())
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn link_path(person: u128, company: u128) -> String {
    format!(
        "/people/{}/companies/{}",
        Uuid::from_u128(person),
        Uuid::from_u128(company)
    )
}

#[tokio::test]
async fn company_link_routes_registered() {
    let (p, c) = (Uuid::new_v4(), Uuid::new_v4());
    assert_route_registered("GET", "/people/company-links").await;
    assert_route_registered("GET", &format!("/people/{p}/companies")).await;
    assert_route_registered("PUT", &format!("/people/{p}/companies/{c}")).await;
    assert_route_registered("DELETE", &format!("/people/{p}/companies/{c}")).await;
    assert_route_registered("GET", "/companies/suggestions").await;
    assert_route_registered("POST", "/companies/link-line").await;
}

/// SECURITY (ONTOLOGY §14): both ends of a link are the caller's own, and
/// the admin role is no exception. A person or a company of another
/// account answers exactly as a missing one does, on every link route:
/// same status, same body, and the body names no id.
#[tokio::test]
async fn a_link_to_someone_elses_person_or_company_reads_like_a_missing_one() {
    const OTHERS_PERSON: u128 = 0xa2_0e77;
    for claims in [fake_claims, admin_claims] {
        let calls: [fn(u128, u128) -> Request<Body>; 2] = [
            |p, c| {
                json_req(
                    "PUT",
                    &link_path(p, c),
                    serde_json::json!({ "title": "CTO" }),
                )
            },
            |p, c| {
                Request::delete(link_path(p, c))
                    .body(Body::empty())
                    .unwrap()
            },
        ];
        for call in calls {
            let ok = link_call(claims(), call(AZ_PERSON, 1)).await;
            assert!(ok.0.is_success(), "{ok:?}");
            // The company: foreign and missing alike.
            let foreign = link_call(claims(), call(AZ_PERSON, AZ_OTHERS_COMPANY)).await;
            let missing = link_call(claims(), call(AZ_PERSON, AZ_MISSING)).await;
            assert_eq!(foreign.0, StatusCode::NOT_FOUND);
            assert_eq!(foreign, missing, "a foreign company is told apart");
            // The person: foreign and missing alike.
            let foreign = link_call(claims(), call(OTHERS_PERSON, 1)).await;
            let missing = link_call(claims(), call(AZ_MISSING, 1)).await;
            assert_eq!(foreign.0, StatusCode::NOT_FOUND);
            assert_eq!(foreign, missing, "a foreign person is told apart");
            for id in ["a20e77", "a20d01", "a2dead"] {
                assert!(
                    !foreign.1.to_string().contains(id),
                    "the refusal names an id: {}",
                    foreign.1
                );
            }
        }
        // A person's links: a foreign person is a 404, not an empty list.
        let path = |p: u128| format!("/people/{}/companies", Uuid::from_u128(p));
        let get = |p: u128| Request::get(path(p)).body(Body::empty()).unwrap();
        let (status, mine) = link_call(claims(), get(AZ_PERSON)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            mine[0]["company"]["name"],
            serde_json::json!("test-sub's company"),
            "read for the caller, not for everyone"
        );
        let foreign = link_call(claims(), get(OTHERS_PERSON)).await;
        let missing = link_call(claims(), get(AZ_MISSING)).await;
        assert_eq!(foreign.0, StatusCode::NOT_FOUND);
        assert_eq!(foreign, missing);
    }
}

/// A title is tidied before the repo sees it (the stub panics otherwise),
/// and a bad one is refused from the request alone: the same 422 for
/// someone else's person, saying nothing about them, and quoting nothing.
#[tokio::test]
async fn a_links_title_is_checked_before_anything_is_looked_up() {
    let (status, body) = link_call(
        fake_claims(),
        json_req(
            "PUT",
            &link_path(AZ_PERSON, 1),
            serde_json::json!({ "title": "  Head of Engines  " }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body[0]["title"], serde_json::json!("Head of Engines"));
    // A blank title is none, and no title at all is accepted.
    for body in [serde_json::json!({ "title": "   " }), serde_json::json!({})] {
        let (status, answer) = link_call(
            fake_claims(),
            json_req("PUT", &link_path(AZ_PERSON, 1), body),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(answer[0]["title"], serde_json::Value::Null);
    }
    for bad in ["secret\nsecond line", &"x".repeat(201)] {
        for person in [AZ_PERSON, 0xa2_0e77] {
            let (status, body) = link_call(
                fake_claims(),
                json_req(
                    "PUT",
                    &link_path(person, 1),
                    serde_json::json!({ "title": bad }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{person:x}");
            assert!(!body.to_string().contains("secret"), "{body}");
        }
    }
}

/// The reverse view and the suggestions are the caller's own, for an
/// admin too; and a line is linked for the caller, from a body.
#[tokio::test]
async fn a_companys_people_and_the_suggestions_are_read_for_the_caller() {
    for claims in [fake_claims, admin_claims] {
        let (status, viewed) = company_call(
            claims(),
            Request::get(company_path(1)).body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            viewed["people"][0]["person"]["display_name"],
            serde_json::json!("test-sub's person")
        );
        // Someone else's company: a 404 before its people are asked for
        // (the stub panics if they are).
        let (status, _) = company_call(
            claims(),
            Request::get(company_path(AZ_OTHERS_COMPANY))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, list) = company_call(
            claims(),
            Request::get("/companies/suggestions")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list[0]["line"], serde_json::json!("test-sub's line"));

        let (status, links) = link_call(
            claims(),
            Request::get("/people/company-links")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            links[0]["company"]["name"],
            serde_json::json!("test-sub's company")
        );
    }
}

#[tokio::test]
async fn a_line_is_linked_for_the_caller_and_checked_from_the_request_alone() {
    let post = |body: serde_json::Value| json_req("POST", "/companies/link-line", body);
    let (status, body) = company_call(
        fake_claims(),
        post(serde_json::json!({ "line": "  Analytical Engines " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["company"]["name"],
        serde_json::json!("test-sub: Analytical Engines")
    );
    assert_eq!(body["linked"], serde_json::json!(3));

    // To a company of the caller's; someone else's is a missing one.
    let to = |id: u128| post(serde_json::json!({ "line": "Acme", "company": Uuid::from_u128(id) }));
    assert_eq!(company_call(fake_claims(), to(1)).await.0, StatusCode::OK);
    for claims in [fake_claims, admin_claims] {
        let foreign = company_call(claims(), to(AZ_OTHERS_COMPANY)).await;
        let missing = company_call(claims(), to(AZ_MISSING)).await;
        assert_eq!(foreign.0, StatusCode::NOT_FOUND);
        assert_eq!(foreign, missing);
    }

    // A blank or overlong line is a 422 whatever the company, and the
    // refusal quotes none of it.
    for line in ["   ".to_string(), "secret".repeat(40)] {
        for company in [1, AZ_OTHERS_COMPANY] {
            let (status, body) = company_call(
                fake_claims(),
                post(serde_json::json!({ "line": line, "company": Uuid::from_u128(company) })),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{company:x}");
            assert!(!body.to_string().contains("secret"), "{body}");
        }
    }
}

// ── Account numbers (S10c, #376) ────────────────────────────────────────────

const ACCOUNT_KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const ACCOUNT_KEY_B: &str = "ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn account_key(hex: &str) -> crate::data_key::Keyring {
    crate::data_key::Keyring::new(crate::data_key::DataKey::from_hex(hex).unwrap(), None).unwrap()
}

/// An installation in the middle of a rotation: `current` writes, both
/// read.
fn rotating_keys(current: &str, previous: &str) -> crate::data_key::Keyring {
    crate::data_key::Keyring::new(
        crate::data_key::DataKey::from_hex(current).unwrap(),
        Some(crate::data_key::DataKey::from_hex(previous).unwrap()),
    )
    .unwrap()
}

/// An admin who is not the owner: the role must open nothing here.
fn another_admin() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        sub: "an-admin".to_string(),
        ..admin_claims()
    }
}

fn a_stranger() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        sub: "a-stranger".to_string(),
        ..fake_claims()
    }
}

/// A number no test's stored bytes, list or refusal may hold.
const ACCOUNT_NUMBER: &str = "ACC-4471-0042";

struct StoredAccount {
    owner: String,
    company: common::id::CompanyId,
    id: common::id::CompanyAccountId,
    label: String,
    number: crate::repo::company_account::Sealed,
}

/// Rows in memory, under the real repo's rules: a company is the
/// caller's by the stub companies' rule, and a row is found only by its
/// id, company **and** owner. It panics if a route hands it a number in
/// the clear.
#[derive(Default)]
struct StubCompanyAccountRepo {
    rows: std::sync::Mutex<Vec<StoredAccount>>,
}

fn must_be_sealed(number: &crate::repo::company_account::Sealed) {
    let clear = ACCOUNT_NUMBER.as_bytes();
    assert!(
        !number.bytes.windows(clear.len()).any(|w| w == clear),
        "a route handed the repo a number in the clear"
    );
}

fn stub_account_row(a: &StoredAccount) -> crate::repo::company_account::AccountRow {
    crate::repo::company_account::AccountRow {
        id: a.id,
        label: a.label.clone(),
        key_fingerprint: a.number.key_fingerprint,
        updated_at: stub_company_version(),
    }
}

#[async_trait]
impl crate::repo::company_account::CompanyAccountRepo for StubCompanyAccountRepo {
    async fn list(
        &self,
        owner: &str,
        company: common::id::CompanyId,
    ) -> Result<Vec<crate::repo::company_account::AccountRow>, EmberTroveError> {
        stub_company_owned(company, owner)?;
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.owner == owner && a.company == company)
            .map(stub_account_row)
            .collect())
    }
    async fn create(
        &self,
        owner: &str,
        company: common::id::CompanyId,
        id: common::id::CompanyAccountId,
        label: &str,
        number: &crate::repo::company_account::Sealed,
    ) -> Result<crate::repo::company_account::AccountRow, EmberTroveError> {
        stub_company_owned(company, owner)?;
        must_be_sealed(number);
        assert_eq!(label, label.trim(), "the route tidies the label");
        let stored = StoredAccount {
            owner: owner.to_string(),
            company,
            id,
            label: label.to_string(),
            number: number.clone(),
        };
        let row = stub_account_row(&stored);
        self.rows.lock().unwrap().push(stored);
        Ok(row)
    }
    async fn update(
        &self,
        owner: &str,
        company: common::id::CompanyId,
        id: common::id::CompanyAccountId,
        label: &str,
        number: Option<&crate::repo::company_account::Sealed>,
    ) -> Result<crate::repo::company_account::AccountRow, EmberTroveError> {
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|a| a.owner == owner && a.company == company && a.id == id)
            .ok_or_else(|| EmberTroveError::NotFound("account number not found".to_string()))?;
        row.label = label.to_string();
        if let Some(number) = number {
            must_be_sealed(number);
            row.number = number.clone();
        }
        Ok(stub_account_row(row))
    }
    async fn sealed(
        &self,
        owner: &str,
        company: common::id::CompanyId,
        id: common::id::CompanyAccountId,
    ) -> Result<crate::repo::company_account::Sealed, EmberTroveError> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|a| a.owner == owner && a.company == company && a.id == id)
            .map(|a| a.number.clone())
            .ok_or_else(|| EmberTroveError::NotFound("account number not found".to_string()))
    }
    async fn remove(
        &self,
        owner: &str,
        company: common::id::CompanyId,
        id: common::id::CompanyAccountId,
    ) -> Result<(), EmberTroveError> {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|a| !(a.owner == owner && a.company == company && a.id == id));
        if rows.len() == before {
            return Err(EmberTroveError::NotFound(
                "account number not found".to_string(),
            ));
        }
        Ok(())
    }
    /// The backup's read. No route may reach it.
    async fn list_all(
        &self,
    ) -> Result<Vec<common::company_account::AccountRecord>, EmberTroveError> {
        unimplemented!("a route asked for every account's account numbers")
    }
}

/// One installation across several requests: the rows stay.
struct AccountsApp {
    state: AppState,
    repo: Arc<StubCompanyAccountRepo>,
}

impl AccountsApp {
    fn with_key(key: Option<&str>) -> Self {
        let repo = Arc::new(StubCompanyAccountRepo::default());
        let state = AppState {
            company_accounts: repo.clone(),
            data_key: key.map(|k| Arc::new(account_key(k))),
            ..test_state()
        };
        Self { state, repo }
    }

    /// The same rows on an installation with another key (or none).
    fn rekeyed(&self, key: Option<&str>) -> Self {
        let state = AppState {
            data_key: key.map(|k| Arc::new(account_key(k))),
            ..self.state.clone()
        };
        Self {
            state,
            repo: self.repo.clone(),
        }
    }

    async fn call(
        &self,
        claims: common::auth::AuthClaims,
        req: Request<Body>,
    ) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
        let resp = Router::new()
            .nest("/companies", crate::routes::companies::router())
            .layer(axum::Extension(claims))
            .with_state(self.state.clone())
            .oneshot(req)
            .await
            .unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&body).unwrap_or_default(),
        )
    }

    async fn add(&self, company: u128, label: &str, number: &str) -> String {
        let (status, _, body) = self
            .call(
                fake_claims(),
                json_req(
                    "POST",
                    &accounts_path(company),
                    serde_json::json!({ "label": label, "number": number }),
                ),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["id"].as_str().unwrap().to_string()
    }
}

fn accounts_path(company: u128) -> String {
    format!("/companies/{}/accounts", Uuid::from_u128(company))
}

fn account_path(company: u128, account: &str) -> String {
    format!("{}/{account}", accounts_path(company))
}

fn reveal_req(company: u128, account: &str) -> Request<Body> {
    Request::post(format!("{}/reveal", account_path(company, account)))
        .body(Body::empty())
        .unwrap()
}

fn bare(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn company_account_routes_registered() {
    let (c, a) = (Uuid::new_v4(), Uuid::new_v4());
    assert_route_registered("GET", &format!("/companies/{c}/accounts")).await;
    assert_route_registered("POST", &format!("/companies/{c}/accounts")).await;
    assert_route_registered("PUT", &format!("/companies/{c}/accounts/{a}")).await;
    assert_route_registered("DELETE", &format!("/companies/{c}/accounts/{a}")).await;
    assert_route_registered("POST", &format!("/companies/{c}/accounts/{a}/reveal")).await;
}

/// SECURITY (§14): the number is encrypted before the repo sees it (the
/// stub panics on one in the clear), is in no list and no write's
/// answer, and comes back from the one route that names it, uncached.
#[tokio::test]
async fn an_account_number_is_stored_sealed_and_answered_only_when_revealed() {
    let app = AccountsApp::with_key(Some(ACCOUNT_KEY_A));
    let (status, _, added) = app
        .call(
            fake_claims(),
            json_req(
                "POST",
                &accounts_path(1),
                serde_json::json!({ "label": "  Customer no. ", "number": format!(" {ACCOUNT_NUMBER} ") }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(added["label"], "Customer no.");
    assert_eq!(added["readable"], true);
    assert!(!added.to_string().contains(ACCOUNT_NUMBER), "{added}");
    let id = added["id"].as_str().unwrap().to_string();

    let (status, _, list) = app
        .call(fake_claims(), bare("GET", &accounts_path(1)))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["available"], true);
    assert_eq!(list["accounts"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(ACCOUNT_NUMBER), "{list}");
    assert!(list["accounts"][0].get("number").is_none());

    let (status, headers, shown) = app.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown, serde_json::json!({ "number": ACCOUNT_NUMBER }));
    assert_eq!(headers["cache-control"], "no-store");

    // A label alone keeps the number, and its answer holds none.
    let (status, _, renamed) = app
        .call(
            fake_claims(),
            json_req(
                "PUT",
                &account_path(1, &id),
                serde_json::json!({ "label": "Client id" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["label"], "Client id");
    assert!(!renamed.to_string().contains(ACCOUNT_NUMBER));
    let (_, _, shown) = app.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(shown["number"], ACCOUNT_NUMBER);

    // A new number replaces it.
    let (status, _, _) = app
        .call(
            fake_claims(),
            json_req(
                "PUT",
                &account_path(1, &id),
                serde_json::json!({ "label": "Client id", "number": "N-2" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, shown) = app.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(shown["number"], "N-2");

    let (status, _, _) = app
        .call(fake_claims(), bare("DELETE", &account_path(1, &id)))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = app.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// SECURITY (§14): owner only, no admin bypass. Someone else's company,
/// or someone else's number on any company, answers every route exactly
/// as a missing one does, to an admin too, and the refusal names no id.
#[tokio::test]
async fn someone_elses_account_number_reads_exactly_like_a_missing_one() {
    let app = AccountsApp::with_key(Some(ACCOUNT_KEY_A));
    let mine = app.add(1, "Customer no.", ACCOUNT_NUMBER).await;
    let missing_account = Uuid::from_u128(AZ_MISSING).to_string();

    // The owner reads it; nobody else does, an admin included.
    let (status, _, _) = app.call(fake_claims(), reveal_req(1, &mine)).await;
    assert_eq!(status, StatusCode::OK);
    type Call = fn(u128, &str) -> Request<Body>;
    let calls: [Call; 4] = [
        |c, a| reveal_req(c, a),
        |c, a| {
            json_req(
                "PUT",
                &account_path(c, a),
                serde_json::json!({ "label": "x", "number": "1" }),
            )
        },
        |c, a| {
            json_req(
                "PUT",
                &account_path(c, a),
                serde_json::json!({ "label": "x" }),
            )
        },
        |c, a| bare("DELETE", &account_path(c, a)),
    ];
    for call in calls {
        // An admin and a stranger, at the owner's row.
        for claims in [another_admin(), a_stranger()] {
            let foreign = app.call(claims.clone(), call(1, &mine)).await;
            let missing = app.call(claims, call(1, &missing_account)).await;
            assert_eq!(foreign.0, StatusCode::NOT_FOUND);
            assert_eq!(foreign.2, missing.2, "a foreign number is told apart");
            assert!(!foreign.2.to_string().contains(&mine), "{}", foreign.2);
        }
        // The owner, with the right row under the wrong company.
        let wrong_company = app.call(fake_claims(), call(2, &mine)).await;
        assert_eq!(wrong_company.0, StatusCode::NOT_FOUND);
    }
    // Still there, unchanged, after all of that.
    let (_, _, shown) = app.call(fake_claims(), reveal_req(1, &mine)).await;
    assert_eq!(shown["number"], ACCOUNT_NUMBER);

    // The list and an add: a foreign company and a missing one alike.
    for claims in [fake_claims(), another_admin()] {
        for req in [
            |c: u128| bare("GET", &accounts_path(c)),
            |c: u128| {
                json_req(
                    "POST",
                    &accounts_path(c),
                    serde_json::json!({ "label": "x", "number": "1" }),
                )
            },
        ] {
            let foreign = app.call(claims.clone(), req(AZ_OTHERS_COMPANY)).await;
            let missing = app.call(claims.clone(), req(AZ_MISSING)).await;
            assert_eq!(foreign.0, StatusCode::NOT_FOUND);
            assert_eq!(foreign.2, missing.2);
        }
    }
    // An admin's list of the owner's company holds none of the owner's.
    let (status, _, list) = app
        .call(another_admin(), bare("GET", &accounts_path(1)))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["accounts"], serde_json::json!([]));
}

/// Owner decision (2026-11-29): with no data key the feature is off.
/// Nothing is stored in the clear instead, and the refusal is decided
/// from the installation alone: the same for a company that is not the
/// caller's.
#[tokio::test]
async fn without_a_data_key_no_number_is_stored_or_shown() {
    let keyed = AccountsApp::with_key(Some(ACCOUNT_KEY_A));
    let id = keyed.add(1, "Customer no.", ACCOUNT_NUMBER).await;
    let app = keyed.rekeyed(None);

    let add = |c: u128| {
        json_req(
            "POST",
            &accounts_path(c),
            serde_json::json!({ "label": "x", "number": ACCOUNT_NUMBER }),
        )
    };
    let mine = app.call(fake_claims(), add(1)).await;
    let foreign = app.call(fake_claims(), add(AZ_OTHERS_COMPANY)).await;
    assert_eq!(mine.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        mine.2["error"],
        serde_json::json!(common::company_account::UNAVAILABLE)
    );
    assert_eq!(mine.2, foreign.2, "decided before the company is looked at");
    assert_eq!(app.repo.rows.lock().unwrap().len(), 1, "nothing was stored");

    let (status, _, body) = app.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!body.to_string().contains(ACCOUNT_NUMBER));
    let (status, _, _) = app
        .call(
            fake_claims(),
            json_req(
                "PUT",
                &account_path(1, &id),
                serde_json::json!({ "label": "x", "number": "2" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The list says so; a label and a removal still work.
    let (_, _, list) = app
        .call(fake_claims(), bare("GET", &accounts_path(1)))
        .await;
    assert_eq!(list["available"], false);
    assert_eq!(list["accounts"][0]["readable"], false);
    let (status, _, _) = app
        .call(
            fake_claims(),
            json_req(
                "PUT",
                &account_path(1, &id),
                serde_json::json!({ "label": "Renamed" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = app
        .call(fake_claims(), bare("DELETE", &account_path(1, &id)))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// A number stored under another key (a restore from elsewhere) is
/// listed as unreadable and is not answered, in words and not as a 500.
/// So are bytes moved from another row: they are sealed for their place.
#[tokio::test]
async fn a_number_of_another_key_or_another_row_is_not_answered() {
    let app = AccountsApp::with_key(Some(ACCOUNT_KEY_A));
    let id = app.add(1, "Customer no.", ACCOUNT_NUMBER).await;

    let elsewhere = app.rekeyed(Some(ACCOUNT_KEY_B));
    let (_, _, list) = elsewhere
        .call(fake_claims(), bare("GET", &accounts_path(1)))
        .await;
    assert_eq!(list["available"], true);
    assert_eq!(list["accounts"][0]["readable"], false);
    let (status, _, body) = elsewhere.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"],
        serde_json::json!(common::company_account::UNREADABLE)
    );

    // The same key, the bytes copied onto another row of the same
    // company and owner.
    let other = app.add(1, "Second", "N-2").await;
    {
        let mut rows = app.repo.rows.lock().unwrap();
        let copied = rows[0].number.clone();
        rows[1].number = copied;
    }
    let (status, _, body) = app.call(fake_claims(), reveal_req(1, &other)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!body.to_string().contains(ACCOUNT_NUMBER), "{body}");
    // The row they were sealed for still opens.
    let (_, _, shown) = app.call(fake_claims(), reveal_req(1, &id)).await;
    assert_eq!(shown["number"], ACCOUNT_NUMBER);
}

/// During a rotation (2026-12-05) a number the previous key made is
/// listed as readable and is revealed, and anything written is sealed
/// with the new key. Once the previous key is gone it is another key's.
#[tokio::test]
async fn during_a_rotation_both_keys_read_and_only_the_new_one_writes() {
    let app = AccountsApp::with_key(Some(ACCOUNT_KEY_A));
    let old = app.add(1, "Customer no.", ACCOUNT_NUMBER).await;

    let rotating = AccountsApp {
        state: AppState {
            data_key: Some(Arc::new(rotating_keys(ACCOUNT_KEY_B, ACCOUNT_KEY_A))),
            ..app.state.clone()
        },
        repo: app.repo.clone(),
    };
    let (_, _, list) = rotating
        .call(fake_claims(), bare("GET", &accounts_path(1)))
        .await;
    assert_eq!(list["accounts"][0]["readable"], true);
    let (status, _, shown) = rotating.call(fake_claims(), reveal_req(1, &old)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["number"], ACCOUNT_NUMBER);

    // A new number, and a changed one, are the new key's.
    let added = rotating.add(1, "Second", "N-2").await;
    let (status, _, _) = rotating
        .call(
            fake_claims(),
            json_req(
                "PUT",
                &account_path(1, &old),
                serde_json::json!({ "label": "Customer no.", "number": ACCOUNT_NUMBER }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let b = crate::data_key::DataKey::from_hex(ACCOUNT_KEY_B)
        .unwrap()
        .fingerprint();
    assert!(
        app.repo
            .rows
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.number.key_fingerprint == b)
    );

    // With the new key alone, both still open; with the old alone, neither.
    let after = app.rekeyed(Some(ACCOUNT_KEY_B));
    for id in [&old, &added] {
        let (status, _, _) = after.call(fake_claims(), reveal_req(1, id)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let before = app.rekeyed(Some(ACCOUNT_KEY_A));
    let (status, _, _) = before.call(fake_claims(), reveal_req(1, &added)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A bad field is refused from the request alone: the same 422 for
/// someone else's company, saying nothing about it and quoting nothing.
#[tokio::test]
async fn an_account_numbers_fields_are_checked_before_anything_is_looked_up() {
    let app = AccountsApp::with_key(Some(ACCOUNT_KEY_A));
    let long = "9".repeat(common::company_account::MAX_NUMBER + 1);
    for body in [
        serde_json::json!({ "label": "  ", "number": "1" }),
        serde_json::json!({ "label": "x", "number": "" }),
        serde_json::json!({ "label": "x", "number": long }),
        serde_json::json!({ "label": "x", "number": "12\n34" }),
        serde_json::json!({ "label": "x\u{0}y", "number": "1" }),
    ] {
        let mine = app
            .call(
                fake_claims(),
                json_req("POST", &accounts_path(1), body.clone()),
            )
            .await;
        let foreign = app
            .call(
                fake_claims(),
                json_req("POST", &accounts_path(AZ_OTHERS_COMPANY), body),
            )
            .await;
        assert_eq!(mine.0, StatusCode::UNPROCESSABLE_ENTITY, "{}", mine.2);
        assert_eq!(mine.2, foreign.2);
        assert!(!mine.2.to_string().contains("999"), "{}", mine.2);
    }
    assert!(app.repo.rows.lock().unwrap().is_empty());
}

// ── Events (S11a, #379) ───────────────────────────────────────────────────────

fn stored_event(id: Uuid, owner: &str, input: &common::event::EventInput) -> common::event::Event {
    let now = Timestamp::now();
    common::event::Event {
        id: common::id::EventId(id),
        owner_id: owner.to_string(),
        node_id: input.node_id,
        title: input.title.clone(),
        on_day: input.on_day,
        at_time: input.at_time,
        label: input.label.clone(),
        body: input.body.clone(),
        created_at: now,
        updated_at: now,
    }
}

/// Events in memory, with the Postgres repo's own rules: a write lands
/// only on a row that is as the route's check saw it. It records whom
/// each list was asked for.
#[derive(Default)]
struct StubEventRepo {
    rows: std::sync::Mutex<Vec<common::event::Event>>,
    asked_for: std::sync::Mutex<Vec<String>>,
    /// (event, person, the account whose person it is).
    named: std::sync::Mutex<Vec<(common::id::EventId, common::id::PersonId, String)>>,
    /// The day each read of the next milestones was asked from.
    milestones_from: std::sync::Mutex<Vec<Date>>,
    /// Each "No debrief needed" write: (event, subject, on).
    marks: std::sync::Mutex<Vec<(common::id::EventId, String, bool)>>,
}

impl StubEventRepo {
    /// `owner`'s own people on `event`, as the Postgres repo answers
    /// them: nobody else's rows.
    fn people(&self, event: common::id::EventId, owner: &str) -> Vec<common::event::EventPerson> {
        self.named
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, _, o)| *e == event && o == owner)
            .map(|(_, p, _)| common::event::EventPerson {
                person_id: *p,
                display_name: format!("person {}", p.0.as_u128()),
            })
            .collect()
    }

    fn as_seen(e: &common::event::Event, seen: crate::repo::event::Seen<'_>) -> bool {
        e.node_id == seen.node
            && seen
                .private_to
                .is_none_or(|owner| e.node_id.is_none() && e.owner_id == owner)
    }
}

#[async_trait]
impl crate::repo::event::EventRepo for StubEventRepo {
    async fn review_of(
        &self,
        _event: common::id::EventId,
        _subject: &str,
    ) -> Result<(bool, bool), EmberTroveError> {
        Ok((false, false))
    }
    async fn set_no_debrief_needed(
        &self,
        event: common::id::EventId,
        subject: &str,
        on: bool,
    ) -> Result<(), EmberTroveError> {
        self.marks
            .lock()
            .unwrap()
            .push((event, subject.to_string(), on));
        Ok(())
    }
    async fn get(
        &self,
        id: common::id::EventId,
    ) -> Result<crate::repo::event::StoredEvent, EmberTroveError> {
        let event = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| EmberTroveError::NotFound("event not found".to_string()))?;
        let node = match event.node_id {
            Some(n) => Some(StubNodeRepo.get(n).await?),
            None => None,
        };
        Ok(crate::repo::event::StoredEvent {
            event,
            node_owner: node.as_ref().map(|n| n.owner_id.clone()),
            node_kind: node.as_ref().map(|n| n.node_type.clone()),
            node_title: node.map(|n| n.title),
        })
    }
    async fn node_facts(
        &self,
        node: NodeId,
    ) -> Result<crate::repo::event::NodeFacts, EmberTroveError> {
        let node = StubNodeRepo.get(node).await?;
        Ok(crate::repo::event::NodeFacts {
            owner: node.owner_id,
            kind: node.node_type,
            title: node.title,
        })
    }
    async fn list(
        &self,
        subject: &str,
        from: Date,
        to: Date,
    ) -> Result<common::event::EventList, EmberTroveError> {
        self.asked_for.lock().unwrap().push(subject.to_string());
        let grants = authz_permissions();
        let events = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|e| (from..=to).contains(&e.on_day))
            .filter(|e| match e.node_id {
                None => e.owner_id == subject,
                Some(n) => grants
                    .iter()
                    .any(|p| p.node_id == n && p.subject_id == subject),
            })
            .map(|e| common::event::ListedEvent {
                event: e.clone(),
                node_title: None,
                node_kind: None,
                may_edit: true,
                people: self.people(e.id, subject),
                debriefed: false,
                no_debrief_needed: false,
            })
            .collect();
        Ok(common::event::EventList {
            events,
            more: false,
            may_add: true,
        })
    }
    async fn list_for_node(
        &self,
        node: NodeId,
        subject: &str,
        edits_all: bool,
    ) -> Result<common::event::EventList, EmberTroveError> {
        self.asked_for.lock().unwrap().push(subject.to_string());
        let edits = edits_all
            || authz_permissions().iter().any(|p| {
                p.node_id == node && p.subject_id == subject && p.role != PermissionRole::Viewer
            });
        let events = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.node_id == Some(node))
            .map(|e| common::event::ListedEvent {
                event: e.clone(),
                node_title: None,
                node_kind: None,
                may_edit: edits,
                people: self.people(e.id, subject),
                debriefed: false,
                no_debrief_needed: false,
            })
            .collect();
        let kind = StubNodeRepo.get(node).await?.node_type;
        Ok(common::event::EventList {
            events,
            more: false,
            may_add: edits && common::event::kind_holds_events(&kind),
        })
    }
    async fn list_for_person(
        &self,
        subject: &str,
        person: common::id::PersonId,
    ) -> Result<common::event::EventList, EmberTroveError> {
        self.asked_for.lock().unwrap().push(subject.to_string());
        let grants = authz_permissions();
        let named: Vec<common::id::EventId> = self
            .named
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p, o)| *p == person && o == subject)
            .map(|(e, _, _)| *e)
            .collect();
        let events = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|e| named.contains(&e.id))
            .filter(|e| match e.node_id {
                None => e.owner_id == subject,
                Some(n) => grants
                    .iter()
                    .any(|p| p.node_id == n && p.subject_id == subject),
            })
            .map(|e| common::event::ListedEvent {
                event: e.clone(),
                node_title: None,
                node_kind: None,
                may_edit: true,
                people: self.people(e.id, subject),
                debriefed: false,
                no_debrief_needed: false,
            })
            .collect();
        Ok(common::event::EventList {
            events,
            more: false,
            may_add: false,
        })
    }
    async fn next_milestones(
        &self,
        nodes: &[NodeId],
        from: Date,
    ) -> Result<Vec<(NodeId, common::plan::NextMilestone)>, EmberTroveError> {
        self.milestones_from.lock().unwrap().push(from);
        let rows = self.rows.lock().unwrap();
        Ok(nodes
            .iter()
            .filter_map(|node| {
                rows.iter()
                    .filter(|e| e.node_id == Some(*node) && e.on_day >= from)
                    .filter(|e| common::plan::is_milestone(e.label.as_deref()))
                    .min_by_key(|e| (e.on_day, e.at_time))
                    .map(|e| {
                        (
                            *node,
                            common::plan::NextMilestone {
                                title: e.title.clone(),
                                on_day: e.on_day,
                                at_time: e.at_time,
                            },
                        )
                    })
            })
            .collect())
    }
    async fn create(
        &self,
        owner: &str,
        input: &common::event::EventInput,
    ) -> Result<common::event::Event, EmberTroveError> {
        let event = stored_event(Uuid::new_v4(), owner, input);
        self.rows.lock().unwrap().push(event.clone());
        Ok(event)
    }
    async fn update(
        &self,
        id: common::id::EventId,
        seen: crate::repo::event::Seen<'_>,
        input: &common::event::EventInput,
        expected: Timestamp,
    ) -> Result<common::event::Event, EmberTroveError> {
        let mut rows = self.rows.lock().unwrap();
        let Some(row) = rows.iter_mut().find(|e| e.id == id) else {
            return Err(EmberTroveError::NotFound("event not found".to_string()));
        };
        if row.updated_at != expected || !Self::as_seen(row, seen) {
            return Err(EmberTroveError::PreconditionFailed("changed".to_string()));
        }
        *row = common::event::Event {
            created_at: row.created_at,
            updated_at: row.updated_at + common::when::Duration::microseconds(1),
            ..stored_event(id.0, &row.owner_id, input)
        };
        Ok(row.clone())
    }
    async fn delete(
        &self,
        id: common::id::EventId,
        seen: crate::repo::event::Seen<'_>,
    ) -> Result<(), EmberTroveError> {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|e| !(e.id == id && Self::as_seen(e, seen)));
        if rows.len() == before {
            return Err(EmberTroveError::NotFound("event not found".to_string()));
        }
        Ok(())
    }
    /// The backup's read. No route may reach it.
    async fn list_all(&self) -> Result<Vec<common::event::Event>, EmberTroveError> {
        unimplemented!("a route asked for every account's events")
    }
    async fn people_of(
        &self,
        event: common::id::EventId,
        owner: &str,
    ) -> Result<Vec<common::event::EventPerson>, EmberTroveError> {
        Ok(self.people(event, owner))
    }
    /// In this world a person's id says whose it is: `EV_MY_PERSON` and
    /// `EV_MY_OTHER_PERSON` are test-sub's, `EV_THEIR_PERSON` someone
    /// else's. Any other id is nobody's.
    async fn add_person(
        &self,
        event: common::id::EventId,
        person: common::id::PersonId,
        owner: &str,
    ) -> Result<Vec<common::event::EventPerson>, EmberTroveError> {
        assert!(
            self.rows.lock().unwrap().iter().any(|e| e.id == event),
            "a person was named on an event the route never reached"
        );
        let theirs = match person.0.as_u128() {
            EV_MY_PERSON | EV_MY_OTHER_PERSON => "test-sub",
            EV_THEIR_PERSON => "someone-else",
            _ => "",
        };
        if theirs != owner {
            return Err(EmberTroveError::NotFound("person not found".to_string()));
        }
        let mut named = self.named.lock().unwrap();
        if !named.iter().any(|(e, p, _)| *e == event && *p == person) {
            named.push((event, person, owner.to_string()));
        }
        drop(named);
        Ok(self.people(event, owner))
    }
    async fn remove_person(
        &self,
        event: common::id::EventId,
        person: common::id::PersonId,
        owner: &str,
    ) -> Result<Vec<common::event::EventPerson>, EmberTroveError> {
        let mut named = self.named.lock().unwrap();
        let before = named.len();
        named.retain(|(e, p, o)| !(*e == event && *p == person && o == owner));
        if named.len() == before {
            return Err(EmberTroveError::NotFound("person not found".to_string()));
        }
        drop(named);
        Ok(self.people(event, owner))
    }
}

const EV_MY_PERSON: u128 = 0xe7_0a01;
const EV_MY_OTHER_PERSON: u128 = 0xe7_0a02;
const EV_THEIR_PERSON: u128 = 0xe7_0b01;

fn event_person_path(event: u128, person: u128) -> String {
    format!(
        "/events/{}/people/{}",
        Uuid::from_u128(event),
        Uuid::from_u128(person)
    )
}

fn name_person(event: u128, person: u128) -> Request<Body> {
    Request::put(event_person_path(event, person))
        .body(Body::empty())
        .unwrap()
}

fn unname_person(event: u128, person: u128) -> Request<Body> {
    Request::delete(event_person_path(event, person))
        .body(Body::empty())
        .unwrap()
}

/// SECURITY (owner decision, 2026-11-30): the People an event names are
/// shown only to the account whose people they are. Two readers of one
/// shared event each name their own and are answered their own, on
/// every route that answers an event; and nobody names a person who is
/// not theirs, or on an event they can't see.
#[tokio::test]
async fn an_events_people_are_each_readers_own_and_shown_to_nobody_else() {
    let app = EventsApp::new();
    // Someone else's event on a Project the caller edits.
    app.seed(EV, "someone-else", Some(AZ_SHARED_PROJECT));
    // The node's owner. This world's grants hold no row for them, so
    // they come as an admin: the rights are not what is under test, and
    // their people are still only their own.
    let other = common::auth::AuthClaims {
        sub: "someone-else".to_string(),
        ..admin_claims()
    };

    // Each names their own person on it.
    let (status, body) = app.call(fake_claims(), name_person(EV, EV_MY_PERSON)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1);
    let (status, _) = app
        .call(other.clone(), name_person(EV, EV_THEIR_PERSON))
        .await;
    assert_eq!(status, StatusCode::OK);
    // Named twice: once.
    let (_, body) = app.call(fake_claims(), name_person(EV, EV_MY_PERSON)).await;
    assert_eq!(body.as_array().unwrap().len(), 1);

    let mine = Uuid::from_u128(EV_MY_PERSON).to_string();
    let theirs = Uuid::from_u128(EV_THEIR_PERSON).to_string();
    let ids = |listed: &serde_json::Value| -> Vec<String> {
        listed["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["person_id"].as_str().unwrap().to_string())
            .collect()
    };
    let node_list = |who: common::auth::AuthClaims| {
        let app = &app;
        async move {
            let req = Request::get(format!("/nodes/{}/events", az_node(AZ_SHARED_PROJECT).0))
                .body(Body::empty())
                .unwrap();
            app.call(who, req).await.1["events"][0].clone()
        }
    };
    let window = || {
        Request::get("/events?from=2026-12-01&to=2026-12-31")
            .body(Body::empty())
            .unwrap()
    };
    // The caller: their own, on the event, its node's list and their calendar.
    assert_eq!(
        ids(&app.call(fake_claims(), event_get(EV)).await.1),
        [mine.as_str()]
    );
    assert_eq!(ids(&node_list(fake_claims()).await), [mine.as_str()]);
    assert_eq!(
        ids(&app.call(fake_claims(), window()).await.1["events"][0]),
        [mine.as_str()]
    );
    // The other reader: theirs, and never the caller's.
    assert_eq!(
        ids(&app.call(other.clone(), event_get(EV)).await.1),
        [theirs.as_str()]
    );
    // An admin reads the node and its events, and nobody's people.
    assert!(ids(&app.call(another_admin(), event_get(EV)).await.1).is_empty());
    assert!(ids(&node_list(another_admin()).await).is_empty());
    // A save answers the saver's own people too.
    let stored = app.stored(EV).unwrap();
    let (status, body) = app
        .put(fake_claims(), &stored, Some(AZ_SHARED_PROJECT))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), [mine.as_str()]);

    // Someone else's person, and one that doesn't exist: one answer.
    let foreign = app
        .call(fake_claims(), name_person(EV, EV_THEIR_PERSON))
        .await;
    let missing = app.call(fake_claims(), name_person(EV, EV_MISSING)).await;
    assert_eq!(foreign.0, StatusCode::NOT_FOUND);
    assert_eq!(foreign, missing);
    // Nor can the caller take the other reader's person off: to them
    // there is no such person there.
    let taken = app
        .call(fake_claims(), unname_person(EV, EV_THEIR_PERSON))
        .await;
    assert_eq!(taken, missing);
    assert_eq!(
        ids(&app.call(other, event_get(EV)).await.1),
        [theirs.as_str()]
    );

    // The caller's own comes off.
    let (status, body) = app
        .call(fake_claims(), unname_person(EV, EV_MY_PERSON))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, serde_json::json!([]));
    let again = app
        .call(fake_claims(), unname_person(EV, EV_MY_PERSON))
        .await;
    assert_eq!(again.0, StatusCode::NOT_FOUND);
}

/// A person's page lists the events its owner named them on and can
/// still see: their own private ones and those on nodes they own or were
/// given. Not another account's naming, not an event the owner can't see,
/// not another person's. Someone else's person is the same 404 as a
/// missing one, an admin's included, and nothing is read for it.
#[tokio::test]
async fn a_persons_events_are_those_their_owner_named_them_on_and_still_sees() {
    let app = EventsApp::new();
    app.seed(1, "test-sub", None);
    app.seed(2, "someone-else", Some(AZ_VIEW_PROJECT));
    app.seed(3, "someone-else", None);
    app.seed(4, "someone-else", Some(AZ_FOREIGN_NODE));
    app.seed(5, "test-sub", None);
    app.seed(6, "test-sub", None);
    let ada = common::id::PersonId(Uuid::from_u128(AZ_PERSON));
    let bea = common::id::PersonId(Uuid::from_u128(AZ_SECOND_PERSON));
    let ev = |n: u128| common::id::EventId(Uuid::from_u128(n));
    {
        let mut named = app.repo.named.lock().unwrap();
        for n in [1, 2, 3, 4] {
            named.push((ev(n), ada, "test-sub".to_string()));
        }
        // Another account's row with the same id, and another person.
        named.push((ev(5), ada, "someone-else".to_string()));
        named.push((ev(6), bea, "test-sub".to_string()));
    }
    let path = |p: u128| format!("/people/{}/events", Uuid::from_u128(p));

    let (status, body) = app.call(fake_claims(), bare("GET", &path(AZ_PERSON))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<String> = body["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        ids,
        [Uuid::from_u128(1), Uuid::from_u128(2)].map(|u| u.to_string())
    );
    assert_eq!(body["may_add"], false);
    assert_eq!(
        app.repo.asked_for.lock().unwrap().as_slice(),
        ["test-sub".to_string()]
    );

    // Someone else's person, a missing one, and an admin who is not the
    // owner: one 404, and the events are not read.
    let missing = app.call(fake_claims(), bare("GET", &path(0xdead))).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    let admins = app
        .call(another_admin(), bare("GET", &path(AZ_PERSON)))
        .await;
    assert_eq!(admins.0, StatusCode::NOT_FOUND, "{}", admins.1);
    assert_eq!(app.repo.asked_for.lock().unwrap().len(), 1);
}

/// Naming a person needs only sight of the event (a viewer names their
/// own people, for themself), and an event the caller can't see is a
/// missing event before any person is looked at.
#[tokio::test]
async fn a_person_is_named_only_on_an_event_the_caller_can_see() {
    let app = EventsApp::new();
    app.seed(1, "someone-else", Some(AZ_VIEW_PROJECT));
    app.seed(2, "someone-else", Some(AZ_FOREIGN_NODE));
    app.seed(3, "someone-else", None);

    // A viewer of its node.
    let (status, body) = app.call(fake_claims(), name_person(1, EV_MY_PERSON)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Hidden, private to someone else, missing: the event's own 404,
    // whoever the person is. The stub panics if the repo is reached.
    let gone = app.call(fake_claims(), event_get(EV_MISSING)).await;
    for event in [2, 3, EV_MISSING] {
        for person in [EV_MY_PERSON, EV_THEIR_PERSON] {
            assert_eq!(
                app.call(fake_claims(), name_person(event, person)).await,
                gone
            );
            assert_eq!(
                app.call(fake_claims(), unname_person(event, person)).await,
                gone
            );
        }
        // An admin too, on someone's private event.
        if event == 3 {
            assert_eq!(
                app.call(another_admin(), name_person(3, EV_MY_PERSON))
                    .await,
                gone
            );
        }
    }
    assert_eq!(app.repo.named.lock().unwrap().len(), 1);
}

/// One installation across several requests: the events stay.
struct EventsApp {
    state: AppState,
    repo: Arc<StubEventRepo>,
}

impl EventsApp {
    fn new() -> Self {
        let repo = Arc::new(StubEventRepo::default());
        let state = AppState {
            events: repo.clone(),
            ..test_state()
        };
        Self { state, repo }
    }

    async fn call(
        &self,
        claims: common::auth::AuthClaims,
        req: Request<Body>,
    ) -> (StatusCode, serde_json::Value) {
        let resp = Router::new()
            .nest("/events", crate::routes::events::router())
            .nest("/nodes", crate::routes::nodes::router())
            .nest("/people", crate::routes::people::router())
            .layer(axum::Extension(claims))
            .with_state(self.state.clone())
            .oneshot(req)
            .await
            .unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    /// An event put straight into the store: `owner` made it, on `node`.
    fn seed(&self, id: u128, owner: &str, node: Option<u128>) -> common::event::Event {
        let event = stored_event(
            Uuid::from_u128(id),
            owner,
            &common::event::EventInput {
                node_id: node.map(az_node),
                ..event_input("Seeded")
            },
        );
        self.repo.rows.lock().unwrap().push(event.clone());
        event
    }

    fn stored(&self, id: u128) -> Option<common::event::Event> {
        self.repo
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.id.0 == Uuid::from_u128(id))
            .cloned()
    }

    /// `PUT` of `event` with its title changed and its node set to `node`.
    async fn put(
        &self,
        claims: common::auth::AuthClaims,
        event: &common::event::Event,
        node: Option<u128>,
    ) -> (StatusCode, serde_json::Value) {
        self.call(
            claims,
            json_req(
                "PUT",
                &event_path(event.id.0.as_u128()),
                serde_json::json!({
                    "title": "Changed",
                    "on_day": "2026-12-24",
                    "node_id": node.map(Uuid::from_u128),
                    "expected_updated_at": event.updated_at,
                }),
            ),
        )
        .await
    }
}

fn event_input(title: &str) -> common::event::EventInput {
    common::event::EventInput {
        title: title.to_string(),
        on_day: common::when::ymd(2026, 12, 1).unwrap(),
        at_time: None,
        label: None,
        body: None,
        node_id: None,
    }
}

fn event_path(id: u128) -> String {
    format!("/events/{}", Uuid::from_u128(id))
}

fn event_get(id: u128) -> Request<Body> {
    Request::get(event_path(id)).body(Body::empty()).unwrap()
}

fn event_delete(id: u128) -> Request<Body> {
    Request::delete(event_path(id)).body(Body::empty()).unwrap()
}

const EV: u128 = 0xe7_0001;
const EV_MISSING: u128 = 0xe7_dead;

#[tokio::test]
async fn the_event_routes_are_registered() {
    let id = Uuid::from_u128(EV);
    assert_route_registered("GET", "/events?from=2026-12-01&to=2026-12-31").await;
    assert_route_registered("POST", "/events").await;
    for method in ["GET", "PUT", "DELETE"] {
        assert_route_registered(method, &format!("/events/{id}")).await;
    }
    for method in ["PUT", "DELETE"] {
        assert_route_registered(method, &format!("/events/{id}/people/{id}")).await;
    }
    assert_route_registered(
        "GET",
        &format!("/nodes/{}/events", az_node(AZ_MY_PROJECT).0),
    )
    .await;
    assert_route_registered("GET", &format!("/people/{}/events", Uuid::new_v4())).await;
}

/// SECURITY: an event on no node is its author's alone. To anyone else,
/// an admin included, every route answers exactly as for an id that
/// doesn't exist, and nothing is written.
#[tokio::test]
async fn a_private_event_reads_as_missing_to_everyone_but_its_author_an_admin_too() {
    let app = EventsApp::new();
    let mine = app.seed(EV, "test-sub", None);

    let (status, body) = app.call(fake_claims(), event_get(EV)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["may_edit"], true);
    assert_eq!(body["title"], "Seeded");

    for other in [a_stranger(), another_admin()] {
        let gone = app.call(other.clone(), event_get(EV_MISSING)).await;
        assert_eq!(gone.0, StatusCode::NOT_FOUND);
        assert_eq!(app.call(other.clone(), event_get(EV)).await, gone);
        assert_eq!(app.put(other.clone(), &mine, None).await, gone);
        assert_eq!(app.call(other.clone(), event_delete(EV)).await, gone);
        // Nor by putting it on a node of theirs.
        assert_eq!(app.put(other, &mine, Some(AZ_MY_PROJECT)).await, gone);
    }
    assert_eq!(app.stored(EV), Some(mine.clone()), "nothing was written");

    // Its author changes and deletes it.
    let (status, body) = app.put(fake_claims(), &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["title"], "Changed");
    let (status, _) = app.call(fake_claims(), event_delete(EV)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(app.stored(EV), None);
}

/// #460 (D4): "No debrief needed" is reached like the event itself. A
/// viewer marks it for themself alone; to anyone who can't see the event
/// it is the same 404 as a missing id, and nothing is written.
#[tokio::test]
async fn a_no_debrief_mark_is_reached_like_its_event() {
    let app = EventsApp::new();
    app.seed(1, "someone-else", Some(AZ_VIEW_PROJECT));
    app.seed(2, "someone-else", Some(AZ_FOREIGN_NODE));
    let mark = |id: u128, on: bool| {
        let path = format!("{}/no-debrief-needed", event_path(id));
        let req = if on {
            Request::put(path)
        } else {
            Request::delete(path)
        };
        req.body(Body::empty()).unwrap()
    };
    let (status, _) = app.call(fake_claims(), mark(1, true)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = app.call(fake_claims(), mark(1, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let gone = app.call(fake_claims(), mark(EV_MISSING, true)).await;
    assert_eq!(gone.0, StatusCode::NOT_FOUND);
    assert_eq!(app.call(fake_claims(), mark(2, true)).await, gone);
    assert_eq!(app.call(a_stranger(), mark(1, true)).await, gone);
    let marks = app.repo.marks.lock().unwrap().clone();
    assert_eq!(
        marks,
        vec![
            (
                common::id::EventId(Uuid::from_u128(1)),
                "test-sub".to_string(),
                true
            ),
            (
                common::id::EventId(Uuid::from_u128(1)),
                "test-sub".to_string(),
                false
            ),
        ],
        "the caller's own marks, and nothing for a hidden event"
    );
}

/// An event on a node follows the node, whoever made it: a viewer reads
/// it, an editor changes it, an admin too, and to someone with no grant
/// it is a missing id.
#[tokio::test]
async fn an_event_on_a_node_follows_the_nodes_rights_not_its_authors() {
    let app = EventsApp::new();
    let on_shared = app.seed(1, "someone-else", Some(AZ_SHARED_PROJECT));
    let on_viewed = app.seed(2, "someone-else", Some(AZ_VIEW_PROJECT));
    let on_foreign = app.seed(3, "someone-else", Some(AZ_FOREIGN_NODE));
    // The caller made this one, on a node they no longer hold a grant on.
    let my_old = app.seed(4, "test-sub", Some(AZ_FOREIGN_NODE));

    // An editor of its node: reads and changes someone else's event.
    let (status, body) = app.call(fake_claims(), event_get(1)).await;
    assert_eq!((status, &body["may_edit"]), (StatusCode::OK, &true.into()));
    let (status, body) = app
        .put(fake_claims(), &on_shared, Some(AZ_SHARED_PROJECT))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A viewer: reads, and is told plainly they may not write.
    let (status, body) = app.call(fake_claims(), event_get(2)).await;
    assert_eq!((status, &body["may_edit"]), (StatusCode::OK, &false.into()));
    let refused = app
        .put(fake_claims(), &on_viewed, Some(AZ_VIEW_PROJECT))
        .await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    assert_eq!(
        app.call(fake_claims(), event_delete(2)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(app.stored(2), Some(on_viewed));

    // No grant: a missing id, on every route. Being its author is no way in.
    let gone = app.call(fake_claims(), event_get(EV_MISSING)).await;
    for (id, event) in [(3, &on_foreign), (4, &my_old)] {
        assert_eq!(app.call(fake_claims(), event_get(id)).await, gone);
        assert_eq!(
            app.put(fake_claims(), event, Some(AZ_MY_PROJECT)).await,
            gone
        );
        assert_eq!(app.put(fake_claims(), event, None).await, gone);
        assert_eq!(app.call(fake_claims(), event_delete(id)).await, gone);
        assert_eq!(app.stored(id).as_ref(), Some(event));
    }

    // An admin reads every node, and so its events.
    let (status, body) = app.call(another_admin(), event_get(3)).await;
    assert_eq!((status, &body["may_edit"]), (StatusCode::OK, &true.into()));
}

/// A new event goes on a Project or an Area the caller edits, or on no
/// node. Rights come before the kind, and a bad field before both.
#[tokio::test]
async fn an_event_is_made_only_where_the_caller_edits_and_only_on_a_project_or_area() {
    let app = EventsApp::new();
    let post = |node: Option<u128>, title: &str| {
        json_req(
            "POST",
            "/events",
            serde_json::json!({
                "title": title, "on_day": "2026-12-01", "at_time": "14:30:59",
                "label": " milestone ", "node_id": node.map(Uuid::from_u128),
            }),
        )
    };

    for (node, kind) in [
        (None, None),
        (Some(AZ_MY_PROJECT), Some("project")),
        (Some(AZ_MY_AREA), Some("area")),
    ] {
        let (status, body) = app.call(fake_claims(), post(node, " Launch ")).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        // #453: the node's kind rides with its title, here and on a read.
        assert_eq!(body.get("node_kind").and_then(|k| k.as_str()), kind);
        let id = body["id"].as_str().unwrap().to_string();
        let (_, read) = app
            .call(
                fake_claims(),
                json_req("GET", &format!("/events/{id}"), serde_json::Value::Null),
            )
            .await;
        assert_eq!(read.get("node_kind").and_then(|k| k.as_str()), kind);
        assert_eq!(body["title"], "Launch");
        assert_eq!(body["at_time"], "14:30:00");
        assert_eq!(body["label"], "milestone");
        assert_eq!(body["owner_id"], "test-sub");
        assert_eq!(body["may_edit"], true);
    }
    let made = app.repo.rows.lock().unwrap().len();

    // The wrong kind, on a node the caller owns.
    let (status, body) = app
        .call(fake_claims(), post(Some(AZ_MY_ARTICLE), "x"))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], common::event::WRONG_KIND);

    // A node they only view, one they hold nothing on, and none at all:
    // one answer, and not the kind's.
    let viewed = app
        .call(fake_claims(), post(Some(AZ_VIEW_PROJECT), "x"))
        .await;
    assert_eq!(viewed.0, StatusCode::FORBIDDEN);
    let foreign = app
        .call(fake_claims(), post(Some(AZ_FOREIGN_NODE), "x"))
        .await;
    let missing = app.call(fake_claims(), post(Some(AZ_MISSING), "x")).await;
    assert_eq!(foreign.0, StatusCode::FORBIDDEN);
    assert_eq!(foreign, missing);

    // A field is refused before any node is looked at, in the same words.
    let own = app
        .call(fake_claims(), post(Some(AZ_MY_PROJECT), " "))
        .await;
    let theirs = app
        .call(fake_claims(), post(Some(AZ_FOREIGN_NODE), " "))
        .await;
    assert_eq!(own.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(own, theirs);

    assert_eq!(app.repo.rows.lock().unwrap().len(), made);
}

/// SECURITY: an editor of a shared node must not keep one of its events
/// after the share ends. The two ways out (onto a node of another
/// account, and off the node) are the owner's; a move inside the
/// owner's account is any editor's.
#[tokio::test]
async fn no_move_takes_an_event_out_of_a_shared_node_but_its_owners() {
    let app = EventsApp::new();
    // The caller's own event, on someone else's Project they edit.
    let shared = app.seed(EV, "test-sub", Some(AZ_SHARED_PROJECT));

    for (to, why) in [
        (Some(AZ_MY_PROJECT), common::event::NOT_YOURS_TO_MOVE),
        (
            Some(AZ_THIRD_PARTY_PROJECT),
            common::event::NOT_YOURS_TO_MOVE,
        ),
        (None, common::event::NOT_YOURS_TO_DETACH),
    ] {
        let (status, body) = app.put(fake_claims(), &shared, to).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{to:?}: {body}");
        assert_eq!(body["error"], why);
        assert_eq!(app.stored(EV), Some(shared.clone()), "{to:?}");
    }
    // A destination they can't edit is refused as any node write is,
    // before the move rule says anything.
    let (status, body) = app.put(fake_claims(), &shared, Some(AZ_VIEW_PROJECT)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_ne!(body["error"], common::event::NOT_YOURS_TO_MOVE);
    // The wrong kind of destination, which they own.
    let (status, _) = app.put(fake_claims(), &shared, Some(AZ_MY_ARTICLE)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(app.stored(EV), Some(shared.clone()));

    // An admin stands in for the node's owner for a move, and for
    // nobody as an event's author: taking it off its node is refused.
    let (status, body) = app.put(admin_claims(), &shared, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], common::event::NOT_YOURS_TO_DETACH);

    // Inside the owner's account: any editor of both.
    let (status, body) = app
        .put(fake_claims(), &shared, Some(AZ_OTHER_SHARED_PROJECT))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        app.stored(EV).unwrap().node_id,
        Some(az_node(AZ_OTHER_SHARED_PROJECT))
    );

    // The caller's own event on their own node comes off it, goes back
    // on, and goes onto someone else's node: all theirs to do.
    let own = app.seed(2, "test-sub", Some(AZ_MY_PROJECT));
    let (status, body) = app.put(fake_claims(), &own, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let private = app.stored(2).unwrap();
    assert_eq!(private.node_id, None);
    let (status, body) = app
        .put(fake_claims(), &private, Some(AZ_SHARED_PROJECT))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["node_title"].is_string());

    // Someone else's event on the caller's own node: the caller owns
    // the node and is not its author, so it does not become the
    // author's private event by the caller's hand.
    let theirs = app.seed(3, "someone-else", Some(AZ_MY_PROJECT));
    let (status, body) = app.put(fake_claims(), &theirs, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(app.stored(3), Some(theirs));
}

/// A save is checked against the version it was read at, and a missing
/// event is a 404.
#[tokio::test]
async fn an_event_saved_from_an_older_read_is_refused() {
    let app = EventsApp::new();
    let read = app.seed(EV, "test-sub", None);
    let (status, _) = app.put(fake_claims(), &read, None).await;
    assert_eq!(status, StatusCode::OK);
    // The same read again: the event has moved on.
    let (status, _) = app.put(fake_claims(), &read, None).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);

    let missing = common::event::Event {
        id: common::id::EventId(Uuid::from_u128(EV_MISSING)),
        ..read
    };
    let (status, _) = app.put(fake_claims(), &missing, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The calendar is asked for the caller in person, an admin too, and
/// only for a window of days in order and of bounded width.
#[tokio::test]
async fn the_event_list_is_the_callers_own_within_a_bounded_window() {
    let app = EventsApp::new();
    app.seed(1, "test-sub", None);
    app.seed(2, "someone-else", None);
    app.seed(3, "someone-else", Some(AZ_SHARED_PROJECT));
    app.seed(4, "someone-else", Some(AZ_FOREIGN_NODE));
    let list = |from: &str, to: &str| {
        Request::get(format!("/events?from={from}&to={to}"))
            .body(Body::empty())
            .unwrap()
    };

    let (status, body) = app
        .call(admin_claims(), list("2026-12-01", "2026-12-31"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<&str> = body["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            Uuid::from_u128(1).to_string(),
            Uuid::from_u128(3).to_string()
        ]
    );
    assert_eq!(
        *app.repo.asked_for.lock().unwrap(),
        ["test-sub"],
        "an admin's calendar is their own"
    );

    for (from, to) in [("2026-12-02", "2026-12-01"), ("2020-01-01", "2026-12-01")] {
        let (status, _) = app.call(fake_claims(), list(from, to)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{from}..{to}");
    }
    assert_eq!(app.repo.asked_for.lock().unwrap().len(), 1);
}

/// A node's events are read by whoever may view the node, and by nobody
/// else; each is marked with whether this reader may change it.
#[tokio::test]
async fn a_nodes_events_are_read_by_its_viewers_only() {
    let app = EventsApp::new();
    app.seed(1, "someone-else", Some(AZ_VIEW_PROJECT));
    app.seed(2, "someone-else", Some(AZ_SHARED_PROJECT));
    let of = |node: u128| {
        Request::get(format!("/nodes/{}/events", Uuid::from_u128(node)))
            .body(Body::empty())
            .unwrap()
    };

    let (status, body) = app.call(fake_claims(), of(AZ_VIEW_PROJECT)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["events"][0]["may_edit"], false);
    assert_eq!(body["may_add"], false);
    let (_, body) = app.call(fake_claims(), of(AZ_SHARED_PROJECT)).await;
    assert_eq!(body["events"][0]["may_edit"], true);
    assert_eq!(body["may_add"], true);
    let (_, body) = app.call(another_admin(), of(AZ_VIEW_PROJECT)).await;
    assert_eq!(body["events"][0]["may_edit"], true);
    assert_eq!(body["may_add"], true);
    // The caller's own Article: theirs to edit, and no place for events.
    let (_, body) = app.call(fake_claims(), of(AZ_MY_ARTICLE)).await;
    assert_eq!(body["may_add"], false);

    let asked = app.repo.asked_for.lock().unwrap().len();
    let foreign = app.call(a_stranger(), of(AZ_VIEW_PROJECT)).await;
    let missing = app.call(a_stranger(), of(AZ_MISSING)).await;
    assert_eq!(foreign.0, StatusCode::FORBIDDEN);
    assert_eq!(foreign, missing);
    assert_eq!(app.repo.asked_for.lock().unwrap().len(), asked);
}

/// A capture becomes an event (§9.1): on a node only where `POST
/// /events` would allow it, and with an event's own field rules.
#[tokio::test]
async fn a_capture_becomes_an_event_under_the_event_routes_own_rules() {
    let capture = Uuid::new_v4();
    let convert = |node: Option<u128>, title: &str| {
        convert_req(
            capture,
            serde_json::json!({
                "into": "event", "title": title, "on_day": "2026-12-01",
                "body": "  bring the forms  ",
                "node_id": node.map(Uuid::from_u128),
            }),
        )
    };
    for node in [None, Some(AZ_MY_PROJECT), Some(AZ_MY_AREA)] {
        let (status, body) = capture_call(fake_claims(), convert(node, " Dentist ")).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["into"], "event");
        assert_eq!(
            body["node_id"],
            serde_json::json!(node.map(Uuid::from_u128))
        );
    }
    // The stub panics if an unchecked node reaches the repo.
    let (status, _) = capture_call(fake_claims(), convert(Some(AZ_VIEW_PROJECT), "x")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = capture_call(fake_claims(), convert(Some(AZ_FOREIGN_NODE), "x")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = capture_call(fake_claims(), convert(Some(AZ_MY_ARTICLE), "x")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], common::event::WRONG_KIND);
    let (status, _) = capture_call(fake_claims(), convert(None, "two\nlines")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// S13 (#390): People, Companies, their links and the kept places are the
/// caller's own, read for `claims.sub` even for an admin; tasks and the
/// nodes of memberships keep the nodes' scope. A link is answered only
/// when both its ends are, and a kept place only for a drawn vertex.
#[tokio::test]
async fn the_graph_draws_the_callers_own_people_and_the_tasks_of_its_nodes() {
    for (claims, scope) in [(fake_claims(), Some("test-sub")), (admin_claims(), None)] {
        let sub = claims.sub.clone();
        let repo = Arc::new(StubGraphRepo::default());
        let state = AppState {
            graph: repo.clone(),
            ..test_state()
        };
        let app = || {
            Router::new()
                .nest("/graph", crate::routes::graph::router())
                .layer(axum::Extension(claims.clone()))
                .with_state(state.clone())
        };
        let resp = app()
            .oneshot(Request::get("/graph").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let data: common::graph::GraphData = serde_json::from_slice(&body).unwrap();

        let asked = repo.asked.lock().unwrap().clone();
        for (call, who) in &asked {
            let expected = match *call {
                "nodes" | "tasks" | "links.nodes" => scope.map(str::to_string),
                _ => Some(sub.clone()),
            };
            assert_eq!(who, &expected, "{call} was read for {who:?}");
        }
        assert_eq!(asked.len(), 7);

        let links: Vec<(common::graph::LinkKind, Uuid, Uuid)> =
            data.links.iter().map(|l| (l.kind, l.from, l.to)).collect();
        assert_eq!(
            links,
            vec![
                (
                    common::graph::LinkKind::Member,
                    Uuid::from_u128(GRAPH_PERSON),
                    Uuid::from_u128(GRAPH_NODE)
                ),
                (
                    common::graph::LinkKind::TaskOf,
                    Uuid::from_u128(GRAPH_TASK),
                    Uuid::from_u128(GRAPH_NODE)
                ),
            ]
        );
        assert_eq!(data.links[0].label.as_deref(), Some("Lead"));
        let kept: Vec<Uuid> = data.vertex_positions.iter().map(|p| p.id).collect();
        assert_eq!(kept, vec![Uuid::from_u128(GRAPH_PERSON)]);

        // The write is made for the caller, tasks under the nodes' scope.
        repo.asked.lock().unwrap().clear();
        let body = serde_json::json!({ "positions": [
            { "kind": "person", "id": Uuid::from_u128(GRAPH_PERSON), "x": 1.0, "y": 2.0 },
            { "kind": "task", "id": Uuid::from_u128(GRAPH_TASK), "x": 3.0, "y": 4.0 },
        ]});
        let resp = app()
            .oneshot(
                Request::put("/graph/vertex-positions")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            repo.asked.lock().unwrap().clone(),
            vec![
                ("save.owner", Some(sub.clone())),
                ("save.tasks", scope.map(str::to_string)),
            ]
        );
        assert_eq!(repo.saved.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn too_many_kept_places_at_once_are_refused_before_anything_is_written() {
    let repo = Arc::new(StubGraphRepo::default());
    let state = AppState {
        graph: repo.clone(),
        ..test_state()
    };
    let one = serde_json::json!({ "kind": "person", "id": Uuid::from_u128(1), "x": 0.0, "y": 0.0 });
    let body = serde_json::json!({ "positions": vec![one; 2001] });
    let resp = Router::new()
        .nest("/graph", crate::routes::graph::router())
        .layer(axum::Extension(fake_claims()))
        .with_state(state)
        .oneshot(
            Request::put("/graph/vertex-positions")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(repo.saved.lock().unwrap().is_empty());
}

// ── Typed text in a body, never a query string (2026-12-03) ──────────────────

/// What the people stub's `list` was asked: `(owner, q, limit)`. Tests run
/// at once, so each looks for its own search text.
static PEOPLE_LISTED: std::sync::Mutex<Vec<(String, Option<String>, i64)>> =
    std::sync::Mutex::new(Vec::new());
/// What the search stub was asked: `(q, subject)`.
static SEARCHED: std::sync::Mutex<Vec<(String, Option<String>)>> =
    std::sync::Mutex::new(Vec::new());

fn the_admin() -> common::auth::AuthClaims {
    common::auth::AuthClaims {
        sub: "the-admin".to_string(),
        ..admin_claims()
    }
}

/// SECURITY: the people search in a body is the GET's: the caller's own
/// registry for everyone, an admin included, with the same bounds.
#[tokio::test]
async fn the_posted_people_search_is_the_callers_own_registry() {
    let people = || crate::routes::people::router();
    let (status, body) = post_as(
        fake_claims(),
        "/people",
        people(),
        "/people/search",
        serde_json::json!({ "q": "typed-people-1", "limit": 9999 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = post_as(
        the_admin(),
        "/people",
        people(),
        "/people/search",
        serde_json::json!({ "q": "typed-people-2" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let asked = PEOPLE_LISTED.lock().unwrap().clone();
    assert!(
        asked.contains(&("test-sub".into(), Some("typed-people-1".into()), 500)),
        "limit clamped: {asked:?}"
    );
    assert!(
        asked.contains(&("the-admin".into(), Some("typed-people-2".into()), 100)),
        "an admin's own registry, never everyone's: {asked:?}"
    );
    let (status, _) = post_as(
        fake_claims(),
        "/people",
        people(),
        "/people/search",
        serde_json::json!({ "q": "a".repeat(201) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// SECURITY: the search in a body keeps the GET's scope: the caller's own
/// subject, and the admin's "everyone" only for an admin.
#[tokio::test]
async fn the_posted_search_keeps_the_callers_scope() {
    let search = |claims, q: &str| {
        post_as(
            claims,
            "/search",
            crate::routes::search::router(),
            "/search",
            serde_json::json!({ "q": q, "fuzzy": true, "page": 2 }),
        )
    };
    let (status, body) = search(fake_claims(), "typed-search-1").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = search(the_admin(), "typed-search-2").await;
    assert_eq!(status, StatusCode::OK);
    let asked = SEARCHED.lock().unwrap().clone();
    assert!(asked.contains(&("typed-search-1".into(), Some("test-sub".into()))));
    assert!(asked.contains(&("typed-search-2".into(), None)));
}

async fn lookup_posted(
    claims: common::auth::AuthClaims,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let (status, text) = post_as(
        claims,
        "/nodes",
        crate::routes::nodes::router(),
        "/nodes/lookup",
        body,
    )
    .await;
    (
        status,
        serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn the_posted_node_lookup_is_the_gets() {
    let (status, json) = lookup_posted(fake_claims(), serde_json::json!({ "q": "Phy" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json[0]["title"], "test-sub|Phy|8");
    let (_, json) = lookup_posted(
        fake_claims(),
        serde_json::json!({ "q": "Phy", "limit": 500 }),
    )
    .await;
    assert_eq!(json[0]["title"], "test-sub|Phy|20", "limit clamped");
    let (_, json) = lookup_posted(admin_claims(), serde_json::json!({ "q": "Phy" })).await;
    assert_eq!(json[0]["title"], "<admin>|Phy|8");
    let (_, json) = lookup_posted(
        fake_claims(),
        serde_json::json!({ "q": "Phy", "node_type": "project" }),
    )
    .await;
    assert_eq!(json[0]["node_type"], "project");
    let (status, _) = lookup_posted(
        fake_claims(),
        serde_json::json!({ "q": "Phy", "node_type": "resource" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "not a node kind");
    let (status, _) =
        lookup_posted(fake_claims(), serde_json::json!({ "q": "a".repeat(201) })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

async fn resolve_posted(body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let resp = claims_app("/nodes", crate::routes::nodes::router())
        .oneshot(post_json("/nodes/resolve-titles", body))
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    // A body axum refuses is answered in plain text.
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn the_posted_title_resolution_is_the_gets() {
    let (status, json) =
        resolve_posted(serde_json::json!({ "titles": ["Plan", "plan", "  ", "Not Visible"] }))
            .await;
    assert_eq!(status, StatusCode::OK);
    let obj = json.as_object().expect("a map");
    assert_eq!(obj.len(), 1, "{json}");
    assert!(obj.contains_key("plan"));
    let many: Vec<String> = (0..101).map(|i| format!("t{i}")).collect();
    let (status, _) = resolve_posted(serde_json::json!({ "titles": many })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = resolve_posted(serde_json::json!({ "titles": ["a".repeat(301)] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = resolve_posted(serde_json::json!({ "titles": "not a list" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, json) = resolve_posted(serde_json::json!({ "titles": [] })).await;
    assert_eq!((status, json), (StatusCode::OK, serde_json::json!({})));
}

/// The picker's search in a body: the same order of checks as the GET
/// (the text, then the task, then edit rights), and never widened.
#[tokio::test]
async fn the_posted_dependency_picker_is_the_gets() {
    let post = |claims, task: u128, q: &str| {
        dep_request(
            claims,
            "POST",
            format!("{}/candidates", dep_uri(task)),
            serde_json::json!({ "q": q }),
        )
    };
    assert_eq!(
        post(fake_claims(), AZ_MY_TASK, "re").await.0,
        StatusCode::OK
    );
    assert_eq!(
        post(admin_claims(), AZ_MY_TASK, "re").await.0,
        StatusCode::OK
    );
    assert_eq!(
        dep_request(
            fake_claims(),
            "POST",
            format!("{}/candidates", dep_uri(AZ_MY_TASK)),
            serde_json::json!({}),
        )
        .await
        .0,
        StatusCode::OK,
        "no search text lists the nearest tasks"
    );
    assert_eq!(
        post(fake_claims(), AZ_VIEW_TASK, "re").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(fake_claims(), AZ_FOREIGN_TASK, "re").await.0,
        StatusCode::NOT_FOUND
    );
    let long = "x".repeat(501);
    for (task, q) in [
        (AZ_MY_TASK, long.as_str()),
        (AZ_MY_TASK, "a\u{0}b"),
        (AZ_FOREIGN_TASK, "a\u{0}b"),
        (AZ_MISSING, "a\nb"),
    ] {
        assert_eq!(
            post(fake_claims(), task, q).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{task:#x}"
        );
    }
}

/// The notes feed in a body keeps the GET's scope: the caller's own, and
/// every owner's only for an admin, whose flags are still their own.
#[tokio::test]
async fn the_posted_notes_feed_keeps_the_callers_scope() {
    let feed = |claims| {
        post_as(
            claims,
            "/notes",
            crate::routes::notes::note_router(),
            "/notes/feed",
            serde_json::json!({ "q": "typed", "sort": "oldest", "page": 1 }),
        )
    };
    let (status, body) = feed(the_admin()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body[0]["body"], "scope=all reader=the-admin admin=true");
    let (_, body) = feed(fake_claims()).await;
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body[0]["body"],
        "scope=test-sub reader=test-sub admin=false"
    );
}

/// The old GETs are gone (2026-12-04): a search, lookup or filter is a
/// POST. A GET answers 405 and never reaches a repo, and `GET /people`
/// refuses a `q` rather than answering everyone to a stale tab's search.
#[tokio::test]
async fn no_typed_text_is_read_from_a_query_string() {
    let gone = [
        (
            "/search",
            crate::routes::search::router(),
            "/search?q=x".to_string(),
        ),
        (
            "/nodes",
            crate::routes::nodes::router(),
            "/nodes/lookup?q=x".to_string(),
        ),
        (
            "/nodes",
            crate::routes::nodes::router(),
            "/nodes/resolve-titles?titles=%5B%22x%22%5D".to_string(),
        ),
        (
            "/notes",
            crate::routes::notes::note_router(),
            "/notes/feed?q=x".to_string(),
        ),
        (
            "/tasks",
            crate::routes::tasks::task_router(),
            format!(
                "/tasks/{}/dependencies/candidates?q=x",
                Uuid::from_u128(AZ_MY_TASK)
            ),
        ),
    ];
    for (mount, router, uri) in gone {
        let resp = claims_app(mount, router)
            .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED, "{uri}");
    }
    let (status, _) = people_call("GET", "/people?q=typed-in-a-url", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        !PEOPLE_LISTED
            .lock()
            .unwrap()
            .iter()
            .any(|(_, q, _)| q.as_deref() == Some("typed-in-a-url")),
        "refused before the repo"
    );
    let (status, _) = people_call("GET", "/people?limit=5", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK, "the plain list stays");
}

// ── Usage counters (common::usage) ───────────────────────────────────────────

fn usage_app(claims: common::auth::AuthClaims) -> (Router, StubUsageRepo) {
    let repo = StubUsageRepo::default();
    let mut state = test_state();
    state.usage = Arc::new(repo.clone());
    let app = Router::new()
        .nest("/usage", crate::routes::usage::router())
        .nest("/admin/usage", crate::routes::usage::admin_router())
        .layer(axum::Extension(claims))
        .with_state(state);
    (app, repo)
}

#[tokio::test]
async fn usage_routes_registered() {
    assert_route_registered("POST", "/usage").await;
    assert_route_registered("GET", "/admin/usage").await;
}

#[tokio::test]
async fn a_usage_batch_is_stored_folded_and_without_its_sender() {
    let (app, repo) = usage_app(fake_claims());
    let body = serde_json::json!({
        "events": [
            {"name": "page:node", "count": 2},
            {"name": "page:node", "count": 1},
            {"name": "page:a_page_from_a_newer_release", "count": 5},
            {"name": "action:note_added", "count": 1}
        ],
        "paths": [{"from": "my_day", "to": "node", "count": 1}]
    });
    let (status, _) = admin_call(&app, "POST", "/usage", &body.to_string()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let recorded = repo.recorded.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1);
    use common::usage::{Action, Event, Page};
    assert_eq!(
        recorded[0].events,
        vec![
            (Event::Visit(Page::Node), 3),
            (Event::Did(Action::NoteAdded), 1)
        ]
    );
    assert_eq!(recorded[0].paths, vec![(Page::MyDay, Page::Node, 1)]);
}

#[tokio::test]
async fn a_usage_batch_of_nothing_known_writes_nothing() {
    let (app, repo) = usage_app(fake_claims());
    let body = r#"{"events":[{"name":"my secret title","count":1}]}"#;
    let (status, _) = admin_call(&app, "POST", "/usage", body).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(repo.recorded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_usage_batch_over_the_size_cap_is_refused() {
    let (app, repo) = usage_app(fake_claims());
    let name = "x".repeat(common::usage::MAX_BODY_BYTES);
    let body = format!(r#"{{"events":[{{"name":"{name}","count":1}}]}}"#);
    let (status, _) = admin_call(&app, "POST", "/usage", &body).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(repo.recorded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn only_an_admin_reads_the_usage_report() {
    let (app, _) = usage_app(fake_claims());
    let (status, _) = admin_call(&app, "GET", "/admin/usage", "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (app, _) = usage_app(admin_claims());
    let (status, body) = admin_call(&app, "GET", "/admin/usage?days=100000", "").await;
    assert_eq!(status, StatusCode::OK);
    let report: common::usage::UsageReport = serde_json::from_str(&body).unwrap();
    assert_eq!(report.days, common::usage::KEPT_DAYS);
}

// ── Personal API tokens (#412) ───────────────────────────────────────────────

const TOKEN_A: &str = "et_pat_00000000000000000000000000000000000000000000000000000000000000aa";

/// The full router with one token store, and a call made with `bearer`.
async fn token_call(
    repo: &StubTokenRepo,
    method: &str,
    uri: &str,
    bearer: &str,
) -> (StatusCode, String) {
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    token_call_on(state, method, uri, bearer).await
}

async fn token_call_on(
    state: AppState,
    method: &str,
    uri: &str,
    bearer: &str,
) -> (StatusCode, String) {
    token_call_with(state, method, uri, bearer, "{}").await
}

async fn token_call_with(
    state: AppState,
    method: &str,
    uri: &str,
    bearer: &str,
    body: &str,
) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-forwarded-for", "127.0.0.1")
        .header("authorization", format!("Bearer {bearer}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = build_router(state).unwrap().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

fn a_day_from_now() -> Timestamp {
    Timestamp::now() + common::when::Duration::days(1)
}

#[tokio::test]
async fn a_token_reaches_the_routes_of_its_scope_and_is_seen_using_them() {
    let repo = StubTokenRepo::default();
    let id = repo.add("token-owner", TOKEN_A, a_day_from_now(), false);
    let node = Uuid::new_v4();
    for (m, uri) in [
        ("GET", format!("/nodes/{node}")),
        ("GET", "/nodes".to_string()),
        ("GET", format!("/nodes/{node}/notes")),
        ("GET", format!("/nodes/{node}/tasks")),
        ("GET", format!("/nodes/{node}/edges")),
        ("POST", "/search".to_string()),
        ("GET", "/graph".to_string()),
    ] {
        let (status, body) = token_call(&repo, m, &uri, TOKEN_A).await;
        // Past the gate: whatever the route itself answers (its own rights
        // check may still refuse), it is not the token's refusal.
        assert!(
            status != StatusCode::UNAUTHORIZED && !body.contains("token's scopes"),
            "{m} {uri} must be open to the token (got {status}: {body})"
        );
    }
    let touched = repo.touched.lock().unwrap().clone();
    assert!(touched.iter().all(|(t, _, _)| *t == id));
    assert!(
        touched
            .iter()
            .any(|(_, route, _)| route == "GET /nodes/{id}")
    );
}

#[tokio::test]
async fn a_token_is_refused_everywhere_its_scopes_do_not_name() {
    let repo = StubTokenRepo::default();
    repo.add(ADMIN_SUB_FOR_TOKENS, TOKEN_A, a_day_from_now(), false);
    let id = Uuid::new_v4();
    for (m, uri) in [
        ("PUT", format!("/nodes/{id}")),
        ("DELETE", format!("/nodes/{id}")),
        ("POST", "/nodes".to_string()),
        ("POST", format!("/nodes/{id}/notes")),
        ("GET", "/export".to_string()),
        ("GET", format!("/nodes/{id}/export")),
        ("GET", "/people".to_string()),
        ("GET", "/companies".to_string()),
        ("GET", "/events?from=2026-01-01&to=2026-01-31".to_string()),
        ("GET", format!("/attachments/{id}/download")),
        ("GET", "/webhooks".to_string()),
        ("GET", format!("/nodes/{id}/permissions")),
        ("GET", "/admin/users".to_string()),
        ("GET", "/admin/usage".to_string()),
        ("GET", "/metrics".to_string()),
        ("GET", "/auth/me".to_string()),
        ("GET", "/tokens".to_string()),
        ("POST", "/tokens".to_string()),
        ("POST", "/tokens/revoke-all".to_string()),
        ("POST", "/usage".to_string()),
    ] {
        let (status, _) = token_call(&repo, m, &uri, TOKEN_A).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{m} {uri} must be closed to a token"
        );
    }
}

#[tokio::test]
async fn a_bad_token_is_a_401_that_says_why_and_never_falls_back() {
    let repo = StubTokenRepo::default();
    let expired = "et_pat_00000000000000000000000000000000000000000000000000000000000000bb";
    let revoked = "et_pat_00000000000000000000000000000000000000000000000000000000000000cc";
    repo.add(
        "o",
        expired,
        Timestamp::now() - common::when::Duration::days(1),
        false,
    );
    repo.add("o", revoked, a_day_from_now(), true);
    for (value, code) in [
        ("et_pat_short", "token_invalid"),
        (
            "et_pat_00000000000000000000000000000000000000000000000000000000000000dd",
            "token_invalid",
        ),
        (expired, "token_expired"),
        (revoked, "token_revoked"),
    ] {
        // With no OIDC configured, a fallback to the session would be a 500.
        let (status, body) = token_call(&repo, "GET", "/nodes", value).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
        assert!(body.contains(code), "{value}: {body}");
        assert!(!body.contains(value), "the answer never repeats the secret");
    }
}

/// The admin's subject, for a token: what matters is the claims it gets.
const ADMIN_SUB_FOR_TOKENS: &str = "f1eb2590-0091-70e4-d9b3-24e4a23d24d1";

fn token_routes_app(repo: &StubTokenRepo, claims: common::auth::AuthClaims) -> Router {
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    Router::new()
        .nest("/tokens", crate::routes::api_tokens::router())
        .layer(axum::Extension(claims))
        .with_state(state)
}

#[tokio::test]
async fn a_token_is_made_and_its_secret_answered_once() {
    let repo = StubTokenRepo::default();
    let app = token_routes_app(&repo, fake_claims());
    let (status, body) = admin_call(
        &app,
        "POST",
        "/tokens",
        r#"{"name":" Assistant ","scopes":["nodes:read"],"days":30}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let made: common::api_token::CreatedToken = serde_json::from_str(&body).unwrap();
    assert!(common::api_token::well_formed(&made.secret));
    assert_eq!(made.token.name, "Assistant");
    assert!(
        made.secret
            .starts_with(made.token.prefix.trim_end_matches('\u{2026}'))
    );
    // Stored: the hash of the secret, never the secret.
    assert_eq!(
        repo.rows.lock().unwrap()[0].1,
        crate::auth::api_token::hash(&made.secret)
    );
    let (_, list) = admin_call(&app, "GET", "/tokens", "").await;
    assert!(
        !list.contains(&made.secret[7..]),
        "the list never holds the secret"
    );
    let (_, one) = admin_call(&app, "GET", &format!("/tokens/{}", made.token.id), "").await;
    assert!(!one.contains(&made.secret[7..]));

    for bad in [
        r#"{"name":"x","scopes":["nodes:read"],"days":365}"#,
        r#"{"name":"","scopes":["nodes:read"],"days":30}"#,
        r#"{"name":"x","scopes":[],"days":30}"#,
    ] {
        let (status, _) = admin_call(&app, "POST", "/tokens", bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let (status, _) = admin_call(
        &app,
        "POST",
        "/tokens",
        r#"{"name":"x","scopes":["nodes:delete"],"days":30}"#,
    )
    .await;
    assert!(status.is_client_error(), "an unknown scope is refused");
}

#[tokio::test]
async fn tokens_are_their_owners_alone_and_deleted_only_once_revoked() {
    let repo = StubTokenRepo::default();
    let mine = repo.add(&fake_claims().sub, TOKEN_A, a_day_from_now(), false);
    let theirs = repo.add(
        "someone-else",
        "et_pat_00000000000000000000000000000000000000000000000000000000000000ee",
        a_day_from_now(),
        false,
    );
    let app = token_routes_app(&repo, fake_claims());
    let admin = token_routes_app(&repo, admin_claims());
    for app in [&app, &admin] {
        for (m, uri) in [
            ("GET", format!("/tokens/{theirs}")),
            ("POST", format!("/tokens/{theirs}/revoke")),
            ("DELETE", format!("/tokens/{theirs}")),
        ] {
            let (status, _) = admin_call(app, m, &uri, "").await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{m} {uri}: no admin bypass");
        }
    }
    let (status, _) = admin_call(&app, "DELETE", &format!("/tokens/{mine}"), "").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "revoke first");
    let (status, body) = admin_call(&app, "POST", &format!("/tokens/{mine}/revoke"), "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"revoked\""));
    let (status, _) = admin_call(&app, "DELETE", &format!("/tokens/{mine}"), "").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = admin_call(&admin, "POST", "/tokens/revoke-all", "").await;
    assert!(
        body.contains("\"revoked\":0"),
        "the admin has none; theirs untouched: {body}"
    );
    assert!(
        repo.rows
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.0.revoked_at.is_none())
    );
}

#[tokio::test]
async fn the_token_routes_refuse_a_call_made_with_a_token() {
    let repo = StubTokenRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    let app = Router::new()
        .nest("/tokens", crate::routes::api_tokens::router())
        .layer(axum::Extension(crate::auth::api_token::TokenCaller {
            id: Uuid::new_v4(),
            name: "t".into(),
            scopes: vec![],
        }))
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    for (m, uri) in [("GET", "/tokens"), ("POST", "/tokens/revoke-all")] {
        let (status, _) = admin_call(&app, m, uri, "").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn a_suspended_accounts_tokens_stop_at_once() {
    let repo = StubTokenRepo::default();
    repo.add("held", TOKEN_A, a_day_from_now(), false);
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    state.suspended.insert("held").await;
    let (status, _) = token_call_on(state, "GET", "/nodes", TOKEN_A).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

// ── notes:write (#412, stage 2) ──────────────────────────────────────────────

/// Notes that remember what each create was marked with.
#[derive(Default, Clone)]
struct RecordingNoteRepo {
    made: Arc<std::sync::Mutex<Vec<Option<common::note::ViaToken>>>>,
    /// Each correction (#520): who, the words, the version, the mark.
    corrected: Arc<std::sync::Mutex<Vec<Correction>>>,
    /// Each token's delete: who, the note, the version.
    deleted: Arc<std::sync::Mutex<Vec<Deletion>>>,
    /// Each delete by a session's route path.
    deleted_in_app: Arc<std::sync::Mutex<Vec<common::id::NoteId>>>,
    /// What each delete was told to write in History: who, and whether
    /// with a token.
    logged: Arc<std::sync::Mutex<Vec<(String, bool)>>>,
}

impl RecordingNoteRepo {
    fn log(&self, log: &crate::repo::activity::ActivityActor) {
        self.logged.lock().unwrap().push((
            log.subject_id.clone(),
            common::activity::made_with_token(&log.metadata),
        ));
    }
}

type Deletion = (String, bool, common::id::NoteId, Timestamp);
type Correction = (String, bool, String, Timestamp, common::note::ViaToken);

/// A note the recording repo says changed since it was read.
const STALE_NOTE: u128 = 0x520_0001;
/// One it says the caller may not change (hidden, not theirs, missing).
const NOT_THEIRS_NOTE: u128 = 0x520_0002;

fn a_note(node: NodeId, owner: &str, via: Option<&common::note::ViaToken>) -> Note {
    Note {
        id: common::id::NoteId(Uuid::new_v4()),
        node_id: node,
        owner_id: owner.to_string(),
        body: "added".to_string(),
        color: "default".to_string(),
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
        edited_at: None,
        dated_at: None,
        via_token: via.is_some(),
        via_token_name: via.map(|v| v.name.clone()),
    }
}

#[async_trait]
impl NoteRepo for RecordingNoteRepo {
    async fn create(
        &self,
        _: NodeId,
        _: &str,
        _: CreateNoteRequest,
    ) -> Result<Note, EmberTroveError> {
        panic!("the routes create through create_via")
    }
    async fn create_via(
        &self,
        node: NodeId,
        owner: &str,
        _: CreateNoteRequest,
        via: Option<&common::note::ViaToken>,
    ) -> Result<Note, EmberTroveError> {
        self.made.lock().unwrap().push(via.cloned());
        Ok(a_note(node, owner, via))
    }
    async fn update(
        &self,
        _: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        _: common::note::UpdateNoteRequest,
    ) -> Result<Note, EmberTroveError> {
        panic!("a token's edit goes through correct, never update")
    }
    async fn correct(
        &self,
        id: common::id::NoteId,
        actor: crate::repo::note::NoteActor<'_>,
        body: &str,
        dated_at: Option<Option<Timestamp>>,
        expected: Timestamp,
        via: &common::note::ViaToken,
    ) -> Result<Note, EmberTroveError> {
        match id.0.as_u128() {
            STALE_NOTE => {
                return Err(EmberTroveError::PreconditionFailed(
                    common::api_token::NOTE_CHANGED.to_string(),
                ));
            }
            NOT_THEIRS_NOTE => return Err(EmberTroveError::NotFound("note not found".into())),
            _ => {}
        }
        self.corrected.lock().unwrap().push((
            actor.subject.to_string(),
            actor.admin,
            body.to_string(),
            expected,
            via.clone(),
        ));
        let mut note = a_note(NodeId(Uuid::nil()), actor.subject, Some(via));
        note.id = id;
        note.body = body.to_string();
        note.dated_at = dated_at.flatten();
        Ok(note)
    }
    async fn delete(
        &self,
        id: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        log: &crate::repo::activity::ActivityActor,
    ) -> Result<(), EmberTroveError> {
        self.deleted_in_app.lock().unwrap().push(id);
        self.log(log);
        Ok(())
    }
    async fn delete_at(
        &self,
        id: common::id::NoteId,
        actor: crate::repo::note::NoteActor<'_>,
        expected: Timestamp,
        log: &crate::repo::activity::ActivityActor,
    ) -> Result<(), EmberTroveError> {
        match id.0.as_u128() {
            STALE_NOTE => {
                return Err(EmberTroveError::PreconditionFailed(
                    common::api_token::NOTE_CHANGED.to_string(),
                ));
            }
            NOT_THEIRS_NOTE => return Err(EmberTroveError::NotFound("note not found".into())),
            _ => {}
        }
        self.log(log);
        self.deleted
            .lock()
            .unwrap()
            .push((actor.subject.to_string(), actor.admin, id, expected));
        Ok(())
    }
    async fn restore(
        &self,
        _: common::id::NoteId,
        _: crate::repo::note::NoteActor<'_>,
        _: &crate::repo::activity::ActivityActor,
    ) -> Result<Note, EmberTroveError> {
        panic!("a token never reaches a note's restore")
    }
    async fn purge_deleted_before(&self, _: Timestamp) -> Result<u64, EmberTroveError> {
        Ok(0)
    }
    async fn list_for_node(
        &self,
        node: NodeId,
        _: crate::repo::note::NoteActor<'_>,
    ) -> Result<Vec<common::note::ReaderNote>, EmberTroveError> {
        let via = common::note::ViaToken {
            id: Uuid::new_v4(),
            name: "Muse".into(),
        };
        Ok(["test-sub", "someone-else"]
            .into_iter()
            .map(|owner| common::note::ReaderNote {
                note: a_note(node, owner, Some(&via)),
                may_edit: false,
                may_remove: false,
                mentions: Vec::new(),
            })
            .collect())
    }
    async fn feed(
        &self,
        _: Option<&str>,
        _: crate::repo::note::NoteActor<'_>,
        _: &crate::repo::note::NoteFeedFilter,
    ) -> Result<Vec<FeedNote>, EmberTroveError> {
        Ok(Vec::new())
    }
    async fn list_all(&self) -> Result<Vec<Note>, EmberTroveError> {
        Ok(Vec::new())
    }
    async fn trash(
        &self,
        reader: crate::repo::note::NoteActor<'_>,
    ) -> Result<common::note::NoteTrash, EmberTroveError> {
        let _ = reader;
        panic!("a token never reads the trash")
    }
}

#[tokio::test]
async fn a_notes_write_token_adds_notes_that_carry_its_mark_and_nothing_more() {
    use common::api_token::Scope;
    let tokens = StubTokenRepo::default();
    let id = tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NotesWrite],
    );
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens.clone());
    state.notes = Arc::new(notes.clone());
    let edit = az_node(AZ_EDIT_NODE).0;
    let body = r#"{"body":"from the agent"}"#;

    let (status, answer) = token_call_with(
        state.clone(),
        "POST",
        &format!("/nodes/{edit}/notes"),
        TOKEN_A,
        body,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let (status, _) = token_call_with(
        state.clone(),
        "POST",
        "/notes",
        TOKEN_A,
        &format!(r#"{{"node_id":"{edit}","body":"from the agent"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let made = notes.made.lock().unwrap().clone();
    assert_eq!(made.len(), 2);
    for via in &made {
        let via = via.as_ref().expect("marked with the token");
        assert_eq!((via.id, via.name.as_str()), (id, "stub"));
    }
    let saved: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(saved["via_token"], true);

    // Its owner's rights still decide: a node they only view is refused,
    // and the repo is never asked.
    let view = az_node(AZ_VIEW_NODE).0;
    let (status, _) = token_call_with(
        state.clone(),
        "POST",
        &format!("/nodes/{view}/notes"),
        TOKEN_A,
        body,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(notes.made.lock().unwrap().len(), 2);

    // It changes no note (the repo panics if reached).
    let note = Uuid::new_v4();
    for (m, uri) in [
        ("PATCH", format!("/notes/{note}")),
        ("DELETE", format!("/notes/{note}")),
        ("POST", format!("/notes/{note}/restore")),
    ] {
        let (status, answer) = token_call_with(state.clone(), m, &uri, TOKEN_A, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}");
        assert!(answer.contains("token's scopes"), "{m} {uri}: {answer}");
    }
}

// ── notes:edit (#520) ────────────────────────────────────────────────────────

/// `notes:edit` corrects a note's words at the version read, marked with
/// the editing token, and opens nothing else. What it may correct is the
/// repo's rule (pg test `a_token_corrects_its_owners_notes_…`).
#[tokio::test]
async fn a_notes_edit_token_corrects_a_note_at_its_version_and_nothing_more() {
    use common::api_token::Scope;
    let tokens = StubTokenRepo::default();
    let id = tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NotesEdit],
    );
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens.clone());
    state.notes = Arc::new(notes.clone());
    let note = Uuid::new_v4();
    let uri = format!("/notes/{note}");
    let version = "2026-12-21T10:00:00.123456Z";

    // Refused from the request alone: no version, or a colour. The repo
    // is not asked, even for a note that would read as missing.
    for (target, body, word) in [
        (
            uri.clone(),
            r#"{"body":"fixed"}"#.to_string(),
            "expected_updated_at",
        ),
        (
            uri.clone(),
            format!(r#"{{"body":"fixed","color":"rose","expected_updated_at":"{version}"}}"#),
            "colour",
        ),
        (
            format!("/notes/{}", Uuid::from_u128(NOT_THEIRS_NOTE)),
            r#"{"body":"fixed"}"#.to_string(),
            "expected_updated_at",
        ),
    ] {
        let (status, answer) =
            token_call_with(state.clone(), "PATCH", &target, TOKEN_A, &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(answer.contains(word), "{answer}");
    }
    assert!(notes.corrected.lock().unwrap().is_empty());

    // An empty text is refused as a session's is.
    let (status, _) = token_call_with(
        state.clone(),
        "PATCH",
        &uri,
        TOKEN_A,
        &format!(r#"{{"body":"","expected_updated_at":"{version}"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(notes.corrected.lock().unwrap().is_empty());

    let good = format!(r#"{{"body":"fixed","expected_updated_at":"{version}"}}"#);
    let (status, answer) = token_call_with(state.clone(), "PATCH", &uri, TOKEN_A, &good).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let corrected = notes.corrected.lock().unwrap().clone();
    assert_eq!(corrected.len(), 1);
    let (subject, admin, body, expected, via) = &corrected[0];
    assert_eq!(
        (subject.as_str(), *admin, body.as_str()),
        ("test-sub", false, "fixed")
    );
    assert_eq!(expected.rfc3339(), version);
    assert_eq!((via.id, via.name.as_str()), (id, "stub"));
    let saved: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(saved["via_token"], true);
    assert_eq!(saved["body"], "fixed");

    // A changed note is a 412 that says what to do; one the caller may
    // not correct is the missing note.
    let (status, answer) = token_call_with(
        state.clone(),
        "PATCH",
        &format!("/notes/{}", Uuid::from_u128(STALE_NOTE)),
        TOKEN_A,
        &good,
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    assert!(answer.contains("read it again"), "{answer}");
    let (status, _) = token_call_with(
        state.clone(),
        "PATCH",
        &format!("/notes/{}", Uuid::from_u128(NOT_THEIRS_NOTE)),
        TOKEN_A,
        &good,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // It adds, deletes and restores nothing, and reads nothing.
    let node = az_node(AZ_EDIT_NODE).0;
    for (m, target) in [
        ("POST", format!("/nodes/{node}/notes")),
        ("POST", "/notes".to_string()),
        ("DELETE", uri.clone()),
        ("POST", format!("{uri}/restore")),
        ("GET", format!("/nodes/{node}/notes")),
    ] {
        let (status, answer) = token_call_with(state.clone(), m, &target, TOKEN_A, &good).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {target}");
        assert!(answer.contains("token's scopes"), "{m} {target}: {answer}");
    }
    assert_eq!(notes.corrected.lock().unwrap().len(), 1);

    // No other scope opens the edit.
    for scope in Scope::ALL.iter().filter(|s| **s != Scope::NotesEdit) {
        let other = StubTokenRepo::default();
        other.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &[*scope]);
        let mut state = state.clone();
        state.api_tokens = Arc::new(other);
        let (status, _) = token_call_with(state, "PATCH", &uri, TOKEN_A, &good).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{scope:?}");
    }
    assert_eq!(notes.corrected.lock().unwrap().len(), 1);
}

/// A note's date is checked before anything is written, on both creates
/// and on an edit; with a token as in the app.
#[tokio::test]
async fn a_notes_date_is_refused_when_it_is_in_the_future() {
    use common::api_token::Scope;
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.notes = Arc::new(notes.clone());
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NotesWrite, Scope::NotesEdit],
    );
    state.api_tokens = Arc::new(tokens);
    let app = Router::new()
        .nest(
            "/nodes/{node_id}/notes",
            crate::routes::notes::node_note_router(),
        )
        .nest("/notes", crate::routes::notes::note_router())
        .layer(axum::Extension(fake_claims()))
        .with_state(state.clone());
    let edit = az_node(AZ_EDIT_NODE).0;
    let on_node = format!("/nodes/{edit}/notes");
    let one = format!("/notes/{}", Uuid::new_v4());
    let ahead = (Timestamp::now() + common::when::Duration::days(2)).rfc3339();
    let past = (Timestamp::now() - common::when::Duration::days(2)).rfc3339();
    let body = |at: &str| format!(r#"{{"body":"x","node_id":"{edit}","dated_at":"{at}"}}"#);
    // The recording repo panics on an edit that gets past the check.
    for (method, target) in [
        ("POST", on_node.as_str()),
        ("POST", "/notes"),
        ("PATCH", one.as_str()),
    ] {
        let (status, answer) = admin_call(&app, method, target, &body(&ahead)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(answer.contains("future"), "{method} {target}: {answer}");
    }
    assert!(notes.made.lock().unwrap().is_empty());
    let (status, answer) = admin_call(&app, "POST", &on_node, &body(&past)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let (status, _) = token_call_with(state.clone(), "POST", &on_node, TOKEN_A, &body(&past)).await;
    assert_eq!(status, StatusCode::CREATED);
    // And a token's edit carries a date under the same rule.
    let sent = |date: &str| {
        format!(r#"{{"body":"x","dated_at":"{date}","expected_updated_at":"{past}"}}"#)
    };
    let (status, answer) =
        token_call_with(state.clone(), "PATCH", &one, TOKEN_A, &sent(&ahead)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(notes.corrected.lock().unwrap().is_empty());
    let (status, answer) = token_call_with(state, "PATCH", &one, TOKEN_A, &sent(&past)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let saved: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(saved["dated_at"], past);
}

// ── notes:delete ─────────────────────────────────────────────────────────────

/// `notes:delete` deletes a note at the version read and opens nothing
/// else. What it may delete is the repo's rule (pg test
/// `a_token_deletes_the_notes_its_owner_may_…`).
#[tokio::test]
async fn a_notes_delete_token_deletes_a_note_at_its_version_and_nothing_more() {
    use common::api_token::Scope;
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NotesDelete],
    );
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    state.notes = Arc::new(notes.clone());
    let note = Uuid::new_v4();
    let uri = format!("/notes/{note}");
    let version = "2026-12-21T10:00:00.123456Z";
    let at = |id: Uuid| format!("/notes/{id}?expected_updated_at={version}");
    let not_theirs = Uuid::from_u128(NOT_THEIRS_NOTE);

    // No version: refused from the request alone, the same for a note that
    // would read as missing.
    for target in [uri.clone(), format!("/notes/{not_theirs}")] {
        let (status, answer) = token_call_with(state.clone(), "DELETE", &target, TOKEN_A, "").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(answer.contains("expected_updated_at"), "{answer}");
    }
    // One that is no instant deletes nothing either.
    let (status, _) = token_call_with(
        state.clone(),
        "DELETE",
        &format!("{uri}?expected_updated_at=yesterday"),
        TOKEN_A,
        "",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(notes.deleted.lock().unwrap().is_empty());

    let (status, answer) = token_call_with(state.clone(), "DELETE", &at(note), TOKEN_A, "").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    {
        let deleted = notes.deleted.lock().unwrap();
        assert_eq!(deleted.len(), 1);
        let (subject, admin, id, expected) = &deleted[0];
        assert_eq!((subject.as_str(), *admin, id.0), ("test-sub", false, note));
        assert_eq!(expected.rfc3339(), version);
    }

    let (status, answer) = token_call_with(
        state.clone(),
        "DELETE",
        &at(Uuid::from_u128(STALE_NOTE)),
        TOKEN_A,
        "",
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    assert!(answer.contains("read it again"), "{answer}");
    let (status, _) = token_call_with(state.clone(), "DELETE", &at(not_theirs), TOKEN_A, "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // It adds, changes, restores and reads nothing.
    let node = az_node(AZ_EDIT_NODE).0;
    let body = format!(r#"{{"body":"x","expected_updated_at":"{version}"}}"#);
    for (m, target) in [
        ("POST", format!("/nodes/{node}/notes")),
        ("POST", "/notes".to_string()),
        ("PATCH", uri.clone()),
        ("POST", format!("{uri}/restore")),
        ("GET", format!("/nodes/{node}/notes")),
        ("DELETE", format!("/nodes/{node}")),
    ] {
        let (status, answer) = token_call_with(state.clone(), m, &target, TOKEN_A, &body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {target}");
        assert!(answer.contains("token's scopes"), "{m} {target}: {answer}");
    }

    // No other scope opens the delete.
    for scope in Scope::ALL.iter().filter(|s| **s != Scope::NotesDelete) {
        let other = StubTokenRepo::default();
        other.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &[*scope]);
        let mut state = state.clone();
        state.api_tokens = Arc::new(other);
        let (status, _) = token_call_with(state, "DELETE", &at(note), TOKEN_A, "").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{scope:?}");
    }
    assert_eq!(notes.deleted.lock().unwrap().len(), 1);
    // A token never takes the session's path, which reads no version.
    assert!(notes.deleted_in_app.lock().unwrap().is_empty());
    // History is told that a token did it.
    assert_eq!(
        *notes.logged.lock().unwrap(),
        [("test-sub".to_string(), true)]
    );
}

/// The trash page reads the caller's own trash, an admin's too, and no
/// token reads it (the recording repo panics if one gets there).
#[tokio::test]
async fn the_note_trash_is_the_callers_own_and_closed_to_tokens() {
    for (claims, says) in [
        (fake_claims(), "reader=test-sub admin=false"),
        (the_admin(), "reader=the-admin admin=true"),
    ] {
        let app = Router::new()
            .nest("/notes", crate::routes::notes::note_router())
            .layer(axum::Extension(claims))
            .with_state(test_state());
        let (status, body) = admin_call(&app, "GET", "/notes/trash", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["notes"][0]["body"], says);
        assert_eq!(body["notes"][0]["node_title"], "Journal");
        assert!(body["notes"][0].get("via_token_name").is_none());
    }

    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        common::api_token::Scope::ALL.as_ref(),
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    state.notes = Arc::new(RecordingNoteRepo::default());
    let (status, _) = token_call_on(state, "GET", "/notes/trash", TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_read_only_token_adds_no_note() {
    let tokens = StubTokenRepo::default();
    tokens.add("test-sub", TOKEN_A, a_day_from_now(), false);
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    state.notes = Arc::new(notes.clone());
    let edit = az_node(AZ_EDIT_NODE).0;
    let (status, answer) = token_call_with(
        state,
        "POST",
        &format!("/nodes/{edit}/notes"),
        TOKEN_A,
        r#"{"body":"x"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(answer.contains("token's scopes"));
    assert!(notes.made.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_note_typed_in_the_app_is_never_marked_whatever_its_body_says() {
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.notes = Arc::new(notes.clone());
    let app = Router::new()
        .nest(
            "/nodes/{node_id}/notes",
            crate::routes::notes::node_note_router(),
        )
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    let edit = az_node(AZ_EDIT_NODE).0;
    let (status, answer) = admin_call(
        &app,
        "POST",
        &format!("/nodes/{edit}/notes"),
        r#"{"body":"x","via_token":true,"via_token_name":"Forged","via_token_id":"00000000-0000-0000-0000-000000000001"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    assert_eq!(notes.made.lock().unwrap().clone(), vec![None]);
    assert!(!answer.contains("via_token"), "{answer}");
}

#[tokio::test]
async fn a_tokens_name_is_told_to_the_notes_author_only() {
    let notes = RecordingNoteRepo::default();
    let mut state = test_state();
    state.notes = Arc::new(notes);
    let app = Router::new()
        .nest(
            "/nodes/{node_id}/notes",
            crate::routes::notes::node_note_router(),
        )
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    let view = az_node(AZ_VIEW_NODE).0;
    let (status, answer) = admin_call(&app, "GET", &format!("/nodes/{view}/notes"), "").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let list: Vec<serde_json::Value> = serde_json::from_str(&answer).unwrap();
    let by = |owner: &str| {
        list.iter()
            .find(|n| n["owner_id"] == owner)
            .unwrap()
            .clone()
    };
    assert_eq!(by("test-sub")["via_token_name"], "Muse");
    let theirs = by("someone-else");
    assert_eq!(theirs["via_token"], true);
    assert!(theirs.get("via_token_name").is_none(), "{theirs}");
}

// ── nodes:write (#412, stage 3) ──────────────────────────────────────────────

#[tokio::test]
async fn a_nodes_write_token_saves_a_body_only_and_only_at_a_stated_version() {
    use common::api_token::Scope;
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NodesWrite],
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    let edit = az_node(AZ_EDIT_NODE).0;
    let at = serde_json::to_string(&Timestamp::now()).unwrap();
    // Refused from the request alone: 422, before anything is read (the
    // stub node repo is never asked to write).
    for (body, says) in [
        (
            format!(r#"{{"status":"archived","body":"x","expected_updated_at":{at}}}"#),
            "can't archive",
        ),
        (
            format!(r#"{{"metadata":{{}},"body":"x","expected_updated_at":{at}}}"#),
            "body, title and status only",
        ),
        (r#"{"body":"x"}"#.to_string(), "expected_updated_at"),
        (
            format!(r#"{{"expected_updated_at":{at}}}"#),
            "carry the body",
        ),
    ] {
        let (status, answer) = token_call_with(
            state.clone(),
            "PUT",
            &format!("/nodes/{edit}"),
            TOKEN_A,
            &body,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {answer}");
        assert!(answer.contains(says), "{body}: {answer}");
    }
    // Everything else that writes a node stays closed to it.
    let id = Uuid::new_v4();
    for (m, uri) in [
        ("DELETE", format!("/nodes/{edit}")),
        ("POST", "/nodes".to_string()),
        ("PUT", format!("/nodes/{edit}/home")),
        ("DELETE", format!("/nodes/{edit}/brief")),
        ("POST", format!("/nodes/{edit}/versions/{id}/restore")),
        ("DELETE", format!("/nodes/{edit}/versions/{id}")),
        ("DELETE", format!("/nodes/{edit}/versions?through={id}")),
        ("POST", format!("/nodes/{edit}/duplicate")),
        ("POST", format!("/nodes/{edit}/tasks")),
        ("POST", format!("/nodes/{edit}/notes")),
        ("POST", "/edges".to_string()),
    ] {
        let (status, answer) = token_call_with(state.clone(), m, &uri, TOKEN_A, "{}").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}");
        assert!(answer.contains("token's scopes"), "{m} {uri}: {answer}");
    }
}

/// #517: a title in a token's save needs `nodes:rename` beside
/// `nodes:write`. Without it the refusal comes from the scopes and the
/// request alone, the same for the caller's own node, a stranger's and a
/// missing one. With it the save reaches the repo, still at a version (the
/// stub answers 412 to any save that got past every check).
#[tokio::test]
async fn a_token_renames_a_node_only_with_nodes_rename_and_at_a_stated_version() {
    use common::api_token::Scope;
    let state_with = |scopes: &[Scope]| {
        let tokens = StubTokenRepo::default();
        tokens.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
        let mut state = test_state();
        state.api_tokens = Arc::new(tokens);
        state
    };
    let at = serde_json::to_string(&Timestamp::now()).unwrap();
    let put = |state: AppState, node: u128, body: String| async move {
        let uri = format!("/nodes/{}", Uuid::from_u128(node));
        token_call_with(state, "PUT", &uri, TOKEN_A, &body).await
    };
    let rename = format!(r#"{{"title":"New","expected_updated_at":{at}}}"#);
    let with_body = format!(r#"{{"title":"New","body":"x","expected_updated_at":{at}}}"#);

    // Every scope but the one: no rename, and nothing learned of the node.
    let every_other: Vec<Scope> = Scope::ALL
        .iter()
        .copied()
        .filter(|s| *s != Scope::NodesRename)
        .collect();
    let refused = put(state_with(&every_other), AZ_EDIT_NODE, rename.clone()).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", refused.1);
    assert!(refused.1.contains("nodes:rename"), "{}", refused.1);
    for node in [AZ_FOREIGN_NODE, AZ_VIEW_NODE, AZ_MISSING] {
        for body in [&rename, &with_body] {
            let answer = put(state_with(&every_other), node, body.clone()).await;
            assert_eq!(answer, refused, "{node:#x} {body}");
        }
    }
    // The scope alone opens no route.
    let alone = put(
        state_with(&[Scope::NodesRename]),
        AZ_EDIT_NODE,
        rename.clone(),
    )
    .await;
    assert_eq!(alone.0, StatusCode::FORBIDDEN, "{}", alone.1);
    assert!(alone.1.contains("nodes:write"), "{}", alone.1);

    // With both: still the owner's rights, and still a version.
    let both = [Scope::NodesWrite, Scope::NodesRename];
    for node in [AZ_FOREIGN_NODE, AZ_VIEW_NODE] {
        let (status, body) = put(state_with(&both), node, rename.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{node:#x}: {body}");
        assert!(!body.contains("nodes:rename"), "{body}");
    }
    let (status, body) = put(
        state_with(&both),
        AZ_EDIT_NODE,
        r#"{"title":"New"}"#.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("expected_updated_at"), "{body}");
    // A rename alone takes no version of the body: the stub's version
    // list panics when asked.
    let (status, answer) = put(state_with(&both), AZ_EDIT_NODE, rename).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{answer}");
}

/// Draft or published in a token's save needs `nodes:publish` beside
/// `nodes:write` (owner decision, 2026-12-24). Without it the refusal comes
/// from the scopes and the request alone, the same for the caller's own
/// node, a stranger's and a missing one. With it the save reaches the repo,
/// still at a version (the stub answers 412 to any save that got past every
/// check).
#[tokio::test]
async fn a_token_publishes_a_node_only_with_nodes_publish_and_at_a_stated_version() {
    use common::api_token::Scope;
    let state_with = |scopes: &[Scope]| {
        let tokens = StubTokenRepo::default();
        tokens.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
        let mut state = test_state();
        state.api_tokens = Arc::new(tokens);
        state
    };
    let at = serde_json::to_string(&Timestamp::now()).unwrap();
    let put = |state: AppState, node: u128, body: String| async move {
        let uri = format!("/nodes/{}", Uuid::from_u128(node));
        token_call_with(state, "PUT", &uri, TOKEN_A, &body).await
    };
    let save = |fields: &str| format!(r#"{{{fields},"expected_updated_at":{at}}}"#);

    // Every scope but the one: nothing learned of the node.
    let every_other: Vec<Scope> = Scope::ALL
        .iter()
        .copied()
        .filter(|s| *s != Scope::NodesPublish)
        .collect();
    let published = save(r#""status":"published""#);
    let refused = put(state_with(&every_other), AZ_EDIT_NODE, published.clone()).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", refused.1);
    assert!(refused.1.contains("nodes:publish"), "{}", refused.1);
    for node in [AZ_EDIT_NODE, AZ_FOREIGN_NODE, AZ_VIEW_NODE, AZ_MISSING] {
        for fields in [r#""status":"draft""#, r#""status":"published","body":"x""#] {
            let answer = put(state_with(&every_other), node, save(fields)).await;
            assert_eq!(answer, refused, "{node:#x} {fields}");
        }
    }
    // The scope alone opens no route.
    let alone = put(
        state_with(&[Scope::NodesPublish]),
        AZ_EDIT_NODE,
        published.clone(),
    )
    .await;
    assert_eq!(alone.0, StatusCode::FORBIDDEN, "{}", alone.1);
    assert!(alone.1.contains("nodes:write"), "{}", alone.1);

    // With both: still the owner's rights.
    let both = [Scope::NodesWrite, Scope::NodesPublish];
    for node in [AZ_FOREIGN_NODE, AZ_VIEW_NODE] {
        let (status, body) = put(state_with(&both), node, published.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{node:#x}: {body}");
        assert!(!body.contains("nodes:publish"), "{body}");
    }
    // Still a version, never archived, and nothing else rides along; a
    // title needs its own scope.
    for (body, code, says) in [
        (
            r#"{"status":"published"}"#.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expected_updated_at",
        ),
        (
            save(r#""status":"archived""#),
            StatusCode::UNPROCESSABLE_ENTITY,
            "can't archive",
        ),
        (
            save(r#""status":"published","metadata":{}"#),
            StatusCode::UNPROCESSABLE_ENTITY,
            "body, title and status only",
        ),
        (
            save(r#""status":"published","project_status":"x""#),
            StatusCode::UNPROCESSABLE_ENTITY,
            "body, title and status only",
        ),
        (
            save(r#""status":"published","title":"New""#),
            StatusCode::FORBIDDEN,
            "nodes:rename",
        ),
    ] {
        let (status, answer) = put(state_with(&both), AZ_EDIT_NODE, body.clone()).await;
        assert_eq!(status, code, "{body}: {answer}");
        assert!(answer.contains(says), "{body}: {answer}");
    }
    // A status alone takes no version of the body: the stub's version
    // list panics when asked.
    let (status, answer) = put(state_with(&both), AZ_EDIT_NODE, published).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{answer}");
}

// ── A token and a Project's state (#465) ────────────────────────────────────

/// The state route with a token of `scopes`, owned by `test-sub`.
async fn token_state_put(
    scopes: &[common::api_token::Scope],
    node: u128,
    body: &str,
) -> (StatusCode, String) {
    let tokens = StubTokenRepo::default();
    tokens.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    token_call_with(
        state,
        "PUT",
        &format!("/nodes/{}/project-state", Uuid::from_u128(node)),
        TOKEN_A,
        body,
    )
    .await
}

#[tokio::test]
async fn nodes_write_parks_and_reopens_a_project_and_never_closes_one() {
    use common::api_token::Scope;
    let write = [Scope::NodesRead, Scope::NodesWrite];
    for state in ["parked", "active"] {
        let (status, body) =
            token_state_put(&write, AZ_MY_PROJECT, &format!(r#"{{"state":"{state}"}}"#)).await;
        assert_eq!(status, StatusCode::OK, "{state}: {body}");
    }
    // Closing needs projects:close, refused before the node is looked at:
    // the caller's own project, a viewer's, a stranger's and a missing id
    // answer alike (the stub panics if a write reaches the repo).
    for state in ["complete", "cancelled"] {
        for node in [AZ_MY_PROJECT, AZ_VIEW_PROJECT, AZ_FOREIGN_NODE, AZ_MISSING] {
            let (status, body) =
                token_state_put(&write, node, &format!(r#"{{"state":"{state}"}}"#)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{state} {node:#x}");
            assert!(body.contains("projects:close"), "{body}");
        }
    }
}

#[tokio::test]
async fn projects_close_closes_with_its_cascade_and_no_confirmation() {
    use common::api_token::Scope;
    let close = [Scope::NodesWrite, Scope::ProjectsClose];
    // Something is under AZ_PARKED_PROJECT: a session needs the plan's
    // token (412 without it); a token's close confirms the server's plan.
    for state in ["complete", "cancelled"] {
        let (status, body) = token_state_put(
            &close,
            AZ_PARKED_PROJECT,
            &format!(r#"{{"state":"{state}"}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{state}: {body}");
        let node: Node = serde_json::from_str(&body).expect("a node");
        assert_eq!(node.project_state.map(|s| s.as_str()), Some(state));
    }
    // Rights still come first: a project the owner may only view.
    let (status, _) = token_state_put(&close, AZ_VIEW_PROJECT, r#"{"state":"complete"}"#).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // projects:close alone doesn't open the route.
    let (status, body) = token_state_put(
        &[Scope::ProjectsClose],
        AZ_MY_PROJECT,
        r#"{"state":"complete"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.contains("it needs nodes:write"), "{body}");
}

#[test]
fn a_state_declared_with_a_token_says_so_in_history() {
    let claims = fake_claims();
    let token = crate::routes::nodes::state_actor(&claims, true);
    assert_eq!(token.subject_id, claims.sub);
    assert!(common::activity::made_with_token(&token.metadata));
    let app = crate::routes::nodes::state_actor(&claims, false);
    assert!(!common::activity::made_with_token(&app.metadata));
}

#[tokio::test]
async fn a_node_save_that_carries_project_state_is_refused_not_ignored() {
    use common::api_token::Scope;
    let at = serde_json::to_string(&Timestamp::now()).unwrap();
    let body = format!(r#"{{"body":"x","expected_updated_at":{at},"project_state":"parked"}}"#);
    // With a session, on the caller's node and a stranger's alike: 422
    // from the request alone, naming the route that does it.
    for node in [AZ_EDIT_NODE, AZ_FOREIGN_NODE] {
        let resp = Router::new()
            .nest("/nodes", crate::routes::nodes::router())
            .layer(axum::Extension(fake_claims()))
            .with_state(test_state())
            .oneshot(json_req(
                "PUT",
                &format!("/nodes/{}", Uuid::from_u128(node)),
                serde_json::from_str(&body).unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY, "{node:#x}");
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/project-state"), "{text}");
    }
    // With a token too.
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NodesWrite],
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    let edit = az_node(AZ_EDIT_NODE).0;
    let (status, answer) =
        token_call_with(state, "PUT", &format!("/nodes/{edit}"), TOKEN_A, &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer.contains("/project-state"), "{answer}");
}

#[tokio::test]
async fn a_token_without_nodes_write_changes_no_body_or_brief() {
    use common::api_token::Scope;
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NotesWrite],
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    let edit = az_node(AZ_EDIT_NODE).0;
    for uri in [format!("/nodes/{edit}"), format!("/nodes/{edit}/brief")] {
        let (status, answer) =
            token_call_with(state.clone(), "PUT", &uri, TOKEN_A, r#"{"body":"x"}"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert!(answer.contains("token's scopes"), "{uri}: {answer}");
    }
}

// ── Renew and the token's own record (#412, friction) ───────────────────────

const TOKEN_C: &str = "et_pat_00000000000000000000000000000000000000000000000000000000000000cc";

#[tokio::test]
async fn a_renewal_hands_a_new_secret_and_stops_the_old_one_at_once() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let owner = fake_claims().sub;
    let old = repo.add_scoped(
        &owner,
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NotesWrite],
    );
    let gone = repo.add(&owner, TOKEN_C, a_day_from_now(), true);

    // A token can't renew a token, its own included.
    let (status, _) = token_call(&repo, "POST", &format!("/tokens/{old}/renew"), TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let app = token_routes_app(&repo, fake_claims());
    let renew = |id: Uuid| format!("/tokens/{id}/renew");
    let (status, _) = admin_call(&app, "POST", &renew(old), r#"{"days":365}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, body) = admin_call(&app, "POST", &renew(gone), r#"{"days":7}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("revoked"), "{body}");
    let (status, _) = admin_call(&app, "POST", &renew(Uuid::new_v4()), r#"{"days":7}"#).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Another account's token is the same 404.
    let theirs = repo.add(
        "someone-else",
        "et_pat_00000000000000000000000000000000000000000000000000000000000000dd",
        a_day_from_now(),
        false,
    );
    let (status, _) = admin_call(&app, "POST", &renew(theirs), r#"{"days":7}"#).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = admin_call(&app, "POST", &renew(old), r#"{"days":7}"#).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let made: common::api_token::CreatedToken = serde_json::from_str(&body).unwrap();
    assert_ne!(made.token.id, old);
    assert_eq!(made.token.scopes, vec![Scope::NodesRead, Scope::NotesWrite]);
    assert!(common::api_token::well_formed(&made.secret));

    // The old secret is refused at once; the new one works.
    let (status, answer) = token_call(&repo, "GET", "/nodes", TOKEN_A).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(answer.contains("token_revoked"), "{answer}");
    let (status, _) = token_call(&repo, "GET", "/tokens/current", &made.secret).await;
    assert_eq!(status, StatusCode::OK);
}

/// #481: a renewal may name new scopes, checked as a create's; that is
/// how `projects:close` is added to a token that parks. The old secret
/// stops, so it never gains the power; a token can't do it for itself.
#[tokio::test]
async fn a_renewal_can_add_a_scope_and_only_with_a_new_secret() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let owner = fake_claims().sub;
    let old = repo.add_scoped(
        &owner,
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesWrite],
    );
    let renew = format!("/tokens/{old}/renew");

    // A token can't widen itself, even naming its own scopes.
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    let (status, _) = token_call_with(
        state,
        "POST",
        &renew,
        TOKEN_A,
        r#"{"days":7,"scopes":["nodes:write","projects:close"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let app = token_routes_app(&repo, fake_claims());
    // No scope at all is refused from the request, and nothing changes.
    let (status, body) = admin_call(&app, "POST", &renew, r#"{"days":7,"scopes":[]}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("at least one scope"), "{body}");
    let (status, _) = token_call(&repo, "GET", "/tokens/current", TOKEN_A).await;
    assert_eq!(status, StatusCode::OK);
    // A word that is no scope is refused too.
    let (status, _) = admin_call(
        &app,
        "POST",
        &renew,
        r#"{"days":7,"scopes":["everything"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, body) = admin_call(
        &app,
        "POST",
        &renew,
        r#"{"days":7,"scopes":["projects:close","nodes:write","nodes:write"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let made: common::api_token::CreatedToken = serde_json::from_str(&body).unwrap();
    let mut want = vec![Scope::NodesWrite, Scope::ProjectsClose];
    want.sort();
    assert_eq!(made.token.scopes, want);
    // The old secret, which never had the scope, stops at once.
    let (status, answer) = token_call(&repo, "GET", "/tokens/current", TOKEN_A).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(answer.contains("token_revoked"), "{answer}");
    let (status, answer) = token_call(&repo, "GET", "/tokens/current", &made.secret).await;
    assert_eq!(status, StatusCode::OK);
    let me: common::api_token::TokenSelf = serde_json::from_str(&answer).unwrap();
    assert_eq!(me.scopes, want);
}

#[tokio::test]
async fn a_token_reads_its_own_record_and_a_session_has_none() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let mine = repo.add_scoped(
        "token-owner",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NotesWrite],
    );
    let (status, answer) = token_call(&repo, "GET", "/tokens/current", TOKEN_A).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let me: common::api_token::TokenSelf = serde_json::from_str(&answer).unwrap();
    assert_eq!(me.id, mine);
    assert_eq!(me.scopes, vec![Scope::NotesWrite]);
    assert!(me.renew_soon);
    // Still no list of the account's tokens, and no other token's record.
    let (status, _) = token_call(&repo, "GET", "/tokens", TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = token_call(&repo, "GET", &format!("/tokens/{mine}"), TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let app = token_routes_app(&repo, fake_claims());
    let (status, _) = admin_call(&app, "GET", "/tokens/current", "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── people:read (#412, owner decision 2026-12-06) ────────────────────────────

#[tokio::test]
async fn a_people_read_token_reads_the_directory_and_nothing_more_of_a_person() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    repo.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::PeopleRead],
    );
    let ada = Uuid::from_u128(AZ_PERSON);
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());

    let (status, body) = token_call_on(state.clone(), "GET", "/people/directory", TOKEN_A).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("\"more\":false"), "{body}");

    // One entry: the matching fields, never the birthday the card holds.
    let (status, body) = token_call_on(
        state.clone(),
        "GET",
        &format!("/people/directory/{ada}"),
        TOKEN_A,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entry: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(entry["display_name"], "Ada");
    for hidden in [
        "birthday",
        "phones",
        "addresses",
        "notes",
        "owner_id",
        "updated_at",
    ] {
        assert!(entry.get(hidden).is_none(), "{hidden} told: {body}");
    }

    // Another account's id, or none at all, is the same 404.
    let (status, _) = token_call_on(
        state.clone(),
        "GET",
        &format!("/people/directory/{}", Uuid::new_v4()),
        TOKEN_A,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = token_call_with(
        state.clone(),
        "POST",
        "/people/directory/search",
        TOKEN_A,
        r#"{"q":"ada"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = token_call_with(
        state.clone(),
        "POST",
        "/people/directory/search",
        TOKEN_A,
        r#"{"q":"   "}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The whole card, and every other People route, stay closed.
    for (m, uri) in [
        ("GET", "/people".to_string()),
        ("POST", "/people/search".to_string()),
        ("GET", format!("/people/{ada}")),
        ("GET", format!("/people/{ada}/mentions")),
        ("GET", format!("/people/{ada}/companies")),
        (
            "GET",
            "/people/birthdays?from=2026-01-01&to=2026-01-31".to_string(),
        ),
        ("PUT", format!("/people/{ada}")),
        ("GET", format!("/nodes/{ada}")),
        ("GET", "/companies".to_string()),
    ] {
        let (status, answer) = token_call_on(state.clone(), m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {answer}");
    }
}

/// #494 (owner decision 2026-12-16): a person's card and a change to one
/// are two scopes. A change is made at the version that was read, keeps
/// what it doesn't name, and answers none of the card.
#[tokio::test]
async fn a_token_reads_a_card_and_changes_a_person_only_with_each_scope() {
    use common::api_token::Scope;
    let app = |scopes: &[Scope]| {
        let repo = StubTokenRepo::default();
        repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
        let mut state = test_state();
        state.api_tokens = Arc::new(repo);
        state
    };
    let ada = format!("/people/{}", Uuid::from_u128(AZ_PERSON));
    let nobody = format!("/people/{}", Uuid::new_v4());
    let at = Timestamp::UNIX_EPOCH.rfc3339();
    let change = serde_json::json!({"expected_updated_at": at, "position": "Countess"}).to_string();

    // Every other scope together opens neither, and is told which would.
    let rest: Vec<Scope> = Scope::ALL
        .iter()
        .copied()
        .filter(|s| !matches!(s, Scope::PeopleDetails | Scope::PeopleEdit))
        .collect();
    for (m, scope) in [("GET", "people:details"), ("PATCH", "people:edit")] {
        let (status, body) = token_call_with(app(&rest), m, &ada, TOKEN_A, &change).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m}: {body}");
        assert!(body.contains(scope), "{m}: {body}");
    }

    let details = app(&[Scope::PeopleDetails]);
    let (status, body) = token_call_on(details.clone(), "GET", &ada, TOKEN_A).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(card["birthday"]["month"], 12);
    for key in ["phones", "addresses", "notes", "updated_at"] {
        assert!(card.get(key).is_some(), "{key}: {body}");
    }
    let (status, _) = token_call_on(details.clone(), "GET", &nobody, TOKEN_A).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = token_call_with(details, "PATCH", &ada, TOKEN_A, &change).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let edit = app(&[Scope::PeopleEdit]);
    let (status, body) = token_call_with(edit.clone(), "PATCH", &ada, TOKEN_A, &change).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved: serde_json::Value = serde_json::from_str(&body).unwrap();
    let mut keys: Vec<&String> = saved.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["id", "updated_at"], "{body}");
    let (status, _) = token_call_with(edit.clone(), "PATCH", &nobody, TOKEN_A, &change).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let later = Timestamp::now().rfc3339();
    for (body, want) in [
        (
            serde_json::json!({"expected_updated_at": later, "position": "x"}),
            StatusCode::PRECONDITION_FAILED,
        ),
        (
            serde_json::json!({"position": "x"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            serde_json::json!({"expected_updated_at": at}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            serde_json::json!({"expected_updated_at": at, "phone": "1"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            serde_json::json!({"expected_updated_at": at, "display_name": null}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, answer) =
            token_call_with(edit.clone(), "PATCH", &ada, TOKEN_A, &body.to_string()).await;
        assert_eq!(status, want, "{body}: {answer}");
    }

    // The replace, the delete, the merge and the list stay closed.
    let both = app(Scope::ALL);
    for (m, uri) in [
        ("PUT", ada.clone()),
        ("DELETE", ada.clone()),
        ("POST", format!("{ada}/merge")),
        ("GET", "/people".to_string()),
    ] {
        let (status, body) = token_call_on(both.clone(), m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {body}");
        if m == "PUT" {
            assert!(body.contains("PATCH /api/people/{id}"), "{body}");
        }
    }
}

#[tokio::test]
async fn a_token_without_people_read_has_no_directory() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    repo.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NotesWrite, Scope::NodesWrite],
    );
    let ada = Uuid::from_u128(AZ_PERSON);
    for (m, uri) in [
        ("GET", "/people/directory".to_string()),
        ("POST", "/people/directory/search".to_string()),
        ("GET", format!("/people/directory/{ada}")),
    ] {
        let (status, answer) = token_call(&repo, m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {answer}");
        assert!(answer.contains("token's scopes"), "{answer}");
    }
}

// ── tasks:write (#412, owner decision 2026-12-06) ────────────────────────────

#[tokio::test]
async fn a_tasks_write_token_adds_and_changes_tasks_and_deletes_none() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    repo.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::TasksWrite],
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    let project = az_node(AZ_MY_PROJECT).0;
    let task = Uuid::new_v4();
    let other = Uuid::new_v4();
    // Past the gate: the routes' own rights checks decide.
    for (m, uri, body) in [
        (
            "POST",
            format!("/nodes/{project}/tasks"),
            r#"{"title":"t"}"#.to_string(),
        ),
        (
            "POST",
            "/tasks".to_string(),
            format!(r#"{{"title":"t","node_id":"{project}"}}"#),
        ),
        (
            "PATCH",
            format!("/tasks/{task}"),
            r#"{"title":"t"}"#.to_string(),
        ),
    ] {
        let (status, answer) = token_call_with(state.clone(), m, &uri, TOKEN_A, &body).await;
        assert!(
            status != StatusCode::UNAUTHORIZED && !answer.contains("token's scopes"),
            "{m} {uri} must be open (got {status}: {answer})"
        );
    }
    // Never a delete (that is `tasks:delete`, #572), a restore, a reorder
    // or a dependency.
    let (status, answer) =
        token_call_on(state.clone(), "DELETE", &format!("/tasks/{task}"), TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(answer.contains("tasks:delete"), "{answer}");
    for (m, uri) in [
        ("POST", format!("/tasks/{task}/restore")),
        ("PUT", "/tasks/reorder".to_string()),
        ("POST", format!("/tasks/{task}/dependencies")),
        ("DELETE", format!("/tasks/{task}/dependencies/{other}")),
        ("DELETE", format!("/tasks/{task}/dependencies/not-shown")),
        ("GET", format!("/nodes/{project}/tasks")),
        ("POST", "/nodes".to_string()),
    ] {
        let (status, answer) = token_call_on(state.clone(), m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {answer}");
        assert!(answer.contains("token's scopes"), "{m} {uri}: {answer}");
    }
}

#[tokio::test]
async fn a_token_without_tasks_write_adds_no_task() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    repo.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[
            Scope::NodesRead,
            Scope::NotesWrite,
            Scope::NodesWrite,
            Scope::PeopleRead,
        ],
    );
    let project = az_node(AZ_TASKS_PROJECT).0;
    for (m, uri) in [
        ("POST", format!("/nodes/{project}/tasks")),
        ("POST", "/tasks".to_string()),
        ("PATCH", format!("/tasks/{}", Uuid::new_v4())),
    ] {
        let (status, answer) = token_call(&repo, m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {answer}");
    }
}

#[tokio::test]
async fn a_token_is_told_a_route_does_not_exist_apart_from_one_it_may_not_call() {
    let repo = StubTokenRepo::default();
    repo.add("test-sub", TOKEN_A, a_day_from_now(), false);
    let (status, answer) = token_call(&repo, "GET", "/something/new", TOKEN_A).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert!(!answer.contains("token's scopes"), "{answer}");
    let (status, answer) = token_call(&repo, "POST", "/nodes", TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    // A path that doesn't exist is answered before any token is read (the
    // router's fallback), so a bad token gets the same 404: it learns
    // nothing about tokens. (An existing path with another method, like
    // `POST /nodes/{id}/edges`, is a scope refusal: the gate can't tell
    // a missing method from a closed one without running the route.)
    let (status, _) = token_call(
        &repo,
        "GET",
        "/something/new",
        "et_pat_00000000000000000000000000000000000000000000000000000000000000ee",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A request the extractors refuse is answered in the app's own shape,
/// `{"error": "…"}`, naming what is wrong (#412, Muse's observations 2 and
/// 3): before, it was a line of plain text a JSON client read as nothing.
/// The status and the rest of the response are the extractor's.
#[tokio::test]
async fn a_refused_request_says_why_in_json() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    repo.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::EventsRead, Scope::EdgesWrite],
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    let json = |answer: &str| -> serde_json::Value {
        serde_json::from_str(answer).unwrap_or_else(|_| panic!("not JSON: {answer}"))
    };
    let (status, answer) = token_call_with(state.clone(), "GET", "/events", TOKEN_A, "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let error = json(&answer)["error"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(error.contains("missing field `from`"), "{error}");

    let (status, answer) = token_call_with(
        state.clone(),
        "POST",
        "/edges",
        TOKEN_A,
        r#"{"from":"a","to":"b"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    let error = json(&answer)["error"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(error.contains("missing field `source_id`"), "{error}");

    // Not JSON at all, and a path id that is not one.
    let (status, answer) = token_call_with(state.clone(), "POST", "/edges", TOKEN_A, "{").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert!(json(&answer)["error"].is_string(), "{answer}");
    let (status, answer) =
        token_call_with(state.clone(), "GET", "/events/not-an-id", TOKEN_A, "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert!(json(&answer)["error"].is_string(), "{answer}");

    // An unknown path stays a bare 404, as before.
    let (status, answer) = token_call_with(state, "GET", "/something/new", TOKEN_A, "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(answer.is_empty(), "{answer}");
}

// ── "Keep undated" in the weekly review (#467) ──────────────────────────────

/// A keep is made and read for the caller alone, an admin included: a
/// task that is not the caller's own is the same 404 as a missing one,
/// with nothing kept, and the list holds no one else's keeps.
#[tokio::test]
async fn a_keep_is_the_callers_own_and_an_admin_keeps_nothing_of_anyone_elses() {
    let kept = StubReviewKeptRepo::default();
    let mut state = test_state();
    state.review_kept = Arc::new(kept.clone());
    let app = Router::new()
        .nest("/review/kept-tasks", crate::routes::review_kept::router())
        .layer(axum::Extension(admin_claims()))
        .with_state(state);
    let admin = admin_claims().sub;
    let mine = TaskId(Uuid::new_v4());
    let theirs = TaskId(Uuid::new_v4());
    kept.own
        .lock()
        .unwrap()
        .extend([(admin.clone(), mine), ("someone".into(), theirs)]);
    kept.kept.lock().unwrap().push((
        "someone".into(),
        common::review::KeptTask {
            task_id: theirs,
            kept_at: common::when::Timestamp::now(),
        },
    ));

    for id in [theirs.0, Uuid::new_v4()] {
        let path = format!("/review/kept-tasks/{id}");
        assert_eq!(send_to(&app, "PUT", &path, "").await, StatusCode::NOT_FOUND);
    }
    assert_eq!(kept.kept.lock().unwrap().len(), 1, "nothing kept");

    let req = Request::builder()
        .method("PUT")
        .uri(format!("/review/kept-tasks/{}", mine.0))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let list: Vec<common::review::KeptTask> = serde_json::from_slice(&body).unwrap();
    let ids: Vec<TaskId> = list.into_iter().map(|k| k.task_id).collect();
    assert_eq!(ids, [mine], "only the caller's own keeps are listed");
}

// ── The review of quiet projects (#443) ─────────────────────────────────────

fn quiet_app(who: common::auth::AuthClaims) -> (Router, StubQuietRepo) {
    let quiet = StubQuietRepo::default();
    let mut state = test_state();
    state.quiet = Arc::new(quiet.clone());
    let app = Router::new()
        .nest("/dashboard/quiet", crate::routes::quiet::router())
        .layer(axum::Extension(who))
        .with_state(state);
    (app, quiet)
}

fn quiet_candidate(title: &str) -> common::quiet::Candidate {
    let long_ago = common::when::Timestamp::from_unix_seconds(1_000_000_000).unwrap();
    common::quiet::Candidate {
        node_id: NodeId(Uuid::new_v4()),
        title: title.into(),
        touches: common::quiet::Touches {
            node: long_ago,
            note: None,
            task: None,
            brief: None,
            event: None,
        },
        kept_at: None,
    }
}

/// The review is read for the caller alone, an admin included, and a keep
/// of a project that is not the caller's own is the same 404 as a missing
/// one, with nothing kept.
#[tokio::test]
async fn the_quiet_review_is_the_callers_own_and_an_admin_keeps_nothing_of_anyone_elses() {
    let (app, quiet) = quiet_app(admin_claims());
    let admin = admin_claims().sub;
    let mine = quiet_candidate("mine");
    let theirs = quiet_candidate("theirs");
    quiet.candidates.lock().unwrap().extend([
        (admin.clone(), mine.clone()),
        ("someone".into(), theirs.clone()),
    ]);

    let req = Request::builder()
        .uri("/dashboard/quiet")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let review: common::quiet::QuietReview = serde_json::from_slice(&body).unwrap();
    let ids: Vec<NodeId> = review.projects.iter().map(|p| p.node_id).collect();
    assert_eq!(ids, [mine.node_id]);
    assert_eq!(review.after_days, common::quiet::QUIET_AFTER_DAYS);

    let foreign = format!("/dashboard/quiet/{}/keep", theirs.node_id.0);
    let missing = format!("/dashboard/quiet/{}/keep", Uuid::new_v4());
    assert_eq!(
        send_to(&app, "PUT", &foreign, "").await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_to(&app, "PUT", &missing, "").await,
        StatusCode::NOT_FOUND
    );
    assert!(
        quiet
            .candidates
            .lock()
            .unwrap()
            .iter()
            .all(|(_, c)| c.kept_at.is_none()),
        "nothing kept"
    );

    // Keeping one's own takes it out of the review.
    let own = format!("/dashboard/quiet/{}/keep", mine.node_id.0);
    let req = Request::builder()
        .method("PUT")
        .uri(&own)
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let review: common::quiet::QuietReview = serde_json::from_slice(&body).unwrap();
    assert!(review.projects.is_empty());
    assert!(quiet.asked.lock().unwrap().iter().all(|who| *who == admin));
}

// ── The Recent list (#422) ───────────────────────────────────────────────────

fn recent_app(who: common::auth::AuthClaims) -> (Router, StubRecentRepo) {
    let recent = StubRecentRepo::default();
    let mut state = test_state();
    state.recent = Arc::new(recent.clone());
    let app = Router::new()
        .nest("/recent", crate::routes::recent::router())
        .layer(axum::Extension(who))
        .with_state(state);
    (app, recent)
}

async fn send_to(app: &Router, method: &str, uri: &str, body: &str) -> StatusCode {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

/// A node is recorded only for someone who may open it, always on the
/// caller's own list; the list is read for the caller, seen as far as
/// they may see; an admin's list is their own.
#[tokio::test]
async fn the_recent_list_is_the_callers_own_and_holds_only_what_they_may_open() {
    let (app, recent) = recent_app(fake_claims());
    let me = |what: &str, nodes: Vec<NodeId>| {
        (
            what.to_string(),
            "test-sub".to_string(),
            Some("test-sub".to_string()),
            nodes,
        )
    };
    let viewed = az_node(AZ_VIEW_NODE);
    assert_eq!(
        send_to(&app, "PUT", &format!("/recent/{}", viewed.0), "").await,
        StatusCode::OK
    );
    let foreign = az_node(AZ_FOREIGN_NODE);
    let refused = send_to(&app, "PUT", &format!("/recent/{}", foreign.0), "").await;
    assert!(
        refused == StatusCode::FORBIDDEN || refused == StatusCode::NOT_FOUND,
        "{refused}"
    );
    assert_eq!(send_to(&app, "GET", "/recent", "").await, StatusCode::OK);
    let two = serde_json::json!({ "node_ids": [viewed, foreign] }).to_string();
    assert_eq!(
        send_to(&app, "POST", "/recent/seed", &two).await,
        StatusCode::OK
    );
    let eleven: Vec<NodeId> = (0..11).map(|_| NodeId(Uuid::new_v4())).collect();
    let too_many = serde_json::json!({ "node_ids": eleven }).to_string();
    assert_eq!(
        send_to(&app, "POST", "/recent/seed", &too_many).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // The foreign node reached nothing; the seed's filter is the repo's own.
    assert_eq!(
        recent.calls(),
        vec![
            me("record", vec![viewed]),
            me("list", vec![]),
            me("seed", vec![viewed, foreign]),
        ]
    );

    // An admin's list is their own, read as far as an admin may see.
    let admin = admin_claims();
    let (app, recent) = recent_app(admin.clone());
    assert_eq!(send_to(&app, "GET", "/recent", "").await, StatusCode::OK);
    assert_eq!(
        recent.calls(),
        vec![("list".to_string(), admin.sub.clone(), None, vec![])]
    );
}

/// No token reads or writes the list, whatever it holds.
#[tokio::test]
async fn no_token_reaches_the_recent_list() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let every: Vec<Scope> = Scope::ALL.to_vec();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &every);
    let node = az_node(AZ_VIEW_NODE).0;
    for (method, uri) in [
        ("GET", "/recent".to_string()),
        ("PUT", format!("/recent/{node}")),
        ("POST", "/recent/seed".to_string()),
    ] {
        let (status, answer) = token_call(&repo, method, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
        assert!(answer.contains("no token may call it"), "{answer}");
    }
}

/// #451: a token that asks for people by a closed route is told where
/// the directory is, and still refused. Other refusals say nothing of it.
#[tokio::test]
async fn a_token_refused_a_read_of_people_is_pointed_to_the_directory() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let every: Vec<Scope> = Scope::ALL.to_vec();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &every);
    let node = az_node(AZ_VIEW_NODE).0;
    let person = Uuid::new_v4();
    for (method, uri) in [
        ("GET", "/people".to_string()),
        ("GET", format!("/people/{person}/mentions")),
        ("POST", "/people/search".to_string()),
        ("POST", "/people/lookup".to_string()),
    ] {
        let (status, answer) = token_call(&repo, method, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
        assert!(answer.contains("no token may call it"), "{answer}");
        assert!(
            answer.contains("GET /api/people/directory"),
            "{method} {uri}: {answer}"
        );
    }
    // A node's members are open to people:read since #451: past the gate.
    let (status, answer) =
        token_call(&repo, "GET", &format!("/nodes/{node}/people"), TOKEN_A).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, answer) = token_call(&repo, "GET", "/recent", TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!answer.contains("directory"), "{answer}");
}

// ── The account's own vaults (#417, part B) ──────────────────────────────────

fn vaults_app(who: common::auth::AuthClaims, repo: &StubVaultRepo) -> Router {
    let mut state = test_state();
    state.vaults = Arc::new(repo.clone());
    Router::new()
        .nest("/vaults", crate::routes::vaults::router())
        .layer(axum::Extension(who))
        .with_state(state)
}

async fn vault_call(app: &Router, method: &str, uri: &str, body: &str) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// A vault is its owner's alone: an admin lists, changes and deletes only
/// their own, and another account's id answers like a missing one. A save
/// carries its version, and the rules refuse in words that name no value.
#[tokio::test]
async fn a_vault_is_its_owners_alone_and_saved_at_its_version() {
    let repo = StubVaultRepo::default();
    let mine = vaults_app(fake_claims(), &repo);
    let body = serde_json::json!({
        "name": "My Vault",
        "url": "https://vault.example/find?q={name}",
    })
    .to_string();
    let (status, answer) = vault_call(&mine, "POST", "/vaults", &body).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let made: common::vault::UserVault = serde_json::from_str(&answer).unwrap();
    assert_eq!(made.slug, "my-vault");

    // The rules: a preset's word, a plain-http address.
    for refused in [
        serde_json::json!({ "name": "Zoho" }),
        serde_json::json!({ "name": "Other", "url": "http://vault.example" }),
    ] {
        let (status, answer) = vault_call(&mine, "POST", "/vaults", &refused.to_string()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(!answer.contains("vault.example"), "{answer}");
    }

    // An admin is shown nobody's but their own, and reaches no other.
    let admin = vaults_app(
        common::auth::AuthClaims {
            sub: "the-admin".to_string(),
            ..admin_claims()
        },
        &repo,
    );
    let (status, answer) = vault_call(&admin, "GET", "/vaults", "").await;
    assert_eq!((status, answer.as_str()), (StatusCode::OK, "[]"));
    let id = made.id;
    let rename = |at: Option<common::when::Timestamp>| {
        serde_json::json!({ "name": "Renamed", "expected_updated_at": at }).to_string()
    };
    let missing = Uuid::new_v4();
    for app in [&admin, &mine] {
        let target = if std::ptr::eq(app, &admin) {
            id
        } else {
            missing
        };
        let (put, put_answer) = vault_call(
            app,
            "PUT",
            &format!("/vaults/{target}"),
            &rename(Some(made.updated_at)),
        )
        .await;
        let (del, del_answer) = vault_call(app, "DELETE", &format!("/vaults/{target}"), "").await;
        assert_eq!(put, StatusCode::NOT_FOUND);
        assert_eq!(del, StatusCode::NOT_FOUND);
        // The same words for someone else's and for a missing one.
        assert!(!put_answer.contains(&id.to_string()), "{put_answer}");
        assert!(!del_answer.contains(&id.to_string()), "{del_answer}");
    }

    // A save without its version, or at an older one, writes nothing.
    let (status, _) = vault_call(&mine, "PUT", &format!("/vaults/{id}"), &rename(None)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let older = common::when::Timestamp::UNIX_EPOCH;
    let (status, _) =
        vault_call(&mine, "PUT", &format!("/vaults/{id}"), &rename(Some(older))).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    let (status, answer) = vault_call(
        &mine,
        "PUT",
        &format!("/vaults/{id}"),
        &rename(Some(made.updated_at)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let renamed: common::vault::UserVault = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        (renamed.name.as_str(), renamed.slug.as_str()),
        ("Renamed", "my-vault")
    );
    assert_eq!(renamed.url, None);

    let (status, _) = vault_call(&mine, "DELETE", &format!("/vaults/{id}"), "").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(repo.own("test-sub").is_empty());
}

/// No token reads or changes an account's vaults, whatever it holds.
#[tokio::test]
async fn no_token_reaches_the_vaults() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let every: Vec<Scope> = Scope::ALL.to_vec();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &every);
    let id = Uuid::new_v4();
    for (method, uri) in [
        ("GET", "/vaults".to_string()),
        ("POST", "/vaults".to_string()),
        ("PUT", format!("/vaults/{id}")),
        ("DELETE", format!("/vaults/{id}")),
    ] {
        let (status, answer) = token_call(&repo, method, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
        assert!(answer.contains("no token may call it"), "{answer}");
    }
}

// ── In-app notifications (#433) ──────────────────────────────────────────────

fn private_event(owner: &str, on: Date) -> common::event::Event {
    common::event::Event {
        id: common::id::EventId(Uuid::new_v4()),
        owner_id: owner.to_string(),
        node_id: None,
        title: format!("Dentist of {owner}"),
        on_day: on,
        at_time: None,
        label: None,
        body: None,
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
    }
}

/// The bell's list with only its events: the stub People repo has a
/// birthday on a fixed day of the year (`STUB_BORN`), and the weekly review
/// (#460) is on it from Friday on. A test of the events is then the same
/// on every day (it failed on 10 December, the stub's birthday).
fn events_only(body: &str) -> common::notification::NotificationList {
    let mut list: common::notification::NotificationList = serde_json::from_str(body).unwrap();
    list.items
        .retain(|n| n.kind == common::notification::Kind::Event);
    list.unread = u32::try_from(list.items.iter().filter(|n| !n.read).count()).unwrap();
    list
}

fn notifications_app(
    who: common::auth::AuthClaims,
    events: &Arc<StubEventRepo>,
    marks: &StubNotificationRepo,
) -> Router {
    let mut state = test_state();
    state.events = events.clone();
    state.notifications = Arc::new(marks.clone());
    Router::new()
        .nest("/notifications", crate::routes::notifications::router())
        .layer(axum::Extension(who))
        .with_state(state)
}

/// The list is the caller's own, for their day: another account's event is
/// not in it, an admin included. A write marks only what is listed now, so
/// a key made up is never stored; read items stay, dismissed ones go.
#[tokio::test]
async fn the_bell_lists_the_callers_own_day_and_marks_only_what_it_lists() {
    let today = Timestamp::now().date();
    let events = Arc::new(StubEventRepo::default());
    let mine = private_event("test-sub", today);
    events.rows.lock().unwrap().extend([
        mine.clone(),
        private_event("someone-else", today),
        private_event("test-sub", today.next_day().unwrap()),
    ]);
    let marks = StubNotificationRepo::default();
    let app = notifications_app(fake_claims(), &events, &marks);
    let key = format!("event:{}:{today}", mine.id);

    let (status, body) =
        vault_call(&app, "GET", &format!("/notifications?today={today}"), "").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = events_only(&body);
    let keys: Vec<&str> = list.items.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(keys, vec![key.as_str()]);
    assert_eq!(list.unread, 1);
    assert_eq!(list.items[0].link, "/events");

    // A made-up key and a real one: only the real one is marked.
    let read = serde_json::json!({ "today": today, "keys": [key, "event:made-up:2026-12-07"] });
    let (status, body) = vault_call(&app, "POST", "/notifications/read", &read.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = events_only(&body);
    assert!(list.items[0].read);
    assert_eq!(list.unread, 0);
    assert_eq!(marks.keys_of("test-sub"), vec![key.clone()]);

    let made_up = serde_json::json!({ "today": today, "key": "event:made-up:2026-12-07" });
    let (status, _) =
        vault_call(&app, "POST", "/notifications/dismiss", &made_up.to_string()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(marks.keys_of("test-sub"), vec![key.clone()]);
    let dismiss = serde_json::json!({ "today": today, "key": key });
    let (status, _) =
        vault_call(&app, "POST", "/notifications/dismiss", &dismiss.to_string()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = vault_call(&app, "GET", &format!("/notifications?today={today}"), "").await;
    let list = events_only(&body);
    assert!(list.items.is_empty());
    assert_eq!(list.unread, 0);

    // An admin of another account is told nothing of test-sub's day, and
    // their marks are their own.
    let admin = common::auth::AuthClaims {
        sub: "admin-sub".to_string(),
        ..admin_claims()
    };
    let as_admin = notifications_app(admin, &events, &marks);
    let (status, body) = vault_call(
        &as_admin,
        "GET",
        &format!("/notifications?today={today}"),
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = events_only(&body);
    assert!(list.items.is_empty(), "{body}");
    assert!(
        events
            .asked_for
            .lock()
            .unwrap()
            .iter()
            .all(|s| s == "test-sub" || s == "admin-sub")
    );

    // A day that can't be anyone's today is refused.
    let far = today + common::when::Duration::days(3);
    let (status, _) = vault_call(&app, "GET", &format!("/notifications?today={far}"), "").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// #460 (D6): the review day is the caller's own; a number that is no day
/// is refused; on that day the bell asks for the review until it is
/// dismissed ("Reviewed"), for the week.
#[tokio::test]
async fn the_bell_asks_for_the_review_on_the_callers_own_day() {
    let today = Timestamp::now().date();
    let events = Arc::new(StubEventRepo::default());
    let marks = StubNotificationRepo::default();
    let app = notifications_app(fake_claims(), &events, &marks);
    let (status, body) = vault_call(&app, "GET", "/notifications/review-day", "").await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, r#"{"weekday":5}"#)
    );
    for bad in [0, 8] {
        let (status, _) = vault_call(
            &app,
            "PUT",
            "/notifications/review-day",
            &format!(r#"{{"weekday":{bad}}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let n = today.weekday().number_from_monday();
    let (status, _) = vault_call(
        &app,
        "PUT",
        "/notifications/review-day",
        &format!(r#"{{"weekday":{n}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Another account's day is untouched.
    let other = notifications_app(a_stranger(), &events, &marks);
    let (_, body) = vault_call(&other, "GET", "/notifications/review-day", "").await;
    assert_eq!(body, r#"{"weekday":5}"#);

    let list = |app: Router| async move {
        let (_, body) = vault_call(&app, "GET", &format!("/notifications?today={today}"), "").await;
        let list: common::notification::NotificationList = serde_json::from_str(&body).unwrap();
        list.items
            .into_iter()
            .filter(|n| n.kind == common::notification::Kind::WeeklyReview)
            .map(|n| n.key)
            .collect::<Vec<_>>()
    };
    let monday = common::review::review_day(today, common::when::Weekday::Monday).unwrap();
    let key = format!("review:{monday}");
    assert_eq!(list(app.clone()).await, vec![key.clone()]);
    let dismiss = serde_json::json!({ "today": today, "key": key });
    let (status, _) =
        vault_call(&app, "POST", "/notifications/dismiss", &dismiss.to_string()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(list(app).await.is_empty(), "reviewed for the week");
}

#[tokio::test]
async fn no_token_reaches_the_notifications() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    let every: Vec<Scope> = Scope::ALL.to_vec();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &every);
    for (method, uri) in [
        ("GET", "/notifications?today=2026-12-07"),
        ("POST", "/notifications/read"),
        ("POST", "/notifications/dismiss"),
        ("GET", "/notifications/review-day"),
        ("PUT", "/notifications/review-day"),
    ] {
        let (status, answer) = token_call(&repo, method, uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
        assert!(answer.contains("no token may call it"), "{answer}");
    }
}

// ── The create scopes (#412, owner decision 2026-12-06) ──────────────────────

/// Each create scope opens its own routes and nothing else. The bodies are
/// ones the extractors refuse: a 400 or 422 proves the call got past the
/// token's gate without running a route.
#[tokio::test]
async fn each_create_scope_opens_its_routes_and_no_change_or_delete() {
    use common::api_token::Scope;
    let x = "not-an-id";
    let cases: [(Scope, Vec<(&str, String)>); 5] = [
        (Scope::NodesCreate, vec![("POST", "/nodes".into())]),
        (Scope::EdgesWrite, vec![("POST", "/edges".into())]),
        (
            Scope::PeopleWrite,
            vec![
                ("POST", "/people".into()),
                ("POST", format!("/nodes/{}/people", Uuid::new_v4())),
            ],
        ),
        (
            Scope::EventsRead,
            vec![
                ("GET", "/events".into()),
                ("GET", format!("/events/{x}")),
                ("GET", format!("/nodes/{x}/events")),
            ],
        ),
        (
            Scope::EventsWrite,
            vec![
                ("POST", "/events".into()),
                ("PUT", format!("/events/{x}/people/{x}")),
            ],
        ),
    ];
    let id = Uuid::new_v4();
    let closed = [
        ("DELETE", format!("/nodes/{id}")),
        ("PUT", format!("/nodes/{id}")),
        ("POST", format!("/nodes/{id}/duplicate")),
        ("PUT", format!("/nodes/{id}/home")),
        ("DELETE", format!("/edges/{id}")),
        ("POST", format!("/edges/{id}/convert")),
        ("GET", "/people".to_string()),
        ("PUT", format!("/people/{id}")),
        ("DELETE", format!("/people/{id}")),
        ("PUT", format!("/nodes/{id}/people/{id}")),
        ("DELETE", format!("/nodes/{id}/people/{id}")),
        ("PUT", format!("/events/{id}")),
        ("DELETE", format!("/events/{id}")),
        ("DELETE", format!("/events/{id}/people/{id}")),
        ("GET", "/companies".to_string()),
    ];
    for (scope, open) in cases {
        let repo = StubTokenRepo::default();
        repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, &[scope]);
        let mut state = test_state();
        state.api_tokens = Arc::new(repo);
        for (m, uri) in &open {
            let (status, answer) = token_call_with(state.clone(), m, uri, TOKEN_A, "{}").await;
            assert!(
                status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY,
                "{scope:?}: {m} {uri} must reach the route (got {status}: {answer})"
            );
        }
        for (m, uri) in &closed {
            let (status, answer) = token_call_with(state.clone(), m, uri, TOKEN_A, "{}").await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{scope:?}: {m} {uri}: {answer}"
            );
        }
    }
}

/// #451 (owner decision 2026-12-09): a `people:read` token reads who is on
/// a node, by name and role only, even on its own account's Project where
/// a session sees the whole card; and only where the account may look.
#[tokio::test]
async fn a_people_read_token_reads_a_nodes_members_by_name_and_role_only() {
    use common::api_token::Scope;
    let repo = StubTokenRepo::default();
    repo.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::PeopleRead],
    );
    let mut state = test_state();
    state.api_tokens = Arc::new(repo.clone());
    let project = Uuid::from_u128(AZ_MY_PROJECT);

    let (status, body) = token_call_on(
        state.clone(),
        "GET",
        &format!("/nodes/{project}/people"),
        TOKEN_A,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let members: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap();
    assert_eq!(members.len(), 1, "{body}");
    let m = &members[0];
    assert_eq!(m["display_name"], "Ada");
    assert_eq!(m["person_id"], Uuid::from_u128(AZ_PERSON).to_string());
    assert!(
        m["person"].is_null() && m["note"].is_null(),
        "the card told: {body}"
    );
    for hidden in ["birthday", "emails", "phones", "owner_id"] {
        assert!(!body.contains(hidden), "{hidden} told: {body}");
    }

    // A session on the same node still sees the card: only the token is cut.
    let app = claims_app(
        "/nodes/{node_id}/people",
        crate::routes::people::node_router(),
    );
    let resp = app
        .oneshot(
            Request::get(format!("/nodes/{project}/people"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let session = body_json(resp).await;
    assert!(!session[0]["person"].is_null(), "{session}");

    // A node the account can't see is refused as for a session.
    let foreign = Uuid::from_u128(AZ_FOREIGN_NODE);
    let (status, _) = token_call_on(
        state.clone(),
        "GET",
        &format!("/nodes/{foreign}/people"),
        TOKEN_A,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Adding someone stays people:write.
    let (status, body) = token_call_with(
        state,
        "POST",
        &format!("/nodes/{project}/people"),
        TOKEN_A,
        r#"{"person_id":"00000000-0000-0000-0000-000000000000"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("token's scopes"), "{body}");
}

// ── Favorites with a token (#472) ────────────────────────────────────────────

/// An account's favorites, held in memory: two node favorites around a web
/// link. Records what is deleted and the order saved.
#[derive(Default)]
struct HeldFavorites {
    list: std::sync::Mutex<Vec<Favorite>>,
    deleted: std::sync::Mutex<Vec<FavoriteId>>,
    saved: std::sync::Mutex<Vec<Vec<FavoriteId>>>,
}

const FAV_NODE_A: u128 = 0xFA01;
const FAV_LINK: u128 = 0xFA02;
const FAV_NODE_B: u128 = 0xFA03;

impl HeldFavorites {
    fn of(owner: &str) -> Self {
        let fav = |n: u128, web: bool| Favorite {
            id: FavoriteId(Uuid::from_u128(n)),
            owner_id: owner.to_string(),
            node_id: (!web).then(|| NodeId(Uuid::from_u128(n + 0x1000))),
            url: web.then(|| "https://bank.example/?session=SECRETVALUE".to_string()),
            label: format!("fav {n:x}"),
            position: 0,
            created_at: Timestamp::now(),
        };
        let held = Self::default();
        *held.list.lock().unwrap() = vec![
            fav(FAV_NODE_A, false),
            fav(FAV_LINK, true),
            fav(FAV_NODE_B, false),
        ];
        held
    }
}

#[async_trait]
impl FavoriteRepo for HeldFavorites {
    async fn list_all(&self) -> Result<Vec<Favorite>, EmberTroveError> {
        unimplemented!()
    }
    async fn list(&self, owner: &str) -> Result<Vec<Favorite>, EmberTroveError> {
        let list = self.list.lock().unwrap().clone();
        Ok(list.into_iter().filter(|f| f.owner_id == owner).collect())
    }
    async fn create(
        &self,
        owner: &str,
        req: CreateFavoriteRequest,
    ) -> Result<Favorite, EmberTroveError> {
        assert!(req.url.is_none(), "a link reached the repo");
        StubFavoriteRepo.create(owner, req).await
    }
    async fn delete(&self, id: FavoriteId, _: &str) -> Result<(), EmberTroveError> {
        self.deleted.lock().unwrap().push(id);
        Ok(())
    }
    async fn reorder(
        &self,
        owner: &str,
        ids: &[FavoriteId],
    ) -> Result<Vec<Favorite>, EmberTroveError> {
        self.saved.lock().unwrap().push(ids.to_vec());
        let list = self.list.lock().unwrap().clone();
        Ok(ids
            .iter()
            .filter_map(|id| list.iter().find(|f| f.id == *id && f.owner_id == owner))
            .cloned()
            .collect())
    }
}

fn favorites_token_state(scopes: &[common::api_token::Scope]) -> (AppState, Arc<HeldFavorites>) {
    let repo = StubTokenRepo::default();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
    let held = Arc::new(HeldFavorites::of("test-sub"));
    let mut state = test_state();
    state.api_tokens = Arc::new(repo);
    state.favorites = held.clone();
    (state, held)
}

#[tokio::test]
async fn a_favorites_token_works_with_node_favorites_and_never_sees_a_link() {
    use common::api_token::Scope;
    let (state, held) = favorites_token_state(&[Scope::FavoritesWrite]);
    let (a, link, b) = (
        Uuid::from_u128(FAV_NODE_A),
        Uuid::from_u128(FAV_LINK),
        Uuid::from_u128(FAV_NODE_B),
    );

    // The list: node favorites only, and nothing of the link.
    let (status, body) = token_call_on(state.clone(), "GET", "/favorites", TOKEN_A).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Vec<Favorite> = serde_json::from_str(&body).unwrap();
    assert_eq!(
        listed.iter().map(|f| f.id.0).collect::<Vec<_>>(),
        vec![a, b]
    );
    assert!(
        !body.contains("SECRETVALUE") && !body.contains(&link.to_string()),
        "{body}"
    );

    // Add a node it can read.
    let project = Uuid::from_u128(AZ_MY_PROJECT);
    let (status, body) = token_call_with(
        state.clone(),
        "POST",
        "/favorites",
        TOKEN_A,
        &format!(r#"{{"node_id":"{project}","label":"Mine"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A node it can't read is refused as for a session.
    let foreign = Uuid::from_u128(AZ_FOREIGN_NODE);
    let (status, _) = token_call_with(
        state.clone(),
        "POST",
        "/favorites",
        TOKEN_A,
        &format!(r#"{{"node_id":"{foreign}","label":"Theirs"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A web link is refused from the request alone (the stub panics on one).
    let (status, body) = token_call_with(
        state.clone(),
        "POST",
        "/favorites",
        TOKEN_A,
        r#"{"url":"https://example.com/","label":"Sign in"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Removing a link reads exactly like removing nothing.
    let (gone_link, link_body) = token_call_on(
        state.clone(),
        "DELETE",
        &format!("/favorites/{link}"),
        TOKEN_A,
    )
    .await;
    let nobody = Uuid::from_u128(0xDEAD);
    let (gone_none, none_body) = token_call_on(
        state.clone(),
        "DELETE",
        &format!("/favorites/{nobody}"),
        TOKEN_A,
    )
    .await;
    assert_eq!(gone_link, StatusCode::NOT_FOUND);
    assert_eq!((gone_link, link_body), (gone_none, none_body));
    assert!(held.deleted.lock().unwrap().is_empty());

    // A node favorite goes.
    let (status, _) =
        token_call_on(state.clone(), "DELETE", &format!("/favorites/{b}"), TOKEN_A).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(*held.deleted.lock().unwrap(), vec![FavoriteId(b)]);

    // An order names its node favorites; the link keeps its slot.
    let (status, body) = token_call_with(
        state.clone(),
        "PATCH",
        "/favorites/reorder",
        TOKEN_A,
        &format!(r#"{{"ids":["{b}","{a}"]}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains("SECRETVALUE"), "{body}");
    assert_eq!(
        *held.saved.lock().unwrap(),
        vec![vec![FavoriteId(b), FavoriteId(link), FavoriteId(a)]]
    );

    // An order that names the link, or leaves a node favorite out, is refused.
    for ids in [format!(r#"["{a}","{link}"]"#), format!(r#"["{a}"]"#)] {
        let (status, body) = token_call_with(
            state.clone(),
            "PATCH",
            "/favorites/reorder",
            TOKEN_A,
            &format!(r#"{{"ids":{ids}}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{ids}: {body}");
    }
    assert_eq!(held.saved.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn favorites_need_their_own_scope_and_the_pin_stays_closed() {
    use common::api_token::Scope;
    let (state, held) = favorites_token_state(&[Scope::NodesWrite, Scope::NodesRead]);
    let (status, body) = token_call_on(state.clone(), "GET", "/favorites", TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let a = Uuid::from_u128(FAV_NODE_A);
    let (status, _) =
        token_call_on(state.clone(), "DELETE", &format!("/favorites/{a}"), TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(held.deleted.lock().unwrap().is_empty());

    let (state, _) = favorites_token_state(&[Scope::FavoritesWrite]);
    let project = Uuid::from_u128(AZ_MY_PROJECT);
    let (status, body) = token_call_with(
        state,
        "PUT",
        &format!("/nodes/{project}/pin"),
        TOKEN_A,
        r#"{"pinned":true}"#,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

// ── The debrief (#457) ───────────────────────────────────────────────────────

/// Records the plan each debrief reached it with; answers nothing made.
#[derive(Default)]
struct StubDebriefRepo {
    calls: std::sync::Mutex<Vec<(NodeId, String, common::debrief::Plan)>>,
    /// The token's name each debrief was sent with.
    via: std::sync::Mutex<Vec<Option<String>>>,
}

#[async_trait]
impl crate::repo::debrief::DebriefRepo for StubDebriefRepo {
    async fn record(
        &self,
        node: NodeId,
        actor: &crate::repo::activity::ActivityActor,
        plan: common::debrief::Plan,
        via: Option<&common::note::ViaToken>,
    ) -> Result<crate::repo::debrief::Recorded, EmberTroveError> {
        self.via.lock().unwrap().push(via.map(|v| v.name.clone()));
        self.calls
            .lock()
            .unwrap()
            .push((node, actor.subject_id.clone(), plan));
        Ok(crate::repo::debrief::Recorded::default())
    }
}

/// SECURITY: the request alone, then rights, then the kind, then the
/// event; a hidden event, or one on another node, reads exactly as a
/// missing one; nothing reaches the repo until every check has passed.
#[tokio::test]
async fn a_debrief_is_checked_in_order_and_a_hidden_call_reads_as_missing() {
    let day = |d: u32| common::when::ymd(2026, 12, d).unwrap();
    let events = Arc::new(StubEventRepo::default());
    let debriefs = Arc::new(StubDebriefRepo::default());
    let seed = |id: u128, node: u128, on: Date| {
        events.rows.lock().unwrap().push(stored_event(
            Uuid::from_u128(id),
            "someone-else",
            &common::event::EventInput {
                title: "Check-in call".into(),
                on_day: on,
                at_time: None,
                label: Some("call".into()),
                body: None,
                node_id: Some(NodeId(Uuid::from_u128(node))),
            },
        ));
    };
    seed(0xdeb1, AZ_MY_PROJECT, day(7));
    seed(0xdeb2, AZ_FOREIGN_NODE, day(7));
    seed(0xdeb3, AZ_TASKS_PROJECT, day(7));
    seed(0xdeb4, AZ_MY_PROJECT, day(20));
    let state = AppState {
        events: events.clone(),
        debriefs: debriefs.clone(),
        ..test_state()
    };
    let app = Router::new()
        .nest(
            "/nodes/{node_id}/debrief",
            crate::routes::debrief::node_router(),
        )
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    let call = |node: u128, body: serde_json::Value| {
        let app = app.clone();
        async move {
            let resp = app
                .oneshot(post_json(
                    &format!("/nodes/{}/debrief", Uuid::from_u128(node)),
                    body,
                ))
                .await
                .unwrap();
            let status = resp.status();
            (status, body_json(resp).await)
        }
    };
    let body = |event: Option<u128>| {
        serde_json::json!({
            "event_id": event.map(Uuid::from_u128),
            "note": "Pilot agreed.",
            "we_owe": [{ "title": "Send quote" }],
            "they_owe": [{ "title": "Signed NDA", "on": { "person": Uuid::from_u128(AZ_MY_PARTY) } }],
            "today": "2026-12-09",
        })
    };

    // 1. From the request alone, before the node is looked at.
    let empty = serde_json::json!({ "today": "2026-12-09" });
    assert_eq!(
        call(AZ_FOREIGN_NODE, empty).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // 2. Rights: a node the caller can't edit.
    assert_eq!(
        call(AZ_FOREIGN_NODE, body(None)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(AZ_VIEW_NODE, body(None)).await.0,
        StatusCode::FORBIDDEN
    );
    // 3. The kind: an Article holds no tasks.
    assert_eq!(
        call(AZ_MY_ARTICLE, body(None)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // 4. The call: hidden, on another node, and missing read alike.
    let missing = call(AZ_MY_PROJECT, body(Some(AZ_MISSING))).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    for other in [0xdeb2, 0xdeb3] {
        assert_eq!(
            call(AZ_MY_PROJECT, body(Some(other))).await,
            missing,
            "{other:x}"
        );
    }
    // A call ahead of the caller's today has not happened yet.
    assert_eq!(
        call(AZ_MY_PROJECT, body(Some(0xdeb4))).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(
        debriefs.calls.lock().unwrap().is_empty(),
        "nothing was refused late"
    );

    // Through: the note is headed by the call, they owe since its day.
    assert_eq!(
        call(AZ_MY_PROJECT, body(Some(0xdeb1))).await.0,
        StatusCode::CREATED
    );
    let calls = debriefs.calls.lock().unwrap();
    let (node, actor, plan) = &calls[0];
    assert_eq!(*node, NodeId(Uuid::from_u128(AZ_MY_PROJECT)));
    assert_eq!(actor, "test-sub");
    assert!(
        plan.note
            .as_ref()
            .unwrap()
            .body
            .starts_with("**Debrief: Check-in call, Mon 7 Dec 2026**"),
        "{:?}",
        plan.note
    );
    assert_eq!(plan.tasks.len(), 2);
    assert_eq!(plan.tasks[1].waiting.as_ref().map(|w| w.1), Some(day(7)));
}

#[tokio::test]
async fn token_calls_are_counted_by_route_and_outcome_with_no_token_or_path() {
    use common::api_token::Scope;
    use common::usage::{ApiRoute, Event, Outcome};
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NodesWrite],
    );
    let usage = StubUsageRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    state.usage = Arc::new(usage.clone());
    let node = Uuid::from_u128(AZ_MY_PROJECT);
    let put = format!("/nodes/{node}/project-state");
    let calls = [
        (
            "PUT",
            put.as_str(),
            TOKEN_A,
            r#"{"state":"parked"}"#,
            StatusCode::OK,
        ),
        // Refused by the route: closing needs projects:close.
        (
            "PUT",
            put.as_str(),
            TOKEN_A,
            r#"{"state":"complete"}"#,
            StatusCode::FORBIDDEN,
        ),
        // Refused at the gate: no scope opens it.
        ("GET", "/people", TOKEN_A, "", StatusCode::FORBIDDEN),
        ("GET", "/tokens/current", TOKEN_A, "", StatusCode::OK),
        // Not a token anyone holds: no route was reached, nothing counted.
        (
            "GET",
            "/tokens/current",
            TOKEN_C,
            "",
            StatusCode::UNAUTHORIZED,
        ),
    ];
    for (method, uri, bearer, body, want) in calls {
        let (status, text) = token_call_with(state.clone(), method, uri, bearer, body).await;
        assert_eq!(status, want, "{method} {uri}: {text}");
    }
    state.flush_api_usage().await;
    let recorded = usage.recorded.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1);
    let state_route = ApiRoute::of("PUT", Some("/nodes/{id}/project-state"));
    assert_eq!(
        recorded[0].events,
        vec![
            (Event::Api(state_route, Outcome::Ok), 1),
            (Event::Api(state_route, Outcome::Refused), 1),
            (Event::Api(ApiRoute::OwnRecord, Outcome::Ok), 1),
            (Event::Api(ApiRoute::Closed, Outcome::Refused), 1),
            // The park that went through, under the app's own name for it.
            (Event::ViaToken(common::usage::Action::ProjectParked), 1),
        ]
    );
    let names: Vec<String> = recorded[0].events.iter().map(|(e, _)| e.name()).collect();
    for n in &names {
        assert!(!n.contains(&node.to_string()), "{n}");
        assert!(!n.contains(TOKEN_A), "{n}");
    }
    // Nothing new: nothing written.
    state.flush_api_usage().await;
    assert_eq!(usage.recorded.lock().unwrap().len(), 1);
}

/// Production mounts the API under `/api`, so the matched pattern carries
/// the prefix. Counted without it in mind, every token call was `closed`
/// (found in the production counts, 2026-12-21).
#[tokio::test]
async fn token_calls_are_counted_by_route_where_the_api_is_mounted_under_its_prefix() {
    use common::api_token::Scope;
    use common::usage::{ApiRoute, Event, Outcome};
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead],
    );
    let usage = StubUsageRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    state.usage = Arc::new(usage.clone());
    let node = Uuid::from_u128(AZ_MY_PROJECT);
    for (uri, want) in [
        (format!("/api/nodes/{node}"), StatusCode::OK),
        ("/api/tokens/current".to_string(), StatusCode::OK),
        ("/api/people".to_string(), StatusCode::FORBIDDEN),
    ] {
        let req = Request::builder()
            .method("GET")
            .uri(&uri)
            .header("x-forwarded-for", "127.0.0.1")
            .header("authorization", format!("Bearer {TOKEN_A}"))
            .body(Body::empty())
            .unwrap();
        let app = Router::new().nest("/api", build_router(state.clone()).unwrap());
        let status = app.oneshot(req).await.unwrap().status();
        assert_eq!(status, want, "GET {uri}");
    }
    state.flush_api_usage().await;
    let recorded = usage.recorded.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1);
    let read = ApiRoute::of("GET", Some("/nodes/{id}"));
    assert_eq!(read.as_string(), "GET /nodes/{id}");
    assert_eq!(
        recorded[0].events,
        vec![
            (Event::Api(read, Outcome::Ok), 1),
            (Event::Api(ApiRoute::OwnRecord, Outcome::Ok), 1),
            (Event::Api(ApiRoute::Closed, Outcome::Refused), 1),
        ]
    );
}

/// What a token did is counted under the name the app counts the same
/// thing by (owner request, 2026-12-21: an agent makes most changes now),
/// once per success and never for a refusal.
#[tokio::test]
async fn what_a_token_did_is_counted_under_the_apps_own_action_names() {
    use common::api_token::Scope;
    use common::usage::{Action, Event};
    let tokens = StubTokenRepo::default();
    tokens.add_scoped(
        "test-sub",
        TOKEN_A,
        a_day_from_now(),
        false,
        &[Scope::NodesRead, Scope::NotesWrite, Scope::NodesWrite],
    );
    let usage = StubUsageRepo::default();
    let mut state = test_state();
    state.api_tokens = Arc::new(tokens);
    state.notes = Arc::new(RecordingNoteRepo::default());
    state.usage = Arc::new(usage.clone());
    let edit = az_node(AZ_EDIT_NODE).0;
    let view = az_node(AZ_VIEW_NODE).0;
    let project = Uuid::from_u128(AZ_MY_PROJECT);
    let note = r#"{"body":"from the agent"}"#;
    for (method, uri, body, want) in [
        (
            "POST",
            format!("/nodes/{edit}/notes"),
            note,
            StatusCode::CREATED,
        ),
        (
            "POST",
            format!("/nodes/{edit}/notes"),
            note,
            StatusCode::CREATED,
        ),
        // Refused by the route's own rights check: not done, not counted.
        (
            "POST",
            format!("/nodes/{view}/notes"),
            note,
            StatusCode::FORBIDDEN,
        ),
        // A read is no action.
        ("GET", format!("/nodes/{edit}"), "", StatusCode::OK),
        (
            "PUT",
            format!("/nodes/{project}/project-state"),
            r#"{"state":"parked"}"#,
            StatusCode::OK,
        ),
        // Making active is counted by the app as nothing, so here too.
        (
            "PUT",
            format!("/nodes/{project}/project-state"),
            r#"{"state":"active"}"#,
            StatusCode::OK,
        ),
    ] {
        let (status, text) = token_call_with(state.clone(), method, &uri, TOKEN_A, body).await;
        assert_eq!(status, want, "{method} {uri}: {text}");
    }
    state.flush_api_usage().await;
    let recorded = usage.recorded.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1);
    let did: Vec<(Event, u32)> = recorded[0]
        .events
        .iter()
        .filter(|(e, _)| matches!(e, Event::ViaToken(_)))
        .copied()
        .collect();
    assert_eq!(
        did,
        vec![
            (Event::ViaToken(Action::NoteAdded), 2),
            (Event::ViaToken(Action::ProjectParked), 1),
        ]
    );
}

/// The app with one token of `scopes` for the caller, and the stubs a
/// debrief writes through.
fn debrief_token_state(
    scopes: &[common::api_token::Scope],
) -> (AppState, Arc<StubEventRepo>, Arc<StubDebriefRepo>) {
    let repo = StubTokenRepo::default();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
    let events = Arc::new(StubEventRepo::default());
    events.rows.lock().unwrap().push(stored_event(
        Uuid::from_u128(0xdeb1),
        "test-sub",
        &common::event::EventInput {
            title: "Check-in call".into(),
            on_day: common::when::ymd(2026, 12, 7).unwrap(),
            at_time: None,
            label: Some("call".into()),
            body: None,
            node_id: Some(NodeId(Uuid::from_u128(AZ_MY_PROJECT))),
        },
    ));
    let debriefs = Arc::new(StubDebriefRepo::default());
    let state = AppState {
        events: events.clone(),
        debriefs: debriefs.clone(),
        api_tokens: Arc::new(repo),
        ..test_state()
    };
    (state, events, debriefs)
}

/// #487: a token with `events:write` writes the note of a named call,
/// marked as its own. No Brief, no tasks without `tasks:write`, and the
/// refusal comes before the node is looked at.
#[tokio::test]
async fn a_tokens_debrief_is_a_marked_note_on_a_named_call() {
    use common::api_token::Scope;
    let (state, _, debriefs) = debrief_token_state(&[Scope::EventsWrite]);
    let call = |state: AppState, node: u128, extra: &'static str| async move {
        token_call_with(
            state,
            "POST",
            &format!("/nodes/{}/debrief", Uuid::from_u128(node)),
            TOKEN_A,
            &format!(r#"{{"note":"Agreed.","today":"2026-12-09"{extra}}}"#),
        )
        .await
    };
    const EVENT: &str = r#","event_id":"00000000-0000-0000-0000-00000000deb1""#;
    const WITH_TASK: &str =
        r#","event_id":"00000000-0000-0000-0000-00000000deb1","we_owe":[{"title":"Send it"}]"#;
    const WITH_BRIEF: &str =
        r#","event_id":"00000000-0000-0000-0000-00000000deb1","brief":{"pitch":"New"}"#;

    // The same answer on a node the owner can't see as on their own.
    for node in [AZ_MY_PROJECT, AZ_FOREIGN_NODE] {
        let (status, body) = call(state.clone(), node, "").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(body.contains("event_id"), "{body}");
        let (status, body) = call(state.clone(), node, WITH_BRIEF).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let (status, body) = call(state.clone(), node, WITH_TASK).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("tasks:write"), "{body}");
    }
    // The owner's rights still decide.
    let (status, _) = call(state.clone(), AZ_FOREIGN_NODE, EVENT).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(debriefs.calls.lock().unwrap().is_empty());

    let (status, body) = call(state, AZ_MY_PROJECT, EVENT).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(debriefs.calls.lock().unwrap().len(), 1);
    let via = debriefs.via.lock().unwrap().clone();
    assert!(matches!(via.as_slice(), [Some(_)]), "{via:?}");

    let (state, _, debriefs) = debrief_token_state(&[Scope::EventsWrite, Scope::TasksWrite]);
    let (status, body) = call(state, AZ_MY_PROJECT, WITH_TASK).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(debriefs.calls.lock().unwrap()[0].2.tasks.len(), 1);

    // Without events:write the route is closed, whatever else it holds.
    let (state, _, debriefs) = debrief_token_state(&[Scope::TasksWrite, Scope::NotesWrite]);
    let (status, body) = call(state, AZ_MY_PROJECT, EVENT).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("events:write"), "{body}");
    assert!(debriefs.calls.lock().unwrap().is_empty());
}

/// #487: the mark is the token's owner's own, and a hidden event is a
/// missing one to a token too.
#[tokio::test]
async fn a_token_marks_no_debrief_needed_for_its_owner() {
    use common::api_token::Scope;
    let (state, events, _) = debrief_token_state(&[Scope::EventsWrite]);
    events.rows.lock().unwrap().push(stored_event(
        Uuid::from_u128(0xdeb2),
        "someone-else",
        &common::event::EventInput {
            title: "Theirs".into(),
            on_day: common::when::ymd(2026, 12, 7).unwrap(),
            at_time: None,
            label: None,
            body: None,
            node_id: None,
        },
    ));
    let mark = |m: &'static str, id: u128| {
        let state = state.clone();
        async move {
            let uri = format!("/events/{}/no-debrief-needed", Uuid::from_u128(id));
            token_call_on(state, m, &uri, TOKEN_A).await
        }
    };
    assert_eq!(mark("PUT", 0xdeb1).await.0, StatusCode::NO_CONTENT);
    assert_eq!(mark("DELETE", 0xdeb1).await.0, StatusCode::NO_CONTENT);
    let missing = mark("PUT", AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(mark("PUT", 0xdeb2).await, missing);
    let marks = events.marks.lock().unwrap().clone();
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().all(|(_, who, _)| who == "test-sub"));
}

// ── Files with a token (#488) ────────────────────────────────────────────────

fn upload_request(node: u128) -> axum::http::request::Builder {
    Request::post(format!("/nodes/{}/attachments", Uuid::from_u128(node)))
        .header("content-type", "multipart/form-data; boundary=b")
}

/// The multipart body of a text file of `size` bytes.
fn upload_body(size: usize) -> Body {
    let mut body = b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
        Content-Type: text/plain\r\n\r\n"
        .to_vec();
    body.resize(body.len() + size, b'x');
    body.extend_from_slice(b"\r\n--b--\r\n");
    Body::from(body)
}

/// A file past the app's limit is refused in words that name the limit,
/// and the proxy's limit is the same number.
#[tokio::test]
async fn an_upload_past_the_limit_says_which_limit() {
    use common::attachment::{MAX_BYTES, TOO_LARGE};
    let send = |size: usize| async move {
        let resp = claims_app("/nodes", crate::routes::nodes::router())
            .oneshot(
                upload_request(AZ_MY_PROJECT)
                    .body(upload_body(size))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        (status, body_json(resp).await["error"].clone())
    };
    let (status, why) = send(MAX_BYTES + 1).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(why.as_str().unwrap().ends_with(TOO_LARGE), "{why}");
    // A file under the limit reaches the store (which refuses all here).
    let (status, why) = send(1024).await;
    assert!(status.is_server_error(), "{status} {why}");

    let proxy = format!("client_max_body_size {}m;", MAX_BYTES / 1024 / 1024);
    for conf in [
        include_str!("../../deploy/nginx.prod.conf"),
        include_str!("../../deploy/nginx.conf"),
    ] {
        assert!(conf.contains(&proxy));
    }
}

/// An upload of `size` bytes to `node`, with a token of `scopes`.
async fn token_upload(
    scopes: &[common::api_token::Scope],
    node: u128,
    size: usize,
) -> (StatusCode, String) {
    let repo = StubTokenRepo::default();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
    let mut state = test_state();
    state.api_tokens = Arc::new(repo);
    let req = upload_request(node)
        .header("x-forwarded-for", "127.0.0.1")
        .header("authorization", format!("Bearer {TOKEN_A}"))
        .body(upload_body(size))
        .unwrap();
    let resp = build_router(state).unwrap().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

/// The test store refuses every file, so an upload that passes each check
/// ends as a storage error: that is "let through" here. The e2e suite
/// stores one.
#[tokio::test]
async fn a_token_uploads_only_with_its_scope_its_owners_rights_and_under_its_limit() {
    use common::api_token::{MAX_UPLOAD_BYTES, Scope, UPLOAD_TOO_LARGE};
    let (status, body) =
        token_upload(&[Scope::NodesWrite, Scope::FilesRead], AZ_MY_PROJECT, 10).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("files:write"), "{body}");

    let files = [Scope::FilesWrite];
    for node in [AZ_FOREIGN_NODE, AZ_VIEW_NODE] {
        let (status, _) = token_upload(&files, node, 10).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{node:x}");
    }
    // A token's limit is the app's since #517. The request's own limit is
    // the same number and counts the framing, so it answers first; either
    // way the refusal is a 422 that names the limit.
    let megabytes = format!("{} MB", MAX_UPLOAD_BYTES / 1024 / 1024);
    assert!(UPLOAD_TOO_LARGE.contains(&megabytes));
    let (status, body) = token_upload(&files, AZ_MY_PROJECT, MAX_UPLOAD_BYTES + 1).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains(&megabytes), "{body}");
    // What the old limit refused goes through to the store now.
    let (status, body) = token_upload(&files, AZ_MY_PROJECT, 10 * 1024 * 1024 + 1).await;
    assert!(status.is_server_error(), "{status} {body}");
}

/// A token's `read_upload` limit holds by itself, whatever the route's
/// body limit is: reading stops at it.
#[tokio::test]
async fn a_tokens_upload_is_cut_off_while_it_is_read() {
    use axum::extract::{FromRequest, Multipart};
    let field_of = |size: usize| async move {
        let req = upload_request(AZ_MY_PROJECT)
            .body(upload_body(size))
            .unwrap();
        Multipart::from_request(req, &()).await.unwrap()
    };
    let mut over = field_of(101).await;
    let field = over.next_field().await.unwrap().unwrap();
    let refused = crate::routes::nodes::read_upload(field, Some(100)).await;
    assert!(
        matches!(&refused, Err(crate::error::ApiError::Validation(why)) if why == common::api_token::UPLOAD_TOO_LARGE),
        "{refused:?}"
    );
    let mut fits = field_of(100).await;
    let field = fits.next_field().await.unwrap().unwrap();
    let read = crate::routes::nodes::read_upload(field, Some(100)).await;
    assert_eq!(read.map(|b| b.len()).ok(), Some(100));
}

/// A file is read with `files:read` alone, and only where its owner may:
/// a hidden file is a missing one. No other scope deletes one.
#[tokio::test]
async fn a_token_reads_files_only_with_files_read_and_deletes_none_without_files_delete() {
    use common::api_token::Scope;
    let app = |scopes: &[Scope]| {
        let repo = StubTokenRepo::default();
        repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
        let mut state = test_state();
        state.api_tokens = Arc::new(repo);
        state
    };
    let file = |id: u128| format!("/attachments/{}/download", Uuid::from_u128(id));
    let read = app(&[Scope::FilesRead]);
    let missing = token_call_on(read.clone(), "GET", &file(AZ_MISSING), TOKEN_A).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(
        token_call_on(read.clone(), "GET", &file(AZ_FOREIGN_ATTACHMENT), TOKEN_A).await,
        missing
    );
    let rest = app(&[Scope::NodesRead, Scope::NodesWrite, Scope::FilesWrite]);
    for uri in [
        file(AZ_VIEW_ATTACHMENT),
        format!("/nodes/{}/attachments", Uuid::from_u128(AZ_MY_PROJECT)),
    ] {
        let (status, body) = token_call_on(rest.clone(), "GET", &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("files:read"), "{body}");
    }
    let every_other: Vec<Scope> = Scope::ALL
        .iter()
        .copied()
        .filter(|s| *s != Scope::FilesDelete)
        .collect();
    for id in [AZ_VIEW_ATTACHMENT, AZ_FOREIGN_ATTACHMENT, AZ_MISSING] {
        let uri = format!("/attachments/{}", Uuid::from_u128(id));
        let (status, body) = token_call_on(app(&every_other), "DELETE", &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("files:delete"), "{body}");
    }
}

// ── files:delete (#517) ──────────────────────────────────────────────────────

const AZ_EDIT_ATTACHMENT: u128 = 0xa2_0403;

/// The usual two files, and one on a node the caller may edit. Keeps what
/// was deleted; panics on a delete that got past the rights check.
#[derive(Default)]
struct DeletableAttachments(std::sync::Mutex<Vec<(AttachmentId, serde_json::Value)>>);

#[async_trait]
impl AttachmentRepo for DeletableAttachments {
    async fn create(
        &self,
        _: NodeId,
        _: &str,
        _: &str,
        _: i64,
        _: &str,
    ) -> Result<Attachment, EmberTroveError> {
        unimplemented!()
    }
    async fn list(&self, _: NodeId) -> Result<Vec<Attachment>, EmberTroveError> {
        unimplemented!()
    }
    async fn list_all(&self) -> Result<Vec<Attachment>, EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, id: AttachmentId) -> Result<Attachment, EmberTroveError> {
        if id.0.as_u128() != AZ_EDIT_ATTACHMENT {
            return StubAttachmentRepo.get(id).await;
        }
        Ok(Attachment {
            id,
            node_id: az_node(AZ_EDIT_NODE),
            filename: "old-chart.png".to_string(),
            content_type: "image/png".to_string(),
            size_bytes: 1,
            s3_key: "k".to_string(),
            created_at: Timestamp::now(),
        })
    }
    async fn delete(
        &self,
        id: AttachmentId,
        actor: &crate::repo::activity::ActivityActor,
    ) -> Result<String, EmberTroveError> {
        assert_eq!(
            id.0.as_u128(),
            AZ_EDIT_ATTACHMENT,
            "authorization bypass: a file was deleted past the rights check"
        );
        self.0
            .lock()
            .expect("lock")
            .push((id, actor.metadata.clone()));
        Ok("k".to_string())
    }
}

/// `files:delete` deletes a file where its owner may edit the node, and
/// nowhere else: a hidden file is a missing one, a file on a node the
/// owner only views is refused. Activity says a token did it.
#[tokio::test]
async fn a_files_delete_token_deletes_only_where_its_owner_may_and_activity_says_so() {
    use common::api_token::Scope;
    let (mut state, activity) = tags_token_state(&[Scope::FilesDelete]);
    let files = Arc::new(DeletableAttachments::default());
    state.attachments = files.clone();
    let delete = |id: u128| {
        let state = state.clone();
        async move {
            let uri = format!("/attachments/{}", Uuid::from_u128(id));
            token_call_on(state, "DELETE", &uri, TOKEN_A).await
        }
    };
    let missing = delete(AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(delete(AZ_FOREIGN_ATTACHMENT).await, missing);
    assert_eq!(delete(AZ_VIEW_ATTACHMENT).await.0, StatusCode::FORBIDDEN);
    assert!(files.0.lock().unwrap().is_empty());
    assert!(activity.0.lock().unwrap().is_empty());

    let (status, body) = delete(AZ_EDIT_ATTACHMENT).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // The repo writes the line with the delete, in one transaction (the
    // Postgres test holds that); the route tells it a token is deleting.
    let deleted = files.0.lock().unwrap().clone();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].1["via_token"], true);
    assert!(activity.0.lock().unwrap().is_empty());

    // The scope deletes and does nothing else with files.
    for (m, uri) in [
        (
            "GET",
            format!(
                "/attachments/{}/download",
                Uuid::from_u128(AZ_EDIT_ATTACHMENT)
            ),
        ),
        (
            "GET",
            format!("/nodes/{}/attachments", Uuid::from_u128(AZ_EDIT_NODE)),
        ),
    ] {
        let (status, body) = token_call_on(state.clone(), m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {body}");
    }
}

// ── edges:delete (#567) ──────────────────────────────────────────────────────

/// `edges:delete` removes a link exactly where its owner could in the app:
/// a home from the child's side, nothing from a node they only view, never
/// a wiki link, and a link between two nodes they can't see is a missing
/// one. It opens no other way of taking links away, and `edges:write`
/// still removes nothing.
#[tokio::test]
async fn an_edges_delete_token_removes_a_link_only_where_its_owner_may() {
    use common::api_token::Scope;
    let (state, _) = tags_token_state(&[Scope::EdgesDelete]);
    let delete = |edge: u128| {
        let state = state.clone();
        async move {
            let uri = format!("/edges/{}", Uuid::from_u128(edge));
            token_call_on(state, "DELETE", &uri, TOKEN_A).await
        }
    };
    // The owner edits the child (their Project), not the home: a node is
    // freed from its home so that it can be given another.
    let (status, body) = delete(AZ_FOREIGN_HOME_EDGE).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        delete(AZ_FOREIGN_RELATED_EDGE).await.0,
        StatusCode::NO_CONTENT
    );
    // Someone else's link into the owner's Project, and a link between a
    // stranger's node and one the owner only views: the session's refusals.
    assert_eq!(delete(AZ_FOREIGN_LINK_EDGE).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        delete(AZ_STRANGERS_RELATED_EDGE).await.0,
        StatusCode::FORBIDDEN
    );
    // A link the owner can see neither end of reads as no link at all.
    let missing = delete(AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(delete(AZ_HIDDEN_EDGE).await, missing);
    // A wiki link follows the text (the stub panics if one is deleted).
    let (status, body) = delete(AZ_MY_WIKI_EDGE).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Nothing else that removes or changes links, and it makes none.
    let id = Uuid::from_u128(AZ_MY_PROJECT);
    for (m, uri) in [
        ("POST", "/edges".to_string()),
        ("GET", "/edges".to_string()),
        (
            "POST",
            format!(
                "/edges/{}/convert",
                Uuid::from_u128(AZ_FOREIGN_RELATED_EDGE)
            ),
        ),
        ("PUT", format!("/nodes/{id}/home")),
        ("DELETE", format!("/nodes/{id}/edges/not-shown")),
        ("DELETE", format!("/nodes/{id}")),
    ] {
        let (status, body) = token_call_on(state.clone(), m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {body}");
    }

    // `edges:write` creates and never removes (owner decision, 2026-12-06).
    let (writer, _) = tags_token_state(&[Scope::EdgesWrite]);
    let uri = format!("/edges/{}", Uuid::from_u128(AZ_FOREIGN_HOME_EDGE));
    let (status, body) = token_call_on(writer, "DELETE", &uri, TOKEN_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("edges:delete"), "{body}");
}

// ── tasks:delete (#572) ──────────────────────────────────────────────────────

/// `tasks:delete` deletes a task exactly where its owner could in the app:
/// on a node they edit, whoever wrote it; never on a node they only view,
/// and a task on a node they can't see is a missing one, their own
/// included. It restores nothing and opens nothing else of tasks.
#[tokio::test]
async fn a_tasks_delete_token_deletes_a_task_only_where_its_owner_may() {
    use common::api_token::Scope;
    let (state, _) = tags_token_state(&[Scope::TasksDelete]);
    let delete = |task: u128| {
        let state = state.clone();
        async move {
            let uri = format!("/tasks/{}", Uuid::from_u128(task));
            token_call_on(state, "DELETE", &uri, TOKEN_A).await
        }
    };
    // The owner's own task on their Project, and someone else's on a node
    // the owner edits: a task follows its node.
    let (status, body) = delete(AZ_MY_TASK).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(delete(AZ_EDIT_TASK).await.0, StatusCode::NO_CONTENT);
    // A node the owner only views, their own task there included: the
    // session's refusal. (The stub panics if such a delete reaches it.)
    assert_eq!(delete(AZ_VIEW_TASK).await.0, StatusCode::FORBIDDEN);
    assert_eq!(delete(AZ_DEMOTED_TASK).await.0, StatusCode::FORBIDDEN);
    // On a node the owner can't see, a task reads as no task at all.
    let missing = delete(AZ_MISSING).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert_eq!(delete(AZ_FOREIGN_TASK).await, missing);
    assert_eq!(delete(AZ_REVOKED_TASK).await, missing);

    // Nothing else of tasks: no restore, change, reorder or dependency.
    let task = Uuid::from_u128(AZ_MY_TASK);
    let other = Uuid::from_u128(AZ_MY_OTHER_TASK);
    let project = Uuid::from_u128(AZ_TASKS_PROJECT);
    for (m, uri) in [
        ("POST", format!("/tasks/{task}/restore")),
        ("PATCH", format!("/tasks/{task}")),
        ("POST", "/tasks".to_string()),
        ("POST", format!("/nodes/{project}/tasks")),
        ("GET", format!("/nodes/{project}/tasks")),
        ("PUT", "/tasks/reorder".to_string()),
        ("POST", format!("/tasks/{task}/dependencies")),
        ("DELETE", format!("/tasks/{task}/dependencies/{other}")),
        ("DELETE", format!("/tasks/{task}/dependencies/not-shown")),
        ("DELETE", format!("/nodes/{project}")),
    ] {
        let (status, body) = token_call_on(state.clone(), m, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}: {body}");
    }
}

// ── Deleting saved versions (2026-12-25) ─────────────────────────────────────

/// What a delete asked for: the node, which versions, the actor's metadata.
type VersionDelete = (NodeId, crate::repo::node_version::Which, serde_json::Value);

/// Keeps what was asked to be deleted; panics on a delete for a node the
/// caller doesn't own.
#[derive(Default)]
struct DeletableVersions(std::sync::Mutex<Vec<VersionDelete>>);

#[async_trait]
impl NodeVersionRepo for DeletableVersions {
    async fn list_all(&self) -> Result<Vec<common::node_version::NodeVersion>, EmberTroveError> {
        unimplemented!()
    }
    async fn record(&self, _: NodeId, _: &str, _: &str) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn list(
        &self,
        _: NodeId,
        _: i64,
        _: i64,
    ) -> Result<Vec<common::node_version::NodeVersion>, EmberTroveError> {
        unimplemented!()
    }
    async fn get(
        &self,
        _: common::id::NodeVersionId,
    ) -> Result<common::node_version::NodeVersion, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(
        &self,
        node: NodeId,
        which: crate::repo::node_version::Which,
        actor: &crate::repo::activity::ActivityActor,
    ) -> Result<u64, EmberTroveError> {
        assert_eq!(
            node.0.as_u128(),
            AZ_OWNED_NODE,
            "authorization bypass: versions were deleted past the rights check"
        );
        let mut asked = self.0.lock().expect("lock");
        asked.push((node, which, actor.metadata.clone()));
        Ok(3)
    }
}

/// Only an owner of the node deletes its versions: an editor may change the
/// body, and the versions are the owner's way back from that. A stranger's
/// node and a missing one answer alike. With a token it takes
/// `versions:delete`, and no other scope, `nodes:write` included.
#[tokio::test]
async fn only_a_nodes_owner_deletes_versions_and_a_token_only_with_its_own_scope() {
    use crate::repo::node_version::Which;
    use common::{api_token::Scope, id::NodeVersionId};
    let version = Uuid::from_u128(0xa2_0777);
    let uris = |node: u128| {
        let node = Uuid::from_u128(node);
        [
            format!("/nodes/{node}/versions/{version}"),
            format!("/nodes/{node}/versions?through={version}"),
        ]
    };
    let state_with = |scopes: &[Scope]| {
        let (mut state, _) = tags_token_state(scopes);
        let versions = Arc::new(DeletableVersions::default());
        state.node_versions = versions.clone();
        (state, versions)
    };

    // A session: the owner, and nobody else.
    let (state, versions) = state_with(&[]);
    let app = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    for uri in [AZ_EDIT_NODE, AZ_VIEW_NODE, AZ_FOREIGN_NODE, AZ_MISSING]
        .into_iter()
        .flat_map(uris)
    {
        let status = send_to(&app, "DELETE", &uri, "").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(versions.0.lock().unwrap().is_empty());
    let [one, through] = uris(AZ_OWNED_NODE);
    assert_eq!(
        send_to(&app, "DELETE", &one, "").await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(send_to(&app, "DELETE", &through, "").await, StatusCode::OK);
    // Which versions is always said, never "all of them".
    let bare = format!("/nodes/{}/versions", Uuid::from_u128(AZ_OWNED_NODE));
    assert_eq!(
        send_to(&app, "DELETE", &bare, "").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    {
        let asked = versions.0.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0].1, Which::One(NodeVersionId(version)));
        assert_eq!(asked[1].1, Which::Through(NodeVersionId(version)));
        assert!(asked.iter().all(|a| a.2.get("via_token").is_none()));
    }

    // Every scope but its own: refused, and nothing asked of the repo.
    let others: Vec<Scope> = Scope::ALL
        .iter()
        .copied()
        .filter(|s| *s != Scope::VersionsDelete)
        .collect();
    let (state, versions) = state_with(&others);
    for uri in uris(AZ_OWNED_NODE) {
        let (status, body) = token_call_on(state.clone(), "DELETE", &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {body}");
        assert!(body.contains("versions:delete"), "{body}");
    }
    assert!(versions.0.lock().unwrap().is_empty());

    // With it: the owner's rights still decide, and Activity is told.
    let (state, versions) = state_with(&[Scope::VersionsDelete]);
    for uri in [AZ_EDIT_NODE, AZ_FOREIGN_NODE].into_iter().flat_map(uris) {
        let (status, body) = token_call_on(state.clone(), "DELETE", &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {body}");
        assert!(!body.contains("versions:delete"), "{body}");
    }
    let (status, body) = token_call_on(state.clone(), "DELETE", &one, TOKEN_A).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = token_call_on(state, "DELETE", &through, TOKEN_A).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, r#"{"deleted":3}"#)
    );
    let asked = versions.0.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|a| a.2["via_token"] == true));
}

// ── tags:write (#507) ────────────────────────────────────────────────────────

/// Keeps what Activity was told, metadata included.
#[derive(Default)]
struct TagActivity(std::sync::Mutex<Vec<(ActivityAction, serde_json::Value)>>);

#[async_trait]
impl ActivityRepo for TagActivity {
    async fn record(
        &self,
        _: NodeId,
        _: &str,
        action: ActivityAction,
        metadata: serde_json::Value,
    ) -> Result<(), EmberTroveError> {
        self.0.lock().expect("lock").push((action, metadata));
        Ok(())
    }
    async fn list(
        &self,
        _: NodeId,
        _: i64,
        _: Option<common::activity::ActivityScope>,
    ) -> Result<Vec<ActivityEntry>, EmberTroveError> {
        Ok(vec![])
    }
    async fn list_recent_for_owner(
        &self,
        _: &str,
        _: Timestamp,
        _: i64,
    ) -> Result<Vec<common::activity::RecentActivityEntry>, EmberTroveError> {
        Ok(vec![])
    }
    async fn list_all(&self) -> Result<Vec<common::activity::ActivityRecord>, EmberTroveError> {
        Ok(vec![])
    }
    async fn latest_of(
        &self,
        _: NodeId,
        _: ActivityAction,
    ) -> Result<Option<ActivityEntry>, EmberTroveError> {
        Ok(None)
    }
}

fn tags_token_state(scopes: &[common::api_token::Scope]) -> (AppState, Arc<TagActivity>) {
    let repo = StubTokenRepo::default();
    repo.add_scoped("test-sub", TOKEN_A, a_day_from_now(), false, scopes);
    let activity = Arc::new(TagActivity::default());
    let mut state = test_state();
    state.api_tokens = Arc::new(repo);
    state.activity = activity.clone();
    (state, activity)
}

#[tokio::test]
async fn a_tags_write_token_creates_and_attaches_its_owners_tags_and_nothing_more() {
    use common::api_token::Scope;
    let (state, activity) = tags_token_state(&[Scope::TagsWrite]);
    let id = |n: u128| Uuid::from_u128(n);
    let on = |node: u128, tag: u128| format!("/nodes/{}/tags/{}", id(node), id(tag));

    // Create: the tag is the token's owner's.
    let (status, body) = token_call_with(
        state.clone(),
        "POST",
        "/tags",
        TOKEN_A,
        r##"{"name":"partners","color":"#3b82f6"}"##,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let made: Tag = serde_json::from_str(&body).expect("a tag");
    assert_eq!(made.owner_id, "test-sub");

    // Attach and detach on a node it may edit, each said in Activity as
    // a token's, without the token's name.
    for method in ["POST", "DELETE"] {
        let (status, body) = token_call_on(
            state.clone(),
            method,
            &on(AZ_OWNED_NODE, AZ_MY_TAG),
            TOKEN_A,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{method}: {body}");
    }
    let said = activity.0.lock().expect("lock").clone();
    assert_eq!(
        said.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>(),
        vec![ActivityAction::TagAdded, ActivityAction::TagRemoved]
    );
    for (_, metadata) in &said {
        assert_eq!(metadata["via_token"], true, "{metadata}");
        assert_eq!(metadata["tag_id"], serde_json::json!(id(AZ_MY_TAG)));
        // Never the token's name: Activity is read by every viewer.
        assert!(metadata.get("via_token_name").is_none(), "{metadata}");
    }

    // The app's own checks still hold: someone else's tag reads as a
    // missing one (the stub panics if it is attached), and a node the
    // owner only views is refused.
    let (foreign, foreign_body) = token_call_on(
        state.clone(),
        "POST",
        &on(AZ_OWNED_NODE, AZ_FOREIGN_TAG),
        TOKEN_A,
    )
    .await;
    let (missing, missing_body) =
        token_call_on(state.clone(), "POST", &on(AZ_OWNED_NODE, 0xDEAD), TOKEN_A).await;
    assert_eq!(foreign, StatusCode::NOT_FOUND);
    assert_eq!(missing, StatusCode::NOT_FOUND);
    assert_eq!(
        foreign_body.replace(&id(AZ_FOREIGN_TAG).to_string(), "X"),
        missing_body.replace(&id(0xDEAD).to_string(), "X")
    );
    for method in ["POST", "DELETE"] {
        let (status, _) =
            token_call_on(state.clone(), method, &on(AZ_VIEW_NODE, AZ_MY_TAG), TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}");
    }

    // Taking a tag off follows the same rule (the stub panics if it is
    // taken off): on a node the owner only edits, someone else's tag is
    // the missing one, and Activity is told nothing.
    let before = activity.0.lock().expect("lock").len();
    let (foreign, foreign_body) = token_call_on(
        state.clone(),
        "DELETE",
        &on(AZ_EDIT_NODE, AZ_FOREIGN_TAG),
        TOKEN_A,
    )
    .await;
    let (missing, missing_body) =
        token_call_on(state.clone(), "DELETE", &on(AZ_EDIT_NODE, 0xDEAD), TOKEN_A).await;
    assert_eq!(foreign, StatusCode::NOT_FOUND, "{foreign_body}");
    assert_eq!(missing, StatusCode::NOT_FOUND, "{missing_body}");
    assert_eq!(
        foreign_body.replace(&id(AZ_FOREIGN_TAG).to_string(), "X"),
        missing_body.replace(&id(0xDEAD).to_string(), "X")
    );
    assert_eq!(activity.0.lock().expect("lock").len(), before);
    // Its own tag comes off there, and any tag off a node it owns.
    for uri in [
        on(AZ_EDIT_NODE, AZ_MY_TAG),
        on(AZ_OWNED_NODE, AZ_FOREIGN_TAG),
    ] {
        let (status, body) = token_call_on(state.clone(), "DELETE", &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {body}");
    }

    // Closed to it: a tag's rename and delete, and reading the tags.
    for (method, uri) in [
        ("PUT", format!("/tags/{}", id(AZ_MY_TAG))),
        ("DELETE", format!("/tags/{}", id(AZ_MY_TAG))),
        ("GET", "/tags".to_string()),
    ] {
        let (status, body) = token_call_on(state.clone(), method, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
    }

    // No other scope writes a tag.
    let others: Vec<Scope> = Scope::ALL
        .iter()
        .copied()
        .filter(|s| *s != Scope::TagsWrite)
        .collect();
    let (state, activity) = tags_token_state(&others);
    for (method, uri) in [
        ("POST", "/tags".to_string()),
        ("POST", on(AZ_OWNED_NODE, AZ_MY_TAG)),
        ("DELETE", on(AZ_OWNED_NODE, AZ_MY_TAG)),
    ] {
        let (status, body) = token_call_on(state.clone(), method, &uri, TOKEN_A).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
    }
    assert!(activity.0.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn a_tag_put_on_in_the_app_is_not_marked_as_a_tokens() {
    let activity = Arc::new(TagActivity::default());
    let mut state = test_state();
    state.activity = activity.clone();
    let app = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    let uri = format!(
        "/nodes/{}/tags/{}",
        Uuid::from_u128(AZ_OWNED_NODE),
        Uuid::from_u128(AZ_MY_TAG)
    );
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let said = activity.0.lock().expect("lock").clone();
    assert_eq!(said.len(), 1);
    assert!(said[0].1.get("via_token").is_none(), "{}", said[0].1);
}

/// A session's DELETE of a tag from a node, with what Activity was told.
async fn take_tag_off(node: u128, tag: u128) -> (StatusCode, String, usize) {
    let activity = Arc::new(TagActivity::default());
    let mut state = test_state();
    state.activity = activity.clone();
    let app = Router::new()
        .nest("/nodes", crate::routes::nodes::router())
        .layer(axum::Extension(fake_claims()))
        .with_state(state);
    let resp = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!(
                    "/nodes/{}/tags/{}",
                    Uuid::from_u128(node),
                    Uuid::from_u128(tag)
                ))
                .header("x-forwarded-for", "127.0.0.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let said = activity.0.lock().expect("lock").len();
    (status, String::from_utf8_lossy(&body).into_owned(), said)
}

#[tokio::test]
async fn a_tag_comes_off_only_for_its_owner_or_the_nodes_owner() {
    // An editor of someone's node: their own tag comes off.
    let (status, body, said) = take_tag_off(AZ_EDIT_NODE, AZ_MY_TAG).await;
    assert_eq!((status, said), (StatusCode::NO_CONTENT, 1), "{body}");

    // Someone else's tag does not (the stub panics if it does), and it
    // reads exactly like a tag that doesn't exist. Nothing is logged.
    let (foreign, foreign_body, said) = take_tag_off(AZ_EDIT_NODE, AZ_FOREIGN_TAG).await;
    let (missing, missing_body, _) = take_tag_off(AZ_EDIT_NODE, 0xDEAD).await;
    assert_eq!(
        (foreign, said),
        (StatusCode::NOT_FOUND, 0),
        "{foreign_body}"
    );
    assert_eq!(missing, StatusCode::NOT_FOUND, "{missing_body}");
    assert_eq!(
        foreign_body.replace(&Uuid::from_u128(AZ_FOREIGN_TAG).to_string(), "X"),
        missing_body.replace(&Uuid::from_u128(0xDEAD).to_string(), "X")
    );

    // An owner of the node takes any tag off it: a co-editor's tag must
    // never be stuck on their node.
    let (status, body, said) = take_tag_off(AZ_OWNED_NODE, AZ_FOREIGN_TAG).await;
    assert_eq!((status, said), (StatusCode::NO_CONTENT, 1), "{body}");

    // A viewer takes nothing off, whoever's tag it is: 403 before the
    // tag is looked at.
    for tag in [AZ_MY_TAG, AZ_FOREIGN_TAG] {
        let (status, _, said) = take_tag_off(AZ_VIEW_NODE, tag).await;
        assert_eq!((status, said), (StatusCode::FORBIDDEN, 0));
    }
}
