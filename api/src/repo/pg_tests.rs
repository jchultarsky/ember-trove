//! Repo-layer tests against a real PostgreSQL (v2.23.0 "trust the suite").
//!
//! The stub-backed router tests in `crate::tests` prove handler logic; nothing
//! there executes the actual SQL. Each test here runs against its own
//! freshly-created, fully-migrated database via `#[sqlx::test]`.
//!
//! Gated behind the `pg-tests` cargo feature so the default
//! `cargo test --workspace --exclude ui` (and the pre-push hook) needs no
//! database. Run locally with a throwaway Postgres:
//!
//! ```text
//! docker run -d --name pg-repo-tests -e POSTGRES_USER=ember_trove \
//!   -e POSTGRES_PASSWORD=ember_trove_dev -e POSTGRES_DB=ember_trove \
//!   -p 55432:5432 postgres:16-alpine
//! DATABASE_URL=postgres://ember_trove:ember_trove_dev@localhost:55432/ember_trove \
//!   cargo test -p api --features pg-tests
//! ```
//!
//! CI runs these in the `repo tests (postgres)` job.

use common::when::{Date, Duration, Timestamp};
use common::{
    EmberTroveError,
    node::{CreateNodeRequest, Node, NodeType},
    task::{CreateTaskRequest, TaskStatus, UpdateTaskRequest},
};
use sqlx::PgPool;

use super::{
    edge::{EdgeRepo, PgEdgeRepo},
    editor_pref::{EditorPrefRepo, PgEditorPrefRepo},
    graph::{GraphRepo, PgGraphRepo},
    node::{NodeRepo, PgNodeRepo},
    note::{NoteRepo, PgNoteRepo},
    permission::{PermissionRepo, PgPermissionRepo},
    search::{PgSearchRepo, SearchRepo},
    task::{PgTaskRepo, TaskRepo},
};

fn node_req(title: &str) -> CreateNodeRequest {
    CreateNodeRequest {
        title: title.to_string(),
        node_type: NodeType::Article,
        body: Some("pg test body".to_string()),
        metadata: serde_json::json!({}),
        status: None,
        project_status: None,
        template_id: None,
    }
}

fn task_req(title: &str) -> CreateTaskRequest {
    CreateTaskRequest {
        title: title.to_string(),
        node_id: None,
        status: None,
        priority: None,
        focus_date: None,
        due_date: None,
    }
}

// Fixture helper, not a #[test] fn, so clippy's allow-expect-in-tests
// doesn't reach it: a failed fixture must fail the test that called it.
#[allow(clippy::expect_used)]
async fn create_node(pool: &PgPool, owner: &str, title: &str) -> Node {
    PgNodeRepo::new(pool.clone())
        .create(owner, node_req(title))
        .await
        .expect("node create")
}

// ── The graph's nodes (performance P1) ───────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn graph_nodes_follow_the_node_list_scope_and_carry_no_body(pool: PgPool) {
    let graph = PgGraphRepo::new(pool.clone());
    let mine = create_node(&pool, "owner-a", "A long").await;
    let archived = create_node(&pool, "owner-a", "A archived").await;
    let private = create_node(&pool, "owner-b", "B private").await;
    let shared = create_node(&pool, "owner-b", "B shared").await;
    // An 18 KB body (prod's largest), led by a heading the preview skips.
    let long = format!("# Heading\n\n{}", "word ".repeat(3_600));
    sqlx::query("UPDATE nodes SET body = $2 WHERE id = $1")
        .bind(mine.id.0)
        .bind(&long)
        .execute(&pool)
        .await
        .expect("body");
    sqlx::query("UPDATE nodes SET status = 'archived' WHERE id = $1")
        .bind(archived.id.0)
        .execute(&pool)
        .await
        .expect("archive");
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by)
         VALUES ($1, 'owner-a', 'viewer', 'owner-b')",
    )
    .bind(shared.id.0)
    .execute(&pool)
    .await
    .expect("share");
    let tag: (uuid::Uuid,) = sqlx::query_as(
        "INSERT INTO tags (owner_id, name, color) VALUES ('owner-a', 'red', '#ff0000') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("tag");
    sqlx::query("INSERT INTO node_tags (node_id, tag_id) VALUES ($1, $2)")
        .bind(mine.id.0)
        .bind(tag.0)
        .execute(&pool)
        .await
        .expect("tag a node");

    let a = graph.list_nodes(Some("owner-a")).await.expect("a's graph");
    let ids: std::collections::HashSet<_> = a.iter().map(|n| n.id).collect();
    assert!(
        ids.contains(&mine.id) && ids.contains(&archived.id),
        "own, archived too"
    );
    assert!(
        ids.contains(&shared.id),
        "a node shared with A is on A's graph"
    );
    assert!(!ids.contains(&private.id), "B's private node never is");
    assert_eq!(a.len(), 3);

    let m = a.iter().find(|n| n.id == mine.id).unwrap();
    let preview = m.preview.as_deref().unwrap_or_default();
    assert!(
        preview.starts_with("word word"),
        "the heading is skipped: {preview}"
    );
    assert_eq!(
        preview.chars().count(),
        101,
        "100 characters and the ellipsis"
    );
    assert_eq!(
        m.tags,
        vec![common::graph::GraphTag {
            id: common::id::TagId(tag.0),
            color: "#ff0000".to_string()
        }]
    );
    let arch = a.iter().find(|n| n.id == archived.id).unwrap();
    assert_eq!(arch.status, common::node::NodeStatus::Archived);

    // An admin (None) sees every node.
    let all = graph.list_nodes(None).await.expect("all");
    assert_eq!(all.len(), 4);
}

// ── Node owner-scoping ────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn node_list_all_for_owner_scopes_to_owner(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let mine = create_node(&pool, "owner-a", "A's node").await;
    let _theirs = create_node(&pool, "owner-b", "B's node").await;

    let scoped = repo
        .list_all_for_owner("owner-a")
        .await
        .expect("scoped list");
    assert_eq!(
        scoped.iter().map(|n| n.id).collect::<Vec<_>>(),
        vec![mine.id],
        "owner-scoped list must contain exactly the owner's node"
    );

    let all = repo.list_all().await.expect("admin list");
    assert_eq!(all.len(), 2, "unscoped list must see both owners' nodes");
}

// ── Cross-owner isolation (hotfix: wiki links, edges, permissions, graph) ────

#[sqlx::test(migrations = "../migrations")]
async fn wikilink_titles_resolve_only_to_nodes_the_owner_can_see(pool: PgPool) {
    let nodes = PgNodeRepo::new(pool.clone());
    let mine = create_node(&pool, "owner-a", "Plan").await;
    let theirs = create_node(&pool, "owner-b", "Journal").await;
    // Same title under another owner must never win either.
    create_node(&pool, "owner-b", "Plan").await;

    let shared = create_node(&pool, "owner-b", "Shared Spec").await;
    PgPermissionRepo::new(pool.clone())
        .grant(
            shared.id,
            "owner-b",
            common::permission::GrantPermissionRequest {
                subject_id: "owner-a".to_string(),
                role: common::permission::PermissionRole::Viewer,
            },
        )
        .await
        .expect("share");

    let titles = ["plan", "journal", "shared spec"].map(String::from);
    let found = nodes
        .find_ids_by_titles("owner-a", &titles)
        .await
        .expect("resolve");
    // Own node wins over another owner's same-titled node.
    assert_eq!(found.get("plan"), Some(&mine.id));
    // Regression: `[[Journal]]` used to resolve to another owner's PRIVATE node.
    assert!(!found.contains_key("journal"), "resolved {:?}", theirs.id);
    // No regression: links into nodes deliberately shared with A still resolve.
    assert_eq!(found.get("shared spec"), Some(&shared.id));
}

#[sqlx::test(migrations = "../migrations")]
async fn node_title_lookup_matches_titles_ranked_and_stays_scoped(pool: PgPool) {
    let nodes = PgNodeRepo::new(pool.clone());
    // A body mention is not a title match (the picker bug: full-text search
    // listed every node *mentioning* the word, alphabetically).
    nodes
        .create(
            "owner-a",
            CreateNodeRequest {
                body: Some("Talked with Physna today.".to_string()),
                ..node_req("Acme meeting")
            },
        )
        .await
        .expect("create");
    create_node(&pool, "owner-a", "About Physna").await;
    create_node(&pool, "owner-a", "Physna roadmap").await;
    create_node(&pool, "owner-a", "Physna").await;
    create_node(&pool, "owner-a", "100% done_list").await;
    create_node(&pool, "owner-b", "Physna secret").await;
    let shared = create_node(&pool, "owner-b", "Physna shared").await;
    PgPermissionRepo::new(pool.clone())
        .grant(
            shared.id,
            "owner-b",
            common::permission::GrantPermissionRequest {
                subject_id: "owner-a".to_string(),
                role: common::permission::PermissionRole::Viewer,
            },
        )
        .await
        .expect("share");

    let titles = |hits: Vec<common::node::NodeLookupHit>| -> Vec<String> {
        hits.into_iter().map(|h| h.title).collect()
    };
    // Exact first, then prefix, then any other title match; never a body
    // match, never another owner's unshared node.
    let hits = nodes
        .lookup_titles(Some("owner-a"), "physna", 8, None)
        .await
        .expect("lookup");
    assert_eq!(
        titles(hits),
        ["Physna", "Physna roadmap", "Physna shared", "About Physna"]
    );
    // Partial words match (full-text search returned nothing for these).
    let hits = nodes
        .lookup_titles(Some("owner-a"), " Phy ", 8, None)
        .await
        .expect("lookup");
    assert_eq!(
        titles(hits),
        ["Physna", "Physna roadmap", "Physna shared", "About Physna"]
    );
    assert_eq!(
        nodes
            .lookup_titles(Some("owner-a"), "physna", 2, None)
            .await
            .expect("lookup")
            .len(),
        2
    );
    // LIKE metacharacters are literal.
    assert_eq!(
        titles(
            nodes
                .lookup_titles(Some("owner-a"), "%", 8, None)
                .await
                .expect("lookup")
        ),
        ["100% done_list"]
    );
    assert_eq!(
        titles(
            nodes
                .lookup_titles(Some("owner-a"), "e_l", 8, None)
                .await
                .expect("lookup")
        ),
        ["100% done_list"]
    );
    assert!(
        nodes
            .lookup_titles(Some("owner-a"), "   ", 8, None)
            .await
            .expect("lookup")
            .is_empty()
    );
    // Admin (no subject) sees every owner's titles.
    let all = titles(
        nodes
            .lookup_titles(None, "physna", 8, None)
            .await
            .expect("lookup"),
    );
    assert!(all.contains(&"Physna secret".to_string()));
}

#[sqlx::test(migrations = "../migrations")]
async fn neighbors_backlinks_and_edges_hide_nodes_the_caller_cannot_see(pool: PgPool) {
    let nodes = PgNodeRepo::new(pool.clone());
    let edges = PgEdgeRepo::new(pool.clone());
    let a = create_node(&pool, "owner-a", "A source").await;
    let a2 = create_node(&pool, "owner-a", "A own target").await;
    let b = create_node(&pool, "owner-b", "B private").await;
    // Simulate a pre-hotfix cross-owner link plus a legitimate own link.
    edges
        .sync_wikilinks(a.id, &[a2.id, b.id])
        .await
        .expect("edges");
    edges
        .sync_wikilinks(b.id, &[a.id])
        .await
        .expect("back edge");

    let ids = |v: Vec<common::node::Node>| v.into_iter().map(|n| n.id).collect::<Vec<_>>();
    let n = ids(nodes
        .neighbors(a.id, Some("owner-a"))
        .await
        .expect("neighbors"));
    assert_eq!(n, vec![a2.id], "B's node (and body) must not leak to A");
    let bl = ids(nodes
        .backlinks(a.id, Some("owner-a"))
        .await
        .expect("backlinks"));
    assert!(bl.is_empty(), "B's linking node must not leak to A");
    let e = edges
        .list_for_node_with_titles(a.id, Some("owner-a"))
        .await
        .expect("edges with titles");
    assert!(e.iter().all(|e| e.source_id != b.id && e.target_id != b.id));
    assert_eq!(e.len(), 1);

    // Sharing B with owner-a makes it visible; admins (None) see everything.
    PgPermissionRepo::new(pool.clone())
        .grant(
            b.id,
            "owner-b",
            common::permission::GrantPermissionRequest {
                subject_id: "owner-a".to_string(),
                role: common::permission::PermissionRole::Viewer,
            },
        )
        .await
        .expect("share");
    assert_eq!(
        nodes
            .neighbors(a.id, Some("owner-a"))
            .await
            .expect("n")
            .len(),
        2
    );
    assert_eq!(nodes.neighbors(a.id, None).await.expect("admin").len(), 2);
}

#[sqlx::test(migrations = "../migrations")]
async fn migration_033_drops_only_wikilinks_into_unshared_nodes(pool: PgPool) {
    let edges = PgEdgeRepo::new(pool.clone());
    let a = create_node(&pool, "owner-a", "A").await;
    let a2 = create_node(&pool, "owner-a", "A2").await;
    let b = create_node(&pool, "owner-b", "B").await;
    let shared = create_node(&pool, "owner-b", "B shared").await;
    PgPermissionRepo::new(pool.clone())
        .grant(
            shared.id,
            "owner-b",
            common::permission::GrantPermissionRequest {
                subject_id: "owner-a".to_string(),
                role: common::permission::PermissionRole::Editor,
            },
        )
        .await
        .expect("share");
    edges
        .sync_wikilinks(a.id, &[a2.id, b.id, shared.id])
        .await
        .expect("wiki edges");
    // An explicit (user-created) cross-owner edge is left to the read filter.
    edges
        .create(common::edge::CreateEdgeRequest {
            source_id: a.id,
            target_id: b.id,
            edge_type: common::edge::EdgeType::References,
            label: None,
        })
        .await
        .expect("explicit edge");

    sqlx::raw_sql(include_str!(
        "../../../migrations/033_drop_cross_owner_wikilinks.sql"
    ))
    .execute(&pool)
    .await
    .expect("re-run cleanup");

    let mut left: Vec<(uuid::Uuid, String)> = sqlx::query_as(
        "SELECT target_id, edge_type::text FROM edges WHERE source_id = $1 ORDER BY edge_type",
    )
    .bind(a.id.0)
    .fetch_all(&pool)
    .await
    .expect("edges");
    // Kept: the explicit edge, the own-node link, and the link into a node
    // shared with A (user data). Dropped: only the link into B's private node.
    let mut expected = vec![
        (b.id.0, "references".to_string()),
        (a2.id.0, "wiki_link".to_string()),
        (shared.id.0, "wiki_link".to_string()),
    ];
    left.sort();
    expected.sort();
    assert_eq!(left, expected);

    // Reversible: exactly the removed row is archived, and the documented
    // undo statement restores it.
    let archived: Vec<(uuid::Uuid,)> =
        sqlx::query_as("SELECT target_id FROM edges_removed_033 WHERE source_id = $1")
            .bind(a.id.0)
            .fetch_all(&pool)
            .await
            .expect("archive");
    assert_eq!(archived, vec![(b.id.0,)]);
    sqlx::query(
        "INSERT INTO edges (id, source_id, target_id, edge_type, label, created_at)
         SELECT id, source_id, target_id, edge_type, label, created_at
         FROM edges_removed_033 ON CONFLICT (id) DO NOTHING",
    )
    .execute(&pool)
    .await
    .expect("undo");
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM edges WHERE source_id = $1 AND edge_type = 'wiki_link'",
    )
    .bind(a.id.0)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(n, 3, "undo restores the archived wiki link");
}

#[sqlx::test(migrations = "../migrations")]
async fn edge_create_rejects_a_duplicate_source_target_type(pool: PgPool) {
    use common::edge::{CreateEdgeRequest, EdgeType};
    let edges = PgEdgeRepo::new(pool.clone());
    let a = create_node(&pool, "owner-a", "A").await;
    let b = create_node(&pool, "owner-a", "B").await;
    let req = |edge_type, label: Option<&str>| CreateEdgeRequest {
        source_id: a.id,
        target_id: b.id,
        edge_type,
        label: label.map(str::to_string),
    };
    edges
        .create(req(EdgeType::References, None))
        .await
        .expect("first");
    // Regression (#129): the same relationship again — even with another
    // label — is a duplicate, not a second row.
    let dup = edges.create(req(EdgeType::References, Some("again"))).await;
    assert!(
        matches!(&dup, Err(EmberTroveError::AlreadyExists(m)) if m == "already linked as references"),
        "{dup:?}"
    );
    // A different relationship between the same nodes is fine, and wiki
    // links (their own type) never collide with explicit edges.
    edges
        .create(req(EdgeType::DependsOn, None))
        .await
        .expect("other type");
    edges
        .sync_wikilinks(a.id, &[b.id])
        .await
        .expect("wiki link");
    edges.sync_wikilinks(a.id, &[b.id]).await.expect("re-sync");
    assert_eq!(edges.list_for_node(a.id).await.expect("list").len(), 3);
}

#[sqlx::test(migrations = "../migrations")]
async fn migration_034_dedupes_edges_keeping_the_oldest_and_its_label(pool: PgPool) {
    let a = create_node(&pool, "owner-a", "A").await;
    let b = create_node(&pool, "owner-a", "B").await;
    // Recreate the pre-034 state: no unique index, duplicates present.
    sqlx::query("DROP INDEX edges_unique_source_target_type")
        .execute(&pool)
        .await
        .expect("drop index");
    let insert = |label: Option<&'static str>, age_hours: i32, edge_type: &'static str| {
        let pool = pool.clone();
        async move {
            let (id,): (uuid::Uuid,) = sqlx::query_as(
                "INSERT INTO edges (source_id, target_id, edge_type, label, created_at)
                 VALUES ($1, $2, $3::edge_type, $4, now() - make_interval(hours => $5))
                 RETURNING id",
            )
            .bind(a.id.0)
            .bind(b.id.0)
            .bind(edge_type)
            .bind(label)
            .bind(age_hours)
            .fetch_one(&pool)
            .await
            .expect("insert");
            id
        }
    };
    let oldest = insert(None, 30, "references").await;
    insert(Some("first label"), 20, "references").await;
    insert(Some("second label"), 10, "references").await;
    let other_type = insert(Some("keep me"), 5, "depends_on").await;

    sqlx::raw_sql(include_str!("../../../migrations/034_unique_edges.sql"))
        .execute(&pool)
        .await
        .expect("re-run migration 034");

    let left: Vec<(uuid::Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT id, edge_type::text, label FROM edges WHERE source_id = $1 ORDER BY edge_type::text",
    )
    .bind(a.id.0)
    .fetch_all(&pool)
    .await
    .expect("edges");
    // The oldest edge survives and inherits the oldest non-empty label; the
    // other relationship type is untouched.
    assert_eq!(
        left,
        vec![
            (
                other_type,
                "depends_on".to_string(),
                Some("keep me".to_string())
            ),
            (
                oldest,
                "references".to_string(),
                Some("first label".to_string())
            ),
        ]
    );
    // Nothing is lost: both removed rows are archived, labels included.
    let mut archived: Vec<(Option<String>,)> =
        sqlx::query_as("SELECT label FROM edges_removed_034 WHERE source_id = $1")
            .bind(a.id.0)
            .fetch_all(&pool)
            .await
            .expect("archive");
    archived.sort();
    assert_eq!(
        archived,
        vec![
            (Some("first label".to_string()),),
            (Some("second label".to_string()),)
        ]
    );
    // And the constraint is back.
    let dup = sqlx::query(
        "INSERT INTO edges (source_id, target_id, edge_type) VALUES ($1, $2, 'references')",
    )
    .bind(a.id.0)
    .bind(b.id.0)
    .execute(&pool)
    .await;
    assert!(dup.is_err(), "unique index restored");
}

#[sqlx::test(migrations = "../migrations")]
async fn permission_revoke_is_scoped_to_its_node(pool: PgPool) {
    let perms = PgPermissionRepo::new(pool.clone());
    let x = create_node(&pool, "attacker", "X").await;
    let y = create_node(&pool, "victim", "Y").await;
    let victim_perm = perms
        .grant(
            y.id,
            "victim",
            common::permission::GrantPermissionRequest {
                subject_id: "friend".to_string(),
                role: common::permission::PermissionRole::Editor,
            },
        )
        .await
        .expect("grant on Y");

    // Regression (IDOR): revoking Y's permission through node X's route.
    assert!(matches!(
        perms.revoke(victim_perm.id, x.id).await,
        Err(EmberTroveError::NotFound(_))
    ));
    assert_eq!(perms.list(y.id).await.expect("list").len(), 1);
    perms
        .revoke(victim_perm.id, y.id)
        .await
        .expect("revoke on Y");
    assert!(perms.list(y.id).await.expect("list").is_empty());
}

#[sqlx::test(migrations = "../migrations")]
async fn graph_position_writes_stay_owner_scoped(pool: PgPool) {
    let graph = PgGraphRepo::new(pool.clone());
    let b = create_node(&pool, "owner-b", "B node").await;
    // A viewer/stranger writing B's position is dropped; the owner's lands.
    graph
        .save_positions(&[(b.id.0, 1.0, 2.0)], Some("owner-a"))
        .await
        .expect("foreign write");
    assert!(graph.list_positions(None).await.expect("list").is_empty());
    graph
        .save_positions(&[(b.id.0, 3.0, 4.0)], Some("owner-b"))
        .await
        .expect("owner write");
    assert_eq!(graph.list_positions(None).await.expect("list").len(), 1);
}

// ── Task soft-delete lifecycle ────────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn task_soft_delete_restore_and_purge(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let project = a_project(&pool, "owner-a", "a project", None).await.id;
    let task = tasks
        .create(project, "owner-a", task_req("a task"))
        .await
        .expect("create task");
    let listed = || async {
        tasks
            .list_for_node(project, Some("owner-a"))
            .await
            .expect("its project's tasks")
            .len()
    };

    // Listed on its Project, then tombstoned by delete.
    assert_eq!(listed().await, 1);
    tasks.delete(task.id).await.expect("soft delete");
    assert_eq!(listed().await, 0, "a soft-deleted task is not listed");

    // Deleting an already-deleted task is NotFound (tombstone is idempotent-safe).
    assert!(matches!(
        tasks.delete(task.id).await,
        Err(EmberTroveError::NotFound(_))
    ));

    // Restore brings it back.
    let restored = tasks.restore(task.id).await.expect("restore");
    assert_eq!(restored.id, task.id);
    assert_eq!(listed().await, 1);

    // Delete again, purge everything tombstoned up to now — the row is gone
    // for good and restore must fail.
    tasks.delete(task.id).await.expect("second soft delete");
    let purged = tasks
        .purge_deleted_before(Timestamp::now() + Duration::seconds(1))
        .await
        .expect("purge");
    assert_eq!(purged, 1, "exactly one tombstoned task must be purged");
    assert!(matches!(
        tasks.restore(task.id).await,
        Err(EmberTroveError::NotFound(_))
    ));
}

// ── Search result titles (#107) ──────────────────────────────────────────────

// Fixture helper, not a #[test] fn, so clippy's allow-expect-in-tests
// doesn't reach it: a failed fixture must fail the test that called it.
#[allow(clippy::expect_used)]
async fn search_one(pool: &PgPool, owner: &str, q: &str) -> Vec<common::search::SearchResult> {
    let query = common::search::SearchQuery {
        q: q.to_string(),
        fuzzy: None,
        node_type: None,
        status: None,
        tag_ids: None,
        tag_op: None,
        page: None,
        per_page: None,
        sort: None,
        updated_after: None,
        updated_before: None,
    };
    PgSearchRepo::new(pool.clone())
        .search(&query, Some(owner))
        .await
        .expect("search")
        .results
}

fn search_query(q: &str, fuzzy: bool) -> common::search::SearchQuery {
    common::search::SearchQuery {
        q: q.to_string(),
        fuzzy: Some(fuzzy),
        node_type: None,
        status: None,
        tag_ids: None,
        tag_op: None,
        page: None,
        per_page: None,
        sort: None,
        updated_after: None,
        updated_before: None,
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn search_pagination_totals_and_per_source_snippets(pool: PgPool) {
    let search = PgSearchRepo::new(pool.clone());
    let nodes = PgNodeRepo::new(pool.clone());
    for i in 0..25 {
        nodes
            .create(
                "owner-a",
                CreateNodeRequest {
                    body: Some(format!("the nebulaorbit report number {i}")),
                    ..node_req(&format!("Report {i:02}"))
                },
            )
            .await
            .expect("node");
    }
    let mut q = search_query("nebulaorbit", false);
    q.per_page = Some(10);
    let mut seen = std::collections::HashSet::new();
    for (page, want) in [(1u32, 10usize), (2, 10), (3, 5)] {
        q.page = Some(page);
        let r = search.search(&q, Some("owner-a")).await.expect("page");
        assert_eq!(r.total, 25, "total on page {page}");
        assert_eq!(r.results.len(), want, "rows on page {page}");
        for hit in &r.results {
            assert!(seen.insert(hit.node_id), "duplicate across pages");
            let snip = hit.snippet.as_deref().unwrap_or_default();
            assert!(
                snip.contains("<mark>"),
                "body snippet marks the match: {snip}"
            );
        }
    }
    // Past the end: no rows, but the total still comes back (fallback count).
    q.page = Some(4);
    let r = search.search(&q, Some("owner-a")).await.expect("past end");
    assert!(r.results.is_empty());
    assert_eq!(r.total, 25);

    // Note and task matches get their own snippets after the paging rewrite.
    let host = create_node(&pool, "owner-a", "Snippet host").await;
    PgNoteRepo::new(pool.clone())
        .create(
            host.id,
            "owner-a",
            common::note::CreateNoteRequest {
                body: "a heliotrope remark".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");
    PgTaskRepo::new(pool.clone())
        .create(
            host.id,
            "owner-a",
            CreateTaskRequest {
                node_id: Some(host.id),
                ..task_req("buy saxifrage seeds")
            },
        )
        .await
        .expect("task");
    let note_hit = &search
        .search(&search_query("heliotrope", false), Some("owner-a"))
        .await
        .expect("n")
        .results;
    assert_eq!(note_hit.len(), 1);
    assert_eq!(note_hit[0].match_source.as_deref(), Some("note"));
    assert!(
        note_hit[0]
            .snippet
            .as_deref()
            .unwrap_or_default()
            .contains("<mark>heliotrope</mark>")
    );
    assert!(note_hit[0].highlighted_title.is_none());
    let task_hit = &search
        .search(&search_query("saxifrage", false), Some("owner-a"))
        .await
        .expect("t")
        .results;
    assert_eq!(task_hit[0].match_source.as_deref(), Some("task"));
    assert_eq!(task_hit[0].snippet.as_deref(), Some("buy saxifrage seeds"));

    // Fuzzy mode: same window total and fallback.
    let mut fq = search_query("nebulaorbit", true);
    fq.per_page = Some(10);
    fq.page = Some(3);
    let r = search.search(&fq, Some("owner-a")).await.expect("fuzzy");
    assert_eq!((r.total, r.results.len()), (25, 5));
    fq.page = Some(9);
    let r = search
        .search(&fq, Some("owner-a"))
        .await
        .expect("fuzzy past end");
    assert_eq!((r.total, r.results.len()), (25, 0));
}

#[sqlx::test(migrations = "../migrations")]
async fn search_ignores_soft_deleted_notes_and_tasks(pool: PgPool) {
    let search = PgSearchRepo::new(pool.clone());
    let notes = PgNoteRepo::new(pool.clone());
    let tasks = PgTaskRepo::new(pool.clone());
    let host = create_node(&pool, "owner-a", "Host node").await;
    own(&pool, host.id, "owner-a").await;
    let note = notes
        .create(
            host.id,
            "owner-a",
            common::note::CreateNoteRequest {
                body: "zebrafinch notebook".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");
    let task = tasks
        .create(
            host.id,
            "owner-a",
            CreateTaskRequest {
                node_id: Some(host.id),
                ..task_req("quokkaparade errand")
            },
        )
        .await
        .expect("task");

    for fuzzy in [false, true] {
        for q in ["zebrafinch", "quokkaparade"] {
            let hits = search
                .search(&search_query(q, fuzzy), Some("owner-a"))
                .await
                .expect("search");
            assert_eq!(hits.results.len(), 1, "{q} fuzzy={fuzzy} before delete");
        }
    }
    notes
        .delete(note.id, note_actor("owner-a"))
        .await
        .expect("trash note");
    tasks.delete(task.id).await.expect("trash task");
    // Regression: trashed notes/tasks still matched (and showed snippets of
    // the deleted body) for the 30-day tombstone window.
    for fuzzy in [false, true] {
        for q in ["zebrafinch", "quokkaparade"] {
            let hits = search
                .search(&search_query(q, fuzzy), Some("owner-a"))
                .await
                .expect("search");
            assert!(hits.results.is_empty(), "{q} fuzzy={fuzzy} after delete");
            assert_eq!(hits.total, 0);
        }
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn fuzzy_search_treats_like_wildcards_literally(pool: PgPool) {
    let search = PgSearchRepo::new(pool.clone());
    create_node(&pool, "owner-a", "Plain one").await;
    create_node(&pool, "owner-a", "Plain two").await;
    // Regression: `%` used to become ILIKE '%%%' and match every body.
    let hits = search
        .search(&search_query("%", true), Some("owner-a"))
        .await
        .expect("search");
    assert!(
        hits.results.is_empty(),
        "{:?}",
        hits.results.iter().map(|r| &r.title).collect::<Vec<_>>()
    );
    // An absurd page number is an empty page, not an overflow.
    let mut q = search_query("plain", true);
    q.page = Some(u32::MAX);
    let hits = search.search(&q, Some("owner-a")).await.expect("huge page");
    assert!(hits.results.is_empty());
}

#[sqlx::test(migrations = "../migrations")]
async fn search_title_highlight_is_the_full_title(pool: PgPool) {
    let nodes = PgNodeRepo::new(pool.clone());
    for (title, body) in [
        ("Buy a gift for Sam", "wrapping paper and a card"),
        ("Master Bath Remodel", "pick the tile and the grout colour"),
    ] {
        nodes
            .create(
                "owner-a",
                CreateNodeRequest {
                    body: Some(body.to_string()),
                    ..node_req(title)
                },
            )
            .await
            .expect("create node");
    }

    // Title match: the full title comes back, with the match marked.
    let hits = search_one(&pool, "owner-a", "Sam").await;
    let r = hits
        .iter()
        .find(|r| r.title == "Buy a gift for Sam")
        .expect("title hit");
    let hl = r.highlighted_title.as_deref().expect("highlighted title");
    assert!(
        common::search::title_highlight_is_full(hl, &r.title),
        "{hl}"
    );
    assert!(common::search::has_mark(hl));
    assert!(r.updated_at.is_some());

    // Body-only match: still the full title (previously "Master"), unmarked.
    let hits = search_one(&pool, "owner-a", "tile").await;
    let r = hits
        .iter()
        .find(|r| r.title == "Master Bath Remodel")
        .expect("body hit");
    let hl = r.highlighted_title.as_deref().expect("highlighted title");
    assert!(
        common::search::title_highlight_is_full(hl, &r.title),
        "{hl}"
    );
    assert!(!common::search::has_mark(hl));

    // Owner-scoped as before.
    assert!(search_one(&pool, "owner-b", "Sam").await.is_empty());
}

/// #420: the last word typed is the start of a word, so a node is found
/// before its word is finished, and a partial last word no longer empties
/// a query whose other words match.
#[sqlx::test(migrations = "../migrations")]
async fn search_finds_a_word_while_it_is_typed(pool: PgPool) {
    let nodes = PgNodeRepo::new(pool.clone());
    let host = nodes
        .create(
            "owner-a",
            CreateNodeRequest {
                body: Some("the nebulaorbit report for the quarter".to_string()),
                ..node_req("Kickoff with Analytical Engines")
            },
        )
        .await
        .expect("node");
    own(&pool, host.id, "owner-a").await;
    PgTaskRepo::new(pool.clone())
        .create(
            host.id,
            "owner-a",
            CreateTaskRequest {
                node_id: Some(host.id),
                ..task_req("Reconcile the vendor invoices")
            },
        )
        .await
        .expect("task");
    let titles = |hits: Vec<common::search::SearchResult>| {
        hits.into_iter().map(|r| r.title).collect::<Vec<_>>()
    };
    let want = vec!["Kickoff with Analytical Engines".to_string()];
    // Every prefix of a title word from two letters on, including those
    // longer than the word's stem ("analyti" against "analyt").
    let word = "analytical";
    for n in 2..=word.len() {
        let q = &word[..n];
        assert_eq!(titles(search_one(&pool, "owner-a", q).await), want, "{q}");
    }
    for q in [
        "kickoff analy",   // finished words, then a partial one
        "kickoff analyti", // past the stem, after another word
        "nebulao",         // a word of the body
        "quarter nebul",
        "Engines", // complete words and their inflections, as before
        "engine",
        "analytics",
        "reconc", // a task's title
        "\"analytical engines\"",
    ] {
        assert_eq!(titles(search_one(&pool, "owner-a", q).await), want, "{q}");
    }
    // Every word must still match.
    for q in ["kickoff zzyzx", "zzyzx analy", "kickoff -analytical"] {
        assert!(search_one(&pool, "owner-a", q).await.is_empty(), "{q}");
    }
    // A prefix match is marked in the title.
    let hit = search_one(&pool, "owner-a", "kick").await;
    let hl = hit[0]
        .highlighted_title
        .as_deref()
        .expect("highlighted title");
    assert!(common::search::has_mark(hl), "{hl}");
    // Owner-scoped as before.
    assert!(search_one(&pool, "owner-b", "analy").await.is_empty());
}

// ── Task fixtures ────────────────────────────────────────────────────────────

fn status_req(status: TaskStatus) -> UpdateTaskRequest {
    UpdateTaskRequest {
        status: Some(status),
        ..Default::default()
    }
}

// ── My Day membership ─────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn my_day_keeps_done_tasks_only_when_focused_today(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let today = common::when::ymd(2026, 3, 12).expect("date");
    let earlier = today - Duration::days(2);
    let mk = |title: &str, focus| CreateTaskRequest {
        focus_date: Some(focus),
        ..task_req(title)
    };
    let project = a_project(&pool, "owner-a", "a project", None).await.id;
    let done_today = tasks
        .create(project, "owner-a", mk("done today", today))
        .await
        .expect("create");
    let carried_open = tasks
        .create(project, "owner-a", mk("carried open", earlier))
        .await
        .expect("create");
    let carried_done = tasks
        .create(project, "owner-a", mk("carried done", earlier))
        .await
        .expect("create");
    for t in [&done_today, &carried_done] {
        tasks
            .update(t.id, "alice", status_req(TaskStatus::Done))
            .await
            .expect("complete");
    }

    let ids: Vec<_> = tasks
        .list_my_day("owner-a", Some("owner-a"), today)
        .await
        .expect("my day")
        .into_iter()
        .map(|t| t.task.id)
        .collect();
    assert!(
        ids.contains(&done_today.id),
        "done today stays (counts as done)"
    );
    assert!(ids.contains(&carried_open.id), "open carry-over is sticky");
    // The query contract the UI's "done today" stamp exists for: a task
    // completed while still carrying an earlier focus_date drops out.
    assert!(!ids.contains(&carried_done.id));
}

/// My Day carries a task over only while it asks for attention: it is
/// open (a Waiting task doesn't carry over; S5a, owner decision
/// 2026-11-13) and its project is not parked or closed (S6a, owner
/// decision 2026-11-13). The query and `Task::in_my_day` are one rule: for
/// every task state, focused today or earlier, on an Article (older
/// data) and on a Project in each state, the list holds exactly
/// the tasks the rule names, and each row carries its project's state. A
/// task the list leaves out is still in the backlog's feed.
#[sqlx::test(migrations = "../migrations")]
async fn my_day_carries_over_only_what_asks_for_attention(pool: PgPool) {
    use common::project_state::ProjectState;
    let tasks = PgTaskRepo::new(pool.clone());
    let today = common::when::ymd(2026, 3, 12).expect("date");
    let earlier = today - Duration::days(2);

    // Where a task can be: (label, node, the state the feed should carry).
    // An Article has no state (older data: only raw SQL or the repo can
    // still put a task there), and each Project state follows.
    let mut places: Vec<(String, common::id::NodeId, Option<ProjectState>)> = Vec::new();
    let article = create_node(&pool, "owner-a", "an article").await;
    own(&pool, article.id, "owner-a").await;
    places.push(("an article".to_string(), article.id, None));
    for state in ProjectState::ALL {
        let p = a_project(
            &pool,
            "owner-a",
            &format!("{} project", state.as_str()),
            None,
        )
        .await;
        declare(&pool, p.id, *state, "owner-a").await;
        places.push((p.title.clone(), p.id, Some(*state)));
    }

    let mut made = Vec::new();
    for (place, node, state) in &places {
        for status in TaskStatus::ALL {
            for focus in [today, earlier] {
                let task = tasks
                    .create(
                        *node,
                        "owner-a",
                        CreateTaskRequest {
                            status: Some(status.clone()),
                            focus_date: Some(focus),
                            ..task_req(&format!("{} {focus} on {place}", status.as_str()))
                        },
                    )
                    .await
                    .expect("create");
                made.push((task, *state));
            }
        }
    }
    let listed = tasks
        .list_my_day("owner-a", Some("owner-a"), today)
        .await
        .expect("my day");
    let ids: Vec<_> = listed.iter().map(|t| t.task.id).collect();
    for (task, state) in &made {
        assert_eq!(
            ids.contains(&task.id),
            task.in_my_day(today, *state),
            "{}",
            task.title
        );
    }
    // Each row says which state its project is in, and its own rule agrees.
    for row in &listed {
        let (_, state) = made
            .iter()
            .find(|(t, _)| t.id == row.task.id)
            .expect("one of ours");
        assert_eq!(row.project_state, *state, "{}", row.task.title);
        assert!(row.in_my_day(today), "{}", row.task.title);
    }
    // What the rule comes to. Focused today: every task (4 states x 5
    // places). Carried over: the open one, where nothing holds it back
    // (the article, the active project).
    assert_eq!(listed.len(), 4 * places.len() + 2);
    let carried = |status: TaskStatus, place: &str| {
        made.iter()
            .map(|(t, _)| t)
            .find(|t| {
                t.status == status
                    && t.focus_date == Some(earlier)
                    && t.title.ends_with(&format!("on {place}"))
            })
            .expect("made")
            .id
    };
    assert!(ids.contains(&carried(TaskStatus::Open, "active project")));
    assert!(ids.contains(&carried(TaskStatus::Open, "an article")));
    let quiet = [
        carried(TaskStatus::Waiting, "an article"),
        carried(TaskStatus::Open, "parked project"),
        carried(TaskStatus::Open, "complete project"),
        carried(TaskStatus::Open, "cancelled project"),
    ];
    for id in &quiet {
        assert!(!ids.contains(id));
    }

    // None of them is lost: the backlog feed (every task still to do) has
    // them, each with its project's state for the row to show.
    let backlog = tasks
        .list_open_for_owner("owner-a", Some("owner-a"))
        .await
        .expect("backlog");
    for id in &quiet {
        assert!(backlog.iter().any(|t| t.task.id == *id));
    }
    let parked = backlog
        .iter()
        .find(|t| t.task.id == quiet[1])
        .expect("in the backlog");
    assert_eq!(parked.project_state, Some(ProjectState::Parked));
    assert!(!parked.in_my_day(today));

    // The calendar's feed carries the state too (one column list).
    sql(
        &pool,
        &format!(
            "UPDATE node_tasks SET due_date = '{today}' WHERE id = '{}'",
            quiet[1].0
        ),
    )
    .await;
    let due = tasks
        .list_by_due_range("owner-a", Some("owner-a"), today, today)
        .await
        .expect("calendar");
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].project_state, Some(ProjectState::Parked));
}

/// SECURITY: the project's state reaches a feed only through the join that
/// checks the reader may see the node. A task on a node its owner can no
/// longer see is not in the feeds at all, so a state can't tell them
/// anything about it.
#[sqlx::test(migrations = "../migrations")]
async fn a_feed_never_carries_the_state_of_a_node_its_reader_cannot_see(pool: PgPool) {
    use common::project_state::ProjectState;
    let tasks = PgTaskRepo::new(pool.clone());
    let today = common::when::ymd(2026, 3, 12).expect("date");
    // Bob's project, parked; alice has a task on it but no rights to it.
    let hidden = a_project(&pool, "bob", "bob's parked project", None).await;
    declare(&pool, hidden.id, ProjectState::Parked, "bob").await;
    let task = tasks
        .create(
            hidden.id,
            "alice",
            CreateTaskRequest {
                focus_date: Some(today),
                due_date: Some(today),
                ..task_req("alice's task on it")
            },
        )
        .await
        .expect("create");
    let seen = |rows: Vec<common::task::MyDayTask>| rows.into_iter().any(|t| t.task.id == task.id);
    assert!(!seen(
        tasks
            .list_my_day("alice", Some("alice"), today)
            .await
            .expect("my day")
    ));
    assert!(!seen(
        tasks
            .list_open_for_owner("alice", Some("alice"))
            .await
            .expect("backlog")
    ));
    assert!(!seen(
        tasks
            .list_by_due_range("alice", Some("alice"), today, today)
            .await
            .expect("calendar")
    ));
    // Shared with her, it is listed, with the state.
    share(&pool, hidden.id.0, "alice").await;
    let rows = tasks
        .list_open_for_owner("alice", Some("alice"))
        .await
        .expect("backlog");
    let row = rows
        .iter()
        .find(|t| t.task.id == task.id)
        .expect("visible now");
    assert_eq!(row.project_state, Some(ProjectState::Parked));
}

/// The three task feeds' `node_title` for one task, as seen by `viewer`.
// Fixture helper, not a #[test] fn (see `create_node`).
#[allow(clippy::expect_used)]
async fn feed_titles(
    tasks: &PgTaskRepo,
    owner: &str,
    viewer: Option<&str>,
    day: Date,
    id: common::id::TaskId,
) -> [Option<Option<String>>; 3] {
    let pick = |v: Vec<common::task::MyDayTask>| {
        v.into_iter()
            .find(|t| t.task.id == id)
            .map(|t| t.node_title)
    };
    [
        pick(tasks.list_my_day(owner, viewer, day).await.expect("my day")),
        pick(
            tasks
                .list_by_due_range(owner, viewer, day, day)
                .await
                .expect("calendar"),
        ),
        pick(
            tasks
                .list_open_for_owner(owner, viewer)
                .await
                .expect("backlog"),
        ),
    ]
}

/// The creator's Owner grant, which the create route writes with the node
/// (`PgNodeRepo::create` alone doesn't). Rights checks read grants only.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn own(pool: &PgPool, node: common::id::NodeId, creator: &str) {
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
         VALUES ($1, $2, 'owner', $2)",
    )
    .bind(node.0)
    .bind(creator)
    .execute(pool)
    .await
    .expect("owner grant");
}

/// A note's actor who is not an admin.
fn note_actor(subject: &str) -> super::note::NoteActor<'_> {
    super::note::NoteActor {
        subject,
        admin: false,
    }
}

/// SECURITY (owner decision, 2026-11-10; #230 hid only the node's title): a
/// task on a node whose share was revoked leaves its creator's feeds, and
/// they can't reorder it.
#[sqlx::test(migrations = "../migrations")]
async fn task_feeds_drop_a_task_on_a_node_no_longer_shared(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let perms = PgPermissionRepo::new(pool.clone());
    let today = Timestamp::now().date();
    let node = create_node(&pool, "alice", "Alice Plan").await;
    own(&pool, node.id, "alice").await;
    let grant = perms
        .grant(
            node.id,
            "alice",
            common::permission::GrantPermissionRequest {
                subject_id: "bob".to_string(),
                role: common::permission::PermissionRole::Editor,
            },
        )
        .await
        .expect("share");
    let task = tasks
        .create(
            node.id,
            "bob",
            CreateTaskRequest {
                focus_date: Some(today),
                due_date: Some(today),
                ..task_req("bob's task")
            },
        )
        .await
        .expect("create");

    let shown = Some(Some("Alice Plan".to_string()));
    assert_eq!(
        feed_titles(&tasks, "bob", Some("bob"), today, task.id).await,
        [shown.clone(), shown.clone(), shown],
        "while shared, every feed shows the title"
    );

    perms.revoke(grant.id, node.id).await.expect("revoke");
    sqlx::query("UPDATE nodes SET title = 'Renamed Secret' WHERE id = $1")
        .bind(node.id.0)
        .execute(&pool)
        .await
        .expect("rename");

    // The task stays with the node: it is in none of Bob's feeds.
    assert_eq!(
        feed_titles(&tasks, "bob", Some("bob"), today, task.id).await,
        [None, None, None],
        "after revoke, no feed lists the task"
    );
    // Nor can he reorder it; the node's owner can.
    let order = |pool: PgPool| async move {
        sqlx::query_scalar::<_, i32>("SELECT sort_order FROM node_tasks WHERE id = $1")
            .bind(task.id.0)
            .fetch_one(&pool)
            .await
            .expect("sort order")
    };
    tasks
        .reorder(&[(task.id, 7)], Some("bob"))
        .await
        .expect("reorder");
    assert_eq!(order(pool.clone()).await, task.sort_order, "bob moved it");
    tasks
        .reorder(&[(task.id, 7)], Some("alice"))
        .await
        .expect("reorder");
    assert_eq!(order(pool.clone()).await, 7);
    // A task on a Project of his own is still his to reorder.
    let bobs_project = a_project(&pool, "bob", "bob's project", None).await.id;
    let his = tasks
        .create(bobs_project, "bob", task_req("bob's own"))
        .await
        .expect("create");
    tasks
        .reorder(&[(his.id, 9)], Some("bob"))
        .await
        .expect("reorder");
    let moved: i32 = sqlx::query_scalar("SELECT sort_order FROM node_tasks WHERE id = $1")
        .bind(his.id.0)
        .fetch_one(&pool)
        .await
        .expect("sort order");
    assert_eq!(moved, 9);
    // An admin (viewer = None) sees every node, so the title stays in
    // the feeds of the tasks they wrote. The calendar lists the tasks on
    // nodes its reader owns or was given (#383's follow-up), and bob has
    // none here: an admin's calendar is not everyone's.
    let admin = Some(Some("Renamed Secret".to_string()));
    assert_eq!(
        feed_titles(&tasks, "bob", None, today, task.id).await,
        [admin.clone(), None, admin]
    );
    // The node's owner still sees it on her own tasks.
    let own = tasks
        .create(
            node.id,
            "alice",
            CreateTaskRequest {
                focus_date: Some(today),
                due_date: Some(today),
                ..task_req("alice's task")
            },
        )
        .await
        .expect("create");
    let mine = Some(Some("Renamed Secret".to_string()));
    assert_eq!(
        feed_titles(&tasks, "alice", Some("alice"), today, own.id).await,
        [mine.clone(), mine.clone(), mine]
    );
}

/// Notes feed: the same rule as the task feeds.
#[sqlx::test(migrations = "../migrations")]
async fn note_feed_drops_a_note_on_a_node_no_longer_shared(pool: PgPool) {
    let notes = PgNoteRepo::new(pool.clone());
    let perms = PgPermissionRepo::new(pool.clone());
    let node = create_node(&pool, "alice", "Alice Plan").await;
    let grant = perms
        .grant(
            node.id,
            "alice",
            common::permission::GrantPermissionRequest {
                subject_id: "bob".to_string(),
                role: common::permission::PermissionRole::Editor,
            },
        )
        .await
        .expect("share");
    let note = notes
        .create(
            node.id,
            "bob",
            common::note::CreateNoteRequest {
                body: "bob's note".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");
    let filter = super::note::NoteFeedFilter {
        node_id: None,
        from: None,
        to: None,
        q: None,
        sort: common::note::NoteSort::Newest,
        limit: 50,
        offset: 0,
    };
    let title = |owner: Option<&'static str>| {
        let (notes, filter) = (&notes, &filter);
        async move {
            notes
                .feed(
                    owner,
                    super::note::NoteActor {
                        subject: owner.unwrap_or("root"),
                        admin: owner.is_none(),
                    },
                    filter,
                )
                .await
                .expect("feed")
                .into_iter()
                .find(|f| f.note.id == note.id)
                .map(|f| f.node_title)
        }
    };
    assert_eq!(title(Some("bob")).await, Some(Some("Alice Plan".into())));

    perms.revoke(grant.id, node.id).await.expect("revoke");
    assert_eq!(title(Some("bob")).await, None, "not listed after revoke");
    // Admins (owner = None) see every node.
    assert_eq!(title(None).await, Some(Some("Alice Plan".into())));
}

/// SECURITY (owner decision, 2026-11-10): a note is its author's to change
/// only while they can still write on its node. After a revoke it stays
/// with the node: the author can't edit, delete or restore it, and the
/// node's owner can delete it. Every refusal is the "not found" a missing
/// note gets.
#[sqlx::test(migrations = "../migrations")]
async fn a_note_follows_its_nodes_rights_not_its_authors(pool: PgPool) {
    use common::permission::{GrantPermissionRequest, PermissionRole};
    let notes = PgNoteRepo::new(pool.clone());
    let perms = PgPermissionRepo::new(pool.clone());
    let node = create_node(&pool, "alice", "Alice Plan").await;
    own(&pool, node.id, "alice").await;
    let grant_bob = |role: PermissionRole| {
        let perms = &perms;
        async move {
            perms
                .grant(
                    node.id,
                    "alice",
                    GrantPermissionRequest {
                        subject_id: "bob".to_string(),
                        role,
                    },
                )
                .await
                .expect("share")
        }
    };
    let edit = |body: &str| common::note::UpdateNoteRequest {
        body: body.to_string(),
        color: "default".to_string(),
    };
    let body_of = |id: common::id::NoteId| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, bool)>(
                "SELECT body, deleted_at IS NOT NULL FROM node_notes WHERE id = $1",
            )
            .bind(id.0)
            .fetch_one(&pool)
            .await
            .expect("note row")
        }
    };
    let not_found = |r: Result<(), EmberTroveError>| matches!(r, Err(EmberTroveError::NotFound(_)));

    grant_bob(PermissionRole::Editor).await;
    let note = notes
        .create(
            node.id,
            "bob",
            common::note::CreateNoteRequest {
                body: "bob's note".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");

    // While he is an editor, it is his to change. Nobody else's, the
    // node's owner included: she may delete it, not put words in it.
    notes
        .update(note.id, note_actor("bob"), edit("bob, edited"))
        .await
        .expect("author edits");
    assert!(not_found(
        notes
            .update(note.id, note_actor("alice"), edit("alice's words"))
            .await
            .map(|_| ())
    ));
    assert!(not_found(
        notes.delete(note.id, note_actor("mallory")).await
    ));

    // Demoted to viewer: reading is all that is left.
    let grant = grant_bob(PermissionRole::Viewer).await;
    assert!(not_found(
        notes
            .update(note.id, note_actor("bob"), edit("as a viewer"))
            .await
            .map(|_| ())
    ));
    assert!(not_found(notes.delete(note.id, note_actor("bob")).await));

    // Revoked: nothing.
    perms.revoke(grant.id, node.id).await.expect("revoke");
    assert!(not_found(
        notes
            .update(note.id, note_actor("bob"), edit("after the revoke"))
            .await
            .map(|_| ())
    ));
    assert!(not_found(notes.delete(note.id, note_actor("bob")).await));
    assert_eq!(body_of(note.id).await, ("bob, edited".to_string(), false));

    // The node's owner removes it, and can bring it back; he can't.
    notes
        .delete(note.id, note_actor("alice"))
        .await
        .expect("the node's owner deletes");
    assert!(not_found(
        notes.restore(note.id, note_actor("bob")).await.map(|_| ())
    ));
    assert!(body_of(note.id).await.1, "still deleted");
    notes
        .restore(note.id, note_actor("alice"))
        .await
        .expect("the node's owner restores");

    // An admin needs no grant: their own note stays theirs to edit, and
    // they may delete anyone's.
    let admin = super::note::NoteActor {
        subject: "root",
        admin: true,
    };
    let theirs = notes
        .create(
            node.id,
            "root",
            common::note::CreateNoteRequest {
                body: "admin's note".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");
    notes
        .update(theirs.id, admin, edit("admin, edited"))
        .await
        .expect("admin edits their own");
    assert!(not_found(
        notes
            .update(note.id, admin, edit("admin's words in bob's note"))
            .await
            .map(|_| ())
    ));
    notes.delete(note.id, admin).await.expect("admin deletes");
}

// ── Editor prefs: per-field upsert + note collapse ────────────────────────────

/// (height, collapsed) for one owner's note pref, or None if no row exists.
// Fixture helper, not a #[test] fn, so clippy's allow-expect-in-tests
// doesn't reach it: a failed fixture must fail the test that called it.
#[allow(clippy::expect_used)]
async fn note_pref(
    repo: &PgEditorPrefRepo,
    owner: &str,
    id: uuid::Uuid,
) -> Option<(Option<i32>, bool)> {
    repo.list_for_owner(owner)
        .await
        .expect("list prefs")
        .into_iter()
        .find(|p| p.entity_kind == "note" && p.entity_id == id)
        .map(|p| (p.height, p.collapsed))
}

#[sqlx::test(migrations = "../migrations")]
async fn editor_pref_set_only_changes_the_fields_sent(pool: PgPool) {
    let repo = PgEditorPrefRepo::new(pool);
    let id = uuid::Uuid::new_v4();

    repo.set("alice", "note", id, Some(300), None)
        .await
        .expect("height");
    assert_eq!(
        note_pref(&repo, "alice", id).await,
        Some((Some(300), false))
    );

    // Collapsing must not reset the saved height…
    repo.set("alice", "note", id, None, Some(true))
        .await
        .expect("collapse");
    assert_eq!(note_pref(&repo, "alice", id).await, Some((Some(300), true)));

    // …and resizing must not reset the collapse state.
    repo.set("alice", "note", id, Some(420), None)
        .await
        .expect("resize");
    assert_eq!(note_pref(&repo, "alice", id).await, Some((Some(420), true)));

    // A collapse-only pref needs no height (column is nullable since 031).
    let fresh = uuid::Uuid::new_v4();
    repo.set("alice", "note", fresh, None, Some(true))
        .await
        .expect("collapse new");
    assert_eq!(note_pref(&repo, "alice", fresh).await, Some((None, true)));
}

#[sqlx::test(migrations = "../migrations")]
async fn editor_pref_bulk_collapse_and_expand(pool: PgPool) {
    let repo = PgEditorPrefRepo::new(pool);
    let (a, b, untouched) = (
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
    );
    repo.set("alice", "note", a, Some(250), None)
        .await
        .expect("seed a");
    // Bob's pref for the same note id must be unaffected by Alice's batches.
    repo.set("bob", "note", a, None, Some(true))
        .await
        .expect("seed bob");

    // Collapse all: upserts, keeps a's height, tolerates a duplicate id.
    repo.set_collapsed_many("alice", "note", &[a, b, a], true)
        .await
        .expect("collapse many");
    assert_eq!(note_pref(&repo, "alice", a).await, Some((Some(250), true)));
    assert_eq!(note_pref(&repo, "alice", b).await, Some((None, true)));

    // Expand all: updates existing rows only — no row appears for an id that
    // was never collapsed (absent already means expanded).
    repo.set_collapsed_many("alice", "note", &[a, b, untouched], false)
        .await
        .expect("expand many");
    assert_eq!(note_pref(&repo, "alice", a).await, Some((Some(250), false)));
    assert_eq!(note_pref(&repo, "alice", b).await, Some((None, false)));
    assert_eq!(note_pref(&repo, "alice", untouched).await, None);

    // Owner scoping: Bob's row is untouched by Alice's expand.
    assert_eq!(note_pref(&repo, "bob", a).await, Some((None, true)));
}

// ── Project status (#143) ─────────────────────────────────────────────────────

/// Insert a node straight into the table (bypassing the create path, which
/// would itself move a status token) with a fixed old `updated_at`.
// Fixture helper, not a #[test] fn, so clippy's allow-expect-in-tests
// doesn't reach it: a failed fixture must fail the test that called it.
#[allow(clippy::expect_used)]
async fn insert_raw_node(
    pool: &PgPool,
    owner: &str,
    node_type: &str,
    title: &str,
    body: &str,
) -> uuid::Uuid {
    // A Project is active, as a new one is; no other kind has a state
    // (S6a, `nodes_project_state_only_on_projects`).
    sqlx::query_scalar(
        "INSERT INTO nodes (owner_id, node_type, title, slug, body, metadata, status, updated_at, \
                            project_state) \
         VALUES ($1, $2::node_type, $3, $4, $5, '{}', 'draft', '2020-01-01T00:00:00Z', \
                 CASE WHEN $2 = 'project' THEN 'active' END) RETURNING id",
    )
    .bind(owner)
    .bind(node_type)
    .bind(title)
    .bind(common::slug::slugify(title))
    .bind(body)
    .fetch_one(pool)
    .await
    .expect("raw node")
}

/// Owner decision, 2026-11-11: a project with a Status section and no
/// Brief gets the section as its Brief, and the section leaves the body.
/// It rewrites user content, so this holds every promise the backfill
/// makes: what moves and what doesn't, the snapshots, the dates, once only.
#[sqlx::test(migrations = "../migrations")]
async fn backfill_status_into_brief_moves_sections_keeps_history_and_runs_once(pool: PgPool) {
    use crate::backfill::{StatusIntoBrief, status_into_brief};
    let with_status = "# Plan\n\nGoals stay.\n\n## Status\n\nWaiting on the vendor.\n\n\
                       - Review booked\n  for Friday\n- [x] Scope sent\n\n## Background\n\nKept.\n";
    let moved = insert_raw_node(&pool, "a", "project", "Moved", with_status).await;
    let empty = insert_raw_node(
        &pool,
        "a",
        "project",
        "Empty",
        "Intro.\n\n## Status\n\n## Goals\n\n-\n",
    )
    .await;
    let too_large_body = format!("## Status\n{}\n", "x".repeat(4001));
    let too_large = insert_raw_node(&pool, "a", "project", "Too large", &too_large_body).await;
    let has_brief = insert_raw_node(&pool, "a", "project", "Has a brief", with_status).await;
    sqlx::query("INSERT INTO project_briefs (node_id, pitch, author_id) VALUES ($1, 'mine', 'a')")
        .bind(has_brief)
        .execute(&pool)
        .await
        .expect("brief");
    let near_miss = insert_raw_node(
        &pool,
        "a",
        "project",
        "Near miss",
        "## Status Update\n\nNot the section.\n",
    )
    .await;
    let article = insert_raw_node(&pool, "a", "article", "Article", with_status).await;
    let others = insert_raw_node(&pool, "b", "project", "Someone else's", with_status).await;

    let done = status_into_brief(&pool).await.expect("backfill");
    assert_eq!(
        done,
        StatusIntoBrief {
            moved: 2,
            emptied: 1,
            too_large: 1
        }
    );

    let body = |id: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, String)>(
                "SELECT body, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') FROM nodes WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("node")
        }
    };
    type BriefRow = (Option<String>, String, Vec<String>, String, String, String);
    let brief = |id: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, BriefRow>(
                "SELECT headline, pitch, points, author_id, \
                        to_char(stated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD'), \
                        to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') \
                 FROM project_briefs WHERE node_id = $1",
            )
            .bind(id)
            .fetch_optional(&pool)
            .await
            .expect("brief")
        }
    };

    // The section is the Brief, whole, and gone from the body. Nothing
    // outside it changed, and the node's own date didn't move.
    assert_eq!(
        body(moved).await,
        (
            "# Plan\n\nGoals stay.\n\n## Background\n\nKept.\n".to_string(),
            "2020-01-01".to_string()
        )
    );
    let made = brief(moved).await.expect("a Brief was made");
    assert_eq!(made.0, None, "no headline is invented");
    assert_eq!(made.1, "Waiting on the vendor.");
    assert_eq!(made.2, ["Review booked for Friday", "[x] Scope sent"]);
    assert_eq!(made.3, "a", "the project's owner");
    // Dated by when those words were last saved, not by today: an old
    // status must not read as updated just now.
    assert_eq!(
        (made.4.as_str(), made.5.as_str()),
        ("2020-01-01", "2020-01-01")
    );
    // Every account's projects, each under its own owner.
    assert_eq!(brief(others).await.expect("theirs too").3, "b");

    // An empty heading goes; there is nothing to make a Brief from.
    assert_eq!(body(empty).await.0, "Intro.\n\n## Goals\n\n-\n");
    assert!(brief(empty).await.is_none());

    // Left exactly as they were: more than a Brief holds, a project that
    // has a Brief, a heading that only resembles it, and a non-project.
    assert_eq!(body(too_large).await.0, too_large_body);
    assert!(brief(too_large).await.is_none());
    assert_eq!(body(has_brief).await.0, with_status);
    assert_eq!(brief(has_brief).await.expect("kept").1, "mine");
    assert_eq!(
        body(near_miss).await.0,
        "## Status Update\n\nNot the section.\n"
    );
    assert!(brief(near_miss).await.is_none());
    assert_eq!(body(article).await.0, with_status);
    assert!(brief(article).await.is_none());

    // The old body is restorable: snapshots are old then new.
    let versions = |id: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, String)>(
                "SELECT body, created_by FROM node_versions WHERE node_id = $1 ORDER BY created_at",
            )
            .bind(id)
            .fetch_all(&pool)
            .await
            .expect("versions")
        }
    };
    let by = "system:backfill-status-into-brief".to_string();
    assert_eq!(
        versions(moved).await,
        [
            (with_status.to_string(), by.clone()),
            (
                "# Plan\n\nGoals stay.\n\n## Background\n\nKept.\n".to_string(),
                by.clone()
            )
        ]
    );
    assert_eq!(versions(empty).await.len(), 2);
    assert!(
        versions(too_large).await.is_empty(),
        "untouched: no snapshot"
    );
    assert!(versions(has_brief).await.is_empty());

    // Once only: a second start changes nothing, even with a fresh candidate.
    let later = insert_raw_node(&pool, "a", "project", "Later", with_status).await;
    assert_eq!(
        status_into_brief(&pool).await.expect("rerun"),
        StatusIntoBrief::default()
    );
    assert_eq!(body(later).await.0, with_status);
    assert!(brief(later).await.is_none());
    let recorded: i32 = sqlx::query_scalar(
        "SELECT rows_changed FROM data_backfills WHERE name = 'status_into_brief'",
    )
    .fetch_one(&pool)
    .await
    .expect("claim");
    assert_eq!(recorded, 3, "two moved and one emptied");
}

#[sqlx::test(migrations = "../migrations")]
async fn backfill_035_moves_tokens_keeps_history_and_runs_once(pool: PgPool) {
    let scaffold = insert_raw_node(
        &pool,
        "a",
        "project",
        "Scaffolded",
        "## Status\n\n- Active\n\n## Goals\n\n-\n",
    )
    .await;
    let bold = insert_raw_node(
        &pool,
        "a",
        "project",
        "Bold",
        "## Status\n\n**ON HOLD**\n\nWaiting on legal.\n",
    )
    .await;
    let prose = insert_raw_node(
        &pool,
        "a",
        "project",
        "Prose",
        "## Status\n\nThings are going\nwell.\n",
    )
    .await;
    let article = insert_raw_node(&pool, "a", "article", "Article", "## Status\n\nActive\n").await;

    assert_eq!(
        crate::backfill::project_status_035(&pool)
            .await
            .expect("backfill"),
        2
    );

    let repo = PgNodeRepo::new(pool.clone());
    let get = |id| {
        let repo = &repo;
        async move { repo.get(common::id::NodeId(id)).await.expect("get") }
    };
    let n = get(scaffold).await;
    assert_eq!(n.project_status.as_deref(), Some("Active"));
    assert_eq!(n.body.as_deref(), Some("## Goals\n\n-\n"));
    // A system change, not an edit: updated_at is untouched.
    assert_eq!(n.updated_at.rfc3339(), "2020-01-01T00:00:00Z");
    let n = get(bold).await;
    assert_eq!(n.project_status.as_deref(), Some("ON HOLD"));
    assert_eq!(n.body.as_deref(), Some("## Status\n\nWaiting on legal.\n"));
    // Not a token, not a project: left exactly as they were.
    let n = get(prose).await;
    assert_eq!(
        (n.project_status, n.body.as_deref()),
        (None, Some("## Status\n\nThings are going\nwell.\n"))
    );
    assert_eq!(get(article).await.project_status, None);

    // The old body is restorable: snapshots are old then new.
    let bodies: Vec<String> =
        sqlx::query_scalar("SELECT body FROM node_versions WHERE node_id = $1 ORDER BY created_at")
            .bind(scaffold)
            .fetch_all(&pool)
            .await
            .expect("versions");
    assert_eq!(
        bodies,
        [
            "## Status\n\n- Active\n\n## Goals\n\n-\n",
            "## Goals\n\n-\n"
        ]
    );

    // Once only: a second start changes nothing, even with a fresh candidate.
    insert_raw_node(&pool, "a", "project", "Later", "## Status\n\nDone\n").await;
    assert_eq!(
        crate::backfill::project_status_035(&pool)
            .await
            .expect("rerun"),
        0
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn project_status_filter_counts_and_three_state_update(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let make =
        |owner: &'static str, title: &'static str, node_type: NodeType, status: &'static str| {
            let repo = &repo;
            async move {
                repo.create(
                    owner,
                    CreateNodeRequest {
                        node_type,
                        project_status: Some(status.to_string()),
                        ..node_req(title)
                    },
                )
                .await
                .expect("create")
            }
        };
    let p1 = make("a", "P1", NodeType::Project, "Active").await;
    make("a", "P2", NodeType::Project, "Active").await;
    make("a", "P3", NodeType::Project, "ACTIVE").await;
    make("a", "P4", NodeType::Project, "On hold").await;
    // Not counted: someone else's project, and a non-project's value.
    make("b", "Theirs", NodeType::Project, "Secret plan").await;
    make("a", "Note", NodeType::Article, "Active").await;

    let counts = repo.project_status_counts("a").await.expect("counts");
    assert_eq!(
        counts,
        vec![
            common::node::ProjectStatusCount {
                status: "Active".into(),
                count: 3
            },
            common::node::ProjectStatusCount {
                status: "On hold".into(),
                count: 1
            },
        ]
    );

    // The list filter is case-insensitive.
    let (hits, total) = repo
        .list(common::node::NodeListParams {
            node_type: Some(NodeType::Project),
            status: None,
            project_status: Some("active".into()),
            project_state: None,
            exclude_closed: false,
            tag_id: None,
            owner_id: Some("a".into()),
            subject_id: None,
            page: None,
            per_page: None,
            include_archived: false,
            sort: Default::default(),
        })
        .await
        .expect("list");
    assert_eq!(total, 3);
    assert!(hits.iter().all(|n| {
        n.project_status
            .as_deref()
            .map(str::to_lowercase)
            .as_deref()
            == Some("active")
    }));

    // Update: absent leaves it, a value sets it, null clears it.
    let upd = |ps: Option<Option<String>>| common::node::UpdateNodeRequest {
        title: None,
        body: None,
        metadata: None,
        status: None,
        project_status: ps,
        expected_updated_at: None,
    };
    let n = repo
        .update(p1.id, upd(None), &actor("a"))
        .await
        .expect("noop");
    assert_eq!(n.project_status.as_deref(), Some("Active"));
    let n = repo
        .update(p1.id, upd(Some(Some("Done".into()))), &actor("a"))
        .await
        .expect("set");
    assert_eq!(n.project_status.as_deref(), Some("Done"));
    let n = repo
        .update(p1.id, upd(Some(None)), &actor("a"))
        .await
        .expect("clear");
    assert_eq!(n.project_status, None);

    // The database refuses what normalize would (defence in depth).
    let too_long = repo
        .update(p1.id, upd(Some(Some("x".repeat(41)))), &actor("a"))
        .await;
    assert!(too_long.is_err());
}

// ── Node save precondition (#161) ────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn node_update_with_a_stale_version_is_refused_and_changes_nothing(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let n = create_node(&pool, "owner-a", "Versioned").await;
    let upd = |body: &str, v| common::node::UpdateNodeRequest {
        title: None,
        body: Some(body.into()),
        metadata: None,
        status: None,
        project_status: None,
        expected_updated_at: v,
    };

    // The version the client saw applies, and moves the version on.
    let first = repo
        .update(n.id, upd("first", Some(n.updated_at)), &actor("a"))
        .await
        .expect("current version applies");
    assert_ne!(first.updated_at, n.updated_at);

    // A save still carrying the old version (one the editor gave up on that
    // lands late) is refused and writes nothing.
    let stale = repo
        .update(n.id, upd("stale", Some(n.updated_at)), &actor("a"))
        .await;
    assert!(
        matches!(stale, Err(EmberTroveError::PreconditionFailed(_))),
        "{stale:?}"
    );
    let now = repo.get(n.id).await.expect("get");
    assert_eq!(now.body.as_deref(), Some("first"));
    assert_eq!(now.updated_at, first.updated_at);

    // The version survives the JSON round trip the UI makes.
    let wire: Node = serde_json::from_str(&serde_json::to_string(&now).expect("ser")).expect("de");
    repo.update(n.id, upd("via json", Some(wire.updated_at)), &actor("a"))
        .await
        .expect("a version read back from JSON still matches");

    // No precondition keeps last-write-wins for every other caller.
    repo.update(n.id, upd("free", None), &actor("a"))
        .await
        .expect("unconditional update");

    // A missing node is still "not found", precondition or not.
    let missing = repo
        .update(
            common::id::NodeId(uuid::Uuid::new_v4()),
            upd("x", Some(n.updated_at)),
            &actor("a"),
        )
        .await;
    assert!(
        matches!(missing, Err(EmberTroveError::NotFound(_))),
        "{missing:?}"
    );
}

// ── People (#147) ─────────────────────────────────────────────────────────────

fn person(name: &str, email: Option<&str>) -> common::person::PersonInput {
    common::person::PersonInput {
        display_name: name.into(),
        company: Some("Acme".into()),
        emails: email
            .map(|e| {
                vec![common::person::ContactPoint {
                    label: "work".into(),
                    value: e.into(),
                    preferred: true,
                }]
            })
            .unwrap_or_default(),
        ..Default::default()
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn a_persons_address_list_round_trips_and_is_replaced_on_update(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    use common::person::ContactPoint;
    let repo = PgPersonRepo::new(pool.clone());
    let addr = |label: &str, value: &str, preferred| ContactPoint {
        label: label.into(),
        value: value.into(),
        preferred,
    };
    let two = vec![
        addr("home", "1 Main St\nSpringfield", true),
        addr("office", "2 Elm St", false),
    ];
    let mut input = person("Ada", None);
    input.addresses = two.clone();
    let ada = repo.create("a", &input).await.expect("create");
    assert_eq!(ada.addresses, two);
    assert_eq!(repo.get("a", ada.id).await.unwrap().addresses, two);

    // Zero addresses is a valid card.
    input.addresses = vec![];
    let ada = repo
        .update("a", ada.id, &input, None)
        .await
        .expect("update");
    assert!(ada.addresses.is_empty());

    // The CHECK mirrors MAX_CONTACT_POINTS as defence in depth.
    input.addresses = (0..=common::person::MAX_CONTACT_POINTS)
        .map(|i| addr("", &format!("{i} Main St"), false))
        .collect();
    assert!(repo.update("a", ada.id, &input, None).await.is_err());
}

#[sqlx::test(migrations = "../migrations")]
async fn people_are_owner_scoped_searchable_and_duplicate_checked(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    let repo = PgPersonRepo::new(pool.clone());
    let ada = repo
        .create("a", &person("Ada Lovelace", Some("ada@example.com")))
        .await
        .expect("ada");
    repo.create("a", &person("Charles Babbage", Some("cb@engines.test")))
        .await
        .expect("cb");
    let theirs = repo
        .create("b", &person("Ada Byron", Some("ada@example.com")))
        .await
        .expect("b");

    // The JSON contact list round-trips.
    assert_eq!(ada.emails[0].value, "ada@example.com");
    // Owner-scoped: b's person doesn't exist for a, even by id.
    assert!(matches!(
        repo.get("a", theirs.id).await,
        Err(EmberTroveError::NotFound(_))
    ));
    assert!(matches!(
        repo.delete("a", theirs.id).await,
        Err(EmberTroveError::NotFound(_))
    ));
    let names =
        |v: Vec<common::person::Person>| v.into_iter().map(|p| p.display_name).collect::<Vec<_>>();
    assert_eq!(
        names(repo.list("a", None, 100).await.unwrap()),
        ["Ada Lovelace", "Charles Babbage"]
    );
    // Search covers name, company, email and phone; LIKE wildcards are literal.
    assert_eq!(
        names(repo.list("a", Some("ENGINES"), 100).await.unwrap()),
        ["Charles Babbage"]
    );
    assert_eq!(
        names(repo.list("a", Some("lovel"), 100).await.unwrap()),
        ["Ada Lovelace"]
    );
    assert!(repo.list("a", Some("%"), 100).await.unwrap().is_empty());

    // Who has an address is read per owner, without case: a new person
    // of a's would collide with a's Ada, and never with b's.
    let wanted = person("x", Some(" ADA@example.com")).emails;
    let dup = repo.email_collisions("a", None, &wanted).await.unwrap();
    assert_eq!(dup.len(), 1);
    assert_eq!(dup[0].id, ada.id);
    assert_eq!(dup[0].email, "ada@example.com", "her spelling of it");
    let dup = repo.email_collisions("b", None, &wanted).await.unwrap();
    assert_eq!(dup.len(), 1);
    assert_eq!(dup[0].id, theirs.id);
    assert!(
        repo.email_collisions("c", None, &wanted)
            .await
            .unwrap()
            .is_empty()
    );
    // SECURITY: asked about a person who is not the caller's, it finds
    // nothing: the save that follows answers 404, and never a 409 that
    // would say "one of your people has this address" about an id the
    // caller only guessed. Asked about one of their own, it does.
    let cb = repo.list("a", Some("babbage"), 1).await.unwrap().remove(0);
    assert_eq!(
        repo.email_collisions("a", Some(cb.id), &wanted)
            .await
            .unwrap()
            .len(),
        1
    );
    for not_theirs in [theirs.id, common::id::PersonId::new()] {
        assert!(
            repo.email_collisions("a", Some(not_theirs), &wanted)
                .await
                .unwrap()
                .is_empty()
        );
    }
    // Ada keeps her own address: it is not a collision with herself.
    assert!(
        repo.email_collisions("a", Some(ada.id), &wanted)
            .await
            .unwrap()
            .is_empty()
    );
}

// ── Email is identity (S8a, #353; ONTOLOGY §7.1) ─────────────────────────────

/// An email list as the `people.emails` column holds it.
fn email_list(values: &[&str]) -> serde_json::Value {
    serde_json::Value::Array(
        values
            .iter()
            .map(|v| serde_json::json!({ "label": "work", "value": v, "preferred": false }))
            .collect(),
    )
}

/// A person by raw SQL, with exactly these stored addresses.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_person(pool: &PgPool, owner: &str, name: &str, emails: &[&str]) -> uuid::Uuid {
    sqlx::query_scalar(
        "INSERT INTO people (owner_id, display_name, emails) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(owner)
    .bind(name)
    .bind(email_list(emails))
    .fetch_one(pool)
    .await
    .expect("raw person")
}

/// People of one account who share an address. Since migration 056 the
/// database refuses to make one, so they are made as a restore brings
/// them back: under its setting, in one transaction.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn people_who_share(
    pool: &PgPool,
    owner: &str,
    names: &[&str],
    address: &str,
) -> Vec<uuid::Uuid> {
    let mut tx = pool.begin().await.expect("tx");
    sqlx::query("SET LOCAL ember.restoring_people = 'on'")
        .execute(&mut *tx)
        .await
        .expect("setting");
    let mut ids = Vec::new();
    for name in names {
        let id = sqlx::query_scalar(
            "INSERT INTO people (owner_id, display_name, emails) VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(owner)
        .bind(name)
        .bind(email_list(&[address]))
        .fetch_one(&mut *tx)
        .await
        .expect("a person who shares");
        ids.push(id);
    }
    tx.commit().await.expect("commit");
    ids
}

fn with_emails(name: &str, values: &[&str]) -> common::person::PersonInput {
    common::person::PersonInput {
        display_name: name.into(),
        emails: values
            .iter()
            .map(|v| common::person::ContactPoint {
                label: "work".into(),
                value: (*v).into(),
                preferred: false,
            })
            .collect(),
        ..Default::default()
    }
}

fn email_refused<T: std::fmt::Debug>(r: &Result<T, EmberTroveError>) -> bool {
    matches!(r, Err(EmberTroveError::AlreadyExists(_)))
}

/// Migration 056: the email rule arrives and no row changes. People who
/// already share an address stay as they are and stay editable (owner
/// decision, 2026-11-18); nobody can ADD an address another person of the
/// account lists.
#[sqlx::test(migrations = false)]
async fn migration_056_adds_the_email_rule_and_changes_no_row(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    use common::id::PersonId;
    // A database that has never seen 056: an old pair can still be made.
    apply_migrations(&pool, |version| version < 56).await;
    let one = raw_person(&pool, "a", "pair one", &["x@example.com"]).await;
    let two = raw_person(&pool, "a", "pair two", &[" X@Example.com"]).await;
    let alone = raw_person(&pool, "a", "alone", &["solo@example.com"]).await;
    let twice = raw_person(&pool, "a", "twice", &["t@example.com", "T@example.com"]).await;
    raw_person(&pool, "a", "blank", &["", "   "]).await;
    raw_person(&pool, "a", "none", &[]).await;
    raw_person(&pool, "b", "b's own", &["x@example.com"]).await;

    let rows = || async {
        sqlx::query_scalar::<_, serde_json::Value>("SELECT to_jsonb(p) FROM people p ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("rows")
    };
    let before = rows().await;
    apply_migrations(&pool, |version| version == 56).await;
    assert_eq!(rows().await, before, "056 writes no data");
    // It can be run again.
    apply_migrations(&pool, |version| version == 56).await;
    assert_eq!(rows().await, before);
    apply_migrations(&pool, |version| version > 56).await;

    let repo = PgPersonRepo::new(pool.clone());
    // The old pair: each still saves with the address it has, whatever
    // else changes, a change of case and a new address of its own included.
    repo.update(
        "a",
        PersonId(one),
        &with_emails("pair one, renamed", &["X@example.com"]),
        None,
    )
    .await
    .expect("the first of the pair");
    repo.update(
        "a",
        PersonId(two),
        &with_emails("pair two, renamed", &["x@example.com", "new@example.com"]),
        None,
    )
    .await
    .expect("the second of the pair");
    // Nobody else takes it: not a third person, not a new one.
    let third = repo
        .update(
            "a",
            PersonId(alone),
            &with_emails("alone", &["solo@example.com", "x@example.com"]),
            None,
        )
        .await;
    assert!(email_refused(&third), "{third:?}");
    let new = repo
        .create("a", &with_emails("new", &[" X@EXAMPLE.com "]))
        .await;
    assert!(email_refused(&new), "{new:?}");
    // A refused save wrote nothing.
    let kept: serde_json::Value = sqlx::query_scalar("SELECT emails FROM people WHERE id = $1")
        .bind(alone)
        .fetch_one(&pool)
        .await
        .expect("alone");
    assert_eq!(kept, email_list(&["solo@example.com"]));

    // SECURITY: accounts are apart. b takes an address a has, and is held
    // to its own.
    repo.create("b", &with_emails("b two", &["solo@example.com"]))
        .await
        .expect("another account's address is no collision");
    let own = repo
        .create("b", &with_emails("b three", &["x@example.com"]))
        .await;
    assert!(email_refused(&own), "{own:?}");

    // One of the pair lets the address go, and can't have it back while
    // the other still lists it.
    repo.update("a", PersonId(one), &with_emails("pair one", &[]), None)
        .await
        .expect("let go");
    let back = repo
        .update(
            "a",
            PersonId(one),
            &with_emails("pair one", &["x@example.com"]),
            None,
        )
        .await;
    assert!(email_refused(&back), "{back:?}");
    // A person with one address twice, from before: the database lets
    // the rest of it change. (The API refuses that list, in `normalize`.)
    sql(
        &pool,
        &format!("UPDATE people SET display_name = 'twice, renamed' WHERE id = '{twice}'"),
    )
    .await;

    // SECURITY: the database's own words name no address and no person,
    // and carry no detail: nothing of a contact reaches a log through
    // this error.
    let err = sqlx::query("UPDATE people SET emails = $1 WHERE id = $2")
        .bind(email_list(&["x@example.com"]))
        .bind(alone)
        .execute(&pool)
        .await
        .expect_err("refused");
    let sqlx::Error::Database(db) = err else {
        panic!("a database error: {err:?}");
    };
    assert_eq!(db.constraint(), Some("people_email_identity"));
    assert_eq!(
        db.message(),
        "an email address already belongs to another person"
    );
    assert!(db.is_unique_violation());
    let pg = db.downcast_ref::<sqlx::postgres::PgDatabaseError>();
    assert_eq!(pg.detail(), None);
    assert!(!format!("{db}").contains('@'), "{db}");
}

/// What "the same address" is has two spellings: `person_email_key` in the
/// database, which decides a save, and `common::person::email_key`, which
/// the restore preview and the editor use. They must give one answer on
/// every installation, so both fold ASCII only (`COLLATE "C"`).
#[sqlx::test(migrations = "../migrations")]
async fn the_database_and_the_app_agree_on_what_the_same_address_is(pool: PgPool) {
    for value in [
        "ada@example.com",
        " Ada@Example.COM ",
        "\tada@example.com",
        "ada@example.com\n",
        "\u{a0}ada@example.com",
        "ÄDA@example.com",
        "İstanbul@example.com",
        "STRASSE@example.com",
        "straße@example.com",
        "Ǆ@example.com",
        "a b@example.com",
        "",
        "   ",
    ] {
        let in_sql: String = sqlx::query_scalar("SELECT person_email_key($1)")
            .bind(value)
            .fetch_one(&pool)
            .await
            .expect("key");
        assert_eq!(in_sql, common::person::email_key(value), "{value:?}");
    }
}

/// Two saves at once, each of which alone is fine: only one may land. The
/// check and the write are two steps, so the database holds a lock per
/// account between them (the trigger of 056). Without it both pass.
#[sqlx::test(migrations = "../migrations")]
async fn two_saves_at_once_never_both_take_an_address(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    let (one, two) = (
        PgPersonRepo::new(pool.clone()),
        PgPersonRepo::new(pool.clone()),
    );
    for round in 0..10 {
        let address = format!("round{round}@example.com");
        let (first, second) = (
            with_emails("first", &[&address]),
            with_emails("second", &[&address]),
        );
        let (r1, r2) = tokio::join!(one.create("a", &first), two.create("a", &second));
        assert_eq!(
            usize::from(r1.is_ok()) + usize::from(r2.is_ok()),
            1,
            "exactly one of the two: {r1:?} / {r2:?}"
        );
        assert!(email_refused(&r1) || email_refused(&r2), "{r1:?} / {r2:?}");
        // Two accounts at once never wait for, or refuse, each other.
        let (r1, r2) = tokio::join!(one.create("b", &first), two.create("c", &second));
        assert!(r1.is_ok() && r2.is_ok(), "{r1:?} / {r2:?}");
    }
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM people WHERE owner_id = 'a'").await,
        10
    );

    // A save that has written its person and not yet committed: a second
    // save of the same address waits for it, and is refused once it lands.
    let mut held = pool.begin().await.expect("tx");
    sqlx::query("INSERT INTO people (owner_id, display_name, emails) VALUES ('a', 'holder', $1)")
        .bind(email_list(&["held@example.com"]))
        .execute(&mut *held)
        .await
        .expect("the first save");
    let waiting = tokio::spawn({
        let repo = PgPersonRepo::new(pool.clone());
        async move {
            repo.create("a", &with_emails("waits", &["HELD@example.com"]))
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !waiting.is_finished(),
        "it waits for the save that holds the account's lock"
    );
    held.commit().await.expect("commit");
    let late = waiting.await.expect("join");
    assert!(email_refused(&late), "{late:?}");
}

/// The pre-check that names who has an address must judge a save as the
/// database will. For people who already share one that means: each keeps
/// it, with anything else they change, and a third person is told of both.
/// (Read against an empty "before", it would answer 409 to every save of
/// such a person, with no way round left: the owner's decision of
/// 2026-11-18 undone.)
#[sqlx::test(migrations = "../migrations")]
async fn people_who_already_share_an_address_are_not_told_they_collide(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    use common::id::PersonId;
    let repo = PgPersonRepo::new(pool.clone());
    let pair = people_who_share(&pool, "a", &["Ada", "A. Lovelace"], "ada@example.com").await;
    let third = raw_person(&pool, "a", "Third", &[]).await;
    let keeps = with_emails("x", &["ADA@example.com", "new@example.com"]).emails;
    for member in &pair {
        let found = repo
            .email_collisions("a", Some(PersonId(*member)), &keeps)
            .await
            .expect("read");
        assert!(found.is_empty(), "a member keeps it: {found:?}");
        repo.update(
            "a",
            PersonId(*member),
            &with_emails("renamed", &["ada@example.com"]),
            None,
        )
        .await
        .expect("and saves");
    }
    for who in [Some(PersonId(third)), None] {
        let mut found: Vec<uuid::Uuid> = repo
            .email_collisions("a", who, &keeps)
            .await
            .expect("read")
            .into_iter()
            .map(|m| m.id.0)
            .collect();
        found.sort_unstable();
        let mut both = pair.clone();
        both.sort_unstable();
        assert_eq!(found, both, "{who:?} is told of both");
    }
}

/// The lock is per account, and it is taken by an update as well as an
/// insert. Each half is a way the rule could be wrong with every other
/// test green: a lock taken only for new people, and one lock for all
/// accounts.
#[sqlx::test(migrations = "../migrations")]
async fn an_update_waits_for_its_own_accounts_saves_and_no_one_elses(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    use common::id::PersonId;
    let first = raw_person(&pool, "a", "first", &[]).await;
    let second = raw_person(&pool, "a", "second", &[]).await;

    // An update that gives one person the address, not yet committed.
    let mut held = pool.begin().await.expect("tx");
    sqlx::query("UPDATE people SET emails = $1 WHERE id = $2")
        .bind(email_list(&["x@example.com"]))
        .bind(first)
        .execute(&mut *held)
        .await
        .expect("the first update");
    // The same address for the other person: it waits.
    let waiting = tokio::spawn({
        let repo = PgPersonRepo::new(pool.clone());
        async move {
            repo.update(
                "a",
                PersonId(second),
                &with_emails("second", &["X@example.com"]),
                None,
            )
            .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "an update waits as a create does");
    // Another account is not held up by it.
    let other = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        PgPersonRepo::new(pool.clone()).create("b", &with_emails("b's", &["x@example.com"])),
    )
    .await
    .expect("another account's save does not wait");
    assert!(other.is_ok(), "{other:?}");

    held.commit().await.expect("commit");
    let late = waiting.await.expect("join");
    assert!(email_refused(&late), "{late:?}");
}

/// Two ways round the rule that are not a save of `emails`: a person
/// moved to another account, and an update of something else in which a
/// BEFORE trigger changes the list. Nothing in the app does either today.
#[sqlx::test(migrations = "../migrations")]
async fn the_rule_holds_for_writes_that_are_not_a_save_of_the_list(pool: PgPool) {
    let moved = raw_person(&pool, "a", "to be moved", &["x@example.com"]).await;
    raw_person(&pool, "b", "b's own", &["x@example.com"]).await;
    let third = raw_person(&pool, "b", "b's third", &[]).await;
    let refused = |r: Result<sqlx::postgres::PgQueryResult, sqlx::Error>| match r {
        Err(sqlx::Error::Database(db)) => db.constraint() == Some("people_email_identity"),
        _ => false,
    };

    // Into an account that has the address: every address is new there.
    let into_b = sqlx::query("UPDATE people SET owner_id = 'b' WHERE id = $1")
        .bind(moved)
        .execute(&pool)
        .await;
    assert!(refused(into_b));
    // Into one that doesn't: fine.
    sqlx::query("UPDATE people SET owner_id = 'c' WHERE id = $1")
        .bind(moved)
        .execute(&pool)
        .await
        .expect("an account without the address");

    sql(
        &pool,
        r#"CREATE FUNCTION sneak() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN
               IF NEW.display_name = 'sneak' THEN
                   NEW.emails := '[{"label": "", "value": "X@example.com", "preferred": false}]'::jsonb;
               END IF;
               RETURN NEW;
           END $$"#,
    )
    .await;
    sql(
        &pool,
        "CREATE TRIGGER a_sneak BEFORE UPDATE ON people FOR EACH ROW EXECUTE FUNCTION sneak()",
    )
    .await;
    let sneaked = sqlx::query("UPDATE people SET display_name = 'sneak' WHERE id = $1")
        .bind(third)
        .execute(&pool)
        .await;
    assert!(refused(sneaked), "an update that never names the list");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM people WHERE display_name = 'sneak'"
        )
        .await,
        0
    );
}

/// No one writes a person while a restore replaces the registry. A save
/// that landed between the restore's delete and its inserts saw none of
/// the archive's people, so the rule had nothing to refuse it by. It
/// waits, and is judged against what was restored.
#[sqlx::test(migrations = "../migrations")]
async fn a_save_waits_for_a_restore_and_is_judged_against_what_it_restored(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    let people = PgPersonRepo::new(pool.clone());
    people
        .create("a", &with_emails("In The Backup", &["kept@example.com"]))
        .await
        .expect("kept");
    create_node(&pool, "a", "restore host").await;
    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);

    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    let save = |name: &'static str, address: &'static str| {
        tokio::spawn({
            let repo = PgPersonRepo::new(pool.clone());
            async move { repo.create("a", &with_emails(name, &[address])).await }
        })
    };
    let same = save("meanwhile, the same address", "KEPT@example.com");
    let another = save("meanwhile, another address", "other@example.com");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !same.is_finished() && !another.is_finished(),
        "saves wait for the restore"
    );
    // Reading is not held up.
    let seen = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        people.list("a", None, 10),
    )
    .await
    .expect("a read does not wait");
    assert!(seen.is_ok());

    tx.commit().await.expect("commit");
    let same = same.await.expect("join");
    assert!(email_refused(&same), "{same:?}");
    another.await.expect("join").expect("a free address saves");
    assert_eq!(scalar(&pool, "SELECT count(*) FROM people").await, 2);
}

/// A large group that shares one address: the report counts every one of
/// them, lists each with the first others and says exactly how many more.
#[sqlx::test(migrations = "../migrations")]
async fn a_large_group_that_shares_an_address_is_cut_with_exact_counts(pool: PgPool) {
    use common::data_health::{RELATED_CAP, RuleId};
    let names: Vec<String> = (0..25).map(|i| format!("Person {i:02}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    people_who_share(&pool, "a", &names, "all@example.com").await;
    let report = health(&pool, "a").await;
    let rule = &report[&RuleId::SharedEmail];
    assert_eq!(rule.count, 25);
    assert_eq!(rule.items.len(), 25);
    for item in &rule.items {
        assert_eq!(item.related.len(), RELATED_CAP, "{}", item.subject.label);
        assert_eq!(item.more, 24 - RELATED_CAP as u64, "{}", item.subject.label);
    }
    // In name order, and each person's others too.
    assert_eq!(rule.items[0].subject.label, "Person 00");
    assert_eq!(rule.items[0].related[0].label, "Person 01");
    assert_eq!(rule.items[24].subject.label, "Person 24");
}

/// The rule needs to see what the save before it committed. Only READ
/// COMMITTED gives its check a fresh look after the lock; under a snapshot
/// taken earlier two saves could both pass. So a person with a new
/// address is not written under any other isolation: refused, in words.
#[sqlx::test(migrations = "../migrations")]
async fn a_new_address_is_not_written_under_a_stale_snapshot(pool: PgPool) {
    for level in ["REPEATABLE READ", "SERIALIZABLE"] {
        let mut tx = pool.begin().await.expect("tx");
        sqlx::query(&format!("SET TRANSACTION ISOLATION LEVEL {level}"))
            .execute(&mut *tx)
            .await
            .expect("level");
        let err = sqlx::query(
            "INSERT INTO people (owner_id, display_name, emails) VALUES ('a', 'x', $1)",
        )
        .bind(email_list(&["stale@example.com"]))
        .execute(&mut *tx)
        .await
        .expect_err("refused");
        assert!(
            err.to_string()
                .contains("people are written under read committed"),
            "{level}: {err}"
        );
        drop(tx);
        // A person with no address at all has nothing to check.
        let mut tx = pool.begin().await.expect("tx");
        sqlx::query(&format!("SET TRANSACTION ISOLATION LEVEL {level}"))
            .execute(&mut *tx)
            .await
            .expect("level");
        sqlx::query("INSERT INTO people (owner_id, display_name) VALUES ('a', 'no address')")
            .execute(&mut *tx)
            .await
            .expect("nothing new, nothing refused");
        tx.rollback().await.expect("rollback");
    }
    assert_eq!(scalar(&pool, "SELECT count(*) FROM people").await, 0);
}

/// People who share an address are brought back by a restore as they are
/// (never merged, never trimmed), listed in Data health to their owner
/// alone, and counted for the admin as a number. The rule is off only for
/// the restore's own inserts.
#[sqlx::test(migrations = "../migrations")]
async fn people_who_share_an_address_come_back_from_a_restore_and_are_listed(pool: PgPool) {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use super::person::{PersonRepo, PgPersonRepo};
    use common::data_health::RuleId;
    let people = PgPersonRepo::new(pool.clone());
    let mut a = people_who_share(
        &pool,
        "a",
        &["Ada", "Ada L.", "A. Lovelace"],
        "ada@example.com",
    )
    .await;
    let b = people_who_share(&pool, "b", &["Bob", "Robert"], "bob@example.com").await;
    // SECURITY: one address, once in each of two accounts: a pair to
    // nobody. Counted across accounts it would say they know one person.
    people
        .create("a", &with_emails("Alone", &["both@example.com"]))
        .await
        .expect("a's");
    people
        .create("b", &with_emails("Also alone", &["both@example.com"]))
        .await
        .expect("b's");
    create_node(&pool, "a", "restore host").await;

    let check = || async {
        let report = health(&pool, "a").await;
        let rule = &report[&RuleId::SharedEmail];
        let mut listed = subjects(&report, RuleId::SharedEmail);
        listed.sort_unstable();
        assert_eq!(rule.count, 3);
        // Each of the three, with the two others; and no address in it.
        for item in &rule.items {
            assert_eq!(item.related.len(), 2, "{item:?}");
            assert!(item.related.iter().all(|r| r.id != item.subject.id));
        }
        let told = serde_json::to_string(rule).expect("json");
        assert!(!told.contains('@'), "{told}");
        assert!(!told.contains("Bob"), "another account's person: {told}");
        assert_eq!(health(&pool, "b").await[&RuleId::SharedEmail].count, 2);
        assert_eq!(health(&pool, "c").await[&RuleId::SharedEmail].count, 0);
        // The admin's number is the accounts' own, added up.
        let counts = PgDataHealthRepo::new(pool.clone())
            .counts_all()
            .await
            .expect("counts");
        let admin = counts
            .iter()
            .find(|c| c.rule == RuleId::SharedEmail)
            .map(|c| c.count);
        assert_eq!(admin, Some(5));
        listed
    };
    a.sort_unstable();
    assert_eq!(check().await, a);
    assert_eq!(b.len(), 2);

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    assert_eq!(common::person::shared_email_people(&data.people), 5);

    // On one connection, so what is left on it afterwards can be read.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("a restore brings the pairs back");
    // Inside the restore's own transaction the rule is on again once the
    // people are in. (A savepoint: a refused statement would otherwise
    // end the transaction.)
    {
        let mut point = sqlx::Acquire::begin(&mut *tx).await.expect("savepoint");
        let late = sqlx::query(
            "INSERT INTO people (owner_id, display_name, emails) VALUES ('a', 'late', $1)",
        )
        .bind(email_list(&["ada@example.com"]))
        .execute(&mut *point)
        .await;
        assert!(
            late.is_err(),
            "the rule is back for the rest of the restore"
        );
        point.rollback().await.expect("rollback");
    }
    tx.commit().await.expect("commit");
    // SECURITY: the setting ended with the transaction. A plain SET would
    // leave the rule off for whoever gets this connection from the pool.
    let left: Option<String> =
        sqlx::query_scalar("SELECT current_setting('ember.restoring_people', true)")
            .fetch_one(&mut *conn)
            .await
            .expect("setting");
    assert_ne!(left.as_deref(), Some("on"));
    drop(conn);

    assert_eq!(scalar(&pool, "SELECT count(*) FROM people").await, 7);
    assert_eq!(check().await, a, "the same people, as they were");
    let new = people
        .create("a", &with_emails("new", &["ADA@example.com"]))
        .await;
    assert!(email_refused(&new), "{new:?}");
}

#[sqlx::test(migrations = "../migrations")]
async fn memberships_are_unique_node_scoped_and_cascade(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    let repo = PgPersonRepo::new(pool.clone());
    let project = create_node(&pool, "a", "Project X").await;
    let other = create_node(&pool, "a", "Project Y").await;
    let ada = repo.create("a", &person("Ada", None)).await.unwrap();

    let m = repo
        .add_membership(project.id, ada.id, Some("Sponsor"), Some("kickoff"))
        .await
        .unwrap();
    // One membership per person per node.
    assert!(matches!(
        repo.add_membership(project.id, ada.id, None, None).await,
        Err(EmberTroveError::AlreadyExists(_))
    ));
    repo.add_membership(other.id, ada.id, Some("sponsor"), None)
        .await
        .unwrap();

    let on_project = repo.memberships_for_node(project.id).await.unwrap();
    assert_eq!(on_project.len(), 1);
    assert_eq!(
        (
            on_project[0].role.as_deref(),
            on_project[0].person.display_name.as_str()
        ),
        (Some("Sponsor"), "Ada")
    );

    // "Used in" and the role suggestions (case variants are one role).
    let used = repo.usages("a", ada.id).await.unwrap();
    assert_eq!(
        used.iter()
            .map(|u| u.node_title.as_str())
            .collect::<Vec<_>>(),
        ["Project X", "Project Y"]
    );
    assert!(matches!(
        repo.usages("b", ada.id).await,
        Err(EmberTroveError::NotFound(_))
    ));
    let roles = repo.role_counts("a").await.unwrap();
    assert_eq!((roles.len(), roles[0].count), (1, 2));
    assert!(repo.role_counts("b").await.unwrap().is_empty());

    // Update and remove are scoped to the path's node.
    assert!(matches!(
        repo.update_membership(other.id, m, Some("x"), None).await,
        Err(EmberTroveError::NotFound(_))
    ));
    repo.update_membership(project.id, m, Some("Approver"), None)
        .await
        .unwrap();
    assert!(matches!(
        repo.remove_membership(other.id, m).await,
        Err(EmberTroveError::NotFound(_))
    ));
    repo.remove_membership(project.id, m).await.unwrap();
    // Removing a membership never deletes the person.
    assert!(repo.get("a", ada.id).await.is_ok());

    // Deleting a node or a person removes their memberships.
    PgNodeRepo::new(pool.clone())
        .delete(other.id)
        .await
        .unwrap();
    assert!(repo.usages("a", ada.id).await.unwrap().is_empty());
    repo.add_membership(project.id, ada.id, None, None)
        .await
        .unwrap();
    repo.delete("a", ada.id).await.unwrap();
    assert!(
        repo.memberships_for_node(project.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn the_database_refuses_an_oversized_person(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    // Defence in depth behind `common::person::normalize`.
    let res = PgPersonRepo::new(pool)
        .create("a", &person(&"x".repeat(201), None))
        .await;
    assert!(res.is_err());
}

// ── Activity hardening (S1a-1, #208) ──────────────────────────────────────────

// Fixture helper, not a #[test] fn, so clippy's allow-expect-in-tests
// doesn't reach it: a failed fixture must fail the test that called it.
#[allow(clippy::expect_used)]
async fn insert_raw_activity(pool: &PgPool, node: uuid::Uuid, action: &str) -> uuid::Uuid {
    sqlx::query_scalar(
        "INSERT INTO activity_log (node_id, subject_id, action, metadata) \
         VALUES ($1, 'alice', $2, '{\"k\":\"v\"}') RETURNING id",
    )
    .bind(node)
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("raw activity")
}

#[sqlx::test(migrations = "../migrations")]
async fn activity_reads_skip_an_action_this_build_does_not_know(pool: PgPool) {
    use super::activity::{ActivityRepo, PgActivityRepo};
    use common::{activity::ActivityAction, id::NodeId};

    let node = create_node(&pool, "alice", "activity tolerant").await;
    let repo = PgActivityRepo::new(pool.clone());
    repo.record(
        node.id,
        "alice",
        ActivityAction::Edited,
        serde_json::json!({}),
    )
    .await
    .expect("record");
    // A row a newer release wrote: one unknown action used to fail the
    // whole list (and the dashboard recap with it).
    for _ in 0..3 {
        insert_raw_activity(&pool, node.id.0, "an_action_from_the_future").await;
    }
    // Newer than the known row, so they'd fill a short page if they counted.
    sqlx::query(
        "UPDATE activity_log SET created_at = now() + interval '1 hour' WHERE action <> 'edited'",
    )
    .execute(&pool)
    .await
    .expect("age rows");

    let listed = repo.list(NodeId(node.id.0), 50, None).await.expect("list");
    assert_eq!(listed.len(), 1, "the unknown rows are skipped, not fatal");
    assert_eq!(listed[0].action, ActivityAction::Edited);
    let page = repo
        .list(NodeId(node.id.0), 1, None)
        .await
        .expect("short page");
    assert_eq!(
        page.len(),
        1,
        "unknown rows don't use up the LIMIT: the known row still shows"
    );

    let recent = repo
        .list_recent_for_owner("alice", Timestamp::now() - Duration::hours(1), 1)
        .await
        .expect("recent");
    assert_eq!(
        recent.len(),
        1,
        "the recap skips them too, before its LIMIT"
    );
    assert_eq!(recent[0].entry.action, ActivityAction::Edited);
}

#[sqlx::test(migrations = "../migrations")]
async fn activity_list_all_keeps_every_row_verbatim(pool: PgPool) {
    use super::activity::{ActivityRepo, PgActivityRepo};

    let a = create_node(&pool, "alice", "activity all a").await;
    let b = create_node(&pool, "bob", "activity all b").await;
    let known = insert_raw_activity(&pool, a.id.0, "edited").await;
    let unknown = insert_raw_activity(&pool, b.id.0, "an_action_from_the_future").await;

    let all = PgActivityRepo::new(pool.clone())
        .list_all()
        .await
        .expect("list_all");
    let ids: Vec<_> = all.iter().map(|r| r.id.0).collect();
    assert!(ids.contains(&known) && ids.contains(&unknown), "all owners");
    let row = all.iter().find(|r| r.id.0 == unknown).expect("unknown row");
    assert_eq!(row.action, "an_action_from_the_future", "raw action kept");
    assert_eq!(row.metadata, serde_json::json!({"k": "v"}));
}

#[sqlx::test(migrations = "../migrations")]
async fn restoring_activity_skips_rows_whose_node_is_not_restored(pool: PgPool) {
    use common::{
        activity::ActivityRecord,
        id::{ActivityId, NodeId},
    };
    use std::collections::HashSet;

    let node = create_node(&pool, "alice", "activity restore").await;
    let at = Timestamp::parse("2026-01-02T03:04:05Z").expect("ts");
    let kept = ActivityRecord {
        id: ActivityId(uuid::Uuid::new_v4()),
        node_id: node.id,
        subject_id: "alice".to_string(),
        action: "an_action_from_the_future".to_string(),
        metadata: serde_json::json!({"from": null, "to": "Active"}),
        created_at: at,
    };
    // A node created while the backup was being read: its activity made it
    // into the archive but the node didn't. Restoring it would fail the FK
    // and abort the whole restore.
    let orphan = ActivityRecord {
        id: ActivityId(uuid::Uuid::new_v4()),
        node_id: NodeId(uuid::Uuid::new_v4()),
        ..kept.clone()
    };
    let restored_nodes: HashSet<uuid::Uuid> = [node.id.0].into_iter().collect();

    let mut tx = pool.begin().await.expect("tx");
    let n = crate::backup::restore_activity(&mut tx, &[kept.clone(), orphan], &restored_nodes)
        .await
        .expect("restore activity");
    tx.commit().await.expect("commit");
    assert_eq!(n, 1, "only the row whose node exists is restored");

    let (id, action, metadata, created_at): (uuid::Uuid, String, serde_json::Value, Timestamp) =
        sqlx::query_as(
            "SELECT id, action, metadata, created_at FROM activity_log WHERE node_id = $1",
        )
        .bind(node.id.0)
        .fetch_one(&pool)
        .await
        .expect("restored row");
    assert_eq!(id, kept.id.0, "id kept");
    assert_eq!(action, kept.action, "unknown action kept verbatim");
    assert_eq!(metadata, kept.metadata);
    assert_eq!(created_at, at, "original time kept");
}

#[sqlx::test(migrations = "../migrations")]
async fn a_restore_brings_the_activity_log_back(pool: PgPool) {
    use super::activity::{ActivityRepo, PgActivityRepo};
    use common::backup::BackupData;

    // The real path: back up, then restore (which deletes every node and so
    // cascades the log away) and check History came back as it was.
    let a = create_node(&pool, "alice", "restore history a").await;
    let b = create_node(&pool, "bob", "restore history b").await;
    insert_raw_activity(&pool, a.id.0, "edited").await;
    insert_raw_activity(&pool, b.id.0, "an_action_from_the_future").await;

    let nodes = PgNodeRepo::new(pool.clone())
        .list_all()
        .await
        .expect("nodes");
    let activity = PgActivityRepo::new(pool.clone())
        .list_all()
        .await
        .expect("activity");
    assert_eq!(activity.len(), 2);
    let data = BackupData {
        nodes,
        edges: vec![],
        tags: vec![],
        notes: vec![],
        tasks: vec![],
        attachments: vec![],
        node_links: vec![],
        favorites: vec![],
        permissions: vec![],
        node_versions: vec![],
        node_positions: vec![],
        people: vec![],
        node_people: vec![],
        activity: activity.clone(),
        captures: vec![],
        ..BackupData::default()
    };

    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");

    let after = PgActivityRepo::new(pool.clone())
        .list_all()
        .await
        .expect("activity after");
    assert_eq!(
        after, activity,
        "every row back, verbatim, unknown action too"
    );
}

// ── Status-change history (S1a-2, #208) ───────────────────────────────────────

fn actor(sub: &str) -> super::activity::ActivityActor {
    super::activity::ActivityActor {
        subject_id: sub.to_string(),
        metadata: serde_json::json!({ "actor_name": "Alice" }),
    }
}

fn status_upd(
    ps: Option<Option<&str>>,
    expected: Option<Timestamp>,
) -> common::node::UpdateNodeRequest {
    common::node::UpdateNodeRequest {
        title: None,
        body: None,
        metadata: None,
        status: None,
        project_status: ps.map(|o| o.map(str::to_string)),
        expected_updated_at: expected,
    }
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn status_rows(pool: &PgPool, node: uuid::Uuid) -> Vec<(serde_json::Value, Timestamp)> {
    sqlx::query_as(
        "SELECT metadata, created_at FROM activity_log \
         WHERE node_id = $1 AND action = 'status_changed' ORDER BY created_at",
    )
    .bind(node)
    .fetch_all(pool)
    .await
    .expect("status rows")
}

#[sqlx::test(migrations = "../migrations")]
async fn a_status_change_is_logged_once_with_from_to_and_the_nodes_time(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let mut req = node_req("status history");
    req.node_type = NodeType::Project;
    req.project_status = Some("Active".to_string());
    let n = repo.create("alice", req).await.expect("create");

    let changed = repo
        .update(
            n.id,
            status_upd(Some(Some("Blocked")), None),
            &actor("alice"),
        )
        .await
        .expect("change");
    let rows = status_rows(&pool, n.id.0).await;
    assert_eq!(rows.len(), 1, "one entry per change");
    assert_eq!(rows[0].0["from"], "Active");
    assert_eq!(rows[0].0["to"], "Blocked");
    assert_eq!(rows[0].0["actor_name"], "Alice", "actor metadata kept");
    assert!(
        rows[0].1 >= changed.updated_at,
        "stamped after the lock, never before the change"
    );

    // No change, or a change to something else, logs nothing.
    repo.update(
        n.id,
        status_upd(Some(Some("Blocked")), None),
        &actor("alice"),
    )
    .await
    .expect("same status");
    let mut title_only = status_upd(None, None);
    title_only.title = Some("status history renamed".to_string());
    repo.update(n.id, title_only, &actor("alice"))
        .await
        .expect("title");
    assert_eq!(status_rows(&pool, n.id.0).await.len(), 1);

    // Clearing is a change too.
    repo.update(n.id, status_upd(Some(None), None), &actor("alice"))
        .await
        .expect("clear");
    let rows = status_rows(&pool, n.id.0).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].0["from"], "Blocked");
    assert!(rows[1].0["to"].is_null());
}

#[sqlx::test(migrations = "../migrations")]
async fn a_refused_update_logs_no_status_change(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let mut req = node_req("status refused");
    req.node_type = NodeType::Project;
    req.project_status = Some("Active".to_string());
    let n = repo.create("alice", req).await.expect("create");

    let stale = n.updated_at - Duration::seconds(5);
    let r = repo
        .update(
            n.id,
            status_upd(Some(Some("Done")), Some(stale)),
            &actor("alice"),
        )
        .await;
    assert!(
        matches!(r, Err(EmberTroveError::PreconditionFailed(_))),
        "stale version is a 412, got {r:?}"
    );
    let missing = repo
        .update(
            common::id::NodeId(uuid::Uuid::new_v4()),
            status_upd(Some(Some("Done")), None),
            &actor("alice"),
        )
        .await;
    assert!(matches!(missing, Err(EmberTroveError::NotFound(_))));
    assert!(status_rows(&pool, n.id.0).await.is_empty());
    let still = repo.get(n.id).await.expect("get");
    assert_eq!(still.project_status.as_deref(), Some("Active"));
}

#[sqlx::test(migrations = "../migrations")]
async fn a_status_change_and_its_history_entry_commit_together(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let mut req = node_req("status atomic");
    req.node_type = NodeType::Project;
    req.project_status = Some("Active".to_string());
    let n = repo.create("alice", req).await.expect("create");

    // Make the history insert fail: the status change must not land alone.
    sqlx::query(
        "ALTER TABLE activity_log ADD CONSTRAINT no_status_rows \
         CHECK (action <> 'status_changed')",
    )
    .execute(&pool)
    .await
    .expect("constraint");
    let r = repo
        .update(
            n.id,
            status_upd(Some(Some("Blocked")), None),
            &actor("alice"),
        )
        .await;
    assert!(r.is_err(), "the failed history write fails the update");
    let still = repo.get(n.id).await.expect("get");
    assert_eq!(
        still.project_status.as_deref(),
        Some("Active"),
        "rolled back together"
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn latest_of_finds_the_last_edit_past_a_status_change(pool: PgPool) {
    use super::activity::{ActivityRepo, PgActivityRepo};
    use common::activity::ActivityAction;

    let n = create_node(&pool, "alice", "latest edit").await;
    let first = insert_raw_activity(&pool, n.id.0, "edited").await;
    insert_raw_activity(&pool, n.id.0, "status_changed").await;
    sqlx::query(
        "UPDATE activity_log SET created_at = created_at + interval '1 minute' \
         WHERE action = 'status_changed'",
    )
    .execute(&pool)
    .await
    .expect("order");

    let repo = PgActivityRepo::new(pool.clone());
    let latest = repo
        .latest_of(n.id, ActivityAction::Edited)
        .await
        .expect("latest");
    assert_eq!(
        latest.map(|e| e.id.0),
        Some(first),
        "a newer status change doesn't hide the last edit"
    );
    let none = repo
        .latest_of(n.id, ActivityAction::TagAdded)
        .await
        .expect("none");
    assert!(none.is_none());
}

// ── Data health report (S1b-2, #208) ──────────────────────────────────────────

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_exec(pool: &PgPool, sql: &str, ids: &[uuid::Uuid]) {
    let mut q = sqlx::query(sql);
    for id in ids {
        q = q.bind(id);
    }
    q.execute(pool).await.expect("fixture sql");
}

/// Recreate the pre-041 state, where a `related_to` could be stored both
/// ways (#226), so tests of legacy data can seed such a pair.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn allow_legacy_related_pairs(pool: &PgPool) {
    sqlx::query("DROP INDEX edges_related_to_once")
        .execute(pool)
        .await
        .expect("drop the related_to index");
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_edge(pool: &PgPool, source: uuid::Uuid, target: uuid::Uuid, edge_type: &str) {
    sqlx::query(
        "INSERT INTO edges (source_id, target_id, edge_type) VALUES ($1, $2, $3::edge_type)",
    )
    .bind(source)
    .bind(target)
    .bind(edge_type)
    .execute(pool)
    .await
    .expect("raw edge");
}

/// [`raw_edge`], answering the new link's id.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_edge_id(
    pool: &PgPool,
    source: uuid::Uuid,
    target: uuid::Uuid,
    edge_type: &str,
) -> uuid::Uuid {
    sqlx::query_scalar(
        "INSERT INTO edges (source_id, target_id, edge_type) VALUES ($1, $2, $3::edge_type) \
         RETURNING id",
    )
    .bind(source)
    .bind(target)
    .bind(edge_type)
    .fetch_one(pool)
    .await
    .expect("raw edge")
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn share(pool: &PgPool, node: uuid::Uuid, with: &str) {
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
         VALUES ($1, $2, 'viewer', 'test')",
    )
    .bind(node)
    .bind(with)
    .execute(pool)
    .await
    .expect("share");
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_task(pool: &PgPool, owner: &str, node: uuid::Uuid, title: &str) -> uuid::Uuid {
    sqlx::query_scalar(
        "INSERT INTO node_tasks (owner_id, node_id, title) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(owner)
    .bind(node)
    .bind(title)
    .fetch_one(pool)
    .await
    .expect("raw task")
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn health(
    pool: &PgPool,
    owner: &str,
) -> std::collections::HashMap<common::data_health::RuleId, common::data_health::RuleReport> {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    PgDataHealthRepo::new(pool.clone())
        .report_for(owner)
        .await
        .expect("report")
        .into_iter()
        .map(|r| (r.rule, r))
        .collect()
}

fn subjects(
    report: &std::collections::HashMap<
        common::data_health::RuleId,
        common::data_health::RuleReport,
    >,
    rule: common::data_health::RuleId,
) -> Vec<uuid::Uuid> {
    report
        .get(&rule)
        .map(|r| r.items.iter().map(|v| v.subject.id).collect())
        .unwrap_or_default()
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_lists_what_a_kind_may_not_carry(pool: PgPool) {
    use common::data_health::RuleId;

    let article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    let project = insert_raw_node(&pool, "alice", "project", "a project", "").await;
    let on_article = raw_task(&pool, "alice", article, "task on an article").await;
    raw_task(&pool, "alice", project, "task on a project").await;
    // Bob's own: each person is told of what is on their own nodes.
    let bobs_area = insert_raw_node(&pool, "bob", "area", "bob's area", "").await;
    let bobs = raw_task(&pool, "bob", bobs_area, "bob's task on an area").await;
    raw_exec(
        &pool,
        "UPDATE nodes SET project_status = 'Active', status = 'archived' WHERE id = $1",
        &[article],
    )
    .await;
    let person: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO people (owner_id, display_name) VALUES ('alice', 'Ada') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("person");
    raw_exec(
        &pool,
        "INSERT INTO node_people (node_id, person_id) VALUES ($1, $2)",
        &[article, person],
    )
    .await;

    let alice = health(&pool, "alice").await;
    assert_eq!(subjects(&alice, RuleId::TaskOnNonProject), vec![on_article]);
    let item = &alice[&RuleId::TaskOnNonProject].items[0];
    assert_eq!(item.subject.node_id, Some(article), "links to its node");
    assert!(item.subject.archived, "its node is archived");
    assert_eq!(item.related[0].id, article);
    assert!(!item.subject.closed);
    assert_eq!(subjects(&alice, RuleId::StatusOnNonProject), vec![article]);
    assert!(alice[&RuleId::StatusOnNonProject].items[0].subject.archived);
    assert_eq!(
        subjects(&alice, RuleId::MembershipOnNonProject),
        vec![person]
    );
    let membership = alice[&RuleId::MembershipOnNonProject].items[0]
        .membership
        .clone()
        .expect("its Remove fix needs the membership");
    assert!(
        membership.node_owned,
        "alice owns the article: she may remove it"
    );

    let bob = health(&pool, "bob").await;
    assert_eq!(subjects(&bob, RuleId::TaskOnNonProject), vec![bobs]);
    for rule in [RuleId::StatusOnNonProject, RuleId::MembershipOnNonProject] {
        assert!(
            subjects(&bob, rule).is_empty(),
            "bob sees none of alice's {rule:?}"
        );
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_puts_each_bad_contains_edge_under_one_rule(pool: PgPool) {
    use common::data_health::RuleId;

    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    let reference = insert_raw_node(&pool, "alice", "reference", "a reference", "").await;
    let project = insert_raw_node(&pool, "alice", "project", "a project", "").await;
    let sub_area = insert_raw_node(&pool, "alice", "area", "an area in a project", "").await;
    raw_edge(&pool, area, reference, "contains").await; // a contained Reference
    raw_edge(&pool, project, sub_area, "contains").await; // not in the table
    raw_edge(&pool, area, project, "contains").await; // fine

    // Bob's Area, shared with alice, holding a second Reference of hers:
    // alice sees both ends; bob can't see the Reference, so it's never
    // named to him.
    let bobs = insert_raw_node(&pool, "bob", "area", "bob's shared area", "").await;
    share(&pool, bobs, "alice").await;
    let resource = insert_raw_node(&pool, "alice", "reference", "a second reference", "").await;
    raw_edge(&pool, bobs, resource, "contains").await;

    let alice = health(&pool, "alice").await;
    let mut contained = subjects(&alice, RuleId::ContainedReference);
    contained.sort();
    let mut expected = vec![reference, resource];
    expected.sort();
    assert_eq!(contained, expected);
    assert_eq!(
        subjects(&alice, RuleId::ContainmentNotAllowed),
        vec![sub_area]
    );

    let bob = health(&pool, "bob").await;
    assert!(
        subjects(&bob, RuleId::ContainedReference).is_empty(),
        "bob can't see alice's second Reference, so the edge isn't his to see"
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_finds_area_dependencies_with_their_link(pool: PgPool) {
    use common::data_health::RuleId;

    let project = insert_raw_node(&pool, "alice", "project", "a project", "").await;
    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    let other = insert_raw_node(&pool, "alice", "project", "another project", "").await;
    raw_edge(&pool, project, area, "depends_on").await;
    raw_edge(&pool, project, other, "depends_on").await; // fine

    let alice = health(&pool, "alice").await;
    assert_eq!(subjects(&alice, RuleId::DependsOnArea), vec![project]);
    // The item names the link its fixes act on (#228).
    let links = &alice[&RuleId::DependsOnArea].items[0].links;
    assert_eq!(links.len(), 1);
    assert_eq!((links[0].source, links[0].target), (project, area));
    assert!(links[0].removable());
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_keeps_an_exact_count_past_the_item_cap(pool: PgPool) {
    use common::data_health::{ITEM_CAP, RuleId};

    // Tasks on an Area: older data, which only raw SQL can still make.
    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    for i in 0..(ITEM_CAP + 5) {
        raw_task(&pool, "alice", area, &format!("task {i}")).await;
    }
    let alice = health(&pool, "alice").await;
    let outside = &alice[&RuleId::TaskOnNonProject];
    assert_eq!(outside.count, (ITEM_CAP + 5) as u64);
    assert_eq!(outside.items.len(), ITEM_CAP);
    assert_eq!(
        alice.len(),
        RuleId::ALL.len(),
        "every rule reports, clean or not"
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_finds_loops_only_through_nodes_the_owner_can_see(pool: PgPool) {
    use common::data_health::RuleId;

    // Alice's own contains loop.
    let a = insert_raw_node(&pool, "alice", "area", "loop a", "").await;
    let b = insert_raw_node(&pool, "alice", "area", "loop b", "").await;
    raw_edge(&pool, a, b, "contains").await;
    raw_edge(&pool, b, a, "contains").await;

    // A depends_on loop through bob's node, shared with alice: hers to see.
    let mine = insert_raw_node(&pool, "alice", "project", "my project", "").await;
    let bobs = insert_raw_node(&pool, "bob", "project", "bob's shared project", "").await;
    share(&pool, bobs, "alice").await;
    raw_edge(&pool, mine, bobs, "depends_on").await;
    raw_edge(&pool, bobs, mine, "depends_on").await;

    // A derived_from loop through a node alice can't see: never reported
    // to her, so the hidden node is neither named nor counted.
    let x = insert_raw_node(&pool, "alice", "article", "derived x", "").await;
    let hidden = insert_raw_node(&pool, "bob", "article", "bob's private draft", "").await;
    raw_edge(&pool, x, hidden, "derived_from").await;
    raw_edge(&pool, hidden, x, "derived_from").await;

    let alice = health(&pool, "alice").await;
    let contains = &alice[&RuleId::ContainsCycle];
    assert_eq!(contains.count, 1);
    let cycle: Vec<_> = std::iter::once(contains.items[0].subject.id)
        .chain(contains.items[0].related.iter().map(|r| r.id))
        .collect();
    assert_eq!(cycle.len(), 2);
    assert!(cycle.contains(&a) && cycle.contains(&b));

    let depends = &alice[&RuleId::DependsOnCycle];
    assert_eq!(depends.count, 1, "found through the shared node");
    assert_eq!(
        alice[&RuleId::DerivedFromCycle].count,
        0,
        "hidden node: not hers"
    );

    // Bob can't see alice's project, so the depends_on loop isn't visible
    // to him; the derived_from loop runs through alice's hidden-to-him node.
    let bob = health(&pool, "bob").await;
    assert_eq!(bob[&RuleId::DependsOnCycle].count, 0);
    assert_eq!(bob[&RuleId::DerivedFromCycle].count, 0);
    assert_eq!(bob[&RuleId::ContainsCycle].count, 0);
}

#[sqlx::test(migrations = "../migrations")]
async fn admin_data_health_counts_everything_once_and_names_nothing(pool: PgPool) {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use common::data_health::RuleId;

    // A cross-owner loop counts once, not once per owner.
    let a = insert_raw_node(&pool, "alice", "project", "a", "").await;
    let b = insert_raw_node(&pool, "bob", "project", "b", "").await;
    raw_edge(&pool, a, b, "depends_on").await;
    raw_edge(&pool, b, a, "depends_on").await;
    let area = insert_raw_node(&pool, "bob", "area", "an area", "").await;
    let reference = insert_raw_node(&pool, "bob", "reference", "a ref", "").await;
    raw_edge(&pool, area, reference, "contains").await;
    // A task outside a Project in each account; one in the trash is not
    // counted.
    let article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    raw_task(&pool, "alice", article, "alice's, on an article").await;
    raw_task(&pool, "bob", area, "bob's, on an area").await;
    let trashed = raw_task(&pool, "bob", area, "bob's, deleted").await;
    raw_exec(
        &pool,
        "UPDATE node_tasks SET deleted_at = now() WHERE id = $1",
        &[trashed],
    )
    .await;

    let counts: std::collections::HashMap<RuleId, u64> = PgDataHealthRepo::new(pool.clone())
        .counts_all()
        .await
        .expect("counts")
        .into_iter()
        .map(|c| (c.rule, c.count))
        .collect();
    assert_eq!(counts.len(), RuleId::ALL.len(), "every rule counted");
    assert_eq!(counts[&RuleId::TaskOnNonProject], 2, "both accounts");
    assert_eq!(counts[&RuleId::DependsOnCycle], 1, "one loop, once");
    assert_eq!(counts[&RuleId::ContainedReference], 1);
    assert_eq!(
        counts[&RuleId::ContainmentNotAllowed],
        0,
        "one rule per edge"
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn a_loop_is_shown_through_the_readers_own_node(pool: PgPool) {
    use common::data_health::RuleId;

    // One looping group {mine, b1, b2}: mine ↔ b1 and b1 ↔ b2, where b1 and
    // b2 are bob's, shared with alice. Whatever the ids sort to, the path
    // alice is shown must start at her node: a loop she can break.
    let mine = insert_raw_node(&pool, "alice", "project", "mine", "").await;
    let b1 = insert_raw_node(&pool, "bob", "project", "b1", "").await;
    let b2 = insert_raw_node(&pool, "bob", "project", "b2", "").await;
    share(&pool, b1, "alice").await;
    share(&pool, b2, "alice").await;
    for (s, t) in [(mine, b1), (b1, mine), (b1, b2), (b2, b1)] {
        raw_edge(&pool, s, t, "depends_on").await;
    }

    let alice = health(&pool, "alice").await;
    let loops = &alice[&RuleId::DependsOnCycle];
    assert_eq!(loops.count, 1, "one group");
    assert_eq!(loops.items[0].subject.id, mine);
    assert_eq!(loops.items[0].related.len(), 1, "mine → b1 → mine");
    assert_eq!(loops.items[0].related[0].id, b1);
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_marks_closed_tasks_and_lists_a_nodes_tasks_as_they_were_made(pool: PgPool) {
    use common::data_health::RuleId;

    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    let older = raw_task(&pool, "alice", area, "older").await;
    let newer = raw_task(&pool, "alice", area, "newer").await;
    raw_exec(
        &pool,
        "UPDATE node_tasks SET created_at = now() - interval '1 day', status = 'done' \
         WHERE id = $1",
        &[older],
    )
    .await;

    let alice = health(&pool, "alice").await;
    let outside = &alice[&RuleId::TaskOnNonProject];
    assert_eq!(
        subjects(&alice, RuleId::TaskOnNonProject),
        vec![older, newer]
    );
    assert!(outside.items[0].subject.closed, "done: links to its list");
    assert!(!outside.items[1].subject.closed);
}

#[sqlx::test(migrations = "../migrations")]
async fn lookup_can_keep_to_one_kind_and_stays_scoped(pool: PgPool) {
    // #216: the task pickers ask for Projects only, server-side.
    let project = insert_raw_node(&pool, "owner-a", "project", "Kind plan", "").await;
    insert_raw_node(&pool, "owner-a", "article", "Kind notes", "").await;
    insert_raw_node(&pool, "owner-b", "project", "Kind elsewhere", "").await;
    let repo = PgNodeRepo::new(pool.clone());

    let all = repo
        .lookup_titles(Some("owner-a"), "kind", 8, None)
        .await
        .expect("all kinds");
    assert_eq!(all.len(), 2, "both of owner-a's, none of owner-b's");
    let projects = repo
        .lookup_titles(Some("owner-a"), "kind", 8, Some(&NodeType::Project))
        .await
        .expect("projects");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].id.0, project);
    assert_eq!(projects[0].node_type, NodeType::Project);
}

#[sqlx::test(migrations = "../migrations")]
async fn data_health_says_when_a_membership_is_on_someone_elses_node(pool: PgPool) {
    use common::data_health::RuleId;

    // Not makeable through the API (only the node's owner adds people), but
    // a restore can bring it back: alice's person on bob's Article, shared
    // with her. She sees the item, and that she can't remove it.
    let bobs = insert_raw_node(&pool, "bob", "article", "bob's article", "").await;
    share(&pool, bobs, "alice").await;
    let person: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO people (owner_id, display_name) VALUES ('alice', 'Ada') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("person");
    raw_exec(
        &pool,
        "INSERT INTO node_people (node_id, person_id) VALUES ($1, $2)",
        &[bobs, person],
    )
    .await;

    let alice = health(&pool, "alice").await;
    let item = &alice[&RuleId::MembershipOnNonProject].items[0];
    assert_eq!(item.subject.id, person);
    let membership = item.membership.clone().expect("membership");
    assert!(!membership.node_owned, "bob's node: alice gets no Remove");
}

// ── Migration 040: Resource becomes Reference (S2c, #222) ────────────────────

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_template(
    pool: &PgPool,
    owner: &str,
    kind: &str,
    name: &str,
    default: bool,
) -> uuid::Uuid {
    sqlx::query_scalar(
        "INSERT INTO node_templates (name, node_type, created_by, is_default) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(name)
    .bind(kind)
    .bind(owner)
    .bind(default)
    .fetch_one(pool)
    .await
    .expect("raw template")
}

#[sqlx::test(migrations = "../migrations")]
async fn migration_040_makes_every_resource_a_reference_and_keeps_the_rest(pool: PgPool) {
    // Recreate the pre-040 state: 'resource' still allowed.
    for sql in [
        "ALTER TABLE nodes DROP CONSTRAINT nodes_no_resource",
        "ALTER TABLE node_templates DROP CONSTRAINT node_templates_no_resource",
    ] {
        sqlx::query(sql).execute(&pool).await.expect("drop check");
    }
    let resource = insert_raw_node(&pool, "alice", "resource", "a resource", "body").await;
    let article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    let before: Timestamp = sqlx::query_scalar("SELECT updated_at FROM nodes WHERE id = $1")
        .bind(resource)
        .fetch_one(&pool)
        .await
        .expect("updated_at");
    // alice has a default for both kinds; bob only for Resource.
    let alice_res = raw_template(&pool, "alice", "resource", "Res", true).await;
    let alice_ref = raw_template(&pool, "alice", "reference", "Ref", true).await;
    let bob_res = raw_template(&pool, "bob", "resource", "Bob res", true).await;

    // Migrations run in a transaction; SET LOCAL needs one.
    let mut tx = pool.begin().await.expect("tx");
    sqlx::raw_sql(include_str!(
        "../../../migrations/040_resource_becomes_reference.sql"
    ))
    .execute(&mut *tx)
    .await
    .expect("re-run migration 040");
    tx.commit().await.expect("commit");

    let (kind, after): (String, Timestamp) =
        sqlx::query_as("SELECT node_type::text, updated_at FROM nodes WHERE id = $1")
            .bind(resource)
            .fetch_one(&pool)
            .await
            .expect("node");
    assert_eq!(kind, "reference");
    assert_eq!(after, before, "a change of kind isn't an edit");
    let other: String = sqlx::query_scalar("SELECT node_type::text FROM nodes WHERE id = $1")
        .bind(article)
        .fetch_one(&pool)
        .await
        .expect("article");
    assert_eq!(other, "article", "other kinds untouched");

    let template = |id: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, bool)>(
                "SELECT node_type, is_default FROM node_templates WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("template")
        }
    };
    assert_eq!(
        template(alice_ref).await,
        ("reference".into(), true),
        "the Reference default wins"
    );
    assert_eq!(
        template(alice_res).await,
        ("reference".into(), false),
        "the Resource one is kept, demoted"
    );
    assert_eq!(
        template(bob_res).await,
        ("reference".into(), true),
        "a lone Resource default stays the default"
    );

    // 'resource' can't come back.
    let node = sqlx::query(
        "INSERT INTO nodes (owner_id, node_type, title, slug, body, metadata, status) \
         VALUES ('alice', 'resource', 'again', 'again', '', '{}', 'draft')",
    )
    .execute(&pool)
    .await;
    assert!(node.is_err(), "nodes refuse 'resource'");
    let tpl = sqlx::query(
        "INSERT INTO node_templates (name, node_type, created_by) VALUES ('x', 'resource', 'alice')",
    )
    .execute(&pool)
    .await;
    assert!(tpl.is_err(), "templates refuse 'resource'");
}

// ── Edge write rules (#224) ──────────────────────────────────────────────────

fn edge(
    source: uuid::Uuid,
    target: uuid::Uuid,
    t: common::edge::EdgeType,
) -> common::edge::CreateEdgeRequest {
    common::edge::CreateEdgeRequest {
        source_id: common::id::NodeId(source),
        target_id: common::id::NodeId(target),
        edge_type: t,
        label: None,
    }
}

// Fixture helper: a refusal it didn't get must fail the calling test.
#[allow(clippy::panic)]
fn refusal(r: Result<common::edge::Edge, EmberTroveError>) -> String {
    match r {
        Err(EmberTroveError::Validation(m)) => m,
        other => panic!("expected a 422 refusal, got {other:?}"),
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn a_second_home_is_refused_but_the_same_home_is_a_duplicate(pool: PgPool) {
    use common::edge::EdgeType::Contains;
    let edges = PgEdgeRepo::new(pool.clone());
    let a1 = insert_raw_node(&pool, "alice", "area", "home one", "").await;
    let a2 = insert_raw_node(&pool, "alice", "area", "home two", "").await;
    let p = insert_raw_node(&pool, "alice", "project", "a project", "").await;

    edges
        .create(edge(a1, p, Contains))
        .await
        .expect("first home");
    let m = refusal(edges.create(edge(a2, p, Contains)).await);
    assert_eq!(m, "this node already has a home; remove that link first");
    assert!(
        matches!(
            edges.create(edge(a1, p, Contains)).await,
            Err(EmberTroveError::AlreadyExists(_))
        ),
        "the same parent again stays a 409 duplicate"
    );
    // Another child of the same home is fine.
    let q = insert_raw_node(&pool, "alice", "project", "another project", "").await;
    edges.create(edge(a1, q, Contains)).await.expect("siblings");
}

#[sqlx::test(migrations = "../migrations")]
async fn loops_are_refused_for_acyclic_types_only(pool: PgPool) {
    use common::edge::EdgeType::{self, *};
    let edges = PgEdgeRepo::new(pool.clone());
    let chain = |kind: &'static str, tag: &'static str| {
        let pool = pool.clone();
        async move {
            let mut ids = Vec::new();
            for i in 0..3 {
                let title = format!("{tag} {kind} {i}");
                ids.push(insert_raw_node(&pool, "alice", kind, &title, "").await);
            }
            ids
        }
    };
    let cases: [(EdgeType, &str); 5] = [
        (Contains, "area"),
        (DependsOn, "project"),
        (DerivedFrom, "article"),
        (References, "reference"),
        (RelatedTo, "article"),
    ];
    for (t, kind) in cases {
        let n = chain(kind, t.as_str()).await;
        edges
            .create(edge(n[0], n[1], t.clone()))
            .await
            .expect("a → b");
        edges
            .create(edge(n[1], n[2], t.clone()))
            .await
            .expect("b → c");
        let closing = edges.create(edge(n[2], n[0], t.clone())).await;
        if t.is_acyclic() {
            assert_eq!(
                refusal(closing),
                format!(
                    "this would make a loop of \u{201c}{}\u{201d} links",
                    t.label()
                )
            );
        } else {
            closing.expect("links and relations may loop");
        }
    }

    // A diamond is no loop: two paths may meet.
    let d = chain("project", "diamond").await;
    let top = insert_raw_node(&pool, "alice", "project", "diamond top", "").await;
    edges
        .create(edge(top, d[0], DependsOn))
        .await
        .expect("top → a");
    edges
        .create(edge(top, d[1], DependsOn))
        .await
        .expect("top → b");
    edges
        .create(edge(d[0], d[2], DependsOn))
        .await
        .expect("a → c");
    edges
        .create(edge(d[1], d[2], DependsOn))
        .await
        .expect("b → c");
}

#[sqlx::test(migrations = "../migrations")]
async fn a_legacy_loop_does_not_hang_the_check(pool: PgPool) {
    use common::edge::EdgeType::DependsOn;
    let edges = PgEdgeRepo::new(pool.clone());
    let x = insert_raw_node(&pool, "alice", "project", "x", "").await;
    let y = insert_raw_node(&pool, "alice", "project", "y", "").await;
    let z = insert_raw_node(&pool, "alice", "project", "z", "").await;
    raw_edge(&pool, x, y, "depends_on").await;
    raw_edge(&pool, y, x, "depends_on").await;
    edges
        .create(edge(z, x, DependsOn))
        .await
        .expect("into the old loop");
    let m = refusal(edges.create(edge(y, z, DependsOn)).await);
    assert!(m.contains("loop"), "{m}");
}

#[sqlx::test(migrations = "../migrations")]
async fn concurrent_inserts_cannot_close_a_loop_together(pool: PgPool) {
    use common::edge::EdgeType::DependsOn;
    let a = insert_raw_node(&pool, "alice", "project", "a", "").await;
    let b = insert_raw_node(&pool, "alice", "project", "b", "").await;
    for _ in 0..10 {
        sqlx::query("DELETE FROM edges")
            .execute(&pool)
            .await
            .expect("reset");
        let (one, two) = (PgEdgeRepo::new(pool.clone()), PgEdgeRepo::new(pool.clone()));
        let (r1, r2) = tokio::join!(
            one.create(edge(a, b, DependsOn)),
            two.create(edge(b, a, DependsOn))
        );
        assert_eq!(
            usize::from(r1.is_ok()) + usize::from(r2.is_ok()),
            1,
            "exactly one of a → b and b → a: {r1:?} / {r2:?}"
        );
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn the_restore_counts_match_the_reports_admin_counts(pool: PgPool) {
    // The restore preview counts in Rust (graph_rule_counts) what the
    // report counts in SQL: on the same data they must agree (#224).
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use common::data_health::{RuleId, graph_rule_counts};
    let n =
        |kind: &'static str, title: &'static str| insert_raw_node(&pool, "alice", kind, title, "");
    let a1 = n("area", "area 1").await;
    let (p, q) = (n("project", "p").await, n("project", "q").await);
    let (art, r) = (n("article", "art").await, n("reference", "ref").await);
    allow_legacy_related_pairs(&pool).await;
    for (s, t, e) in [
        (a1, p, "contains"),
        (a1, r, "contains"),   // a contained Reference
        (art, q, "contains"),  // an Article as a home
        (p, a1, "depends_on"), // on an Area
        (p, q, "depends_on"),
        (q, p, "depends_on"), // a loop
        (p, q, "related_to"),
        (q, p, "related_to"), // both ways: no rule any more (#228)
        (art, r, "derived_from"),
        (r, art, "derived_from"), // a loop
    ] {
        raw_edge(&pool, s, t, e).await;
    }

    let kinds: std::collections::HashMap<uuid::Uuid, common::node::NodeType> =
        sqlx::query_as::<_, (uuid::Uuid, String)>("SELECT id, node_type::text FROM nodes")
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|(id, t)| (id, common::node::NodeType::parse(&t).unwrap()))
            .collect();
    let edges: Vec<_> = sqlx::query_as::<_, (uuid::Uuid, uuid::Uuid, String)>(
        "SELECT source_id, target_id, edge_type::text FROM edges",
    )
    .fetch_all(&pool)
    .await
    .unwrap()
    .into_iter()
    .map(|(s, t, e)| (s, t, common::edge::EdgeType::parse(&e).unwrap()))
    .collect();
    let rust: std::collections::HashMap<RuleId, u64> = graph_rule_counts(&kinds, &edges)
        .into_iter()
        .map(|(r, c)| (r, c as u64))
        .collect();

    let sql = PgDataHealthRepo::new(pool.clone())
        .counts_all()
        .await
        .unwrap();
    let graph_rules = [
        RuleId::ContainedReference,
        RuleId::ContainmentNotAllowed,
        RuleId::DependsOnArea,
        RuleId::ContainsCycle,
        RuleId::DependsOnCycle,
        RuleId::DerivedFromCycle,
    ];
    let compared: Vec<_> = sql
        .iter()
        .filter(|rc| graph_rules.contains(&rc.rule))
        .collect();
    assert_eq!(
        compared.len(),
        graph_rules.len(),
        "the report counts every graph rule"
    );
    for rc in compared {
        assert_eq!(
            rust.get(&rc.rule).copied().unwrap_or(0),
            rc.count,
            "{:?}",
            rc.rule
        );
    }
    assert_eq!(
        rust.get(&RuleId::DependsOnCycle),
        Some(&1),
        "the seed has one"
    );
}

// ── related_to stored once (#226) ────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn migration_041_merges_related_pairs_and_keeps_everything_else(pool: PgPool) {
    allow_legacy_related_pairs(&pool).await;
    let n = |title: &'static str| insert_raw_node(&pool, "alice", "article", title, "");
    let (a, b, c, d) = (n("a").await, n("b").await, n("c").await, n("d").await);
    let edge_at = |s: uuid::Uuid,
                   t: uuid::Uuid,
                   ty: &'static str,
                   label: Option<&'static str>,
                   at: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, uuid::Uuid>(
                "INSERT INTO edges (source_id, target_id, edge_type, label, created_at) \
                 VALUES ($1, $2, $3::edge_type, $4, $5::timestamptz) RETURNING id",
            )
            .bind(s)
            .bind(t)
            .bind(ty)
            .bind(label)
            .bind(at)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    // a↔b: the older is blank, so it takes the newer's label.
    let ab_old = edge_at(a, b, "related_to", None, "2026-01-01T00:00:00Z").await;
    let ba_new = edge_at(
        b,
        a,
        "related_to",
        Some("kept label"),
        "2026-02-01T00:00:00Z",
    )
    .await;
    // c↔d: the older keeps its own label.
    let cd_old = edge_at(c, d, "related_to", Some("own"), "2026-01-02T00:00:00Z").await;
    let dc_new = edge_at(d, c, "related_to", Some("other"), "2026-02-02T00:00:00Z").await;
    // Other types and a lone pair are untouched.
    let refs = edge_at(b, a, "references", None, "2026-03-01T00:00:00Z").await;
    let lone = edge_at(a, c, "related_to", None, "2026-03-02T00:00:00Z").await;

    // Restore's Rust rule, on the same edges, must agree with the SQL.
    let before: Vec<common::edge::Edge> =
        sqlx::query_as::<
            _,
            (
                uuid::Uuid,
                uuid::Uuid,
                uuid::Uuid,
                String,
                Option<String>,
                Timestamp,
            ),
        >("SELECT id, source_id, target_id, edge_type::text, label, created_at FROM edges")
        .fetch_all(&pool)
        .await
        .unwrap()
        .into_iter()
        .map(|(id, s, t, ty, label, created_at)| common::edge::Edge {
            id: common::id::EdgeId(id),
            source_id: common::id::NodeId(s),
            target_id: common::id::NodeId(t),
            edge_type: common::edge::EdgeType::parse(&ty).unwrap(),
            label,
            created_at,
        })
        .collect();
    let (mut folded, _) = common::edge::fold_related_pairs(before);
    folded.sort_by_key(|e| (e.created_at, e.id.0));
    let folded: Vec<_> = folded.into_iter().map(|e| (e.id.0, e.label)).collect();

    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(include_str!("../../../migrations/041_related_to_once.sql"))
        .execute(&mut *tx)
        .await
        .expect("migration 041");
    tx.commit().await.unwrap();

    let live: Vec<(uuid::Uuid, Option<String>)> =
        sqlx::query_as("SELECT id, label FROM edges ORDER BY created_at, id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(live, folded, "fold_related_pairs is the migration's rule");
    let ids: Vec<_> = live.iter().map(|r| r.0).collect();
    assert_eq!(ids, vec![ab_old, cd_old, refs, lone]);
    assert_eq!(
        live[0].1.as_deref(),
        Some("kept label"),
        "carried into the blank"
    );
    assert_eq!(live[1].1.as_deref(), Some("own"));
    let archived: Vec<uuid::Uuid> =
        sqlx::query_scalar("SELECT id FROM edges_removed_041 ORDER BY created_at, id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(archived, vec![ba_new, dc_new]);

    // Idempotent; and the index now refuses the reverse.
    sqlx::raw_sql(include_str!("../../../migrations/041_related_to_once.sql"))
        .execute(&pool)
        .await
        .expect("re-run");
    let again = sqlx::query(
        "INSERT INTO edges (source_id, target_id, edge_type) VALUES ($1, $2, 'related_to')",
    )
    .bind(b)
    .bind(a)
    .execute(&pool)
    .await;
    assert!(again.is_err(), "b → a is a→b again");
}

#[sqlx::test(migrations = "../migrations")]
async fn the_reverse_of_a_related_link_is_a_duplicate(pool: PgPool) {
    use common::edge::EdgeType::{References, RelatedTo};
    let edges = PgEdgeRepo::new(pool.clone());
    let a = insert_raw_node(&pool, "alice", "article", "a", "").await;
    let b = insert_raw_node(&pool, "alice", "article", "b", "").await;
    edges.create(edge(a, b, RelatedTo)).await.expect("a ↔ b");
    assert!(
        matches!(
            edges.create(edge(b, a, RelatedTo)).await,
            Err(EmberTroveError::AlreadyExists(m)) if m == "already linked as related to"
        ),
        "b → a is the same edge"
    );
    // Directed types keep both directions.
    edges.create(edge(a, b, References)).await.expect("a → b");
    edges.create(edge(b, a, References)).await.expect("b → a");
}

#[sqlx::test(migrations = "../migrations")]
async fn a_related_link_is_a_neighbour_and_a_backlink_from_both_ends(pool: PgPool) {
    use common::edge::EdgeType::{References, RelatedTo};
    let nodes = PgNodeRepo::new(pool.clone());
    let edges = PgEdgeRepo::new(pool.clone());
    let a = create_node(&pool, "alice", "rel a").await;
    let b = create_node(&pool, "alice", "rel b").await;
    let c = create_node(&pool, "alice", "ref c").await;
    edges
        .create(edge(a.id.0, b.id.0, RelatedTo))
        .await
        .expect("a ↔ b");
    edges
        .create(edge(a.id.0, c.id.0, References))
        .await
        .expect("a → c");
    let ids = |v: Vec<common::node::Node>| v.into_iter().map(|n| n.id).collect::<Vec<_>>();
    let me = Some("alice");
    assert_eq!(
        ids(nodes.neighbors(b.id, me).await.unwrap()),
        vec![a.id],
        "b reaches a"
    );
    assert_eq!(
        ids(nodes.backlinks(a.id, me).await.unwrap()),
        vec![b.id],
        "a is linked from b"
    );
    // A directed link keeps its direction.
    assert!(ids(nodes.neighbors(c.id, me).await.unwrap()).is_empty());
    assert_eq!(ids(nodes.neighbors(a.id, me).await.unwrap()).len(), 2);
}

#[sqlx::test(migrations = "../migrations")]
async fn a_restore_merges_a_related_pair_and_archives_the_copy(pool: PgPool) {
    use common::backup::BackupData;
    use common::edge::{Edge, EdgeType::RelatedTo};
    use common::id::EdgeId;

    let a = create_node(&pool, "alice", "restore rel a").await;
    let b = create_node(&pool, "alice", "restore rel b").await;
    let nodes = PgNodeRepo::new(pool.clone()).list_all().await.unwrap();
    // An archive from before 041: the pair both ways, both labelled.
    let at = |s: i64| Timestamp::from_unix_seconds(1_800_000_000 + s).unwrap();
    let older = Edge {
        id: EdgeId(uuid::Uuid::new_v4()),
        source_id: a.id,
        target_id: b.id,
        edge_type: RelatedTo,
        label: Some("mine".into()),
        created_at: at(0),
    };
    let newer = Edge {
        id: EdgeId(uuid::Uuid::new_v4()),
        source_id: b.id,
        target_id: a.id,
        edge_type: RelatedTo,
        label: Some("theirs".into()),
        created_at: at(60),
    };
    let data = BackupData {
        nodes,
        edges: vec![newer.clone(), older.clone()],
        tags: vec![],
        notes: vec![],
        tasks: vec![],
        attachments: vec![],
        node_links: vec![],
        favorites: vec![],
        permissions: vec![],
        node_versions: vec![],
        node_positions: vec![],
        people: vec![],
        node_people: vec![],
        activity: vec![],
        captures: vec![],
        ..BackupData::default()
    };

    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("a both-ways archive restores");
    tx.commit().await.unwrap();

    let live: Vec<(uuid::Uuid, Option<String>)> = sqlx::query_as("SELECT id, label FROM edges")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(live, vec![(older.id.0, Some("mine".to_string()))]);
    let archived: Vec<(uuid::Uuid, Option<String>)> =
        sqlx::query_as("SELECT id, label FROM edges_removed_041")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        archived,
        vec![(newer.id.0, Some("theirs".to_string()))],
        "the other label is kept, as the migration keeps it"
    );
}

// ── The dashboard names only Areas the reader can see (#228) ─────────────────

#[sqlx::test(migrations = "../migrations")]
async fn the_dashboard_area_is_one_the_reader_can_see(pool: PgPool) {
    use common::id::NodeId;

    let mine = insert_raw_node(&pool, "alice", "project", "alice's project", "").await;
    // Bob, an editor of alice's project, filed it in his private Area.
    let hidden = insert_raw_node(&pool, "bob", "area", "bob's private area", "").await;
    raw_edge(&pool, hidden, mine, "contains").await;
    let repo = PgNodeRepo::new(pool.clone());
    let area_of = |rows: Vec<(NodeId, NodeId, String)>| {
        rows.into_iter()
            .find(|(project, _, _)| project.0 == mine)
            .map(|(_, area, title)| (area.0, title))
    };

    let as_alice = repo
        .area_for_nodes(&[NodeId(mine)], Some("alice"))
        .await
        .expect("areas");
    assert_eq!(area_of(as_alice), None, "a hidden Area is never named");

    // Once bob shares the Area, alice sees where her project lives.
    share(&pool, hidden, "alice").await;
    let shared = repo
        .area_for_nodes(&[NodeId(mine)], Some("alice"))
        .await
        .expect("areas");
    assert_eq!(
        area_of(shared),
        Some((hidden, "bob's private area".to_string()))
    );

    // The admin scope (no subject) sees every Area, as elsewhere.
    let admin = repo
        .area_for_nodes(&[NodeId(mine)], None)
        .await
        .expect("areas");
    assert_eq!(
        area_of(admin),
        Some((hidden, "bob's private area".to_string()))
    );
}

/// A hidden older home must not shadow a visible newer one: the filter is
/// applied before the oldest is picked (legacy data can hold two homes).
#[sqlx::test(migrations = "../migrations")]
async fn a_hidden_older_area_does_not_hide_a_visible_one(pool: PgPool) {
    use common::id::NodeId;

    allow_legacy_homes(&pool).await;
    let mine = insert_raw_node(&pool, "alice", "project", "alice's project", "").await;
    let hidden = insert_raw_node(&pool, "bob", "area", "bob's private area", "").await;
    let own = insert_raw_node(&pool, "alice", "area", "alice's area", "").await;
    for (parent, age) in [(hidden, 2), (own, 1)] {
        sqlx::query(
            "INSERT INTO edges (source_id, target_id, edge_type, created_at) \
             VALUES ($1, $2, 'contains', now() - make_interval(hours => $3))",
        )
        .bind(parent)
        .bind(mine)
        .bind(age)
        .execute(&pool)
        .await
        .expect("home");
    }

    let rows = PgNodeRepo::new(pool.clone())
        .area_for_nodes(&[NodeId(mine)], Some("alice"))
        .await
        .expect("areas");
    let named: Vec<_> = rows.into_iter().map(|(_, a, t)| (a.0, t)).collect();
    assert_eq!(named, vec![(own, "alice's area".to_string())]);
}

/// A favorite shows a node's live title only while its owner may read the
/// node (#228); otherwise the label stored when it was added.
#[sqlx::test(migrations = "../migrations")]
async fn a_favorite_names_only_a_node_its_owner_can_see(pool: PgPool) {
    use super::favorite::{FavoriteRepo, PgFavoriteRepo};
    use common::favorite::CreateFavoriteRequest;

    let node = insert_raw_node(&pool, "alice", "article", "alice's secret plan", "").await;
    let repo = PgFavoriteRepo::new(pool.clone());
    // Written straight to the repo: the route would refuse it (403).
    repo.create(
        "bob",
        CreateFavoriteRequest {
            node_id: Some(node),
            url: None,
            label: "a label bob typed".to_string(),
        },
    )
    .await
    .expect("favorite");
    let label = |favs: Vec<common::favorite::Favorite>| favs[0].label.clone();

    assert_eq!(
        label(repo.list("bob").await.expect("list")),
        "a label bob typed"
    );
    share(&pool, node, "bob").await;
    assert_eq!(
        label(repo.list("bob").await.expect("list")),
        "alice's secret plan"
    );
    // Revoked again: back to the stored label, never the live title.
    sqlx::query("DELETE FROM permissions WHERE node_id = $1 AND subject_id = 'bob'")
        .bind(node)
        .execute(&pool)
        .await
        .expect("revoke");
    assert_eq!(
        label(repo.list("bob").await.expect("list")),
        "a label bob typed"
    );
}

// ── Data health fixes (#228) ──────────────────────────────────────────────────

/// Each edge item names the links its fixes act on: the one bad link, or
/// a loop's links in order. Whether
/// the reader may remove each follows the API's rule.
#[sqlx::test(migrations = "../migrations")]
async fn data_health_items_carry_the_links_their_fixes_need(pool: PgPool) {
    use common::data_health::RuleId;

    let a1 = insert_raw_node(&pool, "alice", "area", "area one", "").await;
    let r = insert_raw_node(&pool, "alice", "reference", "a ref", "").await;
    raw_edge(&pool, a1, r, "contains").await;
    // A loop through bob's node, shared with alice.
    let mine = insert_raw_node(&pool, "alice", "project", "mine", "").await;
    let theirs = insert_raw_node(&pool, "bob", "project", "theirs", "").await;
    share(&pool, theirs, "alice").await;
    raw_edge(&pool, mine, theirs, "depends_on").await;
    raw_edge(&pool, theirs, mine, "depends_on").await;

    let alice = health(&pool, "alice").await;

    let contained = &alice[&RuleId::ContainedReference].items[0].links;
    assert_eq!((contained[0].source, contained[0].target), (a1, r));
    assert!(contained[0].convertible_to(&common::edge::EdgeType::References));

    let lp = &alice[&RuleId::DependsOnCycle].items[0];
    let hops: Vec<_> = lp.links.iter().map(|l| (l.source, l.target)).collect();
    assert_eq!(
        hops,
        vec![(mine, theirs), (theirs, mine)],
        "from alice's node"
    );
    // Her link she may remove; bob's link into her node is his.
    assert_eq!(
        lp.links.iter().map(|l| l.removable()).collect::<Vec<_>>(),
        vec![true, false]
    );
}

/// Recreate the pre-042 state, where a node could have two homes, so
/// tests of legacy data can seed them. A no-op until 042 exists.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn allow_legacy_homes(pool: &PgPool) {
    sqlx::query("DROP INDEX IF EXISTS edges_one_home")
        .execute(pool)
        .await
        .expect("drop the one-home index");
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn edges_between(
    pool: &PgPool,
    a: uuid::Uuid,
    b: uuid::Uuid,
) -> Vec<(uuid::Uuid, uuid::Uuid, String, Option<String>)> {
    sqlx::query_as(
        "SELECT source_id, target_id, edge_type::text, label FROM edges \
         WHERE (source_id = $1 AND target_id = $2) OR (source_id = $2 AND target_id = $1) \
         ORDER BY edge_type::text",
    )
    .bind(a)
    .bind(b)
    .fetch_all(pool)
    .await
    .expect("edges")
}

#[sqlx::test(migrations = "../migrations")]
async fn converting_a_link_keeps_its_label_and_age_in_one_step(pool: PgPool) {
    use common::{edge::EdgeType, id::EdgeId};

    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    let r = insert_raw_node(&pool, "alice", "reference", "a ref", "").await;
    let (id, created): (uuid::Uuid, Timestamp) = sqlx::query_as(
        "INSERT INTO edges (source_id, target_id, edge_type, label, created_at) \
         VALUES ($1, $2, 'contains', 'kept', now() - interval '3 days') RETURNING id, created_at",
    )
    .bind(area)
    .bind(r)
    .fetch_one(&pool)
    .await
    .expect("edge");
    let repo = PgEdgeRepo::new(pool.clone());

    repo.convert(EdgeId(id), EdgeType::Contains, EdgeType::References, false)
        .await
        .expect("convert");
    assert_eq!(
        edges_between(&pool, area, r).await,
        vec![(area, r, "references".to_string(), Some("kept".to_string()))]
    );
    let age: Timestamp =
        sqlx::query_scalar("SELECT created_at FROM edges WHERE source_id = $1 AND target_id = $2")
            .bind(area)
            .bind(r)
            .fetch_one(&pool)
            .await
            .expect("age");
    assert_eq!(age, created);

    // The old link is gone, so a second attempt is a 404, not a conversion
    // the route's checks never saw.
    let again = repo
        .convert(EdgeId(id), EdgeType::Contains, EdgeType::References, false)
        .await;
    assert!(
        matches!(again, Err(EmberTroveError::NotFound(_))),
        "{again:?}"
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn a_converted_link_merges_into_one_already_there(pool: PgPool) {
    use common::{edge::EdgeType, id::EdgeId};

    let article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    let project = insert_raw_node(&pool, "alice", "project", "a project", "").await;
    // Legacy: an Article as a home, and the two already related the other
    // way, without a label.
    raw_edge(&pool, project, article, "related_to").await;
    let id: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO edges (source_id, target_id, edge_type, label) \
         VALUES ($1, $2, 'contains', 'why') RETURNING id",
    )
    .bind(article)
    .bind(project)
    .fetch_one(&pool)
    .await
    .expect("edge");

    // Unswapped, so only `edges_related_to_once` (the reverse) can absorb
    // it; the blank label left behind takes the converted one's.
    PgEdgeRepo::new(pool.clone())
        .convert(EdgeId(id), EdgeType::Contains, EdgeType::RelatedTo, false)
        .await
        .expect("convert");
    assert_eq!(
        edges_between(&pool, article, project).await,
        vec![(
            project,
            article,
            "related_to".to_string(),
            Some("why".to_string())
        )]
    );
}

// ── One home (#228, migration 042) ───────────────────────────────────────────

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn edges_now(pool: &PgPool) -> Vec<common::edge::Edge> {
    sqlx::query_as::<
        _,
        (
            uuid::Uuid,
            uuid::Uuid,
            uuid::Uuid,
            String,
            Option<String>,
            Timestamp,
        ),
    >("SELECT id, source_id, target_id, edge_type::text, label, created_at FROM edges")
    .fetch_all(pool)
    .await
    .expect("edges")
    .into_iter()
    .map(|(id, s, t, ty, label, created_at)| common::edge::Edge {
        id: common::id::EdgeId(id),
        source_id: common::id::NodeId(s),
        target_id: common::id::NodeId(t),
        edge_type: common::edge::EdgeType::parse(&ty).expect("type"),
        label,
        created_at,
    })
    .collect()
}

#[sqlx::test(migrations = "../migrations")]
async fn migration_042_keeps_each_nodes_oldest_home_and_archives_the_rest(pool: PgPool) {
    allow_legacy_homes(&pool).await;
    let n =
        |kind: &'static str, title: &'static str| insert_raw_node(&pool, "alice", kind, title, "");
    let (a1, a2, a3) = (
        n("area", "a1").await,
        n("area", "a2").await,
        n("area", "a3").await,
    );
    let (p, q) = (n("project", "p").await, n("project", "q").await);
    let at = |s: uuid::Uuid,
              t: uuid::Uuid,
              ty: &'static str,
              label: &'static str,
              when: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, uuid::Uuid>(
                "INSERT INTO edges (source_id, target_id, edge_type, label, created_at) \
                 VALUES ($1, $2, $3::edge_type, $4, $5::timestamptz) RETURNING id",
            )
            .bind(s)
            .bind(t)
            .bind(ty)
            .bind(label)
            .bind(when)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    // p has three homes; the oldest (a2) stays.
    let p_new = at(a1, p, "contains", "one", "2026-03-01T00:00:00Z").await;
    let p_old = at(a2, p, "contains", "two", "2026-01-01T00:00:00Z").await;
    let p_mid = at(a3, p, "contains", "three", "2026-02-01T00:00:00Z").await;
    // q has one home; other types are untouched.
    let q_home = at(a1, q, "contains", "only", "2026-01-05T00:00:00Z").await;
    let link = at(a3, q, "references", "ref", "2026-04-01T00:00:00Z").await;

    // Restore's Rust rule, on the same edges, must agree with the SQL.
    let (folded, _) = common::edge::fold_homes(edges_now(&pool).await);
    let mut folded: Vec<_> = folded.into_iter().map(|e| e.id.0).collect();
    folded.sort();

    sqlx::raw_sql(include_str!("../../../migrations/042_one_home.sql"))
        .execute(&pool)
        .await
        .expect("migration 042");

    let mut live: Vec<_> = edges_now(&pool).await.into_iter().map(|e| e.id.0).collect();
    live.sort();
    assert_eq!(live, folded, "fold_homes is the migration's rule");
    let mut expected = vec![p_old, q_home, link];
    expected.sort();
    assert_eq!(live, expected);
    let archived: Vec<(uuid::Uuid, Option<String>)> =
        sqlx::query_as("SELECT id, label FROM edges_removed_042 ORDER BY created_at")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        archived,
        vec![(p_mid, Some("three".into())), (p_new, Some("one".into()))],
        "labels kept with their link in the archive"
    );

    // Idempotent; and the index now refuses a second home outright.
    sqlx::raw_sql(include_str!("../../../migrations/042_one_home.sql"))
        .execute(&pool)
        .await
        .expect("re-run");
    let second = sqlx::query(
        "INSERT INTO edges (source_id, target_id, edge_type) VALUES ($1, $2, 'contains')",
    )
    .bind(a1)
    .bind(p)
    .execute(&pool)
    .await;
    assert!(second.is_err(), "the database itself refuses a second home");
}

#[sqlx::test(migrations = "../migrations")]
async fn setting_a_home_replaces_clears_and_refuses_a_loop(pool: PgPool) {
    use common::id::NodeId;

    let n =
        |kind: &'static str, title: &'static str| insert_raw_node(&pool, "alice", kind, title, "");
    let (a1, a2) = (n("area", "a1").await, n("area", "a2").await);
    let p = n("project", "p").await;
    // Someone else's home, hidden from alice: setting hers replaces it.
    let hidden = insert_raw_node(&pool, "bob", "area", "bob's area", "").await;
    raw_edge(&pool, hidden, p, "contains").await;
    let repo = PgEdgeRepo::new(pool.clone());
    let home = |e: Option<common::edge::Edge>| e.map(|e| e.source_id.0);

    let set = repo
        .set_home(NodeId(p), Some(NodeId(a1)))
        .await
        .expect("set");
    assert_eq!(home(set), Some(a1));
    assert_eq!(
        home(repo.home_of(NodeId(p)).await.unwrap()),
        Some(a1),
        "bob's is gone"
    );
    // The same home again keeps the link it has.
    let before = repo.home_of(NodeId(p)).await.unwrap().map(|e| e.id);
    repo.set_home(NodeId(p), Some(NodeId(a1)))
        .await
        .expect("again");
    assert_eq!(repo.home_of(NodeId(p)).await.unwrap().map(|e| e.id), before);
    // Moved, then freed.
    assert_eq!(
        home(repo.set_home(NodeId(p), Some(NodeId(a2))).await.unwrap()),
        Some(a2)
    );
    assert!(repo.set_home(NodeId(p), None).await.unwrap().is_none());
    assert!(repo.home_of(NodeId(p)).await.unwrap().is_none());

    // a1 holds a2; a2 can't become a1's home.
    repo.set_home(NodeId(a2), Some(NodeId(a1)))
        .await
        .expect("a1 holds a2");
    let looped = repo.set_home(NodeId(a1), Some(NodeId(a2))).await;
    assert!(
        matches!(&looped, Err(EmberTroveError::Validation(m)) if m.contains("loop")),
        "{looped:?}"
    );
    assert!(
        repo.home_of(NodeId(a1)).await.unwrap().is_none(),
        "nothing changed"
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn concurrent_homes_leave_exactly_one(pool: PgPool) {
    use common::id::NodeId;

    let n =
        |kind: &'static str, title: &'static str| insert_raw_node(&pool, "alice", kind, title, "");
    let (a1, a2) = (n("area", "a1").await, n("area", "a2").await);
    let p = n("project", "p").await;
    let repo = PgEdgeRepo::new(pool.clone());
    let req = |parent| common::edge::CreateEdgeRequest {
        source_id: NodeId(parent),
        target_id: NodeId(p),
        edge_type: common::edge::EdgeType::Contains,
        label: None,
    };
    // A create and a set race for p's one home; the lock (and the index
    // behind it) leave one, whichever won.
    let (made, set) = tokio::join!(
        repo.create(req(a1)),
        repo.set_home(NodeId(p), Some(NodeId(a2)))
    );
    let homes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM edges WHERE edge_type = 'contains' AND target_id = $1",
    )
    .bind(p)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(homes, 1, "made: {made:?}, set: {set:?}");
}

#[sqlx::test(migrations = "../migrations")]
async fn a_restore_keeps_each_nodes_oldest_home_and_archives_the_rest(pool: PgPool) {
    use common::backup::BackupData;
    use common::edge::{Edge, EdgeType::Contains};
    use common::id::EdgeId;

    let a1 = create_node(&pool, "alice", "restore home a1").await;
    let a2 = create_node(&pool, "alice", "restore home a2").await;
    let child = create_node(&pool, "alice", "restore home child").await;
    let nodes = PgNodeRepo::new(pool.clone()).list_all().await.unwrap();
    let at = |s: i64| Timestamp::from_unix_seconds(1_800_000_000 + s).unwrap();
    let home = |parent: &Node, secs: i64| Edge {
        id: EdgeId(uuid::Uuid::new_v4()),
        source_id: parent.id,
        target_id: child.id,
        edge_type: Contains,
        label: None,
        created_at: at(secs),
    };
    // An archive from before 042: two homes.
    let (older, newer) = (home(&a1, 0), home(&a2, 60));
    let data = BackupData {
        nodes,
        edges: vec![newer.clone(), older.clone()],
        tags: vec![],
        notes: vec![],
        tasks: vec![],
        attachments: vec![],
        node_links: vec![],
        favorites: vec![],
        permissions: vec![],
        node_versions: vec![],
        node_positions: vec![],
        people: vec![],
        node_people: vec![],
        activity: vec![],
        captures: vec![],
        ..BackupData::default()
    };

    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("a two-home archive restores");
    tx.commit().await.unwrap();

    let live: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM edges")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(live, vec![older.id.0], "the oldest home stays");
    let archived: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM edges_removed_042")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(archived, vec![newer.id.0]);
}

// ── Captures (#234, migration 043) ───────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn migration_043_moves_nodeless_notes_into_captures(pool: PgPool) {
    // Recreate the pre-043 state: notes may have no node.
    sqlx::query("ALTER TABLE node_notes ALTER COLUMN node_id DROP NOT NULL")
        .execute(&pool)
        .await
        .unwrap();
    let host = insert_raw_node(&pool, "alice", "article", "host", "").await;
    let note = |node: Option<uuid::Uuid>, body: &'static str, gone: bool| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, uuid::Uuid>(
                "INSERT INTO node_notes (node_id, owner_id, body, created_at, updated_at, deleted_at) \
                 VALUES ($1, 'alice', $2, '2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z', \
                         CASE WHEN $3 THEN now() END) RETURNING id",
            )
            .bind(node)
            .bind(body)
            .bind(gone)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let loose = note(None, "an idea", false).await;
    let binned = note(None, "a tombstone", true).await;
    let kept = note(Some(host), "on a node", false).await;

    for _ in 0..2 {
        // Idempotent: the second run finds nothing left to move.
        sqlx::raw_sql(include_str!("../../../migrations/043_captures.sql"))
            .execute(&pool)
            .await
            .expect("migration 043");
    }

    let captures: Vec<(uuid::Uuid, String, String, bool, Timestamp)> = sqlx::query_as(
        "SELECT id, owner_id, body, deleted_at IS NOT NULL, updated_at FROM captures ORDER BY body COLLATE \"C\"",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let ids: Vec<_> = captures.iter().map(|c| (c.0, c.2.as_str(), c.3)).collect();
    assert_eq!(
        ids,
        vec![(binned, "a tombstone", true), (loose, "an idea", false)]
    );
    assert!(captures.iter().all(|c| c.1 == "alice"));
    assert_eq!(
        captures[0].4,
        "2026-01-02T00:00:00Z".parse::<Timestamp>().unwrap(),
        "times kept"
    );
    let notes: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM node_notes")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(notes, vec![kept]);
    let nodeless = sqlx::query("INSERT INTO node_notes (owner_id, body) VALUES ('alice', 'x')")
        .execute(&pool)
        .await;
    assert!(nodeless.is_err(), "a note's node is required now");
}

#[sqlx::test(migrations = "../migrations")]
async fn captures_are_reachable_by_their_owner_only(pool: PgPool) {
    use super::capture::{CaptureRepo, PgCaptureRepo};

    let repo = PgCaptureRepo::new(pool.clone());
    let mine = repo
        .create("alice", "mine", common::capture::CaptureColor::Default)
        .await
        .unwrap();
    repo.create("bob", "bob's", common::capture::CaptureColor::Default)
        .await
        .unwrap();

    let bodies =
        |v: Vec<common::capture::Capture>| v.into_iter().map(|c| c.body).collect::<Vec<_>>();
    assert_eq!(bodies(repo.list("alice").await.unwrap()), vec!["mine"]);
    // Bob — or an admin, who passes their own subject — can't touch it.
    for result in [
        repo.update(mine.id, "bob", "taken", None).await.map(|_| ()),
        repo.delete(mine.id, "bob").await,
    ] {
        assert!(
            matches!(result, Err(EmberTroveError::NotFound(_))),
            "{result:?}"
        );
    }
    assert_eq!(
        repo.update(mine.id, "alice", "reworded", None)
            .await
            .unwrap()
            .body,
        "reworded"
    );

    // Delete is a tombstone: gone from the list, back with restore.
    repo.delete(mine.id, "alice").await.unwrap();
    assert!(repo.list("alice").await.unwrap().is_empty());
    assert!(matches!(
        repo.restore(mine.id, "bob").await,
        Err(EmberTroveError::NotFound(_))
    ));
    repo.restore(mine.id, "alice").await.unwrap();
    assert_eq!(bodies(repo.list("alice").await.unwrap()), vec!["reworded"]);

    // Purged only once its tombstone is old enough.
    repo.delete(mine.id, "alice").await.unwrap();
    assert_eq!(
        repo.purge_deleted_before(Timestamp::now() - Duration::days(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        repo.purge_deleted_before(Timestamp::now() + Duration::days(1))
            .await
            .unwrap(),
        1
    );
}

/// #273: a capture's paper colour is stored, kept by a reword, changed by
/// an edit that names one, and limited by migration 045's CHECK to
/// exactly `CaptureColor::ALL` (the two lists must agree).
#[sqlx::test(migrations = "../migrations")]
async fn a_captures_colour_is_stored_and_checked(pool: PgPool) {
    use super::capture::{CaptureRepo, PgCaptureRepo};
    use common::capture::CaptureColor;

    let repo = PgCaptureRepo::new(pool.clone());
    let c = repo
        .create("alice", "pink", CaptureColor::Rose)
        .await
        .unwrap();
    assert_eq!(c.color, CaptureColor::Rose);
    let kept = repo.update(c.id, "alice", "reworded", None).await.unwrap();
    assert_eq!(kept.color, CaptureColor::Rose, "a reword keeps the paper");
    let changed = repo
        .update(c.id, "alice", "reworded", Some(CaptureColor::Sky))
        .await
        .unwrap();
    assert_eq!(changed.color, CaptureColor::Sky);
    assert_eq!(
        repo.list("alice").await.unwrap()[0].color,
        CaptureColor::Sky
    );

    // A row written without a colour (an old instance, raw SQL) is yellow.
    sqlx::query("INSERT INTO captures (owner_id, body) VALUES ('alice', 'old')")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        repo.list("alice")
            .await
            .unwrap()
            .iter()
            .any(|c| c.body == "old" && c.color == CaptureColor::Default)
    );

    // The CHECK accepts every key the enum has, and nothing else.
    for color in CaptureColor::ALL {
        sqlx::query("UPDATE captures SET color = $1 WHERE id = $2")
            .bind(color.as_str())
            .bind(c.id.0)
            .execute(&pool)
            .await
            .unwrap_or_else(|e| panic!("{color:?} refused: {e}"));
    }
    let bad = sqlx::query("UPDATE captures SET color = 'chartreuse' WHERE id = $1")
        .bind(c.id.0)
        .execute(&pool)
        .await;
    assert!(bad.is_err(), "an unknown colour must be refused");
}

#[sqlx::test(migrations = "../migrations")]
async fn a_restore_turns_old_nodeless_notes_into_captures_and_clears_whats_live(pool: PgPool) {
    use super::capture::{CaptureRepo, PgCaptureRepo};
    use common::backup::{BackupData, BackupNote};
    use common::id::NoteId;

    // What the live database holds before the restore: a capture. It is
    // not in the archive, so it doesn't survive.
    let captures = PgCaptureRepo::new(pool.clone());
    captures
        .create(
            "alice",
            "live capture",
            common::capture::CaptureColor::Default,
        )
        .await
        .unwrap();

    let host = create_node(&pool, "alice", "restore capture host").await;
    let nodes = PgNodeRepo::new(pool.clone()).list_all().await.unwrap();
    let at = Timestamp::now() - Duration::days(3);
    let note = |node: Option<common::id::NodeId>, body: &str| BackupNote {
        id: NoteId(uuid::Uuid::new_v4()),
        node_id: node,
        owner_id: "alice".into(),
        body: body.into(),
        color: "default".into(),
        created_at: at,
        updated_at: at,
        edited_at: None,
    };
    // A format-3 archive: one note on a node, one without.
    let (on_node, loose) = (
        note(Some(host.id), "on its node"),
        note(None, "a loose idea"),
    );
    let data = BackupData {
        nodes,
        edges: vec![],
        tags: vec![],
        notes: vec![on_node.clone(), loose.clone()],
        tasks: vec![],
        attachments: vec![],
        node_links: vec![],
        favorites: vec![],
        permissions: vec![],
        node_versions: vec![],
        node_positions: vec![],
        people: vec![],
        node_people: vec![],
        activity: vec![],
        captures: vec![],
        ..BackupData::default()
    };
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.unwrap();

    let restored = captures.list("alice").await.unwrap();
    assert_eq!(restored.len(), 1, "the live capture is gone: {restored:?}");
    assert_eq!(restored[0].id.0, loose.id.0, "same id");
    assert_eq!(restored[0].body, "a loose idea");
    let notes: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM node_notes")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(notes, vec![on_node.id.0]);
}

/// #273: a capture's colour survives a backup and restore. The archive's
/// captures come from `list_all` (the backup's read) and go back through
/// `restore_into`, whose INSERT must carry the colour, not fall back to
/// the column default.
#[sqlx::test(migrations = "../migrations")]
async fn a_restore_keeps_each_captures_colour(pool: PgPool) {
    use super::capture::{CaptureRepo, PgCaptureRepo};
    use common::backup::BackupData;
    use common::capture::CaptureColor;

    let captures = PgCaptureRepo::new(pool.clone());
    let pink = captures
        .create("alice", "pink idea", CaptureColor::Rose)
        .await
        .unwrap();
    let plain = captures
        .create("bob", "plain idea", CaptureColor::Default)
        .await
        .unwrap();
    let data = BackupData {
        nodes: vec![],
        edges: vec![],
        tags: vec![],
        notes: vec![],
        tasks: vec![],
        attachments: vec![],
        node_links: vec![],
        favorites: vec![],
        permissions: vec![],
        node_versions: vec![],
        node_positions: vec![],
        people: vec![],
        node_people: vec![],
        activity: vec![],
        captures: captures.list_all().await.unwrap(),
        ..BackupData::default()
    };
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.unwrap();

    let alice = captures.list("alice").await.unwrap();
    assert_eq!(
        alice.iter().map(|c| (c.id, c.color)).collect::<Vec<_>>(),
        vec![(pink.id, CaptureColor::Rose)]
    );
    let bob = captures.list("bob").await.unwrap();
    assert_eq!(
        bob.iter().map(|c| (c.id, c.color)).collect::<Vec<_>>(),
        vec![(plain.id, CaptureColor::Default)]
    );
}

// ── The pool never hands out a connection inside a transaction ───────────────

/// sqlx 0.8 leaves a connection inside a transaction when a request is
/// cancelled while `BEGIN` is in flight: its rollback guard checks a depth
/// counter that isn't incremented yet. A raw `BEGIN` reproduces the same
/// state (the server in a transaction, sqlx's depth 0). The pool's release
/// check must close such a connection; reused, it would run later requests
/// inside a transaction no one commits (found by the #234 e2e run).
#[sqlx::test(migrations = "../migrations")]
async fn a_connection_left_inside_a_transaction_is_never_reused(pool: PgPool) {
    let guarded = crate::repo::pool_options()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    {
        let mut conn = guarded.acquire().await.unwrap();
        sqlx::query("BEGIN").execute(&mut *conn).await.unwrap();
        sqlx::query("SELECT 1").execute(&mut *conn).await.unwrap();
        assert!(
            crate::repo::in_transaction_block(&mut conn).await.unwrap(),
            "the check sees the leaked transaction"
        );
    }
    // One connection allowed: this waits for the release check above.
    let mut conn = guarded.acquire().await.unwrap();
    assert!(
        !crate::repo::in_transaction_block(&mut conn).await.unwrap(),
        "a pooled connection came back inside a transaction"
    );
    // And the check itself doesn't mistake an ordinary connection for one
    // in a transaction (the extended protocol's timestamps would), or the
    // pool would close every connection on release.
    drop(conn);
    let mut first = guarded.acquire().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *first)
        .await
        .unwrap();
    drop(first);
    let mut again = guarded.acquire().await.unwrap();
    let pid_again: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *again)
        .await
        .unwrap();
    assert_eq!(pid, pid_again, "a clean connection is reused, not closed");
    drop(again);
    guarded.close().await;
}

/// Converting a capture (#234, §9.1) is one transaction: the destination
/// lands and the capture is gone, together, for each kind of destination.
#[sqlx::test(migrations = "../migrations")]
async fn a_capture_converts_into_exactly_one_thing(pool: PgPool) {
    use super::capture::{CaptureRepo, Destination, Made, PgCaptureRepo};

    let repo = PgCaptureRepo::new(pool.clone());
    let area = PgNodeRepo::new(pool.clone())
        .create(
            "alice",
            CreateNodeRequest {
                node_type: NodeType::Area,
                ..node_req("Home")
            },
        )
        .await
        .unwrap();
    let project = PgNodeRepo::new(pool.clone())
        .create(
            "alice",
            CreateNodeRequest {
                node_type: NodeType::Project,
                ..node_req("Bank")
            },
        )
        .await
        .unwrap();
    let live = |pool: PgPool| async move {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM captures")
            .fetch_one(&pool)
            .await
            .unwrap()
    };

    // A node, filed into its home, owned by the capture's owner.
    let c = repo
        .create(
            "alice",
            "an article idea",
            common::capture::CaptureColor::Default,
        )
        .await
        .unwrap();
    let Made::Node(node) = repo
        .convert(
            c.id,
            "alice",
            Destination::Node {
                req: node_req("An article idea"),
                home: Some(area.id),
            },
        )
        .await
        .unwrap()
    else {
        panic!("a node")
    };
    assert_eq!(node.owner_id, "alice");
    let (home, role): (uuid::Uuid, String) = sqlx::query_as(
        "SELECT e.source_id, p.role::text FROM edges e \
         JOIN permissions p ON p.node_id = e.target_id AND p.subject_id = 'alice' \
         WHERE e.target_id = $1 AND e.edge_type = 'contains'",
    )
    .bind(node.id.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((home, role.as_str()), (area.id.0, "owner"));

    // A note on a node.
    let c = repo
        .create("alice", "met Ana", common::capture::CaptureColor::Default)
        .await
        .unwrap();
    let Made::Note(note) = repo
        .convert(
            c.id,
            "alice",
            Destination::Note {
                node_id: project.id,
                req: common::note::CreateNoteRequest {
                    body: "met Ana".into(),
                    color: "default".into(),
                },
            },
        )
        .await
        .unwrap()
    else {
        panic!("a note")
    };
    assert_eq!(
        (note.node_id, note.owner_id.as_str()),
        (project.id, "alice")
    );

    // A Task in its Project.
    let c = repo
        .create(
            "alice",
            "call the bank",
            common::capture::CaptureColor::Default,
        )
        .await
        .unwrap();
    let Made::Task { project: p, task } = repo
        .convert(
            c.id,
            "alice",
            Destination::Task {
                node_id: project.id,
                req: task_req("call the bank"),
            },
        )
        .await
        .unwrap()
    else {
        panic!("a task")
    };
    assert_eq!((p, task.node_id), (project.id, project.id));

    // Each capture went with its conversion: hard-deleted, no tombstone.
    assert_eq!(live(pool.clone()).await, 0);
}

/// Nothing is made unless the capture is the caller's and live, and a
/// destination that fails to land keeps the capture (rollback).
#[sqlx::test(migrations = "../migrations")]
async fn a_failed_conversion_makes_nothing_and_keeps_the_capture(pool: PgPool) {
    use super::capture::{CaptureRepo, Destination, PgCaptureRepo};

    let repo = PgCaptureRepo::new(pool.clone());
    create_node(&pool, "alice", "Taken").await;
    let nodes = |pool: PgPool| async move {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM nodes")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let into = |title: &str| Destination::Node {
        req: node_req(title),
        home: None,
    };

    // A taken title: 409, the capture stays, no node, no grant.
    let c = repo
        .create("alice", "taken", common::capture::CaptureColor::Default)
        .await
        .unwrap();
    assert!(matches!(
        repo.convert(c.id, "alice", into("Taken")).await,
        Err(EmberTroveError::AlreadyExists(_))
    ));
    assert_eq!(repo.list("alice").await.unwrap().len(), 1);
    assert_eq!(nodes(pool.clone()).await, 1);

    // A home that doesn't exist: the node and grant roll back too.
    let missing = Destination::Node {
        req: node_req("Homeless"),
        home: Some(common::id::NodeId(uuid::Uuid::new_v4())),
    };
    assert!(matches!(
        repo.convert(c.id, "alice", missing).await,
        Err(EmberTroveError::NotFound(_))
    ));
    assert_eq!(repo.list("alice").await.unwrap().len(), 1);
    assert_eq!(nodes(pool.clone()).await, 1);
    let grants: i64 = sqlx::query_scalar("SELECT count(*) FROM permissions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        grants, 0,
        "create_node's fixture grants nothing; nor may a rollback"
    );

    // Someone else's capture: not found, nothing made.
    assert!(matches!(
        repo.convert(c.id, "bob", into("Bob's")).await,
        Err(EmberTroveError::NotFound(_))
    ));
    assert_eq!(nodes(pool.clone()).await, 1);

    // Converted once, then gone: a second convert finds nothing.
    repo.convert(c.id, "alice", into("Fresh")).await.unwrap();
    assert!(matches!(
        repo.convert(c.id, "alice", into("Again")).await,
        Err(EmberTroveError::NotFound(_))
    ));

    // A binned capture (waiting on Undo) isn't converted either.
    let binned = repo
        .create("alice", "binned", common::capture::CaptureColor::Default)
        .await
        .unwrap();
    repo.delete(binned.id, "alice").await.unwrap();
    assert!(matches!(
        repo.convert(binned.id, "alice", into("Binned")).await,
        Err(EmberTroveError::NotFound(_))
    ));
    assert_eq!(nodes(pool.clone()).await, 2);
}

// ── Account lifecycle (#239) ─────────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn suspended_accounts_round_trip(pool: PgPool) {
    use super::account::{AccountRepo, PgAccountRepo};
    let repo = PgAccountRepo::new(pool.clone());
    assert!(repo.suspended().await.unwrap().is_empty());

    repo.suspend("u-1", "admin-a").await.unwrap();
    repo.suspend("u-2", "admin-a").await.unwrap();
    // A second suspension keeps the first record.
    repo.suspend("u-1", "admin-b").await.unwrap();
    let by: String =
        sqlx::query_scalar("SELECT suspended_by FROM suspended_accounts WHERE subject_id = 'u-1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(by, "admin-a");

    let mut set: Vec<String> = repo.suspended().await.unwrap().into_iter().collect();
    set.sort();
    assert_eq!(set, ["u-1", "u-2"]);

    repo.unsuspend("u-1").await.unwrap();
    repo.unsuspend("u-1").await.unwrap(); // missing is fine
    let set: Vec<String> = repo.suspended().await.unwrap().into_iter().collect();
    assert_eq!(set, ["u-2"]);
}

/// A deleted account stays refused until the sweep (#239): reactivating it
/// can't drop the row, and only rows deleted before the cutoff go.
#[sqlx::test(migrations = "../migrations")]
async fn deleted_accounts_stay_suspended_until_the_sweep(pool: PgPool) {
    use super::account::{AccountRepo, PgAccountRepo};
    let repo = PgAccountRepo::new(pool.clone());
    repo.suspend("gone", "admin").await.unwrap();
    repo.mark_deleted("gone", "admin").await.unwrap();
    repo.mark_deleted("never-suspended", "admin").await.unwrap();
    repo.unsuspend("gone").await.unwrap();
    let mut set: Vec<String> = repo.suspended().await.unwrap().into_iter().collect();
    set.sort();
    assert_eq!(set, ["gone", "never-suspended"]);

    // Too recent for the sweep.
    let purged = repo
        .purge_deleted_before(Timestamp::now() - Duration::days(1))
        .await
        .unwrap();
    assert_eq!(purged, 0);

    sqlx::query("UPDATE suspended_accounts SET deleted_at = now() - interval '2 days' WHERE subject_id = 'gone'")
        .execute(&pool)
        .await
        .unwrap();
    repo.suspend("live", "admin").await.unwrap();
    let purged = repo
        .purge_deleted_before(Timestamp::now() - Duration::days(1))
        .await
        .unwrap();
    assert_eq!(purged, 1);
    let mut set: Vec<String> = repo.suspended().await.unwrap().into_iter().collect();
    set.sort();
    assert_eq!(set, ["live", "never-suspended"]);
}

const PURGE_A: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
const PURGE_B: &str = "bbbbbbbb-0000-4000-8000-00000000000b";

// Fixture helpers (see `create_node`): a failed query fails the caller.
#[allow(clippy::expect_used)]
async fn sql(pool: &PgPool, q: &str) {
    sqlx::query(q).execute(pool).await.expect(q);
}

#[allow(clippy::expect_used)]
async fn scalar(pool: &PgPool, q: &str) -> i64 {
    sqlx::query_scalar(q).fetch_one(pool).await.expect(q)
}

/// Seed two accounts across every table that holds account data (#239).
/// Returns (A's shared node, A's private node, B's node).
async fn seed_two_accounts(pool: &PgPool) -> (uuid::Uuid, uuid::Uuid, uuid::Uuid) {
    let a_shared = create_node(pool, PURGE_A, "a shared").await.id.0;
    let a_private = create_node(pool, PURGE_A, "a private").await.id.0;
    let b_node = create_node(pool, PURGE_B, "b node").await.id.0;
    let (a, b) = (PURGE_A, PURGE_B);
    for q in [
        // Grants: owners, A's node shared with B, B's node shared with A,
        // and a grant A made on B's node for a third account.
        format!("INSERT INTO permissions (node_id, subject_id, role, granted_by) VALUES
            ('{a_shared}', '{a}', 'owner', '{a}'), ('{a_private}', '{a}', 'owner', '{a}'),
            ('{b_node}', '{b}', 'owner', '{b}'), ('{a_shared}', '{b}', 'editor', '{a}'),
            ('{b_node}', '{a}', 'editor', '{b}'), ('{b_node}', 'c', 'viewer', '{a}')"),
        format!("INSERT INTO node_notes (node_id, owner_id, body) VALUES
            ('{b_node}', '{a}', 'a on b'), ('{a_shared}', '{a}', 'a on a'),
            ('{a_shared}', '{b}', 'b on a'), ('{b_node}', '{b}', 'b on b')"),
        format!("INSERT INTO node_tasks (node_id, owner_id, title, focus_date, deleted_at) VALUES
            ('{b_node}', '{a}', 'a live on b', CURRENT_DATE, NULL),
            ('{b_node}', '{a}', 'a deleted on b', NULL, now()),
            ('{a_private}', '{a}', 'a on a private', NULL, NULL),
            ('{a_shared}', '{a}', 'a on a', NULL, NULL),
            ('{a_shared}', '{b}', 'b on a', NULL, NULL),
            ('{b_node}', '{b}', 'b on b', NULL, NULL)"),
        format!("INSERT INTO captures (owner_id, body) VALUES ('{a}', 'a'), ('{b}', 'b')"),
        format!("INSERT INTO people (owner_id, display_name) VALUES ('{a}', 'pa'), ('{b}', 'pb')"),
        format!("INSERT INTO companies (owner_id, name) VALUES ('{a}', 'ca'), ('{b}', 'cb')"),
        // S10b: each account's person linked to its company.
        "INSERT INTO person_companies (person_id, company_id, owner_id)
            SELECT p.id, c.id, p.owner_id FROM people p JOIN companies c ON c.owner_id = p.owner_id"
            .to_string(),
        // S10c: an account number on each account's company.
        "INSERT INTO company_accounts (id, company_id, owner_id, label, number, key_fingerprint)
            SELECT gen_random_uuid(), c.id, c.owner_id, 'no.', decode(repeat('ab', 40), 'hex'), 1
            FROM companies c"
            .to_string(),
        // Mentions (S9): each account's person on the shared node of each,
        // and in each note its author's person.
        format!("INSERT INTO node_mentions (node_id, person_id)
            SELECT v.n, p.id FROM (VALUES ('{b_node}'::uuid), ('{a_shared}'::uuid)) v(n), people p"),
        "INSERT INTO note_mentions (note_id, person_id)
            SELECT nn.id, p.id FROM node_notes nn JOIN people p ON p.owner_id = nn.owner_id"
            .to_string(),
        format!("INSERT INTO activity_log (node_id, subject_id, action, metadata) VALUES
            ('{b_node}', '{a}', 'edited', '{{\"actor_name\": \"Ann\", \"actor_email\": \"ann@example.com\"}}'),
            ('{b_node}', '{b}', 'shared', '{{\"actor_name\": \"Bo\", \"subject_id\": \"{a}\", \"role\": \"editor\"}}'),
            ('{b_node}', '{b}', 'invited', '{{\"actor_name\": \"Bo\", \"invited_email\": \"ANN@example.com\"}}'),
            ('{b_node}', '{b}', 'edited', '{{\"actor_name\": \"Bo\", \"actor_email\": \"bo@example.com\"}}')"),
        format!("INSERT INTO node_versions (node_id, body, created_by) VALUES
            ('{b_node}', 'text A saved', '{a}'), ('{b_node}', 'text B saved', '{b}')"),
        format!("INSERT INTO attachments (node_id, filename, s3_key) VALUES
            ('{a_shared}', 'a.pdf', '{a_shared}/1/a.pdf'), ('{b_node}', 'b.pdf', '{b_node}/2/b.pdf')"),
        format!("INSERT INTO edges (source_id, target_id, edge_type) VALUES
            ('{a_shared}', '{b_node}', 'references')"),
        format!("INSERT INTO edges_removed_042 (id, source_id, target_id, edge_type, created_at) VALUES
            (gen_random_uuid(), '{a_private}', '{b_node}', 'contains', now()),
            (gen_random_uuid(), '{b_node}', '{b_node}', 'contains', now()),
            (gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), 'contains', now())"),
        format!("INSERT INTO tags (owner_id, name) VALUES ('{a}', 'ta'), ('{b}', 'tb')"),
        format!("INSERT INTO node_templates (name, node_type, created_by) VALUES
            ('ta', 'article', '{a}'), ('tb', 'article', '{b}')"),
        format!("INSERT INTO search_presets (owner_id, name) VALUES ('{a}', 'sa'), ('{b}', 'sb')"),
        format!("INSERT INTO user_favorites (owner_id, node_id, url, label) VALUES
            ('{a}', '{a_shared}', NULL, 'fa'), ('{b}', '{a_shared}', NULL, 'fb'),
            ('{b}', NULL, 'https://example.com', 'fb url')"),
        format!("INSERT INTO webhooks (owner_id, url, secret) VALUES
            ('{a}', 'https://a.example.com', 'sa'), ('{b}', 'https://b.example.com', 'sb')"),
        format!("INSERT INTO editor_prefs (owner_id, entity_kind, entity_id, height) VALUES
            ('{a}', 'task', gen_random_uuid(), 10), ('{b}', 'task', gen_random_uuid(), 10)"),
        // API tokens (#412): each account's own credential.
        format!("INSERT INTO api_tokens (id, owner_id, name, prefix, token_hash, scopes, expires_at) VALUES
            (gen_random_uuid(), '{a}', 'ta', 'p', decode(repeat('a1', 32), 'hex'), ARRAY['nodes:read'], now() + interval '1 day'),
            (gen_random_uuid(), '{b}', 'tb', 'p', decode(repeat('b2', 32), 'hex'), ARRAY['nodes:read'], now() + interval '1 day')"),
        format!("INSERT INTO suspended_accounts (subject_id, suspended_by) VALUES ('x', '{a}')"),
        format!("INSERT INTO backup_jobs (created_by, s3_key) VALUES ('{a}', 'backups/1.tar.gz')"),
        // Briefs (#282): A wrote B's current Brief, B wrote one on A's
        // node, and History holds a Brief A stated on B's node.
        format!("INSERT INTO project_briefs (node_id, pitch, author_id) VALUES
            ('{b_node}', 'a wrote this', '{a}'), ('{a_shared}', 'b wrote this', '{b}')"),
        format!("INSERT INTO activity_log (node_id, subject_id, action, metadata) VALUES
            ('{b_node}', '{b}', 'brief_superseded', '{{\"actor_name\": \"Bo\", \"author_id\": \"{a}\", \"pitch\": \"old\"}}')"),
        // Events (S11a): A's on no node, on A's node and on B's; B's on
        // no node, on B's node and on A's.
        format!("INSERT INTO events (owner_id, node_id, title, on_day) VALUES
            ('{a}', NULL, 'a private', '2026-12-01'), ('{a}', '{a_shared}', 'a on a', '2026-12-01'),
            ('{a}', '{b_node}', 'a on b', '2026-12-01'), ('{b}', NULL, 'b private', '2026-12-01'),
            ('{b}', '{b_node}', 'b on b', '2026-12-01'), ('{b}', '{a_shared}', 'b on a', '2026-12-01')"),
        // Their people on events (S11a): each account's person on every
        // event it can name them on, here simply all six.
        "INSERT INTO event_people (event_id, person_id, owner_id)
            SELECT e.id, p.id, p.owner_id FROM events e, people p"
            .to_string(),
        // Focus (#282): each has their own node and the other's in Focus.
        format!("INSERT INTO project_focus (subject_id, node_id, position, why_now) VALUES
            ('{a}', '{a_shared}', 0, 'a on a'), ('{a}', '{b_node}', 1, 'a on b'),
            ('{b}', '{a_shared}', 0, 'b on a'), ('{b}', '{b_node}', 1, 'b on b')"),
    ] {
        sql(pool, &q).await;
    }
    (a_shared, a_private, b_node)
}

/// #239: purging A removes everything A owns, hands A's live task on B's
/// node to B, anonymises what stays on B's node, and leaves B's own data
/// alone. The preview predicted the same counts, and a second run finds
/// nothing.
#[sqlx::test(migrations = "../migrations")]
async fn purging_an_account_removes_only_its_data(pool: PgPool) {
    use super::account::{AccountRepo, PgAccountRepo};
    use common::admin::{DELETED_ACCOUNT, PurgeCounts};
    let (a_shared, _, b_node) = seed_two_accounts(&pool).await;
    let repo = PgAccountRepo::new(pool.clone());
    // Both once lost an admin role: A's record goes, B's stays, and neither
    // is counted as a setting.
    repo.record_demotion(PURGE_A).await.unwrap();
    repo.record_demotion(PURGE_B).await.unwrap();

    // Each has a vault of their own (#417, part B).
    for owner in [PURGE_A, PURGE_B] {
        sqlx::query(
            "INSERT INTO vault_providers (id, owner_id, slug, name) VALUES ($1, $2, 'mine', 'Mine')",
        )
        .bind(uuid::Uuid::new_v4())
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    }
    // And has dismissed a notification (#433).
    for owner in [PURGE_A, PURGE_B] {
        sqlx::query(
            "INSERT INTO notification_marks (subject_id, key, read_at, dismissed_at) \
             VALUES ($1, 'data_health:2026-12-07', now(), now())",
        )
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    }
    // And kept a project active in the quiet review (#443): B's node, so
    // A's row outlives A's own nodes unless the purge takes it.
    for owner in [PURGE_A, PURGE_B] {
        sqlx::query("INSERT INTO project_review_kept (subject_id, node_id) VALUES ($1, $2)")
            .bind(owner)
            .bind(b_node)
            .execute(&pool)
            .await
            .unwrap();
    }

    let preview = repo.deletion_preview(PURGE_A).await.unwrap();
    let removed = repo.purge(PURGE_A, Some("ann@example.com")).await.unwrap();
    assert_eq!(
        repo.demotions()
            .await
            .unwrap()
            .into_keys()
            .collect::<Vec<_>>(),
        [PURGE_B]
    );
    let expected = PurgeCounts {
        nodes: 2,
        shared_nodes: 1,
        notes: 2,
        tasks: 3,
        tasks_handed_over: 1,
        captures: 1,
        people: 1,
        companies: 1,
        // A's private one and A's on A's node; the one on B's node is
        // handed over, and B's on A's node goes with the node, uncounted.
        events: 2,
        files: 1,
        // The six settings tables, A's two Focus entries, A's API token,
        // A's vault, A's notification mark and A's kept project (#443).
        settings: 12,
    };
    assert_eq!(removed, expected);
    assert_eq!(preview, expected, "the preview predicts the purge");

    // Nothing anywhere still names A: every column that holds an account.
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns
         WHERE table_schema = 'public'
           AND column_name IN ('owner_id', 'subject_id', 'created_by', 'granted_by', 'suspended_by', 'author_id')",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        columns.len() >= 15,
        "the sweep sees the account columns: {columns:?}"
    );
    for (table, column) in &columns {
        let n = scalar(
            &pool,
            &format!("SELECT count(*) FROM {table} WHERE {column}::text = '{PURGE_A}'"),
        )
        .await;
        assert_eq!(n, 0, "{table}.{column} still names A");
    }
    let named = scalar(
        &pool,
        &format!("SELECT count(*) FROM activity_log WHERE metadata::text ILIKE '%{PURGE_A}%' OR metadata::text ILIKE '%ann@%' OR metadata::text LIKE '%Ann%'"),
    )
    .await;
    assert_eq!(named, 0, "History still names A");

    // A's live task on B's node now belongs to B, off My Day.
    let (owner, focus): (String, Option<Date>) =
        sqlx::query_as("SELECT owner_id, focus_date FROM node_tasks WHERE title = 'a live on b'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((owner.as_str(), focus), (PURGE_B, None));

    // B's own data: untouched, apart from what lived on A's nodes.
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT count(*) FROM nodes WHERE id = '{b_node}'")
        )
        .await,
        1
    );
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT count(*) FROM nodes WHERE id = '{a_shared}'")
        )
        .await,
        0
    );
    for (q, n) in [
        ("SELECT count(*) FROM node_notes", 1), // b on b
        ("SELECT count(*) FROM node_tasks", 2), // b on b, handed over
        ("SELECT count(*) FROM captures", 1),
        ("SELECT count(*) FROM people", 1),
        ("SELECT count(*) FROM companies", 1),
        ("SELECT count(*) FROM person_companies", 1), // B's own link
        ("SELECT count(*) FROM company_accounts", 1), // on B's company
        // B's private one, B's on B's node, and A's on B's node, now B's.
        ("SELECT count(*) FROM events", 3),
        ("SELECT count(*) FROM events WHERE title = 'a on b'", 1),
        // B's person on the three events that are left; A's went with A's people.
        ("SELECT count(*) FROM event_people", 3),
        ("SELECT count(*) FROM node_mentions", 1), // B's person on B's node
        ("SELECT count(*) FROM note_mentions", 1), // in B's note on B's node
        ("SELECT count(*) FROM tags", 1),
        ("SELECT count(*) FROM node_templates", 1),
        ("SELECT count(*) FROM search_presets", 1),
        ("SELECT count(*) FROM user_favorites", 1), // B's url favorite
        ("SELECT count(*) FROM webhooks", 1),
        ("SELECT count(*) FROM editor_prefs", 1),
        ("SELECT count(*) FROM activity_log", 5), // all on B's node
        ("SELECT count(*) FROM project_briefs", 1), // A's on B's node
        ("SELECT count(*) FROM project_focus", 1), // B's on B's node
        ("SELECT count(*) FROM node_versions", 2),
        ("SELECT count(*) FROM attachments", 1),
        ("SELECT count(*) FROM edges", 0),
        ("SELECT count(*) FROM edges_removed_042", 1), // the unrelated one
        ("SELECT count(*) FROM permissions", 2),       // B owner + c viewer
    ] {
        assert_eq!(scalar(&pool, q).await, n, "{q}");
    }

    // What stays on B's node is anonymised, and the version text kept.
    let version: String =
        sqlx::query_scalar("SELECT created_by FROM node_versions WHERE body = 'text A saved'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version, DELETED_ACCOUNT);
    // The Brief A wrote on B's project stays, its author anonymised (#282).
    let (author, pitch): (String, String) =
        sqlx::query_as("SELECT author_id, pitch FROM project_briefs")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (author.as_str(), pitch.as_str()),
        (DELETED_ACCOUNT, "a wrote this")
    );
    let entries: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT subject_id, metadata FROM activity_log ORDER BY action, metadata::text COLLATE \"C\"",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(entries.contains(&(
        DELETED_ACCOUNT.to_string(),
        serde_json::json!({"actor_name": "Deleted account"})
    )));
    assert!(
        entries
            .iter()
            .any(|(_, m)| m["subject_id"] == DELETED_ACCOUNT && m["role"] == "editor")
    );
    assert!(
        entries
            .iter()
            .any(|(_, m)| m["invited_email"] == "Deleted account")
    );
    assert!(
        entries
            .iter()
            .any(|(_, m)| m["actor_email"] == "bo@example.com"),
        "B's own entry kept"
    );
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT count(*) FROM permissions WHERE granted_by = '{DELETED_ACCOUNT}'")
        )
        .await,
        1
    );

    // A's file is queued for deletion from storage; B's is not.
    let queued: Vec<String> = sqlx::query_scalar("SELECT s3_key FROM object_deletions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(queued, [format!("{a_shared}/1/a.pdf")]);

    // A retry finds nothing.
    assert!(
        repo.purge(PURGE_A, Some("ann@example.com"))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(repo.deletion_preview(PURGE_A).await.unwrap().is_empty());
}

/// #239: deleting a node queues its files in the same transaction, so they
/// are no longer orphaned in storage.
#[sqlx::test(migrations = "../migrations")]
async fn deleting_a_node_queues_its_files(pool: PgPool) {
    let node = create_node(&pool, "owner-1", "with a file").await;
    sql(
        &pool,
        &format!(
            "INSERT INTO attachments (node_id, filename, s3_key) VALUES ('{0}', 'f', '{0}/k/f')",
            node.id.0
        ),
    )
    .await;
    PgNodeRepo::new(pool.clone()).delete(node.id).await.unwrap();
    let queued: Vec<String> = sqlx::query_scalar("SELECT s3_key FROM object_deletions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(queued, [format!("{}/k/f", node.id.0)]);
}

/// A store that fails on keys containing "bad".
struct FlakyStore;

#[async_trait::async_trait]
impl crate::object_store::ObjectStore for FlakyStore {
    async fn put(&self, _: &str, _: bytes::Bytes, _: &str) -> Result<(), EmberTroveError> {
        unimplemented!()
    }
    async fn get(&self, _: &str) -> Result<bytes::Bytes, EmberTroveError> {
        unimplemented!()
    }
    async fn delete(&self, key: &str) -> Result<(), EmberTroveError> {
        if key.contains("bad") {
            Err(EmberTroveError::Internal("s3 down".into()))
        } else {
            Ok(())
        }
    }
    async fn presigned_url(&self, _: &str, _: u32) -> Result<String, EmberTroveError> {
        unimplemented!()
    }
}

#[sqlx::test(migrations = "../migrations")]
async fn the_outbox_drops_deleted_objects_and_keeps_failures(pool: PgPool) {
    use super::object_deletion::PgObjectDeletionRepo;
    sql(
        &pool,
        "INSERT INTO object_deletions (s3_key) VALUES ('good/1'), ('bad/2')",
    )
    .await;
    let queue = PgObjectDeletionRepo::new(pool.clone());
    let (deleted, failed) = crate::object_store::outbox::drain(&queue, &FlakyStore).await;
    assert_eq!((deleted, failed), (1, 1));
    let left: Vec<(String, i32)> = sqlx::query_as("SELECT s3_key, attempts FROM object_deletions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, [("bad/2".to_string(), 1)]);
}

/// #239: deleting an attachment row, by any path, queues its file; a key a
/// row names again (a restore) leaves the queue and is never deleted.
#[sqlx::test(migrations = "../migrations")]
async fn the_attachment_trigger_queues_and_a_restored_key_is_kept(pool: PgPool) {
    use super::attachment::{AttachmentRepo, PgAttachmentRepo};
    use super::object_deletion::{ObjectDeletionRepo, PgObjectDeletionRepo};
    let node = create_node(&pool, "owner-1", "files").await;
    let repo = PgAttachmentRepo::new(pool.clone());
    let kept = repo
        .create(node.id, "a", "text/plain", 1, "k/a")
        .await
        .unwrap();
    repo.create(node.id, "b", "text/plain", 1, "k/b")
        .await
        .unwrap();
    repo.delete(kept.id).await.unwrap();
    let queue = PgObjectDeletionRepo::new(pool.clone());
    assert_eq!(queue.due(10).await.unwrap(), ["k/a"]);

    // A restore puts "k/a" back under its old key.
    repo.create(node.id, "a", "text/plain", 1, "k/a")
        .await
        .unwrap();
    assert!(queue.due(10).await.unwrap().is_empty());
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM object_deletions").await,
        0
    );
}

/// A drain keeps going past one batch until the queue is empty.
#[sqlx::test(migrations = "../migrations")]
async fn a_drain_empties_a_queue_longer_than_one_batch(pool: PgPool) {
    use super::object_deletion::PgObjectDeletionRepo;
    sql(
        &pool,
        "INSERT INTO object_deletions (s3_key) SELECT 'k/' || g FROM generate_series(1, 1201) g",
    )
    .await;
    let queue = PgObjectDeletionRepo::new(pool.clone());
    let (deleted, failed) = crate::object_store::outbox::drain(&queue, &FlakyStore).await;
    assert_eq!((deleted, failed), (1201, 0));
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM object_deletions").await,
        0
    );
}

// ── Admin Performance page: database statements ──────────────────────────────

/// `GET /api/metrics/db` lists only data statements (`SELECT`, `INSERT`,
/// `UPDATE`, `DELETE`, `WITH`), whose values Postgres always replaces with
/// `$1`. Utility statements (`SET`, `COMMENT`, `ALTER ROLE … PASSWORD`) keep
/// their literal text, so they never reach the page, and comments, which
/// normalisation keeps, are stripped. Without the extension
/// the answer is "not enabled", not an error. CI's Postgres doesn't preload
/// `pg_stat_statements`, so there only the first half runs; run it locally
/// with `-c shared_preload_libraries=pg_stat_statements` for the rest.
#[sqlx::test(migrations = "../migrations")]
async fn db_statements_need_the_extension_and_list_only_data_statements(pool: PgPool) {
    use crate::routes::metrics::top_statements;

    let off = top_statements(&pool).await.unwrap();
    assert!(!off.enabled, "a fresh database has no extension");
    assert!(off.statements.is_empty());

    let preload: String = sqlx::query_scalar("SELECT current_setting('shared_preload_libraries')")
        .fetch_one(&pool)
        .await
        .unwrap();
    if !preload.contains("pg_stat_statements") {
        return;
    }
    // The statistics are cluster-wide: start clean, so the migrations this
    // database just ran can't push the probes out of the top 15.
    sqlx::raw_sql(
        "CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
         SELECT pg_stat_statements_reset();",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        "SET application_name = 'utility-secret-value';
         COMMENT ON TABLE tags IS 'utility-secret-value';
         SELECT count(*) FROM nodes WHERE title = 'literal-secret-value';
         SELECT count(*) FROM tags /* comment-secret@example.com */ WHERE name = 'x';
         SELECT id FROM edges -- line-secret@example.com
         WHERE edge_type = 'contains';",
    )
    .execute(&pool)
    .await
    .unwrap();

    let on = top_statements(&pool).await.unwrap();
    assert!(on.enabled);
    assert!(
        on.statements
            .iter()
            .any(|s| s.query.contains("FROM nodes WHERE title = $1")),
        "the data statement is listed, normalised: {:?}",
        on.statements
    );
    assert!(
        on.statements
            .iter()
            .any(|s| s.query.contains("FROM tags WHERE name = $1")),
        "the commented statement is listed, comment removed: {:?}",
        on.statements
    );
    assert!(
        on.statements.iter().all(|s| !s.query.contains("secret")),
        "no literal value or utility statement: {:?}",
        on.statements
    );
    assert!(
        on.statements
            .iter()
            .all(|s| !s.query.contains("pg_stat_statements") && !s.query.contains("pg_extension")),
        "the page's own queries aren't listed: {:?}",
        on.statements
    );
    assert!(on.statements.len() <= common::metrics::TOP_STATEMENTS as usize);
}

// ── Automatic backups: keep the newest ten ───────────────────────────────────

/// Records which archives were deleted.
#[derive(Default)]
struct RecordingStore(std::sync::Mutex<Vec<String>>);

#[async_trait::async_trait]
impl crate::object_store::ObjectStore for RecordingStore {
    async fn put(&self, _: &str, _: bytes::Bytes, _: &str) -> Result<(), common::EmberTroveError> {
        Ok(())
    }
    async fn get(&self, _: &str) -> Result<bytes::Bytes, common::EmberTroveError> {
        Ok(bytes::Bytes::new())
    }
    // Fixture, not a #[test] fn (see `create_node`): a poisoned lock means
    // another assertion already failed.
    #[allow(clippy::unwrap_used)]
    async fn delete(&self, key: &str) -> Result<(), common::EmberTroveError> {
        self.0.lock().unwrap().push(key.to_string());
        Ok(())
    }
    async fn presigned_url(&self, _: &str, _: u32) -> Result<String, common::EmberTroveError> {
        Ok(String::new())
    }
}

/// Twelve automatic backups and two by an admin, the admin's the oldest of
/// all: pruning to ten deletes the two oldest automatic ones (rows and
/// archives) and never an admin's. A second prune deletes nothing.
#[sqlx::test(migrations = "../migrations")]
async fn pruning_keeps_the_newest_automatic_backups_and_every_admin_one(pool: PgPool) {
    use common::backup::AUTOMATIC_ACTOR;

    let insert = |by: &'static str, minutes_ago: i32, key: String| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO backup_jobs (created_by, created_at, s3_key)
                 VALUES ($1, now() - make_interval(mins => $2), $3)",
            )
            .bind(by)
            .bind(minutes_ago)
            .bind(key)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    for m in 0..12 {
        insert(AUTOMATIC_ACTOR, m, format!("backups/auto-{m}.tar.gz")).await;
    }
    insert("admin-sub", 500, "backups/admin-a.tar.gz".into()).await;
    insert("admin-sub", 600, "backups/admin-b.tar.gz".into()).await;

    let repo = super::backup::PgBackupRepo::new(pool.clone());
    let outbox = super::object_deletion::PgObjectDeletionRepo::new(pool.clone());
    let store = RecordingStore::default();
    let pruned = crate::backup::prune_automatic(&repo, &store, &outbox, 10)
        .await
        .unwrap();
    assert_eq!(pruned, 2);

    let mut deleted = store.0.lock().unwrap().clone();
    deleted.sort();
    assert_eq!(
        deleted,
        ["backups/auto-10.tar.gz", "backups/auto-11.tar.gz"]
    );

    let left: Vec<String> = sqlx::query_scalar("SELECT s3_key FROM backup_jobs ORDER BY s3_key")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left.len(), 12);
    assert!(left.contains(&"backups/admin-a.tar.gz".to_string()));
    assert!(left.contains(&"backups/admin-b.tar.gz".to_string()));
    assert!(
        !left
            .iter()
            .any(|k| k == "backups/auto-10.tar.gz" || k == "backups/auto-11.tar.gz")
    );

    assert_eq!(
        crate::backup::prune_automatic(&repo, &store, &outbox, 10)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM object_deletions").await,
        0,
        "nothing queued when the store deletes"
    );
}

/// A store that refuses every delete.
struct RefusingStore;

#[async_trait::async_trait]
impl crate::object_store::ObjectStore for RefusingStore {
    async fn put(&self, _: &str, _: bytes::Bytes, _: &str) -> Result<(), common::EmberTroveError> {
        Ok(())
    }
    async fn get(&self, _: &str) -> Result<bytes::Bytes, common::EmberTroveError> {
        Ok(bytes::Bytes::new())
    }
    async fn delete(&self, _: &str) -> Result<(), common::EmberTroveError> {
        Err(common::EmberTroveError::Internal(
            "storage unavailable".into(),
        ))
    }
    async fn presigned_url(&self, _: &str, _: u32) -> Result<String, common::EmberTroveError> {
        Ok(String::new())
    }
}

/// An archive holds everyone's data, so one the store won't delete must not
/// be forgotten with its row: its key goes to the `object_deletions` outbox,
/// which the daily drain retries.
#[sqlx::test(migrations = "../migrations")]
async fn an_archive_the_store_refuses_to_delete_is_queued(pool: PgPool) {
    use common::backup::AUTOMATIC_ACTOR;

    for m in 0..2 {
        sqlx::query(
            "INSERT INTO backup_jobs (created_by, created_at, s3_key)
             VALUES ($1, now() - make_interval(mins => $2), $3)",
        )
        .bind(AUTOMATIC_ACTOR)
        .bind(m)
        .bind(format!("backups/auto-{m}.tar.gz"))
        .execute(&pool)
        .await
        .unwrap();
    }
    let repo = super::backup::PgBackupRepo::new(pool.clone());
    let outbox = super::object_deletion::PgObjectDeletionRepo::new(pool.clone());
    let pruned = crate::backup::prune_automatic(&repo, &RefusingStore, &outbox, 1)
        .await
        .unwrap();
    assert_eq!(pruned, 1);

    let queued: Vec<String> = sqlx::query_scalar("SELECT s3_key FROM object_deletions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(queued, ["backups/auto-1.tar.gz"]);
    assert_eq!(scalar(&pool, "SELECT count(*) FROM backup_jobs").await, 1);
}

// ── Project Briefs (#282) ────────────────────────────────────────────────────

fn brief_actor(sub: &str) -> super::activity::ActivityActor {
    super::activity::ActivityActor {
        subject_id: sub.to_string(),
        metadata: serde_json::json!({ "actor_name": sub }),
    }
}

fn brief_fields(pitch: &str) -> common::brief::BriefFields {
    common::brief::BriefFields {
        headline: Some("Headline".into()),
        pitch: pitch.into(),
        points: vec!["one".into(), "two".into()],
    }
}

#[allow(clippy::expect_used)]
async fn brief_history(pool: &PgPool, node: common::id::NodeId) -> Vec<serde_json::Value> {
    sqlx::query_scalar(
        "SELECT metadata FROM activity_log
         WHERE node_id = $1 AND action = 'brief_superseded' ORDER BY created_at",
    )
    .bind(node.0)
    .fetch_all(pool)
    .await
    .expect("history")
}

/// The owner's rule (#282 decision 2), end to end: a first save creates,
/// the author's quick fix updates in place (no History), someone else's
/// save supersedes (the old words land in History in the same commit), and
/// an identical save writes nothing.
#[sqlx::test(migrations = "../migrations")]
async fn a_brief_coalesces_for_its_author_and_supersedes_for_others(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    use common::brief::BriefSave;
    let repo = PgBriefRepo::new(pool.clone());
    let node = create_node(&pool, "owner-a", "Brief project").await.id;

    let (first, mode) = repo
        .save(node, &brief_fields("v1"), None, &brief_actor("owner-a"))
        .await
        .unwrap();
    assert_eq!(mode, BriefSave::Create);
    assert_eq!(first.points, ["one", "two"]);

    let (fixed, mode) = repo
        .save(
            node,
            &brief_fields("v1 fixed"),
            Some(first.updated_at),
            &brief_actor("owner-a"),
        )
        .await
        .unwrap();
    assert_eq!(mode, BriefSave::InPlace);
    assert_eq!(fixed.stated_at, first.stated_at);
    assert!(brief_history(&pool, node).await.is_empty());

    let (theirs, mode) = repo
        .save(
            node,
            &brief_fields("v2"),
            Some(fixed.updated_at),
            &brief_actor("editor-b"),
        )
        .await
        .unwrap();
    assert_eq!(mode, BriefSave::Supersede);
    assert_eq!(theirs.author_id, "editor-b");
    assert!(theirs.stated_at > fixed.stated_at);
    let history = brief_history(&pool, node).await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["pitch"], "v1 fixed");
    assert_eq!(history[0]["author_id"], "owner-a");
    assert_eq!(history[0]["actor_name"], "editor-b");

    let (same, mode) = repo
        .save(
            node,
            &brief_fields("v2"),
            Some(theirs.updated_at),
            &brief_actor("owner-a"),
        )
        .await
        .unwrap();
    assert_eq!(mode, BriefSave::Unchanged);
    assert_eq!(same, theirs);
    assert_eq!(brief_history(&pool, node).await.len(), 1);
    assert_eq!(repo.get(node).await.unwrap(), Some(theirs));
}

/// A save from a stale editor is refused, never an overwrite: a wrong or
/// missing version on an existing Brief, and a version for a Brief that's
/// gone, are all 412 (#282).
#[sqlx::test(migrations = "../migrations")]
async fn a_stale_brief_save_is_refused(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    let repo = PgBriefRepo::new(pool.clone());
    let node = create_node(&pool, "owner-a", "Stale brief").await.id;
    let (b, _) = repo
        .save(node, &brief_fields("v1"), None, &brief_actor("owner-a"))
        .await
        .unwrap();

    for expected in [None, Some(b.updated_at - Duration::seconds(1))] {
        let err = repo
            .save(node, &brief_fields("lost"), expected, &brief_actor("b"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, EmberTroveError::PreconditionFailed(_)),
            "{err:?}"
        );
    }
    assert_eq!(repo.get(node).await.unwrap().unwrap().pitch, "v1");

    let err = repo
        .delete(
            node,
            Some(b.updated_at - Duration::seconds(1)),
            &brief_actor("b"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EmberTroveError::PreconditionFailed(_)));

    repo.delete(node, Some(b.updated_at), &brief_actor("owner-a"))
        .await
        .unwrap();
    let err = repo
        .save(
            node,
            &brief_fields("again"),
            Some(b.updated_at),
            &brief_actor("owner-a"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, EmberTroveError::PreconditionFailed(_)));
}

/// Removing a Brief keeps its words in History, marked removed; a second
/// remove is a 404. Deleting the node takes the Brief with it.
#[sqlx::test(migrations = "../migrations")]
async fn a_removed_brief_stays_in_history_and_goes_with_its_node(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    let repo = PgBriefRepo::new(pool.clone());
    let node = create_node(&pool, "owner-a", "Removed brief").await.id;
    let (stated, _) = repo
        .save(node, &brief_fields("v1"), None, &brief_actor("owner-a"))
        .await
        .unwrap();
    // A remove names the version it removes, like a save: without one, or
    // with an old one, nothing is removed.
    for stale in [None, Some(stated.updated_at - Duration::seconds(1))] {
        let err = repo
            .delete(node, stale, &brief_actor("owner-a"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, EmberTroveError::PreconditionFailed(_)),
            "{stale:?}: {err:?}"
        );
    }
    assert!(repo.get(node).await.unwrap().is_some());
    repo.delete(node, Some(stated.updated_at), &brief_actor("owner-a"))
        .await
        .unwrap();
    assert_eq!(repo.get(node).await.unwrap(), None);
    let history = brief_history(&pool, node).await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["removed"], true);
    assert_eq!(history[0]["pitch"], "v1");
    let err = repo
        .delete(node, None, &brief_actor("owner-a"))
        .await
        .unwrap_err();
    assert!(matches!(err, EmberTroveError::NotFound(_)));

    let other = create_node(&pool, "owner-a", "Cascade brief").await.id;
    repo.save(other, &brief_fields("v1"), None, &brief_actor("owner-a"))
        .await
        .unwrap();
    assert_eq!(repo.for_nodes(&[node, other]).await.unwrap().len(), 1);
    PgNodeRepo::new(pool.clone()).delete(other).await.unwrap();
    assert!(repo.list_all().await.unwrap().is_empty());
}

/// A first Brief saved with the node's version (Muse's first try, #412)
/// is told to send none; one left out goes through; a second save with
/// none is told to name the Brief's version. Each 412 says what to send.
#[sqlx::test(migrations = "../migrations")]
async fn a_refused_brief_version_says_what_to_send(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    let repo = PgBriefRepo::new(pool.clone());
    let n = create_node(&pool, "owner-a", "First brief").await;
    let said = |r: Result<_, EmberTroveError>| match r {
        Err(EmberTroveError::PreconditionFailed(m)) => m,
        other => panic!("expected a 412, got {other:?}"),
    };
    let m = said(
        repo.save(
            n.id,
            &brief_fields("v1"),
            Some(n.updated_at),
            &brief_actor("owner-a"),
        )
        .await
        .map(|_| ()),
    );
    assert_eq!(m, common::brief::NO_BRIEF_NOW);
    let (first, _) = repo
        .save(n.id, &brief_fields("v1"), None, &brief_actor("owner-a"))
        .await
        .unwrap();
    let m = said(
        repo.save(n.id, &brief_fields("v2"), None, &brief_actor("owner-a"))
            .await
            .map(|_| ()),
    );
    assert_eq!(m, common::brief::NAME_THE_VERSION);
    repo.save(
        n.id,
        &brief_fields("v2"),
        Some(first.updated_at),
        &brief_actor("owner-a"),
    )
    .await
    .unwrap();
    let m = said(
        repo.save(
            n.id,
            &brief_fields("v3"),
            Some(first.updated_at),
            &brief_actor("owner-a"),
        )
        .await
        .map(|_| ()),
    );
    assert_eq!(m, common::brief::CHANGED);
}

/// Two first saves at once: one wins, the other gets 412, not a 500.
#[sqlx::test(migrations = "../migrations")]
async fn concurrent_first_briefs_leave_one_winner(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    let repo = std::sync::Arc::new(PgBriefRepo::new(pool.clone()));
    let node = create_node(&pool, "owner-a", "Race brief").await.id;
    let (r1, r2) = (repo.clone(), repo.clone());
    let a = tokio::spawn(async move {
        r1.save(node, &brief_fields("a"), None, &brief_actor("a"))
            .await
    });
    let b = tokio::spawn(async move {
        r2.save(node, &brief_fields("b"), None, &brief_actor("b"))
            .await
    });
    let results = [a.await.unwrap(), b.await.unwrap()];
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|r| matches!(r, Err(EmberTroveError::PreconditionFailed(_))))
    );
}

/// Two people replace the same Brief from the same version: one wins, the
/// other gets 412, and History holds the old Brief once. The row lock in
/// `locked` is what makes it so: without it both pass the version check,
/// both save, and the first winner's words are replaced unseen (this test
/// then fails within its ten rounds).
#[sqlx::test(migrations = "../migrations")]
async fn concurrent_replacements_of_a_brief_leave_one_winner(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    for round in 0..10 {
        let node = create_node(&pool, "owner-a", &format!("Race replace {round}"))
            .await
            .id;
        let (first, _) = PgBriefRepo::new(pool.clone())
            .save(node, &brief_fields("first"), None, &brief_actor("owner-a"))
            .await
            .unwrap();
        let (one, two) = (
            PgBriefRepo::new(pool.clone()),
            PgBriefRepo::new(pool.clone()),
        );
        let (b, c) = (brief_fields("b"), brief_fields("c"));
        let (actor_b, actor_c) = (brief_actor("b"), brief_actor("c"));
        let (r1, r2) = tokio::join!(
            one.save(node, &b, Some(first.updated_at), &actor_b),
            two.save(node, &c, Some(first.updated_at), &actor_c),
        );
        let results = [r1, r2];
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "round {round}: one save wins"
        );
        assert!(
            results
                .iter()
                .any(|r| matches!(r, Err(EmberTroveError::PreconditionFailed(_)))),
            "round {round}: the other is told it is stale"
        );
        let history = brief_history(&pool, node).await;
        assert_eq!(history.len(), 1, "round {round}: one History entry");
        assert_eq!(history[0]["pitch"], "first");
    }
}

/// A Brief on a node that is gone is a 404, not a foreign-key 500.
#[sqlx::test(migrations = "../migrations")]
async fn a_brief_for_a_node_that_is_gone_is_not_found(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    let repo = PgBriefRepo::new(pool.clone());
    let gone = common::id::NodeId(uuid::Uuid::new_v4());
    let err = repo
        .save(gone, &brief_fields("x"), None, &brief_actor("owner-a"))
        .await
        .unwrap_err();
    assert!(matches!(err, EmberTroveError::NotFound(_)), "{err:?}");
    let err = repo
        .delete(gone, None, &brief_actor("owner-a"))
        .await
        .unwrap_err();
    assert!(matches!(err, EmberTroveError::NotFound(_)), "{err:?}");
}

/// The column refuses a NULL point: one would fail every read of the row.
#[sqlx::test(migrations = "../migrations")]
async fn a_brief_point_cannot_be_null(pool: PgPool) {
    let node = create_node(&pool, "owner-a", "Null point").await.id;
    let bad = sqlx::query(
        "INSERT INTO project_briefs (node_id, pitch, points, author_id)
         VALUES ($1, 'p', ARRAY['a', NULL]::text[], 'owner-a')",
    )
    .bind(node.0)
    .execute(&pool)
    .await;
    assert!(bad.is_err());
}

/// A backup carries Briefs and restore brings them back, skipping one whose
/// node isn't in the archive (#282).
#[sqlx::test(migrations = "../migrations")]
async fn briefs_survive_a_backup_round_trip(pool: PgPool) {
    use super::brief::{BriefRepo, PgBriefRepo};
    use common::backup::BackupData;
    let repo = PgBriefRepo::new(pool.clone());
    let node = create_node(&pool, "owner-a", "Backed up brief").await;
    let (brief, _) = repo
        .save(
            node.id,
            &brief_fields("kept"),
            None,
            &brief_actor("owner-a"),
        )
        .await
        .unwrap();
    let mut orphan = brief.clone();
    orphan.node_id = common::id::NodeId(uuid::Uuid::new_v4());
    let data: BackupData = serde_json::from_value(serde_json::json!({
        "nodes": [node], "edges": [], "tags": [], "notes": [], "tasks": [],
        "attachments": [], "briefs": [brief, orphan],
    }))
    .unwrap();
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(repo.list_all().await.unwrap(), vec![brief]);
}

// ── Backups: one snapshot, and everything in it (#281) ───────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn a_backup_reads_every_table_as_of_one_instant(pool: PgPool) {
    // #281: each table was read in its own query, so a node and its task
    // created between two reads left a task in the archive without its
    // node, and restoring that archive failed on the foreign key.
    let before = create_node(&pool, "alice", "there before the backup").await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    // The first query takes the snapshot.
    super::tag::list_all_on(&mut *tx).await.expect("first read");

    // Meanwhile, committed on another connection.
    sqlx::query(
        "INSERT INTO project_briefs (node_id, pitch, points, author_id)
         VALUES ($1, 'stated mid-backup', '{}', 'alice')",
    )
    .bind(before.id.0)
    .execute(&pool)
    .await
    .expect("a late brief");
    sqlx::query("INSERT INTO project_focus (subject_id, node_id) VALUES ('alice', $1)")
        .bind(before.id.0)
        .execute(&pool)
        .await
        .expect("a late focus entry");
    let late = create_node(&pool, "alice", "created mid-backup").await;
    raw_task(&pool, "alice", late.id.0, "its task").await;
    raw_task(&pool, "alice", before.id.0, "a late task on the old node").await;

    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    let nodes: Vec<uuid::Uuid> = data.nodes.iter().map(|n| n.id.0).collect();
    assert_eq!(nodes, [before.id.0], "the late node is not in the snapshot");
    assert!(
        data.tasks.is_empty(),
        "nor is any task written after it began: {:?}",
        data.tasks
    );

    // A Brief written after the snapshot began is not in it either (#282):
    // Briefs are read inside the same transaction as their nodes.
    assert!(data.briefs.is_empty(), "no Brief existed at the snapshot");
    // Nor a Focus entry: present as a list (format 8), and empty.
    assert_eq!(data.focus, Some(Vec::new()));

    // Read-only: a backup can't change anything, even by mistake.
    let write = sqlx::query("DELETE FROM nodes").execute(&mut *tx).await;
    assert!(write.is_err(), "the snapshot transaction refuses writes");
    drop(tx);
    assert_eq!(scalar(&pool, "SELECT count(*) FROM nodes").await, 2);
}

#[sqlx::test(migrations = "../migrations")]
async fn a_restore_replaces_the_people_registry(pool: PgPool) {
    use super::person::{PersonRepo, PgPersonRepo};
    // #281: people are held by their owner, not by a node, so deleting the
    // nodes never reached them and the live registry survived a restore.
    let people = PgPersonRepo::new(pool.clone());
    let kept = people
        .create("alice", &person("In The Backup", None))
        .await
        .expect("kept");
    create_node(&pool, "alice", "people restore host").await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);

    people
        .create("alice", &person("Added After The Backup", None))
        .await
        .expect("later");
    people
        .create("bob", &person("Someone Else's, Also Later", None))
        .await
        .expect("bob's");

    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");

    let ids: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM people")
        .fetch_all(&pool)
        .await
        .expect("people");
    assert_eq!(ids, [kept.id.0], "only the archive's people remain");
}

/// One row in each table a backup didn't carry before format 5. Returns
/// the ids of the signed webhook, the unsigned one and the task whose
/// editor has a saved height.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn seed_account_settings(pool: &PgPool, node: uuid::Uuid) -> [uuid::Uuid; 3] {
    sqlx::query(
        "INSERT INTO node_templates (name, node_type, body, is_default, created_by)
         VALUES ('Meeting', 'article', '## Agenda', TRUE, 'alice')",
    )
    .execute(pool)
    .await
    .expect("template");
    sqlx::query(
        "INSERT INTO search_presets (owner_id, name, query, fuzzy) VALUES ('alice', 'Open', 'todo', TRUE)",
    )
    .execute(pool)
    .await
    .expect("preset");
    let task = raw_task(pool, "alice", node, "water the plants").await;
    sqlx::query(
        "INSERT INTO editor_prefs (owner_id, entity_kind, entity_id, height, collapsed)
         VALUES ('alice', 'task', $1, 320, FALSE)",
    )
    .bind(task)
    .execute(pool)
    .await
    .expect("pref");
    let signed: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO webhooks (owner_id, url, secret, is_active)
         VALUES ('alice', 'https://example.com/signed', 'the-signing-secret', TRUE) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("signed webhook");
    let unsigned: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO webhooks (owner_id, url, is_active)
         VALUES ('bob', 'https://example.com/unsigned', TRUE) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("unsigned webhook");
    [signed, unsigned, task]
}

#[sqlx::test(migrations = "../migrations")]
async fn a_backup_and_restore_carry_what_an_account_keeps_outside_its_nodes(pool: PgPool) {
    // #281: templates, saved searches, editor prefs and webhooks were not
    // in an archive, so a restore onto an empty database lost them.
    let host = create_node(&pool, "alice", "settings host").await;
    let [signed, unsigned, task] = seed_account_settings(&pool, host.id.0).await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);

    // SECURITY: neither a signing secret nor a webhook's address reaches
    // an archive (an address can be a credential; owner decision,
    // 2026-11-10).
    let json = serde_json::to_string(&data).expect("serialises");
    assert!(
        !json.contains("the-signing-secret"),
        "no secret in data.json"
    );
    assert!(!json.contains("example.com"), "no address in data.json");
    assert_eq!(data.webhooks_switched_off(), 2);

    // The live database moves on, then the archive is restored. The signed
    // webhook is deleted; the unsigned one stays, and its address changes.
    sqlx::query("DELETE FROM webhooks WHERE id = $1")
        .bind(signed)
        .execute(&pool)
        .await
        .expect("delete the signed webhook");
    for sql in [
        "DELETE FROM node_templates",
        "DELETE FROM editor_prefs",
        "UPDATE webhooks SET url = 'https://example.com/moved', secret = 'added-later',
                             is_active = FALSE",
        "INSERT INTO search_presets (owner_id, name) VALUES ('alice', 'Made after the backup')",
    ] {
        sqlx::query(sql).execute(&pool).await.expect("live change");
    }
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");

    let template: (String, String, bool, String) =
        sqlx::query_as("SELECT name, body, is_default, created_by FROM node_templates")
            .fetch_one(&pool)
            .await
            .expect("one template");
    assert_eq!(
        template,
        ("Meeting".into(), "## Agenda".into(), true, "alice".into())
    );
    let presets: Vec<(String, String, bool)> =
        sqlx::query_as("SELECT name, query, fuzzy FROM search_presets")
            .fetch_all(&pool)
            .await
            .expect("presets");
    assert_eq!(
        presets,
        [("Open".into(), "todo".into(), true)],
        "the archive's presets, and not the one made after it"
    );
    let pref: (String, uuid::Uuid, Option<i32>) =
        sqlx::query_as("SELECT owner_id, entity_id, height FROM editor_prefs")
            .fetch_one(&pool)
            .await
            .expect("one pref");
    assert_eq!(pref, ("alice".into(), task, Some(320)));

    let hook = |id: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, String, Option<String>, bool)>(
                "SELECT owner_id, url, secret, is_active FROM webhooks WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("webhook")
        }
    };
    // A webhook that is gone comes back with no address and no secret,
    // switched off.
    assert_eq!(
        hook(signed).await,
        (
            "alice".into(),
            common::backup::WEBHOOK_URL_NOT_IN_BACKUP.into(),
            None,
            false
        )
    );
    // One that is still here keeps its own address and secret, and is as
    // active as the archive says.
    assert_eq!(
        hook(unsigned).await,
        (
            "bob".into(),
            "https://example.com/moved".into(),
            Some("added-later".into()),
            true
        )
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn a_restore_never_gives_a_webhook_another_accounts_address(pool: PgPool) {
    // SECURITY: the live address and secret are kept by id *and* owner. An
    // archive that names a live webhook's id under another account (a
    // crafted or mixed-up archive) gets the placeholder, not the address.
    let host = create_node(&pool, "alice", "settings host").await;
    let [signed, ..] = seed_account_settings(&pool, host.id.0).await;
    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    for w in data.webhooks.iter_mut().flatten() {
        if w.id.0 == signed {
            w.owner_id = "mallory".into();
        }
    }
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");
    let row: (String, String, Option<String>, bool) =
        sqlx::query_as("SELECT owner_id, url, secret, is_active FROM webhooks WHERE id = $1")
            .bind(signed)
            .fetch_one(&pool)
            .await
            .expect("webhook");
    assert_eq!(
        row,
        (
            "mallory".into(),
            common::backup::WEBHOOK_URL_NOT_IN_BACKUP.into(),
            None,
            false
        )
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn an_older_archive_leaves_what_it_never_carried(pool: PgPool) {
    use common::backup::BackupData;
    // A format-3 or -4 archive has no templates, presets, prefs or webhooks.
    // Restoring one must not empty the live ones, signing secrets included.
    let host = create_node(&pool, "alice", "older archive host").await;
    let [signed, ..] = seed_account_settings(&pool, host.id.0).await;
    let data = BackupData {
        nodes: PgNodeRepo::new(pool.clone())
            .list_all()
            .await
            .expect("nodes"),
        ..BackupData::default()
    };

    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");

    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM node_templates").await,
        1
    );
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM search_presets").await,
        1
    );
    assert_eq!(scalar(&pool, "SELECT count(*) FROM webhooks").await, 2);
    let secret: Option<String> = sqlx::query_scalar("SELECT secret FROM webhooks WHERE id = $1")
        .bind(signed)
        .fetch_one(&pool)
        .await
        .expect("webhook");
    assert_eq!(secret.as_deref(), Some("the-signing-secret"));
}

// ── Removed admin roles (migration 047) ──────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn a_demotion_is_recorded_moves_forward_and_is_swept(pool: PgPool) {
    use super::account::{AccountRepo, PgAccountRepo};
    let repo = PgAccountRepo::new(pool.clone());
    assert!(repo.demotions().await.unwrap().is_empty());

    let now = Timestamp::now().unix_seconds();
    let first = repo.record_demotion("sub-a").await.unwrap();
    // Whole seconds, never earlier than the moment itself: a token issued
    // in the same second must still count as older.
    assert!((now..=now + 2).contains(&first), "{first} vs {now}");
    assert_eq!(
        repo.demotions().await.unwrap(),
        std::collections::HashMap::from([("sub-a".to_string(), first)])
    );

    // Demoted again later: the time moves forward, the row stays one.
    sqlx::query("UPDATE admin_demotions SET demoted_at = now() - interval '2 days'")
        .execute(&pool)
        .await
        .unwrap();
    let old = repo.demotions().await.unwrap()["sub-a"];
    let again = repo.record_demotion("sub-a").await.unwrap();
    assert!(again > old);
    assert_eq!(repo.demotions().await.unwrap().len(), 1);

    // The sweep drops only rows no live token can predate.
    repo.record_demotion("sub-b").await.unwrap();
    sqlx::query(
        "UPDATE admin_demotions SET demoted_at = now() - interval '2 days'
         WHERE subject_id = 'sub-a'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let cutoff = Timestamp::now() - Duration::days(1);
    assert_eq!(repo.purge_demotions_before(cutoff).await.unwrap(), 1);
    assert_eq!(
        repo.demotions()
            .await
            .unwrap()
            .into_keys()
            .collect::<Vec<_>>(),
        ["sub-b"]
    );
}

// ── The delete confirmation's counts (#281, owner decision) ──────────────────

/// S5d (2026-12-05): the preview's other warning counts the task
/// dependencies the delete drops for a task that stays: a task still to
/// do on another node, waiting for a live task on the doomed one. Per
/// reader (§14): a waiting task the reader isn't shown is never counted.
#[allow(clippy::expect_used)]
#[sqlx::test(migrations = "../migrations")]
async fn a_deletion_preview_counts_the_tasks_elsewhere_that_wait_for_its_tasks(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let doomed = insert_raw_node(&pool, "alice", "project", "doomed", "").await;
    let mine = insert_raw_node(&pool, "alice", "project", "mine", "").await;
    let bobs = insert_raw_node(&pool, "bob", "project", "bob's hidden", "").await;
    let shared = insert_raw_node(&pool, "bob", "project", "bob's shared", "").await;
    grant(&pool, Nid(shared), "alice", "viewer").await;
    let task = |node: uuid::Uuid, title: &'static str, status: &'static str, trashed: bool| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, uuid::Uuid>(
                "INSERT INTO node_tasks (node_id, owner_id, title, status, deleted_at) \
                 VALUES ($1, 'alice', $2, $3::task_status, \
                         CASE WHEN $4 THEN now() ELSE NULL END) RETURNING id",
            )
            .bind(node)
            .bind(title)
            .bind(status)
            .bind(trashed)
            .fetch_one(&pool)
            .await
            .expect("task")
        }
    };
    let waits = |task: uuid::Uuid, on: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES ($1, $2)")
                .bind(task)
                .bind(on)
                .execute(&pool)
                .await
                .expect("dependency");
        }
    };
    let here = task(doomed, "here", "open", false).await;
    let here_trashed = task(doomed, "here, trashed", "open", true).await;
    // Counted: an open and a waiting task of mine, and one on bob's
    // shared node (alice is shown it).
    waits(task(mine, "open", "open", false).await, here).await;
    waits(task(mine, "waiting", "waiting", false).await, here).await;
    waits(task(shared, "shared", "open", false).await, here).await;
    // Not counted: bob's hidden node (to alice), done or cancelled tasks,
    // a waiting task in the trash, a link to a trashed task here, and a
    // link inside the doomed node.
    waits(task(bobs, "hidden", "open", false).await, here).await;
    waits(task(mine, "done", "done", false).await, here).await;
    waits(task(mine, "cancelled", "cancelled", false).await, here).await;
    waits(task(mine, "trashed", "open", true).await, here).await;
    waits(task(mine, "on trashed", "open", false).await, here_trashed).await;
    waits(task(doomed, "inside", "open", false).await, here).await;
    // What a task here waits for is deleted with it: not counted.
    waits(here, task(mine, "prerequisite", "open", false).await).await;

    let ids = [Nid(doomed)];
    let waited = |viewer: Option<&'static str>| {
        let repo = &repo;
        async move {
            repo.deletion_preview(&ids, "alice", viewer)
                .await
                .expect("preview")
                .waited_on
        }
    };
    assert_eq!(waited(Some("alice")).await, 3);
    // Bob is shown his two nodes' tasks only, not alice's.
    assert_eq!(waited(Some("bob")).await, 2);
    // An admin reads every node.
    assert_eq!(waited(None).await, 4);
    // Deleting the waiting node as well leaves nothing behind.
    let both = [Nid(doomed), Nid(mine)];
    let left = repo
        .deletion_preview(&both, "alice", Some("alice"))
        .await
        .expect("preview")
        .waited_on;
    assert_eq!(left, 1, "only bob's shared task stays");
}

#[sqlx::test(migrations = "../migrations")]
async fn a_deletion_preview_counts_what_the_delete_destroys(pool: PgPool) {
    use common::node::NodeDeletionPreview;
    let repo = PgNodeRepo::new(pool.clone());
    let doomed = create_node(&pool, "alice", "preview doomed").await.id;
    let spared = create_node(&pool, "alice", "preview spared").await.id;
    let (d, s) = (doomed.0, spared.0);
    for q in [
        // On the doomed node: 3 live tasks (1 is bob's) and 1 in the trash;
        // 3 live notes (2 are bob's) and 1 in the trash; 2 files.
        format!(
            "INSERT INTO node_tasks (node_id, owner_id, title, deleted_at) VALUES
            ('{d}', 'alice', 'a1', NULL), ('{d}', 'alice', 'a2', NULL),
            ('{d}', 'bob', 'b1', NULL), ('{d}', 'bob', 'trashed', now()),
            ('{s}', 'bob', 'elsewhere', NULL)"
        ),
        format!(
            "INSERT INTO node_notes (node_id, owner_id, body, deleted_at) VALUES
            ('{d}', 'alice', 'a', NULL), ('{d}', 'bob', 'b1', NULL),
            ('{d}', 'bob', 'b2', NULL), ('{d}', 'bob', 'trashed', now()),
            ('{s}', 'alice', 'elsewhere', NULL)"
        ),
        format!(
            "INSERT INTO attachments (node_id, filename, s3_key) VALUES
            ('{d}', 'one.pdf', '{d}/1/one.pdf'), ('{d}', 'two.pdf', '{d}/2/two.pdf'),
            ('{s}', 'kept.pdf', '{s}/3/kept.pdf')"
        ),
        // Events (S11a): two on the doomed node, one on the spared one
        // and one on no node.
        format!(
            "INSERT INTO events (owner_id, node_id, title, on_day) VALUES
            ('alice', '{d}', 'goes', '2026-12-01'), ('bob', '{d}', 'goes too', '2026-12-01'),
            ('alice', '{s}', 'stays', '2026-12-01'), ('alice', NULL, 'private', '2026-12-01')"
        ),
        // A Brief on each (#282): the doomed node's goes with it.
        format!(
            "INSERT INTO project_briefs (node_id, pitch, points, author_id) VALUES
            ('{d}', 'doomed', '{{}}', 'alice'), ('{s}', 'spared', '{{}}', 'alice')"
        ),
    ] {
        sqlx::query(&q).execute(&pool).await.expect("seed");
    }

    let preview = repo
        .deletion_preview(&[doomed], "alice", Some("alice"))
        .await
        .expect("preview");
    assert_eq!(
        preview,
        NodeDeletionPreview {
            nodes: 1,
            tasks: 3,
            others_tasks: 1,
            notes: 3,
            others_notes: 2,
            files: 2,
            briefs: 1,
            events: 2,
            // Nothing uses it as a source (see the warning's own test).
            still_used_by: 0,
            // No task waits for one of these (its own test below).
            waited_on: 0,
        }
    );
    // "Other people" is relative to who asks.
    let as_bob = repo
        .deletion_preview(&[doomed], "bob", Some("bob"))
        .await
        .expect("as bob");
    assert_eq!((as_bob.others_tasks, as_bob.others_notes), (2, 1));
    // A node that doesn't exist adds nothing, and is not counted as a node.
    let with_missing = repo
        .deletion_preview(
            &[doomed, common::id::NodeId(uuid::Uuid::new_v4())],
            "alice",
            Some("alice"),
        )
        .await
        .expect("with a missing node");
    assert_eq!(with_missing, preview);

    // The counts are the rows the delete removes: every live task, note
    // and file on the node goes, and nothing anywhere else does.
    let live = |table: &'static str, node: uuid::Uuid| {
        let pool = pool.clone();
        async move {
            let trash = if table == "attachments" {
                ""
            } else {
                " AND deleted_at IS NULL"
            };
            sqlx::query_scalar::<_, i64>(&format!(
                "SELECT COUNT(*) FROM {table} WHERE node_id = $1{trash}"
            ))
            .bind(node)
            .fetch_one(&pool)
            .await
            .expect("count")
        }
    };
    assert_eq!(live("node_tasks", d).await, 3);
    repo.delete(doomed).await.expect("delete");
    for table in ["node_tasks", "node_notes", "attachments"] {
        assert_eq!(live(table, d).await, 0, "{table} on the deleted node");
        assert_eq!(live(table, s).await, 1, "{table} on the other node");
    }
    let briefs: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT node_id FROM project_briefs")
        .fetch_all(&pool)
        .await
        .expect("briefs");
    assert_eq!(briefs, [s], "the deleted node's Brief went with it");
}

// ── Reorder follows the edit rule (#281, 2.5) ────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn reorder_reaches_tasks_the_caller_may_edit_and_no_others(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let shared = create_node(&pool, "alice", "reorder shared").await.id;
    let private = create_node(&pool, "alice", "reorder private").await.id;
    // The creator's Owner grant: owning a task on a node is not enough.
    own(&pool, private, "alice").await;
    for q in [format!(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) VALUES
            ('{0}', 'bob', 'editor', 'alice'), ('{0}', 'carol', 'viewer', 'alice')",
        shared.0
    )] {
        sqlx::query(&q).execute(&pool).await.expect("seed");
    }
    let on = |node: common::id::NodeId, owner: &'static str, title: &'static str| {
        let tasks = PgTaskRepo::new(pool.clone());
        async move {
            tasks
                .create(node, owner, task_req(title))
                .await
                .expect("task")
                .id
        }
    };
    let alice_shared = on(shared, "alice", "alice's on the shared node").await;
    let alice_private = on(private, "alice", "alice's on her private node").await;
    let order_of = |id: common::id::TaskId| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i32>("SELECT sort_order FROM node_tasks WHERE id = $1")
                .bind(id.0)
                .fetch_one(&pool)
                .await
                .expect("order")
        }
    };
    let both = [(alice_shared, 7), (alice_private, 7)];

    // A viewer of the node moves nothing.
    tasks.reorder(&both, Some("carol")).await.expect("carol");
    assert_eq!(order_of(alice_shared).await, 0);
    // An editor of the node moves the task there (they can already edit
    // it), and nothing on a node they can't see.
    tasks.reorder(&both, Some("bob")).await.expect("bob");
    assert_eq!(order_of(alice_shared).await, 7);
    assert_eq!(order_of(alice_private).await, 0);
    // The owner moves their own; an admin (`None`) moves any.
    tasks
        .reorder(&[(alice_private, 3)], Some("alice"))
        .await
        .expect("alice");
    assert_eq!(order_of(alice_private).await, 3);
    tasks
        .reorder(&[(alice_private, 9)], None)
        .await
        .expect("admin");
    assert_eq!(order_of(alice_private).await, 9);
}

// ── A node's link count is of the links its reader can see ───────────────────

/// SECURITY (ONTOLOGY §14, "never show a count of hidden items"): the node
/// list's link count used to count every link. An editor of a shared node
/// could write `[[A guessed title]]` into it and watch the count: it rose
/// exactly when the owner had a node with that title.
#[sqlx::test(migrations = "../migrations")]
async fn the_node_lists_link_count_leaves_out_links_to_hidden_nodes(pool: PgPool) {
    let edges = PgEdgeRepo::new(pool.clone());
    let shared = create_node(&pool, "owner-a", "count shared").await;
    let also_shared = create_node(&pool, "owner-a", "count also shared").await;
    let private = create_node(&pool, "owner-a", "count private").await;
    let incoming = create_node(&pool, "owner-a", "count private source").await;
    share(&pool, shared.id.0, "owner-b").await;
    share(&pool, also_shared.id.0, "owner-b").await;
    // Out to a node B can see and to one B can't, and one in from a node B
    // can't see.
    edges
        .sync_wikilinks(shared.id, &[also_shared.id, private.id])
        .await
        .expect("out");
    edges
        .sync_wikilinks(incoming.id, &[shared.id])
        .await
        .expect("in");

    let count_for = |subject: Option<&'static str>| {
        let nodes = PgNodeRepo::new(pool.clone());
        async move {
            let (rows, _) = nodes
                .list(common::node::NodeListParams {
                    node_type: None,
                    status: None,
                    project_status: None,
                    project_state: None,
                    exclude_closed: false,
                    tag_id: None,
                    owner_id: None,
                    subject_id: subject.map(str::to_string),
                    page: None,
                    per_page: None,
                    include_archived: true,
                    sort: Default::default(),
                })
                .await
                .expect("list");
            rows.into_iter()
                .map(|n| (n.title, n.edge_count))
                .collect::<std::collections::HashMap<_, _>>()
        }
    };
    // The owner, and an admin, see all three.
    assert_eq!(count_for(Some("owner-a")).await["count shared"], 3);
    assert_eq!(count_for(None).await["count shared"], 3);
    // B sees the one link whose other end B can see.
    let b = count_for(Some("owner-b")).await;
    assert_eq!(b["count shared"], 1);
    assert_eq!(b["count also shared"], 1);
    assert!(!b.contains_key("count private"));
}

// ── One visibility rule for the big lists (#281, 3.2) ────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn the_node_list_the_title_list_and_the_graph_agree_on_who_sees_what(pool: PgPool) {
    // The node list, the title list and the graph each spelled "visible to
    // the caller" their own way; they share `visible_among_many` now.
    let nodes = PgNodeRepo::new(pool.clone());
    let graph = PgGraphRepo::new(pool.clone());
    let own = create_node(&pool, "alice", "vis own").await.id;
    let shared = create_node(&pool, "bob", "vis shared with alice").await.id;
    let foreign = create_node(&pool, "bob", "vis bob's alone").await.id;
    // Two grants on one node for the same person must not list it twice
    // (the old title query needed DISTINCT for this).
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) VALUES
         ($1, 'alice', 'owner', 'alice'), ($2, 'alice', 'viewer', 'bob'),
         ($2, 'alice', 'editor', 'bob'), ($2, 'bob', 'owner', 'bob'), ($3, 'bob', 'owner', 'bob')
         ON CONFLICT DO NOTHING",
    )
    .bind(own.0)
    .bind(shared.0)
    .bind(foreign.0)
    .execute(&pool)
    .await
    .expect("grants");

    let listed = |subject: Option<&'static str>| {
        let nodes = PgNodeRepo::new(pool.clone());
        async move {
            let (rows, total) = nodes
                .list(common::node::NodeListParams {
                    node_type: None,
                    status: None,
                    project_status: None,
                    project_state: None,
                    exclude_closed: false,
                    tag_id: None,
                    owner_id: None,
                    subject_id: subject.map(str::to_string),
                    page: None,
                    per_page: None,
                    include_archived: true,
                    sort: Default::default(),
                })
                .await
                .expect("list");
            assert_eq!(rows.len() as u64, total, "the count follows the same rule");
            let mut ids: Vec<_> = rows.into_iter().map(|n| n.id).collect();
            ids.sort_by_key(|id| id.0);
            ids
        }
    };
    let sorted = |mut ids: Vec<common::id::NodeId>| {
        ids.sort_by_key(|id| id.0);
        ids
    };

    for (subject, expected) in [
        (Some("alice"), sorted(vec![own, shared])),
        (Some("bob"), sorted(vec![shared, foreign])),
        (Some("carol"), vec![]),
        // An admin's scope is `None`: everything.
        (None, sorted(vec![own, shared, foreign])),
    ] {
        assert_eq!(listed(subject).await, expected, "node list as {subject:?}");
        let titles = nodes.list_titles(subject).await.expect("titles");
        assert_eq!(
            sorted(titles.iter().map(|t| t.id).collect()),
            expected,
            "title list as {subject:?}"
        );
        let on_graph = graph.list_nodes(subject).await.expect("graph");
        assert_eq!(
            sorted(on_graph.iter().map(|n| n.id).collect()),
            expected,
            "graph as {subject:?}"
        );
    }
}

// ── GET /permissions filters in SQL (#259) ───────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn the_permission_list_is_the_callers_grants_and_those_on_nodes_they_own(pool: PgPool) {
    use super::permission::{PermissionRepo, PgPermissionRepo};
    let perms = PgPermissionRepo::new(pool.clone());
    let a1 = create_node(&pool, "alice", "perm a1").await.id;
    let a2 = create_node(&pool, "alice", "perm a2").await.id;
    let b1 = create_node(&pool, "bob", "perm b1").await.id;
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) VALUES
         ($1, 'alice', 'owner', 'alice'), ($1, 'bob', 'editor', 'alice'), ($1, 'carol', 'viewer', 'alice'),
         ($2, 'alice', 'owner', 'alice'),
         ($3, 'bob', 'owner', 'bob'), ($3, 'alice', 'viewer', 'bob'), ($3, 'carol', 'viewer', 'alice')
         ON CONFLICT DO NOTHING",
    )
    .bind(a1.0)
    .bind(a2.0)
    .bind(b1.0)
    .execute(&pool)
    .await
    .expect("grants");

    let seen = |node: Option<common::id::NodeId>, subject: Option<&'static str>| {
        let perms = PgPermissionRepo::new(pool.clone());
        async move {
            let mut rows: Vec<(uuid::Uuid, String)> = perms
                .list_visible(node, subject)
                .await
                .expect("list")
                .into_iter()
                .map(|p| (p.node_id.0, p.subject_id))
                .collect();
            rows.sort();
            rows
        }
    };
    let rows = |mut v: Vec<(uuid::Uuid, &str)>| {
        v.sort();
        v.into_iter()
            .map(|(n, s)| (n, s.to_string()))
            .collect::<Vec<_>>()
    };

    // Alice owns a1 and a2: every grant there, plus her own grant on b1.
    // Having granted carol's row on b1 shows her nothing more.
    assert_eq!(
        seen(None, Some("alice")).await,
        rows(vec![
            (a1.0, "alice"),
            (a1.0, "bob"),
            (a1.0, "carol"),
            (a2.0, "alice"),
            (b1.0, "alice"),
        ])
    );
    // Bob edits a1 (his own row only) and owns b1 (every row there).
    assert_eq!(
        seen(None, Some("bob")).await,
        rows(vec![
            (a1.0, "bob"),
            (b1.0, "alice"),
            (b1.0, "bob"),
            (b1.0, "carol"),
        ])
    );
    // Carol owns nothing: her own rows.
    assert_eq!(
        seen(None, Some("carol")).await,
        rows(vec![(a1.0, "carol"), (b1.0, "carol")])
    );
    // One node only.
    assert_eq!(seen(Some(a1), Some("bob")).await, rows(vec![(a1.0, "bob")]));
    assert_eq!(seen(Some(a2), Some("bob")).await, rows(vec![]));
    // An admin (`None`): everything, and it equals the unfiltered list.
    assert_eq!(seen(None, None).await.len(), 7);
    assert_eq!(
        seen(None, None).await.len(),
        perms.list_all(None).await.expect("all").len()
    );
}

// ── The node list sorts and pages on the server (#257) ───────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn the_node_list_sorts_filters_by_type_and_pages_without_gaps(pool: PgPool) {
    use common::node::{NodeListParams, NodeSort};
    // Titles out of order, two kinds, one pinned, and two rows with the
    // same `updated_at` (the id must break the tie the same way on every
    // page).
    for (kind, title) in [
        ("article", "delta"),
        ("article", "Alpha"),
        ("project", "charlie"),
        ("article", "Bravo"),
        ("article", "echo"),
    ] {
        insert_raw_node(&pool, "alice", kind, title, "").await;
    }
    sqlx::query("UPDATE nodes SET pinned = true WHERE title = 'echo'")
        .execute(&pool)
        .await
        .expect("pin");
    // The `touch_updated_at` trigger would overwrite the stamp: switch it
    // off for this statement, as a backfill does.
    let mut tx = pool.begin().await.expect("tx");
    sqlx::query("SET LOCAL ember.keep_updated_at = 'on'")
        .execute(&mut *tx)
        .await
        .expect("keep");
    sqlx::query(
        "UPDATE nodes SET updated_at = '2001-01-01T00:00:00Z' WHERE title IN ('Alpha', 'Bravo')",
    )
    .execute(&mut *tx)
    .await
    .expect("tie");
    tx.commit().await.expect("commit");

    let page = |sort: NodeSort, node_type: Option<NodeType>, page: u32, per_page: u32| {
        let repo = PgNodeRepo::new(pool.clone());
        async move {
            let (rows, total) = repo
                .list(NodeListParams {
                    node_type,
                    status: None,
                    project_status: None,
                    project_state: None,
                    exclude_closed: false,
                    tag_id: None,
                    owner_id: Some("alice".into()),
                    subject_id: None,
                    page: Some(page),
                    per_page: Some(per_page),
                    include_archived: true,
                    sort,
                })
                .await
                .expect("list");
            (rows.into_iter().map(|n| n.title).collect::<Vec<_>>(), total)
        }
    };

    // By title, ignoring case; the pinned node first whatever the order.
    let (titles, total) = page(NodeSort::TitleAsc, None, 1, 50).await;
    assert_eq!(titles, ["echo", "Alpha", "Bravo", "charlie", "delta"]);
    assert_eq!(total, 5);
    let (titles, _) = page(NodeSort::TitleDesc, None, 1, 50).await;
    assert_eq!(titles, ["echo", "delta", "charlie", "Bravo", "Alpha"]);

    // The type filter is applied before paging: the count and the page are
    // of Articles only (the browser used to filter one page of everything).
    let (titles, total) = page(NodeSort::TitleAsc, Some(NodeType::Article), 1, 2).await;
    assert_eq!(titles, ["echo", "Alpha"]);
    assert_eq!(total, 4);
    let (titles, _) = page(NodeSort::TitleAsc, Some(NodeType::Article), 2, 2).await;
    assert_eq!(titles, ["Bravo", "delta"]);

    // Paging through a tie neither repeats nor skips a row, in both orders.
    for sort in [NodeSort::ModifiedAsc, NodeSort::ModifiedDesc] {
        let mut seen = Vec::new();
        for p in 1..=5 {
            seen.extend(page(sort, None, p, 1).await.0);
        }
        let whole = page(sort, None, 1, 50).await.0;
        assert_eq!(seen, whole, "{sort:?} page by page");
        let mut unique = seen.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 5, "{sort:?}: every row once");
    }
    // Oldest first puts the two tied rows right after the pinned one.
    let oldest = page(NodeSort::ModifiedAsc, None, 1, 50).await.0;
    assert_eq!(oldest[0], "echo");
    let mut tied = oldest[1..3].to_vec();
    tied.sort();
    assert_eq!(tied, ["Alpha", "Bravo"]);
}

// ── Focus (#282, proposal B) ─────────────────────────────────────────────────

use super::project_focus::{FocusRepo, PgFocusRepo};
use common::project_focus::WhyChange;

/// Set the why-line to `text`.
fn why(text: &str) -> WhyChange {
    WhyChange::Set(Some(text.to_string()))
}

/// A Project owned by `owner`, with their Owner grant.
async fn focus_project(pool: &PgPool, owner: &str, title: &str) -> common::id::NodeId {
    let id = common::id::NodeId(insert_raw_node(pool, owner, "project", title, "").await);
    own(pool, id, owner).await;
    id
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn focus_titles(repo: &PgFocusRepo, subject: &str, sees_all: bool) -> Vec<String> {
    repo.list(subject, sees_all)
        .await
        .expect("focus list")
        .into_iter()
        .map(|f| f.node.title)
        .collect()
}

/// A reorder names the entries the list shows. One it doesn't show (an
/// archived project) must keep its place among them: numbering only the
/// named ones from 0 dropped them on top of it, so it came back somewhere
/// else in the order.
#[sqlx::test(migrations = "../migrations")]
async fn a_reorder_keeps_the_place_of_an_entry_the_list_hides(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let a = focus_project(&pool, "alice", "alpha").await;
    let b = focus_project(&pool, "alice", "bravo").await;
    let hidden = focus_project(&pool, "alice", "hidden").await;
    let c = focus_project(&pool, "alice", "charlie").await;
    for node in [a, b, hidden, c] {
        repo.put("alice", node, &WhyChange::Keep).await.unwrap();
    }
    let archive = |status: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE nodes SET status = $2::node_status WHERE id = $1")
                .bind(hidden.0)
                .bind(status)
                .execute(&pool)
                .await
                .expect("status");
        }
    };
    archive("archived").await;
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["alpha", "bravo", "charlie"]
    );

    // The page sends what it shows: three of the four.
    repo.reorder("alice", &[c, a, b]).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "alpha", "bravo"]
    );
    // Back from the archive, it is third, where it was.
    archive("draft").await;
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "alpha", "hidden", "bravo"]
    );

    // An id named twice counts once (its first mention), an id that is not
    // in her Focus is skipped, and the entries left out stay put.
    let stranger = common::id::NodeId(uuid::Uuid::new_v4());
    repo.reorder("alice", &[b, stranger, b, c]).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["bravo", "alpha", "hidden", "charlie"]
    );
    // Positions are 0 upwards with no two alike.
    let positions: Vec<i32> = sqlx::query_scalar(
        "SELECT position FROM project_focus WHERE subject_id = 'alice' ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .expect("positions");
    assert_eq!(positions, [0, 1, 2, 3]);
}

/// A why-line is changed only on an entry that is there. Saving one from a
/// page that is out of date must not put a removed project back in Focus.
#[sqlx::test(migrations = "../migrations")]
async fn a_why_line_is_set_only_on_an_entry_that_is_there(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let project = focus_project(&pool, "alice", "alpha").await;
    let count = || {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_focus")
                .fetch_one(&pool)
                .await
                .expect("count")
        }
    };

    let absent = repo.set_why("alice", project, Some("too late")).await;
    assert!(matches!(absent, Err(EmberTroveError::NotFound(_))));
    assert_eq!(count().await, 0, "nothing was added");

    let added = repo.put("alice", project, &WhyChange::Keep).await.unwrap();
    let set = repo
        .set_why("alice", project, Some("Decision Friday"))
        .await
        .unwrap();
    assert_eq!(set.why_now.as_deref(), Some("Decision Friday"));
    assert_eq!(set.added_at, added.added_at, "the age is not reset");
    let cleared = repo.set_why("alice", project, None).await.unwrap();
    assert_eq!(cleared.why_now, None);

    // Another account has no entry for it: not found, and alice's is as it was.
    repo.set_why("alice", project, Some("hers")).await.unwrap();
    let theirs = repo.set_why("bob", project, Some("his")).await;
    assert!(matches!(theirs, Err(EmberTroveError::NotFound(_))));
    let hers = repo
        .get("alice", false, project)
        .await
        .unwrap()
        .expect("entry");
    assert_eq!(hers.why_now.as_deref(), Some("hers"));
    assert_eq!(count().await, 1);
}

#[sqlx::test(migrations = "../migrations")]
async fn a_focus_keeps_its_order_and_a_second_put_keeps_its_place(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let a = focus_project(&pool, "alice", "alpha").await;
    let b = focus_project(&pool, "alice", "bravo").await;
    let c = focus_project(&pool, "alice", "charlie").await;
    for node in [a, b, c] {
        repo.put("alice", node, &WhyChange::Keep).await.unwrap();
    }
    // A new entry goes last.
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["alpha", "bravo", "charlie"]
    );

    repo.reorder("alice", &[c, a, b]).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "alpha", "bravo"]
    );

    // A second put changes the why-line and nothing else: not the place,
    // not the day it entered Focus.
    let before = repo.get("alice", false, a).await.unwrap().expect("entry");
    assert_eq!(before.why_now, None);
    let after = repo.put("alice", a, &why("Blocked on me")).await.unwrap();
    assert_eq!(after.why_now.as_deref(), Some("Blocked on me"));
    assert_eq!(after.added_at, before.added_at);
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "alpha", "bravo"]
    );
    // An add from a page that didn't know it was there keeps the why-line.
    let kept = repo.put("alice", a, &WhyChange::Keep).await.unwrap();
    assert_eq!(kept, after);
    let cleared = repo.put("alice", a, &WhyChange::Set(None)).await.unwrap();
    assert_eq!(cleared.why_now, None);
    assert_eq!(cleared.added_at, before.added_at);

    // Removing is quiet when there is nothing to remove.
    repo.remove("alice", a).await.unwrap();
    repo.remove("alice", a).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "bravo"]
    );
    // And what comes back comes back last, as a fresh entry.
    repo.put("alice", a, &WhyChange::Keep).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "bravo", "alpha"]
    );
    // An empty order changes nothing.
    repo.reorder("alice", &[]).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["charlie", "bravo", "alpha"]
    );
}

/// The list's SQL and `common::project_focus::holds_focus` are one rule:
/// only a Project that is not archived and whose declared state is active
/// shows (S6a). The row of anything else stays (the read is a filter), so
/// an un-archived or un-parked project is back as it was.
#[sqlx::test(migrations = "../migrations")]
async fn the_focus_filter_is_the_shared_rule(pool: PgPool) {
    use common::node::{NodeStatus, NodeType};
    use common::project_focus::holds_focus;
    use common::project_state::ProjectState;
    let repo = PgFocusRepo::new(pool.clone());
    let mut expected = Vec::new();
    let mut all = Vec::new();
    for kind in [
        NodeType::Article,
        NodeType::Project,
        NodeType::Area,
        NodeType::Reference,
    ] {
        // A Project has one of the four states; nothing else has any.
        let states: Vec<Option<ProjectState>> = if kind == NodeType::Project {
            ProjectState::ALL.iter().copied().map(Some).collect()
        } else {
            vec![None]
        };
        for status in [
            NodeStatus::Draft,
            NodeStatus::Published,
            NodeStatus::Archived,
        ] {
            for state in &states {
                let word = state.map_or("stateless", |s| s.as_str());
                let title = format!("{} {} {word}", kind.as_str(), status.as_str());
                let id = insert_raw_node(&pool, "alice", kind.as_str(), &title, "").await;
                sql(
                    &pool,
                    &format!(
                        "UPDATE nodes SET status = '{}' WHERE id = '{id}'",
                        status.as_str()
                    ),
                )
                .await;
                if let Some(state) = state {
                    sql(
                        &pool,
                        &format!(
                            "UPDATE nodes SET project_state = '{}' WHERE id = '{id}'",
                            state.as_str()
                        ),
                    )
                    .await;
                }
                // Raw: the route would refuse most of these.
                sql(
                    &pool,
                    &format!(
                        "INSERT INTO project_focus (subject_id, node_id) VALUES ('alice', '{id}')"
                    ),
                )
                .await;
                all.push(common::id::NodeId(id));
                if holds_focus(&kind, &status, *state) {
                    expected.push(title);
                }
            }
        }
    }
    let entries = i64::try_from(all.len()).expect("a count");
    let mut shown = focus_titles(&repo, "alice", false).await;
    shown.sort();
    expected.sort();
    assert_eq!(shown, expected);
    assert_eq!(shown, ["project draft active", "project published active"]);
    // `get` applies the same filter.
    let mut got = 0;
    for node in &all {
        got += usize::from(repo.get("alice", false, *node).await.unwrap().is_some());
    }
    assert_eq!(got, 2);

    // Archive one, then park it: each time it drops out, its row stays,
    // and it is back as it was.
    let shown_id: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM nodes WHERE title = 'project published active'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let node = common::id::NodeId(shown_id);
    let before = repo
        .get("alice", false, node)
        .await
        .unwrap()
        .expect("shown");
    for (hide, show, what) in [
        ("status = 'archived'", "status = 'published'", "un-archived"),
        (
            "project_state = 'parked'",
            "project_state = 'active'",
            "made active again",
        ),
    ] {
        sql(
            &pool,
            &format!("UPDATE nodes SET {hide} WHERE id = '{shown_id}'"),
        )
        .await;
        assert_eq!(
            focus_titles(&repo, "alice", false).await,
            ["project draft active"],
            "{hide}"
        );
        assert_eq!(repo.get("alice", false, node).await.unwrap(), None);
        assert_eq!(
            scalar(&pool, "SELECT count(*) FROM project_focus").await,
            entries,
            "a read deletes nothing"
        );
        sql(
            &pool,
            &format!("UPDATE nodes SET {show} WHERE id = '{shown_id}'"),
        )
        .await;
        assert_eq!(
            repo.get("alice", false, node).await.unwrap(),
            Some(before.clone()),
            "{what}: back, with the day it entered Focus"
        );
    }
}

/// SECURITY: Focus is private. Each account reads its own entries and its
/// own why-line, on projects it can see now. Nobody reads another's, an
/// admin included; and a project whose share is taken back drops out of
/// the sharee's Focus, title and all.
#[sqlx::test(migrations = "../migrations")]
async fn focus_is_private_and_follows_the_readers_rights(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let plan = focus_project(&pool, "alice", "alice secret plan").await;
    let other = focus_project(&pool, "alice", "alice other").await;
    share(&pool, plan.0, "bob").await;
    repo.put("alice", plan, &why("alice's reason"))
        .await
        .unwrap();
    repo.put("alice", other, &WhyChange::Keep).await.unwrap();
    repo.put("bob", plan, &why("bob's reason")).await.unwrap();

    let whys = |entries: Vec<super::project_focus::FocusedProject>| -> Vec<Option<String>> {
        entries.into_iter().map(|f| f.item.why_now).collect()
    };
    assert_eq!(
        whys(repo.list("alice", false).await.unwrap()),
        [Some("alice's reason".to_string()), None]
    );
    assert_eq!(
        whys(repo.list("bob", false).await.unwrap()),
        [Some("bob's reason".to_string())]
    );

    // Another account, and an admin (who may read every node), have no
    // entries of their own, so they read none: not alice's, not bob's.
    for (subject, sees_all) in [("carol", false), ("root", true)] {
        assert!(
            repo.list(subject, sees_all).await.unwrap().is_empty(),
            "{subject}"
        );
        assert_eq!(repo.get(subject, sees_all, plan).await.unwrap(), None);
        // Nor do their writes reach anyone else's rows.
        repo.remove(subject, plan).await.unwrap();
        repo.reorder(subject, &[other, plan]).await.unwrap();
    }
    assert_eq!(scalar(&pool, "SELECT count(*) FROM project_focus").await, 3);
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["alice secret plan", "alice other"],
        "someone else's reorder moved nothing of alice's"
    );
    // Bob orders his own one entry; alice's two stay where they were.
    repo.reorder("bob", &[other, plan]).await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["alice secret plan", "alice other"]
    );

    // The share is taken back: the project is gone from bob's Focus.
    sql(&pool, "DELETE FROM permissions WHERE subject_id = 'bob'").await;
    assert!(repo.list("bob", false).await.unwrap().is_empty());
    assert_eq!(repo.get("bob", false, plan).await.unwrap(), None);
    // His row is still his (a read deletes nothing); shared again, it shows.
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM project_focus WHERE subject_id = 'bob'"
        )
        .await,
        1
    );
    share(&pool, plan.0, "bob").await;
    assert_eq!(
        focus_titles(&repo, "bob", false).await,
        ["alice secret plan"]
    );

    // `sees_all` widens which of the reader's OWN entries show (an admin
    // sees every node). It never widens whose entries are read.
    sql(&pool, "DELETE FROM permissions WHERE subject_id = 'bob'").await;
    assert_eq!(
        focus_titles(&repo, "bob", true).await,
        ["alice secret plan"]
    );
    assert_eq!(
        whys(repo.list("bob", true).await.unwrap()),
        [Some("bob's reason".to_string())]
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn a_focus_entry_goes_with_its_node_and_the_limits_hold(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let node = focus_project(&pool, "alice", "short lived").await;
    share(&pool, node.0, "bob").await;
    repo.put("alice", node, &WhyChange::Keep).await.unwrap();
    repo.put("bob", node, &WhyChange::Keep).await.unwrap();

    // The CHECK is the backstop behind `normalize_why`.
    for why in ["x".repeat(201), "two\nlines".to_string(), String::new()] {
        let bad = sqlx::query("UPDATE project_focus SET why_now = $1 WHERE subject_id = 'alice'")
            .bind(&why)
            .execute(&pool)
            .await;
        assert!(bad.is_err(), "{why:?}");
    }
    let longest = "é".repeat(200);
    let ok = repo.put("alice", node, &why(&longest)).await.unwrap();
    assert_eq!(ok.why_now.as_deref(), Some(longest.as_str()));

    // A node that is gone: not found, and nothing written.
    let gone = common::id::NodeId(uuid::Uuid::new_v4());
    let err = repo.put("alice", gone, &WhyChange::Keep).await.unwrap_err();
    assert!(matches!(err, EmberTroveError::NotFound(_)), "{err:?}");

    // The node's cascade takes every account's entry for it.
    PgNodeRepo::new(pool.clone()).delete(node).await.unwrap();
    assert_eq!(scalar(&pool, "SELECT count(*) FROM project_focus").await, 0);
}

/// A backup carries every account's Focus (format 8) and a restore brings
/// it back as it was, skipping an entry whose project isn't in the archive.
#[sqlx::test(migrations = "../migrations")]
async fn focus_survives_a_backup_round_trip(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let p = focus_project(&pool, "alice", "kept").await;
    let q = focus_project(&pool, "alice", "also kept").await;
    share(&pool, p.0, "bob").await;
    repo.put("alice", p, &why("alice on p")).await.unwrap();
    repo.put("alice", q, &WhyChange::Keep).await.unwrap();
    repo.put("bob", p, &why("bob on p")).await.unwrap();
    repo.reorder("alice", &[q, p]).await.unwrap();

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let archived = data.focus.clone().expect("format 8 carries Focus");
    assert_eq!(archived.len(), 3);
    assert_eq!(archived, repo.list_all().await.unwrap());

    // The live Focus moves on, then the archive is restored over it.
    repo.remove("alice", q).await.unwrap();
    repo.put("bob", p, &why("changed since")).await.unwrap();
    // A damaged archive: an entry for a project it doesn't hold.
    let mut orphan = archived[0].clone();
    orphan.node_id = common::id::NodeId(uuid::Uuid::new_v4());
    data.focus.as_mut().expect("list").push(orphan);

    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(repo.list_all().await.unwrap(), archived);
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["also kept", "kept"]
    );
}

/// An archive older than format 8 holds no Focus (`None`). Restoring it
/// keeps the live entries whose project it brings back, like the other
/// lists an older archive lacks; one whose project it doesn't hold goes
/// with the project.
#[sqlx::test(migrations = "../migrations")]
async fn an_older_archive_keeps_the_live_focus_of_projects_it_restores(pool: PgPool) {
    let repo = PgFocusRepo::new(pool.clone());
    let kept = focus_project(&pool, "alice", "in the archive").await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    data.focus = None; // as a format-7 archive reads

    let later = focus_project(&pool, "alice", "made after the archive").await;
    repo.put("alice", kept, &why("still true")).await.unwrap();
    repo.put("alice", later, &WhyChange::Keep).await.unwrap();
    let live = repo.get("alice", false, kept).await.unwrap().expect("live");

    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        focus_titles(&repo, "alice", false).await,
        ["in the archive"]
    );
    assert_eq!(repo.get("alice", false, kept).await.unwrap(), Some(live));
    assert_eq!(scalar(&pool, "SELECT count(*) FROM project_focus").await, 1);
}

// ── S5a: task states and the completion date (#314) ──────────────────────────

/// Migration 050: every `in_progress` task becomes open, deleted ones too,
/// without counting as an edit; the old word is closed off; and a task
/// completed before the column existed has no completion date, yet can still
/// be changed.
#[sqlx::test(migrations = "../migrations")]
async fn migration_050_folds_in_progress_into_open_and_adds_the_completion_date(pool: PgPool) {
    // Recreate the pre-050 state.
    for q in [
        "ALTER TABLE node_tasks DROP CONSTRAINT node_tasks_no_in_progress",
        "ALTER TABLE node_tasks DROP CONSTRAINT node_tasks_completed_only_when_done",
        "ALTER TABLE node_tasks DROP COLUMN completed_at",
    ] {
        sql(&pool, q).await;
    }
    let node = insert_raw_node(&pool, "alice", "project", "p", "").await;
    for (title, status, deleted) in [
        ("started", "in_progress", "NULL"),
        ("started then deleted", "in_progress", "now()"),
        ("open", "open", "NULL"),
        ("finished long ago", "done", "NULL"),
        ("dropped", "cancelled", "NULL"),
    ] {
        sql(
            &pool,
            &format!(
                "INSERT INTO node_tasks (owner_id, node_id, title, status, deleted_at, updated_at) \
                 VALUES ('alice', '{node}', '{title}', '{status}', {deleted}, '2020-01-01T00:00:00Z')"
            ),
        )
        .await;
    }

    // Migrations run in a transaction; SET LOCAL needs one.
    let mut tx = pool.begin().await.expect("tx");
    sqlx::raw_sql(include_str!("../../../migrations/050_task_states.sql"))
        .execute(&mut *tx)
        .await
        .expect("re-run migration 050");
    tx.commit().await.expect("commit");

    let rows: Vec<(String, String, bool, bool)> = sqlx::query_as(
        "SELECT title, status::text, updated_at = '2020-01-01T00:00:00Z', completed_at IS NULL \
         FROM node_tasks ORDER BY title",
    )
    .fetch_all(&pool)
    .await
    .expect("tasks");
    let state = |title: &str| {
        rows.iter()
            .find(|r| r.0 == title)
            .map(|r| (r.1.as_str(), r.2, r.3))
            .expect(title)
    };
    // (status, updated_at untouched, no completion date)
    assert_eq!(state("started"), ("open", true, true));
    assert_eq!(state("started then deleted"), ("open", true, true));
    assert_eq!(state("open"), ("open", true, true));
    assert_eq!(state("dropped"), ("cancelled", true, true));
    assert_eq!(
        state("finished long ago"),
        ("done", true, true),
        "its completion date was never recorded, and is not made up"
    );

    // The old word can't come back, by any path.
    let again = sqlx::query("UPDATE node_tasks SET status = 'in_progress' WHERE title = 'open'")
        .execute(&pool)
        .await;
    assert!(again.is_err(), "in_progress is closed off");

    // A task completed before the migration can still be renamed, reordered
    // and deleted: no rule demands a date it never had.
    let tasks = PgTaskRepo::new(pool.clone());
    let old: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM node_tasks WHERE title = 'finished long ago'")
            .fetch_one(&pool)
            .await
            .expect("id");
    let old = common::id::TaskId(old);
    let renamed = tasks
        .update(
            old,
            "alice",
            UpdateTaskRequest {
                title: Some("finished long ago, renamed".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("rename a legacy done task");
    assert_eq!(renamed.status, TaskStatus::Done);
    assert_eq!(renamed.completed_at, None);
    sql(
        &pool,
        &format!(
            "UPDATE node_tasks SET sort_order = 7 WHERE id = '{}'",
            old.0
        ),
    )
    .await;
    tasks.delete(old).await.expect("delete a legacy done task");
    tasks
        .restore(old)
        .await
        .expect("restore a legacy done task");
    // Ticking it again as done doesn't invent a date either.
    let still = tasks
        .update(old, "alice", status_req(TaskStatus::Done))
        .await
        .expect("done again");
    assert_eq!(still.completed_at, None);
}

/// A task has a completion date exactly while it is done: set when it
/// becomes done, kept while it stays done, cleared when it leaves.
#[sqlx::test(migrations = "../migrations")]
async fn a_task_carries_its_completion_date_only_while_done(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let project = a_project(&pool, "alice", "a project", None).await.id;
    let task = tasks
        .create(project, "alice", task_req("write the report"))
        .await
        .expect("create");
    assert_eq!(task.completed_at, None);

    // The database's clock on both sides: the test host's can differ from
    // it by more than a moment (a container after the machine slept).
    let db_now = || async {
        sqlx::query_scalar::<_, Timestamp>("SELECT clock_timestamp()")
            .fetch_one(&pool)
            .await
            .expect("database time")
    };
    let before = db_now().await;
    let done = tasks
        .update(task.id, "alice", status_req(TaskStatus::Done))
        .await
        .expect("done");
    let at = done.completed_at.expect("a done task has its date");
    assert!(
        before <= at && at <= db_now().await,
        "stamped at the update"
    );

    // An edit that isn't about the state leaves it alone; so does a second
    // "done" (a double click, an Undo that re-sends it).
    let renamed = tasks
        .update(
            task.id,
            "alice",
            UpdateTaskRequest {
                title: Some("write the report, v2".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("rename");
    assert_eq!(renamed.completed_at, Some(at));
    let again = tasks
        .update(task.id, "alice", status_req(TaskStatus::Done))
        .await
        .expect("done again");
    assert_eq!(again.completed_at, Some(at), "the first completion stands");

    // Leaving done clears it, whichever way.
    for to in [TaskStatus::Open, TaskStatus::Waiting, TaskStatus::Cancelled] {
        tasks
            .update(task.id, "alice", status_req(TaskStatus::Done))
            .await
            .expect("done");
        let left = tasks
            .update(task.id, "alice", status_req(to.clone()))
            .await
            .expect("leave done");
        assert_eq!(left.status, to);
        assert_eq!(left.completed_at, None, "{to:?} has no completion date");
    }
    // Completed again: stamped afresh (the loop above showed it cleared).
    let redone = tasks
        .update(task.id, "alice", status_req(TaskStatus::Done))
        .await
        .expect("done");
    assert!(redone.completed_at.expect("date") >= at);

    // A task created done is completed now; one created otherwise is not.
    let born_done = tasks
        .create(
            project,
            "alice",
            CreateTaskRequest {
                status: Some(TaskStatus::Done),
                ..task_req("logged after the fact")
            },
        )
        .await
        .expect("create done");
    assert!(born_done.completed_at.is_some());
    let born_waiting = tasks
        .create(
            project,
            "alice",
            CreateTaskRequest {
                status: Some(TaskStatus::Waiting),
                ..task_req("ask the vendor")
            },
        )
        .await
        .expect("create waiting");
    assert_eq!(born_waiting.status, TaskStatus::Waiting);
    assert_eq!(born_waiting.completed_at, None);

    // The database's half of the rule: no date on anything but a done task.
    let bad = sqlx::query("UPDATE node_tasks SET completed_at = now() WHERE id = $1")
        .bind(born_waiting.id.0)
        .execute(&pool)
        .await;
    assert!(bad.is_err(), "only a done task has a completion date");
}

/// The dashboard counts each state, and its task list leads with what can
/// be acted on: open tasks first, then waiting ones, each by priority.
#[sqlx::test(migrations = "../migrations")]
async fn the_dashboard_counts_each_state_and_lists_actionable_tasks_first(pool: PgPool) {
    use common::id::NodeId;
    use common::task::TaskPriority;
    let tasks = PgTaskRepo::new(pool.clone());
    let node = NodeId(insert_raw_node(&pool, "alice", "project", "p", "").await);
    let make = |title: &'static str, status: TaskStatus, priority: TaskPriority| {
        let tasks = PgTaskRepo::new(pool.clone());
        async move {
            tasks
                .create(
                    node,
                    "alice",
                    CreateTaskRequest {
                        status: Some(status),
                        priority: Some(priority),
                        ..task_req(title)
                    },
                )
                .await
                .expect("create")
        }
    };
    make("open, low", TaskStatus::Open, TaskPriority::Low).await;
    make("waiting, high", TaskStatus::Waiting, TaskPriority::High).await;
    make("open, high", TaskStatus::Open, TaskPriority::High).await;
    make("done", TaskStatus::Done, TaskPriority::High).await;
    make("cancelled", TaskStatus::Cancelled, TaskPriority::High).await;
    let gone = make("open, deleted", TaskStatus::Open, TaskPriority::High).await;
    tasks.delete(gone.id).await.expect("delete");

    let counts = tasks.counts_for_nodes(&[node]).await.expect("counts");
    let (_, c) = counts.first().expect("one node");
    assert_eq!(
        (c.open, c.waiting, c.done, c.cancelled),
        (2, 1, 1, 1),
        "a deleted task is in no count"
    );

    let listed = tasks
        .list_open_for_nodes(&[node], 10)
        .await
        .expect("open list");
    let (_, summaries, more) = listed.first().expect("one node");
    let titles: Vec<&str> = summaries.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["open, high", "open, low", "waiting, high"]);
    assert_eq!(summaries[2].status, TaskStatus::Waiting);
    assert!(!more);
}

/// A backup carries each task's state and completion date (format 9), and
/// an archive from before S5a still restores: `in_progress` as open, no
/// completion dates, and a date on a task that isn't done is dropped.
#[sqlx::test(migrations = "../migrations")]
async fn task_states_and_completion_dates_survive_a_backup_round_trip(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let node = common::id::NodeId(insert_raw_node(&pool, "alice", "project", "p", "").await);
    let done = tasks
        .create(node, "alice", task_req("done"))
        .await
        .expect("create");
    let done = tasks
        .update(done.id, "alice", status_req(TaskStatus::Done))
        .await
        .expect("done");
    let waiting = tasks
        .create(
            node,
            "alice",
            CreateTaskRequest {
                status: Some(TaskStatus::Waiting),
                ..task_req("waiting")
            },
        )
        .await
        .expect("create waiting");

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let archived = |id| {
        data.tasks
            .iter()
            .find(|t: &&common::backup::BackupTask| t.id == id)
            .expect("in the archive")
    };
    assert_eq!(archived(done.id).completed_at, done.completed_at);
    assert_eq!(archived(waiting.id).status, TaskStatus::Waiting);

    // Restored over a database that has moved on.
    tasks
        .update(done.id, "alice", status_req(TaskStatus::Open))
        .await
        .expect("reopen");
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data).await.unwrap();
    tx.commit().await.unwrap();
    let back = tasks.get(done.id).await.expect("restored");
    assert_eq!(back.status, TaskStatus::Done);
    assert_eq!(back.completed_at, done.completed_at);
    assert_eq!(
        tasks.get(waiting.id).await.expect("restored").status,
        TaskStatus::Waiting
    );

    // The same archive as a release before S5a wrote it, plus a damaged row.
    let mut old = serde_json::to_value(&data).expect("json");
    let rows = old["tasks"].as_array_mut().expect("tasks");
    for row in rows.iter_mut() {
        let task = row.as_object_mut().expect("task");
        if task["id"] == serde_json::json!(waiting.id) {
            // No such state then: it would have been in_progress. And a
            // completion date it can't have (a hand-edited archive).
            task.insert("status".into(), "in_progress".into());
            task.insert("completed_at".into(), "2026-01-01T00:00:00Z".into());
        } else {
            task.remove("completed_at");
        }
    }
    let old: common::backup::BackupData = serde_json::from_value(old).expect("an older archive");
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &old)
        .await
        .expect("an older archive restores");
    tx.commit().await.unwrap();
    let was_in_progress = tasks.get(waiting.id).await.expect("restored");
    assert_eq!(was_in_progress.status, TaskStatus::Open);
    assert_eq!(was_in_progress.completed_at, None);
    let legacy_done = tasks.get(done.id).await.expect("restored");
    assert_eq!(legacy_done.status, TaskStatus::Done);
    assert_eq!(legacy_done.completed_at, None, "never made up");
}

// ── S6a: project states (#320) ───────────────────────────────────────────────

use common::project_state::ProjectState;

/// A Project created through the repo, with its creator's Owner grant.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn a_project(pool: &PgPool, owner: &str, title: &str, label: Option<&str>) -> Node {
    let mut req = node_req(title);
    req.node_type = NodeType::Project;
    req.project_status = label.map(str::to_string);
    let node = PgNodeRepo::new(pool.clone())
        .create(owner, req)
        .await
        .expect("project create");
    own(pool, node.id, owner).await;
    node
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn declare(pool: &PgPool, node: common::id::NodeId, state: ProjectState, who: &str) -> Node {
    PgNodeRepo::new(pool.clone())
        .set_project_state(node, state, None, &actor(who), false)
        .await
        .expect("declare a state")
        .node
}

/// Whether declaring `state` wrote the node (the route tells webhooks
/// only then).
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn declare_wrote(
    pool: &PgPool,
    node: common::id::NodeId,
    state: ProjectState,
    who: &str,
) -> bool {
    PgNodeRepo::new(pool.clone())
        .set_project_state(node, state, None, &actor(who), false)
        .await
        .expect("declare a state")
        .wrote
}

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn state_rows(pool: &PgPool, node: uuid::Uuid) -> Vec<(String, serde_json::Value)> {
    sqlx::query_as(
        "SELECT subject_id, metadata FROM activity_log \
         WHERE node_id = $1 AND action = 'project_state_changed' ORDER BY created_at",
    )
    .bind(node)
    .fetch_all(pool)
    .await
    .expect("state rows")
}

/// Migration 051 reads each label once, by the rule of
/// `common::project_state::state_from_label`: a label that IS one of the
/// ruled words gives the state, anything else is active, and no label
/// parks a project. Nothing but a Project gets a state, no date is made
/// up, and no node looks edited.
#[sqlx::test(migrations = "../migrations")]
async fn migration_051_reads_each_label_once_and_moves_no_updated_at(pool: PgPool) {
    use common::project_state::state_from_label;
    let labels: [Option<&str>; 17] = [
        None,
        Some("Active"),
        Some("Done"),
        Some("done"),
        Some("DONE"),
        Some("Complete"),
        Some("completed"),
        Some("Cancelled"),
        Some("canceled"),
        Some("Abandoned"),
        Some("On hold"),
        Some("Parked"),
        Some("Paused"),
        Some("Done, awaiting invoice"),
        Some("Closed"),
        Some("In progress"),
        Some("D\u{d6}NE"),
    ];
    // Seed while the columns are there (the fixture names them), then put
    // the table back as it was before 051.
    for (i, label) in labels.iter().enumerate() {
        let id = insert_raw_node(&pool, "alice", "project", &format!("p{i:02}"), "").await;
        sqlx::query("UPDATE nodes SET project_status = $2 WHERE id = $1")
            .bind(id)
            .bind(label)
            .execute(&pool)
            .await
            .expect("label");
    }
    let archived = insert_raw_node(&pool, "alice", "project", "archived and done", "").await;
    sql(
        &pool,
        &format!(
            "UPDATE nodes SET status = 'archived', project_status = 'Done' WHERE id = '{archived}'"
        ),
    )
    .await;
    for kind in ["article", "area", "reference"] {
        // A label on a node that is not a Project is older data (Data
        // health lists it); it must not give that node a state.
        let id = insert_raw_node(&pool, "alice", kind, &format!("a {kind}"), "").await;
        sql(
            &pool,
            &format!("UPDATE nodes SET project_status = 'Done' WHERE id = '{id}'"),
        )
        .await;
    }
    // The fixture's own writes above moved `updated_at`; pin it again.
    sql(&pool, "ALTER TABLE nodes DISABLE TRIGGER USER").await;
    sql(
        &pool,
        "UPDATE nodes SET updated_at = '2020-01-01T00:00:00Z'",
    )
    .await;
    sql(&pool, "ALTER TABLE nodes ENABLE TRIGGER USER").await;
    for q in [
        "ALTER TABLE nodes DROP CONSTRAINT nodes_project_state_only_on_projects",
        "ALTER TABLE nodes DROP CONSTRAINT nodes_project_state_at_needs_a_state",
        "ALTER TABLE nodes DROP COLUMN project_state_at",
        "ALTER TABLE nodes DROP COLUMN project_state",
    ] {
        sql(&pool, q).await;
    }

    // Migrations run in a transaction; SET LOCAL needs one.
    let mut tx = pool.begin().await.expect("tx");
    sqlx::raw_sql(include_str!("../../../migrations/051_project_states.sql"))
        .execute(&mut *tx)
        .await
        .expect("re-run migration 051");
    tx.commit().await.expect("commit");

    type Row = (String, String, Option<String>, Option<String>, bool, bool);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT title, node_type::text, project_status, project_state, \
                project_state_at IS NULL, updated_at = '2020-01-01T00:00:00Z' \
         FROM nodes ORDER BY title",
    )
    .fetch_all(&pool)
    .await
    .expect("nodes");
    assert_eq!(rows.len(), labels.len() + 4);
    for (title, kind, label, state, undated, untouched) in &rows {
        assert!(undated, "{title}: nobody declared it, so it has no date");
        assert!(untouched, "{title}: a change of vocabulary is not an edit");
        if kind == "project" {
            let expected = state_from_label(label.as_deref());
            assert_eq!(
                state.as_deref(),
                Some(expected.as_str()),
                "{title}: label {label:?}"
            );
        } else {
            assert_eq!(
                state.as_deref(),
                None,
                "{title}: only a Project has a state"
            );
        }
    }
    let state_of = |title: &str| {
        rows.iter()
            .find(|r| r.0 == title)
            .and_then(|r| r.3.clone())
            .expect(title)
    };
    // The rule, spelled out once, so the two sides can't both drift.
    assert_eq!(state_of("p02"), "complete", "Done");
    assert_eq!(state_of("p04"), "complete", "DONE");
    assert_eq!(state_of("p09"), "cancelled", "Abandoned");
    assert_eq!(
        state_of("p10"),
        "active",
        "On hold: no label parks a project"
    );
    assert_eq!(state_of("p13"), "active", "a longer label only hints");
    assert_eq!(state_of("p16"), "active", "only ASCII case is folded");
    assert_eq!(state_of("archived and done"), "complete");

    // The rules the migration leaves behind.
    for (bad, why) in [
        (
            "UPDATE nodes SET project_state = NULL WHERE title = 'p00'",
            "a Project always has a state",
        ),
        (
            "UPDATE nodes SET project_state = 'active' WHERE title = 'a article'",
            "nothing else has one",
        ),
        (
            "UPDATE nodes SET project_state = 'on_hold' WHERE title = 'p00'",
            "only the four states",
        ),
        (
            "UPDATE nodes SET project_state_at = now() WHERE title = 'a area'",
            "no date without a state",
        ),
    ] {
        assert!(sqlx::query(bad).execute(&pool).await.is_err(), "{why}");
    }
}

/// A new Project is active and nobody has declared that; a node of any
/// other kind has no state. The node list filters on the state in SQL, so
/// the dashboard's page is not used up by closed projects.
#[sqlx::test(migrations = "../migrations")]
async fn a_new_project_is_active_and_the_list_filters_by_state(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let article = create_node(&pool, "alice", "an article").await;
    assert_eq!(article.project_state, None);
    assert_eq!(article.project_state_at, None);

    let active = a_project(&pool, "alice", "active one", None).await;
    assert_eq!(active.project_state, Some(ProjectState::Active));
    assert_eq!(active.project_state_at, None, "not declared yet");
    let parked = a_project(&pool, "alice", "parked one", None).await;
    declare(&pool, parked.id, ProjectState::Parked, "alice").await;
    // The closed ones are the most recently changed: first in the default
    // order, where they would fill a small page.
    for (title, state) in [
        ("complete one", ProjectState::Complete),
        ("cancelled one", ProjectState::Cancelled),
        ("complete two", ProjectState::Complete),
    ] {
        let p = a_project(&pool, "alice", title, None).await;
        declare(&pool, p.id, state, "alice").await;
    }

    let list = |state: Option<ProjectState>, exclude_closed: bool, per_page: u32| {
        let repo = &repo;
        async move {
            let (mut rows, total) = repo
                .list(common::node::NodeListParams {
                    node_type: Some(NodeType::Project),
                    status: None,
                    project_status: None,
                    project_state: state,
                    exclude_closed,
                    tag_id: None,
                    owner_id: Some("alice".into()),
                    subject_id: None,
                    page: None,
                    per_page: Some(per_page),
                    include_archived: false,
                    sort: Default::default(),
                })
                .await
                .expect("list");
            rows.sort_by(|a, b| a.title.cmp(&b.title));
            let titles: Vec<String> = rows.into_iter().map(|n| n.title).collect();
            (titles, total)
        }
    };
    assert_eq!(list(None, false, 50).await.1, 5, "every project");
    // The dashboard's filter is `ProjectState::is_terminal`, state by state.
    for state in ProjectState::ALL {
        let in_state = list(Some(*state), false, 50).await.0;
        let open = list(None, true, 50).await.0;
        assert!(!in_state.is_empty(), "{state:?}: the fixture covers it");
        for title in &in_state {
            assert_eq!(
                open.contains(title),
                !state.is_terminal(),
                "{title} ({state:?})"
            );
        }
    }
    assert_eq!(
        list(Some(ProjectState::Parked), false, 50).await,
        (vec!["parked one".to_string()], 1)
    );
    assert_eq!(
        list(Some(ProjectState::Complete), false, 50).await.0,
        ["complete one", "complete two"]
    );
    // The dashboard's filter, with a page smaller than the closed projects
    // would fill: both open projects are there, and counted.
    assert_eq!(
        list(None, true, 2).await,
        (vec!["active one".to_string(), "parked one".to_string()], 2)
    );

    // A node of another kind has no state: it matches no state filter, and
    // the dashboard's filter doesn't drop it.
    let (all_kinds, _) = repo
        .list(common::node::NodeListParams {
            node_type: None,
            status: None,
            project_status: None,
            project_state: None,
            exclude_closed: true,
            tag_id: None,
            owner_id: Some("alice".into()),
            subject_id: None,
            page: None,
            per_page: None,
            include_archived: false,
            sort: Default::default(),
        })
        .await
        .expect("list");
    let mut titles: Vec<&str> = all_kinds.iter().map(|n| n.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["active one", "an article", "parked one"]);
}

/// Declaring a state stamps when, and writes one History entry per change,
/// attributed to its actor. Declaring the state a project already has
/// records, once, that it was looked at; after that a repeat writes
/// nothing at all (`updated_at` is the version an open editor saves on).
#[sqlx::test(migrations = "../migrations")]
async fn a_declared_state_is_stamped_and_logged_once_per_change(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let p = a_project(&pool, "alice", "declared", Some("Active")).await;

    // "Keep active": no change, so no History entry, but now declared.
    let kept = declare(&pool, p.id, ProjectState::Active, "alice").await;
    assert_eq!(kept.project_state, Some(ProjectState::Active));
    let first = kept.project_state_at.expect("declared");
    assert!(state_rows(&pool, p.id.0).await.is_empty());
    // Again: nothing moves.
    let again = declare(&pool, p.id, ProjectState::Active, "alice").await;
    assert_eq!(again.project_state_at, Some(first));
    assert_eq!(again.updated_at, kept.updated_at, "no write at all");

    let parked = declare(&pool, p.id, ProjectState::Parked, "bob").await;
    assert_eq!(parked.project_state, Some(ProjectState::Parked));
    let parked_at = parked.project_state_at.expect("declared");
    assert!(parked_at >= first);
    assert!(parked.updated_at > kept.updated_at, "a new version");
    assert_eq!(
        parked.project_status.as_deref(),
        Some("Active"),
        "the label is its person's to word; a state never rewrites it"
    );
    // A stale tab sends it again: one entry, the same date, the same version.
    let resent = declare(&pool, p.id, ProjectState::Parked, "bob").await;
    assert_eq!(resent.project_state_at, Some(parked_at));
    assert_eq!(resent.updated_at, parked.updated_at);
    declare(&pool, p.id, ProjectState::Complete, "alice").await;
    // What the route tells webhooks about: a write to the node. A repeat
    // is none, even a repeated close (which may still clear a Focus entry).
    assert!(!declare_wrote(&pool, p.id, ProjectState::Complete, "alice").await);
    assert!(declare_wrote(&pool, p.id, ProjectState::Active, "alice").await);
    assert!(declare_wrote(&pool, p.id, ProjectState::Complete, "alice").await);

    let rows = state_rows(&pool, p.id.0).await;
    let read = |i: usize| {
        let (who, meta) = &rows[i];
        (
            who.as_str(),
            meta["from"].as_str().unwrap_or("?").to_string(),
            meta["to"].as_str().unwrap_or("?").to_string(),
        )
    };
    assert_eq!(rows.len(), 4, "one entry per change: {rows:?}");
    assert_eq!(read(0), ("bob", "active".to_string(), "parked".to_string()));
    assert_eq!(
        read(1),
        ("alice", "parked".to_string(), "complete".to_string())
    );
    assert_eq!(rows[0].1["actor_name"], "Alice", "the actor's metadata");

    // Only a Project has a state to declare; a missing node is a 404.
    let article = create_node(&pool, "alice", "an article").await;
    let refused = repo
        .set_project_state(
            article.id,
            ProjectState::Parked,
            None,
            &actor("alice"),
            false,
        )
        .await;
    assert!(
        matches!(&refused, Err(EmberTroveError::Validation(why)) if why == "only Projects have a project status"),
        "{refused:?}"
    );
    assert_eq!(repo.get(article.id).await.expect("get").project_state, None);
    let missing = repo
        .set_project_state(
            common::id::NodeId(uuid::Uuid::new_v4()),
            ProjectState::Parked,
            None,
            &actor("alice"),
            false,
        )
        .await;
    assert!(matches!(missing, Err(EmberTroveError::NotFound(_))));
}

#[sqlx::test(migrations = "../migrations")]
async fn a_state_change_and_its_history_entry_commit_together(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let p = a_project(&pool, "alice", "state atomic", None).await;
    // Make the history insert fail: the state must not change alone.
    sql(
        &pool,
        "ALTER TABLE activity_log ADD CONSTRAINT no_state_rows \
         CHECK (action <> 'project_state_changed')",
    )
    .await;
    let r = repo
        .set_project_state(p.id, ProjectState::Cancelled, None, &actor("alice"), false)
        .await;
    assert!(r.is_err(), "the failed history write fails the declaration");
    let still = repo.get(p.id).await.expect("get");
    assert_eq!(still.project_state, Some(ProjectState::Active));
    assert_eq!(still.project_state_at, None, "rolled back together");
}

/// No other write to a node touches its state or the date it was declared:
/// not a save, not a new label (the state is never read from the label
/// again), not a pin.
#[sqlx::test(migrations = "../migrations")]
async fn no_other_node_write_touches_the_project_state(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let p = a_project(&pool, "alice", "left alone", Some("Active")).await;
    let parked = declare(&pool, p.id, ProjectState::Parked, "alice").await;
    let stamp = parked.project_state_at;

    let saved = repo
        .update(
            p.id,
            common::node::UpdateNodeRequest {
                title: Some("left alone, renamed".to_string()),
                body: Some("new words".to_string()),
                metadata: None,
                status: Some(common::node::NodeStatus::Published),
                project_status: Some(Some("Done".to_string())),
                expected_updated_at: None,
            },
            &actor("alice"),
        )
        .await
        .expect("save");
    assert_eq!(saved.project_status.as_deref(), Some("Done"));
    assert_eq!(
        saved.project_state,
        Some(ProjectState::Parked),
        "a label that says Done does not complete the project"
    );
    assert_eq!(saved.project_state_at, stamp);

    let pinned = repo.set_pinned(p.id, true).await.expect("pin");
    assert_eq!(pinned.project_state, Some(ProjectState::Parked));
    assert_eq!(pinned.project_state_at, stamp);
    assert!(state_rows(&pool, p.id.0).await.len() == 1);
}

/// Closing a project takes its declaring person's own Focus entry with it,
/// and nobody else's (Focus is private: no write may reach another
/// account's rows). Parking deletes nothing: the entry is hidden and comes
/// back as it was. Nothing about Focus is written to the node's History.
#[sqlx::test(migrations = "../migrations")]
async fn closing_a_project_removes_only_the_callers_own_focus_entry(pool: PgPool) {
    let focus = PgFocusRepo::new(pool.clone());
    let first = a_project(&pool, "alice", "first", None).await;
    let shared = a_project(&pool, "alice", "shared", None).await;
    let last = a_project(&pool, "alice", "last", None).await;
    share(&pool, shared.id.0, "bob").await;
    for p in [&first, &shared, &last] {
        focus
            .put("alice", p.id, &why(&format!("alice on {}", p.title)))
            .await
            .unwrap();
    }
    focus
        .put("bob", shared.id, &why("bob's reason"))
        .await
        .unwrap();
    let before = focus
        .get("alice", false, shared.id)
        .await
        .unwrap()
        .expect("in Focus");
    let entries = || scalar(&pool, "SELECT count(*) FROM project_focus");

    // Parked: hidden for both, every row kept.
    declare(&pool, shared.id, ProjectState::Parked, "alice").await;
    assert_eq!(
        focus_titles(&focus, "alice", false).await,
        ["first", "last"]
    );
    assert!(focus_titles(&focus, "bob", false).await.is_empty());
    assert_eq!(entries().await, 4);
    // Active again: back in its place, with its why-line and its day.
    declare(&pool, shared.id, ProjectState::Active, "alice").await;
    assert_eq!(
        focus_titles(&focus, "alice", false).await,
        ["first", "shared", "last"]
    );
    assert_eq!(
        focus.get("alice", false, shared.id).await.unwrap(),
        Some(before)
    );

    // Complete: alice declared it, so her entry goes. Bob's row stays, hidden.
    declare(&pool, shared.id, ProjectState::Complete, "alice").await;
    assert_eq!(
        focus_titles(&focus, "alice", false).await,
        ["first", "last"]
    );
    assert!(focus_titles(&focus, "bob", false).await.is_empty());
    let rows_of = |who: &'static str| {
        let pool = pool.clone();
        let node = shared.id.0;
        async move {
            scalar(
                &pool,
                &format!(
                    "SELECT count(*) FROM project_focus \
                     WHERE subject_id = '{who}' AND node_id = '{node}'"
                ),
            )
            .await
        }
    };
    assert_eq!(rows_of("alice").await, 0, "the declaring person's entry");
    assert_eq!(rows_of("bob").await, 1, "nobody else's is ever removed");
    // Re-opened: it is not back in alice's Focus; bob's entry shows again.
    declare(&pool, shared.id, ProjectState::Active, "alice").await;
    assert_eq!(
        focus_titles(&focus, "alice", false).await,
        ["first", "last"]
    );
    assert_eq!(focus_titles(&focus, "bob", false).await, ["shared"]);

    // A close that changes nothing (a stale tab, or a second person
    // confirming) still leaves no entry of its sender's.
    declare(&pool, shared.id, ProjectState::Cancelled, "alice").await;
    declare(&pool, shared.id, ProjectState::Cancelled, "bob").await;
    assert_eq!(rows_of("bob").await, 0);
    assert_eq!(entries().await, 2, "alice's two other projects");

    // History is shared with the node, and Focus is not: the entries say
    // who changed the state and nothing about anyone's Focus.
    let history: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT metadata FROM activity_log WHERE node_id = $1")
            .bind(shared.id.0)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!history.is_empty());
    for meta in &history {
        let text = meta.to_string().to_lowercase();
        assert!(!text.contains("focus"), "{text}");
        assert!(!text.contains("reason"), "{text}");
    }
}

/// A backup carries each project's declared state and its date (format
/// 10). An archive from before S6a still restores: a project's state is
/// read from its label, once, with no date; and a state on a node that is
/// not a Project (a hand-edited archive) is dropped, not refused.
#[sqlx::test(migrations = "../migrations")]
async fn project_states_survive_a_backup_round_trip(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let parked = a_project(&pool, "alice", "parked", Some("Active")).await;
    let parked = declare(&pool, parked.id, ProjectState::Parked, "alice").await;
    let done = a_project(&pool, "alice", "labelled done", Some("Done")).await;
    let untouched = a_project(&pool, "alice", "never declared", Some("On hold")).await;
    let article = create_node(&pool, "alice", "an article").await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let archived = |id| {
        data.nodes
            .iter()
            .find(|n: &&Node| n.id == id)
            .expect("in the archive")
    };
    assert_eq!(
        archived(parked.id).project_state,
        Some(ProjectState::Parked)
    );
    assert_eq!(
        archived(parked.id).project_state_at,
        parked.project_state_at
    );
    assert_eq!(archived(article.id).project_state, None);

    // Restored over a database that has moved on.
    declare(&pool, parked.id, ProjectState::Cancelled, "alice").await;
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data).await.unwrap();
    tx.commit().await.unwrap();
    let back = repo.get(parked.id).await.expect("restored");
    assert_eq!(back.project_state, Some(ProjectState::Parked));
    assert_eq!(back.project_state_at, parked.project_state_at);
    // A new project's "active" was not declared, and still is not.
    let back = repo.get(done.id).await.expect("restored");
    assert_eq!(
        back.project_state,
        Some(ProjectState::Active),
        "format 10 carries the state; the label is not read again"
    );
    assert_eq!(back.project_state_at, None);

    // The same archive as a release before S6a wrote it, plus a damaged row.
    let mut old = serde_json::to_value(&data).expect("json");
    for row in old["nodes"].as_array_mut().expect("nodes").iter_mut() {
        let node = row.as_object_mut().expect("node");
        if node["id"] == serde_json::json!(article.id) {
            node.insert("project_state".into(), "complete".into());
            node.insert("project_state_at".into(), "2026-01-01T00:00:00Z".into());
        } else {
            node.remove("project_state");
            node.remove("project_state_at");
        }
    }
    let old: common::backup::BackupData = serde_json::from_value(old).expect("an older archive");
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &old)
        .await
        .expect("an older archive restores");
    tx.commit().await.unwrap();
    for (node, expected, why) in [
        (parked.id, ProjectState::Active, "label Active"),
        (done.id, ProjectState::Complete, "label Done says complete"),
        (untouched.id, ProjectState::Active, "On hold only hints"),
    ] {
        let n = repo.get(node).await.expect("restored");
        assert_eq!(n.project_state, Some(expected), "{why}");
        assert_eq!(n.project_state_at, None, "{why}: never made up");
    }
    let n = repo.get(article.id).await.expect("restored");
    assert_eq!(n.project_state, None, "only a Project has a state");
    assert_eq!(n.project_state_at, None);
}

/// Data health lists a Project whose state nobody has declared and whose
/// label reads as another state: what the label says or only hints at.
/// Declaring any state, the one it has included, takes it out of the list
/// for good. The list is the reader's own projects; the admin view gets
/// the count across accounts and nothing else.
#[sqlx::test(migrations = "../migrations")]
async fn data_health_lists_a_label_that_reads_as_another_state(pool: PgPool) {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use common::data_health::RuleId;
    let rule = RuleId::LabelReadsAsAnotherState;

    let on_hold = a_project(&pool, "alice", "b on hold", Some("On hold")).await;
    let done_ish = a_project(&pool, "alice", "a done-ish", Some("Done, awaiting invoice")).await;
    // A new project is active whatever its label: "Done" disagrees too.
    let done = a_project(&pool, "alice", "c labelled done", Some("Done")).await;
    // Not listed: a label that says nothing, no label, and a state that
    // already is what the label reads as.
    a_project(&pool, "alice", "plain", Some("Active")).await;
    a_project(&pool, "alice", "unlabelled", None).await;
    let agreed = a_project(&pool, "alice", "really done", Some("Done")).await;
    sql(
        &pool,
        &format!(
            "UPDATE nodes SET project_state = 'complete' WHERE id = '{}'",
            agreed.id.0
        ),
    )
    .await;
    // A label on a node that is not a Project is another rule's.
    let article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    sql(
        &pool,
        &format!("UPDATE nodes SET project_status = 'On hold' WHERE id = '{article}'"),
    )
    .await;
    // Someone else's, shared with alice: theirs to decide, and their words.
    let bobs = a_project(&pool, "bob", "bob paused", Some("Paused")).await;
    share(&pool, bobs.id.0, "alice").await;

    let alice = health(&pool, "alice").await;
    assert_eq!(
        subjects(&alice, rule),
        vec![done_ish.id.0, on_hold.id.0, done.id.0],
        "her own, by title"
    );
    let reading = |i: usize| {
        alice[&rule].items[i]
            .label_reading
            .clone()
            .expect("the fix buttons need the reading")
    };
    assert_eq!(reading(0).label, "Done, awaiting invoice");
    assert_eq!(reading(0).reads_as, ProjectState::Complete);
    assert_eq!(reading(0).state, ProjectState::Active);
    assert_eq!(reading(1).reads_as, ProjectState::Parked);
    assert_eq!(reading(2).reads_as, ProjectState::Complete);
    assert_eq!(alice[&rule].count, 3);
    assert_eq!(subjects(&alice, RuleId::StatusOnNonProject), vec![article]);

    let bob = health(&pool, "bob").await;
    assert_eq!(subjects(&bob, rule), vec![bobs.id.0], "his own only");

    let count = || async {
        PgDataHealthRepo::new(pool.clone())
            .counts_all()
            .await
            .expect("counts")
            .into_iter()
            .find(|c| c.rule == rule)
            .map(|c| c.count)
            .expect("the rule is counted")
    };
    assert_eq!(count().await, 4, "both accounts");

    // Each fix is a declaration: keep the state it has, or the one it reads as.
    declare(&pool, on_hold.id, ProjectState::Active, "alice").await;
    declare(&pool, done.id, ProjectState::Complete, "alice").await;
    let alice = health(&pool, "alice").await;
    assert_eq!(subjects(&alice, rule), vec![done_ish.id.0]);
    assert_eq!(count().await, 2);
    // Kept active once, it stays out even though its label still hints.
    assert_eq!(
        PgNodeRepo::new(pool.clone())
            .get(on_hold.id)
            .await
            .expect("get")
            .project_status
            .as_deref(),
        Some("On hold")
    );
}

/// Two declarations sent at once apply one after the other: the second
/// reads the state the first left, so History chains (each entry starts
/// where the one before ended) and the project ends in the state of the
/// last entry, dated no earlier than the entry before it. Without the row
/// lock both read "active" and History shows two changes from active.
#[sqlx::test(migrations = "../migrations")]
async fn two_declarations_at_once_apply_in_order(pool: PgPool) {
    for round in 0..10 {
        let p = a_project(&pool, "alice", &format!("raced {round}"), None).await;
        let (one, two) = (PgNodeRepo::new(pool.clone()), PgNodeRepo::new(pool.clone()));
        let (a, b) = (actor("alice"), actor("bob"));
        let (r1, r2) = tokio::join!(
            one.set_project_state(p.id, ProjectState::Parked, None, &a, false),
            two.set_project_state(p.id, ProjectState::Complete, None, &b, false),
        );
        r1.expect("first");
        r2.expect("second");

        let rows = state_rows(&pool, p.id.0).await;
        assert_eq!(rows.len(), 2, "round {round}: {rows:?}");
        let word = |i: usize, key: &str| rows[i].1[key].as_str().unwrap_or("?").to_string();
        assert_eq!(word(0, "from"), "active", "round {round}");
        assert_eq!(
            word(1, "from"),
            word(0, "to"),
            "round {round}: the second starts where the first ended"
        );
        let last = PgNodeRepo::new(pool.clone()).get(p.id).await.expect("get");
        assert_eq!(
            last.project_state.map(|s| s.as_str().to_string()),
            Some(word(1, "to")),
            "round {round}: the state is the last entry's"
        );
        // The date belongs to the write that landed last: not before the
        // History entry of the one that landed first.
        let first_entry: Timestamp = sqlx::query_scalar(
            "SELECT min(created_at) FROM activity_log \
             WHERE node_id = $1 AND action = 'project_state_changed'",
        )
        .bind(p.id.0)
        .fetch_one(&pool)
        .await
        .expect("first entry");
        assert!(
            last.project_state_at.expect("declared") >= first_entry,
            "round {round}"
        );
    }
}

/// An add to Focus and a close of the same project, sent at once by one
/// person, never leave an entry on the closed project: either the add
/// lands first and the close removes it, or the close lands first and the
/// add is refused. Without the lock in `FocusRepo::put` the add could read
/// the project as active, land after the close, and bring the project
/// back to Focus when it is re-opened.
#[sqlx::test(migrations = "../migrations")]
async fn an_add_to_focus_never_lands_beside_a_close(pool: PgPool) {
    for round in 0..10 {
        let p = a_project(&pool, "alice", &format!("add vs close {round}"), None).await;
        let (focus, nodes) = (
            PgFocusRepo::new(pool.clone()),
            PgNodeRepo::new(pool.clone()),
        );
        let who = actor("alice");
        let (added, closed) = tokio::join!(
            focus.put("alice", p.id, &WhyChange::Keep),
            nodes.set_project_state(p.id, ProjectState::Complete, None, &who, false),
        );
        closed.expect("the close always lands");
        if let Err(e) = &added {
            assert!(
                matches!(e, EmberTroveError::Validation(why) if why.contains("closed")),
                "round {round}: {e:?}"
            );
        }
        let left = scalar(
            &pool,
            &format!(
                "SELECT count(*) FROM project_focus WHERE node_id = '{}'",
                p.id.0
            ),
        )
        .await;
        assert_eq!(left, 0, "round {round}: no entry on a closed project");
    }
}

/// The repo refuses, with the reason, what may not be in Focus: its check
/// is the shared rule, on the row as it is when the entry is written.
#[sqlx::test(migrations = "../migrations")]
async fn the_focus_repo_refuses_what_the_list_would_hide(pool: PgPool) {
    let focus = PgFocusRepo::new(pool.clone());
    let parked = a_project(&pool, "alice", "parked", None).await;
    declare(&pool, parked.id, ProjectState::Parked, "alice").await;
    let cancelled = a_project(&pool, "alice", "cancelled", None).await;
    declare(&pool, cancelled.id, ProjectState::Cancelled, "alice").await;
    let archived = a_project(&pool, "alice", "archived", None).await;
    sql(
        &pool,
        &format!(
            "UPDATE nodes SET status = 'archived' WHERE id = '{}'",
            archived.id.0
        ),
    )
    .await;
    let article = create_node(&pool, "alice", "an article").await;
    for (node, reason) in [
        (parked.id, "a parked project can't be in Focus"),
        (cancelled.id, "a closed project can't be in Focus"),
        (archived.id, "an archived project can't be in Focus"),
        (article.id, "only Projects have a place in Focus"),
    ] {
        let refused = focus.put("alice", node, &why("now")).await;
        assert!(
            matches!(&refused, Err(EmberTroveError::Validation(why)) if why == reason),
            "{reason}: {refused:?}"
        );
    }
    let missing = focus
        .put(
            "alice",
            common::id::NodeId(uuid::Uuid::new_v4()),
            &WhyChange::Keep,
        )
        .await;
    assert!(matches!(missing, Err(EmberTroveError::NotFound(_))));
    assert_eq!(scalar(&pool, "SELECT count(*) FROM project_focus").await, 0);
}

/// Past the page cap the Data health rule still counts every project and
/// lists the first page, as the other rules do.
#[sqlx::test(migrations = "../migrations")]
async fn the_label_rule_counts_past_its_page(pool: PgPool) {
    use common::data_health::{ITEM_CAP, RuleId};
    let over = i64::try_from(ITEM_CAP).expect("a count") + 7;
    sqlx::query(
        "INSERT INTO nodes (owner_id, node_type, title, slug, body, metadata, status, \
                            project_status, project_state) \
         SELECT 'alice', 'project', 'held ' || lpad(i::text, 4, '0'), 'held-' || i, '', '{}', \
                'draft', CASE WHEN i % 2 = 0 THEN 'On hold' ELSE 'ON HOLD' END, 'active' \
         FROM generate_series(1, $1) i",
    )
    .bind(over)
    .execute(&pool)
    .await
    .expect("many projects");
    let report = health(&pool, "alice").await;
    let rule = &report[&RuleId::LabelReadsAsAnotherState];
    assert_eq!(rule.count, u64::try_from(over).expect("a count"));
    assert_eq!(rule.items.len(), ITEM_CAP);
    assert_eq!(rule.items[0].subject.label, "held 0001", "by title");
    // Each item shows its own label, as written.
    let reading = rule.items[0].label_reading.clone().expect("a reading");
    assert_eq!(reading.label, "ON HOLD");
    assert_eq!(reading.reads_as, ProjectState::Parked);
}

/// A damaged archive that names one id twice, as two kinds, still
/// restores: the first kind stays, and the state follows it, so the row
/// can't fail the "only a Project has a state" CHECK and take the whole
/// restore down with it.
#[sqlx::test(migrations = "../migrations")]
async fn a_restore_survives_an_id_named_twice_as_two_kinds(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let project = a_project(&pool, "alice", "a project", None).await;
    declare(&pool, project.id, ProjectState::Parked, "alice").await;
    let article = create_node(&pool, "alice", "an article").await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let mut damaged = serde_json::to_value(&data).expect("json");
    let nodes = damaged["nodes"].as_array_mut().expect("nodes");
    let find = |nodes: &Vec<serde_json::Value>, id: common::id::NodeId| {
        nodes
            .iter()
            .find(|n| n["id"] == serde_json::json!(id))
            .cloned()
            .expect("in the archive")
    };
    // The project's id again as an article, and the article's as a
    // complete project.
    let mut as_article = find(nodes, project.id);
    as_article["node_type"] = "article".into();
    as_article["project_state"] = serde_json::Value::Null;
    as_article["project_state_at"] = serde_json::Value::Null;
    let mut as_project = find(nodes, article.id);
    as_project["node_type"] = "project".into();
    as_project["project_state"] = "complete".into();
    nodes.push(as_article);
    nodes.push(as_project);
    let damaged: common::backup::BackupData =
        serde_json::from_value(damaged).expect("a damaged archive");

    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &damaged)
        .await
        .expect("it restores");
    tx.commit().await.unwrap();
    let p = repo.get(project.id).await.expect("restored");
    assert_eq!(p.node_type, NodeType::Project, "the first kind stays");
    assert_eq!(p.project_state, Some(ProjectState::Parked));
    let a = repo.get(article.id).await.expect("restored");
    assert_eq!(a.node_type, NodeType::Article);
    assert_eq!(a.project_state, None);
    assert_eq!(a.project_state_at, None);
}

// ── S6b + S6c: the cascade (#326) ────────────────────────────────────────────

use common::cascade::CascadePlan;
use common::id::NodeId as Nid;

// Fixture helpers; see `create_node`.
#[allow(clippy::expect_used)]
async fn grant(pool: &PgPool, node: Nid, to: &str, role: &str) {
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
         VALUES ($1, $2, $3::permission_role, 'test')",
    )
    .bind(node.0)
    .bind(to)
    .bind(role)
    .execute(pool)
    .await
    .expect("grant");
}

/// Give `child` the home `home` (a `contains` edge), as raw data.
async fn under(pool: &PgPool, home: Nid, child: Nid) {
    raw_edge(pool, home.0, child.0, "contains").await;
}

#[allow(clippy::expect_used)]
async fn preview(pool: &PgPool, id: Nid, state: ProjectState, who: &str) -> CascadePlan {
    PgNodeRepo::new(pool.clone())
        .cascade_preview(id, state, who)
        .await
        .expect("a plan")
}

async fn close(
    pool: &PgPool,
    id: Nid,
    state: ProjectState,
    who: &str,
    confirm: Option<&str>,
) -> Result<super::node::StateOutcome, EmberTroveError> {
    PgNodeRepo::new(pool.clone())
        .set_project_state(id, state, confirm, &actor(who), false)
        .await
}

#[allow(clippy::expect_used)]
async fn state_of(pool: &PgPool, id: Nid) -> String {
    sqlx::query_scalar("SELECT project_state FROM nodes WHERE id = $1")
        .bind(id.0)
        .fetch_one(pool)
        .await
        .expect("state")
}

/// A task's status, and whether it has a completion date.
#[allow(clippy::expect_used)]
async fn task_now(pool: &PgPool, id: uuid::Uuid) -> (String, bool) {
    sqlx::query_as("SELECT status::text, completed_at IS NOT NULL FROM node_tasks WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("task")
}

/// The stored `cascade_closed` entries of a node, oldest first.
#[allow(clippy::expect_used)]
async fn cascade_rows(pool: &PgPool, node: Nid) -> Vec<serde_json::Value> {
    sqlx::query_scalar(
        "SELECT metadata FROM activity_log \
         WHERE node_id = $1 AND action = 'cascade_closed' ORDER BY created_at",
    )
    .bind(node.0)
    .fetch_all(pool)
    .await
    .expect("cascade rows")
}

fn ids_in(value: &serde_json::Value) -> Vec<String> {
    let mut ids: Vec<String> = value
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.get("id").unwrap_or(v).as_str().unwrap_or("?").to_string())
        .collect();
    ids.sort();
    ids
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// A confirmed close does exactly what its preview said, and nothing
/// else: the sub-Projects take the state, the tasks still to do are
/// cancelled with no completion date, a done task keeps its own, the trash
/// is left alone, and History records each project's part. Unconfirmed, or
/// confirmed with another plan's token, nothing at all is written. Sent
/// again afterwards, it is quiet.
#[sqlx::test(migrations = "../migrations")]
async fn a_confirmed_close_does_exactly_what_its_preview_said(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let master = a_project(&pool, "alice", "master", None).await;
    let child = a_project(&pool, "alice", "child", None).await;
    let parked = a_project(&pool, "alice", "parked child", None).await;
    declare(&pool, parked.id, ProjectState::Parked, "alice").await;
    let deep = a_project(&pool, "alice", "grandchild", None).await;
    under(&pool, master.id, child.id).await;
    under(&pool, master.id, parked.id).await;
    under(&pool, child.id, deep.id).await;
    // Bob may edit the master: his task on it is someone else's to alice.
    grant(&pool, master.id, "bob", "editor").await;

    let open = raw_task(&pool, "alice", master.id.0, "open on master").await;
    let bobs = raw_task(&pool, "bob", master.id.0, "bob's, waiting").await;
    sql(
        &pool,
        &format!("UPDATE node_tasks SET status = 'waiting' WHERE id = '{bobs}'"),
    )
    .await;
    let done = raw_task(&pool, "alice", master.id.0, "already done").await;
    tasks
        .update(
            common::id::TaskId(done),
            "alice",
            status_req(TaskStatus::Done),
        )
        .await
        .expect("done");
    let dropped = raw_task(&pool, "alice", master.id.0, "already cancelled").await;
    sql(
        &pool,
        &format!("UPDATE node_tasks SET status = 'cancelled' WHERE id = '{dropped}'"),
    )
    .await;
    let trashed = raw_task(&pool, "alice", master.id.0, "in the trash").await;
    sql(
        &pool,
        &format!("UPDATE node_tasks SET deleted_at = now() WHERE id = '{trashed}'"),
    )
    .await;
    let on_child = raw_task(&pool, "alice", child.id.0, "on the child").await;
    let on_deep = raw_task(&pool, "alice", deep.id.0, "on the grandchild").await;

    let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    assert!(plan.closes_something() && plan.own_grant);
    assert_eq!(
        plan.projects
            .iter()
            .map(|p| p.title.as_str())
            .collect::<Vec<_>>(),
        ["child", "parked child", "grandchild"],
        "outermost first"
    );
    assert_eq!(plan.task_count(), 4);
    assert_eq!(plan.others_task_count(), 1, "bob's");
    assert!(plan.skipped.is_empty());
    assert_eq!(plan.token.len(), 64, "a sha-256, in hex");

    // Unconfirmed, and confirmed with something else: 412, nothing moves.
    for confirm in [None, Some("another-plan"), Some("")] {
        let refused = close(&pool, master.id, ProjectState::Complete, "alice", confirm).await;
        assert!(
            matches!(refused, Err(EmberTroveError::PreconditionFailed(_))),
            "{confirm:?}: {refused:?}"
        );
    }
    assert_eq!(state_of(&pool, master.id).await, "active");
    assert_eq!(state_of(&pool, child.id).await, "active");
    assert_eq!(task_now(&pool, open).await.0, "open");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM activity_log WHERE action = 'cascade_closed'"
        )
        .await,
        0
    );
    // The token of "complete" does not confirm "cancelled".
    let refused = close(
        &pool,
        master.id,
        ProjectState::Cancelled,
        "alice",
        Some(&plan.token),
    )
    .await;
    assert!(matches!(
        refused,
        Err(EmberTroveError::PreconditionFailed(_))
    ));

    let outcome = close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    assert!(outcome.wrote);
    assert_eq!(outcome.node.project_state, Some(ProjectState::Complete));
    let touched = |list: &[super::node::Touched]| {
        let mut ids: Vec<String> = list.iter().map(|t| t.id.to_string()).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    assert_eq!(
        touched(&outcome.closed),
        sorted(vec![
            child.id.to_string(),
            parked.id.to_string(),
            deep.id.to_string()
        ])
    );
    assert_eq!(
        touched(&outcome.cancelled_on),
        sorted(vec![
            master.id.to_string(),
            child.id.to_string(),
            deep.id.to_string()
        ])
    );
    assert!(outcome.closed.iter().all(|t| t.owner_id == "alice"));
    // A task's event goes to its own owner's hooks: bob's on the master.
    let hears = |node: Nid| {
        let mut owners: Vec<&str> = outcome
            .cancelled_on
            .iter()
            .filter(|t| t.id == node)
            .map(|t| t.owner_id.as_str())
            .collect();
        owners.sort_unstable();
        owners
    };
    assert_eq!(hears(master.id), ["alice", "bob"]);
    assert_eq!(hears(child.id), ["alice"]);

    for p in [master.id, child.id, parked.id, deep.id] {
        assert_eq!(state_of(&pool, p).await, "complete");
    }
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM nodes WHERE project_state = 'complete' AND project_state_at IS NULL").await,
        0,
        "each was declared, now"
    );
    // Cancelled, never done: no completion date it did not earn.
    for t in [open, bobs, on_child, on_deep] {
        assert_eq!(task_now(&pool, t).await, ("cancelled".to_string(), false));
    }
    assert_eq!(task_now(&pool, done).await, ("done".to_string(), true));
    assert_eq!(task_now(&pool, dropped).await.0, "cancelled");
    assert_eq!(
        task_now(&pool, trashed).await.0,
        "open",
        "the trash is not touched"
    );

    // History: the master's record names every sub-Project (by id) and
    // its own tasks; each child's names the master and its own tasks.
    let on_master = cascade_rows(&pool, master.id).await;
    assert_eq!(on_master.len(), 1);
    assert_eq!(on_master[0]["state"], "complete");
    assert!(on_master[0].get("root").is_none());
    assert_eq!(
        ids_in(&on_master[0]["sub_projects"]),
        sorted(vec![
            child.id.to_string(),
            parked.id.to_string(),
            deep.id.to_string()
        ])
    );
    assert_eq!(
        ids_in(&on_master[0]["tasks"]),
        sorted(vec![open.to_string(), bobs.to_string()])
    );
    assert_eq!(on_master[0]["actor_name"], "Alice");
    let on_the_child = cascade_rows(&pool, child.id).await;
    assert_eq!(on_the_child.len(), 1);
    assert_eq!(on_the_child[0]["root"], serde_json::json!(master.id));
    assert_eq!(ids_in(&on_the_child[0]["tasks"]), [on_child.to_string()]);
    assert!(on_the_child[0].get("sub_projects").is_none());
    // A project that closed with no task of its own is still recorded.
    assert_eq!(cascade_rows(&pool, parked.id).await.len(), 1);
    // And each one's own state change, from the state it had.
    let changes = state_rows(&pool, parked.id.0).await;
    let last = &changes[changes.len() - 1].1;
    assert_eq!(
        (last["from"].as_str(), last["to"].as_str()),
        (Some("parked"), Some("complete"))
    );
    assert_eq!(state_rows(&pool, child.id.0).await.len(), 1);

    // Nothing is left to close, and the same request again is quiet: no
    // error for a token that has done its work, and nothing new written.
    assert!(
        !preview(&pool, master.id, ProjectState::Complete, "alice")
            .await
            .closes_something()
    );
    let entries = scalar(&pool, "SELECT count(*) FROM activity_log").await;
    let again = close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("a retry is quiet");
    assert!(!again.wrote);
    assert!(again.closed.is_empty() && again.cancelled_on.is_empty());
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM activity_log").await,
        entries
    );
}

/// The catch-up is asked for, never forced (owner decision, 2026-11-14):
/// declaring the state a closed project already has, without a token,
/// stays the no-op it was, whatever is open under it. With the plan's
/// token it closes that.
#[sqlx::test(migrations = "../migrations")]
async fn the_same_state_again_catches_up_only_when_confirmed(pool: PgPool) {
    let master = a_project(&pool, "alice", "closed before the cascade", None).await;
    declare(&pool, master.id, ProjectState::Cancelled, "alice").await;
    // What a release before the cascade could leave behind, or a later
    // move: an open task, and an open sub-Project.
    let left = raw_task(&pool, "alice", master.id.0, "left open").await;
    let child = a_project(&pool, "alice", "moved under it", None).await;
    under(&pool, master.id, child.id).await;
    let before = scalar(&pool, "SELECT count(*) FROM activity_log").await;

    let kept = close(&pool, master.id, ProjectState::Cancelled, "alice", None)
        .await
        .expect("a repeat needs no confirmation");
    assert!(!kept.wrote);
    assert_eq!(task_now(&pool, left).await.0, "open");
    assert_eq!(state_of(&pool, child.id).await, "active");
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM activity_log").await,
        before
    );

    let plan = preview(&pool, master.id, ProjectState::Cancelled, "alice").await;
    assert!(plan.closes_something());
    let caught = close(
        &pool,
        master.id,
        ProjectState::Cancelled,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    assert!(!caught.wrote, "the master itself was not written");
    assert_eq!(caught.closed.len(), 1);
    assert_eq!(
        task_now(&pool, left).await,
        ("cancelled".to_string(), false)
    );
    assert_eq!(state_of(&pool, child.id).await, "cancelled");
    assert_eq!(cascade_rows(&pool, master.id).await.len(), 1);
    assert_eq!(
        state_rows(&pool, master.id.0).await.len(),
        1,
        "the master's state did not change again"
    );

    // A catch-up's token is for a master that is still closed. Re-opened
    // meanwhile, the same token would close it again: refused instead.
    let later = raw_task(&pool, "alice", master.id.0, "added later").await;
    let shown = preview(&pool, master.id, ProjectState::Cancelled, "alice").await;
    assert!(shown.is_catch_up());
    close(&pool, master.id, ProjectState::Active, "alice", None)
        .await
        .expect("re-opened");
    let r = close(
        &pool,
        master.id,
        ProjectState::Cancelled,
        "alice",
        Some(&shown.token),
    )
    .await;
    assert!(
        matches!(r, Err(EmberTroveError::PreconditionFailed(_))),
        "{r:?}"
    );
    assert_eq!(state_of(&pool, master.id).await, "active");
    assert_eq!(task_now(&pool, later).await.0, "open");
    let again = preview(&pool, master.id, ProjectState::Cancelled, "alice").await;
    assert!(!again.is_catch_up());
    close(
        &pool,
        master.id,
        ProjectState::Cancelled,
        "alice",
        Some(&again.token),
    )
    .await
    .expect("confirmed as what it is: a close");
    assert_eq!(state_rows(&pool, master.id.0).await.len(), 3);

    // A catch-up that only cancels a task on a sub-Project is recorded
    // there, with where it came from. The master gets no empty entry.
    let on_master_before = cascade_rows(&pool, master.id).await.len();
    let late = raw_task(&pool, "alice", child.id.0, "added to the closed child").await;
    let plan = preview(&pool, master.id, ProjectState::Cancelled, "alice").await;
    close(
        &pool,
        master.id,
        ProjectState::Cancelled,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    assert_eq!(task_now(&pool, late).await.0, "cancelled");
    assert_eq!(
        cascade_rows(&pool, master.id).await.len(),
        on_master_before,
        "no new entry on the master"
    );
    let on_child = cascade_rows(&pool, child.id).await;
    let last = on_child.last().expect("the child's entry");
    assert_eq!(last["root"], serde_json::json!(master.id));
    assert_eq!(ids_in(&last["tasks"]), [late.to_string()]);
}

/// The cascade acts only through the declaring person's own grants
/// (§14). A sub-Project they may only view stays open, with everything
/// under it, and is named to them; one they can't see is not in the plan
/// at all. One shared with them for editing closes, and its owner's
/// tasks are cancelled and counted as someone else's. The admin role
/// extends none of it.
#[sqlx::test(migrations = "../migrations")]
async fn the_cascade_stays_inside_the_actors_own_grants(pool: PgPool) {
    let master = a_project(&pool, "alice", "master", None).await;
    let viewed = a_project(&pool, "bob", "bob's, shared for viewing", None).await;
    grant(&pool, viewed.id, "alice", "viewer").await;
    let hidden = a_project(&pool, "carol", "carol's private project", None).await;
    let edited = a_project(&pool, "dave", "dave's, shared for editing", None).await;
    grant(&pool, edited.id, "alice", "editor").await;
    // Alice's own project, but under bob's, which stays open.
    let below = a_project(&pool, "alice", "alice's, under bob's", None).await;
    for child in [viewed.id, hidden.id, edited.id] {
        under(&pool, master.id, child).await;
    }
    under(&pool, viewed.id, below.id).await;
    let on_master = raw_task(&pool, "alice", master.id.0, "on the master").await;
    let on_viewed = raw_task(&pool, "bob", viewed.id.0, "bob's task").await;
    let on_hidden = raw_task(&pool, "carol", hidden.id.0, "carol's task").await;
    let on_edited = raw_task(&pool, "dave", edited.id.0, "dave's task").await;
    let on_below = raw_task(&pool, "alice", below.id.0, "alice's, under bob's").await;

    // An admin with no grant of their own: every node is theirs to open,
    // none is theirs to cascade over, and none is named to them here.
    let for_admin = preview(&pool, master.id, ProjectState::Complete, "root").await;
    assert!(!for_admin.own_grant);
    assert!(!for_admin.closes_something());
    assert!(for_admin.skipped.is_empty(), "{:?}", for_admin.skipped);

    let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    assert_eq!(
        plan.projects.iter().map(|p| p.id).collect::<Vec<_>>(),
        [edited.id]
    );
    assert_eq!(
        plan.skipped
            .iter()
            .map(|s| s.title.as_str())
            .collect::<Vec<_>>(),
        ["bob's, shared for viewing"]
    );
    let text = serde_json::to_string(&plan).expect("json");
    assert!(
        !text.contains("carol"),
        "a hidden project is not named: {text}"
    );
    assert!(!text.contains(&hidden.id.to_string()));
    assert!(
        !text.contains(&below.id.to_string()),
        "nor what is under a skipped one"
    );
    assert_eq!(plan.task_count(), 2);
    assert_eq!(plan.others_task_count(), 1, "dave's");

    close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    assert_eq!(state_of(&pool, master.id).await, "complete");
    assert_eq!(state_of(&pool, edited.id).await, "complete");
    for stays in [viewed.id, hidden.id, below.id] {
        assert_eq!(state_of(&pool, stays).await, "active");
    }
    assert_eq!(task_now(&pool, on_master).await.0, "cancelled");
    assert_eq!(task_now(&pool, on_edited).await.0, "cancelled");
    for stays in [on_viewed, on_hidden, on_below] {
        assert_eq!(task_now(&pool, stays).await.0, "open");
    }
    // The skipped ones are still there to be told about, and are not a
    // reason to ask again.
    let after = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    assert!(!after.closes_something());
    assert_eq!(after.skipped.len(), 1);
    // Once bob closes his, nothing of it "stays open": it is not listed,
    // and alice's project under it is still not hers to close from here.
    sql(
        &pool,
        &format!(
            "UPDATE nodes SET project_state = 'cancelled' WHERE id = '{}'",
            viewed.id.0
        ),
    )
    .await;
    let after = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    assert!(after.skipped.is_empty(), "{:?}", after.skipped);
    assert!(!after.closes_something());

    // An admin closing someone's project: the state is theirs to set, and
    // nothing under it moves, confirmed or not.
    let theirs = a_project(&pool, "erin", "erin's master", None).await;
    let her_task = raw_task(&pool, "erin", theirs.id.0, "erin's task").await;
    let her_child = a_project(&pool, "erin", "erin's child", None).await;
    under(&pool, theirs.id, her_child.id).await;
    let by_admin = close(&pool, theirs.id, ProjectState::Cancelled, "root", None)
        .await
        .expect("nothing of the admin's own to confirm");
    assert!(by_admin.wrote && by_admin.closed.is_empty());
    assert_eq!(state_of(&pool, theirs.id).await, "cancelled");
    assert_eq!(state_of(&pool, her_child.id).await, "active");
    assert_eq!(task_now(&pool, her_task).await.0, "open");
}

/// The token stands for one plan. When what would close has changed since
/// it was shown (a new task, a new sub-Project, one moved away), the
/// close is refused and nothing is written. A rename changes nothing that
/// would close, so it does not.
#[sqlx::test(migrations = "../migrations")]
async fn a_plan_that_no_longer_holds_is_refused(pool: PgPool) {
    let master = a_project(&pool, "alice", "master", None).await;
    let child = a_project(&pool, "alice", "child", None).await;
    under(&pool, master.id, child.id).await;
    let task = raw_task(&pool, "alice", master.id.0, "a task").await;
    let stale = |pool: PgPool, token: String| async move {
        let r = close(
            &pool,
            master.id,
            ProjectState::Complete,
            "alice",
            Some(&token),
        )
        .await;
        assert!(
            matches!(r, Err(EmberTroveError::PreconditionFailed(_))),
            "{r:?}"
        );
        assert_eq!(
            state_of(&pool, master.id).await,
            "active",
            "nothing written"
        );
    };

    // A task added after the plan was shown.
    let shown = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    raw_task(&pool, "alice", child.id.0, "added meanwhile").await;
    stale(pool.clone(), shown.token).await;

    // A sub-Project added.
    let shown = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    let late = a_project(&pool, "alice", "a late child", None).await;
    under(&pool, child.id, late.id).await;
    stale(pool.clone(), shown.token).await;

    // One moved away.
    let shown = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    sql(
        &pool,
        &format!("DELETE FROM edges WHERE target_id = '{}'", late.id.0),
    )
    .await;
    stale(pool.clone(), shown.token).await;

    // One parked meanwhile: it would close from a different state.
    let shown = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    declare(&pool, child.id, ProjectState::Parked, "alice").await;
    stale(pool.clone(), shown.token).await;

    // A task that got done meanwhile is one task fewer.
    let shown = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    PgTaskRepo::new(pool.clone())
        .update(
            common::id::TaskId(task),
            "alice",
            status_req(TaskStatus::Done),
        )
        .await
        .expect("done");
    stale(pool.clone(), shown.token).await;

    // Renamed things are the same things.
    let shown = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    sql(&pool, "UPDATE node_tasks SET title = title || ', renamed'").await;
    sql(
        &pool,
        &format!(
            "UPDATE nodes SET title = 'child, renamed' WHERE id = '{}'",
            child.id.0
        ),
    )
    .await;
    close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&shown.token),
    )
    .await
    .expect("the same plan");
    assert_eq!(state_of(&pool, child.id).await, "complete");
    assert_eq!(task_now(&pool, task).await, ("done".to_string(), true));
}

/// History is read by everyone who can view its node. A cascade's entry
/// stores other nodes by id, and each reader is given the titles of those
/// they can view: the others are left out, uncounted, and a reader who
/// can't view the master is not told a sub-Project's closing came from
/// one.
#[sqlx::test(migrations = "../migrations")]
async fn history_names_other_nodes_only_to_a_reader_who_can_view_them(pool: PgPool) {
    use super::activity::{ActivityRepo, PgActivityRepo};
    let repo = PgNodeRepo::new(pool.clone());
    let master = a_project(&pool, "alice", "alice's master", None).await;
    let shared = a_project(&pool, "dave", "dave's project", None).await;
    grant(&pool, shared.id, "alice", "editor").await;
    let own = a_project(&pool, "alice", "alice's child", None).await;
    under(&pool, master.id, shared.id).await;
    under(&pool, master.id, own.id).await;
    // Eve may view the master and alice's child, not dave's project.
    grant(&pool, master.id, "eve", "viewer").await;
    grant(&pool, own.id, "eve", "viewer").await;

    let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");

    let shown_to = |reader: Option<&'static str>, node: Nid| {
        let (repo, pool) = (&repo, pool.clone());
        async move {
            let entry = PgActivityRepo::new(pool)
                .list(node, 50, None)
                .await
                .expect("history")
                .into_iter()
                .find(|e| e.action == common::activity::ActivityAction::CascadeClosed)
                .expect("the cascade's entry");
            let ids = common::cascade::referenced_nodes(&entry.metadata);
            let titles = repo.visible_titles(&ids, reader).await.expect("titles");
            common::cascade::presented(&entry.metadata, &titles)
        }
    };
    let titles = |entry: &serde_json::Value| {
        let mut t: Vec<String> = entry["sub_projects"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p["title"].as_str().unwrap_or("?").to_string())
            .collect();
        t.sort();
        t
    };

    let for_alice = shown_to(Some("alice"), master.id).await.expect("shown");
    assert_eq!(titles(&for_alice), ["alice's child", "dave's project"]);
    let for_eve = shown_to(Some("eve"), master.id).await.expect("shown");
    assert_eq!(titles(&for_eve), ["alice's child"]);
    let text = for_eve.to_string();
    assert!(!text.contains("dave"), "{text}");
    assert!(
        !text.contains(&shared.id.to_string()),
        "not even its id: {text}"
    );
    assert_eq!(
        common::cascade::summary(&for_eve).as_deref(),
        Some("1 sub-project"),
        "the hidden one is not in the count"
    );
    // An admin may read every node, so every title.
    let for_admin = shown_to(None, master.id).await.expect("shown");
    assert_eq!(titles(&for_admin).len(), 2);

    // On dave's project: dave can't view alice's master, and is not told
    // there is one. No task of his was cancelled, so the entry has nothing
    // for him and he is not shown it; his project's own state change says
    // what happened to it. Alice is shown where it came from.
    assert_eq!(shown_to(Some("dave"), shared.id).await, None);
    let for_alice = shown_to(Some("alice"), shared.id).await.expect("shown");
    assert_eq!(for_alice["root"]["title"], "alice's master");
    // With a task of his cancelled, he is shown that, and still no master.
    let second = a_project(&pool, "alice", "alice's second master", None).await;
    let his = a_project(&pool, "dave", "dave's second project", None).await;
    grant(&pool, his.id, "alice", "editor").await;
    under(&pool, second.id, his.id).await;
    raw_task(&pool, "dave", his.id.0, "dave's task").await;
    let plan = preview(&pool, second.id, ProjectState::Cancelled, "alice").await;
    close(
        &pool,
        second.id,
        ProjectState::Cancelled,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    let for_dave = shown_to(Some("dave"), his.id).await.expect("his task");
    assert!(for_dave.get("root").is_none(), "{for_dave}");
    assert!(!for_dave.to_string().contains(&second.id.to_string()));
    assert_eq!(
        common::cascade::summary(&for_dave).as_deref(),
        Some("1 task")
    );
}

/// The cascade removes the declaring person's own Focus entries on what
/// it closes, as closing one project does (§10), and nobody else's.
#[sqlx::test(migrations = "../migrations")]
async fn a_cascade_removes_the_actors_own_focus_entries_on_what_it_closes(pool: PgPool) {
    let focus = PgFocusRepo::new(pool.clone());
    let master = a_project(&pool, "alice", "master", None).await;
    let child = a_project(&pool, "dave", "dave's child", None).await;
    grant(&pool, child.id, "alice", "editor").await;
    under(&pool, master.id, child.id).await;
    for p in [master.id, child.id] {
        focus.put("alice", p, &WhyChange::Keep).await.unwrap();
    }
    focus
        .put("dave", child.id, &why("dave's reason"))
        .await
        .unwrap();

    let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM project_focus WHERE subject_id = 'alice'"
        )
        .await,
        0
    );
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM project_focus WHERE subject_id = 'dave'"
        )
        .await,
        1,
        "hidden while it is closed, and his to keep"
    );
    // Nothing in History says whose Focus it was in.
    let all: Vec<serde_json::Value> = sqlx::query_scalar("SELECT metadata FROM activity_log")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(
        all.iter()
            .all(|m| !m.to_string().to_lowercase().contains("focus"))
    );
}

/// S6c: reopening affects the master alone, and a sub-Project can't be
/// made active, or leave a closed state, while its master is closed.
#[sqlx::test(migrations = "../migrations")]
async fn a_sub_project_is_not_reopened_under_a_closed_master(pool: PgPool) {
    let repo = PgNodeRepo::new(pool.clone());
    let master = a_project(&pool, "alice", "master", None).await;
    let child = a_project(&pool, "alice", "child", None).await;
    under(&pool, master.id, child.id).await;
    let task = raw_task(&pool, "alice", child.id.0, "a task").await;
    let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
    close(
        &pool,
        master.id,
        ProjectState::Complete,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");

    let refused = |r: Result<super::node::StateOutcome, EmberTroveError>| matches!(&r, Err(EmberTroveError::Validation(why)) if why == common::cascade::MASTER_IS_CLOSED);
    // Neither active nor parked (owner decision, 2026-11-14).
    for to in [ProjectState::Active, ProjectState::Parked] {
        let r = close(&pool, child.id, to, "alice", None).await;
        assert!(refused(r), "{to:?}");
    }
    assert_eq!(state_of(&pool, child.id).await, "complete");
    // What re-opens nothing is allowed: a repeat, and the other closed state.
    close(&pool, child.id, ProjectState::Complete, "alice", None)
        .await
        .expect("a repeat");
    close(&pool, child.id, ProjectState::Cancelled, "alice", None)
        .await
        .expect("still closed");

    // Reopening the master affects the master alone.
    let reopened = close(&pool, master.id, ProjectState::Active, "alice", None)
        .await
        .expect("the master re-opens");
    assert!(reopened.closed.is_empty());
    assert_eq!(state_of(&pool, child.id).await, "cancelled");
    assert_eq!(task_now(&pool, task).await.0, "cancelled");
    // Now the child may be re-opened, deliberately.
    close(&pool, child.id, ProjectState::Active, "alice", None)
        .await
        .expect("its master is active");

    // An open project given a closed master as its home is allowed (owner
    // decision): it may be set aside there, and not made active from that.
    let closed = a_project(&pool, "alice", "a closed master", None).await;
    declare(&pool, closed.id, ProjectState::Complete, "alice").await;
    let moved = a_project(&pool, "alice", "moved under it", None).await;
    under(&pool, closed.id, moved.id).await;
    close(&pool, moved.id, ProjectState::Parked, "alice", None)
        .await
        .expect("setting aside re-opens nothing");
    let r = close(&pool, moved.id, ProjectState::Active, "alice", None).await;
    assert!(refused(r), "made active under a closed master");

    // A home that is an Area closes nothing.
    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    let in_area = a_project(&pool, "alice", "in an area", None).await;
    raw_edge(&pool, area, in_area.id.0, "contains").await;
    declare(&pool, in_area.id, ProjectState::Complete, "alice").await;
    close(&pool, in_area.id, ProjectState::Active, "alice", None)
        .await
        .expect("an Area is never closed");

    // A master its editor can't view: they are not told it is closed, so
    // they are not refused (and could do nothing about it).
    let theirs = a_project(&pool, "bob", "bob's, under alice's closed master", None).await;
    declare(&pool, theirs.id, ProjectState::Complete, "bob").await;
    under(&pool, closed.id, theirs.id).await;
    close(&pool, theirs.id, ProjectState::Active, "bob", None)
        .await
        .expect("a hidden master refuses nothing");
    // An admin reads every node, so the master is not hidden from them
    // and they are held to the rule like anyone who can view it.
    declare(&pool, theirs.id, ProjectState::Complete, "bob").await;
    let by_admin = repo
        .set_project_state(theirs.id, ProjectState::Active, None, &actor("root"), true)
        .await;
    assert!(refused(by_admin), "an admin is not the one exception");
    // Once bob can view it, he is told.
    grant(&pool, closed.id, "bob", "viewer").await;
    let r = close(&pool, theirs.id, ProjectState::Active, "bob", None).await;
    assert!(refused(r));
    assert_eq!(
        repo.get(theirs.id).await.expect("get").project_state,
        Some(ProjectState::Complete)
    );
}

/// Two confirmed closes of one master, sent at once (a double click, two
/// tabs): the cascade runs once. The second finds nothing left to close
/// and is quiet.
#[sqlx::test(migrations = "../migrations")]
async fn two_confirmed_closes_at_once_cascade_once(pool: PgPool) {
    for round in 0..10 {
        let master = a_project(&pool, "alice", &format!("raced master {round}"), None).await;
        let child = a_project(&pool, "alice", &format!("raced child {round}"), None).await;
        under(&pool, master.id, child.id).await;
        let task = raw_task(&pool, "alice", child.id.0, "a task").await;
        let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
        let (one, two) = tokio::join!(
            close(
                &pool,
                master.id,
                ProjectState::Complete,
                "alice",
                Some(&plan.token)
            ),
            close(
                &pool,
                master.id,
                ProjectState::Complete,
                "alice",
                Some(&plan.token)
            ),
        );
        one.expect("first");
        two.expect("second");
        assert_eq!(state_of(&pool, child.id).await, "complete", "round {round}");
        assert_eq!(task_now(&pool, task).await.0, "cancelled");
        assert_eq!(
            cascade_rows(&pool, master.id).await.len(),
            1,
            "round {round}"
        );
        assert_eq!(
            cascade_rows(&pool, child.id).await.len(),
            1,
            "round {round}"
        );
        assert_eq!(
            state_rows(&pool, child.id.0).await.len(),
            1,
            "round {round}"
        );
    }
}

/// A close and a change to a sub-Project, sent at once, apply one after
/// the other: either the child changed first and the close is refused
/// (its plan no longer holds), or the close landed first and the child's
/// re-opening is refused. Never a closed master over a child that was
/// re-opened under it.
#[sqlx::test(migrations = "../migrations")]
async fn a_close_and_a_childs_change_never_interleave(pool: PgPool) {
    for round in 0..10 {
        let master = a_project(&pool, "alice", &format!("m {round}"), None).await;
        let child = a_project(&pool, "alice", &format!("c {round}"), None).await;
        under(&pool, master.id, child.id).await;
        declare(&pool, child.id, ProjectState::Complete, "alice").await;
        let task = raw_task(&pool, "alice", master.id.0, "a task").await;
        let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
        let (closed, reopened) = tokio::join!(
            close(
                &pool,
                master.id,
                ProjectState::Complete,
                "alice",
                Some(&plan.token)
            ),
            close(&pool, child.id, ProjectState::Active, "alice", None),
        );
        match (&closed, &reopened) {
            // The child re-opened first: it is now something the plan
            // would close, so the plan no longer holds.
            (Err(EmberTroveError::PreconditionFailed(_)), Ok(_)) => {
                assert_eq!(state_of(&pool, master.id).await, "active", "round {round}");
                assert_eq!(task_now(&pool, task).await.0, "open");
            }
            // The close landed first: the child stays closed.
            (Ok(_), Err(EmberTroveError::Validation(_))) => {
                assert_eq!(state_of(&pool, child.id).await, "complete", "round {round}");
            }
            other => panic!("round {round}: {other:?}"),
        }
    }
}

/// A Focus add on a sub-Project and a close of its master, at once: no
/// entry of the actor's is left on the closed child (it would bring the
/// child back to Focus when it is re-opened).
#[sqlx::test(migrations = "../migrations")]
async fn a_focus_add_never_lands_beside_a_cascade(pool: PgPool) {
    for round in 0..10 {
        let master = a_project(&pool, "alice", &format!("m {round}"), None).await;
        let child = a_project(&pool, "alice", &format!("c {round}"), None).await;
        under(&pool, master.id, child.id).await;
        let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;
        let focus = PgFocusRepo::new(pool.clone());
        let (closed, added) = tokio::join!(
            close(
                &pool,
                master.id,
                ProjectState::Complete,
                "alice",
                Some(&plan.token)
            ),
            focus.put("alice", child.id, &WhyChange::Keep),
        );
        closed.expect("the close lands");
        if let Err(e) = &added {
            assert!(
                matches!(e, EmberTroveError::Validation(_)),
                "round {round}: {e:?}"
            );
        }
        assert_eq!(state_of(&pool, child.id).await, "complete");
        assert_eq!(
            scalar(
                &pool,
                &format!(
                    "SELECT count(*) FROM project_focus WHERE node_id = '{}'",
                    child.id.0
                )
            )
            .await,
            0,
            "round {round}"
        );
    }
}

/// A close and other multi-row writers at once (a task reorder over the
/// same tasks, the purge of an account whose project is in the tree):
/// all three finish. They take node rows, then task rows, each in id
/// order (`a_reorder_takes_its_rows_in_id_order`), so they queue rather
/// than deadlock.
#[sqlx::test(migrations = "../migrations")]
async fn a_cascade_runs_beside_a_reorder_and_a_purge(pool: PgPool) {
    use super::account::{AccountRepo, PgAccountRepo};
    for round in 0..10 {
        let master = a_project(&pool, "alice", &format!("m {round}"), None).await;
        let gone = format!("leaver-{round}");
        let theirs = a_project(&pool, &gone, &format!("theirs {round}"), None).await;
        grant(&pool, theirs.id, "alice", "editor").await;
        under(&pool, master.id, theirs.id).await;
        let mut ids = Vec::new();
        for n in 0..12 {
            let node = if n % 2 == 0 { master.id } else { theirs.id };
            ids.push(raw_task(&pool, "alice", node.0, &format!("t{n}")).await);
        }
        let plan = preview(&pool, master.id, ProjectState::Cancelled, "alice").await;
        let order: Vec<(common::id::TaskId, i32)> = ids
            .iter()
            .rev()
            .enumerate()
            .map(|(i, id)| (common::id::TaskId(*id), i32::try_from(i).unwrap_or(0)))
            .collect();
        let (tasks, accounts) = (
            PgTaskRepo::new(pool.clone()),
            PgAccountRepo::new(pool.clone()),
        );
        let (closed, reordered, purged) = tokio::join!(
            close(
                &pool,
                master.id,
                ProjectState::Cancelled,
                "alice",
                Some(&plan.token)
            ),
            tasks.reorder(&order, Some("alice")),
            accounts.purge(&gone, None),
        );
        reordered.expect("the reorder finishes");
        purged.expect("the purge finishes");
        // The purge may take the sub-Project away first: the plan then no
        // longer holds, which is a 412, not a failure.
        match closed {
            Ok(_) => assert_eq!(
                state_of(&pool, master.id).await,
                "cancelled",
                "round {round}"
            ),
            Err(EmberTroveError::PreconditionFailed(_)) => {
                assert_eq!(state_of(&pool, master.id).await, "active", "round {round}");
            }
            Err(other) => panic!("round {round}: {other:?}"),
        }
    }
}

/// A state write does not wait for ever on a row something else holds. It
/// holds the tree's lock while it waits, and every other state write
/// queues behind that, so it gives up, writes nothing, and says to try
/// again (409).
#[sqlx::test(migrations = "../migrations")]
async fn a_state_write_gives_up_on_a_row_held_too_long(pool: PgPool) {
    let p = a_project(&pool, "alice", "held", None).await;
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM nodes WHERE id = $1 FOR UPDATE")
        .bind(p.id.0)
        .execute(&mut *holder)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let r = close(&pool, p.id, ProjectState::Parked, "alice", None).await;
    assert!(
        matches!(&r, Err(EmberTroveError::AlreadyExists(why)) if why.contains("try again")),
        "{r:?}"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    holder.rollback().await.unwrap();
    // Released: it goes through, and the tree's lock was not left held.
    close(&pool, p.id, ProjectState::Parked, "alice", None)
        .await
        .expect("after the holder let go");

    // The same answer when it is the tree's lock that is held (an edge
    // write that is stuck): 409, never a 500.
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ember.edges.contains'))")
        .execute(&mut *holder)
        .await
        .unwrap();
    let r = close(&pool, p.id, ProjectState::Active, "alice", None).await;
    assert!(
        matches!(&r, Err(EmberTroveError::AlreadyExists(why)) if why.contains("try again")),
        "{r:?}"
    );
    holder.rollback().await.unwrap();

    // Parking or re-opening reaches nothing below the project, so it does
    // not wait for a sub-Project or a task someone else holds.
    let child = a_project(&pool, "alice", "held child", None).await;
    under(&pool, p.id, child.id).await;
    let task = raw_task(&pool, "alice", p.id.0, "held task").await;
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM nodes WHERE id = $1 FOR UPDATE")
        .bind(child.id.0)
        .execute(&mut *holder)
        .await
        .unwrap();
    sqlx::query("SELECT 1 FROM node_tasks WHERE id = $1 FOR UPDATE")
        .bind(task)
        .execute(&mut *holder)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    close(&pool, p.id, ProjectState::Active, "alice", None)
        .await
        .expect("nothing under it is needed");
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    holder.rollback().await.unwrap();
}

/// A reorder takes its task rows in id order whatever order the request
/// lists them in, as the cascade does. In request order, a reorder and a
/// cascade over the same tasks could each hold a row the other wants.
#[sqlx::test(migrations = "../migrations")]
async fn a_reorder_takes_its_rows_in_id_order(pool: PgPool) {
    let p = a_project(&pool, "alice", "reordered", None).await;
    let mut ids = [
        raw_task(&pool, "alice", p.id.0, "one").await,
        raw_task(&pool, "alice", p.id.0, "two").await,
    ];
    ids.sort();
    let [first, second] = ids;
    // Someone holds the later row; the request names it first.
    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM node_tasks WHERE id = $1 FOR UPDATE")
        .bind(second)
        .execute(&mut *holder)
        .await
        .unwrap();
    let reordering = {
        let pool = pool.clone();
        tokio::spawn(async move {
            let order = [
                (common::id::TaskId(second), 0),
                (common::id::TaskId(first), 1),
            ];
            PgTaskRepo::new(pool).reorder(&order, Some("alice")).await
        })
    };
    let mut waiting = 0;
    for _ in 0..400 {
        waiting = scalar(
            &pool,
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .await;
        if waiting > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(waiting, 1, "the reorder never waited");
    // It waits for the later row while already holding the earlier one.
    let free = sqlx::query("SELECT 1 FROM node_tasks WHERE id = $1 FOR UPDATE NOWAIT")
        .bind(first)
        .execute(&pool)
        .await;
    assert!(free.is_err(), "the earlier row was not taken first");
    holder.rollback().await.unwrap();
    reordering.await.expect("join").expect("the reorder lands");
    let order: Vec<uuid::Uuid> =
        sqlx::query_scalar("SELECT id FROM node_tasks WHERE node_id = $1 ORDER BY sort_order")
            .bind(p.id.0)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(order, [second, first]);
}

/// Data health lists the reader's closed projects with something still
/// open on or directly under them, says how much, and says whether the
/// reader could close any of it. A sub-Project the reader can't view is
/// not counted, and the catch-up empties the item. The admin view gets a
/// count across accounts and nothing else.
#[sqlx::test(migrations = "../migrations")]
async fn data_health_lists_what_is_still_open_under_a_closed_project(pool: PgPool) {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use common::data_health::{RuleId, StillOpenRef};
    let rule = RuleId::OpenUnderClosedProject;
    let item = |report: &std::collections::HashMap<RuleId, common::data_health::RuleReport>,
                id: Nid| {
        report[&rule]
            .items
            .iter()
            .find(|v| v.subject.id == id.0)
            .and_then(|v| v.still_open)
    };

    // Closed with leftovers: two tasks to do (one waiting), an open
    // sub-Project of alice's and a parked one of dave's she may edit.
    let both = a_project(&pool, "alice", "a closed, with both", None).await;
    declare(&pool, both.id, ProjectState::Cancelled, "alice").await;
    raw_task(&pool, "alice", both.id.0, "open").await;
    let waiting = raw_task(&pool, "bob", both.id.0, "waiting").await;
    sql(
        &pool,
        &format!("UPDATE node_tasks SET status = 'waiting' WHERE id = '{waiting}'"),
    )
    .await;
    let done = raw_task(&pool, "alice", both.id.0, "done").await;
    sql(
        &pool,
        &format!("UPDATE node_tasks SET status = 'done', completed_at = now() WHERE id = '{done}'"),
    )
    .await;
    let trashed = raw_task(&pool, "alice", both.id.0, "trashed").await;
    sql(
        &pool,
        &format!("UPDATE node_tasks SET deleted_at = now() WHERE id = '{trashed}'"),
    )
    .await;
    let sub = a_project(&pool, "alice", "open sub", None).await;
    let parked = a_project(&pool, "dave", "dave's parked sub", None).await;
    declare(&pool, parked.id, ProjectState::Parked, "dave").await;
    grant(&pool, parked.id, "alice", "editor").await;
    // Not counted: a closed sub-Project, one alice can't view, and a
    // child that is not a Project.
    let closed_sub = a_project(&pool, "alice", "closed sub", None).await;
    declare(&pool, closed_sub.id, ProjectState::Complete, "alice").await;
    let hidden = a_project(&pool, "carol", "carol's hidden sub", None).await;
    let article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    for child in [sub.id, parked.id, closed_sub.id, hidden.id] {
        under(&pool, both.id, child).await;
    }
    raw_edge(&pool, both.id.0, article, "contains").await;

    // Only a sub-Project alice may view, not edit: listed, nothing to close.
    let viewed_only = a_project(&pool, "alice", "b closed, over bob's", None).await;
    declare(&pool, viewed_only.id, ProjectState::Complete, "alice").await;
    let bobs = a_project(&pool, "bob", "bob's sub", None).await;
    grant(&pool, bobs.id, "alice", "viewer").await;
    under(&pool, viewed_only.id, bobs.id).await;

    // Not listed: closed with nothing open; closed over a hidden child
    // only; active or parked with open tasks; someone else's closed
    // project that alice may edit.
    let clean = a_project(&pool, "alice", "closed and clean", None).await;
    declare(&pool, clean.id, ProjectState::Complete, "alice").await;
    let over_hidden = a_project(&pool, "alice", "closed, over a hidden one", None).await;
    declare(&pool, over_hidden.id, ProjectState::Complete, "alice").await;
    let hidden_too = a_project(&pool, "carol", "carol's other", None).await;
    under(&pool, over_hidden.id, hidden_too.id).await;
    let active = a_project(&pool, "alice", "active with a task", None).await;
    raw_task(&pool, "alice", active.id.0, "t").await;
    let set_aside = a_project(&pool, "alice", "parked with a task", None).await;
    declare(&pool, set_aside.id, ProjectState::Parked, "alice").await;
    raw_task(&pool, "alice", set_aside.id.0, "t").await;
    let daves = a_project(&pool, "dave", "dave's closed, with a task", None).await;
    declare(&pool, daves.id, ProjectState::Complete, "dave").await;
    raw_task(&pool, "dave", daves.id.0, "t").await;
    grant(&pool, daves.id, "alice", "editor").await;

    let report = health(&pool, "alice").await;
    assert_eq!(
        subjects(&report, rule),
        [both.id.0, viewed_only.id.0],
        "by title"
    );
    assert_eq!(report[&rule].count, 2);
    assert_eq!(
        item(&report, both.id),
        Some(StillOpenRef {
            state: ProjectState::Cancelled,
            tasks: 2,
            sub_projects: 2,
            can_close: true,
        })
    );
    assert_eq!(
        item(&report, viewed_only.id),
        Some(StillOpenRef {
            state: ProjectState::Complete,
            tasks: 0,
            sub_projects: 1,
            can_close: false,
        })
    );
    let text = serde_json::to_string(&report[&rule]).expect("json");
    assert!(
        !text.contains("carol") && !text.contains("sub\""),
        "nothing under it is named: {text}"
    );
    // Dave's is in dave's report, not alice's; carol sees none.
    assert_eq!(subjects(&health(&pool, "dave").await, rule), [daves.id.0]);
    assert!(subjects(&health(&pool, "carol").await, rule).is_empty());

    // The offer agrees with the cascade on what is directly under the
    // project: where it says "can close", the plan closes something, and
    // here, with nothing deeper, where it says not the plan closes
    // nothing. (It looks one level down; the plan goes all the way.)
    let plan = preview(&pool, both.id, ProjectState::Cancelled, "alice").await;
    assert!(plan.closes_something());
    assert!(
        !preview(&pool, viewed_only.id, ProjectState::Complete, "alice")
            .await
            .closes_something()
    );

    // Across accounts: counts only, hidden children included (no reader).
    let counts = PgDataHealthRepo::new(pool.clone())
        .counts_all()
        .await
        .expect("counts");
    let all = counts.iter().find(|c| c.rule == rule).map(|c| c.count);
    assert_eq!(all, Some(4), "both, viewed_only, over_hidden, dave's");

    // The catch-up takes the item away.
    close(
        &pool,
        both.id,
        ProjectState::Cancelled,
        "alice",
        Some(&plan.token),
    )
    .await
    .expect("confirmed");
    assert_eq!(
        subjects(&health(&pool, "alice").await, rule),
        [viewed_only.id.0]
    );
    // And re-opening the project does too: nothing is open under a closed one.
    close(&pool, viewed_only.id, ProjectState::Active, "alice", None)
        .await
        .expect("active again");
    assert!(subjects(&health(&pool, "alice").await, rule).is_empty());
}

/// Postgres ends a deadlock by failing one side. When that side is the
/// cascade, nothing was written, so it goes again, once, and the person
/// is not handed an error for a meeting of two transactions.
///
/// Arranged, not left to chance: another transaction holds the cascade's
/// second task row, waits until the cascade is waiting for it, and then
/// asks for the first. Whichever side Postgres fails, the close must end
/// well; the round counts only when it was the cascade's.
#[sqlx::test(migrations = "../migrations")]
async fn a_cascade_that_loses_a_deadlock_goes_again(pool: PgPool) {
    let mut cascade_lost = 0;
    for round in 0..6 {
        let master = a_project(&pool, "alice", &format!("deadlocked {round}"), None).await;
        let mut ids = [
            raw_task(&pool, "alice", master.id.0, "one").await,
            raw_task(&pool, "alice", master.id.0, "two").await,
        ];
        ids.sort();
        let [first, second] = ids;
        let plan = preview(&pool, master.id, ProjectState::Complete, "alice").await;

        let mut other = pool.begin().await.unwrap();
        let lock = "SELECT 1 FROM node_tasks WHERE id = $1 FOR UPDATE";
        sqlx::query(lock)
            .bind(second)
            .execute(&mut *other)
            .await
            .unwrap();
        let closing = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                close(
                    &pool,
                    master.id,
                    ProjectState::Complete,
                    "alice",
                    Some(&token),
                )
                .await
            })
        };
        // Until the cascade holds `first` and waits for `second`.
        let mut waiting = 0;
        for _ in 0..400 {
            waiting = scalar(
                &pool,
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .await;
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(waiting, 1, "round {round}: the cascade never waited");
        // The other way round: a deadlock. An Ok here means the cascade
        // was the one failed.
        let others = sqlx::query(lock).bind(first).execute(&mut *other).await;
        if others.is_ok() {
            cascade_lost += 1;
        }
        other.rollback().await.unwrap();

        let closed = closing.await.expect("join");
        assert!(closed.is_ok(), "round {round}: {:?}", closed.err());
        assert_eq!(state_of(&pool, master.id).await, "complete");
        for task in [first, second] {
            assert_eq!(task_now(&pool, task).await.0, "cancelled");
        }
        assert_eq!(
            cascade_rows(&pool, master.id).await.len(),
            1,
            "recorded once"
        );
        if cascade_lost >= 2 {
            break;
        }
    }
    assert!(
        cascade_lost > 0,
        "the cascade was never the side that failed"
    );
}

// ── S6d: the History facet (#329) ────────────────────────────────────────────

/// A note inserted as raw data, with its two dates given: `updated_after`
/// seconds (and milliseconds) after `created`. An INSERT fires no update
/// trigger, so the dates stay as given.
#[allow(clippy::expect_used)]
async fn raw_note(
    pool: &PgPool,
    node: Nid,
    owner: &str,
    body: &str,
    created: Timestamp,
    updated_after_ms: i64,
) -> uuid::Uuid {
    sqlx::query_scalar(
        "INSERT INTO node_notes (node_id, owner_id, body, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(node.0)
    .bind(owner)
    .bind(body)
    .bind(created)
    .bind(created + Duration::milliseconds(updated_after_ms))
    .fetch_one(pool)
    .await
    .expect("raw note")
}

type NoteDates = (Timestamp, Timestamp, Option<Timestamp>);

/// (created_at, updated_at, edited_at) of a note.
#[allow(clippy::expect_used)]
async fn note_dates(pool: &PgPool, id: uuid::Uuid) -> NoteDates {
    sqlx::query_as("SELECT created_at, updated_at, edited_at FROM node_notes WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("note dates")
}

/// `t` at the grain Postgres keeps (microseconds). A value from the
/// machine's clock can carry nanoseconds on Linux; compared with what the
/// database gives back it would then differ, though it is the same moment.
#[allow(clippy::expect_used)]
fn db_grain(t: Timestamp) -> Timestamp {
    t.to_micros()
}

fn note_edit(body: &str, color: &str) -> common::note::UpdateNoteRequest {
    common::note::UpdateNoteRequest {
        body: body.to_string(),
        color: color.to_string(),
    }
}

/// Migration 052 keeps the "edited" marks the page showed (owner decision,
/// 2026-11-14), by the rule of `common::note::legacy_edited_at`: a live
/// note whose row was last written three whole seconds or more after it
/// was created. A trashed note gets none, and the migration itself looks
/// like an edit to nothing: no `updated_at` moves.
#[sqlx::test(migrations = "../migrations")]
async fn migration_052_marks_what_showed_edited_and_moves_no_updated_at(pool: PgPool) {
    let node = create_node(&pool, "alice", "notes before 052").await;
    // Microsecond precision, as the database keeps it.
    let created = Timestamp::parse("2026-06-01T09:00:00.250Z").expect("date");
    let gaps_ms: [i64; 8] = [0, 1, 2_000, 2_999, 3_000, 3_001, 60_000, 86_400_000];
    let mut live = Vec::new();
    for gap in gaps_ms {
        live.push(raw_note(&pool, node.id, "alice", &format!("gap {gap}"), created, gap).await);
    }
    // In the trash: deleting it is what moved `updated_at`.
    let trashed = raw_note(&pool, node.id, "alice", "trashed", created, 600_000).await;
    sqlx::query("UPDATE node_notes SET deleted_at = updated_at WHERE id = $1")
        .bind(trashed)
        .execute(&pool)
        .await
        .unwrap();

    // Put the table back as it was before 052: no column, and the trigger
    // of migration 010, which knows no switch. Then pin `updated_at`
    // again (the statement above moved the trashed note's).
    sql(&pool, "ALTER TABLE node_notes DROP COLUMN edited_at").await;
    sql(
        &pool,
        "CREATE OR REPLACE FUNCTION update_node_notes_updated_at() RETURNS TRIGGER \
         LANGUAGE plpgsql AS $$ BEGIN NEW.updated_at = NOW(); RETURN NEW; END; $$",
    )
    .await;
    sql(&pool, "ALTER TABLE node_notes DISABLE TRIGGER USER").await;
    sqlx::query("UPDATE node_notes SET updated_at = $2 WHERE id = $1")
        .bind(trashed)
        .bind(created + Duration::milliseconds(600_000))
        .execute(&pool)
        .await
        .unwrap();
    sql(&pool, "ALTER TABLE node_notes ENABLE TRIGGER USER").await;

    // Migrations run in a transaction; SET LOCAL needs one.
    let mut tx = pool.begin().await.expect("tx");
    sqlx::raw_sql(include_str!("../../../migrations/052_note_edited_at.sql"))
        .execute(&mut *tx)
        .await
        .expect("re-run migration 052");
    tx.commit().await.expect("commit");

    let mut marked = 0;
    for (id, gap) in live.iter().zip(gaps_ms) {
        let (created_at, updated_at, edited_at) = note_dates(&pool, *id).await;
        assert_eq!(created_at, created, "gap {gap}: created_at");
        assert_eq!(
            updated_at,
            created + Duration::milliseconds(gap),
            "gap {gap}: the migration is not an edit"
        );
        assert_eq!(
            edited_at,
            common::note::legacy_edited_at(created_at, updated_at),
            "gap {gap}: the SQL and the rule agree"
        );
        marked += usize::from(edited_at.is_some());
    }
    assert_eq!(marked, 4, "3.000 s and up, and nothing under");
    let (_, updated_at, edited_at) = note_dates(&pool, trashed).await;
    assert_eq!(edited_at, None, "a trashed note showed no mark");
    assert_eq!(updated_at, created + Duration::milliseconds(600_000));

    // Afterwards the trigger works as before for an ordinary write, and
    // honours the switch a later backfill will need.
    sqlx::query("UPDATE node_notes SET color = 'amber' WHERE id = $1")
        .bind(live[0])
        .execute(&pool)
        .await
        .unwrap();
    assert!(note_dates(&pool, live[0]).await.1 > created + Duration::days(1));
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL ember.keep_updated_at = 'on'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE node_notes SET color = 'rose' WHERE id = $1")
        .bind(live[1])
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        note_dates(&pool, live[1]).await.1,
        created + Duration::milliseconds(1)
    );
}

/// §9.2: a note's timestamp never moves, and "edited" means its words
/// changed. A colour, the same text saved again, and a trip through the
/// trash are not edits, though each moves the row's `updated_at`.
#[sqlx::test(migrations = "../migrations")]
async fn a_notes_edited_date_moves_only_when_its_words_change(pool: PgPool) {
    let notes = PgNoteRepo::new(pool.clone());
    let node = create_node(&pool, "alice", "edited marks").await;
    own(&pool, node.id, "alice").await;
    let created = db_grain(Timestamp::now() - Duration::days(30));
    let id = raw_note(&pool, node.id, "alice", "first words", created, 0).await;
    let note_id = common::id::NoteId(id);
    let alice = note_actor("alice");
    assert_eq!(
        note_dates(&pool, id).await.2,
        None,
        "a new note is unedited"
    );

    // Not edits: a colour, and the same words again.
    let recoloured = notes
        .update(note_id, alice, note_edit("first words", "amber"))
        .await
        .expect("recolour");
    assert_eq!(recoloured.edited_at, None);
    assert_eq!(recoloured.color, "amber");
    assert!(recoloured.updated_at > created, "the row was written");
    notes
        .update(note_id, alice, note_edit("first words", "amber"))
        .await
        .expect("same again");
    // Nor a trip through the trash.
    notes.delete(note_id, alice).await.expect("delete");
    let restored = notes.restore(note_id, alice).await.expect("restore");
    assert_eq!(restored.edited_at, None, "Undo is not an edit");
    assert_eq!(restored.created_at, created);

    // An edit: stamped now (by the database's clock, as the stamp is),
    // and the note stays where it was written.
    let before: Timestamp = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let edited = notes
        .update(note_id, alice, note_edit("second words", "amber"))
        .await
        .expect("edit");
    let first_edit = edited.edited_at.expect("stamped");
    assert!(first_edit >= before, "{first_edit} before {before}");
    assert_eq!(edited.created_at, created, "its place in the chronology");
    assert_eq!(note_dates(&pool, id).await.0, created);

    // What follows that is not an edit leaves the stamp as it is.
    for (body, color) in [("second words", "rose"), ("second words", "rose")] {
        let after = notes
            .update(note_id, alice, note_edit(body, color))
            .await
            .expect("not an edit");
        assert_eq!(after.edited_at, Some(first_edit));
    }
    notes.delete(note_id, alice).await.expect("delete");
    let back = notes.restore(note_id, alice).await.expect("restore");
    assert_eq!(back.edited_at, Some(first_edit));
    // A second edit moves it; a change of whitespace is a change of words.
    let again = notes
        .update(note_id, alice, note_edit("second words ", "rose"))
        .await
        .expect("edit");
    assert!(again.edited_at.expect("stamped") > first_edit);
    assert_eq!(again.created_at, created);

    // The list and the backup's read carry the date.
    let listed = notes.list_for_node(node.id, alice).await.expect("list");
    assert_eq!(listed[0].edited_at, again.edited_at);
    let all = notes.list_all().await.expect("all");
    assert_eq!(all[0].edited_at, again.edited_at);
}

/// The flags a reader is given are the write rules themselves: for every
/// kind of reader, `may_edit` is whether an edit succeeds and `may_remove`
/// whether a delete does. The page then offers a button only where it
/// works, and the two can't drift (they are one SQL text).
#[sqlx::test(migrations = "../migrations")]
async fn the_note_flags_are_the_write_rules(pool: PgPool) {
    let notes = PgNoteRepo::new(pool.clone());
    let node = create_node(&pool, "alice", "whose note").await;
    own(&pool, node.id, "alice").await;
    grant(&pool, node.id, "bob", "editor").await;
    grant(&pool, node.id, "carol", "editor").await;
    grant(&pool, node.id, "vera", "viewer").await;
    let note = notes
        .create(
            node.id,
            "bob",
            common::note::CreateNoteRequest {
                body: "bob's note".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");
    let admin = |subject: &'static str| super::note::NoteActor {
        subject,
        admin: true,
    };

    // (who, expected may_edit, expected may_remove)
    let check = |who: super::note::NoteActor<'static>, edit: bool, remove: bool| {
        let (notes, pool) = (&notes, pool.clone());
        async move {
            let listed = notes.list_for_node(node.id, who).await.expect("list");
            let flags = (listed[0].may_edit, listed[0].may_remove);
            assert_eq!(flags, (edit, remove), "{}: the flags", who.subject);
            // The edit: the same words, so nothing changes when it lands.
            let edited = notes
                .update(note.id, who, note_edit("bob's note", "default"))
                .await;
            assert_eq!(edited.is_ok(), flags.0, "{}: edit vs may_edit", who.subject);
            if !flags.0 {
                assert!(matches!(edited, Err(EmberTroveError::NotFound(_))));
            }
            // The delete, put back by the node's owner.
            let deleted = notes.delete(note.id, who).await;
            assert_eq!(
                deleted.is_ok(),
                flags.1,
                "{}: delete vs may_remove",
                who.subject
            );
            if deleted.is_ok() {
                // Who may delete may restore: the same rule.
                notes.restore(note.id, who).await.expect("restore");
            }
            let live: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM node_notes WHERE id = $1 AND deleted_at IS NULL",
            )
            .bind(note.id.0)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(live, 1);
        }
    };
    // Its author, an editor of the node: both.
    check(note_actor("bob"), true, true).await;
    // The node's owner: may remove it, not put words in it.
    check(note_actor("alice"), false, true).await;
    // Another editor, a viewer, a stranger: neither.
    check(note_actor("carol"), false, false).await;
    check(note_actor("vera"), false, false).await;
    check(note_actor("mallory"), false, false).await;
    // An admin who did not write it: may remove any note, edit only theirs.
    check(admin("root"), false, true).await;

    // The author loses the edit with the share (owner decision, 2026-11-10).
    sql(
        &pool,
        "UPDATE permissions SET role = 'viewer' WHERE subject_id = 'bob'",
    )
    .await;
    check(note_actor("bob"), false, false).await;
    sql(&pool, "DELETE FROM permissions WHERE subject_id = 'bob'").await;
    check(note_actor("bob"), false, false).await;

    // The feed gives the same flags. A person's feed is their own notes;
    // an admin's is everyone's, and its flags are still the admin's own.
    let filter = super::note::NoteFeedFilter {
        limit: 50,
        ..Default::default()
    };
    sql(
        &pool,
        &format!(
            "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
             VALUES ('{}', 'bob', 'editor', 'alice')",
            node.id.0
        ),
    )
    .await;
    let bobs = notes
        .feed(Some("bob"), note_actor("bob"), &filter)
        .await
        .expect("feed");
    assert_eq!(
        (bobs[0].note.may_edit, bobs[0].note.may_remove),
        (true, true)
    );
    let admins = notes
        .feed(None, admin("root"), &filter)
        .await
        .expect("feed");
    assert_eq!(
        (admins[0].note.may_edit, admins[0].note.may_remove),
        (false, true),
        "not theirs to edit; an admin may remove any"
    );
    // An admin's own note is theirs to edit, with no grant on the node.
    let own_note = notes
        .create(
            node.id,
            "root",
            common::note::CreateNoteRequest {
                body: "root's note".to_string(),
                color: "default".to_string(),
            },
        )
        .await
        .expect("note");
    let admins = notes
        .feed(None, admin("root"), &filter)
        .await
        .expect("feed");
    let theirs = admins
        .iter()
        .find(|f| f.note.id == own_note.id)
        .expect("the admin's note");
    assert!(theirs.note.may_edit && theirs.note.may_remove);
}

/// The feed's "Recently edited" order follows a note's words: an edit
/// moves a note up, and a trip through the trash (which moves the row's
/// `updated_at`) does not. Every order is the same on every read.
#[sqlx::test(migrations = "../migrations")]
async fn the_feed_orders_by_the_edit_not_by_the_last_write(pool: PgPool) {
    let notes = PgNoteRepo::new(pool.clone());
    let node = create_node(&pool, "alice", "feed order").await;
    own(&pool, node.id, "alice").await;
    let day = |n: i64| db_grain(Timestamp::now() - Duration::days(10 - n));
    let one = raw_note(&pool, node.id, "alice", "one", day(1), 0).await;
    let two = raw_note(&pool, node.id, "alice", "two", day(2), 0).await;
    let three = raw_note(&pool, node.id, "alice", "three", day(3), 0).await;
    // Two notes of one instant (one clock read, not two): their order
    // must not depend on the plan.
    let instant = day(4);
    let twin_a = raw_note(&pool, node.id, "alice", "twin", instant, 0).await;
    let twin_b = raw_note(&pool, node.id, "alice", "twin", instant, 0).await;
    let (hi, lo) = if twin_a > twin_b {
        (twin_a, twin_b)
    } else {
        (twin_b, twin_a)
    };
    let alice = note_actor("alice");
    let order = |sort: common::note::NoteSort| {
        let notes = &notes;
        async move {
            let filter = super::note::NoteFeedFilter {
                sort,
                limit: 50,
                ..Default::default()
            };
            notes
                .feed(Some("alice"), alice, &filter)
                .await
                .expect("feed")
                .into_iter()
                .map(|f| f.note.id.0)
                .collect::<Vec<_>>()
        }
    };
    use common::note::NoteSort::{Newest, Oldest, Updated};
    assert_eq!(order(Newest).await, [hi, lo, three, two, one]);
    assert_eq!(order(Oldest).await, [one, two, three, lo, hi]);
    // Nothing edited: by when each was written.
    assert_eq!(order(Updated).await, [hi, lo, three, two, one]);

    // The oldest is edited: it leads. Its place by date does not change.
    notes
        .update(
            common::id::NoteId(one),
            alice,
            note_edit("one, edited", "default"),
        )
        .await
        .expect("edit");
    assert_eq!(order(Updated).await, [one, hi, lo, three, two]);
    assert_eq!(order(Newest).await, [hi, lo, three, two, one]);
    // Another is deleted and brought back, and a third recoloured: the
    // rows were written, the words were not.
    notes
        .delete(common::id::NoteId(two), alice)
        .await
        .expect("delete");
    notes
        .restore(common::id::NoteId(two), alice)
        .await
        .expect("restore");
    notes
        .update(common::id::NoteId(three), alice, note_edit("three", "lime"))
        .await
        .expect("recolour");
    assert_eq!(order(Updated).await, [one, hi, lo, three, two]);
}

/// A node's History is read apart from its audit trail, and the filter
/// runs before the limit: a few changes are not crowded out by the many
/// audit lines written since. The two scopes share no row and miss none.
#[sqlx::test(migrations = "../migrations")]
async fn the_history_scope_is_not_crowded_out_by_the_audit_trail(pool: PgPool) {
    use super::activity::{ActivityRepo, PgActivityRepo};
    use common::activity::{ActivityAction, ActivityScope};
    let node = create_node(&pool, "alice", "busy node").await;
    let repo = PgActivityRepo::new(pool.clone());
    let first = insert_raw_activity(&pool, node.id.0, "status_changed").await;
    let second = insert_raw_activity(&pool, node.id.0, "lifecycle_changed").await;
    for n in 0..60 {
        let action = ["edited", "tag_added", "exported"][n % 3];
        insert_raw_activity(&pool, node.id.0, action).await;
    }
    // Something a newer release wrote is in neither.
    insert_raw_activity(&pool, node.id.0, "teleported").await;

    let history = repo
        .list(node.id, 50, Some(ActivityScope::History))
        .await
        .expect("history");
    assert_eq!(
        history.iter().map(|e| e.id.0).collect::<Vec<_>>(),
        [second, first],
        "both, newest first, past 60 newer audit rows"
    );
    let audit = repo
        .list(node.id, 200, Some(ActivityScope::Audit))
        .await
        .expect("audit");
    // 60 written here, and the node's own `created`? No: the fixture
    // writes none (the route logs it, not the repo).
    assert_eq!(audit.len(), 60);
    assert!(audit.iter().all(|e| !e.action.is_history()));
    // Unscoped, as an older page asks: the newest of everything known.
    let all = repo.list(node.id, 50, None).await.expect("all");
    assert_eq!(all.len(), 50);
    assert!(
        all.iter()
            .all(|e| e.action != ActivityAction::StatusChanged)
    );
    let everything = repo.list(node.id, 200, None).await.expect("all");
    assert_eq!(everything.len(), history.len() + audit.len());
}

#[allow(clippy::expect_used)]
async fn lifecycle_rows(pool: &PgPool, node: uuid::Uuid) -> Vec<serde_json::Value> {
    sqlx::query_scalar(
        "SELECT metadata FROM activity_log \
         WHERE node_id = $1 AND action = 'lifecycle_changed' ORDER BY created_at",
    )
    .bind(node)
    .fetch_all(pool)
    .await
    .expect("lifecycle rows")
}

/// S6d (owner decision, 2026-11-14): a move between draft, published and
/// archived is written to History, on every kind, once per change, with
/// from and to, in the transaction that makes it. A save that leaves the
/// lifecycle alone, or that is refused, writes none.
#[sqlx::test(migrations = "../migrations")]
async fn a_lifecycle_change_is_logged_once_with_from_and_to(pool: PgPool) {
    use common::node::NodeStatus;
    let repo = PgNodeRepo::new(pool.clone());
    // An Article: History is on every kind, not only Projects.
    let n = create_node(&pool, "alice", "an article to publish").await;
    assert_eq!(n.status, NodeStatus::Draft);
    let to = |status: NodeStatus| {
        let mut req = status_upd(None, None);
        req.status = Some(status);
        req
    };

    let published = repo
        .update(n.id, to(NodeStatus::Published), &actor("alice"))
        .await
        .expect("publish");
    assert_eq!(published.status, NodeStatus::Published);
    let rows = lifecycle_rows(&pool, n.id.0).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["from"], "draft");
    assert_eq!(rows[0]["to"], "published");
    assert_eq!(rows[0]["actor_name"], "Alice");

    // The same again, and a save that says nothing of it: no entry.
    repo.update(n.id, to(NodeStatus::Published), &actor("alice"))
        .await
        .expect("same");
    let mut title_only = status_upd(None, None);
    title_only.title = Some("an article, renamed".to_string());
    repo.update(n.id, title_only, &actor("alice"))
        .await
        .expect("title");
    assert_eq!(lifecycle_rows(&pool, n.id.0).await.len(), 1);

    // A refused save (a stale version) writes nothing at all.
    let mut stale = to(NodeStatus::Archived);
    stale.expected_updated_at = Some(n.updated_at - Duration::seconds(5));
    let refused = repo.update(n.id, stale, &actor("alice")).await;
    assert!(matches!(
        refused,
        Err(EmberTroveError::PreconditionFailed(_))
    ));
    assert_eq!(lifecycle_rows(&pool, n.id.0).await.len(), 1);
    assert_eq!(
        repo.get(n.id).await.expect("get").status,
        NodeStatus::Published
    );

    // Archived, and back out: each is a change.
    repo.update(n.id, to(NodeStatus::Archived), &actor("bob"))
        .await
        .expect("archive");
    repo.update(n.id, to(NodeStatus::Draft), &actor("alice"))
        .await
        .expect("back to draft");
    let rows = lifecycle_rows(&pool, n.id.0).await;
    let moves: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r["from"].as_str().unwrap_or("?"),
                r["to"].as_str().unwrap_or("?"),
            )
        })
        .collect();
    assert_eq!(
        moves,
        [
            ("draft", "published"),
            ("published", "archived"),
            ("archived", "draft")
        ]
    );

    // A Project's status label and its lifecycle in one save: one entry
    // of each, and no other action.
    let mut req = node_req("a project to archive");
    req.node_type = NodeType::Project;
    req.project_status = Some("Active".to_string());
    let p = repo.create("alice", req).await.expect("create");
    let mut both = status_upd(Some(Some("Done")), None);
    both.status = Some(NodeStatus::Archived);
    repo.update(p.id, both, &actor("alice"))
        .await
        .expect("both");
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM activity_log WHERE node_id = $1 ORDER BY created_at, action",
    )
    .bind(p.id.0)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actions, ["status_changed", "lifecycle_changed"]);

    // Together or not at all: when the History write fails, the node is
    // not archived either.
    sql(
        &pool,
        "ALTER TABLE activity_log ADD CONSTRAINT no_lifecycle_rows \
         CHECK (action <> 'lifecycle_changed') NOT VALID",
    )
    .await;
    let r = repo
        .update(n.id, to(NodeStatus::Archived), &actor("alice"))
        .await;
    assert!(r.is_err(), "the failed history write fails the update");
    assert_eq!(repo.get(n.id).await.expect("get").status, NodeStatus::Draft);
}

/// Backup format 11 carries a note's `edited_at`, and a restore keeps
/// what the archive says: a date, or "never". An archive from before the
/// field says nothing, and its notes are marked by the rule migration 052
/// applied, so a restore of yesterday's backup shows the marks it had.
#[sqlx::test(migrations = "../migrations")]
async fn a_notes_edited_date_survives_a_backup_and_an_older_archive(pool: PgPool) {
    use common::backup::{BackupData, BackupNote};
    use common::id::NoteId;
    let host = create_node(&pool, "alice", "restore host").await;
    let nodes = PgNodeRepo::new(pool.clone()).list_all().await.unwrap();
    let created = Timestamp::now() - Duration::days(3);
    let later = created + Duration::hours(1);
    let edited = created + Duration::minutes(5);
    let note = |body: &str, updated, edited_at| BackupNote {
        id: NoteId(uuid::Uuid::new_v4()),
        node_id: Some(host.id),
        owner_id: "alice".into(),
        body: body.into(),
        color: "default".into(),
        created_at: created,
        updated_at: updated,
        edited_at,
    };
    let archived = [
        // Format 11: a date; "never", though the row was written later.
        note("edited, says when", later, Some(Some(edited))),
        note("recoloured, never edited", later, Some(None)),
        // Formats 3 to 10: nothing said. Marked by the old rule, or not.
        note("old archive, row written later", later, None),
        note("old archive, untouched", created, None),
    ];
    let data = BackupData {
        nodes,
        notes: archived.to_vec(),
        ..BackupData::default()
    };
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.unwrap();

    let expected = [Some(edited), None, Some(later), None];
    for (note, want) in archived.iter().zip(expected) {
        let (created_at, updated_at, edited_at) = note_dates(&pool, note.id.0).await;
        // Postgres keeps microseconds; compare at that grain.
        let micros = |d: Timestamp| d.unix_micros();
        assert_eq!(micros(created_at), micros(created), "{}", note.body);
        assert_eq!(micros(updated_at), micros(note.updated_at), "{}", note.body);
        assert_eq!(edited_at.map(micros), want.map(micros), "{}", note.body);
    }
    // And what a backup taken now writes says which for every note.
    let again: Vec<BackupNote> = PgNoteRepo::new(pool.clone())
        .list_all()
        .await
        .unwrap()
        .into_iter()
        .map(BackupNote::from)
        .collect();
    assert_eq!(again.len(), 4);
    assert!(
        again.iter().all(|n| n.edited_at.is_some()),
        "null is written"
    );
    assert_eq!(
        again.iter().filter(|n| n.edited_at == Some(None)).count(),
        2
    );
}

// ── S5b: tasks no longer repeat (#332) ───────────────────────────────────────

/// An archive of formats 3 to 11 may hold repeating tasks, and from format
/// 5 which task scheduled which. A restore brings each task back as a
/// one-time task with everything else it had (ONTOLOGY §9; the rule
/// migration 053 applied), whatever the rule said, and nothing of it is
/// written again.
#[sqlx::test(migrations = "../migrations")]
async fn an_older_archive_restores_its_repeating_tasks_as_one_time_tasks(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let node = common::id::NodeId(insert_raw_node(&pool, "alice", "project", "garden", "").await);
    let due = common::when::ymd(2026, 11, 8).expect("date");
    let done = tasks
        .create(node, "alice", task_req("water the plants"))
        .await
        .expect("create");
    let done = tasks
        .update(done.id, "alice", status_req(TaskStatus::Done))
        .await
        .expect("done");
    let next = tasks
        .create(
            node,
            "alice",
            CreateTaskRequest {
                due_date: Some(due),
                ..task_req("water the plants")
            },
        )
        .await
        .expect("create the next one");

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);

    // The same archive as a release before S5b wrote it: a rule on each
    // task (one of them a word no release ever had), and the links, one of
    // them to a task the archive doesn't hold.
    let mut old = serde_json::to_value(&data).expect("json");
    for row in old["tasks"].as_array_mut().expect("tasks") {
        let task = row.as_object_mut().expect("task");
        let rule = if task["id"] == serde_json::json!(done.id) {
            "weekly"
        } else {
            "every other blue moon"
        };
        task.insert("recurrence".into(), rule.into());
    }
    old["recurrence_links"] = serde_json::json!([
        { "task_id": next.id, "parent_id": done.id },
        { "task_id": done.id, "parent_id": uuid::Uuid::from_u128(0xdead) },
    ]);
    let old: common::backup::BackupData = serde_json::from_value(old).expect("an older archive");

    // Restored over a database that has moved on.
    tasks
        .update(
            next.id,
            "alice",
            UpdateTaskRequest {
                title: Some("renamed since".into()),
                due_date: Some(None),
                ..Default::default()
            },
        )
        .await
        .expect("live change");
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &old)
        .await
        .expect("an older archive restores");
    tx.commit().await.unwrap();

    assert_eq!(scalar(&pool, "SELECT count(*) FROM node_tasks").await, 2);
    let back = tasks.get(done.id).await.expect("restored");
    assert_eq!(back.status, TaskStatus::Done);
    assert_eq!(back.completed_at, done.completed_at);
    assert_eq!(back.created_at, done.created_at);
    assert_eq!(back.node_id, node);
    let back = tasks.get(next.id).await.expect("restored");
    assert_eq!(back.title, "water the plants");
    assert_eq!(back.status, TaskStatus::Open);
    assert_eq!(back.due_date, Some(due));
    assert_eq!(back.created_at, next.created_at);

    // A one-time task from here on: reopening the first deletes nothing,
    // and the next archive says nothing of a rule or a link.
    tasks
        .update(done.id, "alice", status_req(TaskStatus::Open))
        .await
        .expect("reopen");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM node_tasks WHERE deleted_at IS NULL"
        )
        .await,
        2
    );
    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let again = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let written = serde_json::to_value(&again).expect("json");
    assert!(written.get("recurrence_links").is_none());
    let rows = written["tasks"].as_array().expect("tasks");
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert!(row.get("recurrence").is_none(), "{row}");
    }
}

/// Runs the migrations whose number `wanted` accepts, in order, on a
/// database made with `#[sqlx::test(migrations = false)]`. A migration
/// test uses it to stand on the schema just before its migration, so it
/// sees everything the migration does and not only what a second run of
/// it would change.
async fn apply_migrations(pool: &PgPool, wanted: impl Fn(i64) -> bool) {
    for migration in sqlx::migrate!("../migrations").iter() {
        if wanted(migration.version) {
            let ran = sqlx::raw_sql(&migration.sql).execute(pool).await;
            assert!(ran.is_ok(), "migration {}: {ran:?}", migration.version);
        }
    }
}

// ── The review of quiet projects (#443) ─────────────────────────────────────

/// Only the owner's own active projects are candidates, a co-editor's
/// note on one counts as a touch, a trashed one does not, and a keep is
/// only ever of the caller's own project.
#[sqlx::test(migrations = "../migrations")]
async fn the_quiet_review_is_the_owners_own_and_counts_anyones_touch(pool: PgPool) {
    use super::quiet::{PgQuietRepo, QuietRepo};
    use common::{id::NodeId, quiet::review, when::Timestamp};
    let quiet = PgQuietRepo::new(pool.clone());
    // Every node from `insert_raw_node` was last written in 2020.
    let old = insert_raw_node(&pool, "alice", "project", "old", "").await;
    let noted = insert_raw_node(&pool, "alice", "project", "noted", "").await;
    let trashed_note = insert_raw_node(&pool, "alice", "project", "trashed note", "").await;
    let _article = insert_raw_node(&pool, "alice", "article", "an article", "").await;
    let parked = insert_raw_node(&pool, "alice", "project", "parked", "").await;
    let archived = insert_raw_node(&pool, "alice", "project", "archived", "").await;
    let bobs = insert_raw_node(&pool, "bob", "project", "bob's", "").await;
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
         VALUES ($1, 'alice', 'editor', 'bob')",
    )
    .bind(bobs)
    .execute(&pool)
    .await
    .expect("share");
    // A co-editor's note now on one; a trashed one on another.
    sqlx::query("INSERT INTO node_notes (node_id, owner_id, body) VALUES ($1, 'bob', 'news')")
        .bind(noted)
        .execute(&pool)
        .await
        .expect("note");
    sqlx::query(
        "INSERT INTO node_notes (node_id, owner_id, body, deleted_at) \
         VALUES ($1, 'alice', 'gone', now())",
    )
    .bind(trashed_note)
    .execute(&pool)
    .await
    .expect("trashed note");
    for (id, sql) in [
        (
            parked,
            "UPDATE nodes SET project_state = 'parked' WHERE id = $1",
        ),
        (
            archived,
            "UPDATE nodes SET status = 'archived' WHERE id = $1",
        ),
    ] {
        sqlx::query(sql)
            .bind(id)
            .execute(&pool)
            .await
            .expect("state");
    }

    let titles =
        |r: common::quiet::QuietReview| r.projects.into_iter().map(|p| p.title).collect::<Vec<_>>();
    let mut alices = quiet.candidates("alice").await.expect("alice");
    alices.sort_by(|a, b| a.title.cmp(&b.title));
    let listed: Vec<&str> = alices.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        listed,
        ["noted", "old", "trashed note"],
        "own and active only"
    );
    let now = Timestamp::now();
    assert_eq!(titles(review(alices, now)), ["old", "trashed note"]);

    // A keep is of the caller's own project only.
    assert!(!quiet.keep("alice", NodeId(bobs)).await.expect("bob's"));
    assert!(!quiet.keep("bob", NodeId(old)).await.expect("alice's"));
    assert!(
        !quiet
            .keep("alice", NodeId(uuid::Uuid::new_v4()))
            .await
            .expect("missing")
    );
    assert!(quiet.keep("alice", NodeId(old)).await.expect("keep"));
    assert!(quiet.keep("alice", NodeId(old)).await.expect("keep again"));
    let kept = quiet.candidates("alice").await.expect("alice");
    assert_eq!(titles(review(kept, Timestamp::now())), ["trashed note"]);
    assert!(
        quiet.candidates("bob").await.expect("bob")[0]
            .kept_at
            .is_none()
    );
}

// ── The Recent list (#422) ───────────────────────────────────────────────────

#[sqlx::test(migrations = "../migrations")]
async fn the_recent_list_is_newest_first_current_and_only_what_its_reader_may_open(pool: PgPool) {
    use super::recent::{PgRecentRepo, RecentRepo};
    let recent = PgRecentRepo::new(pool.clone());
    let a = create_node(&pool, "alice", "first").await;
    own(&pool, a.id, "alice").await;
    let b = create_node(&pool, "alice", "second").await;
    own(&pool, b.id, "alice").await;
    let shared = create_node(&pool, "bob", "bob's, shared").await;
    own(&pool, shared.id, "bob").await;
    sqlx::query(
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
         VALUES ($1, 'alice', 'viewer', 'bob')",
    )
    .bind(shared.id.0)
    .execute(&pool)
    .await
    .expect("share");
    let me = Some("alice");
    let titles =
        |l: Vec<common::recent::RecentNode>| l.into_iter().map(|r| r.title).collect::<Vec<_>>();

    recent.record("alice", a.id, me).await.expect("a");
    recent.record("alice", shared.id, me).await.expect("shared");
    let l = recent.record("alice", b.id, me).await.expect("b");
    assert_eq!(titles(l), ["second", "bob's, shared", "first"]);
    // Opened again: to the top, once.
    let l = recent.record("alice", a.id, me).await.expect("a again");
    assert_eq!(titles(l), ["first", "second", "bob's, shared"]);

    // The title is the node's now.
    sqlx::query("UPDATE nodes SET title = 'second, renamed' WHERE id = $1")
        .bind(b.id.0)
        .execute(&pool)
        .await
        .expect("rename");
    assert_eq!(
        titles(recent.list("alice", me).await.expect("list")),
        ["first", "second, renamed", "bob's, shared"]
    );

    // A share that ends takes the node off the list; its row stays unread.
    sqlx::query("DELETE FROM permissions WHERE node_id = $1 AND subject_id = 'alice'")
        .bind(shared.id.0)
        .execute(&pool)
        .await
        .expect("unshare");
    assert_eq!(
        titles(recent.list("alice", me).await.expect("list")),
        ["first", "second, renamed"]
    );
    // A deleted node goes with its rows.
    sqlx::query("DELETE FROM nodes WHERE id = $1")
        .bind(a.id.0)
        .execute(&pool)
        .await
        .expect("delete");
    assert_eq!(
        titles(recent.list("alice", me).await.expect("list")),
        ["second, renamed"]
    );
    // Recording a node that is gone is a 404, not a 500.
    assert!(matches!(
        recent.record("alice", a.id, me).await,
        Err(EmberTroveError::NotFound(_))
    ));

    // Someone else's list is theirs alone.
    assert!(
        recent
            .list("bob", Some("bob"))
            .await
            .expect("bob")
            .is_empty()
    );
}

#[sqlx::test(migrations = "../migrations")]
async fn a_seed_goes_behind_the_accounts_list_and_moves_nothing(pool: PgPool) {
    use super::recent::{PgRecentRepo, RecentRepo};
    let recent = PgRecentRepo::new(pool.clone());
    let mut made = Vec::new();
    for t in ["n0", "n1", "n2", "n3"] {
        let n = create_node(&pool, "alice", t).await;
        own(&pool, n.id, "alice").await;
        made.push(n.id);
    }
    let hidden = create_node(&pool, "bob", "bob's private").await;
    own(&pool, hidden.id, "bob").await;
    let me = Some("alice");
    recent.record("alice", made[0], me).await.expect("n0");
    // The browser's list, newest first: n2, n0 (already there), n3, a hidden one.
    let l = recent
        .seed("alice", &[made[2], made[0], made[3], hidden.id], me)
        .await
        .expect("seed");
    let titles: Vec<_> = l.into_iter().map(|r| r.title).collect();
    assert_eq!(titles, ["n0", "n2", "n3"]);
    // A second seed, from another browser, goes behind those.
    let l = recent.seed("alice", &[made[1]], me).await.expect("seed 2");
    let titles: Vec<_> = l.into_iter().map(|r| r.title).collect();
    assert_eq!(titles, ["n0", "n2", "n3", "n1"]);
}

#[sqlx::test(migrations = "../migrations")]
async fn the_recent_list_keeps_a_bounded_number_of_rows(pool: PgPool) {
    use super::recent::{PgRecentRepo, RecentRepo};
    use common::recent::{KEPT, SHOWN};
    let recent = PgRecentRepo::new(pool.clone());
    let mut last = Vec::new();
    for i in 0..KEPT + 5 {
        let n = create_node(&pool, "alice", &format!("node {i:02}")).await;
        own(&pool, n.id, "alice").await;
        last = recent
            .record("alice", n.id, Some("alice"))
            .await
            .expect("record");
    }
    assert_eq!(last.len(), SHOWN);
    assert_eq!(last[0].title, format!("node {:02}", KEPT + 4));
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recent_nodes WHERE subject_id = 'alice'")
            .fetch_one(&pool)
            .await
            .expect("count");
    assert_eq!(rows, KEPT as i64);
}

/// Every grant on the database, as (node, subject, role), in order.
async fn all_grants(pool: &PgPool) -> Vec<(uuid::Uuid, String, String)> {
    sqlx::query_as(
        "SELECT node_id, subject_id, role::text FROM permissions ORDER BY node_id, subject_id",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// Migration 071 (#412, friction entry 5): a node whose owner holds no
/// grant on it gets the owner's Owner row; every row that exists stays as
/// it was, a lesser grant of the owner's included; a second run changes
/// nothing.
#[sqlx::test(migrations = false)]
async fn migration_071_gives_each_owner_their_grant_and_changes_no_other(pool: PgPool) {
    apply_migrations(&pool, |version| version < 71).await;
    let grant = |node: uuid::Uuid, who: &'static str, role: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
                 VALUES ($1, $2, $3::permission_role, $2)",
            )
            .bind(node)
            .bind(who)
            .bind(role)
            .execute(&pool)
            .await
            .expect("grant");
        }
    };
    let bare = insert_raw_node(&pool, "alice", "project", "no grant at all", "").await;
    let owned = insert_raw_node(&pool, "alice", "article", "has its grant", "").await;
    grant(owned, "alice", "owner").await;
    let shared = insert_raw_node(&pool, "alice", "area", "only a sharee", "").await;
    grant(shared, "bob", "editor").await;
    let lesser = insert_raw_node(&pool, "carol", "article", "a lesser grant", "").await;
    grant(lesser, "carol", "viewer").await;
    let before = all_grants(&pool).await;

    apply_migrations(&pool, |version| version == 71).await;
    let after = all_grants(&pool).await;
    let mut want = before.clone();
    want.push((bare, "alice".into(), "owner".into()));
    want.push((shared, "alice".into(), "owner".into()));
    want.sort();
    assert_eq!(after, want);

    apply_migrations(&pool, |version| version == 71).await;
    assert_eq!(
        all_grants(&pool).await,
        want,
        "a second run changes nothing"
    );
    apply_migrations(&pool, |version| version > 71).await;
}

/// A restore gives every node's owner their grant, even from an archive
/// that holds none (migration 071's rule), and keeps the archive's own.
#[sqlx::test(migrations = "../migrations")]
async fn a_restore_gives_each_node_its_owners_grant(pool: PgPool) {
    let kept = create_node(&pool, "alice", "grant in the archive").await;
    own(&pool, kept.id, "alice").await;
    let lost = create_node(&pool, "alice", "grant not in the archive").await;
    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    assert!(data.permissions.iter().all(|p| p.node_id != lost.id));

    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");
    let owner = |n: common::id::NodeId| (n.0, "alice".to_string(), "owner".to_string());
    let grants = all_grants(&pool).await;
    assert!(
        grants.contains(&owner(kept.id)) && grants.contains(&owner(lost.id)),
        "{grants:?}"
    );

    // An archive with no grants at all.
    data.permissions.clear();
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");
    let mut want = vec![owner(kept.id), owner(lost.id)];
    want.sort();
    assert_eq!(all_grants(&pool).await, want);
}

/// Migration 053: the repeat rule and the link to the task that scheduled
/// this one are dropped, with the link's index and foreign key. No task is
/// removed and nothing else about any task changes, in the trash or out of
/// it, on a node or on none; and a task that was linked is an ordinary task
/// afterwards.
#[sqlx::test(migrations = false)]
async fn migration_053_drops_the_repeat_rule_and_leaves_every_task_as_it_was(pool: PgPool) {
    // A database that has never seen 053. Rebuilding the old columns on a
    // fully migrated one would hide whatever else 053 did to the table:
    // it would already be done before the first look.
    apply_migrations(&pool, |version| version < 53).await;

    let node = insert_raw_node(&pool, "alice", "project", "garden", "").await;
    // (title, owner, on the node, state, rule, in the trash)
    let seeds = [
        ("never repeated", "alice", true, "open", None, false),
        ("daily", "alice", true, "open", Some("daily"), false),
        ("weekly", "alice", true, "waiting", Some("weekly"), false),
        ("biweekly", "alice", true, "open", Some("biweekly"), false),
        (
            "monthly",
            "alice",
            true,
            "cancelled",
            Some("monthly"),
            false,
        ),
        ("yearly", "alice", true, "open", Some("yearly"), false),
        (
            "a word no release had",
            "alice",
            true,
            "open",
            Some("fortnightly"),
            false,
        ),
        ("on no node", "bob", false, "open", Some("weekly"), false),
        ("in the trash", "alice", true, "open", Some("daily"), true),
        (
            "completed, scheduled the next",
            "alice",
            true,
            "done",
            Some("weekly"),
            false,
        ),
        ("the next one", "alice", true, "open", Some("weekly"), false),
    ];
    let mut ids = std::collections::HashMap::new();
    for (title, owner, on_node, status, rule, trashed) in seeds {
        let id: uuid::Uuid = sqlx::query_scalar(
            "INSERT INTO node_tasks (owner_id, node_id, title, status, priority, focus_date, \
                                     due_date, recurrence, sort_order, completed_at, deleted_at, \
                                     created_at) \
             VALUES ($1, $2, $3, $4::task_status, 'high', '2026-11-02', '2026-11-03', $5, 7, \
                     CASE WHEN $4 = 'done' THEN '2026-11-01T10:00:00Z'::timestamptz END, \
                     CASE WHEN $6 THEN '2026-11-04T10:00:00Z'::timestamptz END, \
                     '2026-10-01T10:00:00Z') RETURNING id",
        )
        .bind(owner)
        .bind(on_node.then_some(node))
        .bind(title)
        .bind(status)
        .bind(rule)
        .bind(trashed)
        .fetch_one(&pool)
        .await
        .expect(title);
        ids.insert(title, id);
    }
    let (parent, child) = (ids["completed, scheduled the next"], ids["the next one"]);
    sqlx::query("UPDATE node_tasks SET recurrence_parent_id = $2 WHERE id = $1")
        .bind(child)
        .bind(parent)
        .execute(&pool)
        .await
        .expect("link");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM node_tasks WHERE recurrence IS NOT NULL"
        )
        .await,
        10,
        "the fixture repeats"
    );
    const SELF_KEYS: &str = "SELECT count(*) FROM pg_constraint \
         WHERE contype = 'f' AND conrelid = 'node_tasks'::regclass \
           AND confrelid = 'node_tasks'::regclass";
    assert_eq!(scalar(&pool, SELF_KEYS).await, 1, "032's foreign key");

    // The table's own shape, without what 053 takes away: every other
    // column (type, null, default), index, constraint and trigger.
    const SHAPE: &str = "SELECT string_agg(line, chr(10) ORDER BY line) FROM ( \
           SELECT 'column ' || column_name || ' ' || udt_name || ' ' || is_nullable || ' ' \
                  || coalesce(column_default, '-') AS line \
           FROM information_schema.columns \
           WHERE table_name = 'node_tasks' \
             AND column_name NOT IN ('recurrence', 'recurrence_parent_id') \
           UNION ALL \
           SELECT 'index ' || indexdef FROM pg_indexes \
           WHERE tablename = 'node_tasks' AND indexname <> 'idx_node_tasks_recurrence_parent' \
           UNION ALL \
           SELECT 'constraint ' || conname || ' ' || pg_get_constraintdef(oid) \
           FROM pg_constraint \
           WHERE conrelid = 'node_tasks'::regclass \
             AND NOT (contype = 'f' AND confrelid = 'node_tasks'::regclass) \
           UNION ALL \
           SELECT 'trigger ' || tgname || ' ' || pg_get_triggerdef(oid) FROM pg_trigger \
           WHERE tgrelid = 'node_tasks'::regclass AND NOT tgisinternal \
         ) shape";
    let shape = || async {
        sqlx::query_scalar::<_, String>(SHAPE)
            .fetch_one(&pool)
            .await
            .expect("shape")
    };
    let shape_before = shape().await;
    assert!(shape_before.contains("column sort_order"), "{shape_before}");
    assert!(shape_before.contains("constraint node_tasks_completed_only_when_done"));

    // Every task as it is, without the two columns that go. Taken after
    // the last fixture write: the link above moved the child's `updated_at`.
    let before: Vec<(uuid::Uuid, String)> = sqlx::query_as(
        "SELECT id, (to_jsonb(t) - 'recurrence' - 'recurrence_parent_id')::text \
         FROM node_tasks t ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .expect("before");
    assert_eq!(before.len(), 11);

    apply_migrations(&pool, |version| version == 53).await;

    let after: Vec<(uuid::Uuid, String)> =
        sqlx::query_as("SELECT id, to_jsonb(t)::text FROM node_tasks t ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("after");
    assert_eq!(after, before, "every task, and nothing but the two columns");
    assert_eq!(shape().await, shape_before, "and nothing else of the table");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM information_schema.columns \
             WHERE table_name = 'node_tasks' \
               AND column_name IN ('recurrence', 'recurrence_parent_id')"
        )
        .await,
        0
    );
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM pg_indexes WHERE indexname = 'idx_node_tasks_recurrence_parent'"
        )
        .await,
        0
    );
    assert_eq!(scalar(&pool, SELF_KEYS).await, 0);

    // The repo below is written for the newest schema. On the way there
    // 054 turns the task on no node into a capture (S5c): 053 itself left
    // it as it was, which the comparison above has shown.
    apply_migrations(&pool, |version| version > 53).await;

    // What was a series is two ordinary tasks. Completing the second makes
    // no third; reopening the first, or deleting it for good, leaves the
    // second alone.
    let tasks = PgTaskRepo::new(pool.clone());
    let (parent, child) = (common::id::TaskId(parent), common::id::TaskId(child));
    let renamed = tasks
        .update(
            child,
            "alice",
            UpdateTaskRequest {
                title: Some("just a task".into()),
                status: Some(TaskStatus::Done),
                ..Default::default()
            },
        )
        .await
        .expect("update");
    assert_eq!(renamed.title, "just a task");
    assert!(renamed.completed_at.is_some());
    tasks
        .update(parent, "alice", status_req(TaskStatus::Open))
        .await
        .expect("reopen");
    assert_eq!(
        scalar(
            &pool,
            "SELECT count(*) FROM node_tasks WHERE deleted_at IS NULL"
        )
        .await,
        9,
        "none made, none retracted (ten, less the one that is a capture now)"
    );
    tasks.delete(child).await.expect("delete");
    assert_eq!(tasks.restore(child).await.expect("restore").id, child);
    sqlx::query("DELETE FROM node_tasks WHERE id = $1")
        .bind(parent.0)
        .execute(&pool)
        .await
        .expect("hard delete");
    assert_eq!(
        tasks.get(child).await.expect("still there").title,
        "just a task"
    );
}

// ── S5c: a task needs a Project (#335) ───────────────────────────────────────

/// One table's shape as text: every column (type, null, default), index,
/// constraint and trigger. A migration test compares it before and after.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn table_shape(pool: &PgPool, table: &str) -> String {
    sqlx::query_scalar::<_, String>(
        "SELECT string_agg(line, chr(10) ORDER BY line) FROM ( \
           SELECT 'column ' || column_name || ' ' || udt_name || ' ' || is_nullable || ' ' \
                  || coalesce(column_default, '-') AS line \
           FROM information_schema.columns WHERE table_name = $1 \
           UNION ALL \
           SELECT 'index ' || indexdef FROM pg_indexes WHERE tablename = $1 \
           UNION ALL \
           SELECT 'constraint ' || conname || ' ' || pg_get_constraintdef(oid) \
           FROM pg_constraint WHERE conrelid = $1::regclass \
           UNION ALL \
           SELECT 'trigger ' || tgname || ' ' || pg_get_triggerdef(oid) FROM pg_trigger \
           WHERE tgrelid = $1::regclass AND NOT tgisinternal \
         ) shape",
    )
    .bind(table)
    .fetch_one(pool)
    .await
    .expect("table shape")
}

/// A capture row as the database holds it, tombstone included.
type CaptureRow = (
    uuid::Uuid,
    String,
    String,
    String,
    Timestamp,
    Timestamp,
    Option<Timestamp>,
);

// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn capture_rows(pool: &PgPool) -> Vec<CaptureRow> {
    sqlx::query_as(
        "SELECT id, owner_id, body, color, created_at, updated_at, deleted_at \
         FROM captures ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .expect("captures")
}

/// Migration 054 (ONTOLOGY §9.3, §9.1): every task with no node becomes a
/// capture, with the text `common::capture::from_nodeless_task` gives, its
/// id, owner, dates and tombstone; a task on a node is not touched; and
/// `node_tasks.node_id` is then required.
#[sqlx::test(migrations = false)]
async fn migration_054_turns_tasks_with_no_node_into_captures_and_requires_a_node(pool: PgPool) {
    use common::backup::BackupTask;
    use common::id::TaskId;
    use common::task::TaskPriority;

    apply_migrations(&pool, |version| version < 54).await;

    let node = insert_raw_node(&pool, "alice", "project", "garden", "").await;
    // A capture that is already there stays as it is.
    sql(
        &pool,
        "INSERT INTO captures (owner_id, body, color) VALUES ('alice', 'already here', 'rose')",
    )
    .await;

    // One due date a month: between them every weekday, and one- and
    // two-digit days, so the SQL's wording meets chrono's on each.
    let dates: Vec<Date> = [
        (2025, 1, 6),
        (2025, 2, 11),
        (2025, 3, 19),
        (2025, 4, 24),
        (2025, 5, 2),
        (2025, 6, 7),
        (2025, 7, 13),
        (2025, 8, 31),
        (2025, 9, 1),
        (2025, 10, 10),
        (2025, 11, 7),
        (2026, 12, 25),
    ]
    .into_iter()
    .map(|(y, m, d)| common::when::ymd(y, m, d).expect("date"))
    .collect();
    let weekdays: std::collections::HashSet<_> = dates.iter().map(|d| d.weekday()).collect();
    assert_eq!(weekdays.len(), 7, "the fixture covers every weekday");

    const STATES: [&str; 4] = ["open", "waiting", "done", "cancelled"];
    // (title, state, due date, in the trash, on the node)
    let mut seeds: Vec<(String, &str, Option<Date>, bool, bool)> = Vec::new();
    for (i, date) in dates.iter().enumerate() {
        // Every state meets a due date, live and in the trash.
        for (j, state) in STATES.iter().enumerate() {
            seeds.push((
                format!("due {i} {state}"),
                state,
                Some(*date),
                (i + j) % 3 == 0,
                false,
            ));
        }
    }
    for state in STATES {
        seeds.push((format!("no date, {state}"), state, None, false, false));
        seeds.push((format!("trashed, {state}"), state, None, true, false));
        // On the node: these must come through untouched.
        seeds.push((
            format!("on the node, {state}"),
            state,
            dates.first().copied(),
            false,
            true,
        ));
        seeds.push((
            format!("on the node, trashed, {state}"),
            state,
            None,
            true,
            true,
        ));
    }
    // Titles the rule must carry as they are.
    seeds.push(("  padded  ".into(), "open", None, false, false));
    seeds.push((" ".into(), "open", None, false, false));
    seeds.push((" ".into(), "done", None, false, false));
    seeds.push((
        "é".repeat(500),
        "cancelled",
        dates.last().copied(),
        false,
        false,
    ));
    seeds.push((
        "it's 100% \"quoted\"".into(),
        "waiting",
        dates.get(4).copied(),
        false,
        false,
    ));

    for (n, (title, state, due, trashed, on_node)) in seeds.iter().enumerate() {
        let owner = if n % 5 == 0 { "bob" } else { "alice" };
        sqlx::query(
            "INSERT INTO node_tasks (owner_id, node_id, title, status, priority, focus_date, \
                                     due_date, sort_order, completed_at, deleted_at, created_at, \
                                     updated_at) \
             VALUES ($1, $2, $3, $4::task_status, 'high', '2025-10-03', $5, 7, \
                     CASE WHEN $4 = 'done' THEN '2025-10-04T10:00:00Z'::timestamptz END, \
                     CASE WHEN $6 THEN '2025-10-20T10:00:00Z'::timestamptz END, \
                     '2025-10-01T10:00:00Z'::timestamptz + make_interval(mins => $7), \
                     '2025-10-02T10:00:00Z'::timestamptz + make_interval(mins => $7))",
        )
        .bind(owner)
        .bind(on_node.then_some(node))
        .bind(title)
        .bind(state)
        .bind(due)
        .bind(trashed)
        .bind(i32::try_from(n).expect("small"))
        .execute(&pool)
        .await
        .expect("seed task");
    }
    let loose = i64::try_from(seeds.iter().filter(|s| !s.4).count()).expect("small");
    let on_node = i64::try_from(seeds.iter().filter(|s| s.4).count()).expect("small");
    assert_eq!((loose, on_node), (61, 8), "the fixture");

    // What the Rust rule makes of each task with no node, tombstone kept.
    type LooseRow = (
        uuid::Uuid,
        String,
        String,
        String,
        Option<Date>,
        Timestamp,
        Timestamp,
        Option<Timestamp>,
    );
    let rows: Vec<LooseRow> = sqlx::query_as(
        "SELECT id, owner_id, title, status::text, due_date, created_at, updated_at, deleted_at \
         FROM node_tasks WHERE node_id IS NULL",
    )
    .fetch_all(&pool)
    .await
    .expect("loose tasks");
    let mut expected: Vec<CaptureRow> = capture_rows(&pool).await;
    assert_eq!(expected.len(), 1, "the capture that was already there");
    for (id, owner_id, title, status, due_date, created_at, updated_at, deleted_at) in rows {
        let task = BackupTask {
            id: TaskId(id),
            node_id: None,
            owner_id,
            title,
            status: TaskStatus::parse(&status).expect("a state"),
            priority: TaskPriority::High,
            focus_date: None,
            due_date,
            sort_order: 7,
            created_at,
            updated_at,
            completed_at: None,
            decision_since: None,
        };
        let c = common::capture::from_nodeless_task(&task).expect("no node: a capture");
        expected.push((
            c.id.0,
            c.owner_id,
            c.body,
            c.color.as_str().to_string(),
            c.created_at,
            c.updated_at,
            deleted_at,
        ));
    }
    expected.sort_by_key(|c| c.0);

    const ON_A_NODE: &str =
        "SELECT id, to_jsonb(t)::text FROM node_tasks t WHERE node_id IS NOT NULL ORDER BY id";
    let kept_before: Vec<(uuid::Uuid, String)> = sqlx::query_as(ON_A_NODE)
        .fetch_all(&pool)
        .await
        .expect("before");
    let tasks_shape = table_shape(&pool, "node_tasks").await;
    let captures_shape = table_shape(&pool, "captures").await;
    assert!(
        tasks_shape.contains("column node_id uuid YES -"),
        "{tasks_shape}"
    );

    apply_migrations(&pool, |version| version == 54).await;

    // Each task with no node is a capture, as the Rust rule has it.
    assert_eq!(capture_rows(&pool).await, expected);
    // Nothing else happened: the tasks on a node, and both tables' shape
    // apart from the one column that is now required.
    let kept_after: Vec<(uuid::Uuid, String)> = sqlx::query_as(ON_A_NODE)
        .fetch_all(&pool)
        .await
        .expect("after");
    assert_eq!(kept_after, kept_before, "a task on a node is not touched");
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM node_tasks").await,
        on_node
    );
    assert_eq!(
        table_shape(&pool, "node_tasks").await,
        tasks_shape.replace("column node_id uuid YES -", "column node_id uuid NO -"),
        "node_id is required, and nothing else of the table changed"
    );
    assert_eq!(table_shape(&pool, "captures").await, captures_shape);

    // A task with no node can't be written any more.
    let refused = sqlx::query(
        "INSERT INTO node_tasks (owner_id, node_id, title) VALUES ('alice', NULL, 'x')",
    )
    .execute(&pool)
    .await;
    assert!(refused.is_err(), "a task with no node must be refused");
    let detached = sqlx::query("UPDATE node_tasks SET node_id = NULL")
        .execute(&pool)
        .await;
    assert!(detached.is_err(), "a task can't be taken off its node");

    // A second run finds nothing to do.
    apply_migrations(&pool, |version| version == 54).await;
    assert_eq!(capture_rows(&pool).await, expected);
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM node_tasks").await,
        on_node
    );

    // On the newest schema, each person finds their own on the wall, and
    // what was in the trash is still in the trash.
    apply_migrations(&pool, |version| version > 54).await;
    use super::capture::{CaptureRepo, PgCaptureRepo};
    let wall = PgCaptureRepo::new(pool.clone());
    for owner in ["alice", "bob"] {
        let live: Vec<uuid::Uuid> = wall
            .list(owner)
            .await
            .expect("wall")
            .into_iter()
            .map(|c| c.id.0)
            .collect();
        let mut want: Vec<uuid::Uuid> = expected
            .iter()
            .filter(|c| c.1 == owner && c.6.is_none())
            .map(|c| c.0)
            .collect();
        let mut got = live.clone();
        got.sort();
        want.sort();
        assert_eq!(got, want, "{owner}'s wall");
        assert!(!want.is_empty(), "{owner} had loose tasks");
    }
}

/// S5c: an archive may still hold a task with no node (any format up to
/// this release's could). The restore lands it as a capture, by the rule
/// migration 054 applied, and never as a task: the table would refuse it,
/// and the whole restore with it.
#[sqlx::test(migrations = "../migrations")]
async fn a_restore_turns_a_task_with_no_node_into_a_capture(pool: PgPool) {
    use super::capture::{CaptureRepo, PgCaptureRepo};
    use common::backup::{BackupData, BackupTask};
    use common::id::TaskId;
    use common::task::TaskPriority;

    let host = a_project(&pool, "alice", "restore task host", None).await;
    let nodes = PgNodeRepo::new(pool.clone()).list_all().await.unwrap();
    let at = Timestamp::now() - Duration::days(40);
    let task =
        |n: u128, node: Option<common::id::NodeId>, status: TaskStatus, title: &str| BackupTask {
            id: TaskId(uuid::Uuid::from_u128(n)),
            node_id: node,
            owner_id: "alice".into(),
            title: title.into(),
            status,
            priority: TaskPriority::High,
            focus_date: None,
            due_date: common::when::ymd(2025, 11, 7),
            sort_order: 3,
            created_at: at,
            updated_at: at,
            completed_at: None,
            decision_since: None,
        };
    let on_node = task(1, Some(host.id), TaskStatus::Open, "on its project");
    let loose = task(2, None, TaskStatus::Open, "call the bank");
    let loose_done = task(3, None, TaskStatus::Done, "post the letter");
    let data = BackupData {
        nodes,
        tasks: vec![on_node.clone(), loose.clone(), loose_done.clone()],
        ..BackupData::default()
    };
    let mut tx = pool.begin().await.unwrap();
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("an archive with a task on no node still restores");
    tx.commit().await.unwrap();

    let tasks: Vec<(uuid::Uuid, uuid::Uuid)> =
        sqlx::query_as("SELECT id, node_id FROM node_tasks ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        tasks,
        vec![(on_node.id.0, host.id.0)],
        "only the one on a node"
    );

    let mut wall = PgCaptureRepo::new(pool.clone())
        .list("alice")
        .await
        .unwrap();
    wall.sort_by_key(|c| c.id.0);
    let said: Vec<(uuid::Uuid, &str)> = wall.iter().map(|c| (c.id.0, c.body.as_str())).collect();
    assert_eq!(
        said,
        vec![
            (loose.id.0, "Fri 7 Nov 2025: call the bank"),
            (loose_done.id.0, "Done: post the letter"),
        ],
        "same ids, and the text of `capture::nodeless_task_text`"
    );
    assert!(wall.iter().all(|c| c.created_at == wall[0].created_at));
}

/// S5c, the repo's own guard: the route refuses a request to take a task
/// off its node before it gets here. Were one to arrive, the task stays
/// where it is and the update's other fields still land; the database is
/// never asked for the NULL it refuses, which would answer as a 500.
#[sqlx::test(migrations = "../migrations")]
async fn an_update_never_takes_a_task_off_its_node(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let project = a_project(&pool, "alice", "home", None).await.id;
    let other = a_project(&pool, "alice", "elsewhere", None).await.id;
    let task = tasks
        .create(project, "alice", task_req("stay put"))
        .await
        .expect("create");

    let asked_to_detach = UpdateTaskRequest {
        title: Some("renamed".into()),
        node_id: Some(None),
        ..Default::default()
    };
    let after = tasks
        .update(task.id, "alice", asked_to_detach)
        .await
        .expect("update");
    assert_eq!(after.node_id, project, "still on its Project");
    assert_eq!(after.title, "renamed");

    // A move still moves, and leaving the node out still leaves it.
    let moved = tasks
        .update(
            task.id,
            "alice",
            UpdateTaskRequest {
                node_id: Some(Some(other)),
                ..Default::default()
            },
        )
        .await
        .expect("move");
    assert_eq!(moved.node_id, other);
    let untouched = tasks
        .update(task.id, "alice", status_req(TaskStatus::Waiting))
        .await
        .expect("update");
    assert_eq!(untouched.node_id, other);
}

// ── S5d: a task can depend on another task (#338) ────────────────────────────

use super::task_dependency::{PgTaskDependencyRepo, TaskDependencyRepo};
use common::id::TaskId as Tid;

/// A link straight into the table, past the repo's checks.
// Fixture helpers; see `create_node`.
#[allow(clippy::expect_used)]
async fn raw_dep(pool: &PgPool, task: uuid::Uuid, depends_on: uuid::Uuid) {
    sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES ($1, $2)")
        .bind(task)
        .bind(depends_on)
        .execute(pool)
        .await
        .expect("raw dependency");
}

#[allow(clippy::expect_used)]
async fn set_task_state(pool: &PgPool, task: uuid::Uuid, state: &str) {
    sqlx::query(
        "UPDATE node_tasks SET status = $2::task_status, \
         completed_at = CASE WHEN $2 = 'done' THEN now() END WHERE id = $1",
    )
    .bind(task)
    .bind(state)
    .execute(pool)
    .await
    .expect("task state");
}

#[allow(clippy::expect_used)]
async fn trash_task(pool: &PgPool, task: uuid::Uuid) {
    sqlx::query("UPDATE node_tasks SET deleted_at = now() WHERE id = $1")
        .bind(task)
        .execute(pool)
        .await
        .expect("trash a task");
}

#[allow(clippy::expect_used)]
async fn dep_pairs(pool: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT a.title, b.title FROM task_dependencies d \
         JOIN node_tasks a ON a.id = d.task_id JOIN node_tasks b ON b.id = d.depends_on_id \
         ORDER BY a.title COLLATE \"C\", b.title COLLATE \"C\"",
    )
    .fetch_all(pool)
    .await
    .expect("dependency pairs")
}

fn titles(links: &[common::task_dependency::TaskLink]) -> Vec<&str> {
    links.iter().map(|l| l.title.as_str()).collect()
}

/// The 422 a refused dependency answers with.
// Fixture helper; see `create_node`.
#[allow(clippy::panic)]
fn dep_refusal(result: Result<(), EmberTroveError>) -> String {
    match result {
        Err(EmberTroveError::Validation(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Migration 055 adds the table and touches no task. The table holds a
/// pair once and never a task with itself, and a task deleted for good
/// takes its links with it, from either side.
#[sqlx::test(migrations = false)]
async fn migration_055_adds_task_dependencies_and_leaves_every_task_as_it_was(pool: PgPool) {
    apply_migrations(&pool, |version| version < 55).await;

    let node = insert_raw_node(&pool, "alice", "project", "garden", "").await;
    let a = raw_task(&pool, "alice", node, "a").await;
    let b = raw_task(&pool, "alice", node, "b").await;
    let c = raw_task(&pool, "alice", node, "c").await;
    trash_task(&pool, c).await;
    set_task_state(&pool, b, "done").await;

    let exists = "SELECT count(*) FROM pg_tables WHERE tablename = 'task_dependencies'";
    assert_eq!(scalar(&pool, exists).await, 0, "not there before 055");
    let tasks = "SELECT md5(string_agg(t::text, ',' ORDER BY t.id)) FROM node_tasks t";
    let rows_before: String = sqlx::query_scalar(tasks).fetch_one(&pool).await.unwrap();
    let shape_before = table_shape(&pool, "node_tasks").await;

    apply_migrations(&pool, |version| version == 55).await;

    let rows_after: String = sqlx::query_scalar(tasks).fetch_one(&pool).await.unwrap();
    assert_eq!(rows_after, rows_before, "no task changed");
    assert_eq!(table_shape(&pool, "node_tasks").await, shape_before);

    let shape = table_shape(&pool, "task_dependencies").await;
    for line in [
        "column task_id uuid NO -",
        "column depends_on_id uuid NO -",
        "column created_at timestamptz NO now()",
        "constraint task_dependencies_pkey PRIMARY KEY (task_id, depends_on_id)",
        "constraint task_dependencies_not_itself CHECK ((task_id <> depends_on_id))",
        "constraint task_dependencies_task_id_fkey FOREIGN KEY (task_id) \
         REFERENCES node_tasks(id) ON DELETE CASCADE",
        "constraint task_dependencies_depends_on_id_fkey FOREIGN KEY (depends_on_id) \
         REFERENCES node_tasks(id) ON DELETE CASCADE",
        "task_dependencies_depends_on_idx ON public.task_dependencies USING btree (depends_on_id)",
    ] {
        assert!(shape.contains(line), "missing `{line}` in:\n{shape}");
    }
    assert_eq!(shape.lines().count(), 9, "nothing else:\n{shape}");

    raw_dep(&pool, a, b).await;
    raw_dep(&pool, a, c).await;
    raw_dep(&pool, b, c).await;
    let insert = "INSERT INTO task_dependencies (task_id, depends_on_id) VALUES ($1, $2)";
    let itself = sqlx::query(insert).bind(a).bind(a).execute(&pool).await;
    assert!(itself.is_err(), "a task can't wait for itself");
    let again = sqlx::query(insert).bind(a).bind(b).execute(&pool).await;
    assert!(again.is_err(), "a pair is stored once");
    let nobody = sqlx::query(insert)
        .bind(a)
        .bind(uuid::Uuid::new_v4())
        .execute(&pool)
        .await;
    assert!(nobody.is_err(), "both ends are tasks");

    // A second run changes nothing and loses nothing.
    apply_migrations(&pool, |version| version == 55).await;
    assert_eq!(table_shape(&pool, "task_dependencies").await, shape);
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM task_dependencies").await,
        3
    );

    // The prerequisite's side: c goes, and a → c and b → c with it.
    sql(&pool, &format!("DELETE FROM node_tasks WHERE id = '{c}'")).await;
    assert_eq!(dep_pairs(&pool).await, [("a".to_string(), "b".to_string())]);
    // The waiting side: a goes, and a → b with it.
    sql(&pool, &format!("DELETE FROM node_tasks WHERE id = '{a}'")).await;
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM task_dependencies").await,
        0
    );

    apply_migrations(&pool, |version| version > 55).await;
}

/// §6.4: "cycles are rejected". However the loop would run: straight
/// back, round a chain, through a task in the trash or through one the
/// caller can't see. A diamond is no loop.
#[sqlx::test(migrations = "../migrations")]
async fn a_loop_of_dependencies_is_refused_however_it_runs(pool: PgPool) {
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let p = a_project(&pool, "alice", "loops", None).await.id.0;
    let hidden = a_project(&pool, "bob", "bob's own", None).await.id.0;
    let task = |title: &'static str| raw_task(&pool, "alice", p, title);
    let (a, b, c, d) = (
        task("a").await,
        task("b").await,
        task("c").await,
        task("d").await,
    );
    let add = |x: uuid::Uuid, y: uuid::Uuid| deps.add(Tid(x), Tid(y));

    add(a, b).await.expect("a waits for b");
    assert!(
        dep_refusal(add(b, a).await).contains("loop"),
        "straight back"
    );
    add(b, c).await.expect("b waits for c");
    assert!(
        dep_refusal(add(c, a).await).contains("loop"),
        "round a chain"
    );
    // A diamond: a → b → c and a → d → c.
    add(a, d).await.expect("a waits for d");
    add(d, c).await.expect("d waits for c");
    add(a, c).await.expect("and straight for c: still no loop");

    // The same pair again is a repeat (409), not a loop.
    assert!(matches!(
        add(a, b).await,
        Err(EmberTroveError::AlreadyExists(_))
    ));
    // A task with itself: refused by the table, said as the rule.
    assert!(dep_refusal(add(a, a).await).contains("itself"));

    // Through the trash: x → y → z, with y in the trash. Restoring y
    // would bring the chain back, so z → x is a loop now.
    let (x, y, z) = (task("x").await, task("y").await, task("z").await);
    add(x, y).await.expect("x waits for y");
    add(y, z).await.expect("y waits for z");
    trash_task(&pool, y).await;
    assert!(
        dep_refusal(add(z, x).await).contains("loop"),
        "through the trash"
    );

    // Through a task alice can't see: m → h → n, h on bob's own node.
    let (m, n) = (task("m").await, task("n").await);
    let h = raw_task(&pool, "bob", hidden, "hidden").await;
    raw_dep(&pool, m, h).await;
    raw_dep(&pool, h, n).await;
    let refused = dep_refusal(add(n, m).await);
    assert!(refused.contains("loop"), "through a hidden task: {refused}");
    assert!(
        !refused.contains("hidden"),
        "and it names nothing: {refused}"
    );

    // A task that isn't there: the route's 404, never a 500.
    let gone = add(a, uuid::Uuid::new_v4()).await;
    assert!(
        matches!(gone, Err(EmberTroveError::NotFound(_))),
        "{gone:?}"
    );
}

/// A loop that got in some other way must not hang the check that walks it.
#[sqlx::test(migrations = "../migrations")]
async fn an_old_loop_of_dependencies_does_not_hang_the_check(pool: PgPool) {
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let p = a_project(&pool, "alice", "old loop", None).await.id.0;
    let x = raw_task(&pool, "alice", p, "x").await;
    let y = raw_task(&pool, "alice", p, "y").await;
    let z = raw_task(&pool, "alice", p, "z").await;
    raw_dep(&pool, x, y).await;
    raw_dep(&pool, y, x).await;
    deps.add(Tid(z), Tid(x)).await.expect("into the old loop");
    let refused = dep_refusal(deps.add(Tid(y), Tid(z)).await);
    assert!(refused.contains("loop"), "{refused}");
    // The picker walks the same links the other way, from inside the old
    // loop: everything that waits for x, which x itself does through y.
    let offered = deps
        .candidates(Tid(x), "alice", "")
        .await
        .expect("the picker ends too");
    assert!(offered.is_empty(), "y and z both wait for x: {offered:?}");
}

/// Two inserts at once, each of which alone is fine: only one may land.
/// This is what the advisory lock is for; without it both pass the check.
#[sqlx::test(migrations = "../migrations")]
async fn two_dependencies_added_at_once_cannot_close_a_loop(pool: PgPool) {
    let p = a_project(&pool, "alice", "at once", None).await.id.0;
    let a = raw_task(&pool, "alice", p, "a").await;
    let b = raw_task(&pool, "alice", p, "b").await;
    for _ in 0..10 {
        sql(&pool, "DELETE FROM task_dependencies").await;
        let (one, two) = (
            PgTaskDependencyRepo::new(pool.clone()),
            PgTaskDependencyRepo::new(pool.clone()),
        );
        let (r1, r2) = tokio::join!(one.add(Tid(a), Tid(b)), two.add(Tid(b), Tid(a)));
        assert_eq!(
            usize::from(r1.is_ok()) + usize::from(r2.is_ok()),
            1,
            "exactly one of a → b and b → a: {r1:?} / {r2:?}"
        );
    }
}

/// The limit counts every link of the task, whoever is shown it, so it
/// bounds what is stored: it can't be stepped round through the trash or
/// through a node the caller can't see. Someone who may edit the task is
/// told how many of its prerequisites they aren't shown, and can remove
/// those.
#[sqlx::test(migrations = "../migrations")]
async fn the_dependency_limit_counts_every_link_and_editors_can_clear_what_they_are_not_shown(
    pool: PgPool,
) {
    use common::task_dependency::MAX_PREREQUISITES;
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let shared = a_project(&pool, "alice", "shared", None).await.id;
    grant(&pool, shared, "bob", "editor").await;
    let bobs = a_project(&pool, "bob", "bob's own", None).await.id.0;
    let t = raw_task(&pool, "alice", shared.0, "the task").await;

    let mut on_shared = Vec::new();
    for i in 0..MAX_PREREQUISITES - 5 {
        let p = raw_task(&pool, "alice", shared.0, &format!("shared {i}")).await;
        raw_dep(&pool, t, p).await;
        on_shared.push(p);
    }
    for i in 0..5 {
        let p = raw_task(&pool, "bob", bobs, &format!("bob's {i}")).await;
        raw_dep(&pool, t, p).await;
    }
    let one_more = raw_task(&pool, "alice", shared.0, "one more").await;

    // Fifty links: no more, for bob who sees them all and for alice who
    // sees forty-five.
    for _ in ["bob", "alice"] {
        let refused = dep_refusal(deps.add(Tid(t), Tid(one_more)).await);
        assert!(refused.contains("at most 50"), "{refused}");
    }
    // Nor after one of them goes to the trash: the link is still there.
    trash_task(&pool, on_shared[0]).await;
    let refused = dep_refusal(deps.add(Tid(t), Tid(one_more)).await);
    assert!(refused.contains("at most 50"), "{refused}");

    // Who isn't shown what: alice not bob's five nor the trashed one;
    // bob, and an admin, only the trashed one.
    let not_shown = |who: Option<&'static str>| {
        let deps = &deps;
        async move { deps.not_shown(Tid(t), who).await.expect("count") }
    };
    assert_eq!(not_shown(Some("alice")).await, 6);
    assert_eq!(not_shown(Some("bob")).await, 1);
    assert_eq!(not_shown(None).await, 1);
    // A task that has none.
    assert_eq!(
        deps.not_shown(Tid(one_more), Some("alice")).await.unwrap(),
        0
    );

    // Alice takes out the ones she isn't shown, and only those.
    let removed = deps
        .remove_not_shown(Tid(t), Some("alice"))
        .await
        .expect("clear");
    assert_eq!(removed, 6);
    assert_eq!(not_shown(Some("alice")).await, 0);
    let (shown, _) = deps.list(Tid(t), Some("alice")).await.expect("list");
    assert_eq!(
        shown.len(),
        MAX_PREREQUISITES - 6,
        "what she saw is untouched"
    );
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM task_dependencies").await,
        44
    );
    // A second time there is nothing to remove.
    assert_eq!(
        deps.remove_not_shown(Tid(t), Some("alice")).await.unwrap(),
        0
    );
    deps.add(Tid(t), Tid(one_more))
        .await
        .expect("under the limit again");
}

/// SECURITY (review of 2026-11-16): a link whose other task a person
/// can't see still decides which dependencies are refused as loops. An
/// editor of someone's Project could tie two of its tasks together
/// through a task of their own, and the Project's owner could neither see
/// why "C waits for A" was refused nor undo it, even after ending the
/// share. The owner is told that A waits for something they aren't shown,
/// and removes it. The same goes for a chain through the trash.
#[sqlx::test(migrations = "../migrations")]
async fn a_chain_planted_through_a_hidden_task_can_be_found_and_removed(pool: PgPool) {
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let hers = a_project(&pool, "alice", "alice's", None).await.id;
    grant(&pool, hers, "bob", "editor").await;
    let his = a_project(&pool, "bob", "bob's own", None).await.id.0;
    let a = raw_task(&pool, "alice", hers.0, "a").await;
    let c = raw_task(&pool, "alice", hers.0, "c").await;
    let b = raw_task(&pool, "bob", his, "b").await;

    // Bob: a waits for his b, and his b waits for c.
    deps.add(Tid(a), Tid(b)).await.expect("a → b");
    deps.add(Tid(b), Tid(c)).await.expect("b → c");
    // The share ends.
    sql(
        &pool,
        "DELETE FROM permissions WHERE subject_id = 'bob' AND role = 'editor'",
    )
    .await;

    // Alice sees nothing between a and c, and can't make c wait for a.
    let (blocked_by, blocks) = deps.list(Tid(a), Some("alice")).await.expect("list");
    assert!(blocked_by.is_empty() && blocks.is_empty());
    assert!(dep_refusal(deps.add(Tid(c), Tid(a)).await).contains("loop"));
    // She can't name the link to remove it.
    assert!(deps.remove(Tid(a), Tid(b), Some("alice")).await.is_err());

    // But she is told a waits for something she isn't shown, and removes it.
    assert_eq!(deps.not_shown(Tid(a), Some("alice")).await.unwrap(), 1);
    assert_eq!(deps.not_shown(Tid(c), Some("alice")).await.unwrap(), 0);
    assert_eq!(
        deps.remove_not_shown(Tid(a), Some("alice")).await.unwrap(),
        1
    );
    deps.add(Tid(c), Tid(a)).await.expect("c → a, now");
    // Bob's own link, from his task, is his: it stays.
    assert_eq!(
        dep_pairs(&pool).await,
        [
            ("b".to_string(), "c".to_string()),
            ("c".to_string(), "a".to_string())
        ]
    );

    // Through the trash, all her own: x → y → z, y in the trash.
    let x = raw_task(&pool, "alice", hers.0, "x").await;
    let y = raw_task(&pool, "alice", hers.0, "y").await;
    let z = raw_task(&pool, "alice", hers.0, "z").await;
    deps.add(Tid(x), Tid(y)).await.expect("x → y");
    deps.add(Tid(y), Tid(z)).await.expect("y → z");
    trash_task(&pool, y).await;
    assert!(dep_refusal(deps.add(Tid(z), Tid(x)).await).contains("loop"));
    // An admin isn't shown a trashed task either, and is told the same.
    assert_eq!(deps.not_shown(Tid(x), None).await.unwrap(), 1);
    assert_eq!(
        deps.remove_not_shown(Tid(x), Some("alice")).await.unwrap(),
        1
    );
    deps.add(Tid(z), Tid(x)).await.expect("z → x, now");
}

/// SECURITY (#349): "not shown" means shown neither to the reader nor to
/// the owner of the task's Project. Before it, an editor of a shared
/// Project was told how many of a task's prerequisites sit on the owner's
/// private Projects, and could remove them all.
#[sqlx::test(migrations = "../migrations")]
async fn an_editor_is_not_told_of_the_owners_private_prerequisites(pool: PgPool) {
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let shared = a_project(&pool, "alice", "shared", None).await.id;
    grant(&pool, shared, "bob", "editor").await;
    let private = a_project(&pool, "alice", "alice's private", None)
        .await
        .id
        .0;
    let bobs = a_project(&pool, "bob", "bob's own", None).await.id.0;
    // A third person's Project, shared with alice alone.
    let lent = a_project(&pool, "zed", "zed's, lent to alice", None)
        .await
        .id
        .0;
    share(&pool, lent, "alice").await;

    let t = raw_task(&pool, "alice", shared.0, "the task").await;
    let hers = raw_task(&pool, "alice", private, "on her private project").await;
    let his = raw_task(&pool, "bob", bobs, "on bob's project").await;
    let zeds = raw_task(&pool, "zed", lent, "on the lent project").await;
    let gone = raw_task(&pool, "alice", shared.0, "in the trash").await;
    // In the trash too, but on her private Project: still hers alone.
    let hers_gone = raw_task(&pool, "alice", private, "private, in the trash").await;
    for p in [hers, his, zeds, gone, hers_gone] {
        raw_dep(&pool, t, p).await;
    }
    trash_task(&pool, gone).await;
    trash_task(&pool, hers_gone).await;

    let not_shown = |who: Option<&'static str>| {
        let deps = &deps;
        async move { deps.not_shown(Tid(t), who).await.expect("count") }
    };
    // Bob sees his own; alice's private ones (the one in the trash too)
    // and the lent one are shown to the owner, so they are not his to
    // hear of. Only the trashed task on the Project he does see.
    assert_eq!(not_shown(Some("bob")).await, 1);
    // Alice: bob's, and both of hers in the trash.
    assert_eq!(not_shown(Some("alice")).await, 3);
    assert_eq!(not_shown(None).await, 2, "an admin: the trash");

    // Bob's remove takes that one trashed link and leaves the owner's.
    assert_eq!(deps.remove_not_shown(Tid(t), Some("bob")).await.unwrap(), 1);
    assert_eq!(
        dep_pairs(&pool).await,
        [
            ("the task".to_string(), "on bob's project".to_string()),
            ("the task".to_string(), "on her private project".to_string()),
            ("the task".to_string(), "on the lent project".to_string()),
            ("the task".to_string(), "private, in the trash".to_string()),
        ]
    );
    assert_eq!(not_shown(Some("bob")).await, 0);
    // Zed stops lending: now the owner isn't shown it either, and whoever
    // edits the task may hear of it and clear it.
    sql(
        &pool,
        "DELETE FROM permissions WHERE subject_id = 'alice' AND role = 'viewer'",
    )
    .await;
    assert_eq!(not_shown(Some("bob")).await, 1);
    assert_eq!(not_shown(Some("alice")).await, 3);
    assert_eq!(
        deps.remove_not_shown(Tid(t), Some("alice")).await.unwrap(),
        3
    );
    assert_eq!(
        dep_pairs(&pool).await,
        [("the task".to_string(), "on her private project".to_string())]
    );
}

/// What "the node's owner" means in the rule (#349), pinned so a change
/// to it is a decision: the account the node belongs to
/// (`nodes.owner_id`), seeing by ownership or by a grant.
/// - Someone else who holds an Owner grant is an editor here: a link
///   they make to a private node of theirs is hidden from the node's
///   owner, who is told of it and may clear it.
/// - What an admin sees by role is not in the database, so it is not
///   "the owner sees it": an admin's link from a node of theirs to a
///   node they can open only as admin counts for that node's editors.
/// - Two editors learn one thing together: one links the node to a third
///   person's node, and the other's count says whether the owner can see
///   it. Refusing the link when it is made would tell the first the same.
#[sqlx::test(migrations = "../migrations")]
async fn the_owner_of_the_rule_is_the_account_the_node_belongs_to(pool: PgPool) {
    let edges = PgEdgeRepo::new(pool.clone());
    let node = |owner: &'static str, title: &'static str| {
        insert_raw_node(&pool, owner, "project", title, "")
    };
    let n = node("alice", "the node").await;
    own(&pool, Nid(n), "alice").await;
    grant(&pool, Nid(n), "cora", "owner").await;
    grant(&pool, Nid(n), "bob", "editor").await;
    let not_shown = |who: Option<&'static str>| {
        let edges = &edges;
        async move { edges.not_shown(Nid(n), who).await.expect("count") }
    };

    // A second owner by grant links it to a private node of hers.
    let coras = node("cora", "cora's private").await;
    raw_edge(&pool, n, coras, "references").await;
    assert_eq!(not_shown(Some("alice")).await, 1);
    assert_eq!(not_shown(Some("bob")).await, 1);
    assert_eq!(not_shown(Some("cora")).await, 0, "she sees it");

    // A third person's node, shared with bob alone. Bob links to it: what
    // alice and cora are told turns on whether alice can see it.
    let zeds = node("zed", "zed's").await;
    share(&pool, zeds, "bob").await;
    raw_edge(&pool, n, zeds, "depends_on").await;
    assert_eq!(not_shown(Some("bob")).await, 1, "only cora's");
    assert_eq!(not_shown(Some("cora")).await, 1, "only zed's");
    assert_eq!(not_shown(Some("alice")).await, 2);
    share(&pool, zeds, "alice").await;
    assert_eq!(not_shown(Some("cora")).await, 0, "the owner sees zed's now");
    assert_eq!(not_shown(Some("alice")).await, 1);

    // Sight by the admin role is not sight by ownership or grant: the
    // rule reads the database, and an admin reader is asked for as
    // nobody in particular.
    assert_eq!(not_shown(None).await, 0);
}

/// The links touching `node`, as (type, whether it runs from the node).
#[allow(clippy::expect_used)]
async fn links_of(pool: &PgPool, node: uuid::Uuid) -> Vec<(String, bool)> {
    sqlx::query_as(
        "SELECT edge_type::text, source_id = $1 FROM edges \
         WHERE source_id = $1 OR target_id = $1 ORDER BY 1, 2",
    )
    .bind(node)
    .fetch_all(pool)
    .await
    .expect("links of a node")
}

/// Hidden links (#349, ONTOLOGY §14). Someone a node is shared with as an
/// editor can link it to a node of theirs that its owner can't see. The
/// owner is shown no such link, and it still decides loops and "Blocked".
/// Whoever may edit the node is told how many there are, never which, and
/// removes them together.
#[sqlx::test(migrations = "../migrations")]
async fn a_nodes_editors_are_told_how_many_links_they_are_not_shown_and_clear_them(pool: PgPool) {
    use common::edge::EdgeType;
    let edges = PgEdgeRepo::new(pool.clone());
    let n = insert_raw_node(&pool, "alice", "project", "the node", "").await;
    own(&pool, Nid(n), "alice").await;
    grant(&pool, Nid(n), "bob", "editor").await;
    grant(&pool, Nid(n), "carol", "editor").await;
    share(&pool, n, "dave").await;

    // Every type, both ways, each to a private node of bob's.
    let mut theirs_to_clear = 0;
    for t in EdgeType::ALL {
        for outgoing in [true, false] {
            let way = if outgoing { "from" } else { "into" };
            let title = format!("bob's, {} {way}", t.as_str());
            let other = insert_raw_node(&pool, "bob", "project", &title, "").await;
            let (source, target) = if outgoing { (n, other) } else { (other, n) };
            raw_edge(&pool, source, target, t.as_str()).await;
            theirs_to_clear += u32::from(t.is_its_nodes_to_clear(outgoing));
        }
    }
    // Five made by hand from the node, and "related to" into it.
    assert_eq!(theirs_to_clear, 6);
    // Two links the owner does see: to a private node of her own, and to
    // one of bob's that he shares with her.
    let mine = insert_raw_node(&pool, "alice", "project", "alice's private", "").await;
    let lent = insert_raw_node(&pool, "bob", "project", "bob's, lent to alice", "").await;
    share(&pool, lent, "alice").await;
    raw_edge(&pool, n, mine, "references").await;
    raw_edge(&pool, n, lent, "references").await;
    let all = links_of(&pool, n).await.len();
    assert_eq!(all, 14);

    let not_shown = |who: Option<&'static str>| {
        let edges = &edges;
        async move { edges.not_shown(Nid(n), who).await.expect("count") }
    };
    let listed = |who: Option<&'static str>| {
        let edges = &edges;
        async move {
            edges
                .list_for_node_with_titles(Nid(n), who)
                .await
                .expect("list")
                .len()
        }
    };
    // The owner and the other editor: the six. The link's maker and an
    // admin see every one of them: none. A viewer and a stranger are told
    // nothing, by the statement itself.
    assert_eq!(not_shown(Some("alice")).await, 6);
    assert_eq!(not_shown(Some("carol")).await, 6);
    assert_eq!(not_shown(Some("bob")).await, 0);
    assert_eq!(not_shown(None).await, 0);
    assert_eq!(not_shown(Some("dave")).await, 0, "a viewer");
    assert_eq!(not_shown(Some("mallory")).await, 0, "a stranger");
    // SECURITY: carol can't see the owner's two either, and is not told
    // of them: the owner sees them.
    assert_eq!(listed(Some("carol")).await, 0);
    // For the owner every link is in exactly one place: listed, counted,
    // or left to someone else (the hidden home, bob's links into the
    // node, the wiki links).
    assert_eq!(listed(Some("alice")).await, 2);
    assert_eq!(2 + 6 + (12 - 6), all);
    assert_eq!(listed(Some("bob")).await, 13, "all but alice's private one");

    // No one who is told of none removes any.
    for who in [Some("bob"), None, Some("dave"), Some("mallory")] {
        let removed = edges.remove_not_shown(Nid(n), who).await.expect("remove");
        assert_eq!(removed, 0, "{who:?}");
    }
    assert_eq!(links_of(&pool, n).await.len(), all);

    // Bob stops lending: the link is still there, and no longer shown to
    // the owner. Nothing was written to the links.
    sql(
        &pool,
        "DELETE FROM permissions WHERE subject_id = 'alice' AND role = 'viewer'",
    )
    .await;
    assert_eq!(not_shown(Some("alice")).await, 7);
    assert_eq!(not_shown(Some("carol")).await, 7);
    assert_eq!(not_shown(Some("bob")).await, 0);
    assert_eq!(links_of(&pool, n).await.len(), all);

    // SECURITY: a wiki link never counts, so writing `[[a guess]]` and
    // watching the count says nothing about whether that title exists.
    let guess = insert_raw_node(&pool, "bob", "project", "a guess", "").await;
    let other_guess = insert_raw_node(&pool, "bob", "project", "another guess", "").await;
    edges
        .sync_wikilinks(Nid(n), &[Nid(guess), Nid(other_guess)])
        .await
        .expect("sync");
    assert_eq!(not_shown(Some("alice")).await, 7);

    // Carol clears them (any editor may): those seven and nothing else.
    assert_eq!(
        edges.remove_not_shown(Nid(n), Some("carol")).await.unwrap(),
        7
    );
    assert_eq!(not_shown(Some("alice")).await, 0);
    assert_eq!(not_shown(Some("carol")).await, 0);
    let left: Vec<(String, bool)> = [
        ("contains", false),     // the hidden home: the Home row's
        ("depends_on", false),   // bob's node's own links
        ("derived_from", false), //
        ("references", false),   //
        ("references", true),    // to alice's private node
        ("wiki_link", false),
        ("wiki_link", true), // the two guesses
        ("wiki_link", true),
    ]
    .into_iter()
    .map(|(t, from)| (t.to_string(), from))
    .collect();
    assert_eq!(links_of(&pool, n).await, left);
    assert_eq!(
        edges.remove_not_shown(Nid(n), Some("alice")).await.unwrap(),
        0
    );
}

/// SECURITY (#349): the count and the remove never reach the owner's own
/// private links. "Hidden from the reader" alone would tell an editor of
/// a shared node how many private nodes its owner links it to, and give
/// them one button that deletes every one of those links.
#[sqlx::test(migrations = "../migrations")]
async fn an_editor_is_not_told_of_and_cannot_clear_the_owners_private_links(pool: PgPool) {
    let edges = PgEdgeRepo::new(pool.clone());
    let node = |owner: &'static str, title: &'static str| {
        insert_raw_node(&pool, owner, "project", title, "")
    };
    let n = node("alice", "the node").await;
    own(&pool, Nid(n), "alice").await;
    grant(&pool, Nid(n), "bob", "editor").await;
    let (p1, p2, p3, p4) = (
        node("alice", "private 1").await,
        node("alice", "private 2").await,
        node("alice", "private 3").await,
        node("alice", "private 4").await,
    );
    // A third person's node, shared with alice alone.
    let lent = node("zed", "zed's, lent to alice").await;
    share(&pool, lent, "alice").await;
    raw_edge(&pool, n, p1, "depends_on").await;
    raw_edge(&pool, n, p2, "references").await;
    raw_edge(&pool, p3, n, "related_to").await;
    raw_edge(&pool, n, p4, "contains").await;
    raw_edge(&pool, n, lent, "derived_from").await;

    // Bob sees none of the five other ends, and is told of none.
    let shown = edges
        .list_for_node_with_titles(Nid(n), Some("bob"))
        .await
        .expect("list");
    assert!(shown.is_empty());
    for who in ["bob", "alice"] {
        assert_eq!(
            edges.not_shown(Nid(n), Some(who)).await.unwrap(),
            0,
            "{who}"
        );
        assert_eq!(
            edges.remove_not_shown(Nid(n), Some(who)).await.unwrap(),
            0,
            "{who}"
        );
    }
    assert_eq!(links_of(&pool, n).await.len(), 5);

    // Zed stops lending. That one link is now hidden from the owner too:
    // either of them may hear of it, and bob may clear it. Her own four
    // stay.
    sql(
        &pool,
        "DELETE FROM permissions WHERE subject_id = 'alice' AND role = 'viewer'",
    )
    .await;
    assert_eq!(edges.not_shown(Nid(n), Some("alice")).await.unwrap(), 1);
    assert_eq!(edges.not_shown(Nid(n), Some("bob")).await.unwrap(), 1);
    assert_eq!(
        edges.remove_not_shown(Nid(n), Some("bob")).await.unwrap(),
        1
    );
    let left: Vec<(String, bool)> = [
        ("contains", true),
        ("depends_on", true),
        ("references", true),
        ("related_to", false),
    ]
    .into_iter()
    .map(|(t, from)| (t.to_string(), from))
    .collect();
    assert_eq!(links_of(&pool, n).await, left);
}

/// SECURITY (#349): a link the owner isn't shown still decides which new
/// links are refused as loops. An editor ties two of the owner's nodes
/// together through a node of their own; after the share ends the owner
/// sees nothing between them and can't link them the other way. She is
/// told the node has a link she isn't shown, and removes it.
#[sqlx::test(migrations = "../migrations")]
async fn a_loop_planted_through_a_hidden_node_can_be_found_and_removed(pool: PgPool) {
    use common::edge::EdgeType::DependsOn;
    let edges = PgEdgeRepo::new(pool.clone());
    let node = |owner: &'static str, title: &'static str| {
        insert_raw_node(&pool, owner, "project", title, "")
    };
    let (a, c) = (node("alice", "a").await, node("alice", "c").await);
    let b = node("bob", "b").await;
    for (id, owner) in [(a, "alice"), (c, "alice"), (b, "bob")] {
        own(&pool, Nid(id), owner).await;
    }
    grant(&pool, Nid(a), "bob", "editor").await;
    share(&pool, c, "bob").await;
    // Bob: a depends on his b, and his b depends on c.
    edges.create(edge(a, b, DependsOn)).await.expect("a → b");
    edges.create(edge(b, c, DependsOn)).await.expect("b → c");
    // The share ends.
    sql(
        &pool,
        "DELETE FROM permissions WHERE subject_id = 'bob' AND role <> 'owner'",
    )
    .await;

    // Alice sees nothing on a, and c can't depend on a.
    let shown = edges
        .list_for_node_with_titles(Nid(a), Some("alice"))
        .await
        .expect("list");
    assert!(shown.is_empty());
    let m = refusal(edges.create(edge(c, a, DependsOn)).await);
    assert!(m.contains("loop"), "{m}");

    // She is told a has a link she isn't shown. c has none of its own:
    // the link into it is b's.
    assert_eq!(edges.not_shown(Nid(a), Some("alice")).await.unwrap(), 1);
    assert_eq!(edges.not_shown(Nid(c), Some("alice")).await.unwrap(), 0);
    assert_eq!(
        edges.remove_not_shown(Nid(c), Some("alice")).await.unwrap(),
        0
    );
    // Bob, who made it, no longer edits a: nothing for him to clear.
    assert_eq!(edges.not_shown(Nid(a), Some("bob")).await.unwrap(), 0);
    assert_eq!(
        edges.remove_not_shown(Nid(a), Some("bob")).await.unwrap(),
        0
    );
    assert_eq!(
        edges.remove_not_shown(Nid(a), Some("alice")).await.unwrap(),
        1
    );
    edges
        .create(edge(c, a, DependsOn))
        .await
        .expect("c → a, now");
    // Bob's own link, from his node, stays.
    assert_eq!(links_of(&pool, b).await, [("depends_on".to_string(), true)]);
    assert_eq!(
        links_of(&pool, a).await,
        [("depends_on".to_string(), false)]
    );
}

/// `add` holds one lock for every account's dependencies. If it can't
/// have it in time it gives up with "try again" (409): it must not sit
/// on a connection waiting behind a stuck one.
#[sqlx::test(migrations = "../migrations")]
async fn an_add_that_cannot_have_the_lock_in_time_says_try_again(pool: PgPool) {
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let p = a_project(&pool, "alice", "busy", None).await.id.0;
    let a = raw_task(&pool, "alice", p, "a").await;
    let b = raw_task(&pool, "alice", p, "b").await;

    // Someone else holds the lock and doesn't let go.
    let mut holder = pool.begin().await.expect("tx");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ember.task_dependencies'))")
        .execute(&mut *holder)
        .await
        .expect("hold the lock");

    let started = std::time::Instant::now();
    let answer = deps.add(Tid(a), Tid(b)).await;
    let waited = started.elapsed();
    assert!(
        matches!(&answer, Err(EmberTroveError::AlreadyExists(m)) if m.contains("try again")),
        "{answer:?}"
    );
    // The lock's own limit (two seconds), not the five a statement gets.
    assert!(
        waited >= std::time::Duration::from_secs(1) && waited < std::time::Duration::from_secs(4),
        "it waited for the lock, and not for long: {waited:?}"
    );
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM task_dependencies").await,
        0
    );

    holder.rollback().await.expect("let go");
    deps.add(Tid(a), Tid(b)).await.expect("free again");
}

/// §14: both lists hold only live tasks on nodes the reader can view.
/// Removing a link the caller isn't shown answers like no link at all,
/// and removes nothing.
#[sqlx::test(migrations = "../migrations")]
async fn dependencies_are_shown_and_removed_only_through_tasks_the_reader_sees(pool: PgPool) {
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let tasks = PgTaskRepo::new(pool.clone());
    let shared = a_project(&pool, "alice", "shared", None).await.id.0;
    share(&pool, shared, "bob").await;
    let private = a_project(&pool, "alice", "private", None).await.id.0;
    let t = raw_task(&pool, "alice", shared, "the task").await;
    let p_shared = raw_task(&pool, "alice", shared, "p shared").await;
    let p_private = raw_task(&pool, "alice", private, "p private").await;
    let p_trashed = raw_task(&pool, "alice", shared, "p trashed").await;
    let p_done = raw_task(&pool, "alice", shared, "p done").await;
    let d_shared = raw_task(&pool, "alice", shared, "d shared").await;
    let d_private = raw_task(&pool, "alice", private, "d private").await;
    for p in [p_shared, p_private, p_trashed, p_done] {
        deps.add(Tid(t), Tid(p)).await.expect("add");
    }
    for d in [d_shared, d_private] {
        deps.add(Tid(d), Tid(t)).await.expect("add");
    }
    set_task_state(&pool, p_done, "done").await;
    tasks.delete(Tid(p_trashed)).await.expect("to the trash");

    let (blocked_by, blocks) = deps.list(Tid(t), Some("alice")).await.expect("alice");
    assert_eq!(titles(&blocked_by), ["p shared", "p private", "p done"]);
    assert_eq!(titles(&blocks), ["d shared", "d private"]);
    let private_one = &blocked_by[1];
    assert_eq!(private_one.node_title, "private");
    assert_eq!(private_one.node_id.0, private);
    assert_eq!(
        blocked_by[2].status,
        TaskStatus::Done,
        "shown with its state"
    );

    // Bob views the shared project only.
    let (blocked_by, blocks) = deps.list(Tid(t), Some("bob")).await.expect("bob");
    assert_eq!(titles(&blocked_by), ["p shared", "p done"]);
    assert_eq!(titles(&blocks), ["d shared"]);
    // An admin reads every node, and still nothing from the trash.
    let (blocked_by, blocks) = deps.list(Tid(t), None).await.expect("an admin");
    assert_eq!(blocked_by.len(), 3);
    assert_eq!(blocks.len(), 2);

    // Removing: a link to a task bob can't see, one to a task in the
    // trash, and no link at all are the same answer, and nothing goes.
    let count = || scalar(&pool, "SELECT count(*) FROM task_dependencies");
    for (other, who) in [
        (p_private, "bob"),
        (p_trashed, "alice"),
        (d_shared, "alice"),
        (uuid::Uuid::new_v4(), "alice"),
    ] {
        let answer = deps.remove(Tid(t), Tid(other), Some(who)).await;
        assert!(
            matches!(&answer, Err(EmberTroveError::NotFound(m)) if m == "dependency not found"),
            "{answer:?}"
        );
    }
    assert_eq!(count().await, 6);
    deps.remove(Tid(t), Tid(p_shared), Some("alice"))
        .await
        .expect("a link she is shown");
    assert_eq!(count().await, 5);
    let (blocked_by, _) = deps.list(Tid(t), Some("alice")).await.expect("alice");
    assert_eq!(titles(&blocked_by), ["p private", "p done"]);

    // Out of the trash again, the link shows again: it was never removed.
    tasks.restore(Tid(p_trashed)).await.expect("restore");
    let (blocked_by, _) = deps.list(Tid(t), Some("alice")).await.expect("alice");
    assert_eq!(titles(&blocked_by), ["p private", "p trashed", "p done"]);
}

/// The count on a task row is `task_dependency::holds_back`, cut to what
/// the reader is shown, and the same on every list that carries it.
#[sqlx::test(migrations = "../migrations")]
async fn the_blocked_count_is_one_rule_on_every_task_list(pool: PgPool) {
    use common::task_dependency::holds_back;
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let tasks = PgTaskRepo::new(pool.clone());
    let today = Timestamp::now().date();
    let project = a_project(&pool, "alice", "counted", None).await.id;
    let hidden = a_project(&pool, "bob", "bob's own", None).await.id.0;

    // One task per state of its single prerequisite.
    for state in TaskStatus::ALL {
        let waiting = raw_task(&pool, "alice", project.0, &format!("on {}", state.as_str())).await;
        let p = raw_task(&pool, "alice", project.0, &format!("is {}", state.as_str())).await;
        raw_dep(&pool, waiting, p).await;
        set_task_state(&pool, p, state.as_str()).await;
    }
    let listed = tasks
        .list_for_node(project, Some("alice"))
        .await
        .expect("the project's tasks");
    for state in TaskStatus::ALL {
        let title = format!("on {}", state.as_str());
        let row = listed.iter().find(|t| t.title == title).expect("listed");
        assert_eq!(row.blocked_by, u32::from(holds_back(state)), "{title}");
    }
    assert!(
        listed
            .iter()
            .filter(|t| t.title.starts_with("is "))
            .all(|t| t.blocked_by == 0),
        "a prerequisite is not blocked by its dependent"
    );

    // One task with a prerequisite in every state, live and in the
    // trash, on a node alice sees and on one she doesn't.
    let t = raw_task(&pool, "alice", project.0, "everything at once").await;
    sqlx::query("UPDATE node_tasks SET focus_date = $2, due_date = $2 WHERE id = $1")
        .bind(t)
        .bind(today)
        .execute(&pool)
        .await
        .expect("into My Day and the calendar");
    let (mut hers, mut everyones) = (0u32, 0u32);
    for state in TaskStatus::ALL {
        for trashed in [false, true] {
            for (node, owner, seen) in [(project.0, "alice", true), (hidden, "bob", false)] {
                let p = raw_task(&pool, owner, node, "a prerequisite").await;
                raw_dep(&pool, t, p).await;
                set_task_state(&pool, p, state.as_str()).await;
                if trashed {
                    trash_task(&pool, p).await;
                }
                let counts = holds_back(state) && !trashed;
                everyones += u32::from(counts);
                hers += u32::from(counts && seen);
            }
        }
    }
    assert_eq!((hers, everyones), (3, 6), "the fixture is what it says");

    for (viewer, expected) in [(Some("alice"), hers), (None, everyones)] {
        let on_node = tasks
            .list_for_node(project, viewer)
            .await
            .expect("node list");
        let my_day = tasks
            .list_my_day("alice", viewer, today)
            .await
            .expect("my day");
        let calendar = tasks
            .list_by_due_range("alice", viewer, today, today)
            .await
            .expect("calendar");
        let backlog = tasks
            .list_open_for_owner("alice", viewer)
            .await
            .expect("backlog");
        let node_count = on_node.iter().find(|x| x.id.0 == t).map(|x| x.blocked_by);
        assert_eq!(node_count, Some(expected), "node list as {viewer:?}");
        for (name, feed) in [
            ("my day", &my_day),
            ("calendar", &calendar),
            ("backlog", &backlog),
        ] {
            let count = feed.iter().find(|x| x.task.id.0 == t).map(|x| x.blocked_by);
            assert_eq!(count, Some(expected), "{name} as {viewer:?}");
        }
    }
    // The lists and the count agree: what `list` shows as holding back.
    let (blocked_by, _) = deps.list(Tid(t), Some("alice")).await.expect("list");
    let holding = blocked_by.iter().filter(|l| holds_back(&l.status)).count();
    assert_eq!(u32::try_from(holding).expect("small"), hers);
}

/// The picker: tasks still to do, on nodes the person owns or was given,
/// the same Project's first. Everything it offers can be added, and what
/// would be refused as a loop is never offered.
#[sqlx::test(migrations = "../migrations")]
async fn the_dependency_picker_offers_only_what_can_be_added(pool: PgPool) {
    use common::task_dependency::CANDIDATE_LIMIT;
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let home = a_project(&pool, "alice", "home", None).await.id.0;
    let other = a_project(&pool, "alice", "other", None).await.id.0;
    let archived = a_project(&pool, "alice", "archived", None).await.id.0;
    sql(
        &pool,
        &format!("UPDATE nodes SET status = 'archived' WHERE id = '{archived}'"),
    )
    .await;
    let bobs = a_project(&pool, "bob", "bob's own", None).await.id.0;
    let given = a_project(&pool, "bob", "given to alice", None).await.id.0;
    share(&pool, given, "alice").await;

    let t = raw_task(&pool, "alice", home, "the task").await;
    let on = |node: uuid::Uuid, owner: &'static str, title: &'static str| {
        raw_task(&pool, owner, node, title)
    };
    on(home, "alice", "Beta same").await;
    on(home, "alice", "alpha same").await;
    let waiting = on(home, "alice", "gamma waiting").await;
    set_task_state(&pool, waiting, "waiting").await;
    on(other, "alice", "alpha other").await;
    on(given, "bob", "alpha given").await;
    let done = on(home, "alice", "alpha done").await;
    set_task_state(&pool, done, "done").await;
    let cancelled = on(home, "alice", "alpha cancelled").await;
    set_task_state(&pool, cancelled, "cancelled").await;
    let trashed = on(home, "alice", "alpha trashed").await;
    trash_task(&pool, trashed).await;
    on(archived, "alice", "alpha archived").await;
    on(bobs, "bob", "alpha hidden").await;
    let already = on(home, "alice", "alpha already").await;
    raw_dep(&pool, t, already).await;
    // These wait for the task, one of them through the other: the task
    // waiting for either would close a loop.
    let dependent = on(home, "alice", "alpha dependent").await;
    let further = on(other, "alice", "alpha further").await;
    raw_dep(&pool, dependent, t).await;
    raw_dep(&pool, further, dependent).await;

    let offered = deps.candidates(Tid(t), "alice", "").await.expect("offered");
    assert_eq!(
        titles(&offered),
        [
            // Her own Project first, then the rest, each by title.
            "alpha same",
            "Beta same",
            "gamma waiting",
            "alpha given",
            "alpha other",
        ]
    );
    assert_eq!(offered[3].node_title, "given to alice");
    assert_eq!(offered[2].status, TaskStatus::Waiting);

    // Search text: any case, and `%` and `_` mean themselves.
    let found = |q: &'static str| {
        let deps = &deps;
        async move {
            let offered = deps.candidates(Tid(t), "alice", q).await.expect("offered");
            offered.into_iter().map(|l| l.title).collect::<Vec<_>>()
        }
    };
    assert_eq!(
        found("ALPHA").await,
        ["alpha same", "alpha given", "alpha other"]
    );
    assert_eq!(found("  same ").await, ["alpha same", "Beta same"]);
    on(home, "alice", "100% sure").await;
    on(home, "alice", "100 sure").await;
    on(home, "alice", "a_b").await;
    on(home, "alice", "axb").await;
    assert_eq!(found("100%").await, ["100% sure"]);
    assert_eq!(found("a_b").await, ["a_b"]);
    assert_eq!(found("no such task").await, Vec::<String>::new());

    // Someone with no node of their own, an admin included, is offered
    // nothing: the picker is bound to the person and never widened.
    let offered = deps.candidates(Tid(t), "an-admin", "").await.expect("none");
    assert!(offered.is_empty(), "{offered:?}");
    // Bob is offered his own and the Project he gave, not alice's.
    let his = deps.candidates(Tid(t), "bob", "alpha").await.expect("bob");
    assert_eq!(titles(&his), ["alpha given", "alpha hidden"]);

    // Everything offered can be added; the loop-makers can't.
    let everything = deps.candidates(Tid(t), "alice", "").await.expect("offered");
    for link in &everything {
        deps.add(Tid(t), link.id)
            .await
            .unwrap_or_else(|e| panic!("offered but refused: {} ({e:?})", link.title));
    }
    for loop_maker in [dependent, further] {
        let refused = dep_refusal(deps.add(Tid(t), Tid(loop_maker)).await);
        assert!(refused.contains("loop"), "{refused}");
    }
    // At most `CANDIDATE_LIMIT` at once.
    for i in 0..12 {
        raw_task(&pool, "alice", other, &format!("many {i:02}")).await;
    }
    let many = deps
        .candidates(Tid(t), "alice", "many")
        .await
        .expect("many");
    assert_eq!(i64::try_from(many.len()).expect("small"), CANDIDATE_LIMIT);
    assert_eq!(many[0].title, "many 00");
}

/// A link goes when either of its tasks is deleted for good: the trash
/// being emptied, or its node deleted. The trash alone keeps it.
#[sqlx::test(migrations = "../migrations")]
async fn a_dependency_goes_with_its_tasks_and_not_before(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let nodes = PgNodeRepo::new(pool.clone());
    let keep = a_project(&pool, "alice", "kept", None).await.id;
    let going = a_project(&pool, "alice", "going", None).await.id;
    let a = raw_task(&pool, "alice", keep.0, "a").await;
    let b = raw_task(&pool, "alice", keep.0, "b").await;
    let c = raw_task(&pool, "alice", going.0, "c").await;
    raw_dep(&pool, a, b).await;
    raw_dep(&pool, a, c).await;
    raw_dep(&pool, c, b).await;
    let count = || scalar(&pool, "SELECT count(*) FROM task_dependencies");

    tasks.delete(Tid(b)).await.expect("to the trash");
    assert_eq!(count().await, 3, "the trash keeps the links");
    tasks
        .purge_deleted_before(Timestamp::now() + Duration::days(1))
        .await
        .expect("empty the trash");
    assert_eq!(dep_pairs(&pool).await, [("a".to_string(), "c".to_string())]);

    nodes.delete(going).await.expect("delete the node");
    assert_eq!(count().await, 0, "its task went, and the link with it");
}

/// Format 13: a backup holds the links between its tasks and a restore
/// brings them back. A link to a task that is not restored, a repeat and
/// a loop are left out, and an archive from before the format restores
/// with none.
#[sqlx::test(migrations = "../migrations")]
async fn a_backup_carries_task_dependencies_and_a_restore_brings_them_back(pool: PgPool) {
    use common::task_dependency::TaskDependency;
    let project = a_project(&pool, "alice", "backed up", None).await.id.0;
    let a = raw_task(&pool, "alice", project, "a").await;
    let b = raw_task(&pool, "alice", project, "b").await;
    let c = raw_task(&pool, "alice", project, "c").await;
    let trashed = raw_task(&pool, "alice", project, "trashed").await;
    raw_dep(&pool, a, b).await;
    raw_dep(&pool, b, c).await;
    raw_dep(&pool, a, trashed).await;
    trash_task(&pool, trashed).await;

    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let held: Vec<(uuid::Uuid, uuid::Uuid)> = data
        .task_dependencies
        .iter()
        .map(|l| (l.task_id.0, l.depends_on_id.0))
        .collect();
    assert_eq!(held.len(), 2, "not the link to a task in the trash");
    assert!(held.contains(&(a, b)) && held.contains(&(b, c)), "{held:?}");

    // Changes after the backup: a link more, a link fewer.
    raw_dep(&pool, a, c).await;
    sql(
        &pool,
        &format!("DELETE FROM task_dependencies WHERE task_id = '{b}'"),
    )
    .await;

    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");
    assert_eq!(
        dep_pairs(&pool).await,
        [
            ("a".to_string(), "b".to_string()),
            ("b".to_string(), "c".to_string())
        ],
        "as the backup had them"
    );
    let created: Vec<Timestamp> =
        sqlx::query_scalar("SELECT created_at FROM task_dependencies ORDER BY created_at")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut archived: Vec<_> = data
        .task_dependencies
        .iter()
        .map(|l| l.created_at)
        .collect();
    archived.sort();
    assert_eq!(created, archived, "with their dates");

    // An archive edited by hand: a loop, a repeat, a link to a task it
    // doesn't hold. None stops the restore, and none is inserted.
    let link = |task: uuid::Uuid, depends_on: uuid::Uuid| TaskDependency {
        task_id: Tid(task),
        depends_on_id: Tid(depends_on),
        created_at: Timestamp::now(),
    };
    let mut edited = data.clone();
    edited.task_dependencies = vec![
        link(a, b),
        link(a, b),
        link(b, c),
        link(c, b),
        link(a, uuid::Uuid::new_v4()),
        link(c, c),
    ];
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &edited)
        .await
        .expect("an edited archive still restores");
    tx.commit().await.expect("commit");
    assert_eq!(dep_pairs(&pool).await, [("a".to_string(), "b".to_string())]);

    // An archive from before format 13 has no list: it restores with
    // none, and leaves none behind (the tasks are replaced).
    let mut older = data.clone();
    older.task_dependencies = Vec::new();
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &older)
        .await
        .expect("an older archive");
    tx.commit().await.expect("commit");
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM task_dependencies").await,
        0
    );
    assert_eq!(scalar(&pool, "SELECT count(*) FROM node_tasks").await, 3);
}

/// The account purge and task dependencies (the table has no account
/// column, so the purge has no step for it): a task handed over to the
/// node's owner keeps its links, and a link to a task that is deleted
/// goes with it.
#[sqlx::test(migrations = "../migrations")]
async fn an_account_purge_keeps_the_links_of_tasks_it_hands_over(pool: PgPool) {
    use super::account::{AccountRepo, PgAccountRepo};
    seed_two_accounts(&pool).await;
    for (task, depends_on) in [
        ("a live on b", "b on b"),
        ("b on b", "a on a private"),
        ("b on a", "a on a"),
        ("a deleted on b", "b on b"),
    ] {
        sql(
            &pool,
            &format!(
                "INSERT INTO task_dependencies (task_id, depends_on_id) \
                 SELECT a.id, b.id FROM node_tasks a, node_tasks b \
                 WHERE a.title = '{task}' AND b.title = '{depends_on}'"
            ),
        )
        .await;
    }
    assert_eq!(
        scalar(&pool, "SELECT count(*) FROM task_dependencies").await,
        4
    );

    PgAccountRepo::new(pool.clone())
        .purge(PURGE_A, None)
        .await
        .expect("purge");

    assert_eq!(
        dep_pairs(&pool).await,
        [("a live on b".to_string(), "b on b".to_string())],
        "the handed-over task still waits; the rest went with their tasks"
    );
}

// ── Task webhooks follow the node's rights (2026-11-16) ──────────────────────

/// Who a task event may be sent to: the task's author while they can see
/// the task's node, by the rule the task lists use. That is its owner,
/// with or without a grant row (some nodes have none), and anyone
/// holding a grant; not someone whose grant was taken back, and not a
/// stranger. (`webhook_dispatch::dispatch_task_event` asks exactly this.)
#[sqlx::test(migrations = "../migrations")]
async fn a_task_event_is_for_an_author_who_still_sees_the_node(pool: PgPool) {
    let nodes = PgNodeRepo::new(pool.clone());
    // Straight into the table: its owner holds no grant row.
    let node = insert_raw_node(&pool, "alice", "project", "shared plan", "").await;
    let sees = |who: &'static str| {
        let nodes = &nodes;
        async move {
            nodes
                .visible_titles(&[node], Some(who))
                .await
                .expect("visible titles")
                .contains_key(&node)
        }
    };

    assert!(sees("alice").await, "its owner, with no grant row");
    assert!(!sees("bob").await, "a stranger");
    share(&pool, node, "bob").await;
    assert!(sees("bob").await, "while the share lasts");
    sql(&pool, "DELETE FROM permissions WHERE subject_id = 'bob'").await;
    assert!(!sees("bob").await, "the share ended: no more events");
    // A node that is gone is seen by nobody.
    let gone = uuid::Uuid::new_v4();
    let none = nodes
        .visible_titles(&[gone], Some("alice"))
        .await
        .expect("visible titles");
    assert!(none.is_empty());
}

/// Sending an event reads one account's webhooks: active ones subscribed
/// to that event. It used to read every account's (their addresses and
/// secrets too) and pick the receiver's out afterwards.
#[sqlx::test(migrations = "../migrations")]
async fn an_event_reads_only_its_receivers_active_subscribed_webhooks(pool: PgPool) {
    use super::webhook::{PgWebhookRepo, WebhookRepo};
    for (owner, url, events, active) in [
        ("alice", "https://a.example/tasks", "{task.updated}", true),
        ("alice", "https://a.example/nodes", "{node.updated}", true),
        ("alice", "https://a.example/off", "{task.updated}", false),
        ("bob", "https://b.example/tasks", "{task.updated}", true),
    ] {
        sqlx::query(
            "INSERT INTO webhooks (owner_id, url, secret, events, is_active) \
             VALUES ($1, $2, 'a secret', $3::text[], $4)",
        )
        .bind(owner)
        .bind(url)
        .bind(events)
        .bind(active)
        .execute(&pool)
        .await
        .expect("a webhook");
    }
    let hooks = PgWebhookRepo::new(pool.clone());
    let read = |event: &'static str, owner: &'static str| {
        let hooks = &hooks;
        async move {
            let found = hooks
                .list_active_for_event(event, owner)
                .await
                .expect("list");
            found.into_iter().map(|h| h.url).collect::<Vec<_>>()
        }
    };
    assert_eq!(
        read("task.updated", "alice").await,
        ["https://a.example/tasks"]
    );
    assert_eq!(
        read("task.updated", "bob").await,
        ["https://b.example/tasks"]
    );
    assert_eq!(read("node.updated", "bob").await, Vec::<String>::new());
    assert_eq!(read("task.updated", "carol").await, Vec::<String>::new());
}

// ── S7a: reverse indexes (#342) ──────────────────────────────────────────────

/// A node with a kind, a status and (for a Project) a state, straight
/// into the table.
// Fixture helper; see `create_node`.
#[allow(clippy::expect_used)]
async fn node_in_state(
    pool: &PgPool,
    owner: &str,
    kind: &str,
    title: &str,
    status: &str,
    state: Option<&str>,
) -> uuid::Uuid {
    let id = insert_raw_node(pool, owner, kind, title, "").await;
    sqlx::query("UPDATE nodes SET status = $2::node_status, project_state = $3 WHERE id = $1")
        .bind(id)
        .bind(status)
        .bind(state)
        .execute(pool)
        .await
        .expect("set a node's standing");
    id
}

/// The SQL for "live" (`repo::node::live`) is `common::node::is_live`:
/// every status, on a node with no state and on a Project in each state.
#[sqlx::test(migrations = "../migrations")]
async fn the_sql_for_a_live_node_is_the_shared_rule(pool: PgPool) {
    use common::node::{NodeStatus, is_live};
    use common::project_state::ProjectState;
    let mut expected = Vec::new();
    for status in NodeStatus::ALL {
        let title = format!("reference {}", status.as_str());
        node_in_state(&pool, "alice", "reference", &title, status.as_str(), None).await;
        if is_live(status, None) {
            expected.push(title);
        }
        for state in ProjectState::ALL {
            let title = format!("project {} {}", status.as_str(), state.as_str());
            node_in_state(
                &pool,
                "alice",
                "project",
                &title,
                status.as_str(),
                Some(state.as_str()),
            )
            .await;
            if is_live(status, Some(*state)) {
                expected.push(title);
            }
        }
    }
    expected.sort();
    let found: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT n.title FROM nodes n WHERE {} ORDER BY n.title COLLATE \"C\"",
        super::node::live("n")
    ))
    .fetch_all(&pool)
    .await
    .expect("live nodes");
    assert_eq!(found, expected);
    assert_eq!(found.len(), 2 + 2 * 2, "the fixture is what it says");
}

/// `GET /nodes/{id}/edges` (S7a): each end's kind and standing, and
/// whether this reader may remove the link: `EdgeType::removable_by`,
/// the rule `DELETE /edges/{id}` applies, for whether they hold an
/// editor's grant on each end. (The route's use of that rule is the
/// route tests'; this holds the SQL to it.) Links with an end the
/// reader can't see are still left out.
#[sqlx::test(migrations = "../migrations")]
async fn a_nodes_links_say_what_each_end_is_and_who_may_remove_them(pool: PgPool) {
    use common::edge::EdgeType;
    use common::node::{NodeStatus, NodeType};
    use common::project_state::ProjectState;
    let edges = PgEdgeRepo::new(pool.clone());
    // The page's node, and one node per link type on each side of it.
    let hub = a_project(&pool, "alice", "hub", None).await.id;
    let mut made: Vec<(EdgeType, bool, uuid::Uuid)> = Vec::new();
    for edge_type in EdgeType::ALL {
        for outgoing in [true, false] {
            let title = format!(
                "{} {}",
                edge_type.as_str(),
                if outgoing { "out" } else { "in" }
            );
            let other = a_project(&pool, "alice", &title, None).await.id;
            let (source, target) = if outgoing {
                (hub.0, other.0)
            } else {
                (other.0, hub.0)
            };
            raw_edge(&pool, source, target, edge_type.as_str()).await;
            made.push((edge_type.clone(), outgoing, other.0));
        }
    }
    // Readers: bob edits only the hub, carol edits only the others, dan
    // views everything, and erin sees the hub alone.
    grant(&pool, hub, "bob", "editor").await;
    grant(&pool, hub, "dan", "viewer").await;
    grant(&pool, hub, "erin", "viewer").await;
    for (_, _, other) in &made {
        let other = common::id::NodeId(*other);
        grant(&pool, other, "bob", "viewer").await;
        grant(&pool, other, "carol", "editor").await;
        grant(&pool, other, "dan", "viewer").await;
    }
    grant(&pool, hub, "carol", "viewer").await;

    for (who, edits_hub, edits_other) in [
        (Some("alice"), true, true),
        (Some("bob"), true, false),
        (Some("carol"), false, true),
        (Some("dan"), false, false),
        (None, true, true), // an admin
    ] {
        let listed = edges
            .list_for_node_with_titles(hub, who)
            .await
            .expect("the hub's links");
        assert_eq!(listed.len(), made.len(), "{who:?} sees every link");
        for (edge_type, outgoing, other) in &made {
            let row = listed
                .iter()
                .find(|e| {
                    e.edge_type == *edge_type
                        && (e.source_id.0 == *other || e.target_id.0 == *other)
                })
                .expect("the link");
            let (edits_source, edits_target) = if *outgoing {
                (edits_hub, edits_other)
            } else {
                (edits_other, edits_hub)
            };
            assert_eq!(
                row.may_remove,
                edge_type.removable_by(edits_source, edits_target),
                "{who:?}, {edge_type:?}, outgoing {outgoing}"
            );
        }
    }
    // Erin sees the hub and nothing at its other ends: no link at all.
    let hers = edges
        .list_for_node_with_titles(hub, Some("erin"))
        .await
        .expect("erin");
    assert!(hers.is_empty(), "{hers:?}");

    // What each end is: its kind, its status and a Project's state.
    let source = node_in_state(
        &pool,
        "alice",
        "reference",
        "an old source",
        "archived",
        None,
    )
    .await;
    let closed = node_in_state(
        &pool,
        "alice",
        "project",
        "a closed user",
        "published",
        Some("complete"),
    )
    .await;
    raw_edge(&pool, closed, source, "references").await;
    let listed = edges
        .list_for_node_with_titles(common::id::NodeId(source), Some("alice"))
        .await
        .expect("links");
    let row = &listed[0];
    let (from, to) = (
        row.source_node.as_ref().expect("the source's standing"),
        row.target_node.as_ref().expect("the target's standing"),
    );
    assert_eq!(
        (&from.node_type, &from.status, from.project_state),
        (
            &NodeType::Project,
            &NodeStatus::Published,
            Some(ProjectState::Complete)
        )
    );
    assert_eq!(
        (&to.node_type, &to.status, to.project_state),
        (&NodeType::Reference, &NodeStatus::Archived, None)
    );
    assert!(!from.is_live() && !to.is_live());
}

/// §6.3, §14: the delete warning counts `references` links into the nodes
/// being deleted, from nodes that are live, stay, and that the caller can
/// see. It may understate; it never counts a link from a hidden node.
#[sqlx::test(migrations = "../migrations")]
async fn the_delete_warning_counts_only_live_links_the_caller_can_see(pool: PgPool) {
    use common::id::NodeId as Id;
    let nodes = PgNodeRepo::new(pool.clone());
    let edges = PgEdgeRepo::new(pool.clone());
    let source = insert_raw_node(&pool, "alice", "reference", "the source", "").await;
    let other = insert_raw_node(&pool, "alice", "reference", "another source", "").await;
    let user = |owner: &'static str,
                kind: &'static str,
                title: &'static str,
                status: &'static str,
                state: Option<&'static str>| {
        let pool = &pool;
        async move {
            let id = node_in_state(pool, owner, kind, title, status, state).await;
            raw_edge(pool, id, source, "references").await;
            id
        }
    };
    // Counted for alice: a live Article, a draft, a parked Project.
    user("alice", "article", "live article", "published", None).await;
    user("alice", "article", "draft article", "draft", None).await;
    user(
        "alice",
        "project",
        "parked project",
        "published",
        Some("parked"),
    )
    .await;
    // Not live: archived, complete, cancelled.
    user("alice", "article", "archived article", "archived", None).await;
    user(
        "alice",
        "project",
        "complete project",
        "published",
        Some("complete"),
    )
    .await;
    user(
        "alice",
        "project",
        "cancelled project",
        "published",
        Some("cancelled"),
    )
    .await;
    // Bob's own, which alice can't see; and one of his he shared with her.
    user(
        "bob",
        "project",
        "bob's hidden project",
        "published",
        Some("active"),
    )
    .await;
    let shared = user(
        "bob",
        "project",
        "bob's shared project",
        "published",
        Some("active"),
    )
    .await;
    share(&pool, shared, "alice").await;
    // Other kinds of link are not a use as a source.
    let kin = insert_raw_node(&pool, "alice", "article", "kin", "").await;
    raw_edge(&pool, kin, source, "related_to").await;
    raw_edge(&pool, kin, source, "wiki_link").await;
    // What the source itself draws on is not a use of it.
    raw_edge(&pool, source, other, "references").await;

    let count = |ids: Vec<uuid::Uuid>, viewer: Option<&'static str>| {
        let nodes = &nodes;
        async move {
            let ids: Vec<Id> = ids.into_iter().map(Id).collect();
            nodes
                .deletion_preview(&ids, "alice", viewer)
                .await
                .expect("preview")
                .still_used_by
        }
    };
    assert_eq!(
        count(vec![source], Some("alice")).await,
        4,
        "three of hers and bob's shared one"
    );
    // Bob sees only his own two.
    assert_eq!(count(vec![source], Some("bob")).await, 2);
    // An admin reads every node: every live link.
    assert_eq!(count(vec![source], None).await, 5);
    // A user that is deleted with it leaves no link behind.
    let live_article: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM nodes WHERE title = 'live article'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count(vec![source, live_article], Some("alice")).await, 3);
    // A node nothing draws on, and deleting the user instead of the source.
    assert_eq!(
        count(vec![other], Some("alice")).await,
        1,
        "the source itself draws on it"
    );
    assert_eq!(count(vec![other, source], Some("alice")).await, 4);
    assert_eq!(count(vec![live_article], Some("alice")).await, 0);

    // The warning is the live rows of the page's "Used in": the same
    // links, read the same way.
    let listed = edges
        .list_for_node_with_titles(Id(source), Some("alice"))
        .await
        .expect("links");
    assert_eq!(common::connections::live_users(Id(source), &listed), 4);
}

/// S7a (§6.5): a `derived_from` link whose origin is an Area is listed
/// for the owner of either end, with what its fixes need; and its fix
/// for a Reference turns it into "the Area references it" in one step.
#[sqlx::test(migrations = "../migrations")]
async fn data_health_lists_nodes_filed_under_an_area_with_derived_from(pool: PgPool) {
    use common::data_health::{FilingFix, RuleId};
    use common::edge::EdgeType;
    use common::node::NodeType;
    let area = insert_raw_node(&pool, "alice", "area", "an area", "").await;
    let other_area = insert_raw_node(&pool, "alice", "area", "another area", "").await;
    let loose = insert_raw_node(&pool, "alice", "project", "a loose project", "").await;
    let homed = insert_raw_node(&pool, "alice", "project", "a homed project", "").await;
    let reference = insert_raw_node(&pool, "alice", "reference", "a reference", "").await;
    let real = insert_raw_node(&pool, "alice", "article", "a real descendant", "").await;
    raw_edge(&pool, loose, area, "derived_from").await;
    raw_edge(&pool, homed, area, "derived_from").await;
    raw_edge(&pool, other_area, homed, "contains").await;
    let filed = raw_edge_id(&pool, reference, area, "derived_from").await;
    raw_edge(&pool, real, loose, "derived_from").await; // provenance: fine
    // Bob's node filed under an Area alice can't see is not hers to see.
    let bobs_area = insert_raw_node(&pool, "bob", "area", "bob's area", "").await;
    let bobs = insert_raw_node(&pool, "bob", "project", "bob's project", "").await;
    raw_edge(&pool, bobs, bobs_area, "derived_from").await;
    // Another of bob's, both ends shared with alice: she can see it, but
    // neither end is hers, so it is not hers to be told to fix.
    let shown_area = insert_raw_node(&pool, "bob", "area", "bob's shown area", "").await;
    let shown = insert_raw_node(&pool, "bob", "project", "bob's shown project", "").await;
    raw_edge(&pool, shown, shown_area, "derived_from").await;
    share(&pool, shown_area, "alice").await;
    share(&pool, shown, "alice").await;

    let alice = health(&pool, "alice").await;
    let rule = &alice[&RuleId::DerivedFromArea];
    assert_eq!(rule.count, 3);
    let fix_of = |node: uuid::Uuid| {
        let item = rule
            .items
            .iter()
            .find(|v| v.subject.id == node)
            .expect("listed");
        let filed = item.filed.as_ref().expect("what its fixes need");
        assert_eq!(item.links.len(), 1);
        assert_eq!((item.links[0].source, item.links[0].target), (node, area));
        assert!(item.links[0].filing_fix_allowed(filed.fix()));
        (filed.kind.clone(), filed.has_home, filed.fix())
    };
    assert_eq!(
        fix_of(loose),
        (NodeType::Project, false, FilingFix::MakeHome)
    );
    assert_eq!(fix_of(homed), (NodeType::Project, true, FilingFix::Remove));
    assert_eq!(
        fix_of(reference),
        (NodeType::Reference, false, FilingFix::LinkAsSource)
    );
    // Bob's two are his; the installation-wide count holds all five.
    assert_eq!(
        health(&pool, "bob").await[&RuleId::DerivedFromArea].count,
        2
    );
    let all = super::data_health::PgDataHealthRepo::new(pool.clone());
    use super::data_health::DataHealthRepo;
    let counts = all.counts_all().await.expect("counts");
    let derived = counts
        .iter()
        .find(|c| c.rule == RuleId::DerivedFromArea)
        .expect("counted");
    assert_eq!(derived.count, 5);

    // The Area's owner is listed a node filed under it that is someone
    // else's. Whether that node has a home is said to them only as
    // `GET …/home` would say it: a home they can't see reads as none.
    let carols = insert_raw_node(&pool, "carol", "article", "carol's article", "").await;
    own(&pool, common::id::NodeId(carols), "carol").await;
    share(&pool, carols, "alice").await;
    // Carol can see the Area too: the report holds only links whose two
    // ends its reader can see.
    share(&pool, area, "carol").await;
    raw_edge(&pool, carols, area, "derived_from").await;
    let has_home = |report: &std::collections::HashMap<RuleId, common::data_health::RuleReport>| {
        report[&RuleId::DerivedFromArea]
            .items
            .iter()
            .find(|v| v.subject.id == carols)
            .and_then(|v| v.filed.as_ref())
            .map(|f| f.has_home)
    };
    assert_eq!(has_home(&health(&pool, "alice").await), Some(false));
    assert_eq!(has_home(&health(&pool, "carol").await), Some(false));
    let carols_area = insert_raw_node(&pool, "carol", "area", "carol's own area", "").await;
    raw_edge(&pool, carols_area, carols, "contains").await;
    assert_eq!(
        has_home(&health(&pool, "alice").await),
        Some(false),
        "a home alice can't see is not hers to be told of"
    );
    assert_eq!(
        has_home(&health(&pool, "carol").await),
        Some(true),
        "the node's editor is told: a second home would be refused"
    );
    // Once she can see the home, it is no secret.
    share(&pool, carols_area, "alice").await;
    assert_eq!(has_home(&health(&pool, "alice").await), Some(true));
    // The other half of the rule: a node alice edits, homed where she
    // can't see. She is told it has a home, as `GET …/home` tells her:
    // making the Area its home would be refused as a second one.
    let tucked = insert_raw_node(&pool, "alice", "project", "tucked away", "").await;
    own(&pool, common::id::NodeId(tucked), "alice").await;
    raw_edge(&pool, tucked, area, "derived_from").await;
    raw_edge(&pool, bobs_area, tucked, "contains").await;
    let alice = health(&pool, "alice").await;
    let rule = &alice[&RuleId::DerivedFromArea];
    assert_eq!(rule.count, 5, "carol's is listed to the Area's owner too");
    let of_tucked = rule
        .items
        .iter()
        .find(|v| v.subject.id == tucked)
        .and_then(|v| v.filed.as_ref())
        .expect("listed");
    assert!(of_tucked.has_home, "its editor is told of a hidden home");
    assert_eq!(of_tucked.fix(), FilingFix::Remove);
    let hers = rule
        .items
        .iter()
        .find(|v| v.subject.id == carols)
        .expect("listed");
    // And no fix is offered her on it: the link is its source's.
    assert!(!hers.links[0].removable());
    for fix in [
        FilingFix::MakeHome,
        FilingFix::LinkAsSource,
        FilingFix::Remove,
    ] {
        assert!(!hers.links[0].filing_fix_allowed(fix), "{fix:?}");
    }
    sqlx::query("DELETE FROM nodes WHERE id = ANY($1)")
        .bind(vec![carols, carols_area, tucked])
        .execute(&pool)
        .await
        .unwrap();

    // "Link as a source": converted and turned round in one step.
    PgEdgeRepo::new(pool.clone())
        .convert(
            common::id::EdgeId(filed),
            EdgeType::DerivedFrom,
            EdgeType::References,
            true,
        )
        .await
        .expect("reversed in one step");
    let after: Vec<(uuid::Uuid, uuid::Uuid, String)> = sqlx::query_as(
        "SELECT source_id, target_id, edge_type::text FROM edges \
         WHERE source_id IN ($1, $2) AND target_id IN ($1, $2)",
    )
    .bind(reference)
    .bind(area)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(after, vec![(area, reference, "references".to_string())]);
    assert_eq!(
        health(&pool, "alice").await[&RuleId::DerivedFromArea].count,
        2,
        "it is no longer listed"
    );
}

// ── S7b: blockers (#346) ─────────────────────────────────────────────────────

/// The SQL for "a dependency on this node is met"
/// (`repo::node::satisfies_dependency`) and for "a chain goes on through
/// it" (`passes_on`) are the rules in `common::blockers`, on every kind,
/// status and state a row can hold (a Project always has a state, no
/// other kind has one: `nodes_project_state_only_on_projects`).
#[sqlx::test(migrations = "../migrations")]
async fn the_sql_for_a_met_dependency_and_for_going_on_are_the_shared_rules(pool: PgPool) {
    use common::blockers::{passes_on, satisfies_dependency, still_waits};
    use common::node::{NodeStatus, NodeType};
    use common::project_state::ProjectState;
    let (mut met, mut goes_on, mut rows) = (Vec::new(), Vec::new(), 0);
    let mut waits = Vec::new();
    for kind in NodeType::ALL {
        for status in NodeStatus::ALL {
            let states: Vec<Option<ProjectState>> = if *kind == NodeType::Project {
                ProjectState::ALL.iter().copied().map(Some).collect()
            } else {
                vec![None]
            };
            for state in states {
                let title = format!(
                    "{} {} {}",
                    kind.as_str(),
                    status.as_str(),
                    state.map_or("-", |s| s.as_str())
                );
                node_in_state(
                    &pool,
                    "alice",
                    kind.as_str(),
                    &title,
                    status.as_str(),
                    state.map(|s| s.as_str()),
                )
                .await;
                rows += 1;
                if satisfies_dependency(kind, status, state) {
                    met.push(title.clone());
                }
                if still_waits(kind, status, state) {
                    waits.push(title.clone());
                }
                if passes_on(kind, status, state) {
                    goes_on.push(title);
                }
            }
        }
    }
    met.sort();
    goes_on.sort();
    waits.sort();
    let titles = |predicate: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(&format!(
                "SELECT n.title FROM nodes n WHERE {predicate} ORDER BY n.title COLLATE \"C\""
            ))
            .fetch_all(&pool)
            .await
            .expect("titles")
        }
    };
    assert_eq!(titles(super::node::satisfies_dependency("n")).await, met);
    assert_eq!(titles(super::node::passes_on("n")).await, goes_on);
    assert_eq!(titles(super::node::still_waits("n")).await, waits);
    // What still waits and is not an Area is what a chain goes on
    // through; nothing that is met still waits.
    assert!(
        waits.len() > goes_on.len(),
        "an Area waits and passes nothing on"
    );
    assert!(waits.iter().all(|t| !met.contains(t)));
    // `NOT met` keeps every row that is not met: a node with no state
    // (anything but a Project) must not fall out of it as NULL.
    let unmet = titles(format!("NOT {}", super::node::satisfies_dependency("n"))).await;
    assert_eq!(unmet.len() + met.len(), rows);
    // The fixture is what it says: 3 statuses for 3 kinds, 3 × 4 for
    // Projects; complete Projects, a Published Article and two
    // References are met.
    assert_eq!(rows, 3 * 3 + 3 * 4);
    assert_eq!(met.len(), 3 + 1 + 2);
    assert!(goes_on.iter().all(|t| !met.contains(t)));
}

/// What a node waits for through a chain (`EdgeRepo::blockers`), and its
/// count of unmet dependencies (`NodeRepo::blocked_by_for_nodes`), for
/// four readers. SECURITY (§14): the chain goes only through links whose
/// two ends the reader can view, stops at a node they can't see and
/// shows nothing beyond it; the count is the unmet rows of that reader's
/// own "Depends on" list, never more.
#[sqlx::test(migrations = "../migrations")]
async fn a_chain_of_blockers_is_walked_only_through_what_its_reader_can_see(pool: PgPool) {
    use common::blockers::{direct, met};
    use common::edge::EdgeType;
    use common::id::NodeId;
    let edges = PgEdgeRepo::new(pool.clone());
    let nodes = PgNodeRepo::new(pool.clone());
    let project = |owner: &'static str, title: &'static str, state: &'static str| {
        let pool = pool.clone();
        async move { node_in_state(&pool, owner, "project", title, "draft", Some(state)).await }
    };
    let dep = |from: uuid::Uuid, to: uuid::Uuid| {
        let pool = pool.clone();
        async move { raw_edge(&pool, from, to, "depends_on").await }
    };
    let start = project("alice", "the start", "active").await;
    // start → a (active) → b (a draft Article) → c (active).
    let a = project("alice", "a running", "active").await;
    let b = node_in_state(&pool, "alice", "article", "b draft", "draft", None).await;
    let c = project("alice", "c running", "active").await;
    dep(start, a).await;
    dep(a, b).await;
    dep(b, c).await;
    // start → d (complete): met, and what it waited for no longer counts.
    let d = project("alice", "d finished", "complete").await;
    let e = project("alice", "e behind a finished one", "active").await;
    dep(start, d).await;
    dep(d, e).await;
    // start → x (cancelled): never met, and it goes no further.
    let x = project("alice", "x cancelled", "cancelled").await;
    let y = project("alice", "y behind a cancelled one", "active").await;
    dep(start, x).await;
    dep(x, y).await;
    // start → r (an archived Reference): not met; a Reference in use is.
    let r = node_in_state(&pool, "alice", "reference", "r archived", "archived", None).await;
    let available = node_in_state(
        &pool,
        "alice",
        "reference",
        "an available one",
        "draft",
        None,
    )
    .await;
    dep(start, r).await;
    dep(start, available).await;
    // a → h (bob's, hidden from alice) → z (alice's own).
    let h = project("bob", "h hidden", "active").await;
    let z = project("alice", "z behind a hidden one", "active").await;
    dep(a, h).await;
    dep(h, z).await;
    // ... and `z` waits for another of alice's, so a chain that started
    // at `h` would have something to list.
    let z2 = project("alice", "zz behind z", "active").await;
    dep(z, z2).await;
    // a → p (archived while active): not met, and it goes no further.
    let p = node_in_state(
        &pool,
        "alice",
        "project",
        "p archived",
        "archived",
        Some("active"),
    )
    .await;
    let w = project("alice", "w behind an archived one", "active").await;
    dep(a, p).await;
    dep(p, w).await;
    // a → m (complete): a dependency that is met is no blocker at any
    // depth, and nothing behind it is one either.
    let m = project("alice", "m finished deeper", "complete").await;
    let behind_m = project("alice", "n behind a finished one", "active").await;
    dep(a, m).await;
    dep(m, behind_m).await;
    // b → an Area (an old link: the API refuses it now): never met, and
    // it goes no further.
    let area = node_in_state(&pool, "alice", "area", "an area", "draft", None).await;
    let q = project("alice", "q behind an area", "active").await;
    dep(b, area).await;
    dep(area, q).await;
    // Other link types to something unfinished are no blockers.
    raw_edge(&pool, start, c, "references").await;
    raw_edge(&pool, e, start, "depends_on").await; // incoming: e waits for the start

    // bob may view the start and `a`; carol the start alone.
    share(&pool, start, "bob").await;
    share(&pool, a, "bob").await;
    share(&pool, start, "carol").await;
    // dave may edit the start and `a`: an editor reads no more than a
    // viewer.
    grant(&pool, NodeId(start), "dave", "editor").await;
    grant(&pool, NodeId(a), "dave", "editor").await;

    let chain = |reader: Option<&'static str>, node: uuid::Uuid| {
        let edges = PgEdgeRepo::new(pool.clone());
        async move {
            let answer = edges
                .blockers(NodeId(node), reader)
                .await
                .expect("blockers");
            assert!(!answer.truncated);
            answer
                .also
                .into_iter()
                .map(|b| (b.title, b.depth, b.via_title))
                .collect::<Vec<_>>()
        }
    };
    let says = |title: &str, depth: u32, via: &str| (title.to_string(), depth, via.to_string());

    // alice: everything of hers that still holds the start back, each
    // through `a`; nothing behind the finished, the cancelled, the
    // archived, the Area or the hidden node.
    assert_eq!(
        chain(Some("alice"), start).await,
        vec![
            says("b draft", 2, "a running"),
            says("p archived", 2, "a running"),
            says("an area", 3, "a running"),
            says("c running", 3, "a running"),
        ]
    );
    // bob sees the start, `a` and his own `h`. `z` is behind `h` but not
    // his to read; `b` and `p` are not his either.
    assert_eq!(
        chain(Some("bob"), start).await,
        vec![says("h hidden", 2, "a running")]
    );
    // carol sees the start alone: none of its dependencies, so no chain.
    assert_eq!(chain(Some("carol"), start).await, Vec::new());
    // dave edits the start and `a` and sees nothing of what `a` waits
    // for: the same answer as "nothing there".
    assert_eq!(chain(Some("dave"), start).await, Vec::new());
    // A node the reader can't view has no chain and no count, whoever
    // asks the repo: `h` is bob's, and waits for `z` and through it
    // `zz`, both of which alice reads. An admin, who may view `h`, gets
    // that chain.
    assert_eq!(chain(Some("alice"), h).await, Vec::new());
    assert_eq!(
        chain(None, h).await,
        vec![says("zz behind z", 2, "z behind a hidden one")]
    );
    let count_of_h = |reader: Option<&'static str>| {
        let nodes = PgNodeRepo::new(pool.clone());
        async move {
            nodes
                .blocked_by_for_nodes(&[NodeId(h)], reader)
                .await
                .expect("count")
        }
    };
    assert_eq!(
        count_of_h(Some("alice")).await,
        Vec::new(),
        "a link from a node she can't view is not counted"
    );
    assert_eq!(
        count_of_h(Some("bob")).await,
        Vec::new(),
        "nor one to a node its owner can't see"
    );
    assert_eq!(count_of_h(None).await, vec![(NodeId(h), 1)]);
    // An admin reads every node: also through `h` to `z`.
    assert_eq!(
        chain(None, start).await,
        vec![
            says("b draft", 2, "a running"),
            says("h hidden", 2, "a running"),
            says("p archived", 2, "a running"),
            says("an area", 3, "a running"),
            says("c running", 3, "a running"),
            says("z behind a hidden one", 3, "a running"),
            says("zz behind z", 4, "a running"),
        ]
    );
    // From further down the chain: `b`'s own are direct, nothing beyond.
    assert_eq!(chain(Some("alice"), b).await, Vec::new());
    assert_eq!(
        chain(Some("alice"), a).await,
        vec![
            says("an area", 2, "b draft"),
            says("c running", 2, "b draft")
        ]
    );

    for reader in [
        Some("alice"),
        Some("bob"),
        Some("carol"),
        Some("dave"),
        None,
    ] {
        // The count is `direct()` of that reader's own links answer, for
        // the start and for nodes down the chain.
        let visible: Vec<uuid::Uuid> = match reader {
            Some("alice") => vec![start, a, b, d, x],
            Some("bob") => vec![start, a, h],
            Some("carol") => vec![start],
            Some("dave") => vec![start, a],
            _ => vec![start, a, b, d, x, h],
        };
        let ids: Vec<NodeId> = visible.iter().map(|n| NodeId(*n)).collect();
        let counted: std::collections::HashMap<NodeId, u32> = nodes
            .blocked_by_for_nodes(&ids, reader)
            .await
            .expect("counts")
            .into_iter()
            .collect();
        for node in &ids {
            let links = edges
                .list_for_node_with_titles(*node, reader)
                .await
                .expect("links");
            assert_eq!(
                counted.get(node).copied().unwrap_or(0),
                direct(*node, &links),
                "{reader:?}"
            );
        }
        // Every node of the chain is reached by a link the reader finds
        // in the links answer of a node already in it: nothing is shown
        // that they could not open hop by hop.
        let answer = edges.blockers(NodeId(start), reader).await.expect("chain");
        let own = edges
            .list_for_node_with_titles(NodeId(start), reader)
            .await
            .expect("links");
        let mut reached: Vec<NodeId> = own
            .iter()
            .filter(|l| l.edge_type == EdgeType::DependsOn && l.source_id == NodeId(start))
            .filter(|l| l.target_node.as_ref().is_some_and(|t| !met(t)))
            .map(|l| l.target_id)
            .collect();
        for blocker in &answer.also {
            let mut found = false;
            for from in reached.clone() {
                let links = edges
                    .list_for_node_with_titles(from, reader)
                    .await
                    .expect("links");
                found |= links.iter().any(|l| {
                    l.edge_type == EdgeType::DependsOn
                        && l.source_id == from
                        && l.target_id == blocker.id
                });
            }
            assert!(
                found,
                "{reader:?}: {} hangs on no link they see",
                blocker.title
            );
            assert!(!met(&blocker.node), "{}", blocker.title);
            reached.push(blocker.id);
        }
    }
    // The start's own count, by name.
    let count = |reader: Option<&'static str>| {
        let nodes = PgNodeRepo::new(pool.clone());
        async move {
            nodes
                .blocked_by_for_nodes(&[NodeId(start)], reader)
                .await
                .expect("count")
                .first()
                .map_or(0, |(_, n)| *n)
        }
    };
    assert_eq!(
        count(Some("alice")).await,
        3,
        "a, x and r; not d or the Reference in use"
    );
    assert_eq!(count(Some("bob")).await, 1, "a alone is his to see");
    assert_eq!(count(Some("carol")).await, 0);
    assert_eq!(count(Some("dave")).await, 1);
    assert_eq!(count(None).await, 3);

    // A node that is itself finished waits for nothing, whatever it
    // still links to: an Article that waits for `a` has a chain while it
    // is a draft, and none once it is Published.
    let waiter = node_in_state(
        &pool,
        "alice",
        "article",
        "an article that waits",
        "draft",
        None,
    )
    .await;
    dep(waiter, a).await;
    assert_eq!(
        chain(Some("alice"), waiter)
            .await
            .into_iter()
            .map(|(title, _, _)| title)
            .collect::<Vec<_>>(),
        vec!["b draft", "p archived", "an area", "c running"]
    );
    sqlx::query("UPDATE nodes SET status = 'published' WHERE id = $1")
        .bind(waiter)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        chain(Some("alice"), waiter).await,
        Vec::new(),
        "a Published Article is finished: nothing of its own waits"
    );

    // A node out of use waits for nothing: no chain from a closed or an
    // archived start (its own rows still say what each dependency is).
    for (status, state) in [
        ("draft", "complete"),
        ("draft", "cancelled"),
        ("archived", "active"),
    ] {
        sqlx::query("UPDATE nodes SET status = $2::node_status, project_state = $3 WHERE id = $1")
            .bind(start)
            .bind(status)
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            chain(Some("alice"), start).await,
            Vec::new(),
            "{status} {state}"
        );
    }
    let _ = (e, y, z, w, q, available, behind_m, z2);
}

/// A loop of `depends_on` links from before the rule (a restore keeps
/// one and warns) ends the walk, and a long chain is cut at the limit and
/// says so.
#[sqlx::test(migrations = "../migrations")]
async fn a_chain_of_blockers_ends_on_an_old_loop_and_is_cut_at_its_limit(pool: PgPool) {
    use common::blockers::CHAIN_LIMIT;
    use common::id::NodeId;
    let edges = PgEdgeRepo::new(pool.clone());
    let mut ring = Vec::new();
    for title in ["l one", "l two", "l three"] {
        ring.push(node_in_state(&pool, "alice", "project", title, "draft", Some("active")).await);
    }
    raw_edge(&pool, ring[0], ring[1], "depends_on").await;
    raw_edge(&pool, ring[1], ring[2], "depends_on").await;
    raw_edge(&pool, ring[2], ring[0], "depends_on").await;
    raw_edge(&pool, ring[2], ring[1], "depends_on").await;
    let looped = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        edges.blockers(NodeId(ring[0]), Some("alice")),
    )
    .await
    .expect("the walk ends")
    .expect("blockers");
    // Its own dependency is `l two`; beyond it only `l three`. The start
    // is never in its own chain.
    let titles: Vec<&str> = looped.also.iter().map(|b| b.title.as_str()).collect();
    assert_eq!(titles, vec!["l three"]);
    assert!(!looped.truncated);

    // A line of more links than the limit.
    let mut last = node_in_state(
        &pool,
        "alice",
        "project",
        "line 000",
        "draft",
        Some("active"),
    )
    .await;
    let head = last;
    for n in 1..=CHAIN_LIMIT + 5 {
        let next = node_in_state(
            &pool,
            "alice",
            "project",
            &format!("line {n:03}"),
            "draft",
            Some("active"),
        )
        .await;
        raw_edge(&pool, last, next, "depends_on").await;
        last = next;
    }
    let long = edges
        .blockers(NodeId(head), Some("alice"))
        .await
        .expect("blockers");
    assert!(long.truncated, "it says there is more");
    // Exactly the limit's links are kept, and they hang together from
    // the head with none dropped from the middle. One is the head's own
    // dependency; the rest are the chain, in order.
    let titles: Vec<String> = long.also.iter().map(|b| b.title.clone()).collect();
    let expected: Vec<String> = (2..=CHAIN_LIMIT).map(|n| format!("line {n:03}")).collect();
    assert_eq!(titles, expected);
    assert!(long.also.iter().all(|b| b.via_title == "line 001"));
    let from = |title: &'static str| {
        let pool = pool.clone();
        async move {
            let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM nodes WHERE title = $1")
                .bind(title)
                .fetch_one(&pool)
                .await
                .unwrap();
            PgEdgeRepo::new(pool)
                .blockers(NodeId(id), Some("alice"))
                .await
                .expect("blockers")
        }
    };
    // A chain of exactly the limit is whole, and doesn't say "more".
    let whole = from("line 005").await;
    assert!(!whole.truncated, "from 005: 100 links to 105, all read");
    assert_eq!(whole.also.len(), CHAIN_LIMIT - 1);
    assert_eq!(
        whole.also.last().map(|b| b.title.as_str()),
        Some("line 105")
    );
    // One link more: it says "more", and the link past the limit is the
    // one left out.
    let one_over = from("line 004").await;
    assert!(one_over.truncated, "from 004: 101 links");
    assert_eq!(one_over.also.len(), CHAIN_LIMIT - 1);
    assert_eq!(
        one_over.also.last().map(|b| b.title.as_str()),
        Some("line 104")
    );

    // SECURITY: what the reader can't see never feeds "more". A node of
    // alice's waits for one of hers, which waits for more of bob's
    // hidden nodes than the limit: her answer is that of "nothing
    // there", and so are both counts.
    let top = node_in_state(&pool, "alice", "project", "top", "draft", Some("active")).await;
    let middle = node_in_state(&pool, "alice", "project", "middle", "draft", Some("active")).await;
    raw_edge(&pool, top, middle, "depends_on").await;
    for n in 0..CHAIN_LIMIT + 5 {
        let hidden = node_in_state(
            &pool,
            "bob",
            "project",
            &format!("hidden {n:03}"),
            "draft",
            Some("active"),
        )
        .await;
        raw_edge(&pool, middle, hidden, "depends_on").await;
    }
    let seen = edges
        .blockers(NodeId(top), Some("alice"))
        .await
        .expect("blockers");
    assert_eq!(seen, common::blockers::NodeBlockers::default());
    let counts = PgNodeRepo::new(pool.clone())
        .blocked_by_for_nodes(&[NodeId(top), NodeId(middle)], Some("alice"))
        .await
        .expect("counts");
    assert_eq!(
        counts,
        vec![(NodeId(top), 1)],
        "`middle` reads as waiting for nothing"
    );
    // The limit counts the node's own unmet dependencies too: an admin
    // reads `middle` with more of them than the limit, so there is
    // "more" and no room for a chain.
    let all = edges
        .blockers(NodeId(middle), None)
        .await
        .expect("blockers");
    assert!(all.truncated);
    assert_eq!(all.also, Vec::new());
}

/// What a task's prerequisites wait for in turn
/// (`TaskDependencyRepo::chain`): through tasks the reader is shown that
/// still hold back, going on only through one still to do. And the
/// dashboard's count of blocked tasks is the rows of the task list that
/// say "Blocked", for each reader.
#[sqlx::test(migrations = "../migrations")]
async fn a_task_chain_is_walked_only_through_tasks_its_reader_is_shown(pool: PgPool) {
    use common::id::{NodeId, TaskId};
    use common::task_dependency::is_blocked;
    let deps = PgTaskDependencyRepo::new(pool.clone());
    let tasks = PgTaskRepo::new(pool.clone());
    let project = a_project(&pool, "alice", "the plan", None).await.id;
    let bobs = a_project(&pool, "bob", "bob's own", None).await.id;
    let task = |owner: &'static str, node: NodeId, title: &'static str| {
        let pool = pool.clone();
        async move { raw_task(&pool, owner, node.0, title).await }
    };
    // t1 → t2 → t3 → t4, all alice's and open.
    let t1 = task("alice", project, "t1").await;
    let t2 = task("alice", project, "t2").await;
    let t3 = task("alice", project, "t3").await;
    let t4 = task("alice", project, "t4").await;
    raw_dep(&pool, t1, t2).await;
    raw_dep(&pool, t2, t3).await;
    raw_dep(&pool, t3, t4).await;
    let also = |reader: Option<&'static str>, of: uuid::Uuid| {
        let deps = PgTaskDependencyRepo::new(pool.clone());
        async move {
            let (chain, truncated) = deps.chain(TaskId(of), reader).await.expect("chain");
            assert!(!truncated);
            chain
                .into_iter()
                .map(|c| (c.task.title, c.via_title))
                .collect::<Vec<_>>()
        }
    };
    let via = |title: &str, through: &str| (title.to_string(), through.to_string());
    assert_eq!(
        also(Some("alice"), t1).await,
        vec![via("t3", "t2"), via("t4", "t2")]
    );
    // The chain is what lies beyond the task's own prerequisites.
    assert_eq!(also(Some("alice"), t3).await, Vec::new());

    // The middle of the chain, in each state.
    // Waiting still holds back and is still to do: the chain goes on.
    set_task_state(&pool, t3, "waiting").await;
    assert_eq!(
        also(Some("alice"), t1).await,
        vec![via("t3", "t2"), via("t4", "t2")]
    );
    // Cancelled holds its dependents back for good, and goes no further.
    set_task_state(&pool, t3, "cancelled").await;
    assert_eq!(also(Some("alice"), t1).await, vec![via("t3", "t2")]);
    // Done lets them go: neither it nor what it waited for is shown.
    set_task_state(&pool, t3, "done").await;
    assert_eq!(also(Some("alice"), t1).await, Vec::new());
    set_task_state(&pool, t3, "open").await;
    // In the trash: not shown, and nothing beyond it.
    trash_task(&pool, t3).await;
    assert_eq!(also(Some("alice"), t1).await, Vec::new());
    sqlx::query("UPDATE node_tasks SET deleted_at = NULL WHERE id = $1")
        .bind(t3)
        .execute(&pool)
        .await
        .unwrap();
    // The task's own prerequisite done: nothing holds it back, no chain.
    set_task_state(&pool, t2, "done").await;
    assert_eq!(also(Some("alice"), t1).await, Vec::new());
    set_task_state(&pool, t2, "open").await;
    // A finished task waits for nothing.
    set_task_state(&pool, t1, "done").await;
    assert_eq!(also(Some("alice"), t1).await, Vec::new());
    set_task_state(&pool, t1, "open").await;

    // u1 → u2 → h (bob's task, on a node alice can't see) → u4 (alice's).
    let u1 = task("alice", project, "u1").await;
    let u2 = task("alice", project, "u2").await;
    let h = task("bob", bobs, "h hidden").await;
    let u4 = task("alice", project, "u4").await;
    raw_dep(&pool, u1, u2).await;
    raw_dep(&pool, u2, h).await;
    raw_dep(&pool, h, u4).await;
    // ... and `u4` waits for another of alice's, so a chain that started
    // at `h` would have something to list.
    let u5 = task("alice", project, "u5").await;
    raw_dep(&pool, u4, u5).await;
    // SECURITY: the walk stops at the task alice isn't shown; `u4` is
    // hers to read, but not as something `u1` waits for.
    assert_eq!(also(Some("alice"), u1).await, Vec::new());
    assert_eq!(
        also(None, u1).await,
        vec![via("h hidden", "u2"), via("u4", "u2"), via("u5", "u2")],
        "an admin reads every node"
    );

    // A task the reader isn't shown has no chain, whoever asks the
    // repo: `h` waits for `u4` and through it `u5`, both of which alice
    // reads. An admin, who is shown `h`, gets that chain.
    assert_eq!(also(Some("alice"), h).await, Vec::new());
    assert_eq!(also(None, h).await, vec![via("u5", "u4")]);
    assert_eq!(
        deps.blocked_tasks_for_nodes(&[bobs], Some("alice"))
            .await
            .expect("counts"),
        Vec::new(),
        "nor is a node she can't view counted"
    );

    // A loop from before the rule ends the walk.
    let mut ring = Vec::new();
    for title in ["r1", "r2", "r3"] {
        ring.push(task("alice", project, title).await);
    }
    raw_dep(&pool, ring[0], ring[1]).await;
    raw_dep(&pool, ring[1], ring[2]).await;
    raw_dep(&pool, ring[2], ring[0]).await;
    let looped = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        deps.chain(TaskId(ring[0]), Some("alice")),
    )
    .await
    .expect("the walk ends")
    .expect("chain");
    assert_eq!(
        looped
            .0
            .iter()
            .map(|c| c.task.title.as_str())
            .collect::<Vec<_>>(),
        vec!["r3"]
    );
    assert!(!looped.1);
    // A chain longer than the limit is cut there and says so.
    let line = a_project(&pool, "alice", "a long plan", None).await.id;
    let mut last = raw_task(&pool, "alice", line.0, "step 000").await;
    let head = last;
    for n in 1..=common::blockers::CHAIN_LIMIT + 5 {
        let next = raw_task(&pool, "alice", line.0, &format!("step {n:03}")).await;
        raw_dep(&pool, last, next).await;
        last = next;
    }
    let (long, more) = deps
        .chain(TaskId(head), Some("alice"))
        .await
        .expect("chain");
    assert!(more, "it says there is more");
    assert_eq!(long.len(), common::blockers::CHAIN_LIMIT - 1);
    assert_eq!(long[0].task.title, "step 002");
    assert_eq!(long.last().map(|c| c.task.title.as_str()), Some("step 100"));

    // The dashboard's count: the project's tasks that say "Blocked".
    let idle = a_project(&pool, "alice", "nothing waits here", None)
        .await
        .id;
    task("alice", idle, "free").await;
    for reader in [Some("alice"), None] {
        let listed = tasks
            .list_for_node(project, reader)
            .await
            .expect("the project's tasks");
        let blocked = listed
            .iter()
            .filter(|t| is_blocked(&t.status, t.blocked_by))
            .count();
        let counted = deps
            .blocked_tasks_for_nodes(&[project, idle], reader)
            .await
            .expect("counts");
        let of_project = counted
            .iter()
            .find(|(node, _)| *node == project)
            .map_or(0, |(_, n)| *n);
        assert_eq!(of_project as usize, blocked, "{reader:?}");
        // t1, t2, t3, u1, u4 and the three of the ring wait for a
        // task alice sees; u2 waits only for bob's, which she doesn't.
        assert_eq!(
            of_project,
            if reader.is_some() { 8 } else { 9 },
            "{reader:?}"
        );
        assert!(
            counted.iter().all(|(node, _)| *node != idle),
            "a node with no blocked task is not listed"
        );
    }
    // A finished task is not counted, whatever it waited for.
    set_task_state(&pool, t1, "done").await;
    let counted = deps
        .blocked_tasks_for_nodes(&[project], Some("alice"))
        .await
        .expect("counts");
    assert_eq!(counted, vec![(project, 7)]);
}

// ── Mentions of people in text (S9, #360; ONTOLOGY §7.3, §14) ──────────────

mod mentions {
    use super::super::mention::{MentionRepo, PgMentionRepo};
    use super::super::person::{PersonRepo, PgPersonRepo};
    use super::*;
    use common::id::{NodeId, NoteId, PersonId};
    use common::mention::{MentionName, mention_token};
    use common::note::{CreateNoteRequest, UpdateNoteRequest};
    use common::permission::{GrantPermissionRequest, Permission, PermissionRole};
    use common::person::Person;
    use uuid::Uuid;

    // Fixture helpers; see `create_node`.
    #[allow(clippy::expect_used)]
    async fn someone(pool: &PgPool, owner: &str, name: &str) -> Person {
        PgPersonRepo::new(pool.clone())
            .create(owner, &person(name, None))
            .await
            .expect("person")
    }

    fn token(p: &Person) -> String {
        mention_token(&p.display_name, p.id)
    }

    /// An owned node with no mention in it.
    async fn a_node(pool: &PgPool, owner: &str, title: &str) -> NodeId {
        let node = create_node(pool, owner, title).await;
        own(pool, node.id, owner).await;
        node.id
    }

    #[allow(clippy::expect_used)]
    async fn share(pool: &PgPool, node: NodeId, owner: &str, with: &str) -> Permission {
        PgPermissionRepo::new(pool.clone())
            .grant(
                node,
                owner,
                GrantPermissionRequest {
                    subject_id: with.to_string(),
                    role: PermissionRole::Editor,
                },
            )
            .await
            .expect("share")
    }

    async fn save_body(
        pool: &PgPool,
        node: NodeId,
        by: &str,
        body: &str,
    ) -> Result<Node, EmberTroveError> {
        PgNodeRepo::new(pool.clone())
            .update(
                node,
                common::node::UpdateNodeRequest {
                    title: None,
                    body: Some(body.to_string()),
                    metadata: None,
                    status: None,
                    project_status: None,
                    expected_updated_at: None,
                },
                &actor(by),
            )
            .await
    }

    #[allow(clippy::expect_used)]
    async fn a_note(pool: &PgPool, node: NodeId, by: &str, body: &str) -> NoteId {
        PgNoteRepo::new(pool.clone())
            .create(
                node,
                by,
                CreateNoteRequest {
                    body: body.to_string(),
                    color: "default".to_string(),
                },
            )
            .await
            .expect("note")
            .id
    }

    #[allow(clippy::expect_used)]
    async fn body_rows(pool: &PgPool, node: NodeId) -> Vec<PersonId> {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT person_id FROM node_mentions WHERE node_id = $1 ORDER BY person_id",
        )
        .bind(node.0)
        .fetch_all(pool)
        .await
        .expect("rows")
        .into_iter()
        .map(PersonId)
        .collect()
    }

    #[allow(clippy::expect_used)]
    async fn note_rows(pool: &PgPool, note: NoteId) -> Vec<PersonId> {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT person_id FROM note_mentions WHERE note_id = $1 ORDER BY person_id",
        )
        .bind(note.0)
        .fetch_all(pool)
        .await
        .expect("rows")
        .into_iter()
        .map(PersonId)
        .collect()
    }

    fn sorted(mut ids: Vec<PersonId>) -> Vec<PersonId> {
        ids.sort();
        ids
    }

    /// (name, mine), as a reader is told.
    fn told(names: Vec<MentionName>) -> Vec<(String, bool)> {
        names
            .into_iter()
            .map(|n| (n.display_name, n.mine))
            .collect()
    }

    #[allow(clippy::expect_used)]
    async fn body_names(pool: &PgPool, node: NodeId, reader: &str) -> Vec<(String, bool)> {
        // As the route reads it: with the ids the saved text holds.
        let body: Option<String> = sqlx::query_scalar("SELECT body FROM nodes WHERE id = $1")
            .bind(node.0)
            .fetch_one(pool)
            .await
            .expect("body");
        let held = common::mention::mentioned_ids(body.as_deref().unwrap_or_default());
        told(
            PgMentionRepo::new(pool.clone())
                .for_node(node, reader, &held)
                .await
                .expect("names"),
        )
    }

    #[allow(clippy::expect_used)]
    async fn note_names(pool: &PgPool, note: NoteId, reader: &str) -> Vec<(String, bool)> {
        let body: String = sqlx::query_scalar("SELECT body FROM node_notes WHERE id = $1")
            .bind(note.0)
            .fetch_one(pool)
            .await
            .expect("note");
        let held = common::mention::mentioned_ids(&body);
        told(
            PgMentionRepo::new(pool.clone())
                .for_notes(&[(note, held)], reader)
                .await
                .expect("names")
                .remove(&note)
                .unwrap_or_default(),
        )
    }

    /// SECURITY, rule 1: a row is made only for a person of the account
    /// saving the text. A person's id is no secret, so a token with
    /// someone else's id, or nobody's, must leave no trace: without a row
    /// nobody is named.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_mention_row_is_made_only_for_the_savers_own_person(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let nobody = mention_token("Nobody", PersonId(Uuid::new_v4()));
        let text = format!("{} {} {nobody}", token(&ada), token(&bo));

        // On a save.
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(&pool, node, "alice", &text).await.expect("save");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
        // On a create (also a duplicate, and a capture made into a node).
        let made = PgNodeRepo::new(pool.clone())
            .create(
                "bob",
                CreateNodeRequest {
                    body: Some(text.clone()),
                    ..node_req("Bob's copy")
                },
            )
            .await
            .expect("create");
        assert_eq!(body_rows(&pool, made.id).await, [bo.id]);
        // In a note.
        let note = a_note(&pool, node, "alice", &text).await;
        assert_eq!(note_rows(&pool, note).await, [ada.id]);
        // The same person twice in a text is one row.
        let twice = format!("{0} and again {0}", token(&ada));
        save_body(&pool, node, "alice", &twice).await.expect("save");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
    }

    /// SECURITY: the saver, not the node's owner, is whose people count.
    /// An editor who types the owner's person's token (they can read the
    /// id in a shared Project's People list) makes nothing.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_editor_cannot_make_a_mention_of_the_owners_person(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        share(&pool, node, "alice", "bob").await;

        save_body(&pool, node, "bob", &token(&ada))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, []);
        assert_eq!(body_names(&pool, node, "bob").await, []);
        assert_eq!(body_names(&pool, node, "alice").await, []);
        let note = a_note(&pool, node, "bob", &token(&ada)).await;
        assert_eq!(note_rows(&pool, note).await, []);
        // Nor does the owner's next save of that text: she did not put
        // the token there (`a_planted_token_is_never_made_real_by_its_owner`).
        save_body(&pool, node, "alice", &format!("{} and a word", token(&ada)))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, []);
    }

    /// A co-editor's save keeps the mentions already there and adds their
    /// own. Each reader is told the names; only a person's owner is told
    /// "mine" (the page then links to their card).
    #[sqlx::test(migrations = "../migrations")]
    async fn an_editors_save_keeps_the_owners_mention(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        share(&pool, node, "alice", "bob").await;

        save_body(&pool, node, "alice", &token(&ada))
            .await
            .expect("save");
        let both = format!("{} with {}", token(&ada), token(&bo));
        save_body(&pool, node, "bob", &both).await.expect("save");
        assert_eq!(
            body_rows(&pool, node).await,
            sorted(vec![ada.id, bo.id]),
            "the owner's row was kept and the editor's added"
        );
        assert_eq!(
            body_names(&pool, node, "alice").await,
            [("Ada".to_string(), true), ("Bo".to_string(), false)]
        );
        assert_eq!(
            body_names(&pool, node, "bob").await,
            [("Ada".to_string(), false), ("Bo".to_string(), true)]
        );
        // A save that leaves the body alone leaves the rows alone.
        PgNodeRepo::new(pool.clone())
            .update(node, status_upd(None, None), &actor("bob"))
            .await
            .expect("title-less save");
        assert_eq!(body_rows(&pool, node).await.len(), 2);
    }

    /// A token taken out takes its row. Put back by someone who is not
    /// the person's owner, it is plain text until the owner saves: it can
    /// understate, never reveal.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_token_taken_out_takes_its_row(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        share(&pool, node, "alice", "bob").await;
        save_body(&pool, node, "alice", &token(&ada))
            .await
            .expect("save");

        save_body(&pool, node, "bob", "no mention now")
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, []);
        save_body(&pool, node, "bob", &token(&ada))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, [], "put back by an editor");
        // The owner makes it real by mentioning them again herself: the
        // token out, then in, in saves of her own.
        save_body(&pool, node, "alice", "taken out by its owner")
            .await
            .expect("save");
        save_body(&pool, node, "alice", &token(&ada))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
        // Inside code it is not a mention at all.
        let coded = format!("`{}`", token(&ada));
        save_body(&pool, node, "alice", &coded).await.expect("save");
        assert_eq!(body_rows(&pool, node).await, []);
    }

    /// SECURITY (found by the review of #361): a co-editor plants a token
    /// with the id of the owner's person, hidden in a comment. The owner's
    /// own saves of that body must not make it real: she did not put it
    /// there, and a row would give the planter her person's current name,
    /// through every rename, on any node the two of them can edit.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_planted_token_is_never_made_real_by_its_owner(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada Secret").await;
        let planted = format!("Plan.\n<!-- {} -->", token(&ada));
        let nodes = PgNodeRepo::new(pool.clone());
        // On the owner's node, and on the planter's own node where the
        // owner is an editor: the same answer.
        for (owner, title) in [("alice", "Alice's plan"), ("bob", "Bob's bait")] {
            let node = a_node(&pool, owner, title).await;
            let other = if owner == "alice" { "bob" } else { "alice" };
            share(&pool, node, owner, other).await;
            share(&pool, node, owner, "carol").await;
            save_body(&pool, node, "bob", &planted)
                .await
                .expect("plant");

            // Every kind of save she makes around it.
            let edited = format!("{planted}\nA word of hers.");
            save_body(&pool, node, "alice", &edited)
                .await
                .expect("edit");
            let linked =
                common::markdown::link_first_mention(&edited, "word").expect("a word to link");
            save_body(&pool, node, "alice", &linked)
                .await
                .expect("link this mention");
            save_body(&pool, node, "alice", &linked)
                .await
                .expect("the same again");
            assert_eq!(body_rows(&pool, node).await, [], "{title}");
            for reader in ["alice", "bob", "carol"] {
                assert_eq!(
                    body_names(&pool, node, reader).await,
                    [],
                    "{title}, {reader}"
                );
            }

            // A version of the planter's put back by her.
            save_body(&pool, node, "bob", "vandalised")
                .await
                .expect("vandalise");
            nodes
                .restore_body(node, planted.clone(), &actor("alice"))
                .await
                .expect("restore");
            assert_eq!(body_rows(&pool, node).await, [], "{title}: a restore");

            // A copy of it made by her.
            let copy = nodes
                .duplicate(
                    "alice",
                    CreateNodeRequest {
                        body: Some(planted.clone()),
                        ..node_req(&format!("{title} (copy)"))
                    },
                    node,
                )
                .await
                .expect("duplicate");
            assert_eq!(body_rows(&pool, copy.id).await, [], "{title}: a copy");

            // She mentions them herself, beside the planted token: that
            // is a mention she made.
            let hers = format!("{planted}\nAsk {}.", token(&ada));
            save_body(&pool, node, "alice", &hers)
                .await
                .expect("her own mention");
            assert_eq!(body_rows(&pool, node).await, [ada.id], "{title}");
        }
    }

    /// A version put back keeps the rows whose tokens it still holds and
    /// makes none; a copy carries the copier's own real mentions and no
    /// one else's.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_makes_no_mention_and_a_copy_carries_only_real_ones_of_the_copiers(
        pool: PgPool,
    ) {
        let ada = someone(&pool, "alice", "Ada").await;
        let bea = someone(&pool, "alice", "Bea").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let nodes = PgNodeRepo::new(pool.clone());
        let node = a_node(&pool, "alice", "Plan").await;
        share(&pool, node, "alice", "bob").await;
        let first = format!("{} and {}", token(&ada), token(&bea));
        save_body(&pool, node, "alice", &first).await.expect("save");
        save_body(&pool, node, "bob", &format!("{first} with {}", token(&bo)))
            .await
            .expect("save");
        let all = format!("{first} with {}", token(&bo));
        assert_eq!(body_rows(&pool, node).await.len(), 3);

        // Bea is taken out, then the old version is put back: Ada's and
        // Bo's rows were there all along and stay; Bea's is not made
        // again. It understates; her owner mentions her again to fix it.
        save_body(
            &pool,
            node,
            "alice",
            &format!("{} with {}", token(&ada), token(&bo)),
        )
        .await
        .expect("save");
        nodes
            .restore_body(node, all.clone(), &actor("alice"))
            .await
            .expect("restore");
        assert_eq!(body_rows(&pool, node).await, sorted(vec![ada.id, bo.id]));
        // A restore that drops a token drops its row.
        nodes
            .restore_body(node, token(&ada), &actor("alice"))
            .await
            .expect("restore");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);

        // A copy by Alice of a body that holds all three tokens: her own
        // person who is really mentioned on the source, and nobody else.
        nodes
            .restore_body(node, all.clone(), &actor("alice"))
            .await
            .expect("restore");
        let copy = |by: &'static str, title: &'static str| {
            let (nodes, all) = (&nodes, all.clone());
            async move {
                nodes
                    .duplicate(
                        by,
                        CreateNodeRequest {
                            body: Some(all),
                            ..node_req(title)
                        },
                        node,
                    )
                    .await
                    .expect("duplicate")
                    .id
            }
        };
        assert_eq!(
            body_rows(&pool, copy("alice", "Alice's copy").await).await,
            [ada.id]
        );
        // And by Bob: nobody (his Bo has no row on the source any more,
        // and Alice's people are not his).
        assert_eq!(body_rows(&pool, copy("bob", "Bob's copy").await).await, []);
    }

    /// SECURITY: a body's rows and a note's never stand in for each other.
    /// Otherwise an editor could copy the owner's mention out of a note
    /// into the body and have it "kept".
    #[sqlx::test(migrations = "../migrations")]
    async fn a_body_mention_is_never_made_from_a_notes(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        share(&pool, node, "alice", "bob").await;
        let note = a_note(&pool, node, "alice", &token(&ada)).await;
        assert_eq!(note_rows(&pool, note).await, [ada.id]);

        save_body(&pool, node, "bob", &token(&ada))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, []);
        // And the other way: the owner's body mention is not a note's.
        save_body(&pool, node, "alice", &token(&ada))
            .await
            .expect("save");
        let bobs = a_note(&pool, node, "bob", &token(&ada)).await;
        assert_eq!(note_rows(&pool, bobs).await, []);
        // The body's sync left the note's row alone.
        assert_eq!(note_rows(&pool, note).await, [ada.id]);
    }

    /// A note has one writer, its author: its rows are the author's
    /// people, on whoever's node it sits, and follow its edits.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_note_mention_is_its_authors_person_only(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let cy = someone(&pool, "bob", "Cy").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        share(&pool, node, "alice", "bob").await;

        let note = a_note(
            &pool,
            node,
            "bob",
            &format!("{} {}", token(&bo), token(&ada)),
        )
        .await;
        assert_eq!(note_rows(&pool, note).await, [bo.id]);
        let edited = PgNoteRepo::new(pool.clone())
            .update(
                note,
                note_actor("bob"),
                UpdateNoteRequest {
                    body: format!("now {}", token(&cy)),
                    color: "default".to_string(),
                },
            )
            .await
            .expect("edit");
        assert_eq!(edited.id, note);
        assert_eq!(note_rows(&pool, note).await, [cy.id]);
        assert_eq!(
            note_names(&pool, note, "alice").await,
            [("Cy".to_string(), false)]
        );
    }

    /// SECURITY, rule 2: a person is named to another reader only while
    /// the person's owner can still open the node. Bob mentions his own
    /// contact in Alice's node and then loses access: Alice must not go on
    /// reading that contact's current name, through every rename.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_person_is_named_only_while_their_owner_sees_the_node(pool: PgPool) {
        let bo = someone(&pool, "bob", "Bo").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        let grant = share(&pool, node, "alice", "bob").await;
        share(&pool, node, "alice", "carol").await;
        save_body(&pool, node, "bob", &token(&bo))
            .await
            .expect("save");
        let note = a_note(&pool, node, "bob", &token(&bo)).await;

        for reader in ["alice", "carol"] {
            assert_eq!(
                body_names(&pool, node, reader).await,
                [("Bo".to_string(), false)],
                "{reader}"
            );
            assert_eq!(
                note_names(&pool, note, reader).await,
                [("Bo".to_string(), false)],
                "{reader}"
            );
        }
        // A rename shows, while he is there.
        PgPersonRepo::new(pool.clone())
            .update("bob", bo.id, &person("Bo Renamed", None), None)
            .await
            .expect("rename");
        assert_eq!(
            body_names(&pool, node, "alice").await,
            [("Bo Renamed".to_string(), false)]
        );

        PgPermissionRepo::new(pool.clone())
            .revoke(grant.id, node)
            .await
            .expect("revoke");
        for reader in ["alice", "carol"] {
            assert_eq!(body_names(&pool, node, reader).await, [], "{reader}");
            assert_eq!(note_names(&pool, note, reader).await, [], "{reader}");
        }
        // The rows are still there: shared again, he is named again.
        share(&pool, node, "alice", "bob").await;
        assert_eq!(body_names(&pool, node, "alice").await.len(), 1);
    }

    /// A note in the trash names nobody and is in no "Mentioned in";
    /// restored, it is back.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_note_in_the_trash_names_nobody(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        let note = a_note(&pool, node, "alice", &token(&ada)).await;
        let mentions = PgMentionRepo::new(pool.clone());
        let notes = PgNoteRepo::new(pool.clone());
        assert_eq!(note_names(&pool, note, "alice").await.len(), 1);
        assert_eq!(
            mentions
                .mentioned_in(ada.id, Some("alice"))
                .await
                .expect("list")
                .len(),
            1
        );

        notes
            .delete(note, note_actor("alice"))
            .await
            .expect("trash");
        assert_eq!(note_names(&pool, note, "alice").await, []);
        assert_eq!(
            mentions
                .mentioned_in(ada.id, Some("alice"))
                .await
                .expect("list"),
            []
        );
        notes
            .restore(note, note_actor("alice"))
            .await
            .expect("restore");
        assert_eq!(note_names(&pool, note, "alice").await.len(), 1);
    }

    /// "Mentioned in" lists only nodes its reader can open, and says
    /// nothing of the rest: no count, no gap. An admin may open every
    /// node.
    #[sqlx::test(migrations = "../migrations")]
    async fn mentioned_in_lists_only_what_its_reader_sees(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let mine = a_node(&pool, "alice", "Alpha minutes").await;
        save_body(&pool, mine, "alice", &token(&ada))
            .await
            .expect("save");
        a_note(&pool, mine, "alice", &token(&ada)).await;
        a_note(&pool, mine, "alice", &token(&ada)).await;
        let binned = a_note(&pool, mine, "alice", &token(&ada)).await;
        PgNoteRepo::new(pool.clone())
            .delete(binned, note_actor("alice"))
            .await
            .expect("trash");
        // Bob's node, where Alice wrote while it was shared with her.
        let bobs = a_node(&pool, "bob", "Bob's plan").await;
        let grant = share(&pool, bobs, "bob", "alice").await;
        a_note(&pool, bobs, "alice", &token(&ada)).await;

        let mentions = PgMentionRepo::new(pool.clone());
        let list = |reader: Option<&'static str>| {
            let mentions = &mentions;
            async move {
                mentions
                    .mentioned_in(ada.id, reader)
                    .await
                    .expect("list")
                    .into_iter()
                    .map(|m| (m.node_title, m.in_body, m.notes))
                    .collect::<Vec<_>>()
            }
        };
        let alpha = ("Alpha minutes".to_string(), true, 2);
        let plan = ("Bob's plan".to_string(), false, 1);
        assert_eq!(list(Some("alice")).await, [alpha.clone(), plan.clone()]);

        PgPermissionRepo::new(pool.clone())
            .revoke(grant.id, bobs)
            .await
            .expect("revoke");
        assert_eq!(
            list(Some("alice")).await,
            std::slice::from_ref(&alpha),
            "exactly what she can open, and nothing about the rest"
        );
        assert_eq!(list(None).await, [alpha, plan], "an admin");
        // Someone else's view of her person finds nothing she didn't share.
        assert_eq!(list(Some("carol")).await, []);
    }

    /// The rows are written in the transaction that writes the text: a
    /// sync that fails fails the save, and the body is as it was. (A row
    /// left behind by a save whose sync was lost would name a person their
    /// owner had taken out.)
    #[sqlx::test(migrations = "../migrations")]
    async fn a_failed_sync_fails_the_save(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        let note = a_note(&pool, node, "alice", "first words").await;
        for table in ["node_mentions", "note_mentions"] {
            sqlx::query(&format!("ALTER TABLE {table} RENAME TO {table}_gone"))
                .execute(&pool)
                .await
                .expect("break the sync");
        }

        assert!(save_body(&pool, node, "alice", &token(&ada)).await.is_err());
        let body: Option<String> = sqlx::query_scalar("SELECT body FROM nodes WHERE id = $1")
            .bind(node.0)
            .fetch_one(&pool)
            .await
            .expect("body");
        assert_eq!(body.as_deref(), Some("pg test body"));

        let edit = PgNoteRepo::new(pool.clone())
            .update(
                note,
                note_actor("alice"),
                UpdateNoteRequest {
                    body: token(&ada),
                    color: "default".to_string(),
                },
            )
            .await;
        assert!(edit.is_err());
        let words: String = sqlx::query_scalar("SELECT body FROM node_notes WHERE id = $1")
            .bind(note.0)
            .fetch_one(&pool)
            .await
            .expect("note");
        assert_eq!(words, "first words");
        // And no new node or note is made without its rows.
        let made = PgNodeRepo::new(pool.clone())
            .create("alice", node_req("Not made"))
            .await;
        assert!(made.is_err());
        let n: i64 = scalar(&pool, "SELECT count(*) FROM nodes WHERE title = 'Not made'").await;
        assert_eq!(n, 0);
        let noted = PgNoteRepo::new(pool.clone())
            .create(
                node,
                "alice",
                CreateNoteRequest {
                    body: "not made either".to_string(),
                    color: "default".to_string(),
                },
            )
            .await;
        assert!(noted.is_err());
        let n: i64 = scalar(
            &pool,
            "SELECT count(*) FROM node_notes WHERE body = 'not made either'",
        )
        .await;
        assert_eq!(n, 0);
    }

    /// A person deleted while a text that mentions them is being saved
    /// costs the save nothing: the mention is simply not recorded. Without
    /// the lock on the people read, the insert's foreign key would fail
    /// and take the body's save down with it.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_person_deleted_during_a_save_loses_no_save(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        // The delete is under way and not yet committed.
        let mut deleting = pool.begin().await.unwrap();
        sqlx::query("DELETE FROM people WHERE id = $1")
            .bind(ada.id.0)
            .execute(&mut *deleting)
            .await
            .unwrap();
        let saving = {
            let (pool, text) = (pool.clone(), format!("met {}", token(&ada)));
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        let mut waiting = 0;
        for _ in 0..400 {
            waiting = scalar(
                &pool,
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .await;
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(waiting, 1, "the save never met the delete");
        deleting.commit().await.unwrap();

        let saved = saving.await.expect("join").expect("the save lands");
        assert!(saved.body.unwrap_or_default().starts_with("met "));
        assert_eq!(body_rows(&pool, node).await, []);
    }

    /// The cascades: a deleted person, node or note takes its rows.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_deleted_person_node_or_note_takes_its_rows(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let bea = someone(&pool, "alice", "Bea").await;
        let both = format!("{} {}", token(&ada), token(&bea));
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(&pool, node, "alice", &both).await.expect("save");
        let note = a_note(&pool, node, "alice", &both).await;
        let other = a_node(&pool, "alice", "Other").await;
        save_body(&pool, other, "alice", &both).await.expect("save");

        PgPersonRepo::new(pool.clone())
            .delete("alice", ada.id)
            .await
            .expect("delete person");
        assert_eq!(body_rows(&pool, node).await, [bea.id]);
        assert_eq!(note_rows(&pool, note).await, [bea.id]);
        // The token is still in the text; nobody is named for it.
        assert_eq!(
            body_names(&pool, node, "alice").await,
            [("Bea".to_string(), true)]
        );

        sqlx::query("DELETE FROM node_notes WHERE id = $1")
            .bind(note.0)
            .execute(&pool)
            .await
            .expect("purge note");
        assert_eq!(note_rows(&pool, note).await, []);
        PgNodeRepo::new(pool.clone())
            .delete(node)
            .await
            .expect("delete node");
        let left: i64 = scalar(&pool, "SELECT count(*) FROM node_mentions").await;
        assert_eq!(left, 1, "the other node's row for Bea");
    }

    /// A capture made into a note or a node is text being written: its
    /// mentions are recorded with it, in the conversion's transaction.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_capture_made_into_a_note_or_a_node_has_its_mentions(pool: PgPool) {
        use super::super::capture::{CaptureRepo, Destination, Made, PgCaptureRepo};
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        let captures = PgCaptureRepo::new(pool.clone());
        let text = format!("call {}", token(&ada));

        let c = captures
            .create("alice", &text, common::capture::CaptureColor::Default)
            .await
            .expect("capture");
        let Made::Note(note) = captures
            .convert(
                c.id,
                "alice",
                Destination::Note {
                    node_id: node,
                    req: CreateNoteRequest {
                        body: text.clone(),
                        color: "default".to_string(),
                    },
                },
            )
            .await
            .expect("convert")
        else {
            panic!("a note was asked for");
        };
        assert_eq!(note_rows(&pool, note.id).await, [ada.id]);

        let c = captures
            .create("alice", &text, common::capture::CaptureColor::Default)
            .await
            .expect("capture");
        let Made::Node(made) = captures
            .convert(
                c.id,
                "alice",
                Destination::Node {
                    req: CreateNodeRequest {
                        body: Some(text),
                        ..node_req("From a capture")
                    },
                    home: None,
                },
            )
            .await
            .expect("convert")
        else {
            panic!("a node was asked for");
        };
        assert_eq!(body_rows(&pool, made.id).await, [ada.id]);
    }

    /// A backup holds the mentions, read on its one snapshot, and a
    /// restore brings back those its own text and people back up: not a
    /// row slipped into the archive for a text that has no such token.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_brings_back_only_mentions_its_text_holds(pool: PgPool) {
        use common::mention::BackupMention;
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(&pool, node, "alice", &token(&ada))
            .await
            .expect("save");
        let note = a_note(&pool, node, "alice", &token(&ada)).await;
        let binned = a_note(&pool, node, "alice", &token(&ada)).await;
        PgNoteRepo::new(pool.clone())
            .delete(binned, note_actor("alice"))
            .await
            .expect("trash");
        let plain = a_node(&pool, "alice", "No mention here").await;

        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        // What is in the trash is not backed up, and neither are its rows.
        assert_eq!(
            data.mentions,
            [
                BackupMention {
                    node_id: Some(node),
                    note_id: None,
                    task_id: None,
                    brief_node_id: None,
                    person_id: ada.id
                },
                BackupMention {
                    node_id: None,
                    note_id: Some(note),
                    task_id: None,
                    brief_node_id: None,
                    person_id: ada.id
                },
            ]
        );
        data.mentions.push(BackupMention {
            node_id: Some(plain),
            note_id: None,
            task_id: None,
            brief_node_id: None,
            person_id: ada.id,
        });

        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
        assert_eq!(note_rows(&pool, note).await, [ada.id]);
        assert_eq!(body_rows(&pool, plain).await, [], "no text backs it");
        assert_eq!(
            body_names(&pool, node, "alice").await,
            [("Ada".to_string(), true)]
        );
    }

    /// Migration 057 on a database at 056: two empty tables, and nothing
    /// else changed.
    #[sqlx::test(migrations = false)]
    async fn migration_057_adds_two_empty_tables(pool: PgPool) {
        apply_migrations(&pool, |version| version < 57).await;
        let ada = sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO people (owner_id, display_name) VALUES ('alice', 'Ada') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("a person from before");
        apply_migrations(&pool, |version| version == 57).await;
        for table in ["node_mentions", "note_mentions"] {
            let rows: i64 = scalar(&pool, &format!("SELECT count(*) FROM {table}")).await;
            assert_eq!(rows, 0, "{table}");
        }
        let people: i64 = scalar(&pool, "SELECT count(*) FROM people").await;
        assert_eq!(people, 1);
        // A row must name a real person and a real node.
        let orphan = sqlx::query("INSERT INTO node_mentions (node_id, person_id) VALUES ($1, $2)")
            .bind(Uuid::new_v4())
            .bind(ada)
            .execute(&pool)
            .await;
        assert!(orphan.is_err());
        apply_migrations(&pool, |version| version > 57).await;
    }

    // ── Merging two people (S8c, #363) ─────────────────────────────────

    /// The alias rows, as (old id, the person it stands for).
    #[allow(clippy::expect_used)]
    async fn aliases(pool: &PgPool) -> Vec<(PersonId, PersonId)> {
        sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT old_id, person_id FROM person_aliases ORDER BY old_id",
        )
        .fetch_all(pool)
        .await
        .expect("aliases")
        .into_iter()
        .map(|(old, person)| (PersonId(old), PersonId(person)))
        .collect()
    }

    /// Merge `gone` into `kept` as `owner`, with the plan as it is now.
    async fn merged(
        pool: &PgPool,
        owner: &str,
        kept: PersonId,
        gone: PersonId,
    ) -> Result<Person, EmberTroveError> {
        let people = PgPersonRepo::new(pool.clone());
        let plan = people.merge_plan(owner, kept, gone).await?;
        people.merge(owner, kept, gone, &plan.token).await
    }

    /// Everything a reader is told for a body: (token id, name, mine,
    /// where the link leads).
    #[allow(clippy::expect_used)]
    async fn body_told(
        pool: &PgPool,
        node: NodeId,
        reader: &str,
        in_text: &[PersonId],
    ) -> Vec<(PersonId, String, bool, Option<PersonId>)> {
        PgMentionRepo::new(pool.clone())
            .for_node(node, reader, in_text)
            .await
            .expect("names")
            .into_iter()
            .map(|n| (n.person_id, n.display_name, n.mine, n.links_to))
            .collect()
    }

    type Told = (PersonId, String, bool, Option<PersonId>);

    fn sorted_told(mut told: Vec<Told>) -> Vec<Told> {
        told.sort();
        told
    }

    /// The merge in one piece: what hung on the one who goes hangs on the
    /// kept person, the one who goes is gone, and their id is an alias.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_moves_what_hangs_on_the_one_who_goes_and_leaves_an_alias(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let only_abe = a_node(&pool, "alice", "Only Abe").await;
        let both = a_node(&pool, "alice", "Both").await;
        save_body(&pool, only_abe, "alice", &format!("met {}", token(&abe)))
            .await
            .expect("save");
        save_body(
            &pool,
            both,
            "alice",
            &format!("{} and {}", token(&ada), token(&abe)),
        )
        .await
        .expect("save");
        let note = a_note(&pool, only_abe, "alice", &format!("call {}", token(&abe))).await;
        let both_note = a_note(
            &pool,
            only_abe,
            "alice",
            &format!("{} with {}", token(&abe), token(&ada)),
        )
        .await;
        // Abe alone on one node; both on another.
        let moved = people
            .add_membership(only_abe, abe.id, Some("Lead"), None)
            .await
            .expect("member");
        let adas = people
            .add_membership(both, ada.id, None, Some("Since March."))
            .await
            .expect("member");
        let abes = people
            .add_membership(both, abe.id, Some("Guest"), Some("Pays."))
            .await
            .expect("member");

        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        assert_eq!(
            (plan.kept_name.as_str(), plan.gone_name.as_str()),
            ("Ada", "Abe")
        );
        assert_eq!(plan.moved, 1);
        assert_eq!(plan.joined.len(), 1);
        assert_eq!(plan.refusals, []);
        // Planning writes nothing.
        assert!(people.get("alice", abe.id).await.is_ok());
        assert_eq!(aliases(&pool).await, []);

        let kept = people
            .merge("alice", ada.id, abe.id, &plan.token)
            .await
            .expect("merge");
        assert_eq!(kept.id, ada.id);
        assert_eq!(kept.display_name, "Ada");
        // What Abe was called is kept in words.
        assert_eq!(
            kept.notes.as_deref(),
            Some("Merged in: name \u{201c}Abe\u{201d}.")
        );
        assert!(matches!(
            people.get("alice", abe.id).await,
            Err(EmberTroveError::NotFound(_))
        ));
        assert_eq!(aliases(&pool).await, [(abe.id, ada.id)]);

        // Memberships: Abe's own row moved as it is, id and all; on the
        // node both were on, Ada's row took the blank role and both notes.
        let on = |node: NodeId| {
            let people = PgPersonRepo::new(pool.clone());
            async move {
                people
                    .memberships_for_node(node)
                    .await
                    .expect("members")
                    .into_iter()
                    .map(|m| (m.id, m.person.id, m.role, m.note))
                    .collect::<Vec<_>>()
            }
        };
        assert_eq!(
            on(only_abe).await,
            [(moved, ada.id, Some("Lead".to_string()), None)]
        );
        assert_eq!(
            on(both).await,
            [(
                adas,
                ada.id,
                Some("Guest".to_string()),
                Some("Since March.\n\nPays.".to_string())
            )]
        );
        let abes_row: i64 = sqlx::query_scalar("SELECT count(*) FROM node_people WHERE id = $1")
            .bind(abes.0)
            .fetch_one(&pool)
            .await
            .expect("count");
        assert_eq!(abes_row, 0);

        // Mentions: every row is the kept person's, once.
        assert_eq!(body_rows(&pool, only_abe).await, [ada.id]);
        assert_eq!(body_rows(&pool, both).await, [ada.id]);
        assert_eq!(note_rows(&pool, note).await, [ada.id]);
        assert_eq!(note_rows(&pool, both_note).await, [ada.id]);
        // No text was touched.
        let body: String = sqlx::query_scalar("SELECT body FROM nodes WHERE id = $1")
            .bind(only_abe.0)
            .fetch_one(&pool)
            .await
            .expect("body");
        assert_eq!(body, format!("met {}", token(&abe)));

        // The old token names the kept person, and for their owner the
        // link leads to them.
        assert_eq!(
            body_told(&pool, only_abe, "alice", &[abe.id]).await,
            [(abe.id, "Ada".to_string(), true, Some(ada.id))]
        );
        // A text with both ids: each names her, under itself.
        assert_eq!(
            body_told(&pool, both, "alice", &[ada.id, abe.id]).await,
            sorted_told(vec![
                (ada.id, "Ada".to_string(), true, None),
                (abe.id, "Ada".to_string(), true, Some(ada.id)),
            ])
        );
        // "Mentioned in" for the kept person lists what mentioned either.
        let mentioned = PgMentionRepo::new(pool.clone())
            .mentioned_in(ada.id, Some("alice"))
            .await
            .expect("mentioned in");
        assert_eq!(mentioned.len(), 2);
    }

    /// SECURITY: owner only, no admin bypass. An id of another account,
    /// in either place, is a missing person, and nothing is written.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_is_refused_for_anyone_but_the_owner_of_both(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let nobody = PersonId(Uuid::new_v4());
        let token = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan")
            .token;
        let mut said = Vec::new();
        for (who, kept, gone) in [
            ("alice", ada.id, bo.id),
            ("alice", bo.id, ada.id),
            ("alice", ada.id, nobody),
            ("alice", nobody, ada.id),
            // Someone else's two people, by their ids and a true token.
            ("bob", ada.id, abe.id),
            ("admin", ada.id, abe.id),
        ] {
            for answer in [
                people.merge_plan(who, kept, gone).await.map(|_| ()),
                people.merge(who, kept, gone, &token).await.map(|_| ()),
            ] {
                match answer {
                    Err(EmberTroveError::NotFound(words)) => said.push(words),
                    other => panic!("{who}: {kept} <- {gone}: {other:?}"),
                }
            }
        }
        said.dedup();
        assert_eq!(said, ["person not found"], "one answer, naming nobody");
        assert_eq!(aliases(&pool).await, []);
        for (owner, id) in [("alice", ada.id), ("alice", abe.id), ("bob", bo.id)] {
            assert!(people.get(owner, id).await.is_ok());
        }
    }

    /// SECURITY, rule 2 with an alias: the old token names the kept
    /// person to another reader only while that person's owner can open
    /// the node, and an alias id is answered only for a text that holds it.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_old_token_names_the_kept_person_under_the_same_rules(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        // Bob's nodes, which Alice may edit.
        let node = a_node(&pool, "bob", "Bob's").await;
        let grant = share(&pool, node, "bob", "alice").await;
        save_body(&pool, node, "alice", &format!("met {}", token(&abe)))
            .await
            .expect("save");
        let plain = a_node(&pool, "bob", "Bob's other").await;
        share(&pool, plain, "bob", "alice").await;
        save_body(&pool, plain, "alice", &format!("met {}", token(&ada)))
            .await
            .expect("save");
        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");

        // Bob: the name, under the id his text holds, and nothing else.
        // SECURITY: not the person's id as it is now, in any field. He is
        // not her owner, and the text he can read does not hold it.
        assert_eq!(
            body_told(&pool, node, "bob", &[abe.id]).await,
            [(abe.id, "Ada".to_string(), false, None)]
        );
        // A text that does not hold the old id is not told of it: the
        // answer for it must not say which other ids are this person.
        assert_eq!(
            body_told(&pool, plain, "bob", &[ada.id]).await,
            [(ada.id, "Ada".to_string(), false, None)]
        );
        // Ids a reader sends that the person does not go by, or none at
        // all: nobody. The same for the id of another node's text.
        assert_eq!(body_told(&pool, node, "bob", &[]).await, []);
        assert_eq!(
            body_told(&pool, node, "bob", &[PersonId(Uuid::new_v4())]).await,
            []
        );
        // Asking with the kept person's own id, which this text does not
        // hold, is answered: the row is hers and she may be named here.
        // It tells him nothing he was not told on the other node.
        assert_eq!(
            body_told(&pool, node, "bob", &[ada.id, abe.id]).await,
            sorted_told(vec![
                (ada.id, "Ada".to_string(), false, None),
                (abe.id, "Ada".to_string(), false, None),
            ])
        );
        // The same for a note.
        let note = a_note(&pool, node, "alice", &format!("call {}", token(&abe))).await;
        let told = PgMentionRepo::new(pool.clone())
            .for_notes(&[(note, vec![abe.id])], "bob")
            .await
            .expect("names")
            .remove(&note)
            .unwrap_or_default();
        assert!(
            told.iter()
                .any(|n| n.person_id == abe.id && n.display_name == "Ada")
        );
        assert!(told.iter().all(|n| !n.mine && n.links_to.is_none()));
        assert!(told.iter().all(|n| n.person_id == abe.id), "{told:?}");
        let told = PgMentionRepo::new(pool.clone())
            .for_notes(&[(note, Vec::new())], "bob")
            .await
            .expect("names")
            .remove(&note)
            .unwrap_or_default();
        assert_eq!(told, [], "no id of the text's, nobody");
        // Two notes read at once: the old id is answered for the note
        // whose own text holds it, and not for the one beside it.
        let beside = a_note(&pool, node, "alice", &format!("call {}", token(&ada))).await;
        let mut told = PgMentionRepo::new(pool.clone())
            .for_notes(&[(note, vec![abe.id]), (beside, vec![ada.id])], "bob")
            .await
            .expect("names");
        let ids = |names: Vec<MentionName>| sorted(names.iter().map(|n| n.person_id).collect());
        assert_eq!(ids(told.remove(&note).unwrap_or_default()), [abe.id]);
        assert_eq!(ids(told.remove(&beside).unwrap_or_default()), [ada.id]);

        // Alice can no longer open the node: Bob is told nobody, in the
        // body or in a note, under either id.
        PgPermissionRepo::new(pool.clone())
            .revoke(grant.id, node)
            .await
            .expect("revoke");
        assert_eq!(body_told(&pool, node, "bob", &[abe.id]).await, []);
        let told = PgMentionRepo::new(pool.clone())
            .for_notes(&[(note, vec![abe.id]), (beside, vec![ada.id])], "bob")
            .await
            .expect("names");
        assert!(told.values().all(Vec::is_empty), "{told:?}");
    }

    /// SECURITY, rule 1 with an alias: a token with the old id is a
    /// mention of the kept person when their owner's save adds it, and of
    /// nobody when someone else's does. A row stays while the text holds
    /// either id.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_token_with_the_old_id_is_a_mention_only_by_the_owners_own_save(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let old = token(&abe);
        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");

        // Her own save, of a text from before (pasted, a restored draft).
        let node = a_node(&pool, "alice", "Later").await;
        save_body(&pool, node, "alice", &format!("met {old}"))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
        // Both ids in one text, then one taken out: the row stays while
        // either is there.
        save_body(&pool, node, "alice", &format!("{old} and {}", token(&ada)))
            .await
            .expect("save");
        save_body(&pool, node, "alice", &format!("only {old}"))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
        save_body(&pool, node, "alice", "nobody")
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, []);

        // Someone else planting the old id: no row, from their save or
        // from hers around it.
        let shared = a_node(&pool, "alice", "Shared").await;
        share(&pool, shared, "alice", "bob").await;
        save_body(&pool, shared, "bob", &format!("planted {old}"))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, shared).await, []);
        save_body(&pool, shared, "alice", &format!("planted {old} and a word"))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, shared).await, []);

        // A note: its author's people, by either id.
        let note = a_note(&pool, node, "alice", &format!("call {old}")).await;
        assert_eq!(note_rows(&pool, note).await, [ada.id]);
        let bobs = a_note(&pool, shared, "bob", &format!("call {old}")).await;
        assert_eq!(note_rows(&pool, bobs).await, []);
        PgNoteRepo::new(pool.clone())
            .update(
                note,
                note_actor("alice"),
                UpdateNoteRequest {
                    body: format!("still {old}"),
                    color: "default".to_string(),
                },
            )
            .await
            .expect("edit");
        assert_eq!(note_rows(&pool, note).await, [ada.id]);
    }

    /// A copy of a node whose text still holds the old id carries the
    /// mention for the copier whose person it is, and for nobody else.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_copy_carries_a_mention_written_under_the_old_id(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let nodes = PgNodeRepo::new(pool.clone());
        let node = a_node(&pool, "alice", "Plan").await;
        share(&pool, node, "alice", "bob").await;
        let body = format!("met {}", token(&abe));
        save_body(&pool, node, "alice", &body).await.expect("save");
        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        let copy = |by: &'static str, title: &'static str| {
            let (nodes, body) = (&nodes, body.clone());
            async move {
                nodes
                    .duplicate(
                        by,
                        CreateNodeRequest {
                            body: Some(body),
                            ..node_req(title)
                        },
                        node,
                    )
                    .await
                    .expect("duplicate")
                    .id
            }
        };
        let hers = copy("alice", "Alice's copy").await;
        assert_eq!(body_rows(&pool, hers).await, [ada.id]);
        assert!(body_told(&pool, hers, "alice", &[abe.id]).await.contains(&(
            abe.id,
            "Ada".to_string(),
            true,
            Some(ada.id)
        )));
        assert_eq!(body_rows(&pool, copy("bob", "Bob's copy").await).await, []);
    }

    /// An account's purge takes its aliases with its people, and leaves
    /// another account's alone. (The table has no account column: the
    /// purge reaches it through the cascade from `people`.)
    #[sqlx::test(migrations = "../migrations")]
    async fn an_account_purge_takes_its_aliases_and_no_one_elses(pool: PgPool) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let ben = someone(&pool, "bob", "Ben").await;
        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        merged(&pool, "bob", bo.id, ben.id).await.expect("merge");
        PgAccountRepo::new(pool.clone())
            .purge("alice", None)
            .await
            .expect("purge");
        assert_eq!(aliases(&pool).await, [(ben.id, bo.id)]);
    }

    /// The table never holds a chain: a later merge of the kept person
    /// re-points what stood for them. A deleted person takes their aliases.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_second_merge_re_points_the_aliases(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let cy = someone(&pool, "alice", "Cy").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(&pool, node, "alice", &format!("met {}", token(&abe)))
            .await
            .expect("save");
        merged(&pool, "alice", ada.id, abe.id).await.expect("first");
        merged(&pool, "alice", cy.id, ada.id).await.expect("second");
        let mut expected = vec![(abe.id, cy.id), (ada.id, cy.id)];
        expected.sort();
        assert_eq!(aliases(&pool).await, expected);
        assert_eq!(body_rows(&pool, node).await, [cy.id]);
        assert!(body_told(&pool, node, "alice", &[abe.id]).await.contains(&(
            abe.id,
            "Cy".to_string(),
            true,
            Some(cy.id)
        )));
        // Every route on an old id is a missing person, whatever version
        // a save of it sends.
        let people = PgPersonRepo::new(pool.clone());
        let now = people.get("alice", cy.id).await.expect("cy").updated_at;
        for old in [abe.id, ada.id] {
            assert!(matches!(
                people
                    .update("alice", old, &person("Back", None), Some(now))
                    .await,
                Err(EmberTroveError::NotFound(_))
            ));
            assert!(people.get("alice", old).await.is_err());
            assert!(people.usages("alice", old).await.is_err());
            assert!(people.delete("alice", old).await.is_err());
            assert!(
                people
                    .update("alice", old, &person("Back", None), None)
                    .await
                    .is_err()
            );
        }
        people.delete("alice", cy.id).await.expect("delete");
        assert_eq!(aliases(&pool).await, []);
        assert_eq!(body_told(&pool, node, "alice", &[abe.id]).await, []);
    }

    /// The email rule lets the kept person take the other's addresses
    /// (the one who goes is deleted first), and leaves out an address a
    /// third person lists too.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_takes_the_others_addresses_but_not_a_third_persons(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = people
            .create("alice", &person("Ada", Some("ada@example.com")))
            .await
            .expect("ada");
        // Abe and Cy share an address from before the rule; Abe has one
        // of his own too.
        let pair = people_who_share(&pool, "alice", &["Abe", "Cy"], "shared@example.com").await;
        let (abe, cy) = (PersonId(pair[0]), PersonId(pair[1]));
        sqlx::query("UPDATE people SET emails = emails || $2::jsonb WHERE id = $1")
            .bind(abe.0)
            .bind(email_list(&["abe@example.com"]))
            .execute(&pool)
            .await
            .expect("a second address");

        let plan = people.merge_plan("alice", ada.id, abe).await.expect("plan");
        assert_eq!(plan.report.someone_elses, ["shared@example.com"]);
        let kept = people
            .merge("alice", ada.id, abe, &plan.token)
            .await
            .expect("merge");
        let values: Vec<&str> = kept.emails.iter().map(|e| e.value.as_str()).collect();
        assert_eq!(values, ["ada@example.com", "abe@example.com"]);
        let cys = people.get("alice", cy).await.expect("cy");
        assert_eq!(cys.emails[0].value, "shared@example.com");
    }

    /// What was confirmed must still be true: a person, or a membership,
    /// changed since the plan is a 412 and nothing is written.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_plan_that_is_no_longer_the_plan_is_refused(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Project").await;
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");

        people
            .add_membership(node, abe.id, Some("Lead"), None)
            .await
            .expect("member");
        assert!(matches!(
            people.merge("alice", ada.id, abe.id, &plan.token).await,
            Err(EmberTroveError::PreconditionFailed(_))
        ));
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        people
            .update("alice", abe.id, &person("Abe B.", None), None)
            .await
            .expect("edit");
        assert!(matches!(
            people.merge("alice", ada.id, abe.id, &plan.token).await,
            Err(EmberTroveError::PreconditionFailed(_))
        ));
        // The other way round is another plan.
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        assert!(matches!(
            people.merge("alice", abe.id, ada.id, &plan.token).await,
            Err(EmberTroveError::PreconditionFailed(_))
        ));
        assert_eq!(aliases(&pool).await, []);
        assert!(people.get("alice", abe.id).await.is_ok());

        // A plan with a refusal is not carried out, even confirmed.
        let long = "n".repeat(common::person::MAX_MEMBERSHIP_NOTE - 5);
        people
            .add_membership(node, ada.id, None, Some(&long))
            .await
            .expect("member");
        sqlx::query("UPDATE node_people SET note = 'ten chars!' WHERE person_id = $1")
            .bind(abe.id.0)
            .execute(&pool)
            .await
            .expect("note");
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        assert_eq!(plan.refusals.len(), 1);
        assert!(matches!(
            people.merge("alice", ada.id, abe.id, &plan.token).await,
            Err(EmberTroveError::Validation(_))
        ));
        assert!(people.get("alice", abe.id).await.is_ok());
    }

    /// A save of a person carries the version it was based on. Without
    /// one it goes through, except over a person someone was merged into.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_person_save_is_checked_against_its_version(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let stale = ada.updated_at;
        let first = people
            .update("alice", ada.id, &person("Ada K.", None), Some(stale))
            .await
            .expect("at its version");
        assert_ne!(first.updated_at, stale);
        assert!(matches!(
            people
                .update("alice", ada.id, &person("Ada L.", None), Some(stale))
                .await,
            Err(EmberTroveError::PreconditionFailed(_))
        ));
        // With no version, as an older page sends it.
        people
            .update("alice", ada.id, &person("Ada M.", None), None)
            .await
            .expect("no version");
        // Another account's person is missing, whatever version is sent.
        for version in [None, Some(stale)] {
            assert!(matches!(
                people
                    .update("bob", ada.id, &person("Mine now", None), version)
                    .await,
                Err(EmberTroveError::NotFound(_))
            ));
        }

        // After a merge, a save with no version would be a tab from
        // before it writing the old card back: refused.
        let kept = merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        assert!(matches!(
            people
                .update("alice", ada.id, &person("Ada M.", None), None)
                .await,
            Err(EmberTroveError::PreconditionFailed(_))
        ));
        people
            .update(
                "alice",
                ada.id,
                &person("Ada N.", None),
                Some(kept.updated_at),
            )
            .await
            .expect("at its version");
    }

    /// A save that adds a token of the one who goes while the merge is
    /// under way waits for it, and still gets its row, for the kept person.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_that_waited_on_a_merge_still_gets_its_row(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        // The merge's own statements, by hand, so it can be held open.
        let mut merging = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = ANY($1) ORDER BY id FOR UPDATE")
            .bind([ada.id.0, abe.id.0])
            .execute(&mut *merging)
            .await
            .unwrap();
        let saving = {
            let (pool, text) = (pool.clone(), format!("met {}", token(&abe)));
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        let mut waiting = 0;
        for _ in 0..400 {
            waiting = scalar(
                &pool,
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .await;
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(waiting, 1, "the save never met the merge");
        sqlx::query("DELETE FROM people WHERE id = $1")
            .bind(abe.id.0)
            .execute(&mut *merging)
            .await
            .unwrap();
        sqlx::query("INSERT INTO person_aliases (old_id, person_id) VALUES ($1, $2)")
            .bind(abe.id.0)
            .bind(ada.id.0)
            .execute(&mut *merging)
            .await
            .unwrap();
        merging.commit().await.unwrap();

        saving.await.expect("join").expect("the save lands");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
    }

    /// Two merges of the same two people, each the other way round, at
    /// once: one is carried out, the other finds a person missing, and
    /// neither is ended by a deadlock.
    #[sqlx::test(migrations = "../migrations")]
    async fn two_opposite_merges_at_once_leave_one_person(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        for round in 0..8 {
            let ada = someone(&pool, "alice", &format!("Ada {round}")).await;
            let abe = someone(&pool, "alice", &format!("Abe {round}")).await;
            let one = people
                .merge_plan("alice", ada.id, abe.id)
                .await
                .expect("plan");
            let other = people
                .merge_plan("alice", abe.id, ada.id)
                .await
                .expect("plan");
            let (a, b) = tokio::join!(
                people.merge("alice", ada.id, abe.id, &one.token),
                people.merge("alice", abe.id, ada.id, &other.token),
            );
            let done = [&a, &b].iter().filter(|r| r.is_ok()).count();
            assert_eq!(done, 1, "{a:?} / {b:?}");
            for answer in [a, b] {
                assert!(
                    matches!(answer, Ok(_) | Err(EmberTroveError::NotFound(_))),
                    "{answer:?}"
                );
            }
            let left: i64 = sqlx::query_scalar("SELECT count(*) FROM people WHERE id = ANY($1)")
                .bind([ada.id.0, abe.id.0])
                .fetch_one(&pool)
                .await
                .expect("count");
            assert_eq!(left, 1);
        }
    }

    /// A merge waits for a restore, and for its own account's purge, to
    /// end before it touches a row: both delete what hangs on nodes
    /// before they reach the people, the other way round from a merge.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_waits_for_a_restore_and_for_the_accounts_purge(pool: PgPool) {
        for key in ["'ember.restore'", "'ember.purge.' || 'alice'"] {
            let ada = someone(&pool, "alice", "Ada").await;
            let abe = someone(&pool, "alice", "Abe").await;
            let mut held = pool.begin().await.unwrap();
            sqlx::query(&format!("SELECT pg_advisory_xact_lock(hashtext({key}))"))
                .execute(&mut *held)
                .await
                .unwrap();
            let merging = {
                let pool = pool.clone();
                tokio::spawn(async move { merged(&pool, "alice", ada.id, abe.id).await })
            };
            let mut waiting = 0;
            for _ in 0..400 {
                waiting = scalar(
                    &pool,
                    "SELECT count(*) FROM pg_stat_activity \
                     WHERE datname = current_database() AND wait_event_type = 'Lock' \
                       AND wait_event = 'advisory'",
                )
                .await;
                if waiting > 0 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            assert_eq!(waiting, 1, "the merge did not wait on {key}");
            // Nothing of the merge is done, or held, while it waits.
            let locked: i64 = scalar(
                &pool,
                "SELECT count(*) FROM pg_locks l JOIN pg_class c ON c.oid = l.relation \
                 WHERE c.relname = 'people' AND l.mode = 'RowShareLock'",
            )
            .await;
            assert_eq!(
                locked, 0,
                "the merge holds people rows while waiting on {key}"
            );
            held.commit().await.unwrap();
            merging
                .await
                .expect("join")
                .expect("the merge is carried out");
            // And a restore takes the key the merge shares.
            PgPersonRepo::new(pool.clone())
                .delete("alice", ada.id)
                .await
                .expect("tidy");
        }
        // And a restore takes that key alone, before it deletes a row:
        // held shared, as a merge under way holds it, it waits.
        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let archive = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        let bea = someone(&pool, "alice", "Bea").await;
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext('ember.restore'))")
            .execute(&mut *held)
            .await
            .unwrap();
        let restoring = {
            let pool = pool.clone();
            tokio::spawn(async move {
                let mut tx = pool.begin().await.expect("tx");
                crate::backup::restore_into(&mut tx, &archive)
                    .await
                    .expect("restore");
                tx.commit().await.expect("commit");
            })
        };
        let mut waiting = 0;
        for _ in 0..400 {
            waiting = scalar(
                &pool,
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock' \
                   AND wait_event = 'advisory'",
            )
            .await;
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(waiting, 1, "the restore did not wait for the merge");
        assert!(
            PgPersonRepo::new(pool.clone())
                .get("alice", bea.id)
                .await
                .is_ok(),
            "the restore deleted a row while it waited"
        );
        held.commit().await.unwrap();
        restoring.await.expect("join");
        assert!(
            PgPersonRepo::new(pool.clone())
                .get("alice", bea.id)
                .await
                .is_err(),
            "the archive is from before Bea"
        );
    }

    /// Backup format 15: the aliases are in the archive, a restore puts
    /// them back, and a mention whose text holds the old id comes back
    /// with them. An archive made before the merge brings both people back.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_backup_carries_the_aliases_and_a_restore_puts_them_back(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(&pool, node, "alice", &format!("met {}", token(&abe)))
            .await
            .expect("save");
        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let before = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        assert!(before.person_aliases.is_empty());

        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let after = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        assert_eq!(after.person_aliases.len(), 1);

        // An archive is not trusted to hold only sound aliases: one to
        // nobody, and one that is a living person's id, are left out.
        let mut after = after;
        for (old_id, person_id) in [
            (PersonId(Uuid::new_v4()), PersonId(Uuid::new_v4())),
            (ada.id, ada.id),
        ] {
            after.person_aliases.push(common::mention::BackupAlias {
                old_id,
                person_id,
                merged_at: Timestamp::now(),
            });
        }
        // Wipe what the merge left, then restore the archive made after it.
        sqlx::query("DELETE FROM person_aliases")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM node_mentions")
            .execute(&pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &after)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
        assert_eq!(aliases(&pool).await, [(abe.id, ada.id)]);
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
        assert!(body_told(&pool, node, "alice", &[abe.id]).await.contains(&(
            abe.id,
            "Ada".to_string(),
            true,
            Some(ada.id)
        )));

        // The archive from before the merge: both people, no alias, and
        // the mention is of the one it was of.
        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &before)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
        assert_eq!(aliases(&pool).await, []);
        assert_eq!(body_rows(&pool, node).await, [abe.id]);
        let people: i64 = scalar(&pool, "SELECT count(*) FROM people").await;
        assert_eq!(people, 2);
    }

    /// Migration 058 on a database at 057: one empty table, nothing else
    /// changed, and an alias can only be the id of someone who is gone.
    #[sqlx::test(migrations = false)]
    async fn migration_058_adds_an_empty_table_of_ids_of_people_who_are_gone(pool: PgPool) {
        apply_migrations(&pool, |version| version < 58).await;
        let person = |name: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "INSERT INTO people (owner_id, display_name) VALUES ('alice', $1) RETURNING id",
                )
                .bind(name)
                .fetch_one(&pool)
                .await
                .expect("a person from before")
            }
        };
        let (ada, abe) = (person("Ada").await, person("Abe").await);
        apply_migrations(&pool, |version| version == 58).await;
        assert_eq!(
            scalar(&pool, "SELECT count(*) FROM person_aliases").await,
            0
        );
        assert_eq!(scalar(&pool, "SELECT count(*) FROM people").await, 2);
        let alias = |old: Uuid, person: Uuid| {
            let pool = pool.clone();
            async move {
                sqlx::query("INSERT INTO person_aliases (old_id, person_id) VALUES ($1, $2)")
                    .bind(old)
                    .bind(person)
                    .execute(&pool)
                    .await
            }
        };
        // Not a living person's id, not the person's own, not to nobody.
        assert!(alias(abe, ada).await.is_err());
        assert!(alias(ada, ada).await.is_err());
        assert!(alias(Uuid::new_v4(), Uuid::new_v4()).await.is_err());
        let gone = Uuid::new_v4();
        alias(gone, ada).await.expect("the id of someone gone");
        // One old id, one person.
        assert!(alias(gone, abe).await.is_err());
        apply_migrations(&pool, |version| version > 58).await;
    }

    // ── Review (PR #364) ────────────────────────────────────────────────

    /// A reader who is not the person's owner is given the kept
    /// person's real id for a text that holds only the old one.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_reader_who_is_not_the_owner_is_never_given_the_kept_persons_id(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        // Bob's node, which Alice may edit: she mentions Abe there.
        let node = a_node(&pool, "bob", "Bob's").await;
        share(&pool, node, "bob", "alice").await;
        let text = format!("met {}", token(&abe));
        save_body(&pool, node, "alice", &text).await.expect("save");
        // Another of Bob's nodes, where she mentioned Ada and then lost
        // her access: rule 2 withholds who that token is.
        let other = a_node(&pool, "bob", "Bob's other").await;
        let grant = share(&pool, other, "bob", "alice").await;
        save_body(&pool, other, "alice", &format!("met {}", token(&ada)))
            .await
            .expect("save");
        PgPermissionRepo::new(pool.clone())
            .revoke(grant.id, other)
            .await
            .expect("revoke");
        assert_eq!(body_told(&pool, other, "bob", &[ada.id]).await, []);

        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");

        // Exactly what `GET /nodes/{id}` passes: the ids the text holds.
        let in_text = common::mention::mentioned_ids(&text);
        assert_eq!(in_text, [abe.id]);
        let told = body_told(&pool, node, "bob", &in_text).await;
        assert!(
            told.iter().all(|(id, ..)| *id != ada.id),
            "Bob's text holds only the old id, and he is told the kept person's real id \
             (and so who the withheld token on his other node is): {told:?}"
        );
    }

    /// The same for a note: its reader is never given the kept person's id.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_notes_reader_is_never_given_the_kept_persons_id(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "bob", "Bob's").await;
        share(&pool, node, "bob", "alice").await;
        let text = format!("call {}", token(&abe));
        let note = a_note(&pool, node, "alice", &text).await;
        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        let told = PgMentionRepo::new(pool.clone())
            .for_notes(&[(note, common::mention::mentioned_ids(&text))], "bob")
            .await
            .expect("names")
            .remove(&note)
            .unwrap_or_default();
        assert!(
            told.iter().all(|n| n.person_id != ada.id),
            "the note holds only the old id: {told:?}"
        );
    }

    /// A save with no version that is waiting on the person's
    /// row while the merge runs goes through afterwards and writes the
    /// card from before the merge over its result.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_with_no_version_that_waited_on_a_merge_is_refused(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = people
            .create("alice", &person("Abe", Some("abe@example.com")))
            .await
            .expect("abe");
        let node = a_node(&pool, "alice", "Minutes").await;
        let membership = people
            .add_membership(node, abe.id, Some("Lead"), None)
            .await
            .expect("member");
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");

        // Hold the merge after it has locked both people: it waits for
        // this membership row.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_people WHERE id = $1 FOR UPDATE")
            .bind(membership.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let waiters = |n: i64| {
            let pool = pool.clone();
            async move {
                let mut waiting = 0;
                for _ in 0..400 {
                    waiting = scalar(
                        &pool,
                        "SELECT count(*) FROM pg_stat_activity \
                         WHERE datname = current_database() AND wait_event_type = 'Lock'",
                    )
                    .await;
                    if waiting >= n {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                waiting
            }
        };
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    ada.id,
                    abe.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(waiters(1).await, 1, "the merge is not under way");
        // A tab from before the merge saves Ada's card, with no version.
        let saving = {
            let pool = pool.clone();
            tokio::spawn(async move {
                PgPersonRepo::new(pool)
                    .update("alice", ada.id, &person("Ada (old tab)", None), None)
                    .await
            })
        };
        assert_eq!(waiters(2).await, 2, "the save did not meet the merge");
        held.commit().await.unwrap();
        let kept = merging.await.expect("join").expect("the merge");
        assert_eq!(kept.emails.len(), 1, "the merge took Abe's address");
        let saved = saving.await.expect("join");
        let now = people.get("alice", ada.id).await.expect("ada");
        assert!(
            matches!(saved, Err(EmberTroveError::PreconditionFailed(_))),
            "a save with no version went through over a merged person: {saved:?}; \
             the card is now {:?} with emails {:?}, and Abe is gone",
            now.display_name,
            now.emails
        );
    }

    /// Lock waiters in this database, once there are at least `n`.
    async fn lock_waiters(pool: &PgPool, n: i64) -> i64 {
        let mut waiting = 0;
        for _ in 0..400 {
            waiting = scalar(
                pool,
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .await;
            if waiting >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        waiting
    }

    /// A body's save that mentions both people locks them in the order
    /// its scan meets them; the merge locks them in id order. Met the
    /// wrong way round, each holds the one the other waits for: the
    /// merge gives way, the save is not ended, and the merge's second go
    /// is carried out (the save changed nothing its plan was made from).
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_that_mentions_both_people_is_not_ended_by_a_merge(pool: PgPool) {
        let harness = pool;
        let pool = slow_to_look_for_deadlocks(&harness).await;
        let people = PgPersonRepo::new(pool.clone());
        // The first met by a save's scan (the first by name) has the
        // higher id.
        let hi = someone(&pool, "alice", "Hi").await;
        let mut lo = someone(&pool, "alice", "Lo").await;
        while lo.id > hi.id {
            lo = someone(&pool, "alice", "Lo").await;
        }
        let node = a_node(&pool, "alice", "Minutes").await;
        let plan = people
            .merge_plan("alice", hi.id, lo.id)
            .await
            .expect("plan");

        // Any reader of `hi` that holds a key share for a moment (another
        // save that mentions them, a membership being added).
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = $1 FOR KEY SHARE")
            .bind(hi.id.0)
            .execute(&mut *held)
            .await
            .unwrap();
        // The merge takes `lo` and waits for `hi`.
        let merging = {
            let (people, token) = (PgPersonRepo::new(pool.clone()), plan.token.clone());
            tokio::spawn(async move { people.merge("alice", hi.id, lo.id, &token).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the merge is not waiting");
        // The save takes `hi` (a key share beside the one held) and waits
        // for `lo`.
        let saving = {
            let (pool, text) = (pool.clone(), format!("{} and {}", token(&hi), token(&lo)));
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the save is not waiting");
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let saved = tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join");
        let took = released.elapsed();
        let merged = tokio::time::timeout(limit, merging)
            .await
            .expect("the merge hangs")
            .expect("join");
        let rows = body_rows(&pool, node).await;
        drop(people);
        pool.close().await;
        assert!(
            saved.is_ok() && merged.is_ok() && took < NO_DEADLOCK,
            "save: {:?}\nmerge: {:?}\nafter {took:?}",
            saved.as_ref().map(|n| n.id),
            merged.as_ref().map(|p| p.id)
        );
        assert_eq!(rows, [hi.id]);
        // And they did meet: the save went on only once the merge had
        // given way (1.6 s on this pool). Had the save taken `lo` first,
        // it would have queued behind the merge and gone on at once, and
        // everything above would hold without anything being tested.
        assert!(
            took > std::time::Duration::from_millis(1000),
            "the save and the merge did not meet head on: the save went on after {took:?}"
        );
    }

    /// A body mentions both people. A save that takes the kept person's
    /// token out and leaves the other's, landing while the merge runs,
    /// must not decide on what was true before it: it would delete the
    /// kept person's row (the other's id is no alias yet) while the merge
    /// leaves the other's row for the cascade, and no row would be left
    /// for a mention its owner made. It waits for the merge instead.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_during_a_merge_does_not_lose_the_mention(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(
            &pool,
            node,
            "alice",
            &format!("{} and {}", token(&ada), token(&abe)),
        )
        .await
        .expect("save");
        assert_eq!(
            sorted(body_rows(&pool, node).await),
            sorted(vec![ada.id, abe.id])
        );
        // Something for the merge to wait on after it has looked at the
        // body's rows: a note's row for the one who goes.
        let note = a_note(&pool, node, "alice", &format!("call {}", token(&abe))).await;
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM note_mentions WHERE note_id = $1 FOR UPDATE")
            .bind(note.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    ada.id,
                    abe.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(
            lock_waiters(&pool, 1).await,
            1,
            "the merge is not under way"
        );
        // Meanwhile: Ada's token out, Abe's stays. No mention is added,
        // but the save holds the people the body already mentions before
        // it deletes a row, so it waits for the merge.
        let text = format!("only {}", token(&abe));
        let saving = {
            let (pool, text) = (pool.clone(), text.clone());
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        assert_eq!(
            lock_waiters(&pool, 2).await,
            2,
            "the save did not wait for the merge"
        );
        held.commit().await.unwrap();
        merging.await.expect("join").expect("the merge");
        saving.await.expect("join").expect("the save");

        // The text mentions the kept person, by the old id.
        assert_eq!(
            body_rows(&pool, node).await,
            [ada.id],
            "the body still holds {text:?}, a mention its owner made, and no row is left for it"
        );
    }

    /// SECURITY: another account's person is never waited on, by a merge
    /// or by a save: their rows are read and locked by id and owner.
    #[sqlx::test(migrations = "../migrations")]
    async fn another_accounts_person_is_not_waited_on(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let bo = someone(&pool, "bob", "Bo").await;
        let token = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan")
            .token;
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = $1 FOR UPDATE")
            .bind(bo.id.0)
            .execute(&mut *held)
            .await
            .unwrap();
        // Each under a limit: a call that waits on the row held here
        // would never come back, and must fail the test, not hang it.
        let soon = std::time::Duration::from_secs(2);
        for (kept, gone) in [(ada.id, bo.id), (bo.id, ada.id)] {
            let merged = tokio::time::timeout(soon, people.merge("alice", kept, gone, &token))
                .await
                .expect("a merge waited on another account's person");
            assert!(matches!(merged, Err(EmberTroveError::NotFound(_))));
            let card = person("Mine", None);
            let saved = tokio::time::timeout(soon, people.update("alice", bo.id, &card, None))
                .await
                .expect("a save waited on another account's person");
            assert!(matches!(saved, Err(EmberTroveError::NotFound(_))));
        }
        held.rollback().await.unwrap();
    }

    // ── From the second review of #364: what the fixes above must not do ──

    /// A body's save holds nobody it does not itself add a mention of.
    /// For one commit it also held the people the node already had a row
    /// for, in a second statement: each list sorted, the two together
    /// not. A body that mentioned the lower id, saved with a new mention
    /// of the higher, then held the higher and waited for the lower: the
    /// reverse of their merge.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_that_adds_one_of_two_people_beside_the_other_is_not_ended_by_their_merge(
        pool: PgPool,
    ) {
        let people = PgPersonRepo::new(pool.clone());
        let hi = someone(&pool, "alice", "Hi").await;
        let mut lo = someone(&pool, "alice", "Lo").await;
        while lo.id > hi.id {
            lo = someone(&pool, "alice", "Lo").await;
        }
        let node = a_node(&pool, "alice", "Minutes").await;
        // The body already mentions `lo`: a real mention, with its row.
        save_body(&pool, node, "alice", &token(&lo))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, node).await, [lo.id]);
        let plan = people
            .merge_plan("alice", hi.id, lo.id)
            .await
            .expect("plan");

        // As in `a_save_that_mentions_both_people_is_not_ended_by_a_merge`:
        // something holds a key share on `hi` for a moment, so the merge
        // has `lo` and waits for `hi`.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = $1 FOR KEY SHARE")
            .bind(hi.id.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    hi.id,
                    lo.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the merge is not waiting");
        // The save adds a mention of `hi` and keeps the one of `lo`.
        let saving = {
            let (pool, text) = (pool.clone(), format!("{} and {}", token(&lo), token(&hi)));
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        // It holds nobody it does not add: `lo` is not waited for.
        let saved = tokio::time::timeout(std::time::Duration::from_secs(5), saving)
            .await
            .expect("the save waited for a person it does not add")
            .expect("join");
        held.commit().await.unwrap();
        let merged = merging.await.expect("join");
        assert!(
            saved.is_ok() && merged.is_ok(),
            "save: {:?}\nmerge: {:?}",
            saved.as_ref().map(|n| n.id),
            merged.as_ref().map(|p| p.id)
        );
        assert_eq!(body_rows(&pool, node).await, [hi.id]);
    }

    /// `PersonRepo::update` now takes the row with a `SELECT … FOR
    /// NO KEY UPDATE` (table lock: ROW SHARE) and then writes it (ROW
    /// EXCLUSIVE). A restore takes `LOCK TABLE people IN SHARE ROW
    /// EXCLUSIVE MODE` and then deletes the people. ROW SHARE does not
    /// conflict with the restore's table lock and ROW EXCLUSIVE does: a
    /// save between its two statements holds the row the restore's
    /// delete needs and then waits for the table the restore holds.
    /// (A merge has the same two steps but shares the restore's advisory
    /// key first; the save takes no such key.)
    #[sqlx::test(migrations = "../migrations")]
    async fn a_person_save_and_a_restore_do_not_end_each_other(pool: PgPool) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let ada = someone(&pool, "alice", "Ada").await;
        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let archive = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);

        let stop = Arc::new(AtomicBool::new(false));
        // A person saved again and again (two tabs' worth).
        let savers: Vec<_> = (0..2)
            .map(|tab| {
                let (pool, stop) = (pool.clone(), stop.clone());
                tokio::spawn(async move {
                    let people = PgPersonRepo::new(pool);
                    let mut n = 0;
                    while !stop.load(Ordering::Relaxed) {
                        n += 1;
                        let card = person(&format!("Ada {tab}.{n}"), None);
                        if let Err(EmberTroveError::Internal(e)) =
                            people.update("alice", ada.id, &card, None).await
                        {
                            return Some(e);
                        }
                    }
                    None
                })
            })
            .collect();
        // Restores, each rolled back: only their locks matter here.
        let mut restore_failed = None;
        for _ in 0..40 {
            let mut tx = pool.begin().await.unwrap();
            if let Err(e) = crate::backup::restore_into(&mut tx, &archive).await {
                restore_failed = Some(format!("{e:?}"));
                break;
            }
            tx.rollback().await.unwrap();
            if savers.iter().any(tokio::task::JoinHandle::is_finished) {
                break;
            }
        }
        stop.store(true, Ordering::Relaxed);
        let mut save_failed = Vec::new();
        for saver in savers {
            if let Some(e) = saver.await.expect("join") {
                save_failed.push(e);
            }
        }
        assert!(
            save_failed.is_empty() && restore_failed.is_none(),
            "a person save and a restore each held what the other waited for.\n\
             save: {save_failed:?}\nrestore: {restore_failed:?}"
        );
    }

    /// A save by someone else never touches another account's people
    /// it adds no mention of. (For one commit it held every person the
    /// node already mentioned, in id order, while that account's purge
    /// deleted them in the order a scan meets them.)
    #[sqlx::test(migrations = "../migrations")]
    async fn another_accounts_save_and_a_purge_do_not_end_each_other(pool: PgPool) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        // The first made (first met by the purge's delete) has the higher id.
        let hi = someone(&pool, "alice", "Hi").await;
        let mut lo = someone(&pool, "alice", "Lo").await;
        while lo.id > hi.id {
            lo = someone(&pool, "alice", "Lo").await;
        }
        // Bob's node, which Alice may edit: she mentions both there.
        let node = a_node(&pool, "bob", "Bob's").await;
        share(&pool, node, "bob", "alice").await;
        let text = format!("{} and {}", token(&hi), token(&lo));
        save_body(&pool, node, "alice", &text).await.expect("save");
        assert_eq!(body_rows(&pool, node).await.len(), 2);

        // Something holds a key share on `lo` for a moment.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = $1 FOR KEY SHARE")
            .bind(lo.id.0)
            .execute(&mut *held)
            .await
            .unwrap();
        // Alice's account is deleted: the purge has `hi` and waits for `lo`.
        let purging = {
            let pool = pool.clone();
            tokio::spawn(async move { PgAccountRepo::new(pool).purge("alice", None).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the purge is not waiting");
        // Bob saves his own node. He adds no mention; the text still
        // holds both tokens.
        let saving = {
            let (pool, text) = (pool.clone(), format!("{text}, noted"));
            tokio::spawn(async move { save_body(&pool, node, "bob", &text).await })
        };
        // (Once the purge takes the people in id order too, Bob's save
        // does not wait here at all.)
        for _ in 0..200 {
            if saving.is_finished() || lock_waiters(&pool, 2).await == 2 {
                break;
            }
        }
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let saved = saving.await.expect("join");
        let purged = purging.await.expect("join");
        assert!(
            saved.is_ok() && purged.is_ok(),
            "Bob's save: {:?}\nthe purge of Alice: {:?}",
            saved.as_ref().map(|n| n.id),
            purged.as_ref().map(|c| c.people)
        );
        assert!(
            released.elapsed() < std::time::Duration::from_millis(900),
            "the two waited on each other until a deadlock was found: {:?}",
            released.elapsed()
        );
    }

    // ── From the fourth review of #364 ──

    /// `drop_shared_rows` now holds every mention row of the node, in
    /// person-id order, on every save of a body. An account's purge
    /// deletes its people in the order a scan meets them, and each
    /// person's cascade then deletes that person's rows here. A node of
    /// someone else's that mentions two people of the purged account: the
    /// save has the lower id's row and waits for the higher's, the purge
    /// has the higher's and waits for the lower's. The lock that
    /// `hold_body_people` put on `people` is one table down.
    ///
    /// The pause: a third person of the purged account, met between the
    /// two, whose row on another node is held here.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_and_a_purge_do_not_end_each_other_over_the_body_rows(pool: PgPool) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        // Met by the purge's delete in the order made: first, middle,
        // last. `first` has the higher id.
        // (Named so that an index on the name gives the same order.)
        let first = someone(&pool, "alice", "A first").await;
        let middle = someone(&pool, "alice", "B middle").await;
        let mut last = someone(&pool, "alice", "C last").await;
        while last.id > first.id {
            last = someone(&pool, "alice", "C last").await;
        }
        // Bob's nodes, which Alice may edit.
        let node = a_node(&pool, "bob", "Bob's").await;
        share(&pool, node, "bob", "alice").await;
        let text = format!("{} and {}", token(&first), token(&last));
        save_body(&pool, node, "alice", &text).await.expect("save");
        assert_eq!(body_rows(&pool, node).await.len(), 2);
        let aside = a_node(&pool, "bob", "Bob's other").await;
        share(&pool, aside, "bob", "alice").await;
        save_body(&pool, aside, "alice", &token(&middle))
            .await
            .expect("save");
        assert_eq!(body_rows(&pool, aside).await, [middle.id]);

        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_mentions WHERE node_id = $1 FOR UPDATE")
            .bind(aside.0)
            .execute(&mut *held)
            .await
            .unwrap();
        // Alice's account is deleted. The purge has deleted `first`'s row
        // on Bob's node and waits at `middle`'s row on the other.
        let purging = {
            let pool = pool.clone();
            tokio::spawn(async move { PgAccountRepo::new(pool).purge("alice", None).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the purge is not waiting");
        // Bob saves his own node. He adds no mention and takes none out.
        let saving = {
            let (pool, text) = (pool.clone(), format!("{text}, noted"));
            tokio::spawn(async move { save_body(&pool, node, "bob", &text).await })
        };
        for _ in 0..200 {
            if saving.is_finished() || lock_waiters(&pool, 2).await == 2 {
                break;
            }
        }
        let save_waited = !saving.is_finished();
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let saved = tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join");
        let purged = tokio::time::timeout(limit, purging)
            .await
            .expect("the purge hangs")
            .expect("join");
        assert!(
            saved.is_ok() && purged.is_ok(),
            "Bob's save (waited: {save_waited}): {:?}\nthe purge of Alice: {:?}",
            saved.as_ref().map(|n| n.id),
            purged.as_ref().map(|c| c.people)
        );
        assert!(
            released.elapsed() < std::time::Duration::from_millis(900),
            "the two waited on each other until a deadlock was found: {:?}",
            released.elapsed()
        );
    }

    /// A save that adds the kept person beside the one who goes cannot
    /// put its row in while the merge is between its look at the body
    /// rows and its move (which would then land on that row and fail):
    /// any such insert needs the kept person, whom the merge holds.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_cannot_insert_the_kept_row_under_a_merge(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Minutes").await;
        save_body(&pool, node, "alice", &token(&abe))
            .await
            .expect("save");
        let note = a_note(&pool, node, "alice", &format!("call {}", token(&abe))).await;
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM note_mentions WHERE note_id = $1 FOR UPDATE")
            .bind(note.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    ada.id,
                    abe.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(
            lock_waiters(&pool, 1).await,
            1,
            "the merge is not under way"
        );
        let text = format!("{} and {}", token(&abe), token(&ada));
        let saving = {
            let (pool, text) = (pool.clone(), text.clone());
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the save did not wait");
        assert_eq!(body_rows(&pool, node).await, [abe.id], "nothing is in yet");
        held.commit().await.unwrap();
        merging.await.expect("join").expect("the merge");
        saving.await.expect("join").expect("the save");
        assert_eq!(body_rows(&pool, node).await, [ada.id]);
    }

    /// A note written while the person it mentions is being merged away
    /// has no row for that mention: `sync_note_on` asks once, waits for
    /// the person, finds them gone, and its view of the aliases is from
    /// before the merge. A body's save asks twice (`make_shared_rows`) and a
    /// copy holds the people first; a note does neither.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_note_written_during_a_merge_keeps_its_mention(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Plan").await;
        // Something for the merge to wait on once it holds both people.
        let membership = people
            .add_membership(node, abe.id, Some("Lead"), None)
            .await
            .expect("member");
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_people WHERE id = $1 FOR UPDATE")
            .bind(membership.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    ada.id,
                    abe.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the merge is not waiting");
        let body = format!("call {}", token(&abe));
        let writing = {
            let (pool, body) = (pool.clone(), body.clone());
            tokio::spawn(async move { a_note(&pool, node, "alice", &body).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the note is not waiting");
        held.commit().await.unwrap();
        merging.await.expect("join").expect("the merge");
        let note = writing.await.expect("join");
        assert_eq!(
            note_rows(&pool, note).await,
            [ada.id],
            "the note holds {body:?}, a mention its author made, and has no row for it"
        );
    }

    /// Behind a restore that does not end, a merge answers "try again"
    /// once its wait for the restore's key is over: it is not tried a
    /// second time, which would hold the request and its connection for
    /// as long again.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_behind_a_restore_answers_after_one_wait(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let mut held = pool.begin().await.unwrap();
        sqlx::query(crate::repo::person_merge::RESTORE_LOCK)
            .execute(&mut *held)
            .await
            .unwrap();
        let at = std::time::Instant::now();
        let merged = merged(&pool, "alice", ada.id, abe.id).await;
        let took = at.elapsed();
        held.rollback().await.unwrap();
        assert!(
            matches!(merged, Err(EmberTroveError::AlreadyExists(_))),
            "{:?}",
            merged.map(|p| p.id)
        );
        assert!(
            took > std::time::Duration::from_secs(4) && took < std::time::Duration::from_secs(8),
            "one wait of five seconds, not two: {took:?}"
        );
    }

    /// A merge thrown at saves by the owner and by a co-editor, a note's
    /// save, memberships put on and taken off, a person's save and a
    /// node's delete, round after round, a few milliseconds apart at
    /// random (from the fourth review of #364, which ran 450 rounds).
    /// Nobody but the merge may fail; nobody may wait as long as a
    /// deadlock takes to end; and afterwards every text's rows are
    /// exactly the people it mentions.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_among_everything_else_ends_nobody_and_loses_no_row(pool: PgPool) {
        use std::time::{Duration, Instant};
        let people = PgPersonRepo::new(pool.clone());
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut problems: Vec<String> = Vec::new();
        let mut tally: std::collections::BTreeMap<String, u32> = Default::default();
        let rounds = 40;
        for round in 0..rounds {
            let kept = someone(&pool, "alice", &format!("K{round}")).await;
            let gone = someone(&pool, "alice", &format!("G{round}")).await;
            let bo = someone(&pool, "bob", &format!("B{round}")).await;
            let (tk, tg, tb) = (token(&kept), token(&gone), token(&bo));
            // Alice's node, Bob edits it too.
            let mine = a_node(&pool, "alice", &format!("Mine {round}")).await;
            share(&pool, mine, "alice", "bob").await;
            save_body(&pool, mine, "alice", &format!("{tk} {tg}"))
                .await
                .expect("save");
            // Bob's node, Alice edits it and mentions the one who goes.
            let theirs = a_node(&pool, "bob", &format!("Theirs {round}")).await;
            share(&pool, theirs, "bob", "alice").await;
            save_body(&pool, theirs, "alice", &format!("see {tg}"))
                .await
                .expect("save");
            save_body(&pool, theirs, "bob", &format!("see {tg} {tb}"))
                .await
                .expect("save");
            let note = a_note(&pool, mine, "alice", &format!("call {tg}")).await;
            let member = people
                .add_membership(mine, gone.id, Some("Lead"), None)
                .await
                .expect("member");

            let variants = [
                tk.clone(),
                tg.clone(),
                String::new(),
                format!("{tk} {tg} again"),
                format!("{tg} {tk}"),
            ];
            let mine_text = variants[next(5) as usize].clone();
            let theirs_text = if next(2) == 0 {
                format!("see {tg} {tb}, noted")
            } else {
                format!("only {tb}")
            };
            let note_text = [
                format!("call {tk}"),
                format!("call {tg} now"),
                "nobody".into(),
            ][next(3) as usize]
                .clone();
            let delete_theirs = next(6) == 0;
            let mut d = || Duration::from_micros(next(4000));
            let (d0, d1, d2, d3, d4, d5, d6, d7) = (d(), d(), d(), d(), d(), d(), d(), d());

            type Outcome = (&'static str, Result<(), EmberTroveError>, Duration);
            async fn timed<T>(
                what: &'static str,
                wait: Duration,
                f: impl std::future::Future<Output = Result<T, EmberTroveError>>,
            ) -> Outcome {
                tokio::time::sleep(wait).await;
                let at = Instant::now();
                let r = f.await.map(|_| ());
                (what, r, at.elapsed())
            }
            // Two rounds in three, nothing changes what the plan is made of.
            let quiet = round % 3 != 0;
            let plan = people
                .merge_plan("alice", kept.id, gone.id)
                .await
                .expect("plan")
                .token;
            let p = pool.clone();
            let merging = tokio::spawn(timed("merge", d0, async move {
                PgPersonRepo::new(p)
                    .merge("alice", kept.id, gone.id, &plan)
                    .await
            }));
            let (p, t) = (pool.clone(), mine_text.clone());
            let a = tokio::spawn(timed("alice saves hers", d1, async move {
                save_body(&p, mine, "alice", &t).await
            }));
            let (p, t) = (pool.clone(), theirs_text.clone());
            let b = tokio::spawn(timed("bob saves his", d2, async move {
                save_body(&p, theirs, "bob", &t).await
            }));
            let (p, t) = (pool.clone(), note_text.clone());
            let c = tokio::spawn(timed("alice's note", d3, async move {
                PgNoteRepo::new(p)
                    .update(
                        note,
                        note_actor("alice"),
                        UpdateNoteRequest {
                            body: t,
                            color: "default".to_string(),
                        },
                    )
                    .await
            }));
            let p = pool.clone();
            let e = tokio::spawn(timed("membership off", d4, async move {
                if quiet {
                    return Ok(());
                }
                PgPersonRepo::new(p).remove_membership(mine, member).await
            }));
            let p = pool.clone();
            let f = tokio::spawn(timed("membership on", d5, async move {
                if quiet {
                    return Ok(());
                }
                PgPersonRepo::new(p)
                    .add_membership(theirs, kept.id, Some("Guest"), None)
                    .await
                    .map(|_| ())
            }));
            let p = pool.clone();
            let g = tokio::spawn(timed("person save", d6, async move {
                if quiet {
                    return Ok(());
                }
                PgPersonRepo::new(p)
                    .update(
                        "alice",
                        kept.id,
                        &person(&format!("K{round} again"), None),
                        None,
                    )
                    .await
                    .map(|_| ())
            }));
            let p = pool.clone();
            let h = tokio::spawn(timed("bob deletes his", d7, async move {
                if delete_theirs {
                    PgNodeRepo::new(p).delete(theirs).await
                } else {
                    Ok(())
                }
            }));

            // Alice adds the kept person beside the one who goes, on
            // Bob's node: a row the merge's move could land on.
            let (p, t) = (pool.clone(), format!("see {tg} {tk} {tb}"));
            let adds = round % 2 == 0;
            let i = tokio::spawn(timed("alice adds to his", d1 / 2 + d2 / 2, async move {
                if !adds {
                    return Ok(());
                }
                save_body(&p, theirs, "alice", &t).await.map(|_| ())
            }));

            let mut merged_ok = false;
            for task in [merging, a, b, c, e, f, g, h, i] {
                let (what, r, took) = tokio::time::timeout(Duration::from_secs(30), task)
                    .await
                    .expect("hangs")
                    .expect("join");
                let kind = match &r {
                    Ok(()) => "ok".to_string(),
                    Err(EmberTroveError::Internal(m)) => format!("INTERNAL {m}"),
                    Err(other) => format!("{other:?}").chars().take(14).collect(),
                };
                *tally.entry(format!("{what}: {kind}")).or_default() += 1;
                if what == "merge" {
                    merged_ok = r.is_ok();
                }
                let fine = match (what, &r) {
                    (_, Ok(())) => true,
                    (
                        "merge",
                        Err(
                            EmberTroveError::PreconditionFailed(_)
                            | EmberTroveError::AlreadyExists(_),
                        ),
                    ) => true,
                    ("bob saves his" | "alice adds to his", Err(EmberTroveError::NotFound(_))) => {
                        delete_theirs
                    }
                    ("membership off", Err(EmberTroveError::NotFound(_))) => true,
                    (
                        "membership on",
                        Err(EmberTroveError::AlreadyExists(_) | EmberTroveError::Internal(_)),
                    ) => {
                        // A node deleted under it fails the foreign key:
                        // older than the merge, not judged here.
                        delete_theirs || matches!(r, Err(EmberTroveError::AlreadyExists(_)))
                    }
                    ("person save", Err(EmberTroveError::PreconditionFailed(_))) => true,
                    _ => false,
                };
                if !fine {
                    problems.push(format!("round {round}: {what}: {r:?} after {took:?}"));
                }
                if what != "merge" && took > Duration::from_secs(2) {
                    problems.push(format!("round {round}: {what} took {took:?}"));
                }
            }

            // The rows fit the texts.
            let resolve = |text: &str| -> Vec<PersonId> {
                let mut out: Vec<PersonId> = common::mention::mentioned_ids(text)
                    .into_iter()
                    .map(|id| {
                        if merged_ok && id == gone.id {
                            kept.id
                        } else {
                            id
                        }
                    })
                    .collect();
                out.sort();
                out.dedup();
                out
            };
            let rows = sorted(body_rows(&pool, mine).await);
            if rows != resolve(&mine_text) {
                problems.push(format!(
                    "round {round}: alice's node holds {mine_text:?} (merged: {merged_ok}; kept \
                     {}, gone {}), rows {rows:?}",
                    kept.id, gone.id
                ));
            }
            let theirs_there: bool = scalar(
                &pool,
                &format!("SELECT count(*) FROM nodes WHERE id = '{}'", theirs.0),
            )
            .await
                == 1;
            if theirs_there {
                let text: Option<String> =
                    sqlx::query_scalar("SELECT body FROM nodes WHERE id = $1")
                        .bind(theirs.0)
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                let text = text.unwrap_or_default();
                let rows = sorted(body_rows(&pool, theirs).await);
                if rows != resolve(&text) {
                    problems.push(format!(
                        "round {round}: bob's node holds {text:?} (merged: {merged_ok}; kept {}, \
                         gone {}, bo {}), rows {rows:?}",
                        kept.id, gone.id, bo.id
                    ));
                }
            }
            let rows = sorted(note_rows(&pool, note).await);
            if rows != resolve(&note_text) {
                problems.push(format!(
                    "round {round}: the note holds {note_text:?} (merged: {merged_ok}; kept {}, \
                     gone {}), rows {rows:?}",
                    kept.id, gone.id
                ));
            }
        }
        assert!(
            problems.is_empty(),
            "{} problems:\n{}\n{tally:#?}",
            problems.len(),
            problems.join("\n")
        );
    }

    /// A node is deleted while a merge is held up on other nodes' body
    /// rows: neither is ended. (The merge holds every body row of its two
    /// people before it moves one, so the delete either has its row
    /// first or waits for the whole merge. Where the two do hold what the
    /// other waits for, see `a_delete_meets_a_merge`.)
    #[sqlx::test(migrations = "../migrations")]
    async fn a_node_delete_and_a_merge_do_not_end_each_other(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        // Other nodes whose bodies mention Abe, made first: the merge's
        // update of `node_mentions` meets one of these rows before the
        // doomed node's.
        let mut others = Vec::new();
        for n in 0..12 {
            let other = a_node(&pool, "alice", &format!("Other {n}")).await;
            save_body(&pool, other, "alice", &token(&abe))
                .await
                .expect("save");
            others.push(other.0);
        }
        // The doomed node mentions Abe in its body and in a note.
        let doomed = a_node(&pool, "alice", "Doomed").await;
        save_body(&pool, doomed, "alice", &token(&abe))
            .await
            .expect("save");
        a_note(&pool, doomed, "alice", &format!("call {}", token(&abe))).await;
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");

        // Hold the other nodes' rows: the merge waits here.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_mentions WHERE node_id = ANY($1) FOR UPDATE")
            .bind(&others)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    ada.id,
                    abe.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the merge is not waiting");
        // The delete takes the doomed node's body row, then (new order)
        // waits for its note's row. With the old order it does not wait.
        let deleting = {
            let pool = pool.clone();
            tokio::spawn(async move { PgNodeRepo::new(pool).delete(doomed).await })
        };
        for _ in 0..200 {
            if deleting.is_finished() || lock_waiters(&pool, 2).await == 2 {
                break;
            }
        }
        let delete_waited = !deleting.is_finished();
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let deleted = deleting.await.expect("join");
        let merged = merging.await.expect("join");
        assert!(
            deleted.is_ok() && merged.is_ok(),
            "delete: {deleted:?}\nmerge: {:?}",
            merged.as_ref().map(|p| p.id)
        );
        assert!(
            released.elapsed() < std::time::Duration::from_millis(900),
            "the two waited on each other until a deadlock was found: {:?} \
             (the delete waited on the merge: {delete_waited})",
            released.elapsed()
        );
    }

    /// "A save that meets a merge waits for it, and decides
    /// afterwards" does not hold for a copy: `copy_body_rows_on` is one
    /// statement, asked once. It waits for the merge on the person who
    /// goes, finds them gone, and its own view of the rows and aliases
    /// is from before the merge.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_copy_made_during_a_merge_keeps_the_mention(pool: PgPool) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Plan").await;
        let body = format!("met {}", token(&abe));
        save_body(&pool, node, "alice", &body).await.expect("save");
        // Something for the merge to wait on once it holds both people.
        let membership = people
            .add_membership(node, abe.id, Some("Lead"), None)
            .await
            .expect("member");
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_people WHERE id = $1 FOR UPDATE")
            .bind(membership.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    ada.id,
                    abe.id,
                    &token,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the merge is not waiting");
        let copying = {
            let (pool, body) = (pool.clone(), body.clone());
            tokio::spawn(async move {
                PgNodeRepo::new(pool)
                    .duplicate(
                        "alice",
                        CreateNodeRequest {
                            body: Some(body),
                            ..node_req("Plan (copy)")
                        },
                        node,
                    )
                    .await
            })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the copy is not waiting");
        held.commit().await.unwrap();
        merging.await.expect("join").expect("the merge");
        let copy = copying.await.expect("join").expect("the copy").id;

        assert_eq!(body_rows(&pool, node).await, [ada.id], "the original");
        assert_eq!(
            body_rows(&pool, copy).await,
            [ada.id],
            "the copy holds {body:?}, a mention its owner made, and has no row for it"
        );
    }

    // ── From the third review of #364: where no order fits, the merge gives way ──

    /// The purge now takes its people `FOR UPDATE` (table lock:
    /// ROW SHARE) long before its `DELETE FROM people` (ROW EXCLUSIVE).
    /// A restore's `LOCK TABLE people IN SHARE ROW EXCLUSIVE MODE` fits
    /// between the two, exactly as it did for `PersonRepo::update`: the
    /// purge holds the rows the restore's delete needs and waits for the
    /// table the restore holds. An account with no node of its own (a
    /// co-editor with contacts) is enough; with a node, the two meet on
    /// `nodes` first and queue.
    ///
    /// The pause is a lock on `captures`, which both reach after the
    /// locks in question and which holds no row of anyone here.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_purge_and_a_restore_do_not_end_each_other_over_the_people_table(pool: PgPool) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        someone(&pool, "alice", "Ada").await;
        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let archive = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);

        let mut held = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE captures IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *held)
            .await
            .unwrap();
        // The purge: its people are locked, and it stops at its captures.
        let purging = {
            let pool = pool.clone();
            tokio::spawn(async move { PgAccountRepo::new(pool).purge("alice", None).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the purge is not waiting");
        // The restore: it has the table lock on people, and stops at the
        // captures too.
        let restoring = {
            let pool = pool.clone();
            tokio::spawn(async move {
                let mut tx = pool.begin().await.expect("tx");
                let done = crate::backup::restore_into(&mut tx, &archive)
                    .await
                    .map_err(|e| format!("{e:?}"));
                tx.rollback().await.expect("rollback");
                done
            })
        };
        assert_eq!(
            lock_waiters(&pool, 2).await,
            2,
            "the restore is not waiting"
        );
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let purged = tokio::time::timeout(limit, purging)
            .await
            .expect("the purge hangs")
            .expect("join");
        let restored = tokio::time::timeout(limit, restoring)
            .await
            .expect("the restore hangs")
            .expect("join");
        assert!(
            purged.is_ok() && restored.is_ok(),
            "purge: {:?}\nrestore: {restored:?}",
            purged.as_ref().map(|c| c.people)
        );
        assert!(
            released.elapsed() < std::time::Duration::from_millis(900),
            "the two waited on each other until a deadlock was found: {:?}",
            released.elapsed()
        );
    }

    /// The same early lock puts people BEFORE notes, tasks and
    /// captures in the purge. A restore deletes the nodes (and so every
    /// note and task) first and the people last. Before c922a8f the
    /// purge went notes, captures, people as well. Now: the restore has
    /// deleted Alice's note on Bob's node and waits for her person; the
    /// purge holds her person and waits for her note.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_purge_and_a_restore_do_not_end_each_other_over_a_note(pool: PgPool) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        // Alice owns no node. She has a contact, and a note on Bob's node.
        someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "bob", "Bob's").await;
        share(&pool, node, "bob", "alice").await;
        a_note(&pool, node, "alice", "a word").await;
        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let archive = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);

        // The restore has deleted the nodes (and Alice's note with them)
        // and stops just before it deletes the people.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE captures IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *held)
            .await
            .unwrap();
        let restoring = {
            let pool = pool.clone();
            tokio::spawn(async move {
                let mut tx = pool.begin().await.expect("tx");
                let done = crate::backup::restore_into(&mut tx, &archive)
                    .await
                    .map_err(|e| format!("{e:?}"));
                tx.rollback().await.expect("rollback");
                done
            })
        };
        assert_eq!(
            lock_waiters(&pool, 1).await,
            1,
            "the restore is not waiting"
        );
        // The purge locks Alice's person, then waits for her note.
        let purging = {
            let pool = pool.clone();
            tokio::spawn(async move { PgAccountRepo::new(pool).purge("alice", None).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the purge is not waiting");
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let restored = tokio::time::timeout(limit, restoring)
            .await
            .expect("the restore hangs")
            .expect("join");
        let purged = tokio::time::timeout(limit, purging)
            .await
            .expect("the purge hangs")
            .expect("join");
        assert!(
            purged.is_ok() && restored.is_ok(),
            "purge: {:?}\nrestore: {restored:?}",
            purged.as_ref().map(|c| c.people)
        );
        assert!(
            released.elapsed() < std::time::Duration::from_millis(900),
            "the two waited on each other until a deadlock was found: {:?}",
            released.elapsed()
        );
    }

    /// The same inversion against the purged account's own last
    /// request: a note's save holds the note and then its author's
    /// people; the purge now holds the people and then deletes the
    /// notes. (A capture made into a note or a node goes capture, then
    /// people, the same way.)
    #[sqlx::test(migrations = "../migrations")]
    async fn a_purge_and_the_accounts_own_note_save_do_not_end_each_other(pool: PgPool) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        let ada = someone(&pool, "alice", "Ada").await;
        let node = a_node(&pool, "bob", "Bob's").await;
        share(&pool, node, "bob", "alice").await;
        let note = a_note(&pool, node, "alice", "a word").await;

        // The purge has Alice's people and stops at its count of files.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE attachments IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *held)
            .await
            .unwrap();
        let purging = {
            let pool = pool.clone();
            tokio::spawn(async move { PgAccountRepo::new(pool).purge("alice", None).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the purge is not waiting");
        // Alice's save of her note, sent before she was suspended: it
        // has the note and waits for Ada.
        let saving = {
            let (pool, body) = (pool.clone(), format!("call {}", token(&ada)));
            tokio::spawn(async move {
                PgNoteRepo::new(pool)
                    .update(
                        note,
                        note_actor("alice"),
                        UpdateNoteRequest {
                            body,
                            color: "default".to_string(),
                        },
                    )
                    .await
            })
        };
        // (With the people locked where they are deleted, the save does
        // not wait here.)
        for _ in 0..200 {
            if saving.is_finished() || lock_waiters(&pool, 2).await == 2 {
                break;
            }
        }
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let purged = tokio::time::timeout(limit, purging)
            .await
            .expect("the purge hangs")
            .expect("join");
        let saved = tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join");
        assert!(
            purged.is_ok() && saved.is_ok(),
            "purge: {:?}\nsave: {:?}",
            purged.as_ref().map(|c| c.people),
            saved.as_ref().map(|n| n.id)
        );
        assert!(
            released.elapsed() < std::time::Duration::from_millis(900),
            "the two waited on each other until a deadlock was found: {:?}",
            released.elapsed()
        );
    }

    /// The order in which a node's delete reaches `node_mentions` and
    /// `node_people`, as this database has it: the names of the two
    /// cascade triggers on `nodes`, compared as text.
    async fn mentions_cascade_before_memberships(pool: &PgPool) -> bool {
        scalar(
            pool,
            "SELECT count(*) FROM pg_trigger m, pg_trigger p \
             WHERE m.tgrelid = 'nodes'::regclass AND p.tgrelid = 'nodes'::regclass \
               AND m.tgtype & 8 = 8 AND p.tgtype & 8 = 8 \
               AND m.tgconstraint = (SELECT oid FROM pg_constraint \
                                     WHERE conname = 'node_mentions_node_id_fkey') \
               AND p.tgconstraint = (SELECT oid FROM pg_constraint \
                                     WHERE conname = 'node_people_node_id_fkey') \
               AND m.tgname < p.tgname",
        )
        .await
            == 1
    }

    /// A node that mentions Abe and has him as a member is deleted while
    /// Abe is merged into Ada. `flipped`: the cascade from `nodes` to
    /// `node_people` is made again, so its trigger has the later name and
    /// the delete reaches `node_mentions` first. That is the order a
    /// database has after `pg_dump | psql` (foreign keys are made again
    /// in name order: `node_mentions_…` before `node_people_…`), and the
    /// order one has when the OID counter gained a digit between
    /// migrations 037 and 057 (the names are compared as text).
    #[allow(clippy::expect_used, clippy::unwrap_used)]
    async fn a_delete_meets_a_merge(
        pool: &PgPool,
        flipped: bool,
    ) -> (
        Result<(), EmberTroveError>,
        Result<Person, EmberTroveError>,
        std::time::Duration,
    ) {
        let people = PgPersonRepo::new(pool.clone());
        let ada = someone(pool, "alice", "Ada").await;
        let abe = someone(pool, "alice", "Abe").await;
        // The pause is the one of
        // `a_node_delete_and_a_merge_do_not_end_each_other`: other nodes
        // whose bodies mention Abe, made first, so the merge's update of
        // `node_mentions` meets their rows before the doomed node's.
        let mut others = Vec::new();
        for n in 0..12 {
            let other = a_node(pool, "alice", &format!("Other {n}")).await;
            save_body(pool, other, "alice", &token(&abe))
                .await
                .expect("save");
            others.push(other.0);
        }
        let doomed = a_node(pool, "alice", "Doomed").await;
        save_body(pool, doomed, "alice", &token(&abe))
            .await
            .expect("save");
        people
            .add_membership(doomed, abe.id, Some("Lead"), None)
            .await
            .expect("member");
        if flipped {
            sqlx::query(
                "ALTER TABLE node_people \
                 DROP CONSTRAINT node_people_node_id_fkey, \
                 ADD CONSTRAINT node_people_node_id_fkey \
                     FOREIGN KEY (node_id) REFERENCES nodes(id) ON DELETE CASCADE",
            )
            .execute(pool)
            .await
            .expect("alter");
        }
        assert_eq!(mentions_cascade_before_memberships(pool).await, flipped);
        let plan = people
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan");

        // The merge holds Abe's membership and stops in its update of
        // `node_mentions`, at the other nodes' rows.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_mentions WHERE node_id = ANY($1) FOR UPDATE")
            .bind(&others)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token) = (pool.clone(), plan.token.clone());
            tokio::spawn(async move {
                PgPersonRepo::new(pool)
                    .merge("alice", ada.id, abe.id, &token)
                    .await
            })
        };
        assert_eq!(lock_waiters(pool, 1).await, 1, "the merge is not waiting");
        // The delete waits for the membership the merge holds. Flipped,
        // it has deleted the doomed node's body row by then.
        let deleting = {
            let pool = pool.clone();
            tokio::spawn(async move { PgNodeRepo::new(pool).delete(doomed).await })
        };
        assert_eq!(lock_waiters(pool, 2).await, 2, "the delete is not waiting");
        held.commit().await.unwrap();
        let released = std::time::Instant::now();
        let limit = std::time::Duration::from_secs(20);
        let deleted = tokio::time::timeout(limit, deleting)
            .await
            .expect("the delete hangs")
            .expect("join");
        // Timed to the end of the delete: the merge's own second go
        // comes after.
        let took = released.elapsed();
        let merged = tokio::time::timeout(limit, merging)
            .await
            .expect("the merge hangs")
            .expect("join");
        (deleted, merged, took)
    }

    /// What a merge may answer when it met something head on: carried
    /// out, or (having given way) "the plan changed" or "try again".
    /// Never a failure of the database's.
    fn gave_way_or_went_through(merged: &Result<Person, EmberTroveError>) -> bool {
        matches!(
            merged,
            Ok(_) | Err(EmberTroveError::PreconditionFailed(_) | EmberTroveError::AlreadyExists(_))
        )
    }

    /// A pool on the same database whose sessions look for a deadlock
    /// after four seconds, not one. A merge on it gives way after 1.6
    /// (`person_merge::YIELDS` is a share of that time).
    ///
    /// For the tests that stop a merge on a row and then let it meet a
    /// delete or a save head on. At the usual one second the merge has
    /// 0.4 s, twice, before it answers "try again" and leaves; on a
    /// busy machine the test's own pause used that up, and the meeting
    /// never happened (2 runs in 14, in the fourth review of #364).
    ///
    /// Four seconds and not more: a merge that stopped giving way would
    /// still stop waiting after the five seconds it gives its keys, and
    /// with a later look for deadlocks than that, these tests passed with
    /// the giving way taken out (found by the fifth review).
    ///
    /// Close it before the test ends: the harness drops the database.
    #[allow(clippy::expect_used)]
    async fn slow_to_look_for_deadlocks(pool: &PgPool) -> PgPool {
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(8)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    sqlx::query("SET deadlock_timeout = '4s'")
                        .execute(&mut *conn)
                        .await?;
                    Ok(())
                })
            })
            .connect_with((*pool.connect_options()).clone())
            .await
            .expect("a second pool")
    }

    /// On [`slow_to_look_for_deadlocks`]: less than the time the database
    /// takes to look for a deadlock, so nobody was ended by one.
    const NO_DEADLOCK: std::time::Duration = std::time::Duration::from_millis(3600);

    /// The control for the next test: as the migrations make it.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_delete_of_a_node_with_a_member_and_a_merge_as_migrated(pool: PgPool) {
        let slow = slow_to_look_for_deadlocks(&pool).await;
        let (deleted, merged, took) = a_delete_meets_a_merge(&slow, false).await;
        slow.close().await;
        assert!(
            deleted.is_ok() && gave_way_or_went_through(&merged) && took < NO_DEADLOCK,
            "delete: {deleted:?}\nmerge: {:?}\nafter {took:?}",
            merged.as_ref().map(|p| p.id)
        );
    }

    /// "A body's rows first, then a note's: the order a node's
    /// delete reaches them" holds for memberships and body rows only
    /// while `RI_ConstraintTrigger_a_<oid of node_people's>` sorts
    /// before `…_<oid of node_mentions'>` as text.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_delete_of_a_node_with_a_member_and_a_merge_after_a_dump_and_load(pool: PgPool) {
        let slow = slow_to_look_for_deadlocks(&pool).await;
        let (deleted, merged, took) = a_delete_meets_a_merge(&slow, true).await;
        slow.close().await;
        assert!(
            deleted.is_ok() && gave_way_or_went_through(&merged) && took < NO_DEADLOCK,
            "delete: {deleted:?}\nmerge: {:?}\nafter {took:?}",
            merged.as_ref().map(|p| p.id)
        );
    }

    /// A save reads the alias table before it waits for a person. One
    /// that waited for a merge takes the kept person only afterwards, in
    /// `make_shared_rows`' second pass, while it holds others. A second
    /// merge, of the kept person with one of those, then has the kept
    /// person and waits for the other: it gives way, the save is not
    /// ended, and its second go is carried out.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_that_waited_for_one_merge_is_not_ended_by_the_next(pool: PgPool) {
        let harness = pool;
        let pool = slow_to_look_for_deadlocks(&harness).await;
        // A save's scan meets an account's people in the order of their
        // names (the index on owner and name): `kept`, `other`, `slow`,
        // `gone`. The second merge takes its two in id order: `kept`
        // first.
        let kept = someone(&pool, "alice", "A kept").await;
        let mut other = someone(&pool, "alice", "B other").await;
        while other.id < kept.id {
            other = someone(&pool, "alice", "B other").await;
        }
        let slow = someone(&pool, "alice", "C slow").await;
        let gone = someone(&pool, "alice", "D gone").await;
        let (kept, other, slow, gone) = (&kept, &other, &slow, &gone);
        let node = a_node(&pool, "alice", "Minutes").await;

        // Something holds `slow` for a moment: the save's hold has
        // `other` and waits there, its statement begun before any merge.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = $1 FOR UPDATE")
            .bind(slow.id.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let saving = {
            let text = format!("{} {} {}", token(gone), token(other), token(slow));
            let pool = pool.clone();
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the save is not waiting");
        // The first merge, start to end: `gone` into `kept`.
        merged(&harness, "alice", kept.id, gone.id)
            .await
            .expect("the first merge");
        // The second: `kept` with `other`. It has `kept` (the lower id)
        // and waits for `other`, which the save holds.
        let merging = {
            let (pool, kept, other) = (pool.clone(), kept.id, other.id);
            tokio::spawn(async move { merged(&pool, "alice", other, kept).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the merge is not waiting");
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let saved = tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join");
        let took = released.elapsed();
        let merged = tokio::time::timeout(limit, merging)
            .await
            .expect("the merge hangs")
            .expect("join");
        pool.close().await;
        // The save changed nothing the plan was made from, so the merge's
        // second go, after it gave way, is carried out.
        assert!(
            saved.is_ok() && merged.is_ok() && took < NO_DEADLOCK,
            "save: {:?}\nmerge: {:?}\nafter {took:?}",
            saved.as_ref().map(|n| n.id),
            merged.as_ref().map(|p| p.id)
        );
    }

    /// Both people are members of one
    /// node, the case a merge joins. The merge locks their memberships
    /// in the order of the memberships' ids; the node's delete takes
    /// them as its scan meets them.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_delete_of_a_node_both_are_members_of_and_their_merge(pool: PgPool) {
        let harness = pool;
        let pool = slow_to_look_for_deadlocks(&harness).await;
        let people = PgPersonRepo::new(pool.clone());
        let nodes = PgNodeRepo::new(pool.clone());
        let mut two = [
            someone(&pool, "alice", "Ada").await,
            someone(&pool, "alice", "Abe").await,
        ];
        two.sort_by_key(|p| p.id);
        // The membership the delete meets first (made first, of the
        // lower person id) must be the one the merge locks second.
        let (doomed, second_locked) = loop {
            let node = a_node(&pool, "alice", &format!("Doomed {}", Uuid::new_v4())).await;
            let met_first = people
                .add_membership(node, two[0].id, Some("Lead"), None)
                .await
                .expect("member");
            let met_second = people
                .add_membership(node, two[1].id, Some("Chair"), None)
                .await
                .expect("member");
            if met_first.0 > met_second.0 {
                break (node, met_second);
            }
            nodes.delete(node).await.expect("tidy");
        };
        let plan = people
            .merge_plan("alice", two[0].id, two[1].id)
            .await
            .expect("plan");

        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_people WHERE id = $1 FOR UPDATE")
            .bind(second_locked.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, token, kept, gone) =
                (pool.clone(), plan.token.clone(), two[0].id, two[1].id);
            tokio::spawn(async move {
                PgPersonRepo::new(pool)
                    .merge("alice", kept, gone, &token)
                    .await
            })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the merge is not waiting");
        let deleting = {
            let pool = pool.clone();
            tokio::spawn(async move { PgNodeRepo::new(pool).delete(doomed).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the delete is not waiting");
        held.commit().await.unwrap();
        let released = std::time::Instant::now();

        let limit = std::time::Duration::from_secs(20);
        let deleted = tokio::time::timeout(limit, deleting)
            .await
            .expect("the delete hangs")
            .expect("join");
        let took = released.elapsed();
        let merged = tokio::time::timeout(limit, merging)
            .await
            .expect("the merge hangs")
            .expect("join");
        drop((people, nodes));
        pool.close().await;
        assert!(
            deleted.is_ok() && gave_way_or_went_through(&merged) && took < NO_DEADLOCK,
            "delete: {deleted:?}\nmerge: {:?}\nafter {took:?}",
            merged.as_ref().map(|p| p.id)
        );
    }

    // ── From the fifth review of #364: a save's locks are main's, only sooner ──

    /// The four tests below: a save by a co-editor beside the purge of
    /// the account whose people his node mentions. A save holds the rows
    /// it deletes in the order the delete takes them, and makes its rows
    /// in the order its scan meets the people: as on `main`. With either
    /// in id order instead (as two commits of #364 had it), the two that
    /// take out both rows deadlocked.
    ///
    /// Bob's node mentions two of Alice's people, their rows made by two
    /// saves so that the table holds `first`'s row before `last`'s.
    /// Alice's purge has deleted `first`'s row and is stopped at
    /// `middle`'s on another node. Bob then saves `after`.
    /// How the two rows on Bob's node came to lie in the table.
    #[derive(Clone, Copy)]
    enum RowsMade {
        /// By one save.
        Together,
        /// By two: the row of the person the purge meets first lies first.
        FirstThenLast,
        /// By two, the other way round.
        LastThenFirst,
    }

    #[allow(clippy::expect_used, clippy::unwrap_used)]
    async fn bob_saves_while_alice_is_purged(
        pool: &PgPool,
        keep_first: bool,
        keep_last: bool,
        made: RowsMade,
    ) -> (
        Result<Node, EmberTroveError>,
        Result<(), EmberTroveError>,
        std::time::Duration,
        bool,
    ) {
        use crate::repo::account::{AccountRepo, PgAccountRepo};
        let first = someone(pool, "alice", "A first").await;
        let middle = someone(pool, "alice", "B middle").await;
        let mut last = someone(pool, "alice", "C last").await;
        while last.id > first.id {
            last = someone(pool, "alice", "C last").await;
        }
        let node = a_node(pool, "bob", "Bob's").await;
        share(pool, node, "bob", "alice").await;
        let alone = match made {
            RowsMade::Together => None,
            RowsMade::FirstThenLast => Some(&first),
            RowsMade::LastThenFirst => Some(&last),
        };
        if let Some(alone) = alone {
            save_body(pool, node, "alice", &token(alone))
                .await
                .expect("save");
        }
        save_body(
            pool,
            node,
            "alice",
            &format!("{} and {}", token(&first), token(&last)),
        )
        .await
        .expect("save");
        assert_eq!(body_rows(pool, node).await.len(), 2);
        let aside = a_node(pool, "bob", "Bob's other").await;
        share(pool, aside, "bob", "alice").await;
        save_body(pool, aside, "alice", &token(&middle))
            .await
            .expect("save");

        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM node_mentions WHERE node_id = $1 FOR UPDATE")
            .bind(aside.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let purging = {
            let pool = pool.clone();
            tokio::spawn(async move {
                PgAccountRepo::new(pool)
                    .purge("alice", None)
                    .await
                    .map(|_| ())
            })
        };
        assert_eq!(lock_waiters(pool, 1).await, 1, "the purge is not waiting");
        let mut text = String::from("noted");
        if keep_first {
            text.push_str(&format!(" {}", token(&first)));
        }
        if keep_last {
            text.push_str(&format!(" {}", token(&last)));
        }
        let saving = {
            let pool = pool.clone();
            tokio::spawn(async move { save_body(&pool, node, "bob", &text).await })
        };
        for _ in 0..200 {
            if saving.is_finished() || lock_waiters(pool, 2).await == 2 {
                break;
            }
        }
        let save_waited = !saving.is_finished();
        held.commit().await.unwrap();
        let released = std::time::Instant::now();
        let limit = std::time::Duration::from_secs(20);
        let saved = tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join");
        let purged = tokio::time::timeout(limit, purging)
            .await
            .expect("the purge hangs")
            .expect("join");
        (saved, purged, released.elapsed(), save_waited)
    }

    fn neither_was_ended(
        what: &str,
        (saved, purged, took, waited): (
            Result<Node, EmberTroveError>,
            Result<(), EmberTroveError>,
            std::time::Duration,
            bool,
        ),
    ) {
        assert!(
            saved.is_ok() && purged.is_ok() && took < std::time::Duration::from_millis(900),
            "{what}: save {:?}\npurge {purged:?}\nafter {took:?} (save waited: {waited})",
            saved.as_ref().map(|n| n.id)
        );
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_beside_a_purge_that_takes_out_the_row_the_purge_has(pool: PgPool) {
        neither_was_ended(
            "takes out first",
            bob_saves_while_alice_is_purged(&pool, false, true, RowsMade::FirstThenLast).await,
        );
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_beside_a_purge_that_takes_out_the_row_the_purge_has_not(pool: PgPool) {
        neither_was_ended(
            "takes out last",
            bob_saves_while_alice_is_purged(&pool, true, false, RowsMade::FirstThenLast).await,
        );
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_beside_a_purge_that_takes_out_both_rows_made_by_two_saves(pool: PgPool) {
        neither_was_ended(
            "takes out both (two saves)",
            bob_saves_while_alice_is_purged(&pool, false, false, RowsMade::FirstThenLast).await,
        );
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_beside_a_purge_that_takes_out_both_rows_made_by_one_save(pool: PgPool) {
        neither_was_ended(
            "takes out both (one save)",
            bob_saves_while_alice_is_purged(&pool, false, false, RowsMade::Together).await,
        );
    }

    /// A save that takes nothing out holds no row at all, however the
    /// rows lie. Holding every row of the node (as one commit of #364
    /// did), it took the row the purge had not reached yet and waited
    /// for the one the purge had: with the rows this way round, that is
    /// a deadlock. (The other purge tests lay the rows the other way,
    /// where a wide hold only waits.)
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_beside_a_purge_that_takes_out_nothing_holds_no_row(pool: PgPool) {
        let (saved, purged, took, waited) =
            bob_saves_while_alice_is_purged(&pool, true, true, RowsMade::LastThenFirst).await;
        assert!(!waited, "a save that deletes no row waited for one");
        neither_was_ended("takes out nothing", (saved, purged, took, waited));
    }

    /// After "try again" from the wait for a restore, the connection
    /// the merge used carries nothing of it.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_answered_try_again_leaves_its_connection_clean(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let plan = PgPersonRepo::new(pool.clone())
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan")
            .token;
        let mut held = pool.begin().await.unwrap();
        sqlx::query(crate::repo::person_merge::RESTORE_LOCK)
            .execute(&mut *held)
            .await
            .unwrap();
        // One connection: whatever the merge left is what is read next.
        let one = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_with((*pool.connect_options()).clone())
            .await
            .expect("pool");
        let merged = crate::repo::person_merge::merge(&one, "alice", ada.id, abe.id, &plan).await;
        assert!(
            matches!(merged, Err(EmberTroveError::AlreadyExists(_))),
            "{:?}",
            merged.map(|p| p.id)
        );
        let (timeout, in_tx, locks): (String, bool, i64) = sqlx::query_as(
            "SELECT current_setting('lock_timeout'), \
                    pg_current_xact_id_if_assigned() IS NOT NULL, \
                    (SELECT count(*) FROM pg_locks WHERE pid = pg_backend_pid() \
                       AND locktype = 'advisory')",
        )
        .fetch_one(&one)
        .await
        .unwrap();
        one.close().await;
        held.rollback().await.unwrap();
        assert_eq!((timeout.as_str(), in_tx, locks), ("0", false, 0));
        // And both people are as they were.
        assert_eq!(aliases(&pool).await, []);
    }

    /// One body, one merge stopped after it has held and moved the body
    /// rows (it waits at a note's row), one save or restored version sent
    /// meanwhile. `T` was merged into `G` earlier; now `G` goes into `K`.
    /// Returns the body rows afterwards as letters, and whether the save
    /// waited.
    #[allow(clippy::expect_used, clippy::unwrap_used)]
    async fn a_save_under_a_merge(
        pool: &PgPool,
        before: &str,
        saver: &str,
        after: &str,
        restore: bool,
    ) -> (String, bool) {
        let people = PgPersonRepo::new(pool.clone());
        let t = someone(pool, "alice", "Tee").await;
        let g = someone(pool, "alice", "Gee").await;
        let k = someone(pool, "alice", "Kay").await;
        merged(pool, "alice", g.id, t.id)
            .await
            .expect("first merge");
        let text = |letters: &str| -> String {
            letters
                .chars()
                .map(|c| match c {
                    'T' => token(&t),
                    'G' => token(&g),
                    'K' => token(&k),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let node = a_node(pool, "alice", &format!("N {}", Uuid::new_v4())).await;
        share(pool, node, "alice", "bob").await;
        save_body(pool, node, "alice", &text(before))
            .await
            .expect("save");
        let aside = a_node(pool, "alice", &format!("Aside {}", Uuid::new_v4())).await;
        let note = a_note(pool, aside, "alice", &format!("call {}", token(&g))).await;
        let plan = people
            .merge_plan("alice", k.id, g.id)
            .await
            .expect("plan")
            .token;
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM note_mentions WHERE note_id = $1 FOR UPDATE")
            .bind(note.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let merging = {
            let (pool, kept, gone) = (pool.clone(), k.id, g.id);
            tokio::spawn(async move {
                crate::repo::person_merge::merge_with(
                    &pool,
                    "alice",
                    kept,
                    gone,
                    &plan,
                    crate::repo::person_merge::WAITS,
                )
                .await
            })
        };
        assert_eq!(lock_waiters(pool, 1).await, 1, "the merge is not under way");
        let saving = {
            let (pool, body, saver) = (pool.clone(), text(after), saver.to_string());
            tokio::spawn(async move {
                if restore {
                    PgNodeRepo::new(pool)
                        .restore_body(node, body, &actor(&saver))
                        .await
                } else {
                    save_body(&pool, node, &saver, &body).await
                }
            })
        };
        for _ in 0..60 {
            if saving.is_finished() || lock_waiters(pool, 2).await >= 2 {
                break;
            }
        }
        let waited = !saving.is_finished();
        held.commit().await.unwrap();
        let limit = std::time::Duration::from_secs(25);
        tokio::time::timeout(limit, merging)
            .await
            .expect("the merge hangs")
            .expect("join")
            .expect("the merge");
        tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join")
            .expect("the save");
        let rows: String = body_rows(pool, node)
            .await
            .into_iter()
            .map(|id| {
                if id == k.id {
                    'K'
                } else if id == g.id {
                    'G'
                } else {
                    '?'
                }
            })
            .collect();
        (rows, waited)
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_body_saved_under_a_merge_has_the_rows_its_text_calls_for(pool: PgPool) {
        // (before, saver, after, restored version?, rows expected)
        let cases: &[(&str, &str, &str, bool, &str)] = &[
            ("TK", "alice", "T", false, "K"),
            ("TK", "alice", "K", false, "K"),
            ("TGK", "bob", "G", false, "K"),
            ("TGK", "bob", "T", false, "K"),
            ("TGK", "bob", "K", false, "K"),
            ("GK", "bob", "x", false, ""),
            ("GK", "alice", "x", false, ""),
            ("K", "alice", "G", true, "K"),
            ("G", "alice", "K", true, "K"),
            ("T", "alice", "TK", false, "K"),
            ("T", "alice", "K", false, "K"),
            ("K", "alice", "KG", false, "K"),
            ("K", "alice", "T", false, "K"),
            ("TK", "bob", "TKx", false, "K"),
            ("TK", "alice", "TKx", false, "K"),
            ("G", "alice", "x", false, ""),
            ("T", "bob", "x", false, ""),
            ("K", "bob", "x", false, ""),
            ("x", "alice", "G", false, "K"),
            ("x", "alice", "T", false, "K"),
            ("x", "bob", "GK", false, ""),
            ("G", "bob", "GK", false, "K"),
            ("TK", "alice", "x", true, ""),
        ];
        let mut wrong = Vec::new();
        for (before, saver, after, restore, expected) in cases {
            let (rows, waited) = a_save_under_a_merge(&pool, before, saver, after, *restore).await;
            if rows != *expected {
                wrong.push(format!(
                    "{before} -> {after} by {saver} (restore {restore}, waited {waited}): rows \
                     {rows:?}, expected {expected:?}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    // ── From the sixth review of #364 ──────────────────────────────────

    /// The merge's patience is for a statement, not for each wait in it.
    /// Two other transactions hold a key share on `hi`. The merge has
    /// `lo` and waits for `hi`: for the first of them, then anew for the
    /// second, then anew for the save, each wait shorter than its
    /// patience. The save has waited for `lo` all along. With
    /// `lock_timeout` alone the merge was still there when the save
    /// looked for a deadlock, and the save was ended.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_that_waits_three_times_in_one_statement_still_gives_way(pool: PgPool) {
        use std::time::{Duration, Instant};
        let harness = pool;
        let pool = slow_to_look_for_deadlocks(&harness).await;
        let people = PgPersonRepo::new(pool.clone());
        let hi = someone(&pool, "alice", "A hi").await;
        let mid = someone(&pool, "alice", "B mid").await;
        let mut lo = someone(&pool, "alice", "C lo").await;
        while lo.id > hi.id {
            lo = someone(&pool, "alice", "C lo").await;
        }
        let node = a_node(&pool, "alice", "Minutes").await;
        let plan = people
            .merge_plan("alice", hi.id, lo.id)
            .await
            .expect("plan");

        // Two others with a key share on `hi`, taken before the save's.
        let share_hi = "SELECT 1 FROM people WHERE id = $1 FOR KEY SHARE";
        let mut first = pool.begin().await.unwrap();
        sqlx::query(share_hi)
            .bind(hi.id.0)
            .execute(&mut *first)
            .await
            .unwrap();
        let mut second = pool.begin().await.unwrap();
        sqlx::query(share_hi)
            .bind(hi.id.0)
            .execute(&mut *second)
            .await
            .unwrap();
        // The save has `hi` and is stopped before `lo`.
        let mut held = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM people WHERE id = $1 FOR UPDATE")
            .bind(mid.id.0)
            .execute(&mut *held)
            .await
            .unwrap();
        let saving = {
            let text = format!("{} {} {}", token(&hi), token(&mid), token(&lo));
            let pool = pool.clone();
            tokio::spawn(async move { save_body(&pool, node, "alice", &text).await })
        };
        assert_eq!(lock_waiters(&pool, 1).await, 1, "the save is not waiting");
        // The merge has `lo` and waits for `hi`.
        let merging = {
            let (people, token) = (PgPersonRepo::new(pool.clone()), plan.token.clone());
            tokio::spawn(async move { people.merge("alice", hi.id, lo.id, &token).await })
        };
        assert_eq!(lock_waiters(&pool, 2).await, 2, "the merge is not waiting");
        let merge_waits = Instant::now();
        // The save goes on to `lo`, which the merge holds.
        held.commit().await.unwrap();
        let save_waits = Instant::now();
        // Each of the two others ends before the merge's patience (1.6 s
        // on this pool) for it would run out.
        tokio::time::sleep(Duration::from_millis(1350).saturating_sub(merge_waits.elapsed())).await;
        first.commit().await.unwrap();
        tokio::time::sleep(Duration::from_millis(2750).saturating_sub(merge_waits.elapsed())).await;
        second.commit().await.unwrap();

        let limit = Duration::from_secs(20);
        let saved = tokio::time::timeout(limit, saving)
            .await
            .expect("the save hangs")
            .expect("join");
        let took = save_waits.elapsed();
        let merged = tokio::time::timeout(limit, merging)
            .await
            .expect("the merge hangs")
            .expect("join");
        drop(people);
        pool.close().await;
        assert!(
            saved.is_ok() && gave_way_or_went_through(&merged) && took < NO_DEADLOCK,
            "save: {:?}\nmerge: {:?}\nthe save waited {took:?}",
            saved.as_ref().map(|n| n.id),
            merged.as_ref().map(|p| p.id)
        );
    }

    /// A merge that was carried out leaves nothing of its timeouts or
    /// its keys on the connection it used: the next request on it must
    /// not run with a merge's short patience. (The same check after "try
    /// again" cannot see this: a rollback undoes even a setting made for
    /// the whole session.)
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_carried_out_leaves_its_connection_clean(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let plan = PgPersonRepo::new(pool.clone())
            .merge_plan("alice", ada.id, abe.id)
            .await
            .expect("plan")
            .token;
        let one = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_with((*pool.connect_options()).clone())
            .await
            .expect("pool");
        crate::repo::person_merge::merge(&one, "alice", ada.id, abe.id, &plan)
            .await
            .expect("the merge");
        let (lock, statement, keys): (String, String, i64) = sqlx::query_as(
            "SELECT current_setting('lock_timeout'), current_setting('statement_timeout'), \
                    (SELECT count(*) FROM pg_locks WHERE pid = pg_backend_pid() \
                       AND locktype = 'advisory')",
        )
        .fetch_one(&one)
        .await
        .unwrap();
        one.close().await;
        assert_eq!((lock.as_str(), statement.as_str(), keys), ("0", "0", 0));
    }

    // ── Task titles (#426, slice 1) ────────────────────────────────────

    #[allow(clippy::expect_used)]
    async fn a_task(pool: &PgPool, node: NodeId, by: &str, title: &str) -> common::id::TaskId {
        PgTaskRepo::new(pool.clone())
            .create(node, by, task_req(title))
            .await
            .expect("task")
            .id
    }

    async fn retitle(
        pool: &PgPool,
        task: common::id::TaskId,
        by: &str,
        title: &str,
    ) -> Result<common::task::Task, EmberTroveError> {
        PgTaskRepo::new(pool.clone())
            .update(
                task,
                by,
                common::task::UpdateTaskRequest {
                    title: Some(title.to_string()),
                    ..Default::default()
                },
            )
            .await
    }

    #[allow(clippy::expect_used)]
    async fn task_rows(pool: &PgPool, task: common::id::TaskId) -> Vec<PersonId> {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT person_id FROM task_mentions WHERE task_id = $1 ORDER BY person_id",
        )
        .bind(task.0)
        .fetch_all(pool)
        .await
        .expect("rows")
        .into_iter()
        .map(PersonId)
        .collect()
    }

    /// As the route reads it: with the ids the saved title holds.
    #[allow(clippy::expect_used)]
    async fn task_names(
        pool: &PgPool,
        task: common::id::TaskId,
        reader: &str,
    ) -> Vec<(String, bool)> {
        let title: String = sqlx::query_scalar("SELECT title FROM node_tasks WHERE id = $1")
            .bind(task.0)
            .fetch_one(pool)
            .await
            .expect("title");
        let held = common::mention::mentioned_ids(&title);
        told(
            PgMentionRepo::new(pool.clone())
                .for_tasks(&[(task, held)], reader)
                .await
                .expect("names")
                .remove(&task)
                .unwrap_or_default(),
        )
    }

    /// SECURITY, rule 1 for a title: a co-editor's token with the id of
    /// the owner's person is never made real, by the planter or by the
    /// owner's later saves of the title. Her own mention is.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_token_planted_in_a_task_title_is_never_made_real(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada Secret").await;
        let node = a_node(&pool, "alice", "Shared plan").await;
        share(&pool, node, "alice", "bob").await;

        let planted = format!("Call {}", token(&ada));
        let task = a_task(&pool, node, "bob", &planted).await;
        assert_eq!(task_rows(&pool, task).await, [], "made by the planter");
        retitle(&pool, task, "bob", &format!("{planted} today"))
            .await
            .expect("bob edits");
        retitle(&pool, task, "alice", &format!("{planted} today!"))
            .await
            .expect("alice edits around it");
        assert_eq!(task_rows(&pool, task).await, []);
        for reader in ["alice", "bob"] {
            assert_eq!(task_names(&pool, task, reader).await, [], "{reader}");
        }
        // A status change sends no title and syncs nothing.
        PgTaskRepo::new(pool.clone())
            .update(task, "alice", status_req(TaskStatus::Waiting))
            .await
            .expect("waiting");
        assert_eq!(task_rows(&pool, task).await, []);

        // Her own mention, added in her own save.
        let abe = someone(&pool, "alice", "Abe").await;
        retitle(
            &pool,
            task,
            "alice",
            &format!("{planted} with {}", token(&abe)),
        )
        .await
        .expect("her mention");
        assert_eq!(task_rows(&pool, task).await, [abe.id]);
        // A task made with her mention in it, by her.
        let made = a_task(&pool, node, "alice", &format!("Ask {}", token(&ada))).await;
        assert_eq!(task_rows(&pool, made).await, [ada.id]);
        assert_eq!(
            task_names(&pool, made, "alice").await,
            [("Ada Secret".into(), true)]
        );
        // Taken out of the title: the row goes.
        retitle(&pool, made, "bob", "Ask nobody")
            .await
            .expect("bob takes it out");
        assert_eq!(task_rows(&pool, made).await, []);
    }

    /// SECURITY, rule 2 for a title: someone else is told the name only
    /// while the person's owner can still open the task's node. A task in
    /// the trash names nobody; a moved task follows its new node.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_task_titles_names_follow_its_node(pool: PgPool) {
        let bea = someone(&pool, "bob", "Bea Contact").await;
        let node = a_node(&pool, "alice", "Alice's project").await;
        let grant = share(&pool, node, "alice", "bob").await;
        let task = a_task(&pool, node, "bob", &format!("Meet {}", token(&bea))).await;
        assert_eq!(task_rows(&pool, task).await, [bea.id]);
        assert_eq!(
            task_names(&pool, task, "bob").await,
            [("Bea Contact".into(), true)]
        );
        assert_eq!(
            task_names(&pool, task, "alice").await,
            [("Bea Contact".into(), false)]
        );
        assert_eq!(
            task_names(&pool, task, "carol").await,
            [("Bea Contact".into(), false)]
        );

        // Bob's share ends: Alice is no longer told his contact's name.
        sqlx::query("DELETE FROM permissions WHERE id = $1")
            .bind(grant.id.0)
            .execute(&pool)
            .await
            .expect("revoke");
        assert_eq!(task_names(&pool, task, "alice").await, []);
        assert_eq!(
            task_names(&pool, task, "bob").await,
            [("Bea Contact".into(), true)]
        );

        // Moved onto a node Bob can open again: told again.
        let other = a_node(&pool, "alice", "Shared again").await;
        share(&pool, other, "alice", "bob").await;
        PgTaskRepo::new(pool.clone())
            .update(
                task,
                "alice",
                common::task::UpdateTaskRequest {
                    node_id: Some(Some(other)),
                    ..Default::default()
                },
            )
            .await
            .expect("move");
        assert_eq!(
            task_rows(&pool, task).await,
            [bea.id],
            "a move keeps its rows"
        );
        assert_eq!(
            task_names(&pool, task, "alice").await,
            [("Bea Contact".into(), false)]
        );

        // The trash names nobody, and keeps the rows for a restore.
        let tasks = PgTaskRepo::new(pool.clone());
        tasks.delete(task).await.expect("trash");
        assert_eq!(task_names(&pool, task, "bob").await, []);
        assert_eq!(task_rows(&pool, task).await, [bea.id]);
        tasks.restore(task).await.expect("restore");
        assert_eq!(
            task_names(&pool, task, "bob").await,
            [("Bea Contact".into(), true)]
        );
    }

    /// "Mentioned in" counts task titles, and a merge moves a title's
    /// rows: a title holding only the old id still names the kept person.
    #[sqlx::test(migrations = "../migrations")]
    async fn task_titles_are_mentioned_in_and_survive_a_merge(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Errands").await;
        let one = a_task(&pool, node, "alice", &format!("Call {}", token(&abe))).await;
        let both = a_task(
            &pool,
            node,
            "alice",
            &format!("{} and {}", token(&ada), token(&abe)),
        )
        .await;
        let mentions = PgMentionRepo::new(pool.clone());
        let listed = mentions
            .mentioned_in(abe.id, Some("alice"))
            .await
            .expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].in_body, listed[0].notes, listed[0].tasks),
            (false, 0, 2)
        );

        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        assert_eq!(task_rows(&pool, one).await, [ada.id]);
        assert_eq!(task_rows(&pool, both).await, [ada.id]);
        assert_eq!(
            task_names(&pool, one, "alice").await,
            [("Ada".into(), true)]
        );
        let listed = mentions
            .mentioned_in(ada.id, Some("alice"))
            .await
            .expect("list");
        assert_eq!(listed[0].tasks, 2);
    }

    /// SECURITY (#426, slice 3): a capture's or a template's names are its
    /// reader's own People only. Another account's person, or nobody, is
    /// answered nothing; an id merged away is answered as the one kept,
    /// under the id the text holds.
    #[sqlx::test(migrations = "../migrations")]
    async fn own_names_tell_only_the_readers_own_people(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let bea = someone(&pool, "bob", "Bea Secret").await;
        let repo = PgMentionRepo::new(pool.clone());
        let nobody = PersonId(Uuid::new_v4());
        let names = repo
            .own_names("alice", &[ada.id, bea.id, nobody])
            .await
            .expect("names");
        assert_eq!(told(names), [("Ada".to_string(), true)]);
        assert!(
            repo.own_names("bob", &[ada.id])
                .await
                .expect("names")
                .is_empty()
        );

        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        let names = repo.own_names("alice", &[abe.id]).await.expect("names");
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].person_id, abe.id, "under the id the text holds");
        assert_eq!(names[0].display_name, "Ada");
        assert_eq!(names[0].links_to, Some(ada.id));
    }

    // ── Mentions in a Brief (#426, slice 2) ───────────────────────────

    /// Save `points` as the node's Brief, by `by`, against the version
    /// stored now (a test's saves don't race).
    #[allow(clippy::expect_used)]
    async fn brief_say(
        pool: &PgPool,
        node: NodeId,
        by: &str,
        points: &[&str],
    ) -> common::brief::ProjectBrief {
        use super::super::brief::{BriefRepo, PgBriefRepo};
        let repo = PgBriefRepo::new(pool.clone());
        let expected = repo.get(node).await.expect("read").map(|b| b.updated_at);
        let fields = common::brief::BriefFields {
            headline: None,
            pitch: String::new(),
            points: points.iter().map(|p| p.to_string()).collect(),
        };
        repo.save(node, &fields, expected, &actor(by))
            .await
            .expect("brief")
            .0
    }

    #[allow(clippy::expect_used)]
    async fn brief_rows(pool: &PgPool, node: NodeId) -> Vec<PersonId> {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT person_id FROM brief_mentions WHERE node_id = $1 ORDER BY person_id",
        )
        .bind(node.0)
        .fetch_all(pool)
        .await
        .expect("rows")
        .into_iter()
        .map(PersonId)
        .collect()
    }

    /// As the route reads it: with the ids the stored Brief holds.
    #[allow(clippy::expect_used)]
    async fn brief_names(pool: &PgPool, node: NodeId, reader: &str) -> Vec<(String, bool)> {
        use super::super::brief::{BriefRepo, PgBriefRepo};
        let brief = PgBriefRepo::new(pool.clone())
            .get(node)
            .await
            .expect("read")
            .expect("a brief");
        let held = common::mention::mentioned_ids(&brief.fields().text());
        told(
            PgMentionRepo::new(pool.clone())
                .for_brief(node, reader, &held)
                .await
                .expect("names"),
        )
    }

    /// SECURITY, rule 1 for a Brief: a co-editor's token with the id of
    /// the owner's person is never made real, by the planter or by the
    /// owner's later saves around it. Her own mention is; one taken out
    /// loses its row, and a removed Brief takes its rows.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_token_planted_in_a_brief_is_never_made_real(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada Secret").await;
        let node = a_node(&pool, "alice", "Shared project").await;
        share(&pool, node, "alice", "bob").await;

        let planted = format!("Call {}", token(&ada));
        brief_say(&pool, node, "bob", &[&planted]).await;
        assert_eq!(brief_rows(&pool, node).await, [], "made by the planter");
        brief_say(&pool, node, "alice", &[&planted, "Ship it"]).await;
        assert_eq!(
            brief_rows(&pool, node).await,
            [],
            "saved around by the owner"
        );
        for reader in ["alice", "bob"] {
            assert_eq!(brief_names(&pool, node, reader).await, [], "{reader}");
        }

        let abe = someone(&pool, "alice", "Abe").await;
        let hers = format!("Ask {}", token(&abe));
        brief_say(&pool, node, "alice", &[&planted, &hers]).await;
        assert_eq!(brief_rows(&pool, node).await, [abe.id]);
        assert_eq!(
            brief_names(&pool, node, "bob").await,
            [("Abe".into(), false)],
            "told to a sharee while Alice can open the node"
        );
        // Bob takes it out: the row goes, whoever made it.
        brief_say(&pool, node, "bob", &[&planted]).await;
        assert_eq!(brief_rows(&pool, node).await, []);

        brief_say(&pool, node, "alice", &[&hers]).await;
        assert_eq!(brief_rows(&pool, node).await, [abe.id]);
        let current = {
            use super::super::brief::{BriefRepo, PgBriefRepo};
            PgBriefRepo::new(pool.clone())
                .get(node)
                .await
                .expect("read")
                .expect("brief")
        };
        {
            use super::super::brief::{BriefRepo, PgBriefRepo};
            PgBriefRepo::new(pool.clone())
                .delete(node, Some(current.updated_at), &actor("alice"))
                .await
                .expect("remove");
        }
        assert_eq!(brief_rows(&pool, node).await, [], "gone with the Brief");
    }

    /// SECURITY: "Move Status section into Brief" saves words its presser
    /// did not type. A token the body holds with no row (planted by a
    /// co-editor) stays unreal in the Brief; the presser's own real
    /// mention in the body comes along.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_status_section_moved_into_the_brief_carries_only_real_mentions(pool: PgPool) {
        let ada = someone(&pool, "alice", "Ada Secret").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let node = a_node(&pool, "alice", "Shared project").await;
        share(&pool, node, "alice", "bob").await;
        save_body(
            &pool,
            node,
            "alice",
            &format!("## Status\n\n- With {}", token(&abe)),
        )
        .await
        .expect("alice");
        let section = format!("- With {}\n- Call {}", token(&abe), token(&ada));
        save_body(&pool, node, "bob", &format!("## Status\n\n{section}"))
            .await
            .expect("bob plants");
        assert_eq!(body_rows(&pool, node).await, [abe.id]);

        // Alice presses Move: the Brief gets both lines.
        brief_say(
            &pool,
            node,
            "alice",
            &[
                &format!("With {}", token(&abe)),
                &format!("Call {}", token(&ada)),
            ],
        )
        .await;
        assert_eq!(brief_rows(&pool, node).await, [abe.id]);
        assert_eq!(
            brief_names(&pool, node, "bob").await,
            [("Abe".into(), false)]
        );
    }

    /// A Brief follows the node's rights (rule 2), is listed in "Mentioned
    /// in", moves to the person kept by a merge, and comes back from a
    /// backup.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_briefs_mentions_follow_the_node_survive_a_merge_and_a_backup(pool: PgPool) {
        let bea = someone(&pool, "bob", "Bea Contact").await;
        let node = a_node(&pool, "alice", "Alice's project").await;
        let grant = share(&pool, node, "alice", "bob").await;
        brief_say(&pool, node, "bob", &[&format!("Meet {}", token(&bea))]).await;
        assert_eq!(brief_rows(&pool, node).await, [bea.id]);
        assert_eq!(
            brief_names(&pool, node, "alice").await,
            [("Bea Contact".into(), false)]
        );
        sqlx::query("DELETE FROM permissions WHERE id = $1")
            .bind(grant.id.0)
            .execute(&pool)
            .await
            .expect("revoke");
        assert_eq!(brief_names(&pool, node, "alice").await, [], "share ended");
        assert_eq!(
            brief_names(&pool, node, "bob").await,
            [("Bea Contact".into(), true)]
        );

        let ada = someone(&pool, "alice", "Ada").await;
        let abe = someone(&pool, "alice", "Abe").await;
        let own = a_node(&pool, "alice", "Errands").await;
        brief_say(&pool, own, "alice", &[&format!("Call {}", token(&abe))]).await;
        let mentions = PgMentionRepo::new(pool.clone());
        let listed = mentions
            .mentioned_in(abe.id, Some("alice"))
            .await
            .expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].in_body, listed[0].tasks, listed[0].in_brief),
            (false, 0, true)
        );

        merged(&pool, "alice", ada.id, abe.id).await.expect("merge");
        assert_eq!(brief_rows(&pool, own).await, [ada.id]);
        assert_eq!(
            brief_names(&pool, own, "alice").await,
            [("Ada".into(), true)]
        );

        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        assert!(data.mentions.iter().any(|m| m.brief_node_id == Some(own)));
        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
        assert_eq!(brief_rows(&pool, own).await, [ada.id]);
        assert_eq!(brief_rows(&pool, node).await, [bea.id]);
    }
}

// ── Companies (S10a, #368; ONTOLOGY §8) ──────────────────────────────────────

mod company_tests {
    use super::*;
    use crate::repo::company::{CompanyRepo, PgCompanyRepo};
    use common::backup::BackupData;
    use common::company::{Company, CompanyInput, KeyLink, MAX_COMPANIES, TOO_MANY_COMPANIES};
    use common::id::CompanyId;
    use common::person::ContactPoint;
    use uuid::Uuid;

    fn named(name: &str) -> CompanyInput {
        CompanyInput {
            name: name.to_string(),
            ..CompanyInput::default()
        }
    }

    fn at(name: &str, website: &str) -> CompanyInput {
        CompanyInput {
            website: Some(website.to_string()),
            ..named(name)
        }
    }

    fn full() -> CompanyInput {
        CompanyInput {
            name: "Acme".into(),
            legal_name: Some("Acme Corporation".into()),
            alternate_names: vec!["ACME".into(), "Acme Co".into()],
            website: Some("https://www.acme.example/about".into()),
            industry: Some("anvils".into()),
            description: Some("Makes anvils.".into()),
            emails: vec![ContactPoint {
                label: "support".into(),
                value: "help@acme.example".into(),
                preferred: true,
            }],
            phones: vec![ContactPoint {
                label: "front desk".into(),
                value: "+1 555 0100".into(),
                preferred: false,
            }],
            addresses: vec![ContactPoint {
                label: "hq".into(),
                value: "1 Main St\nSpringfield".into(),
                preferred: false,
            }],
            time_zone: Some("Europe/Berlin".into()),
            key_links: vec![KeyLink {
                label: "Payroll".into(),
                url: "https://pay.acme.example/me".into(),
            }],
            body: Some("# Sites\n\nTwo.".into()),
        }
    }

    fn names(refs: &[common::company::CompanyRef]) -> Vec<&str> {
        refs.iter().map(|r| r.name.as_str()).collect()
    }

    #[allow(clippy::expect_used)]
    async fn people_checksum(pool: &PgPool) -> String {
        sqlx::query_scalar(
            "SELECT coalesce(md5(string_agg(row_to_json(p)::text, '|' ORDER BY p.id)), '') \
             FROM people p",
        )
        .fetch_one(pool)
        .await
        .expect("checksum")
    }

    /// Migration 059 on a database at 058: one empty table, and no person
    /// is touched. `people.company` stays the free-text line it was.
    #[sqlx::test(migrations = false)]
    async fn migration_059_adds_an_empty_registry_and_touches_no_person(pool: PgPool) {
        apply_migrations(&pool, |version| version < 59).await;
        for q in [
            "INSERT INTO people (owner_id, display_name, company) VALUES ('alice', 'Ada', 'Acme')",
            "INSERT INTO people (owner_id, display_name, company) VALUES ('alice', 'Abe', NULL)",
            "INSERT INTO people (owner_id, display_name, company) VALUES ('bob', 'Bea', 'acme ')",
        ] {
            sqlx::query(q).execute(&pool).await.expect("a person");
        }
        let before = people_checksum(&pool).await;

        apply_migrations(&pool, |version| version == 59).await;

        assert_eq!(scalar(&pool, "SELECT count(*) FROM companies").await, 0);
        assert_eq!(
            people_checksum(&pool).await,
            before,
            "a person changed: 059 must leave `people` alone"
        );
        assert_eq!(
            scalar(
                &pool,
                "SELECT count(*) FROM pg_indexes WHERE tablename = 'companies' \
                 AND indexname IN ('companies_owner_name_idx', 'companies_owner_domain_idx')"
            )
            .await,
            2
        );
        // No unique rule on the domain: a warning only (§8.1).
        for name in ["one", "two"] {
            sqlx::query(
                "INSERT INTO companies (owner_id, name, domain_key) \
                 VALUES ('alice', $1, 'acme.example')",
            )
            .bind(name)
            .execute(&pool)
            .await
            .expect("two companies at one domain");
        }
        // The limits, as defence in depth behind `common::company`.
        for bad in [
            "INSERT INTO companies (owner_id, name) VALUES ('alice', '')",
            "INSERT INTO companies (owner_id, name) VALUES ('alice', repeat('n', 201))",
            "INSERT INTO companies (owner_id, name, description) \
             VALUES ('alice', 'x', repeat('d', 501))",
            "INSERT INTO companies (owner_id, name, alternate_names) VALUES ('alice', 'x', '{}')",
            "INSERT INTO companies (owner_id, name, key_links) \
             SELECT 'alice', 'x', jsonb_agg(jsonb_build_object('label', '', 'url', 'https://x.example')) \
             FROM generate_series(1, 21)",
            "INSERT INTO companies (owner_id, name, body) VALUES ('alice', 'x', repeat('b', 100001))",
        ] {
            assert!(
                sqlx::query(bad).execute(&pool).await.is_err(),
                "accepted: {bad}"
            );
        }
        // An update moves the version, as for every versioned row.
        let (before, after): (Timestamp, Timestamp) = {
            let before = sqlx::query_scalar("SELECT updated_at FROM companies WHERE name = 'one'")
                .fetch_one(&pool)
                .await
                .expect("before");
            let after = sqlx::query_scalar(
                "UPDATE companies SET industry = 'x' WHERE name = 'one' RETURNING updated_at",
            )
            .fetch_one(&pool)
            .await
            .expect("after");
            (before, after)
        };
        assert!(after > before, "the trigger did not move updated_at");
    }

    /// SECURITY (§14): every read and write is the owner's alone. Another
    /// account's company answers in the very words a missing one does, on
    /// every call, and nothing of it is changed.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_company_round_trips_and_is_its_owners_alone(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        let made = repo.create("alice", &full()).await.expect("create");
        assert_eq!(made.owner_id, "alice");
        assert_eq!(CompanyInput::from(&made), full(), "every field is stored");
        assert_eq!(repo.get("alice", made.id).await.expect("get"), made);
        assert_eq!(
            repo.list("alice").await.expect("list"),
            vec![made.summary()]
        );

        // Bob: nothing listed, and one answer for alice's and for nobody's.
        assert!(repo.list("bob").await.expect("list").is_empty());
        let nobody = CompanyId(Uuid::new_v4());
        let said = |r: Result<(), EmberTroveError>| match r {
            Err(EmberTroveError::NotFound(m)) => m,
            other => panic!("not a NotFound: {other:?}"),
        };
        for id in [made.id, nobody] {
            let get = said(repo.get("bob", id).await.map(|_| ()));
            // Whatever version is sent: the right one and a stale one.
            for version in [made.updated_at, made.updated_at - Duration::days(1)] {
                let update = said(
                    repo.update("bob", id, &named("taken"), version)
                        .await
                        .map(|_| ()),
                );
                assert_eq!(update, get);
            }
            assert_eq!(said(repo.delete("bob", id).await), get);
            assert!(!get.contains(&id.0.to_string()), "the refusal names the id");
        }
        assert_eq!(
            said(repo.get("bob", made.id).await.map(|_| ())),
            said(repo.get("bob", nobody).await.map(|_| ())),
            "a foreign company is told apart from a missing one"
        );
        assert_eq!(
            repo.get("alice", made.id).await.expect("still there"),
            made,
            "bob's calls changed it"
        );

        // Only the backup's read crosses accounts.
        repo.create("bob", &named("Bobco")).await.expect("create");
        let all = repo.list_all().await.expect("all");
        assert_eq!(all.len(), 2);

        repo.delete("alice", made.id).await.expect("delete");
        assert!(repo.list("alice").await.expect("list").is_empty());
        assert_eq!(repo.list("bob").await.expect("list").len(), 1);
    }

    /// A save is applied only to the version it was made from. Of two
    /// made from one version, the second is refused and writes nothing,
    /// one after the other and both at once.
    #[sqlx::test(migrations = "../migrations")]
    async fn of_two_saves_from_one_version_only_one_is_written(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        let v0 = repo.create("alice", &named("Acme")).await.expect("create");

        let v1 = repo
            .update("alice", v0.id, &named("First"), v0.updated_at)
            .await
            .expect("the first save");
        assert!(v1.updated_at > v0.updated_at);
        let second = repo
            .update("alice", v0.id, &named("Second"), v0.updated_at)
            .await;
        assert!(
            matches!(second, Err(EmberTroveError::PreconditionFailed(_))),
            "{second:?}"
        );
        assert_eq!(repo.get("alice", v0.id).await.expect("get"), v1);

        for round in 0..10 {
            let now = repo.get("alice", v0.id).await.expect("get");
            let (first, other) = (named("A"), named("B"));
            let (a, b) = tokio::join!(
                repo.update("alice", v0.id, &first, now.updated_at),
                repo.update("alice", v0.id, &other, now.updated_at),
            );
            let written = [&a, &b].iter().filter(|r| r.is_ok()).count();
            assert_eq!(written, 1, "round {round}: {a:?} {b:?}");
            for r in [a, b] {
                if let Err(e) = r {
                    assert!(matches!(e, EmberTroveError::PreconditionFailed(_)), "{e:?}");
                }
            }
        }
    }

    /// The domain warning (§8.1): the owner's other companies whose
    /// website has the same host, whatever the scheme, `www.`, port, path
    /// or case. Per account, and it follows the website through an edit.
    #[sqlx::test(migrations = "../migrations")]
    async fn the_same_domain_is_read_per_account_and_follows_the_website(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        let a = repo
            .create("alice", &at("Acme", "https://www.acme.example"))
            .await
            .expect("a");
        let b = repo
            .create("alice", &at("Acme Labs", "http://ACME.example:8080/labs"))
            .await
            .expect("b");
        repo.create("alice", &at("Other", "https://other.example"))
            .await
            .expect("c");
        repo.create("alice", &named("No website")).await.expect("d");
        let bobs = repo
            .create("bob", &at("Bob's Acme", "https://acme.example"))
            .await
            .expect("e");

        let key = "acme.example";
        assert_eq!(
            names(&repo.same_domain("alice", key, None).await.expect("read")),
            ["Acme", "Acme Labs"]
        );
        assert_eq!(
            names(
                &repo
                    .same_domain("alice", key, Some(a.id))
                    .await
                    .expect("read")
            ),
            ["Acme Labs"]
        );
        // Bob's is never alice's to hear of, and leaving out an id that
        // is not hers changes nothing.
        assert_eq!(
            names(
                &repo
                    .same_domain("alice", key, Some(bobs.id))
                    .await
                    .expect("read")
            ),
            ["Acme", "Acme Labs"]
        );
        assert_eq!(
            names(&repo.same_domain("bob", key, None).await.expect("read")),
            ["Bob's Acme"]
        );
        assert!(
            repo.same_domain("carol", key, None)
                .await
                .expect("read")
                .is_empty()
        );

        // Moved to another website, then to none.
        let b = repo
            .update(
                "alice",
                b.id,
                &at("Acme Labs", "https://other.example/labs"),
                b.updated_at,
            )
            .await
            .expect("move");
        assert_eq!(
            names(&repo.same_domain("alice", key, None).await.expect("read")),
            ["Acme"]
        );
        assert_eq!(
            names(
                &repo
                    .same_domain("alice", "other.example", None)
                    .await
                    .expect("read")
            ),
            ["Acme Labs", "Other"]
        );
        repo.update("alice", b.id, &named("Acme Labs"), b.updated_at)
            .await
            .expect("no website");
        assert_eq!(
            names(
                &repo
                    .same_domain("alice", "other.example", None)
                    .await
                    .expect("read")
            ),
            ["Other"]
        );
    }

    /// The list answers every company of an account, so an account holds
    /// a bounded number of them. One account at the bound does not stop
    /// another.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_account_holds_a_bounded_number_of_companies(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        sqlx::query(
            "INSERT INTO companies (owner_id, name) \
             SELECT 'alice', 'c' || n FROM generate_series(1, $1) n",
        )
        .bind(MAX_COMPANIES - 1)
        .execute(&pool)
        .await
        .expect("seed");
        repo.create("alice", &named("the last"))
            .await
            .expect("one place left");
        match repo.create("alice", &named("one too many")).await {
            Err(EmberTroveError::Validation(m)) => assert_eq!(m, TOO_MANY_COMPANIES),
            other => panic!("accepted or failed otherwise: {other:?}"),
        }
        repo.create("bob", &named("Bobco")).await.expect("bob's");
        assert_eq!(
            repo.list("alice").await.expect("list").len() as i64,
            MAX_COMPANIES
        );
    }

    #[allow(clippy::expect_used)]
    fn archive_with(companies: Option<Vec<Company>>) -> BackupData {
        let mut data: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [], "edges": [], "tags": [], "notes": [], "tasks": [], "attachments": [],
        }))
        .expect("an empty archive");
        data.companies = companies;
        data
    }

    #[allow(clippy::expect_used)]
    async fn restore(pool: &PgPool, data: &BackupData) {
        let mut tx = pool.begin().await.expect("begin");
        crate::backup::restore_into(&mut tx, data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
    }

    /// Backup format 16: an archive carries every account's companies in
    /// full, and a restore of it puts back exactly those, ids, owners and
    /// times included, in place of the live ones.
    #[sqlx::test(migrations = "../migrations")]
    async fn companies_survive_a_backup_round_trip(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        let acme = repo.create("alice", &full()).await.expect("acme");
        let bobco = repo
            .create("bob", &at("Bobco", "https://acme.example"))
            .await
            .expect("bobco");

        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        let archived = data.companies.clone().expect("format 16 carries them");
        assert_eq!(archived.len(), 2);
        // Through the file's own form, as a real restore reads it.
        let data: BackupData =
            serde_json::from_str(&serde_json::to_string(&data).expect("write")).expect("read back");

        // Since the backup: one edited, one deleted, one made.
        repo.update("alice", acme.id, &named("Renamed"), acme.updated_at)
            .await
            .expect("edit");
        repo.delete("bob", bobco.id).await.expect("delete");
        repo.create("alice", &named("Made later"))
            .await
            .expect("later");

        restore(&pool, &data).await;

        let mut back = repo.list_all().await.expect("all");
        back.sort_by_key(|c| c.id);
        let mut want = vec![acme.clone(), bobco.clone()];
        want.sort_by_key(|c| c.id);
        assert_eq!(back, want);
        // The domain is worked out again on the way in.
        assert_eq!(
            names(
                &repo
                    .same_domain("alice", "acme.example", None)
                    .await
                    .expect("read")
            ),
            ["Acme"]
        );
        // And a restored company is saved from the version it came back at.
        repo.update("alice", acme.id, &named("Acme II"), acme.updated_at)
            .await
            .expect("a save from the restored version");
    }

    /// An archive from before format 16 never held a company: a restore
    /// of it leaves the live ones as they are. One that holds an empty
    /// list is a registry that was empty, and empties it.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_older_archive_leaves_companies_alone_and_an_empty_list_removes_them(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        let live = repo.create("alice", &full()).await.expect("live");

        let older: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [], "edges": [], "tags": [], "notes": [], "tasks": [], "attachments": [],
            "people": [], "person_aliases": [],
        }))
        .expect("a format-15 archive");
        assert!(older.companies.is_none());
        restore(&pool, &older).await;
        assert_eq!(repo.list_all().await.expect("all"), vec![live]);

        restore(&pool, &archive_with(Some(Vec::new()))).await;
        assert!(repo.list_all().await.expect("all").is_empty());
    }

    /// SECURITY: an archive is a file. A website or key link in it that
    /// is not a web address does not come back: the page links them.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_brings_back_no_address_the_page_must_not_link(pool: PgPool) {
        let repo = PgCompanyRepo::new(pool.clone());
        let mut edited = repo.create("alice", &full()).await.expect("made");
        edited.website = Some("javascript:alert(1)".into());
        edited.key_links.push(KeyLink {
            label: "Bad".into(),
            url: " javascript:alert(1)".into(),
        });
        restore(&pool, &archive_with(Some(vec![edited.clone()]))).await;

        let back = repo.get("alice", edited.id).await.expect("back");
        assert_eq!(back.website, None);
        assert_eq!(back.key_links, full().key_links);
        assert_eq!(back.name, "Acme");
        assert_eq!(
            scalar(
                &pool,
                "SELECT count(*) FROM companies WHERE domain_key IS NOT NULL"
            )
            .await,
            0
        );
    }
}

// ── People's links to companies (S10b, #373; ONTOLOGY §8.1) ──────────────────

mod company_link_tests {
    use super::*;
    use crate::repo::company::{CompanyRepo, PgCompanyRepo};
    use crate::repo::company_link::{CompanyLinkRepo, NOBODY_HAS_THE_LINE, PgCompanyLinkRepo};
    use crate::repo::person::{PersonRepo, PgPersonRepo};
    use common::backup::BackupData;
    use common::company::{Company, CompanyInput};
    use common::company_link::{LinkRecord, MAX_LINKS_PER_PERSON, TOO_MANY_LINKS};
    use common::id::{CompanyId, PersonId};
    use common::person::{Person, PersonInput};
    use uuid::Uuid;

    struct Repos {
        people: PgPersonRepo,
        companies: PgCompanyRepo,
        links: PgCompanyLinkRepo,
    }

    fn repos(pool: &PgPool) -> Repos {
        Repos {
            people: PgPersonRepo::new(pool.clone()),
            companies: PgCompanyRepo::new(pool.clone()),
            links: PgCompanyLinkRepo::new(pool.clone()),
        }
    }

    impl Repos {
        #[allow(clippy::expect_used)]
        async fn person(
            &self,
            owner: &str,
            name: &str,
            line: Option<&str>,
            position: Option<&str>,
        ) -> Person {
            self.people
                .create(
                    owner,
                    &PersonInput {
                        display_name: name.into(),
                        company: line.map(str::to_string),
                        position: position.map(str::to_string),
                        ..Default::default()
                    },
                )
                .await
                .expect("person")
        }

        #[allow(clippy::expect_used)]
        async fn company(&self, owner: &str, name: &str) -> Company {
            self.companies
                .create(
                    owner,
                    &CompanyInput {
                        name: name.into(),
                        ..CompanyInput::default()
                    },
                )
                .await
                .expect("company")
        }

        /// A person's line and position as stored now.
        #[allow(clippy::expect_used)]
        async fn card(&self, owner: &str, id: PersonId) -> (Option<String>, Option<String>) {
            let p = self.people.get(owner, id).await.expect("person");
            (p.company, p.position)
        }

        /// A person's links as (company name, title).
        #[allow(clippy::expect_used)]
        async fn of(&self, owner: &str, id: PersonId) -> Vec<(String, Option<String>)> {
            self.links
                .for_person(owner, id)
                .await
                .expect("links")
                .into_iter()
                .map(|l| (l.company.name, l.title))
                .collect()
        }
    }

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[allow(clippy::expect_used)]
    async fn count(pool: &PgPool, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(pool)
            .await
            .expect("count")
    }

    /// The words of a NotFound; anything else is told apart by them.
    fn not_found(e: &EmberTroveError) -> String {
        assert!(
            matches!(e, EmberTroveError::NotFound(_)),
            "not a NotFound: {e:?}"
        );
        match e {
            EmberTroveError::NotFound(m) => m.clone(),
            other => format!("not a NotFound: {other:?}"),
        }
    }

    /// A link is one per pair, read from either end, and both ends are
    /// the caller's own: another account's person or company answers in
    /// the words a missing one does, and nothing is written for it.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_link_is_one_per_pair_and_both_ends_are_the_callers_own(pool: PgPool) {
        let r = repos(&pool);
        let ada = r.person("alice", "Ada", None, None).await;
        let acme = r.company("alice", "Acme").await;
        let bobs_person = r.person("bob", "Bea", None, None).await;
        let bobs_company = r.company("bob", "Bobco").await;

        let links = r
            .links
            .put("alice", ada.id, acme.id, Some("CTO"))
            .await
            .expect("link");
        assert_eq!(links.len(), 1);
        // Again: the same link, with the title as now given.
        r.links
            .put("alice", ada.id, acme.id, Some("Advisor"))
            .await
            .expect("retitle");
        assert_eq!(
            r.of("alice", ada.id).await,
            [("Acme".to_string(), some("Advisor"))]
        );
        r.links
            .put("alice", ada.id, acme.id, None)
            .await
            .expect("clear the title");
        assert_eq!(r.of("alice", ada.id).await, [("Acme".to_string(), None)]);

        // The reverse view, and the whole list.
        let there = r.links.for_company("alice", acme.id).await.expect("people");
        assert_eq!(there.len(), 1);
        assert_eq!(there[0].person.display_name, "Ada");
        assert_eq!(r.links.all("alice").await.expect("all").len(), 1);
        // SECURITY: read for one account. Bob sees nothing of it, by the
        // company's id or in his own list.
        assert!(
            r.links
                .for_company("bob", acme.id)
                .await
                .expect("read")
                .is_empty()
        );
        assert!(r.links.all("bob").await.expect("all").is_empty());

        // SECURITY: a foreign end reads exactly like a missing one.
        let missing_person = PersonId(Uuid::new_v4());
        let missing_company = CompanyId(Uuid::new_v4());
        let said = |e: Result<_, EmberTroveError>| not_found(&e.expect_err("refused"));
        assert_eq!(
            said(
                r.links
                    .put("alice", bobs_person.id, acme.id, None)
                    .await
                    .map(|_| ())
            ),
            said(
                r.links
                    .put("alice", missing_person, acme.id, None)
                    .await
                    .map(|_| ())
            ),
        );
        assert_eq!(
            said(
                r.links
                    .put("alice", ada.id, bobs_company.id, None)
                    .await
                    .map(|_| ())
            ),
            said(
                r.links
                    .put("alice", ada.id, missing_company, None)
                    .await
                    .map(|_| ())
            ),
        );
        assert_eq!(
            said(
                r.links
                    .for_person("alice", bobs_person.id)
                    .await
                    .map(|_| ())
            ),
            said(
                r.links
                    .for_person("alice", missing_person)
                    .await
                    .map(|_| ())
            ),
        );
        assert_eq!(
            said(
                r.links
                    .remove("alice", bobs_person.id, bobs_company.id)
                    .await
            ),
            said(r.links.remove("alice", ada.id, missing_company).await),
        );
        assert_eq!(
            count(&pool, "SELECT count(*) FROM person_companies").await,
            1
        );

        // The database refuses a link across accounts whoever writes it.
        for owner in ["alice", "bob"] {
            let crossed = sqlx::query(
                "INSERT INTO person_companies (person_id, company_id, owner_id) VALUES ($1, $2, $3)",
            )
            .bind(ada.id.0)
            .bind(bobs_company.id.0)
            .bind(owner)
            .execute(&pool)
            .await;
            assert!(crossed.is_err(), "a link across accounts, as {owner}");
        }

        // Removing it writes nothing on the person; a second time there
        // is nothing to remove.
        let before = r.people.get("alice", ada.id).await.expect("ada");
        r.links
            .remove("alice", ada.id, acme.id)
            .await
            .expect("remove");
        assert_eq!(r.people.get("alice", ada.id).await.expect("ada"), before);
        assert!(r.links.remove("alice", ada.id, acme.id).await.is_err());
        // Deleting a person takes their links with them.
        r.links
            .put("alice", ada.id, acme.id, None)
            .await
            .expect("again");
        r.people.delete("alice", ada.id).await.expect("delete");
        assert_eq!(
            count(&pool, "SELECT count(*) FROM person_companies").await,
            0
        );
    }

    /// Owner decision (2026-11-29): the link replaces the text line. A
    /// link to the company the person's own line names takes the line
    /// off and the position onto the link; a line that names something
    /// else stays.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_link_takes_the_line_that_names_its_company_and_no_other(pool: PgPool) {
        let r = repos(&pool);
        let mut acme_input = CompanyInput {
            name: "Acme".into(),
            legal_name: Some("Acme Corporation".into()),
            alternate_names: vec!["ACME Co".into()],
            ..CompanyInput::default()
        };
        acme_input.website = None;
        let acme = r
            .companies
            .create("alice", &acme_input)
            .await
            .expect("acme");

        // The line names it (another case, extra space): line and
        // position go, and the position is the link's title.
        let ada = r.person("alice", "Ada", Some("ACME"), Some("CTO")).await;
        r.links
            .put("alice", ada.id, acme.id, None)
            .await
            .expect("link");
        assert_eq!(r.card("alice", ada.id).await, (None, None));
        assert_eq!(
            r.of("alice", ada.id).await,
            [("Acme".to_string(), some("CTO"))]
        );

        // By an alternate name, with a title given: the title stands and
        // the position is not kept beside a line that is gone.
        let bea = r
            .person("alice", "Bea", Some("acme  co"), Some("Engineer"))
            .await;
        r.links
            .put("alice", bea.id, acme.id, Some("Staff Engineer"))
            .await
            .expect("link");
        assert_eq!(r.card("alice", bea.id).await, (None, None));
        assert_eq!(
            r.of("alice", bea.id).await,
            [("Acme".to_string(), some("Staff Engineer"))]
        );

        // A line that names something else is not this link's to take.
        let cy = r
            .person("alice", "Cy", Some("Initech"), Some("Analyst"))
            .await;
        r.links
            .put("alice", cy.id, acme.id, None)
            .await
            .expect("link");
        assert_eq!(
            r.card("alice", cy.id).await,
            (some("Initech"), some("Analyst"))
        );
        assert_eq!(r.of("alice", cy.id).await, [("Acme".to_string(), None)]);

        // No line at all: the position stays the person's.
        let di = r.person("alice", "Di", None, Some("Freelance")).await;
        r.links
            .put("alice", di.id, acme.id, None)
            .await
            .expect("link");
        assert_eq!(r.card("alice", di.id).await, (None, some("Freelance")));
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_person_is_linked_to_at_most_so_many_companies(pool: PgPool) {
        let r = repos(&pool);
        let ada = r.person("alice", "Ada", None, None).await;
        let mut first = None;
        for n in 0..MAX_LINKS_PER_PERSON {
            let c = r.company("alice", &format!("Company {n}")).await;
            r.links
                .put("alice", ada.id, c.id, None)
                .await
                .expect("link");
            first.get_or_insert(c.id);
        }
        let one_more = r.company("alice", "One more").await;
        match r.links.put("alice", ada.id, one_more.id, None).await {
            Err(EmberTroveError::Validation(m)) => assert_eq!(m, TOO_MANY_LINKS),
            other => panic!("the limit: {other:?}"),
        }
        // A link they have can still be retitled at the limit.
        r.links
            .put("alice", ada.id, first.expect("one"), Some("Chair"))
            .await
            .expect("retitle at the limit");
    }

    /// Suggestions are a read of the caller's own lines. Nothing is made.
    #[sqlx::test(migrations = "../migrations")]
    async fn suggestions_are_the_callers_own_lines_and_make_nothing(pool: PgPool) {
        let r = repos(&pool);
        r.person("alice", "Ada", Some("Analytical Engines"), None)
            .await;
        r.person("alice", "Abe", Some("analytical  engines"), None)
            .await;
        r.person("alice", "Cy", Some("Initech"), None).await;
        r.person("alice", "No line", None, None).await;
        r.person("bob", "Bea", Some("Bobs Secret Employer"), None)
            .await;
        let initech = r.company("alice", "INITECH").await;
        r.company("bob", "Initech").await;

        let got = r.links.suggestions("alice").await.expect("suggestions");
        assert_eq!(
            got.iter()
                .map(|s| (s.line.as_str(), s.people.len()))
                .collect::<Vec<_>>(),
            [("Analytical Engines", 2), ("Initech", 1)]
        );
        // The match is the caller's own company, never another account's.
        assert_eq!(
            got[1].matches.iter().map(|m| m.id).collect::<Vec<_>>(),
            [initech.id]
        );
        assert!(got[0].matches.is_empty());
        assert!(
            !format!("{got:?}").contains("Secret"),
            "another account's line is in the answer"
        );
        assert_eq!(count(&pool, "SELECT count(*) FROM companies").await, 2);
        assert_eq!(
            count(&pool, "SELECT count(*) FROM person_companies").await,
            0
        );
        // A person who is linked and has no line is no suggestion.
        assert_eq!(r.links.suggestions("bob").await.expect("bob").len(), 1);
    }

    /// One click on a suggestion: everyone who carries the line is
    /// linked to the company, the line is taken off them, and their
    /// position goes onto the link. Only the caller's own people.
    #[sqlx::test(migrations = "../migrations")]
    async fn linking_a_line_links_everyone_on_it_and_takes_the_line_off(pool: PgPool) {
        let r = repos(&pool);
        let ada = r
            .person("alice", "Ada", Some("Analytical Engines"), Some("Founder"))
            .await;
        let abe = r
            .person("alice", "Abe", Some("analytical  ENGINES"), None)
            .await;
        let cy = r
            .person("alice", "Cy", Some("Initech"), Some("Analyst"))
            .await;
        let bea = r
            .person("bob", "Bea", Some("Analytical Engines"), Some("Spy"))
            .await;

        // A new company, named as the request spells the line.
        let done = r
            .links
            .link_line("alice", "Analytical Engines", None)
            .await
            .expect("link the line");
        assert_eq!(done.linked, 2);
        assert_eq!(done.company.name, "Analytical Engines");
        assert_eq!(r.card("alice", ada.id).await, (None, None));
        assert_eq!(r.card("alice", abe.id).await, (None, None));
        assert_eq!(
            r.of("alice", ada.id).await,
            [("Analytical Engines".to_string(), some("Founder"))]
        );
        assert_eq!(
            r.of("alice", abe.id).await,
            [("Analytical Engines".to_string(), None)]
        );
        // Another line of hers, and another account's person on the same
        // line: untouched.
        assert_eq!(
            r.card("alice", cy.id).await,
            (some("Initech"), some("Analyst"))
        );
        assert_eq!(
            r.card("bob", bea.id).await,
            (some("Analytical Engines"), some("Spy"))
        );
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM companies WHERE owner_id = 'bob'"
            )
            .await,
            0
        );

        // Nobody carries it now: refused, and no empty company is made.
        match r.links.link_line("alice", "Analytical Engines", None).await {
            Err(EmberTroveError::Validation(m)) => assert_eq!(m, NOBODY_HAS_THE_LINE),
            other => panic!("nobody has the line: {other:?}"),
        }
        assert_eq!(count(&pool, "SELECT count(*) FROM companies").await, 1);

        // To an existing company of another name (the owner's choice).
        let initech = r.company("alice", "Initech Holdings").await;
        let done = r
            .links
            .link_line("alice", "initech", Some(initech.id))
            .await
            .expect("to an existing company");
        assert_eq!((done.linked, done.company.id), (1, initech.id));
        assert_eq!(
            r.of("alice", cy.id).await,
            [("Initech Holdings".to_string(), some("Analyst"))]
        );

        // SECURITY: another account's company is a missing one, and the
        // people on the line stay as they are.
        let dee = r.person("alice", "Dee", Some("Globex"), None).await;
        let bobs = r.company("bob", "Globex").await;
        let foreign = r.links.link_line("alice", "Globex", Some(bobs.id)).await;
        let missing = r
            .links
            .link_line("alice", "Globex", Some(CompanyId(Uuid::new_v4())))
            .await;
        assert_eq!(
            not_found(&foreign.expect_err("refused")),
            not_found(&missing.expect_err("refused"))
        );
        assert_eq!(r.card("alice", dee.id).await, (some("Globex"), None));
        assert!(
            r.links
                .for_company("bob", bobs.id)
                .await
                .expect("read")
                .is_empty()
        );
    }

    /// A person on the line who already has the link keeps its title;
    /// one at the limit is left as they are, line and all.
    #[sqlx::test(migrations = "../migrations")]
    async fn linking_a_line_keeps_a_title_already_there_and_skips_who_is_full(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let ada = r
            .person("alice", "Ada", Some("Other"), Some("Typed later"))
            .await;
        r.links
            .put("alice", ada.id, acme.id, Some("Chosen"))
            .await
            .expect("link");
        // Her line is changed to name the company she is linked to.
        sqlx::query("UPDATE people SET company = 'Acme' WHERE id = $1")
            .bind(ada.id.0)
            .execute(&pool)
            .await
            .expect("line");
        let full = r.person("alice", "Full", Some("Acme"), None).await;
        for n in 0..MAX_LINKS_PER_PERSON {
            let c = r.company("alice", &format!("Filler {n}")).await;
            r.links
                .put("alice", full.id, c.id, None)
                .await
                .expect("fill");
        }

        let done = r
            .links
            .link_line("alice", "Acme", Some(acme.id))
            .await
            .expect("link the line");
        assert_eq!(done.linked, 1, "only the one with room");
        assert_eq!(r.card("alice", ada.id).await, (None, None));
        assert!(
            r.of("alice", ada.id)
                .await
                .contains(&("Acme".to_string(), some("Chosen")))
        );
        assert_eq!(r.card("alice", full.id).await.0, some("Acme"));
        assert_eq!(r.of("alice", full.id).await.len(), MAX_LINKS_PER_PERSON);
    }

    /// Owner decision (2026-11-29): deleting a company puts its name
    /// back as text on the people linked to it who have no line, with
    /// their title there as the position where they have none.
    #[sqlx::test(migrations = "../migrations")]
    async fn deleting_a_company_gives_its_name_back_to_its_people(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let other = r.company("alice", "Other").await;
        let ada = r.person("alice", "Ada", None, None).await;
        let abe = r
            .person("alice", "Abe", Some("Initech"), Some("Analyst"))
            .await;
        let cy = r.person("alice", "Cy", None, Some("Freelance")).await;
        let di = r.person("alice", "Di", None, None).await;
        r.links
            .put("alice", ada.id, acme.id, Some("CTO"))
            .await
            .expect("ada");
        r.links
            .put("alice", abe.id, acme.id, Some("Advisor"))
            .await
            .expect("abe");
        r.links
            .put("alice", cy.id, acme.id, Some("Contractor"))
            .await
            .expect("cy");
        r.links
            .put("alice", di.id, other.id, None)
            .await
            .expect("di");
        // Another account's company and person of the same names.
        let bobs = r.company("bob", "Acme").await;
        let bea = r.person("bob", "Bea", None, None).await;
        r.links
            .put("bob", bea.id, bobs.id, Some("CEO"))
            .await
            .expect("bea");

        // SECURITY: someone else can't delete it, and nothing is written.
        assert!(r.companies.delete("bob", acme.id).await.is_err());
        assert_eq!(r.card("alice", ada.id).await, (None, None));

        r.companies.delete("alice", acme.id).await.expect("delete");

        // The name and the title, where the person had neither.
        assert_eq!(r.card("alice", ada.id).await, (some("Acme"), some("CTO")));
        // A line of their own is kept, and so is their position.
        assert_eq!(
            r.card("alice", abe.id).await,
            (some("Initech"), some("Analyst"))
        );
        // The name; their own position stands.
        assert_eq!(
            r.card("alice", cy.id).await,
            (some("Acme"), some("Freelance"))
        );
        // Someone linked elsewhere, and another account: untouched.
        assert_eq!(r.card("alice", di.id).await, (None, None));
        assert_eq!(r.card("bob", bea.id).await, (None, None));
        assert_eq!(
            count(&pool, "SELECT count(*) FROM person_companies").await,
            2,
            "its links went with it and no other"
        );
        assert!(r.companies.delete("alice", acme.id).await.is_err(), "gone");
    }

    /// A link being made to a company that is being deleted waits for
    /// the delete and then finds no company: no person loses a line to a
    /// link that the cascade takes at once.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_link_to_a_company_being_deleted_finds_none(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let ada = r.person("alice", "Ada", Some("Acme"), Some("CTO")).await;

        // A delete under way: the company's row is held.
        let mut deleting = pool.begin().await.expect("begin");
        sqlx::query("SELECT 1 FROM companies WHERE id = $1 FOR UPDATE")
            .bind(acme.id.0)
            .execute(&mut *deleting)
            .await
            .expect("hold");
        let links = PgCompanyLinkRepo::new(pool.clone());
        let (person, company) = (ada.id, acme.id);
        let linking =
            tokio::spawn(
                async move { links.put("alice", person, company, None).await.map(|_| ()) },
            );
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(
            !linking.is_finished(),
            "the link did not wait for the delete"
        );
        sqlx::query("DELETE FROM companies WHERE id = $1")
            .bind(acme.id.0)
            .execute(&mut *deleting)
            .await
            .expect("delete");
        deleting.commit().await.expect("commit");

        let refused = linking.await.expect("join");
        assert!(
            matches!(refused, Err(EmberTroveError::NotFound(_))),
            "{refused:?}"
        );
        assert_eq!(r.card("alice", ada.id).await, (some("Acme"), some("CTO")));
    }

    /// A list of people finds a person by the name of a company they are
    /// linked to, as it finds them by the line.
    #[sqlx::test(migrations = "../migrations")]
    async fn the_people_list_finds_a_person_by_a_linked_companys_name(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Analytical Engines").await;
        let ada = r.person("alice", "Ada", None, None).await;
        r.person("alice", "Abe", None, None).await;
        r.links
            .put("alice", ada.id, acme.id, None)
            .await
            .expect("link");
        // Bob's person of a company of that name is not Alice's to find.
        let bobs = r.company("bob", "Analytical Engines").await;
        let bea = r.person("bob", "Bea", None, None).await;
        r.links
            .put("bob", bea.id, bobs.id, None)
            .await
            .expect("link");

        let found = r
            .people
            .list("alice", Some("analytical"), 50)
            .await
            .expect("list");
        assert_eq!(found.iter().map(|p| p.id).collect::<Vec<_>>(), [ada.id]);
    }

    /// The merge tool (S8c): the other's links move to the kept person;
    /// where both are linked to one company the kept link stands and a
    /// blank title is filled. A link made since the plan was shown makes
    /// it another plan.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_moves_and_joins_company_links(pool: PgPool) {
        let r = repos(&pool);
        let (a, b, c) = (
            r.company("alice", "A").await,
            r.company("alice", "B").await,
            r.company("alice", "C").await,
        );
        let kept = r.person("alice", "Ada", None, None).await;
        let gone = r.person("alice", "Ada B.", None, None).await;
        r.links
            .put("alice", kept.id, a.id, Some("CTO"))
            .await
            .expect("link");
        r.links
            .put("alice", kept.id, b.id, None)
            .await
            .expect("link");
        r.links
            .put("alice", gone.id, a.id, Some("Chief Tech"))
            .await
            .expect("link");
        r.links
            .put("alice", gone.id, b.id, Some("Founder"))
            .await
            .expect("link");

        let stale = r
            .people
            .merge_plan("alice", kept.id, gone.id)
            .await
            .expect("plan");
        // Since that plan: the other gains a link.
        r.links
            .put("alice", gone.id, c.id, Some("Board"))
            .await
            .expect("link");
        match r
            .people
            .merge("alice", kept.id, gone.id, &stale.token)
            .await
        {
            Err(EmberTroveError::PreconditionFailed(_)) => {}
            other => panic!("a stale plan: {other:?}"),
        }

        let plan = r
            .people
            .merge_plan("alice", kept.id, gone.id)
            .await
            .expect("plan");
        assert_eq!(plan.companies_moved, 1);
        let joined = |name: &str| {
            plan.companies_joined
                .iter()
                .find(|j| j.company_name == name)
                .expect("joined")
        };
        assert_eq!(joined("A").title_not_kept.as_deref(), Some("Chief Tech"));
        assert_eq!(joined("B").title.as_deref(), Some("Founder"));
        assert!(plan.refusals.is_empty());
        assert!(
            common::person_merge::plan_lines(&plan)
                .iter()
                .any(|l| l.contains("1 company")),
            "the plan says what moves"
        );

        r.people
            .merge("alice", kept.id, gone.id, &plan.token)
            .await
            .expect("merge");
        assert_eq!(
            r.of("alice", kept.id).await,
            [
                ("A".to_string(), some("CTO")),
                ("B".to_string(), some("Founder")),
                ("C".to_string(), some("Board")),
            ]
        );
        assert_eq!(
            count(&pool, "SELECT count(*) FROM person_companies").await,
            3
        );
    }

    /// Together linked to more companies than one person can be: the
    /// merge is refused in words, in the plan and on the write.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_is_refused_when_together_they_have_too_many_links(pool: PgPool) {
        let r = repos(&pool);
        let kept = r.person("alice", "Ada", None, None).await;
        let gone = r.person("alice", "Ada B.", None, None).await;
        for n in 0..MAX_LINKS_PER_PERSON {
            let c = r.company("alice", &format!("Company {n}")).await;
            r.links
                .put("alice", kept.id, c.id, None)
                .await
                .expect("link");
        }
        let extra = r.company("alice", "Extra").await;
        r.links
            .put("alice", gone.id, extra.id, None)
            .await
            .expect("link");

        let plan = r
            .people
            .merge_plan("alice", kept.id, gone.id)
            .await
            .expect("plan");
        assert_eq!(
            plan.refusals,
            [common::person_merge::MergeRefusal::TooManyCompanies]
        );
        match r.people.merge("alice", kept.id, gone.id, &plan.token).await {
            Err(EmberTroveError::Validation(m)) => assert!(m.contains("companies"), "{m}"),
            other => panic!("refused: {other:?}"),
        }
        assert_eq!(r.of("alice", gone.id).await.len(), 1, "nothing was written");
    }

    #[allow(clippy::expect_used)]
    async fn snapshot(pool: &PgPool) -> BackupData {
        let mut tx = crate::backup::begin_snapshot(pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        // Through the file's own form, as a real restore reads it.
        serde_json::from_str(&serde_json::to_string(&data).expect("write")).expect("read back")
    }

    #[allow(clippy::expect_used)]
    async fn restore(pool: &PgPool, data: &BackupData) {
        let mut tx = pool.begin().await.expect("begin");
        crate::backup::restore_into(&mut tx, data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
    }

    #[allow(clippy::expect_used)]
    async fn all_links(r: &Repos) -> Vec<(PersonId, CompanyId, Option<String>)> {
        let mut links: Vec<_> = r
            .links
            .list_all()
            .await
            .expect("all")
            .into_iter()
            .map(|l| (l.person_id, l.company_id, l.title))
            .collect();
        links.sort();
        links
    }

    /// Backup format 17: an archive carries every account's links, and a
    /// restore puts back exactly those in place of the live ones.
    #[sqlx::test(migrations = "../migrations")]
    async fn company_links_survive_a_backup_round_trip(pool: PgPool) {
        let r = repos(&pool);
        let ada = r.person("alice", "Ada", None, None).await;
        let abe = r.person("alice", "Abe", None, None).await;
        let acme = r.company("alice", "Acme").await;
        let bea = r.person("bob", "Bea", None, None).await;
        let bobco = r.company("bob", "Bobco").await;
        r.links
            .put("alice", ada.id, acme.id, Some("CTO"))
            .await
            .expect("link");
        r.links
            .put("bob", bea.id, bobco.id, None)
            .await
            .expect("link");
        let want = all_links(&r).await;

        let data = snapshot(&pool).await;
        assert_eq!(
            data.person_companies.as_ref().map(Vec::len),
            Some(2),
            "format 17 carries them"
        );

        // Since the backup: one removed, one retitled, one made.
        r.links
            .remove("bob", bea.id, bobco.id)
            .await
            .expect("remove");
        r.links
            .put("alice", ada.id, acme.id, Some("Later"))
            .await
            .expect("retitle");
        r.links
            .put("alice", abe.id, acme.id, None)
            .await
            .expect("later");

        restore(&pool, &data).await;
        assert_eq!(all_links(&r).await, want);
    }

    /// SECURITY: an archive is a file someone can edit. A link that ties
    /// one account's person to another's company does not come back,
    /// whichever account the link says it is of; nor one whose end the
    /// archive does not hold. The restore itself goes through.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_leaves_out_a_link_across_accounts(pool: PgPool) {
        let r = repos(&pool);
        let ada = r.person("alice", "Ada", None, None).await;
        let acme = r.company("alice", "Acme").await;
        let bobco = r.company("bob", "Bobco").await;
        r.links
            .put("alice", ada.id, acme.id, None)
            .await
            .expect("link");
        let mut data = snapshot(&pool).await;
        let honest = data.person_companies.clone().expect("links");
        let forged = |company: CompanyId, owner: &str| LinkRecord {
            company_id: company,
            owner_id: owner.to_string(),
            ..honest[0].clone()
        };
        data.person_companies = Some(vec![
            forged(bobco.id, "alice"),
            forged(bobco.id, "bob"),
            forged(CompanyId(Uuid::new_v4()), "alice"),
            honest[0].clone(),
        ]);

        restore(&pool, &data).await;
        assert_eq!(all_links(&r).await, [(ada.id, acme.id, None)]);
        assert!(
            r.links
                .for_company("bob", bobco.id)
                .await
                .expect("read")
                .is_empty()
        );
    }

    /// An archive from before format 17 never held a link. Its restore
    /// replaces the people, which takes the live links with them: they
    /// are put back where the person and the company are both there
    /// afterwards, and nowhere else.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_older_archive_keeps_the_live_links_that_still_fit(pool: PgPool) {
        let r = repos(&pool);
        let ada = r.person("alice", "Ada", None, None).await;
        let acme = r.company("alice", "Acme").await;

        // Format 16: companies, and no links.
        let mut older = snapshot(&pool).await;
        older.person_companies = None;

        // Since then: Ada is linked, and so is someone made later.
        let later = r.person("alice", "Later", None, None).await;
        r.links
            .put("alice", ada.id, acme.id, Some("CTO"))
            .await
            .expect("link");
        r.links
            .put("alice", later.id, acme.id, None)
            .await
            .expect("link");

        restore(&pool, &older).await;
        // Ada is in the archive, so her link stays; the other person is
        // not, and neither is their link.
        assert_eq!(all_links(&r).await, [(ada.id, acme.id, some("CTO"))]);

        // From before companies too (format 15): the live companies stay,
        // and so do the links of people the archive brings back.
        let mut oldest = older.clone();
        oldest.companies = None;
        restore(&pool, &oldest).await;
        assert_eq!(all_links(&r).await, [(ada.id, acme.id, some("CTO"))]);

        // An archive that says "no links" empties them.
        let mut none = older;
        none.person_companies = Some(Vec::new());
        restore(&pool, &none).await;
        assert!(all_links(&r).await.is_empty());
    }
}

// ── Companies' account numbers (S10c, #376; ONTOLOGY §8.1, §14) ──────────────

mod company_account_tests {
    use super::*;
    use crate::data_key::{DataKey, Place};
    use crate::repo::company::{CompanyRepo, PgCompanyRepo};
    use crate::repo::company_account::{
        ACCOUNT_NOT_FOUND, COMPANY_NOT_FOUND, CompanyAccountRepo, PgCompanyAccountRepo, Sealed,
    };
    use common::backup::BackupData;
    use common::company::{Company, CompanyInput};
    use common::company_account::{AccountRecord, MAX_ACCOUNTS_PER_COMPANY, TOO_MANY};
    use common::id::{CompanyAccountId, CompanyId};
    use uuid::Uuid;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const NUMBER: &str = "ACC-4471-0042";

    struct Repos {
        companies: PgCompanyRepo,
        accounts: PgCompanyAccountRepo,
        key: DataKey,
    }

    #[allow(clippy::expect_used)]
    fn repos(pool: &PgPool) -> Repos {
        Repos {
            companies: PgCompanyRepo::new(pool.clone()),
            accounts: PgCompanyAccountRepo::new(pool.clone()),
            key: DataKey::from_hex(KEY).expect("key"),
        }
    }

    impl Repos {
        #[allow(clippy::expect_used)]
        async fn company(&self, owner: &str, name: &str) -> Company {
            self.companies
                .create(
                    owner,
                    &CompanyInput {
                        name: name.into(),
                        ..CompanyInput::default()
                    },
                )
                .await
                .expect("company")
        }

        /// Sealed as the route seals it: for this owner, company and row.
        #[allow(clippy::expect_used)]
        fn seal(&self, owner: &str, company: CompanyId, id: CompanyAccountId, n: &str) -> Sealed {
            let ids = [company.0, id.0];
            Sealed {
                bytes: self
                    .key
                    .seal(
                        Place {
                            kind: "company_account",
                            owner,
                            ids: &ids,
                        },
                        n,
                    )
                    .expect("seal"),
                key_fingerprint: self.key.fingerprint(),
            }
        }

        fn open(
            &self,
            owner: &str,
            company: CompanyId,
            id: CompanyAccountId,
            s: &Sealed,
        ) -> String {
            let ids = [company.0, id.0];
            self.key
                .open(
                    Place {
                        kind: "company_account",
                        owner,
                        ids: &ids,
                    },
                    &s.bytes,
                )
                .unwrap_or_else(|e| format!("did not open: {e}"))
        }

        #[allow(clippy::expect_used)]
        async fn add(
            &self,
            owner: &str,
            company: CompanyId,
            label: &str,
            n: &str,
        ) -> CompanyAccountId {
            let id = CompanyAccountId::new();
            self.accounts
                .create(owner, company, id, label, &self.seal(owner, company, id, n))
                .await
                .expect("add");
            id
        }

        #[allow(clippy::expect_used)]
        async fn labels(&self, owner: &str, company: CompanyId) -> Vec<String> {
            self.accounts
                .list(owner, company)
                .await
                .expect("list")
                .into_iter()
                .map(|a| a.label)
                .collect()
        }
    }

    #[allow(clippy::expect_used)]
    async fn count(pool: &PgPool, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(pool)
            .await
            .expect("count")
    }

    fn not_found(e: &EmberTroveError) -> String {
        assert!(
            matches!(e, EmberTroveError::NotFound(_)),
            "not a NotFound: {e:?}"
        );
        e.to_string()
    }

    /// SECURITY (§14): a row is found only by its id, its company and its
    /// owner together. Another account, at the owner's company or at the
    /// owner's row, is told what a missing one is told, and nothing is
    /// read, changed or removed for it.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_account_number_is_its_owners_alone(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let other = r.company("alice", "Other").await;
        let bobco = r.company("bob", "Bobco").await;
        let id = r.add("alice", acme.id, "Customer no.", NUMBER).await;
        let missing_company = CompanyId(Uuid::new_v4());
        let missing_row = CompanyAccountId::new();

        assert_eq!(r.labels("alice", acme.id).await, ["Customer no."]);
        let stored = r.accounts.sealed("alice", acme.id, id).await.expect("read");
        assert_eq!(r.open("alice", acme.id, id, &stored), NUMBER);

        // The company: someone else's and a missing one alike.
        let gone = not_found(&r.accounts.list("alice", missing_company).await.unwrap_err());
        assert!(gone.contains(COMPANY_NOT_FOUND));
        assert_eq!(
            not_found(&r.accounts.list("bob", acme.id).await.unwrap_err()),
            gone
        );
        let mine_for_theirs = r.seal("bob", acme.id, missing_row, "1");
        for (owner, company) in [
            ("bob", acme.id),
            ("alice", bobco.id),
            ("alice", missing_company),
        ] {
            let e = r
                .accounts
                .create(
                    owner,
                    company,
                    CompanyAccountId::new(),
                    "x",
                    &mine_for_theirs,
                )
                .await
                .unwrap_err();
            assert_eq!(not_found(&e), gone);
        }

        // The row: someone else's, under another company, and missing.
        let no_row = not_found(
            &r.accounts
                .sealed("alice", acme.id, missing_row)
                .await
                .unwrap_err(),
        );
        assert!(no_row.contains(ACCOUNT_NOT_FOUND));
        for (owner, company) in [("bob", acme.id), ("bob", bobco.id), ("alice", other.id)] {
            assert_eq!(
                not_found(&r.accounts.sealed(owner, company, id).await.unwrap_err()),
                no_row
            );
            assert_eq!(
                not_found(
                    &r.accounts
                        .update(owner, company, id, "theirs now", None)
                        .await
                        .unwrap_err()
                ),
                no_row
            );
            assert_eq!(
                not_found(&r.accounts.remove(owner, company, id).await.unwrap_err()),
                no_row
            );
        }
        // Untouched by all of that.
        assert_eq!(r.labels("alice", acme.id).await, ["Customer no."]);
        assert!(r.labels("bob", bobco.id).await.is_empty());
        assert_eq!(
            count(&pool, "SELECT count(*) FROM company_accounts").await,
            1
        );

        // Its owner changes the label alone, then the number, then removes it.
        r.accounts
            .update("alice", acme.id, id, "Client id", None)
            .await
            .expect("label");
        let kept = r.accounts.sealed("alice", acme.id, id).await.expect("read");
        assert_eq!(kept.bytes, stored.bytes, "a label alone leaves the number");
        let row = r
            .accounts
            .update(
                "alice",
                acme.id,
                id,
                "Client id",
                Some(&r.seal("alice", acme.id, id, "N-2")),
            )
            .await
            .expect("number");
        assert_eq!(row.label, "Client id");
        let now = r.accounts.sealed("alice", acme.id, id).await.expect("read");
        assert_eq!(r.open("alice", acme.id, id, &now), "N-2");
        r.accounts
            .remove("alice", acme.id, id)
            .await
            .expect("remove");
        assert!(r.labels("alice", acme.id).await.is_empty());
    }

    /// §14: encrypted at rest. No column of the row holds the number, and
    /// the bytes that are there open only for the row they were sealed
    /// for.
    #[sqlx::test(migrations = "../migrations")]
    async fn the_database_holds_no_number_in_the_clear(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let id = r.add("alice", acme.id, "Customer no.", NUMBER).await;
        let second = r.add("alice", acme.id, "Second", "N-2").await;

        let whole_row: String =
            sqlx::query_scalar("SELECT row_to_json(a)::text FROM company_accounts a WHERE id = $1")
                .bind(id.0)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!whole_row.contains(NUMBER), "{whole_row}");
        let in_bytes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM company_accounts WHERE position($1::bytea in number) > 0",
        )
        .bind(NUMBER.as_bytes())
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(in_bytes, 0);

        // Copied onto another row of the same company by someone with
        // the database: they do not open there.
        sqlx::query(
            "UPDATE company_accounts SET number = (SELECT number FROM company_accounts WHERE id = $1) \
             WHERE id = $2",
        )
        .bind(id.0)
        .bind(second.0)
        .execute(&pool)
        .await
        .unwrap();
        let moved = r
            .accounts
            .sealed("alice", acme.id, second)
            .await
            .expect("read");
        assert!(
            r.open("alice", acme.id, second, &moved)
                .starts_with("did not open")
        );
    }

    /// The limit, and the database's own word on whose company a row may
    /// name: a writer that skipped every check still can't hang one
    /// account's number on another's company.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_company_holds_so_many_and_a_row_names_only_its_owners_company(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        for n in 0..MAX_ACCOUNTS_PER_COMPANY {
            r.add("alice", acme.id, &format!("no. {n}"), "1").await;
        }
        let id = CompanyAccountId::new();
        let e = r
            .accounts
            .create(
                "alice",
                acme.id,
                id,
                "one more",
                &r.seal("alice", acme.id, id, "1"),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&e, EmberTroveError::Validation(m) if m == TOO_MANY),
            "{e:?}"
        );
        // Another company of hers is not full.
        let other = r.company("alice", "Other").await;
        r.add("alice", other.id, "no.", "1").await;

        let raw = sqlx::query(
            "INSERT INTO company_accounts (id, company_id, owner_id, label, number, key_fingerprint) \
             VALUES (gen_random_uuid(), $1, 'bob', 'x', decode(repeat('ab', 40), 'hex'), 1)",
        )
        .bind(other.id.0)
        .execute(&pool)
        .await;
        assert!(raw.is_err(), "bob's row on alice's company was stored");
    }

    /// A company's account numbers go with it, and with its account.
    #[sqlx::test(migrations = "../migrations")]
    async fn deleting_a_company_takes_its_account_numbers(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let other = r.company("alice", "Other").await;
        r.add("alice", acme.id, "no.", NUMBER).await;
        r.add("alice", other.id, "no.", NUMBER).await;
        r.companies.delete("alice", acme.id).await.expect("delete");
        assert_eq!(
            count(&pool, "SELECT count(*) FROM company_accounts").await,
            1
        );
        assert_eq!(r.labels("alice", other.id).await, ["no."]);
    }

    #[allow(clippy::expect_used)]
    async fn snapshot(pool: &PgPool) -> BackupData {
        let mut tx = crate::backup::begin_snapshot(pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        serde_json::from_str(&serde_json::to_string(&data).expect("write")).expect("read back")
    }

    #[allow(clippy::expect_used)]
    async fn restore(pool: &PgPool, data: &BackupData) {
        let mut tx = pool.begin().await.expect("begin");
        crate::backup::restore_into(&mut tx, data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
    }

    /// Backup format 18 (owner decision, 2026-11-29): the archive holds
    /// the ciphertext and never the number, and a restore puts back
    /// exactly what it held, readable with the same key.
    #[sqlx::test(migrations = "../migrations")]
    async fn account_numbers_survive_a_backup_round_trip_as_ciphertext(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let bobco = r.company("bob", "Bobco").await;
        let id = r.add("alice", acme.id, "Customer no.", NUMBER).await;
        let bobs = r.add("bob", bobco.id, "Bob's", "B-1").await;

        let data = snapshot(&pool).await;
        let written = serde_json::to_string(&data).expect("write");
        assert!(!written.contains(NUMBER), "the archive holds a number");
        assert!(!written.contains("B-1\""));
        assert_eq!(data.company_accounts.as_ref().map(Vec::len), Some(2));

        // Since the backup: one changed, one removed, one added.
        r.accounts
            .update(
                "alice",
                acme.id,
                id,
                "Later",
                Some(&r.seal("alice", acme.id, id, "LATER")),
            )
            .await
            .expect("change");
        r.accounts
            .remove("bob", bobco.id, bobs)
            .await
            .expect("remove");
        r.add("alice", acme.id, "Added later", "X").await;

        restore(&pool, &data).await;
        assert_eq!(r.labels("alice", acme.id).await, ["Customer no."]);
        let back = r.accounts.sealed("alice", acme.id, id).await.expect("read");
        assert_eq!(r.open("alice", acme.id, id, &back), NUMBER);
        let back = r
            .accounts
            .sealed("bob", bobco.id, bobs)
            .await
            .expect("read");
        assert_eq!(r.open("bob", bobco.id, bobs, &back), "B-1");
    }

    /// SECURITY: an archive is a file someone can edit. A record that
    /// puts one account's number on another's company does not come
    /// back, whichever account it says it is of, nor one on a company
    /// the archive does not hold; and ciphertext re-labelled as another
    /// row's does not open there. The restore itself goes through.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_leaves_out_an_account_number_across_accounts(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;
        let bobco = r.company("bob", "Bobco").await;
        let id = r.add("alice", acme.id, "Customer no.", NUMBER).await;
        let mut data = snapshot(&pool).await;
        let honest = data.company_accounts.clone().expect("accounts");
        let forged = |company: CompanyId, owner: &str| AccountRecord {
            id: CompanyAccountId::new(),
            company_id: company,
            owner_id: owner.to_string(),
            ..honest[0].clone()
        };
        // Alice's ciphertext, said to be Bob's row on Bob's company.
        let relabelled = forged(bobco.id, "bob");
        data.company_accounts = Some(vec![
            forged(bobco.id, "alice"),
            forged(acme.id, "bob"),
            forged(CompanyId(Uuid::new_v4()), "alice"),
            relabelled.clone(),
            honest[0].clone(),
        ]);

        restore(&pool, &data).await;
        assert_eq!(r.labels("alice", acme.id).await, ["Customer no."]);
        let back = r.accounts.sealed("alice", acme.id, id).await.expect("read");
        assert_eq!(r.open("alice", acme.id, id, &back), NUMBER);
        // The re-labelled one is a row of Bob's now, and tells him nothing.
        assert_eq!(r.labels("bob", bobco.id).await, ["Customer no."]);
        let theirs = r
            .accounts
            .sealed("bob", bobco.id, relabelled.id)
            .await
            .expect("read");
        assert!(
            r.open("bob", bobco.id, relabelled.id, &theirs)
                .starts_with("did not open")
        );
    }

    /// An archive from before format 18 never held an account number.
    /// Replacing the companies takes the live ones with them: they are
    /// put back where their company is there afterwards, and nowhere
    /// else. One from before companies leaves everything as it is.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_older_archive_keeps_the_live_account_numbers_that_still_fit(pool: PgPool) {
        let r = repos(&pool);
        let acme = r.company("alice", "Acme").await;

        // Format 17: companies, and no account numbers.
        let mut older = snapshot(&pool).await;
        older.company_accounts = None;

        // Since then: a number on Acme, and one on a company made later.
        let later = r.company("alice", "Later").await;
        let id = r.add("alice", acme.id, "Customer no.", NUMBER).await;
        r.add("alice", later.id, "no.", "1").await;

        restore(&pool, &older).await;
        assert_eq!(r.labels("alice", acme.id).await, ["Customer no."]);
        assert_eq!(
            count(&pool, "SELECT count(*) FROM company_accounts").await,
            1
        );
        let back = r.accounts.sealed("alice", acme.id, id).await.expect("read");
        assert_eq!(r.open("alice", acme.id, id, &back), NUMBER);

        // From before companies (format 15): they stay, and so do theirs.
        let mut oldest = older.clone();
        oldest.companies = None;
        oldest.person_companies = None;
        restore(&pool, &oldest).await;
        assert_eq!(r.labels("alice", acme.id).await, ["Customer no."]);

        // An archive that says "none" empties them.
        let mut none = older;
        none.company_accounts = Some(Vec::new());
        restore(&pool, &none).await;
        assert_eq!(
            count(&pool, "SELECT count(*) FROM company_accounts").await,
            0
        );
    }

    /// The key rotation (2026-12-05): every row the previous key made, in
    /// every account, is sealed again under the new key for the same
    /// place; another key's rows and the new key's are left alone, and
    /// so is `updated_at`. A row that changed after it was read is not
    /// written over, and bytes that don't open are kept and counted.
    #[allow(clippy::expect_used)]
    #[sqlx::test(migrations = "../migrations")]
    async fn a_rotation_moves_the_previous_keys_numbers_to_the_new_key(pool: PgPool) {
        use crate::data_key::Keyring;
        use crate::key_rotation::{KeyCounts, Rotated, counts, rotate};
        const NEW: &str = "ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        const OTHER: &str = "aa0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

        let old = repos(&pool);
        let acme = old.company("alice", "Acme").await;
        let bobco = old.company("bob", "Bobco").await;
        let a = old.add("alice", acme.id, "Customer no.", NUMBER).await;
        let b = old.add("bob", bobco.id, "Member", "M-77").await;
        // A row of another installation's key, and one whose bytes were
        // moved from another row (the previous key's, but not for here).
        let stranger = Repos {
            key: DataKey::from_hex(OTHER).expect("key"),
            ..repos(&pool)
        };
        let c = stranger.add("alice", acme.id, "Elsewhere", "E-1").await;
        let moved = old.add("alice", acme.id, "Moved", "X-1").await;
        sqlx::query(
            "UPDATE company_accounts SET number = (SELECT number FROM company_accounts WHERE id = $1) \
             WHERE id = $2",
        )
        .bind(b.0)
        .bind(moved.0)
        .execute(&pool)
        .await
        .expect("move bytes");
        let stamp = |id: CompanyAccountId| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, common::when::Timestamp>(
                    "SELECT updated_at FROM company_accounts WHERE id = $1",
                )
                .bind(id.0)
                .fetch_one(&pool)
                .await
                .expect("stamp")
            }
        };
        let before = stamp(a).await;

        let keys = Keyring::new(
            DataKey::from_hex(NEW).expect("key"),
            Some(DataKey::from_hex(KEY).expect("key")),
        )
        .expect("keys");
        assert_eq!(
            counts(&pool, &keys).await.expect("counts"),
            KeyCounts {
                current: 0,
                previous: 3,
                other: 1
            }
        );
        assert_eq!(
            rotate(&pool, &keys).await.expect("rotate"),
            Rotated {
                rotated: 2,
                unopened: 1,
                changed: 0
            }
        );
        assert_eq!(
            counts(&pool, &keys).await.expect("counts"),
            KeyCounts {
                current: 2,
                previous: 1,
                other: 1
            }
        );

        // The new key alone opens them, each for its own place only.
        let new = Repos {
            key: DataKey::from_hex(NEW).expect("key"),
            ..repos(&pool)
        };
        let read = |owner: &'static str, company: CompanyId, id: CompanyAccountId| {
            let new = &new;
            async move {
                let s = new
                    .accounts
                    .sealed(owner, company, id)
                    .await
                    .expect("sealed");
                assert_eq!(s.key_fingerprint, new.key.fingerprint());
                new.open(owner, company, id, &s)
            }
        };
        assert_eq!(read("alice", acme.id, a).await, NUMBER);
        assert_eq!(read("bob", bobco.id, b).await, "M-77");
        assert_eq!(stamp(a).await, before, "re-encrypting is not an edit");
        let elsewhere = new.accounts.sealed("alice", acme.id, c).await.expect("c");
        assert_eq!(elsewhere.key_fingerprint, stranger.key.fingerprint());

        // Run again: nothing left that opens; the moved bytes stay put.
        assert_eq!(
            rotate(&pool, &keys).await.expect("again"),
            Rotated {
                rotated: 0,
                unopened: 1,
                changed: 0
            }
        );

        // A row changed after it was read is left to that change.
        let fresh = old.add("alice", acme.id, "Fresh", "F-1").await;
        let read_then = old
            .accounts
            .sealed("alice", acme.id, fresh)
            .await
            .expect("f");
        let edited = old.seal("alice", acme.id, fresh, "F-2");
        old.accounts
            .update("alice", acme.id, fresh, "Fresh", Some(&edited))
            .await
            .expect("edit");
        let resealed = new.seal("alice", acme.id, fresh, "F-1");
        let as_read =
            |company, owner: &str, sealed: &Sealed| crate::repo::company_account::StoredNumber {
                id: fresh,
                company_id: company,
                owner_id: owner.to_string(),
                sealed: sealed.clone(),
            };
        assert!(
            !crate::repo::company_account::reseal(
                &pool,
                &as_read(acme.id, "alice", &read_then),
                &resealed
            )
            .await
            .expect("reseal")
        );
        // Nor is a row written whose place is not the one it was read and
        // sealed for (a restore in between): its bytes and key match.
        let now = old
            .accounts
            .sealed("alice", acme.id, fresh)
            .await
            .expect("now");
        for (company, owner) in [(bobco.id, "alice"), (acme.id, "bob")] {
            assert!(
                !crate::repo::company_account::reseal(
                    &pool,
                    &as_read(company, owner, &now),
                    &resealed
                )
                .await
                .expect("reseal")
            );
        }
        // Read as it is, it is written.
        let again = new.seal("alice", acme.id, fresh, "F-2");
        assert!(
            crate::repo::company_account::reseal(&pool, &as_read(acme.id, "alice", &now), &again)
                .await
                .expect("reseal")
        );
        let kept = new
            .accounts
            .sealed("alice", acme.id, fresh)
            .await
            .expect("kept");
        assert_eq!(new.open("alice", acme.id, fresh, &kept), "F-2");

        // Without a previous key there is nothing to rotate from.
        let alone = Keyring::new(DataKey::from_hex(NEW).expect("key"), None).expect("keys");
        assert!(rotate(&pool, &alone).await.is_err());
    }
}

// ── Events (S11a, #379) ───────────────────────────────────────────────────────

mod event_tests {
    use super::*;
    use crate::repo::event::{EVENT_NOT_FOUND, EventRepo, PgEventRepo, Seen};
    use common::backup::BackupData;
    use common::event::{Event, EventInput};
    use common::id::{EventId, NodeId};
    use common::when::{Date, TimeOfDay};

    #[allow(clippy::expect_used)]
    fn day(d: u32) -> Date {
        common::when::ymd(2026, 12, d).expect("a day")
    }

    fn input(title: &str, d: u32, node: Option<NodeId>) -> EventInput {
        EventInput {
            title: title.to_string(),
            on_day: day(d),
            at_time: None,
            label: None,
            body: None,
            node_id: node,
        }
    }

    /// A Project of `owner`'s, with their Owner grant.
    async fn project(pool: &PgPool, owner: &str, title: &str) -> NodeId {
        let id = NodeId(insert_raw_node(pool, owner, "project", title, "").await);
        own(pool, id, owner).await;
        id
    }

    #[allow(clippy::expect_used)]
    async fn make(repo: &PgEventRepo, owner: &str, i: EventInput) -> Event {
        repo.create(owner, &i).await.expect("create event")
    }

    #[allow(clippy::expect_used)]
    async fn titles(repo: &PgEventRepo, subject: &str) -> Vec<(String, bool)> {
        repo.list(subject, day(1), day(31))
            .await
            .expect("list")
            .events
            .into_iter()
            .map(|e| (e.event.title, e.may_edit))
            .collect()
    }

    #[allow(clippy::expect_used)]
    async fn count(pool: &PgPool, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(pool)
            .await
            .expect("count")
    }

    fn private(owner: &str) -> Seen<'_> {
        Seen {
            node: None,
            private_to: Some(owner),
        }
    }

    fn on(node: NodeId) -> Seen<'static> {
        Seen {
            node: Some(node),
            private_to: None,
        }
    }

    /// S12b: the SQL for "is a milestone" is `common::plan::is_milestone`,
    /// for every label the API stores (`normalize` trims one) and for a
    /// NULL.
    #[sqlx::test(migrations = "../migrations")]
    async fn the_sql_for_a_milestone_is_the_shared_rule(pool: PgPool) {
        let labels = [
            "milestone",
            "Milestone",
            "MILESTONE",
            "mIlEsToNe",
            "milestones",
            "mile stone",
            "a milestone",
            "deadline",
            // Not ASCII: a dotted capital I and a dotless i are other letters.
            "M\u{130}LESTONE",
            "m\u{131}lestone",
            "",
        ];
        let sql = format!(
            "SELECT {}",
            crate::repo::event::is_milestone_sql("$1::text")
        );
        for label in labels {
            let said: bool = sqlx::query_scalar(&sql)
                .bind(label)
                .fetch_one(&pool)
                .await
                .expect("ask");
            assert_eq!(said, common::plan::is_milestone(Some(label)), "{label:?}");
            // With spaces round it, as an archive may hold it.
            let spaced = format!("  {label} ");
            let said: bool = sqlx::query_scalar(&sql)
                .bind(&spaced)
                .fetch_one(&pool)
                .await
                .expect("ask");
            assert_eq!(
                said,
                common::plan::is_milestone(Some(&spaced)),
                "{spaced:?}"
            );
        }
        let null: bool = sqlx::query_scalar(&sql)
            .bind(None::<String>)
            .fetch_one(&pool)
            .await
            .expect("ask");
        assert!(!null && !common::plan::is_milestone(None));
    }

    /// S12b: each node's next milestone is its earliest one from the day
    /// asked, a day with no time before a time. SECURITY: only the nodes
    /// asked for are answered, and never an event on no node.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_nodes_next_milestone_is_its_earliest_from_the_day_asked(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let mine = project(&pool, "ann", "Mine").await;
        let other = project(&pool, "ann", "Other").await;
        let theirs = project(&pool, "bob", "Theirs").await;
        let bare = project(&pool, "ann", "No milestones").await;
        let labelled =
            |title: &str, d: u32, at: Option<(u32, u32)>, label: Option<&str>, node| EventInput {
                at_time: at.and_then(|(h, m)| TimeOfDay::from_hms(h, m, 0)),
                label: label.map(str::to_string),
                ..input(title, d, node)
            };
        for i in [
            labelled("Past", 2, None, Some("milestone"), Some(mine)),
            labelled("Timed", 10, Some((9, 0)), Some("milestone"), Some(mine)),
            labelled("All day", 10, None, Some("Milestone"), Some(mine)),
            labelled("Later", 20, None, Some("milestone"), Some(mine)),
            labelled("Not one", 6, None, Some("deadline"), Some(mine)),
            labelled("Unlabelled", 7, None, None, Some(mine)),
            labelled("Other's", 15, None, Some("milestone"), Some(other)),
            labelled("Only an event", 8, None, None, Some(bare)),
            labelled("Private", 6, None, Some("milestone"), None),
        ] {
            make(&repo, "ann", i).await;
        }
        make(
            &repo,
            "bob",
            labelled("Bob's", 6, None, Some("milestone"), Some(theirs)),
        )
        .await;

        let read = |nodes: Vec<NodeId>, from: u32| {
            let repo = &repo;
            async move {
                let mut got: Vec<(NodeId, String, Date)> = repo
                    .next_milestones(&nodes, day(from))
                    .await
                    .expect("read")
                    .into_iter()
                    .map(|(n, m)| (n, m.title, m.on_day))
                    .collect();
                got.sort_by_key(|(_, title, _)| title.clone());
                got
            }
        };
        assert_eq!(
            read(vec![mine, other, bare], 5).await,
            [
                (mine, "All day".to_string(), day(10)),
                (other, "Other's".to_string(), day(15)),
            ]
        );
        // The day asked counts: on it, not after it.
        assert_eq!(read(vec![mine], 10).await[0].1, "All day");
        assert_eq!(read(vec![mine], 11).await[0].1, "Later");
        assert_eq!(read(vec![mine], 2).await[0].1, "Past");
        assert!(read(vec![mine], 21).await.is_empty());
        // Only what was asked for: no other node's, and no private one.
        assert_eq!(read(vec![theirs], 1).await[0].1, "Bob's");
        assert!(read(vec![bare], 1).await.is_empty());
        assert!(read(vec![], 1).await.is_empty());
    }

    /// SECURITY: a person's calendar holds their own private events and
    /// the events on nodes they own or were given, marked with whether
    /// they may change each. Never another account's private event, and
    /// never an event on a node they hold nothing on, whoever made it.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_calendar_holds_ones_own_events_and_those_on_nodes_one_can_see(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let alices = project(&pool, "alice", "Alice's").await;
        let shared = project(&pool, "alice", "Shared").await;
        let viewed = project(&pool, "alice", "Viewed").await;
        grant(&pool, shared, "bob", "editor").await;
        grant(&pool, viewed, "bob", "viewer").await;

        make(&repo, "alice", input("alice private", 3, None)).await;
        make(&repo, "bob", input("bob private", 2, None)).await;
        make(&repo, "alice", input("on alice's", 4, Some(alices))).await;
        make(&repo, "alice", input("on shared", 5, Some(shared))).await;
        make(&repo, "alice", input("on viewed", 6, Some(viewed))).await;
        // Bob made this one where he no longer holds anything.
        make(&repo, "bob", input("bob's on alice's", 7, Some(alices))).await;
        // Outside the window.
        make(&repo, "bob", input("next year", 1, None)).await;
        sqlx::query("UPDATE events SET on_day = '2027-06-01' WHERE title = 'next year'")
            .execute(&pool)
            .await
            .unwrap();

        let t = |s: &str, e: bool| (s.to_string(), e);
        assert_eq!(
            titles(&repo, "bob").await,
            [
                t("bob private", true),
                t("on shared", true),
                t("on viewed", false)
            ]
        );
        assert_eq!(
            titles(&repo, "alice").await,
            [
                t("alice private", true),
                t("on alice's", true),
                t("on shared", true),
                t("on viewed", true),
                t("bob's on alice's", true),
            ]
        );
        assert_eq!(titles(&repo, "carol").await, []);

        // A node's own list: for a reader the route let in.
        let of_viewed = repo.list_for_node(viewed, "bob", false).await.unwrap();
        assert_eq!(of_viewed.events.len(), 1);
        assert!(!of_viewed.events[0].may_edit);
        assert!(!of_viewed.may_add, "a viewer adds nothing");
        assert!(
            repo.list_for_node(shared, "bob", false)
                .await
                .unwrap()
                .may_add
        );
        assert!(repo.list("bob", day(1), day(31)).await.unwrap().may_add);
        // An editor of a node that is no Project or Area adds none there.
        let article = NodeId(insert_raw_node(&pool, "alice", "article", "An article", "").await);
        own(&pool, article, "alice").await;
        assert!(
            !repo
                .list_for_node(article, "alice", false)
                .await
                .unwrap()
                .may_add
        );
        assert!(
            !repo
                .list_for_node(article, "an-admin", true)
                .await
                .unwrap()
                .may_add
        );
        assert_eq!(of_viewed.events[0].node_title.as_deref(), Some("Viewed"));
        let as_admin = repo.list_for_node(viewed, "an-admin", true).await.unwrap();
        assert!(as_admin.events[0].may_edit);
        assert!(as_admin.may_add);
        let of_alices = repo.list_for_node(alices, "alice", false).await.unwrap();
        let listed: Vec<&str> = of_alices
            .events
            .iter()
            .map(|e| e.event.title.as_str())
            .collect();
        assert_eq!(listed, ["on alice's", "bob's on alice's"]);
    }

    /// #453: every read of an event says its node's kind beside its
    /// title (the Agenda offers a Project's prep sheet), and a private
    /// event has none.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_events_node_kind_rides_with_its_title(pool: PgPool) {
        use common::node::NodeType;
        let repo = PgEventRepo::new(pool.clone());
        let p = project(&pool, "alice", "A project").await;
        let a = NodeId(insert_raw_node(&pool, "alice", "area", "An area", "").await);
        own(&pool, a, "alice").await;
        let on_p = make(&repo, "alice", input("on the project", 3, Some(p))).await;
        make(&repo, "alice", input("on the area", 4, Some(a))).await;
        make(&repo, "alice", input("private", 5, None)).await;

        let kinds: Vec<(String, Option<NodeType>)> = repo
            .list("alice", day(1), day(31))
            .await
            .unwrap()
            .events
            .into_iter()
            .map(|e| (e.event.title, e.node_kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("on the project".to_string(), Some(NodeType::Project)),
                ("on the area".to_string(), Some(NodeType::Area)),
                ("private".to_string(), None),
            ]
        );
        let of_area = repo.list_for_node(a, "alice", false).await.unwrap();
        assert_eq!(of_area.events[0].node_kind, Some(NodeType::Area));
        let stored = repo.get(on_p.id).await.unwrap();
        assert_eq!(stored.node_kind, Some(NodeType::Project));
    }

    /// Order: by day, then events with no time, then by time. A time is
    /// kept as written and an event reads back as it was stored.
    #[sqlx::test(migrations = "../migrations")]
    async fn events_come_in_calendar_order_and_keep_their_day_and_time_as_written(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let at = |h, m| TimeOfDay::from_hms(h, m, 0);
        for (title, d, time) in [
            ("late", 2, at(23, 59)),
            ("early", 2, at(0, 0)),
            ("all day", 2, None),
            ("the day before", 1, at(12, 0)),
        ] {
            make(
                &repo,
                "alice",
                EventInput {
                    at_time: time,
                    label: Some("appointment".to_string()),
                    body: Some("two\nlines".to_string()),
                    ..input(title, d, None)
                },
            )
            .await;
        }
        let list = repo.list("alice", day(1), day(2)).await.unwrap();
        let order: Vec<&str> = list.events.iter().map(|e| e.event.title.as_str()).collect();
        assert_eq!(order, ["the day before", "all day", "early", "late"]);
        assert!(!list.more);
        let late = &list.events[3].event;
        assert_eq!((late.on_day, late.at_time), (day(2), at(23, 59)));
        assert_eq!(late.label.as_deref(), Some("appointment"));
        assert_eq!(late.body.as_deref(), Some("two\nlines"));
        assert_eq!(repo.get(late.id).await.unwrap().event, *late);
        assert_eq!(repo.get(late.id).await.unwrap().node_owner, None);

        // The window's ends are included, and nothing outside it.
        assert_eq!(
            repo.list("alice", day(2), day(2))
                .await
                .unwrap()
                .events
                .len(),
            3
        );
        assert_eq!(
            repo.list("alice", day(3), day(9))
                .await
                .unwrap()
                .events
                .len(),
            0
        );
    }

    /// A save lands only on the version it was read at, and only on an
    /// event that is still where the rights check saw it.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_save_lands_only_on_the_event_as_it_was_read_and_checked(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let a = project(&pool, "alice", "A").await;
        let b = project(&pool, "alice", "B").await;
        let read = make(&repo, "alice", input("Review", 1, Some(a))).await;

        // Moved to B by someone else since the check.
        let moved = repo
            .update(
                read.id,
                on(a),
                &input("Review", 1, Some(b)),
                read.updated_at,
            )
            .await
            .unwrap();
        assert!(moved.updated_at > read.updated_at);
        assert_eq!(
            repo.get(read.id).await.unwrap().node_owner.as_deref(),
            Some("alice")
        );

        // The old version: refused, whatever the check saw.
        let stale = repo
            .update(read.id, on(b), &input("Stale", 2, Some(b)), read.updated_at)
            .await
            .unwrap_err();
        assert!(
            matches!(stale, EmberTroveError::PreconditionFailed(_)),
            "{stale:?}"
        );
        // The current version, but checked against the node it has left:
        // the rights that were checked are not the rights that count.
        let elsewhere = repo
            .update(
                read.id,
                on(a),
                &input("Stale", 2, Some(a)),
                moved.updated_at,
            )
            .await
            .unwrap_err();
        assert!(matches!(elsewhere, EmberTroveError::PreconditionFailed(_)));
        // Nor as a private event of anyone's.
        for who in ["alice", "bob"] {
            let e = repo
                .update(
                    read.id,
                    private(who),
                    &input("Mine", 2, None),
                    moved.updated_at,
                )
                .await
                .unwrap_err();
            assert!(!matches!(e, EmberTroveError::Internal(_)), "{e:?}");
            assert!(repo.delete(read.id, private(who)).await.is_err());
        }
        assert!(repo.delete(read.id, on(a)).await.is_err());
        assert_eq!(repo.get(read.id).await.unwrap().event, moved);

        // A private event: only as its owner's.
        let mine = make(&repo, "alice", input("Dentist", 3, None)).await;
        let not_bobs = repo
            .update(
                mine.id,
                private("bob"),
                &input("Bob's", 3, None),
                mine.updated_at,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&not_bobs, EmberTroveError::NotFound(m) if m == EVENT_NOT_FOUND),
            "another account's private event is missing, not changed: {not_bobs:?}"
        );
        assert!(repo.delete(mine.id, private("bob")).await.is_err());
        let saved = repo
            .update(
                mine.id,
                private("alice"),
                &input("Dentist!", 3, None),
                mine.updated_at,
            )
            .await
            .unwrap();
        assert_eq!(saved.title, "Dentist!");
        assert_eq!(saved.created_at, mine.created_at);
        repo.delete(mine.id, private("alice")).await.unwrap();
        let gone = repo.get(mine.id).await.unwrap_err();
        assert!(matches!(gone, EmberTroveError::NotFound(_)));

        // A node that is gone: said as a missing node, not a 500.
        let nowhere = NodeId(uuid::Uuid::new_v4());
        for e in [
            repo.create("alice", &input("x", 1, Some(nowhere)))
                .await
                .unwrap_err(),
            repo.update(
                read.id,
                on(b),
                &input("x", 1, Some(nowhere)),
                moved.updated_at,
            )
            .await
            .unwrap_err(),
        ] {
            assert!(matches!(e, EmberTroveError::NotFound(_)), "{e:?}");
        }
    }

    /// With its node goes the event; one on no node stays. The table's
    /// CHECKs hold the limits a save is given.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_event_goes_with_its_node_and_the_table_holds_the_limits(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let a = project(&pool, "alice", "A").await;
        make(&repo, "alice", input("on the node", 1, Some(a))).await;
        make(&repo, "alice", input("on no node", 1, None)).await;
        sqlx::query("DELETE FROM nodes WHERE id = $1")
            .bind(a.0)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(titles(&repo, "alice").await.len(), 1);
        assert_eq!(count(&pool, "SELECT count(*) FROM events").await, 1);

        for (title, label, body) in [
            ("", None, None),
            ("x", Some(""), None),
            ("x", None, Some("")),
        ] {
            let refused = sqlx::query(
                "INSERT INTO events (owner_id, title, on_day, label, body) \
                 VALUES ('alice', $1, '2026-12-01', $2, $3)",
            )
            .bind(title)
            .bind(label)
            .bind(body)
            .execute(&pool)
            .await;
            assert!(refused.is_err(), "{title:?} {label:?} {body:?}");
        }
        // The limits in characters, as `common::event` counts them.
        let longest = EventInput {
            label: Some("é".repeat(common::event::MAX_LABEL)),
            body: Some("é".repeat(common::event::MAX_BODY)),
            ..input(&"é".repeat(common::event::MAX_TITLE), 1, None)
        };
        make(&repo, "alice", longest).await;
    }

    #[allow(clippy::expect_used)]
    async fn snapshot(pool: &PgPool) -> BackupData {
        let mut tx = crate::backup::begin_snapshot(pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        serde_json::from_str(&serde_json::to_string(&data).expect("write")).expect("read back")
    }

    #[allow(clippy::expect_used)]
    async fn restore(pool: &PgPool, data: &BackupData) {
        let mut tx = pool.begin().await.expect("begin");
        crate::backup::restore_into(&mut tx, data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
    }

    #[allow(clippy::expect_used)]
    async fn all(pool: &PgPool) -> Vec<Event> {
        let mut found = PgEventRepo::new(pool.clone())
            .list_all()
            .await
            .expect("list all");
        found.sort_by_key(|e| e.id);
        found
    }

    /// Backup format 19: an archive holds every event, on a node or on
    /// none, and a restore puts back exactly those, replacing what was
    /// there.
    #[sqlx::test(migrations = "../migrations")]
    async fn events_come_back_from_a_backup_exactly_as_they_were(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let a = project(&pool, "alice", "A").await;
        make(
            &repo,
            "bob",
            EventInput {
                at_time: TimeOfDay::from_hms(9, 30, 0),
                label: Some("milestone".to_string()),
                body: Some("notes".to_string()),
                ..input("on a node", 1, Some(a))
            },
        )
        .await;
        make(&repo, "alice", input("private", 2, None)).await;
        let before = all(&pool).await;
        let archive = snapshot(&pool).await;
        assert_eq!(archive.events.as_ref().map(Vec::len), Some(2));

        // Since the backup: one changed, one deleted, two made.
        sqlx::query("UPDATE events SET title = 'changed' WHERE title = 'private'")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM events WHERE title = 'on a node'")
            .execute(&pool)
            .await
            .unwrap();
        make(&repo, "alice", input("made later", 3, None)).await;
        make(&repo, "alice", input("made later on the node", 3, Some(a))).await;

        restore(&pool, &archive).await;
        assert_eq!(all(&pool).await, before);

        // An event the archive names on a node it does not hold is left
        // out; the same id twice comes back once.
        let mut edited = archive.clone();
        let mut stray = before[0].clone();
        stray.id = EventId(uuid::Uuid::new_v4());
        stray.node_id = Some(NodeId(uuid::Uuid::new_v4()));
        let events = edited.events.as_mut().unwrap();
        events.push(stray);
        events.push(before[0].clone());
        restore(&pool, &edited).await;
        assert_eq!(all(&pool).await, before);
    }

    /// An archive from before format 19 never held an event. Replacing
    /// the nodes takes the live events on them: they are put back where
    /// their node is there afterwards, and those on no node stay.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_older_archive_keeps_the_live_events_that_still_fit(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let kept = project(&pool, "alice", "Kept").await;
        let mut older = snapshot(&pool).await;
        older.events = None;

        // Since then: a node the archive doesn't hold, and three events.
        let later = project(&pool, "alice", "Later").await;
        let on_kept = make(&repo, "alice", input("on kept", 1, Some(kept))).await;
        let private = make(&repo, "bob", input("private", 2, None)).await;
        make(&repo, "alice", input("on later", 3, Some(later))).await;

        restore(&pool, &older).await;
        let mut expected = vec![on_kept, private];
        expected.sort_by_key(|e| e.id);
        assert_eq!(all(&pool).await, expected, "as they were, dates included");

        // An archive that says "none" empties them.
        let mut none = older;
        none.events = Some(Vec::new());
        restore(&pool, &none).await;
        assert_eq!(count(&pool, "SELECT count(*) FROM events").await, 0);
    }

    #[allow(clippy::expect_used)]
    async fn a_person(pool: &PgPool, owner: &str, name: &str) -> common::person::Person {
        use crate::repo::person::{PersonRepo, PgPersonRepo};
        PgPersonRepo::new(pool.clone())
            .create(
                owner,
                &common::person::PersonInput {
                    display_name: name.into(),
                    ..Default::default()
                },
            )
            .await
            .expect("person")
    }

    fn names(people: &[common::event::EventPerson]) -> Vec<&str> {
        people.iter().map(|p| p.display_name.as_str()).collect()
    }

    /// SECURITY (owner decision, 2026-11-30): the People an event names
    /// are each account's own. Two readers of one shared event name
    /// their own and are answered their own, in every read; nobody names
    /// another account's person, whose id reads as a missing one.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_events_people_are_each_accounts_own_in_every_read(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let shared = project(&pool, "alice", "Shared").await;
        grant(&pool, shared, "bob", "editor").await;
        let event = make(&repo, "alice", input("Review", 5, Some(shared))).await;
        let ada = a_person(&pool, "alice", "Ada").await;
        let abe = a_person(&pool, "alice", "Abe").await;
        let bea = a_person(&pool, "bob", "Bea").await;

        assert_eq!(
            names(&repo.add_person(event.id, ada.id, "alice").await.unwrap()),
            ["Ada"]
        );
        // By name; a repeat changes nothing.
        assert_eq!(
            names(&repo.add_person(event.id, abe.id, "alice").await.unwrap()),
            ["Abe", "Ada"]
        );
        assert_eq!(
            names(&repo.add_person(event.id, abe.id, "alice").await.unwrap()),
            ["Abe", "Ada"]
        );
        assert_eq!(
            names(&repo.add_person(event.id, bea.id, "bob").await.unwrap()),
            ["Bea"]
        );

        // Each is answered their own, on the event, its node's list and
        // their calendar; a third account and an admin nobody's.
        for (who, theirs) in [
            ("alice", vec!["Abe", "Ada"]),
            ("bob", vec!["Bea"]),
            ("carol", vec![]),
        ] {
            assert_eq!(names(&repo.people_of(event.id, who).await.unwrap()), theirs);
            let of_node = repo
                .list_for_node(shared, who, who == "carol")
                .await
                .unwrap();
            assert_eq!(
                names(&of_node.events[0].people),
                theirs,
                "{who}, the node's list"
            );
        }
        for (who, theirs) in [("alice", vec!["Abe", "Ada"]), ("bob", vec!["Bea"])] {
            let calendar = repo.list(who, day(1), day(31)).await.unwrap();
            assert_eq!(
                names(&calendar.events[0].people),
                theirs,
                "{who}, the calendar"
            );
        }

        // SECURITY: another account's person, and one that doesn't
        // exist: one answer, and no row.
        let missing = common::id::PersonId(uuid::Uuid::new_v4());
        let mut said = Vec::new();
        for person in [bea.id, missing] {
            let e = repo
                .add_person(event.id, person, "alice")
                .await
                .unwrap_err();
            assert!(matches!(e, EmberTroveError::NotFound(_)), "{e:?}");
            said.push(e.to_string());
            // Nor taken off by someone who does not name them.
            let e = repo
                .remove_person(event.id, person, "alice")
                .await
                .unwrap_err();
            assert!(matches!(e, EmberTroveError::NotFound(_)), "{e:?}");
            said.push(e.to_string());
        }
        assert!(said.iter().all(|s| s == &said[0]), "{said:?}");
        assert_eq!(
            names(&repo.people_of(event.id, "bob").await.unwrap()),
            ["Bea"]
        );
        // The database itself refuses one account's person under another's name.
        let forged = sqlx::query(
            "INSERT INTO event_people (event_id, person_id, owner_id) VALUES ($1, $2, 'alice')",
        )
        .bind(event.id.0)
        .bind(bea.id.0)
        .execute(&pool)
        .await;
        assert!(forged.is_err());

        // One's own comes off; with the person or the event, the row goes.
        assert_eq!(
            names(&repo.remove_person(event.id, abe.id, "alice").await.unwrap()),
            ["Ada"]
        );
        sqlx::query("DELETE FROM people WHERE id = $1")
            .bind(ada.id.0)
            .execute(&pool)
            .await
            .unwrap();
        assert!(repo.people_of(event.id, "alice").await.unwrap().is_empty());
        repo.delete(event.id, on(shared)).await.unwrap();
        assert_eq!(count(&pool, "SELECT count(*) FROM event_people").await, 0);
        // An event that is gone: said as a missing event, not a 500.
        let e = repo.add_person(event.id, bea.id, "bob").await.unwrap_err();
        assert!(
            matches!(&e, EmberTroveError::NotFound(m) if m == EVENT_NOT_FOUND),
            "{e:?}"
        );
    }

    /// One account names at most `MAX_PEOPLE_PER_EVENT` people on one
    /// event; another account's people there are not counted against it.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_event_names_a_bounded_number_of_each_accounts_people(pool: PgPool) {
        use common::event::{MAX_PEOPLE_PER_EVENT, TOO_MANY_PEOPLE};
        let repo = PgEventRepo::new(pool.clone());
        let shared = project(&pool, "alice", "Shared").await;
        grant(&pool, shared, "bob", "viewer").await;
        let event = make(&repo, "alice", input("Party", 5, Some(shared))).await;
        let mut last = None;
        for i in 0..MAX_PEOPLE_PER_EVENT {
            let p = a_person(&pool, "alice", &format!("Guest {i:02}")).await;
            repo.add_person(event.id, p.id, "alice").await.unwrap();
            last = Some(p.id);
        }
        let one_more = a_person(&pool, "alice", "One more").await;
        let e = repo
            .add_person(event.id, one_more.id, "alice")
            .await
            .unwrap_err();
        assert!(
            matches!(&e, EmberTroveError::Validation(m) if m == TOO_MANY_PEOPLE),
            "{e:?}"
        );
        // A repeat of one already there is still no refusal.
        repo.add_person(event.id, last.unwrap(), "alice")
            .await
            .unwrap();
        // Bob's are his own count.
        let bea = a_person(&pool, "bob", "Bea").await;
        assert_eq!(
            names(&repo.add_person(event.id, bea.id, "bob").await.unwrap()),
            ["Bea"]
        );
    }

    /// A merge of two people (S8c): the events the one who goes was
    /// named on name the kept person, once each, and nothing of another
    /// account's moves.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_moves_the_events_a_person_is_named_on(pool: PgPool) {
        use crate::repo::person::{PersonRepo, PgPersonRepo};
        let repo = PgEventRepo::new(pool.clone());
        let people = PgPersonRepo::new(pool.clone());
        let both = make(&repo, "alice", input("Both", 1, None)).await;
        let only_gone = make(&repo, "alice", input("Only the one who goes", 2, None)).await;
        let only_kept = make(&repo, "alice", input("Only the kept", 3, None)).await;
        let ada = a_person(&pool, "alice", "Ada").await;
        let abe = a_person(&pool, "alice", "Abe").await;
        let shared = project(&pool, "alice", "Shared").await;
        grant(&pool, shared, "bob", "viewer").await;
        let seen_by_bob = make(&repo, "alice", input("Seen by Bob", 4, Some(shared))).await;
        let bea = a_person(&pool, "bob", "Bea").await;
        for (event, person, owner) in [
            (both.id, ada.id, "alice"),
            (both.id, abe.id, "alice"),
            (only_gone.id, abe.id, "alice"),
            (only_kept.id, ada.id, "alice"),
            (seen_by_bob.id, abe.id, "alice"),
            (seen_by_bob.id, bea.id, "bob"),
        ] {
            repo.add_person(event, person, owner).await.unwrap();
        }

        let plan = people.merge_plan("alice", ada.id, abe.id).await.unwrap();
        people
            .merge("alice", ada.id, abe.id, &plan.token)
            .await
            .unwrap();

        for event in [both.id, only_gone.id, only_kept.id, seen_by_bob.id] {
            assert_eq!(
                names(&repo.people_of(event, "alice").await.unwrap()),
                ["Ada"],
                "the kept person, once"
            );
        }
        assert_eq!(
            names(&repo.people_of(seen_by_bob.id, "bob").await.unwrap()),
            ["Bea"]
        );
        // Nothing still names the one who went.
        assert_eq!(
            count(
                &pool,
                &format!(
                    "SELECT count(*) FROM event_people WHERE person_id = '{}'",
                    abe.id.0
                )
            )
            .await,
            0
        );
        assert_eq!(count(&pool, "SELECT count(*) FROM event_people").await, 5);
    }

    /// Backup format 20: the People events name come back as they were,
    /// each under its own account, and an older archive keeps the live
    /// ones whose event and person are both still there.
    #[sqlx::test(migrations = "../migrations")]
    async fn an_events_people_come_back_from_a_backup_and_survive_an_older_one(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let kept = project(&pool, "alice", "Kept").await;
        grant(&pool, kept, "bob", "viewer").await;
        let event = make(&repo, "alice", input("Review", 1, Some(kept))).await;
        let ada = a_person(&pool, "alice", "Ada").await;
        let bea = a_person(&pool, "bob", "Bea").await;
        repo.add_person(event.id, ada.id, "alice").await.unwrap();
        repo.add_person(event.id, bea.id, "bob").await.unwrap();

        let archive = snapshot(&pool).await;
        assert_eq!(archive.event_people.as_ref().map(Vec::len), Some(2));

        // Since the backup: one taken off, one added.
        let abe = a_person(&pool, "alice", "Abe").await;
        repo.remove_person(event.id, ada.id, "alice").await.unwrap();
        repo.add_person(event.id, abe.id, "alice").await.unwrap();
        restore(&pool, &archive).await;
        assert_eq!(
            names(&repo.people_of(event.id, "alice").await.unwrap()),
            ["Ada"]
        );
        assert_eq!(
            names(&repo.people_of(event.id, "bob").await.unwrap()),
            ["Bea"]
        );

        // SECURITY: an edited archive that puts Bob's person under
        // Alice's name brings back nothing for it.
        let mut edited = archive.clone();
        for row in edited.event_people.as_mut().unwrap() {
            row.owner_id = "alice".to_string();
        }
        restore(&pool, &edited).await;
        assert_eq!(
            names(&repo.people_of(event.id, "alice").await.unwrap()),
            ["Ada"]
        );
        assert!(repo.people_of(event.id, "bob").await.unwrap().is_empty());
        assert_eq!(count(&pool, "SELECT count(*) FROM event_people").await, 1);

        // An archive from before format 20: the live rows are kept where
        // both ends are there afterwards.
        restore(&pool, &archive).await;
        let mut older = archive.clone();
        older.event_people = None;
        let later = make(&repo, "alice", input("Made later", 2, None)).await;
        repo.add_person(later.id, ada.id, "alice").await.unwrap();
        restore(&pool, &older).await;
        assert_eq!(
            names(&repo.people_of(event.id, "alice").await.unwrap()),
            ["Ada"]
        );
        assert_eq!(
            names(&repo.people_of(event.id, "bob").await.unwrap()),
            ["Bea"]
        );
        // The later event is not in the archive, so its row has no event.
        assert_eq!(count(&pool, "SELECT count(*) FROM event_people").await, 2);

        // From before events at all (format 18): the events stay, and
        // their people with them.
        let mut oldest = older;
        oldest.events = None;
        restore(&pool, &oldest).await;
        assert_eq!(count(&pool, "SELECT count(*) FROM event_people").await, 2);
    }

    /// A capture becomes an event in one transaction: the capture goes
    /// and the event is made, or neither.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_capture_becomes_an_event_or_stays_a_capture(pool: PgPool) {
        use crate::repo::capture::{CaptureRepo, Destination, Made, PgCaptureRepo};
        let captures = PgCaptureRepo::new(pool.clone());
        let a = project(&pool, "alice", "A").await;
        let c = captures
            .create("alice", "Dentist", Default::default())
            .await
            .unwrap();
        // A node that is gone: nothing is made and the capture stays.
        let nowhere = NodeId(uuid::Uuid::new_v4());
        let failed = captures
            .convert(
                c.id,
                "alice",
                Destination::Event(input("Dentist", 1, Some(nowhere))),
            )
            .await;
        assert!(failed.is_err());
        assert_eq!(captures.list("alice").await.unwrap().len(), 1);
        assert_eq!(count(&pool, "SELECT count(*) FROM events").await, 0);
        // Someone else's capture: nothing is made.
        assert!(
            captures
                .convert(c.id, "bob", Destination::Event(input("Dentist", 1, None)))
                .await
                .is_err()
        );
        assert_eq!(count(&pool, "SELECT count(*) FROM events").await, 0);

        let made = captures
            .convert(
                c.id,
                "alice",
                Destination::Event(input("Dentist", 1, Some(a))),
            )
            .await
            .unwrap();
        let Made::Event(event) = made else {
            panic!("not an event")
        };
        assert_eq!((event.owner_id.as_str(), event.node_id), ("alice", Some(a)));
        assert!(captures.list("alice").await.unwrap().is_empty());
    }

    /// A person's page (2026-12-05): the events their owner named them on
    /// and can still see, by the calendar's rule. A share that ended
    /// hides the event; another account's naming of the same event, and
    /// another person, are not listed; an admin is not widened.
    #[allow(clippy::expect_used)]
    #[sqlx::test(migrations = "../migrations")]
    async fn a_persons_events_follow_the_calendars_rule_of_sight(pool: PgPool) {
        let repo = PgEventRepo::new(pool.clone());
        let theirs = project(&pool, "alice", "Alice's").await;
        let mine = project(&pool, "bob", "Bob's").await;
        grant(&pool, theirs, "bob", "viewer").await;
        let bea = a_person(&pool, "bob", "Bea").await;
        let ben = a_person(&pool, "bob", "Ben").await;
        let ada = a_person(&pool, "alice", "Ada").await;

        let private = make(&repo, "bob", input("Lunch", 9, None)).await;
        let shared = make(&repo, "alice", input("Review", 5, Some(theirs))).await;
        let own = make(&repo, "bob", input("Kickoff", 20, Some(mine))).await;
        let other = make(&repo, "bob", input("Ben only", 7, None)).await;
        for e in [&private, &shared, &own] {
            repo.add_person(e.id, bea.id, "bob").await.expect("name");
        }
        repo.add_person(other.id, ben.id, "bob")
            .await
            .expect("name");
        repo.add_person(shared.id, ada.id, "alice")
            .await
            .expect("name");

        let listed = |subject: &'static str, person: common::id::PersonId| {
            let repo = &repo;
            async move {
                repo.list_for_person(subject, person)
                    .await
                    .expect("list")
                    .events
                    .into_iter()
                    .map(|e| (e.event.title, e.people.len()))
                    .collect::<Vec<_>>()
            }
        };
        // In calendar order; each with the reader's own people only.
        assert_eq!(
            listed("bob", bea.id).await,
            [
                ("Review".into(), 1),
                ("Lunch".into(), 1),
                ("Kickoff".into(), 1)
            ]
        );
        assert_eq!(listed("bob", ben.id).await, [("Ben only".into(), 1)]);
        // Alice named Ada on the shared one; Bob's naming is not hers.
        assert_eq!(listed("alice", ada.id).await, [("Review".into(), 1)]);
        // Another account asking for Bob's person finds nothing, and so
        // does an admin: the subject is always a person.
        assert!(listed("alice", bea.id).await.is_empty());
        assert!(listed("an-admin", bea.id).await.is_empty());

        // The share ends: the event leaves Bob's list, the row stays.
        sqlx::query("DELETE FROM permissions WHERE node_id = $1 AND subject_id = 'bob'")
            .bind(theirs.0)
            .execute(&pool)
            .await
            .expect("revoke");
        assert_eq!(
            listed("bob", bea.id).await,
            [("Lunch".into(), 1), ("Kickoff".into(), 1)]
        );
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM event_people WHERE owner_id = 'bob'"
            )
            .await,
            4
        );
    }
}

// ── Birthdays (S11b, #383) ───────────────────────────────────────────────────

mod birthday_tests {
    use super::*;
    use crate::repo::person::{PersonRepo, PgPersonRepo};
    use common::birthday::Birthday;
    use common::person::PersonInput;
    use common::when::Date;

    fn born(month: u32, day: u32, year: Option<i32>) -> Option<Birthday> {
        Some(Birthday { month, day, year })
    }

    // Fixture helper; see `create_node`.
    #[allow(clippy::expect_used)]
    fn day(y: i32, m: u32, d: u32) -> Date {
        common::when::ymd(y, m, d).expect("a day")
    }

    fn named(name: &str, birthday: Option<Birthday>) -> PersonInput {
        PersonInput {
            display_name: name.into(),
            birthday,
            ..PersonInput::default()
        }
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_birthday_round_trips_with_and_without_its_year_and_is_cleared(pool: PgPool) {
        let repo = PgPersonRepo::new(pool.clone());
        let ada = repo
            .create("a", &named("Ada", born(12, 10, Some(1815))))
            .await
            .expect("create");
        assert_eq!(ada.birthday, born(12, 10, Some(1815)));
        assert_eq!(
            repo.get("a", ada.id).await.expect("get").birthday,
            ada.birthday
        );
        // Without a year, and the 29th of February.
        let ada = repo
            .update("a", ada.id, &named("Ada", born(2, 29, None)), None)
            .await
            .expect("update");
        assert_eq!(ada.birthday, born(2, 29, None));
        // The list and a membership's person carry it too.
        let listed = repo.list("a", None, 10).await.expect("list");
        assert_eq!(listed[0].birthday, born(2, 29, None));
        // Cleared.
        let ada = repo
            .update("a", ada.id, &named("Ada", None), None)
            .await
            .expect("clear");
        assert_eq!(ada.birthday, None);
        assert_eq!(
            scalar(
                &pool,
                "SELECT count(*) FROM people WHERE birth_month IS NOT NULL"
            )
            .await,
            0
        );
    }

    /// SECURITY: the read is bound to its owner. Another account's people
    /// are never in it, whoever asks.
    #[sqlx::test(migrations = "../migrations")]
    async fn birthdays_are_read_for_their_owner_alone(pool: PgPool) {
        let repo = PgPersonRepo::new(pool.clone());
        for (owner, name, b) in [
            ("alice", "Zed", born(12, 10, Some(1986))),
            ("alice", "Ada", born(12, 10, None)),
            ("alice", "No birthday", None),
            ("alice", "In June", born(6, 1, None)),
            ("bob", "Bob's own", born(12, 10, None)),
        ] {
            repo.create(owner, &named(name, b)).await.expect("a person");
        }
        let found = repo
            .birthdays("alice", day(2026, 12, 1), day(2026, 12, 31))
            .await
            .expect("alice's");
        let said: Vec<String> = found.iter().map(|b| b.words()).collect();
        assert_eq!(said, ["Ada", "Zed turns 40"]);
        assert!(found.iter().all(|b| b.on_day == day(2026, 12, 10)));
        let bobs = repo
            .birthdays("bob", day(2026, 12, 1), day(2026, 12, 31))
            .await
            .expect("bob's");
        assert_eq!(bobs.len(), 1);
        assert_eq!(bobs[0].display_name, "Bob's own");
        // An account with no people, and an admin's subject, find nothing
        // of anyone's.
        for nobody in ["carol", "f1eb2590-0091-70e4-d9b3-24e4a23d24d1"] {
            let none = repo
                .birthdays(nobody, day(2026, 1, 1), day(2026, 12, 31))
                .await
                .expect("nobody's");
            assert!(none.is_empty(), "{nobody}");
        }
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn a_leaplings_birthday_is_found_on_the_28th_in_a_year_without_a_29th(pool: PgPool) {
        let repo = PgPersonRepo::new(pool.clone());
        repo.create("a", &named("Leap", born(2, 29, Some(1996))))
            .await
            .expect("create");
        let in_2027 = repo
            .birthdays("a", day(2027, 2, 1), day(2027, 3, 31))
            .await
            .expect("2027");
        assert_eq!(in_2027.len(), 1);
        assert_eq!(
            (in_2027[0].on_day, in_2027[0].age),
            (day(2027, 2, 28), Some(31))
        );
        let in_2028 = repo
            .birthdays("a", day(2028, 2, 1), day(2028, 3, 31))
            .await
            .expect("2028");
        assert_eq!(in_2028[0].on_day, day(2028, 2, 29));
    }

    /// Migration 064 on a database at 063: three empty columns, and no
    /// person is otherwise touched. Then the checks, which say again what
    /// `Birthday::checked` says.
    #[sqlx::test(migrations = false)]
    async fn migration_064_adds_the_birthday_and_touches_no_person(pool: PgPool) {
        apply_migrations(&pool, |version| version < 64).await;
        for q in [
            "INSERT INTO people (owner_id, display_name, company) VALUES ('alice', 'Ada', 'Acme')",
            "INSERT INTO people (owner_id, display_name, notes) VALUES ('bob', 'Bea', 'n')",
        ] {
            sqlx::query(q).execute(&pool).await.expect("a person");
        }
        let checksum = "SELECT coalesce(md5(string_agg(\
             (to_jsonb(p) - 'birth_month' - 'birth_day' - 'birth_year')::text, '|' ORDER BY p.id)), '') \
             FROM people p";
        let before: String = sqlx::query_scalar(checksum)
            .fetch_one(&pool)
            .await
            .expect("before");

        apply_migrations(&pool, |version| version == 64).await;

        let after: String = sqlx::query_scalar(checksum)
            .fetch_one(&pool)
            .await
            .expect("after");
        assert_eq!(after, before, "a person changed: 064 only adds columns");
        assert_eq!(
            scalar(
                &pool,
                "SELECT count(*) FROM people WHERE birth_month IS NOT NULL \
                 OR birth_day IS NOT NULL OR birth_year IS NOT NULL"
            )
            .await,
            0
        );
        // What the table takes, as (month, day, year).
        let set = |m: Option<i16>, d: Option<i16>, y: Option<i16>| {
            let pool = pool.clone();
            async move {
                sqlx::query(
                    "UPDATE people SET birth_month = $1, birth_day = $2, birth_year = $3 \
                     WHERE display_name = 'Ada'",
                )
                .bind(m)
                .bind(d)
                .bind(y)
                .execute(&pool)
                .await
                .is_ok()
            }
        };
        for (m, d, y) in [
            (Some(3), Some(14), None),
            (Some(3), Some(14), Some(1980)),
            (Some(2), Some(29), None),
            (Some(2), Some(29), Some(1996)),
            (Some(2), Some(29), Some(2000)),
            (Some(12), Some(31), Some(1800)),
            (Some(1), Some(1), Some(2200)),
            (None, None, None),
        ] {
            assert!(set(m, d, y).await, "refused {m:?}-{d:?}-{y:?}");
            // The rule and the table agree.
            if let (Some(m), Some(d)) = (m, d) {
                let b = Birthday {
                    month: m as u32,
                    day: d as u32,
                    year: y.map(i32::from),
                };
                assert!(b.checked().is_ok(), "{b:?}");
            }
        }
        for (m, d, y) in [
            // Half a birthday, or a year alone.
            (Some(3), None, None),
            (None, Some(14), None),
            (None, None, Some(1980)),
            // No such day.
            (Some(0), Some(1), None),
            (Some(13), Some(1), None),
            (Some(4), Some(31), None),
            (Some(2), Some(30), None),
            (Some(1), Some(0), None),
            (Some(1), Some(32), None),
            // A 29th of February in a year without one.
            (Some(2), Some(29), Some(1997)),
            (Some(2), Some(29), Some(1900)),
            // A year out of range.
            (Some(1), Some(1), Some(1799)),
            (Some(1), Some(1), Some(2201)),
        ] {
            assert!(!set(m, d, y).await, "took {m:?}-{d:?}-{y:?}");
            if let (Some(m), Some(d)) = (m, d) {
                let b = Birthday {
                    month: m as u32,
                    day: d as u32,
                    year: y.map(i32::from),
                };
                assert!(b.checked().is_err(), "{b:?}");
            }
        }
    }

    /// A merge fills the kept person's missing birthday from the one who
    /// goes, and keeps a differing one as a line in the notes.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_carries_the_birthday(pool: PgPool) {
        let repo = PgPersonRepo::new(pool.clone());
        let kept = repo.create("a", &named("Ada", None)).await.expect("kept");
        let gone = repo
            .create("a", &named("Ada B.", born(12, 10, Some(1815))))
            .await
            .expect("gone");
        let plan = repo.merge_plan("a", kept.id, gone.id).await.expect("plan");
        let merged = repo
            .merge("a", kept.id, gone.id, &plan.token)
            .await
            .expect("merge");
        assert_eq!(merged.birthday, born(12, 10, Some(1815)));
        // Another day: the kept one stays, the other is kept in words.
        let other = repo
            .create("a", &named("Ada C.", born(1, 2, None)))
            .await
            .expect("other");
        let plan = repo.merge_plan("a", kept.id, other.id).await.expect("plan");
        let merged = repo
            .merge("a", kept.id, other.id, &plan.token)
            .await
            .expect("merge");
        assert_eq!(merged.birthday, born(12, 10, Some(1815)));
        let notes = merged.notes.unwrap_or_default();
        assert!(
            notes.contains("birthday \u{201c}2 January\u{201d}"),
            "{notes}"
        );
    }

    /// Backup format 21: a birthday comes back from a restore, and one an
    /// edited archive holds that is no day is left out, not a failed
    /// restore.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_brings_back_birthdays_and_leaves_out_one_that_is_no_day(pool: PgPool) {
        let repo = PgPersonRepo::new(pool.clone());
        let ada = repo
            .create("a", &named("Ada", born(12, 10, Some(1815))))
            .await
            .expect("ada");
        let bea = repo
            .create("a", &named("Bea", born(3, 14, None)))
            .await
            .expect("bea");
        let cy = repo.create("a", &named("Cy", None)).await.expect("cy");

        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        // It survives the archive's JSON.
        let json = serde_json::to_string(&data).expect("to json");
        assert!(json.contains("\"birthday\":{\"month\":12,\"day\":10,\"year\":1815}"));
        data = serde_json::from_str(&json).expect("from json");
        // Someone edits the file.
        for p in &mut data.people {
            if p.id == bea.id {
                p.birthday = born(2, 30, None);
            }
        }
        // Changed since the backup: the archive's wins, as for any field.
        repo.update("a", cy.id, &named("Cy", born(7, 7, None)), None)
            .await
            .expect("later");

        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");

        assert_eq!(
            repo.get("a", ada.id).await.expect("ada").birthday,
            born(12, 10, Some(1815))
        );
        assert_eq!(repo.get("a", bea.id).await.expect("bea").birthday, None);
        assert_eq!(repo.get("a", cy.id).await.expect("cy").birthday, None);
    }
}

/// S13 (#390): People, Companies and Tasks in the graph.
mod graph_vertex_tests {
    use super::*;
    use crate::repo::company::{CompanyRepo, PgCompanyRepo};
    use crate::repo::company_link::{CompanyLinkRepo, PgCompanyLinkRepo};
    use crate::repo::graph::{GraphRepo, PgGraphRepo};
    use crate::repo::person::{PersonRepo, PgPersonRepo};
    use common::company::CompanyInput;
    use common::graph::{LinkKind, VertexKind, VertexPosition};
    use common::id::NodeId;
    use common::person::PersonInput;
    use uuid::Uuid;

    #[allow(clippy::expect_used)]
    async fn person(pool: &PgPool, owner: &str, name: &str) -> Uuid {
        PgPersonRepo::new(pool.clone())
            .create(
                owner,
                &PersonInput {
                    display_name: name.into(),
                    ..Default::default()
                },
            )
            .await
            .expect("person")
            .id
            .0
    }

    #[allow(clippy::expect_used)]
    async fn company(pool: &PgPool, owner: &str, name: &str) -> Uuid {
        PgCompanyRepo::new(pool.clone())
            .create(
                owner,
                &CompanyInput {
                    name: name.into(),
                    ..CompanyInput::default()
                },
            )
            .await
            .expect("company")
            .id
            .0
    }

    #[allow(clippy::expect_used)]
    async fn project(pool: &PgPool, owner: &str, title: &str) -> Uuid {
        let id = insert_raw_node(pool, owner, "project", title, "").await;
        own(pool, NodeId(id), owner).await;
        id
    }

    #[allow(clippy::expect_used)]
    async fn member(pool: &PgPool, node: Uuid, person: Uuid, role: &str) {
        sqlx::query("INSERT INTO node_people (node_id, person_id, role) VALUES ($1, $2, $3)")
            .bind(node)
            .bind(person)
            .bind(role)
            .execute(pool)
            .await
            .expect("member");
    }

    #[allow(clippy::expect_used)]
    async fn task_in(pool: &PgPool, owner: &str, node: Uuid, title: &str, status: &str) -> Uuid {
        let id = raw_task(pool, owner, node, title).await;
        sqlx::query(
            "UPDATE node_tasks SET status = $2::task_status, \
             completed_at = CASE WHEN $2 = 'done' THEN now() END WHERE id = $1",
        )
        .bind(id)
        .bind(status)
        .execute(pool)
        .await
        .expect("status");
        id
    }

    fn at(kind: VertexKind, id: Uuid, x: f64) -> VertexPosition {
        VertexPosition { kind, id, x, y: -x }
    }

    #[allow(clippy::expect_used)]
    async fn kept(pool: &PgPool, owner: &str) -> Vec<(VertexKind, Uuid, f64)> {
        let mut all: Vec<_> = PgGraphRepo::new(pool.clone())
            .list_vertex_positions(owner)
            .await
            .expect("kept")
            .into_iter()
            .map(|p| (p.kind, p.id, p.x))
            .collect();
        all.sort_by_key(|(k, id, _)| (k.as_str(), *id));
        all
    }

    /// SECURITY: a sharee's graph holds the shared Project's tasks still to
    /// do and none of its owner's People, Companies or memberships; an
    /// admin's holds every node's tasks but only the admin's own People.
    #[sqlx::test(migrations = "../migrations")]
    #[allow(clippy::expect_used)]
    async fn the_graph_draws_only_the_callers_own_people_and_the_tasks_it_can_see(pool: PgPool) {
        let repo = PgGraphRepo::new(pool.clone());
        let shared = project(&pool, "a", "Shared").await;
        let private = project(&pool, "c", "Private").await;
        share(&pool, shared, "b").await;

        let ada = person(&pool, "a", "Ada").await;
        let acme = company(&pool, "a", "Acme").await;
        member(&pool, shared, ada, "Lead").await;
        // A membership of the same person on a node "b" can't see.
        let own_private = project(&pool, "a", "A's own").await;
        member(&pool, own_private, ada, "Sponsor").await;
        PgCompanyLinkRepo::new(pool.clone())
            .put(
                "a",
                common::id::PersonId(ada),
                common::id::CompanyId(acme),
                Some("CTO"),
            )
            .await
            .expect("link");
        let bob = person(&pool, "b", "Bob").await;

        let open = task_in(&pool, "a", shared, "Open", "open").await;
        let waiting = task_in(&pool, "a", shared, "Waiting", "waiting").await;
        task_in(&pool, "a", shared, "Done", "done").await;
        task_in(&pool, "a", shared, "Cancelled", "cancelled").await;
        let trashed = task_in(&pool, "a", shared, "Trashed", "open").await;
        sqlx::query("UPDATE node_tasks SET deleted_at = now() WHERE id = $1")
            .bind(trashed)
            .execute(&pool)
            .await
            .expect("trash");
        let theirs = task_in(&pool, "c", private, "C's", "open").await;

        // The sharee.
        let people: Vec<Uuid> = repo
            .list_people("b")
            .await
            .expect("people")
            .iter()
            .map(|p| p.id.0)
            .collect();
        assert_eq!(people, vec![bob]);
        assert!(
            repo.list_companies("b")
                .await
                .expect("companies")
                .is_empty()
        );
        assert!(
            repo.list_links("b", Some("b"))
                .await
                .expect("links")
                .is_empty()
        );
        let mut tasks: Vec<Uuid> = repo
            .list_tasks(Some("b"))
            .await
            .expect("tasks")
            .iter()
            .map(|t| t.id.0)
            .collect();
        tasks.sort();
        let mut expected = vec![open, waiting];
        expected.sort();
        assert_eq!(tasks, expected);

        // The owner: their memberships and their link, labelled.
        let links: Vec<(LinkKind, Uuid, Uuid, Option<String>)> = repo
            .list_links("a", Some("a"))
            .await
            .expect("links")
            .into_iter()
            .map(|l| (l.kind, l.from, l.to, l.label))
            .collect();
        assert!(links.contains(&(LinkKind::Member, ada, shared, Some("Lead".into()))));
        assert!(links.contains(&(LinkKind::Member, ada, own_private, Some("Sponsor".into()))));
        assert!(links.contains(&(LinkKind::WorksAt, ada, acme, Some("CTO".into()))));
        assert_eq!(links.len(), 3);
        assert_eq!(
            repo.list_companies("a").await.expect("companies")[0].name,
            "Acme"
        );

        // The admin: every node's tasks, and nobody else's People.
        let all_tasks: Vec<Uuid> = repo
            .list_tasks(None)
            .await
            .expect("tasks")
            .iter()
            .map(|t| t.id.0)
            .collect();
        assert!(all_tasks.contains(&theirs) && all_tasks.contains(&open));
        assert!(repo.list_people("admin").await.expect("people").is_empty());
        assert!(
            repo.list_links("admin", None)
                .await
                .expect("links")
                .is_empty()
        );
    }

    /// SECURITY: a place is kept only for the caller's own person or
    /// company and for a task on a node the caller can view; anything else
    /// is dropped without a word. A deleted vertex takes its place with it.
    #[sqlx::test(migrations = "../migrations")]
    #[allow(clippy::expect_used)]
    async fn a_place_is_kept_only_for_what_the_caller_may_place(pool: PgPool) {
        let repo = PgGraphRepo::new(pool.clone());
        let mine = person(&pool, "a", "Mine").await;
        let my_co = company(&pool, "a", "My Co").await;
        let theirs = person(&pool, "b", "Theirs").await;
        let their_co = company(&pool, "b", "Their Co").await;
        let shared = project(&pool, "b", "Shared with a").await;
        share(&pool, shared, "a").await;
        let hidden = project(&pool, "b", "Hidden from a").await;
        let seen = raw_task(&pool, "b", shared, "Seen").await;
        let unseen = raw_task(&pool, "b", hidden, "Unseen").await;

        let batch = [
            at(VertexKind::Person, mine, 1.0),
            at(VertexKind::Company, my_co, 2.0),
            at(VertexKind::Person, theirs, 3.0),
            at(VertexKind::Company, their_co, 4.0),
            at(VertexKind::Task, seen, 5.0),
            at(VertexKind::Task, unseen, 6.0),
            // A person's id named as a company is no company.
            at(VertexKind::Company, mine, 7.0),
            at(VertexKind::Person, Uuid::new_v4(), 8.0),
        ];
        repo.save_vertex_positions("a", Some("a"), &batch)
            .await
            .expect("save");
        let mut expected = vec![
            (VertexKind::Company, my_co, 2.0),
            (VertexKind::Person, mine, 1.0),
            (VertexKind::Task, seen, 5.0),
        ];
        expected.sort_by_key(|(k, id, _)| (k.as_str(), *id));
        assert_eq!(kept(&pool, "a").await, expected);
        assert!(kept(&pool, "b").await.is_empty());

        // A second save moves it; the place is one per vertex.
        repo.save_vertex_positions("a", Some("a"), &[at(VertexKind::Person, mine, 9.0)])
            .await
            .expect("move");
        assert!(
            kept(&pool, "a")
                .await
                .contains(&(VertexKind::Person, mine, 9.0))
        );
        assert_eq!(kept(&pool, "a").await.len(), 3);

        // The keys themselves refuse another account's person.
        let refused = sqlx::query(
            "INSERT INTO graph_vertex_positions (owner_id, person_id, x, y) VALUES ('a', $1, 0, 0)",
        )
        .bind(theirs)
        .execute(&pool)
        .await;
        assert!(refused.is_err(), "a place for b's person in a's graph");

        // Deleting the vertices takes their places.
        PgPersonRepo::new(pool.clone())
            .delete("a", common::id::PersonId(mine))
            .await
            .expect("delete person");
        PgCompanyRepo::new(pool.clone())
            .delete("a", common::id::CompanyId(my_co))
            .await
            .expect("delete company");
        sqlx::query("DELETE FROM node_tasks WHERE id = $1")
            .bind(seen)
            .execute(&pool)
            .await
            .expect("delete task");
        assert!(kept(&pool, "a").await.is_empty());
    }

    /// The backup carries the kept places (format 22); an older archive
    /// (`None`) keeps the live ones where their vertex comes back.
    #[sqlx::test(migrations = "../migrations")]
    #[allow(clippy::expect_used)]
    async fn kept_places_come_back_from_a_restore(pool: PgPool) {
        let repo = PgGraphRepo::new(pool.clone());
        let ada = person(&pool, "a", "Ada").await;
        let node = project(&pool, "a", "Project").await;
        let task = raw_task(&pool, "a", node, "Task").await;
        repo.save_vertex_positions(
            "a",
            Some("a"),
            &[
                at(VertexKind::Person, ada, 1.0),
                at(VertexKind::Task, task, 2.0),
            ],
        )
        .await
        .expect("save");
        let before = kept(&pool, "a").await;
        assert_eq!(before.len(), 2);

        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        assert_eq!(data.graph_vertex_positions.as_ref().map(Vec::len), Some(2));

        // Moved after the backup: the archive's place wins.
        repo.save_vertex_positions("a", Some("a"), &[at(VertexKind::Person, ada, 50.0)])
            .await
            .expect("move");
        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
        assert_eq!(kept(&pool, "a").await, before);

        // An older archive holds none: the live ones stay where their
        // vertex is back. A place an edited archive gives to another
        // account's person is left out.
        repo.save_vertex_positions("a", Some("a"), &[at(VertexKind::Person, ada, 70.0)])
            .await
            .expect("move");
        let mut older = data.clone();
        older.graph_vertex_positions = None;
        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &older)
            .await
            .expect("restore older");
        tx.commit().await.expect("commit");
        assert!(
            kept(&pool, "a")
                .await
                .contains(&(VertexKind::Person, ada, 70.0))
        );
        assert_eq!(kept(&pool, "a").await.len(), 2);

        let mut edited = data.clone();
        if let Some(list) = edited.graph_vertex_positions.as_mut() {
            for p in list.iter_mut() {
                p.owner_id = "b".into();
            }
        }
        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &edited)
            .await
            .expect("restore edited");
        tx.commit().await.expect("commit");
        // b may keep a place for a task (it exists); never for a's person.
        assert_eq!(kept(&pool, "b").await, vec![(VertexKind::Task, task, 2.0)]);
        assert!(kept(&pool, "a").await.is_empty());
    }

    /// SECURITY (review of 2026-12-03): what an edited archive adds is held
    /// to the rules the API writes with. A foreign storage key, a member of
    /// another account, a link that isn't a web address and a webhook
    /// address the create route refuses all stay out, and the sound rows
    /// beside them come back.
    #[sqlx::test(migrations = "../migrations")]
    #[allow(clippy::expect_used)]
    async fn an_edited_archive_restores_only_what_the_api_would_write(pool: PgPool) {
        let node = project(&pool, "a", "Project").await;
        let ada = person(&pool, "a", "Ada").await;
        let bob = person(&pool, "b", "Bob").await;
        member(&pool, node, ada, "Lead").await;

        let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
        let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        let now = Timestamp::now();
        let attachment = |key: String| common::attachment::Attachment {
            id: common::id::AttachmentId(Uuid::new_v4()),
            node_id: common::id::NodeId(node),
            filename: "a.png".into(),
            content_type: "image/png".into(),
            size_bytes: 1,
            s3_key: key,
            created_at: now,
        };
        let sound = attachment(format!("{node}/{}/a.png", Uuid::new_v4()));
        let foreign = attachment("backups/job.tar.gz".into());
        data.attachments = vec![sound.clone(), foreign];
        data.node_people.push(common::person::MembershipRecord {
            id: common::id::MembershipId(Uuid::new_v4()),
            node_id: common::id::NodeId(node),
            person_id: common::id::PersonId(bob),
            role: Some("Planted".into()),
            note: None,
            created_at: now,
        });
        let link = |url: &str| common::node_link::NodeLink {
            id: common::id::NodeLinkId(Uuid::new_v4()),
            node_id: common::id::NodeId(node),
            name: "l".into(),
            url: url.into(),
            created_at: now,
        };
        data.node_links = vec![link("https://example.com/"), link("javascript:alert(1)")];
        let hook = |url: &str| common::backup::BackupWebhook {
            id: common::id::WebhookId(Uuid::new_v4()),
            owner_id: "a".into(),
            url: Some(url.into()),
            events: vec![],
            is_active: true,
            had_secret: false,
            created_at: now,
            updated_at: now,
        };
        let (good, private) = (
            hook("https://hooks.example.com/x"),
            hook("https://10.0.0.1/x"),
        );
        data.webhooks = Some(vec![good.clone(), private.clone()]);

        let mut tx = pool.begin().await.expect("tx");
        crate::backup::restore_into(&mut tx, &data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");

        let keys: Vec<String> = sqlx::query_scalar("SELECT s3_key FROM attachments")
            .fetch_all(&pool)
            .await
            .expect("attachments");
        assert_eq!(keys, vec![sound.s3_key]);
        let members: Vec<Uuid> = sqlx::query_scalar("SELECT person_id FROM node_people")
            .fetch_all(&pool)
            .await
            .expect("members");
        assert_eq!(members, vec![ada]);
        let urls: Vec<String> = sqlx::query_scalar("SELECT url FROM node_links")
            .fetch_all(&pool)
            .await
            .expect("links");
        assert_eq!(urls, vec!["https://example.com/".to_string()]);
        let hooks: Vec<(Uuid, String, bool)> =
            sqlx::query_as("SELECT id, url, is_active FROM webhooks ORDER BY url")
                .fetch_all(&pool)
                .await
                .expect("webhooks");
        assert_eq!(
            hooks,
            vec![
                (
                    private.id.0,
                    common::backup::WEBHOOK_URL_NOT_IN_BACKUP.to_string(),
                    false
                ),
                (good.id.0, "https://hooks.example.com/x".to_string(), true),
            ]
        );
    }
}

/// The number of automatic backups kept is one row at most: stored,
/// replaced, removed. The database refuses a number outside 1..=100 and a
/// second row, whatever writes them.
#[sqlx::test(migrations = "../migrations")]
async fn the_automatic_backups_kept_is_one_row_within_its_range(pool: PgPool) {
    use super::backup::{BackupRepo, PgBackupRepo};
    let repo = PgBackupRepo::new(pool.clone());
    assert_eq!(repo.automatic_kept().await.unwrap(), None);
    repo.set_automatic_kept(Some(3)).await.unwrap();
    repo.set_automatic_kept(Some(7)).await.unwrap();
    assert_eq!(repo.automatic_kept().await.unwrap(), Some(7));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM backup_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    for bad in [0, 101] {
        let res = sqlx::query("UPDATE backup_settings SET automatic_kept = $1")
            .bind(bad)
            .execute(&pool)
            .await;
        assert!(res.is_err(), "{bad} is refused");
    }
    let second =
        sqlx::query("INSERT INTO backup_settings (only_row, automatic_kept) VALUES (false, 5)")
            .execute(&pool)
            .await;
    assert!(second.is_err(), "no second row");
    repo.set_automatic_kept(None).await.unwrap();
    assert_eq!(repo.automatic_kept().await.unwrap(), None);
}

/// The calendar's tasks follow their node, as its events do (#383's
/// follow-up, 2026-12-05): every task due on a node its reader owns or
/// was given, whoever wrote it, and none on a node they lost. SECURITY:
/// the rule is the events' (`owned_or_granted`, the reader bound, no
/// admin branch), so nothing is listed that the node's page doesn't
/// already show its reader.
#[sqlx::test(migrations = "../migrations")]
async fn the_calendar_lists_the_tasks_due_on_every_node_its_reader_sees(pool: PgPool) {
    let tasks = PgTaskRepo::new(pool.clone());
    let day = common::when::ymd(2026, 3, 12).expect("date");
    let due = |title: &'static str| CreateTaskRequest {
        due_date: Some(day),
        ..task_req(title)
    };
    let shared = a_project(&pool, "alice", "shared plan", None).await;
    let private = a_project(&pool, "alice", "alice's own", None).await;
    let theirs = tasks
        .create(shared.id, "alice", due("alice's, shared"))
        .await
        .expect("t");
    let hidden = tasks
        .create(private.id, "alice", due("alice's, private"))
        .await
        .expect("t");
    share(&pool, shared.id.0, "bob").await;
    let by_bob = tasks
        .create(shared.id, "bob", due("bob's, on hers"))
        .await
        .expect("t");

    let calendar = |reader: &'static str, viewer: Option<&'static str>| {
        let tasks = &tasks;
        async move {
            let mut ids: Vec<_> = tasks
                .list_by_due_range(reader, viewer, day, day)
                .await
                .expect("calendar")
                .into_iter()
                .map(|t| (t.task.id, t.node_title))
                .collect();
            ids.sort();
            ids
        }
    };
    let titled = |id, title: &str| (id, Some(title.to_string()));
    let mut want_alice = vec![
        titled(theirs.id, "shared plan"),
        titled(hidden.id, "alice's own"),
        titled(by_bob.id, "shared plan"),
    ];
    want_alice.sort();
    assert_eq!(
        calendar("alice", Some("alice")).await,
        want_alice,
        "hers, and bob's on hers"
    );
    let mut want_bob = vec![
        titled(theirs.id, "shared plan"),
        titled(by_bob.id, "shared plan"),
    ];
    want_bob.sort();
    assert_eq!(
        calendar("bob", Some("bob")).await,
        want_bob,
        "a viewer's, not her private one"
    );
    // An admin reads as themself: nothing of anyone else's.
    assert!(calendar("admin", None).await.is_empty());

    // The share ends: bob's calendar loses the node, his own task included.
    sqlx::query("DELETE FROM permissions WHERE node_id = $1 AND subject_id = 'bob'")
        .bind(shared.id.0)
        .execute(&pool)
        .await
        .expect("revoke");
    assert!(calendar("bob", Some("bob")).await.is_empty());
    assert_eq!(calendar("alice", Some("alice")).await, want_alice);
}

/// The project dashboard reads every page of the owner's projects: one
/// page holds at most `MAX_PER_PAGE`, and the dashboard used to ask for
/// 500 in one and lose everything past 200 without a word.
#[sqlx::test(migrations = "../migrations")]
async fn every_page_reads_a_whole_list_past_the_page_cap(pool: PgPool) {
    use crate::repo::node::{MAX_PER_PAGE, every_page};
    let n = MAX_PER_PAGE + 5;
    for i in 0..n {
        insert_raw_node(&pool, "alice", "project", &format!("project {i:03}"), "").await;
    }
    insert_raw_node(&pool, "bob", "project", "bob's", "").await;
    let repo = PgNodeRepo::new(pool.clone());
    let params = common::node::NodeListParams {
        node_type: Some(common::node::NodeType::Project),
        status: None,
        project_status: None,
        project_state: None,
        exclude_closed: true,
        tag_id: None,
        owner_id: Some("alice".into()),
        subject_id: None,
        page: Some(1),
        per_page: Some(500),
        include_archived: false,
        sort: Default::default(),
    };
    // One page, however much is asked for: the cap.
    let (one, total) = repo.list(params.clone()).await.expect("list");
    assert_eq!(one.len(), MAX_PER_PAGE as usize);
    assert_eq!(total, u64::from(n));
    // Every page: all of them, each once, and only Alice's.
    let all = every_page(
        |n: &Node| n.id,
        |page, per_page| {
            let params = common::node::NodeListParams {
                page: Some(page),
                per_page: Some(per_page),
                ..params.clone()
            };
            let repo = &repo;
            async move { repo.list(params).await }
        },
    )
    .await
    .expect("every page");
    let mut titles: Vec<String> = all.into_iter().map(|n| n.title).collect();
    titles.sort_unstable();
    titles.dedup();
    assert_eq!(titles.len(), n as usize);
    assert!(titles.iter().all(|t| t.starts_with("project ")));
}

/// Usage counters add up per day, read back as totals, and old days go.
#[sqlx::test(migrations = "../migrations")]
async fn usage_counts_add_up_per_day_and_old_days_are_swept(pool: PgPool) {
    use super::usage::{PgUsageRepo, UsageRepo};
    use common::usage::{Action, Event, KEPT_DAYS, Page, Tally};
    let repo = PgUsageRepo::new(pool.clone());
    let batch = Tally {
        events: vec![
            (Event::Visit(Page::Node), 3),
            (Event::Did(Action::NoteAdded), 1),
        ],
        paths: vec![(Page::MyDay, Page::Node, 2)],
    };
    repo.record(&batch).await.unwrap();
    repo.record(&batch).await.unwrap();
    repo.record(&Tally::default()).await.unwrap();
    // An older day, inside the window, and one past what is kept.
    sqlx::query(
        "INSERT INTO usage_daily (day, event, count) VALUES
           (CURRENT_DATE - 10, 'page:node', 4),
           (CURRENT_DATE - ($1::int + 1), 'page:node', 99)",
    )
    .bind(KEPT_DAYS)
    .execute(&pool)
    .await
    .unwrap();

    let report = repo.report(30).await.unwrap();
    assert_eq!(report.days, 30);
    assert_eq!(report.days_recorded, 2);
    let node = report
        .events
        .iter()
        .find(|e| e.name == "page:node")
        .unwrap();
    assert_eq!((node.total, node.last_7, node.days_used), (10, 6, 2));
    assert_eq!(report.events[0].name, "page:node", "largest first");
    let note = report
        .events
        .iter()
        .find(|e| e.name == "action:note_added")
        .unwrap();
    assert_eq!(note.total, 2);
    assert_eq!(report.paths.len(), 1);
    assert_eq!(
        (
            report.paths[0].from.as_str(),
            report.paths[0].to.as_str(),
            report.paths[0].total
        ),
        ("my_day", "node", 4)
    );
    // A one-day window holds today only.
    let today = repo.report(1).await.unwrap();
    assert_eq!(today.days_recorded, 1);

    assert_eq!(repo.sweep().await.unwrap(), 1);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM usage_daily")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 3);
}

/// Personal API tokens: the hash finds the token, the active cap holds,
/// revoked and expired tokens can be deleted and active ones can't, the
/// last-used snapshot is throttled, and another account's id finds nothing.
#[sqlx::test(migrations = "../migrations")]
async fn api_tokens_are_stored_as_hashes_and_kept_to_their_owner(pool: PgPool) {
    use super::api_token::{ApiTokenRepo, Deleted, PgApiTokenRepo};
    use common::api_token::{MAX_ACTIVE, NewToken, Scope, TokenStatus};
    let repo = PgApiTokenRepo::new(pool.clone());
    let new = NewToken {
        name: "Assistant".into(),
        note: None,
        scopes: vec![Scope::NodesRead],
        days: 30,
    };
    let hash_of = |i: u8| [i; 32];
    let first = uuid::Uuid::new_v4();
    let t = repo
        .create("alice", first, &new, "et_pat_aaaaaa…", &hash_of(1))
        .await
        .unwrap();
    assert_eq!(t.status, TokenStatus::Active);
    let days = (t.expires_at - t.created_at).whole_days();
    assert_eq!(days, 30);

    let auth = repo.authenticate(&hash_of(1)).await.unwrap().unwrap();
    assert_eq!((auth.id, auth.owner_id.as_str()), (first, "alice"));
    assert_eq!(auth.scopes, vec![Scope::NodesRead]);
    assert!(repo.authenticate(&hash_of(99)).await.unwrap().is_none());

    // The cap counts active tokens only.
    for i in 2..=u8::try_from(MAX_ACTIVE).unwrap() {
        repo.create("alice", uuid::Uuid::new_v4(), &new, "p", &hash_of(i))
            .await
            .unwrap();
    }
    let over = repo
        .create("alice", uuid::Uuid::new_v4(), &new, "p", &hash_of(200))
        .await;
    assert!(matches!(over, Err(EmberTroveError::Validation(_))));
    repo.create("bob", uuid::Uuid::new_v4(), &new, "p", &hash_of(201))
        .await
        .unwrap();

    // Delete needs it revoked; another account's id is missing.
    assert_eq!(
        repo.delete("alice", first).await.unwrap(),
        Deleted::StillActive
    );
    assert!(repo.get("bob", first).await.unwrap().is_none());
    assert!(repo.revoke("bob", first).await.unwrap().is_none());
    assert_eq!(repo.delete("bob", first).await.unwrap(), Deleted::Missing);
    let revoked = repo.revoke("alice", first).await.unwrap().unwrap();
    assert_eq!(revoked.status, TokenStatus::Revoked);
    let again = repo.revoke("alice", first).await.unwrap().unwrap();
    assert_eq!(again.revoked_at, revoked.revoked_at, "the first date stays");
    // Now there is room for one more.
    repo.create("alice", uuid::Uuid::new_v4(), &new, "p", &hash_of(202))
        .await
        .unwrap();
    assert_eq!(repo.delete("alice", first).await.unwrap(), Deleted::Yes);

    // Last used: written once, then not again within the minute.
    let second = repo.authenticate(&hash_of(2)).await.unwrap().unwrap().id;
    repo.touch(second, "GET /api/nodes/{id}", 200)
        .await
        .unwrap();
    repo.touch(second, "GET /api/graph", 200).await.unwrap();
    let t = repo.get("alice", second).await.unwrap().unwrap();
    assert_eq!(t.last_used_route.as_deref(), Some("GET /api/nodes/{id}"));
    assert_eq!(t.last_used_status, Some(200));

    // Revoke all is per account.
    assert_eq!(
        repo.revoke_all("alice").await.unwrap(),
        u64::try_from(MAX_ACTIVE).unwrap()
    );
    assert!(
        repo.list("bob")
            .await
            .unwrap()
            .iter()
            .all(|t| t.status == TokenStatus::Active)
    );

    // The database refuses a token that lives more than 90 days.
    let long = sqlx::query(
        "INSERT INTO api_tokens (id, owner_id, name, prefix, token_hash, scopes, expires_at)
         VALUES (gen_random_uuid(), 'alice', 'x', 'p', $1, ARRAY['nodes:read'], now() + interval '91 days')",
    )
    .bind(vec![7u8; 32])
    .execute(&pool)
    .await;
    assert!(long.is_err());
}

/// #412 stage 2: a note added with a token keeps the token's id and name,
/// one typed in the app keeps neither, the backup leaves the mark out, and
/// the two columns are set together or not at all.
#[sqlx::test(migrations = "../migrations")]
async fn a_note_added_with_a_token_is_marked_and_the_mark_stays_out_of_backups(pool: PgPool) {
    use crate::repo::note::NoteActor;
    let notes = PgNoteRepo::new(pool.clone());
    let host = create_node(&pool, "owner-a", "Journal").await;
    own(&pool, host.id, "owner-a").await;
    let req = |body: &str| common::note::CreateNoteRequest {
        body: body.to_string(),
        color: "default".to_string(),
    };
    let via = common::note::ViaToken {
        id: uuid::Uuid::new_v4(),
        name: "Muse".into(),
    };
    let marked = notes
        .create_via(host.id, "owner-a", req("from the agent"), Some(&via))
        .await
        .expect("marked note");
    assert!(marked.via_token);
    assert_eq!(marked.via_token_name.as_deref(), Some("Muse"));
    let typed = notes
        .create(host.id, "owner-a", req("typed"))
        .await
        .expect("typed note");
    assert!(!typed.via_token && typed.via_token_name.is_none());

    let reader = NoteActor {
        subject: "owner-a",
        admin: false,
    };
    let listed = notes.list_for_node(host.id, reader).await.expect("list");
    let find = |id| listed.iter().find(|n| n.note.id == id).unwrap();
    assert!(find(marked.id).via_token);
    assert!(!find(typed.id).via_token);
    let stored: (Option<uuid::Uuid>,) =
        sqlx::query_as("SELECT via_token_id FROM node_notes WHERE id = $1")
            .bind(marked.id.0)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored.0, Some(via.id));

    // An edit in the app keeps the mark: it says how the note began.
    let edited = notes
        .update(
            marked.id,
            reader,
            common::note::UpdateNoteRequest {
                body: "from the agent, tidied".into(),
                color: "default".into(),
            },
        )
        .await
        .expect("edit");
    assert!(edited.via_token);

    // The backup carries no mark.
    let all = notes.list_all().await.expect("all");
    let archived =
        common::backup::BackupNote::from(all.into_iter().find(|n| n.id == marked.id).unwrap());
    let json = serde_json::to_value(&archived).unwrap();
    assert!(json.get("via_token").is_none() && json.get("via_token_name").is_none());

    // Half a mark is refused.
    let half = sqlx::query(
        "INSERT INTO node_notes (node_id, owner_id, body, via_token_id) VALUES ($1, 'owner-a', 'x', $2)",
    )
    .bind(host.id.0)
    .bind(uuid::Uuid::new_v4())
    .execute(&pool)
    .await;
    assert!(half.is_err());
}

/// #412 stage 3: a body saved with a token is a version marked with the
/// token; a Brief saved with one always supersedes (the old words go to
/// History, marked) and is marked until a session save replaces it. The
/// backup carries neither mark, and half a mark is refused.
#[sqlx::test(migrations = "../migrations")]
async fn a_body_or_brief_saved_with_a_token_is_marked_and_the_mark_stays_out_of_backups(
    pool: PgPool,
) {
    use super::brief::{BriefRepo, PgBriefRepo};
    use super::node_version::{NodeVersionRepo, PgNodeVersionRepo};
    use common::brief::BriefSave;
    let via = common::note::ViaToken {
        id: uuid::Uuid::new_v4(),
        name: "Muse".into(),
    };
    let node = create_node(&pool, "owner-a", "Token writes").await.id;

    // Versions.
    let versions = PgNodeVersionRepo::new(pool.clone());
    versions
        .record(node, "typed in the app", "owner-a")
        .await
        .unwrap();
    versions
        .record_via(node, "written by the agent", "owner-a", Some(&via))
        .await
        .unwrap();
    let listed = versions.list(node, 10).await.unwrap();
    let by_body = |b: &str| listed.iter().find(|v| v.body == b).unwrap().clone();
    let marked = by_body("written by the agent");
    assert!(marked.via_token);
    assert_eq!(marked.via_token_name.as_deref(), Some("Muse"));
    assert!(!by_body("typed in the app").via_token);
    let archived = super::node_version::list_all_on(&pool).await.unwrap();
    assert!(!archived.is_empty());
    assert!(
        archived
            .iter()
            .all(|v| !v.via_token && v.via_token_name.is_none())
    );
    let half = sqlx::query(
        "INSERT INTO node_versions (node_id, body, created_by, via_token_id) VALUES ($1, 'x', 'owner-a', $2)",
    )
    .bind(node.0)
    .bind(uuid::Uuid::new_v4())
    .execute(&pool)
    .await;
    assert!(half.is_err());

    // Briefs: the author's own quick fix would update in place; made with
    // a token it supersedes, so the words it replaced are in History.
    let briefs = PgBriefRepo::new(pool.clone());
    let (first, _) = briefs
        .save(node, &brief_fields("v1"), None, &brief_actor("owner-a"))
        .await
        .unwrap();
    assert!(!first.via_token);
    let (by_token, mode) = briefs
        .save_via(
            node,
            &brief_fields("v2"),
            Some(first.updated_at),
            &brief_actor("owner-a"),
            Some(&via),
        )
        .await
        .unwrap();
    assert_eq!(mode, BriefSave::Supersede);
    assert!(by_token.via_token);
    assert_eq!(by_token.via_token_name.as_deref(), Some("Muse"));
    let history = brief_history(&pool, node).await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["pitch"], "v1");
    assert_eq!(history[0]["via_token"], true);
    assert!(history[0].get("via_token_name").is_none());
    assert!(briefs.get(node).await.unwrap().unwrap().via_token);
    let backed_up = super::brief::list_all_on(&pool).await.unwrap();
    assert!(
        backed_up
            .iter()
            .all(|b| !b.via_token && b.via_token_name.is_none())
    );

    // A session save takes the mark off.
    let (typed, _) = briefs
        .save(
            node,
            &brief_fields("v3"),
            Some(by_token.updated_at),
            &brief_actor("owner-a"),
        )
        .await
        .unwrap();
    assert!(!typed.via_token && typed.via_token_name.is_none());
    let half = sqlx::query("UPDATE project_briefs SET via_token_name = 'x' WHERE node_id = $1")
        .bind(node.0)
        .execute(&pool)
        .await;
    assert!(half.is_err());
}

/// Renewing a token (#412): the new one keeps the name, note and scopes,
/// the old one is revoked in the same transaction (so it works at the
/// active limit), a revoked one is not renewed, another account's id
/// finds nothing, and two renewals of one token make one new token.
#[sqlx::test(migrations = "../migrations")]
async fn a_renewal_replaces_a_token_in_one_step(pool: PgPool) {
    use super::api_token::{ApiTokenRepo, PgApiTokenRepo, Renewed};
    use common::api_token::{MAX_ACTIVE, NewToken, Scope, TokenStatus};
    let repo = PgApiTokenRepo::new(pool.clone());
    let new = NewToken {
        name: "Muse".into(),
        note: Some("journal notes".into()),
        scopes: vec![Scope::NodesRead, Scope::NotesWrite],
        days: 7,
    };
    let old = uuid::Uuid::new_v4();
    repo.create("alice", old, &new, "p", &[1; 32])
        .await
        .unwrap();
    for i in 2..=u8::try_from(MAX_ACTIVE).unwrap() {
        repo.create("alice", uuid::Uuid::new_v4(), &new, "p", &[i; 32])
            .await
            .unwrap();
    }
    // At the limit, a renewal still goes through: the old one stops.
    let fresh = uuid::Uuid::new_v4();
    let Renewed::Yes(made) = repo
        .renew("alice", old, fresh, 30, None, "q", &[100; 32])
        .await
        .unwrap()
    else {
        panic!("renewed")
    };
    assert_eq!(made.id, fresh);
    assert_eq!(made.name, "Muse");
    assert_eq!(made.note.as_deref(), Some("journal notes"));
    assert_eq!(made.scopes, vec![Scope::NodesRead, Scope::NotesWrite]);
    assert_eq!((made.expires_at - made.created_at).whole_days(), 30);
    let was = repo.get("alice", old).await.unwrap().unwrap();
    assert_eq!(was.status, TokenStatus::Revoked);
    assert!(repo.authenticate(&[100; 32]).await.unwrap().is_some());
    assert_eq!(
        repo.authenticate(&[1; 32])
            .await
            .unwrap()
            .unwrap()
            .revoked_at,
        was.revoked_at
    );

    assert_eq!(
        repo.renew("alice", old, uuid::Uuid::new_v4(), 7, None, "r", &[101; 32])
            .await
            .unwrap(),
        Renewed::Revoked
    );
    assert_eq!(
        repo.renew("bob", fresh, uuid::Uuid::new_v4(), 7, None, "r", &[102; 32])
            .await
            .unwrap(),
        Renewed::Missing
    );
    assert_eq!(
        repo.get("alice", fresh).await.unwrap().unwrap().status,
        TokenStatus::Active
    );

    // #481: a renewal may replace the scopes; the name and note stay.
    let widened = uuid::Uuid::new_v4();
    let Renewed::Yes(wide) = repo
        .renew(
            "alice",
            fresh,
            widened,
            7,
            Some(&[Scope::NodesWrite, Scope::ProjectsClose]),
            "w",
            &[105; 32],
        )
        .await
        .unwrap()
    else {
        panic!("renewed")
    };
    assert_eq!(wide.scopes, vec![Scope::NodesWrite, Scope::ProjectsClose]);
    assert_eq!(wide.name, "Muse");
    assert_eq!(
        repo.get("alice", fresh).await.unwrap().unwrap().status,
        TokenStatus::Revoked
    );
    let fresh = widened;

    // Two renewals at once: one wins, the other finds it revoked.
    let (a, b) = tokio::join!(
        repo.renew(
            "alice",
            fresh,
            uuid::Uuid::new_v4(),
            7,
            None,
            "s",
            &[103; 32]
        ),
        repo.renew(
            "alice",
            fresh,
            uuid::Uuid::new_v4(),
            7,
            None,
            "t",
            &[104; 32]
        ),
    );
    let outcomes = [a.unwrap(), b.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(o, Renewed::Yes(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes.iter().filter(|o| **o == Renewed::Revoked).count(),
        1
    );
}

/// #417: Data health lists the reader's own bodies with vault references it
/// can't use, and plain-text ones it would convert. Someone else's node is
/// never read for them, even one they were given; the admin's counts cover
/// every account.
#[sqlx::test(migrations = "../migrations")]
async fn data_health_lists_vault_references_in_the_readers_own_bodies(pool: PgPool) {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use common::data_health::RuleId;

    let broken = insert_raw_node(
        &pool,
        "alice",
        "article",
        "broken",
        "[](vault:zoho-vault) and [x](vault:nowhere)",
    )
    .await;
    let plain = insert_raw_node(&pool, "alice", "article", "plain", "Pw: ZOHO:\"Admin\"").await;
    insert_raw_node(
        &pool,
        "alice",
        "article",
        "fine",
        "[Admin](vault:zoho-vault)",
    )
    .await;
    insert_raw_node(&pool, "alice", "article", "prose", "Zoho: we should talk").await;
    let bobs = insert_raw_node(&pool, "bob", "article", "bob's", "zoho:\"Bob's\"").await;
    raw_exec(
        &pool,
        "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
         VALUES ($1, 'alice', 'viewer', 'bob')",
        &[bobs],
    )
    .await;

    let report = health(&pool, "alice").await;
    assert_eq!(
        subjects(&report, RuleId::VaultReferenceMalformed),
        vec![broken]
    );
    assert_eq!(
        subjects(&report, RuleId::VaultReferenceConvertible),
        vec![plain]
    );
    let words = &report[&RuleId::VaultReferenceMalformed].items[0].vault;
    assert_eq!(
        words,
        &vec![
            "has no secret name".to_string(),
            "names a vault Trove doesn't know".to_string()
        ]
    );
    assert_eq!(
        report[&RuleId::VaultReferenceConvertible].items[0].vault,
        vec!["ZOHO:\"Admin\"".to_string()]
    );

    let counts = PgDataHealthRepo::new(pool.clone())
        .counts_all()
        .await
        .expect("counts");
    let count = |rule| counts.iter().find(|c| c.rule == rule).map(|c| c.count);
    assert_eq!(count(RuleId::VaultReferenceMalformed), Some(1));
    assert_eq!(count(RuleId::VaultReferenceConvertible), Some(2));
}

// ── An account's own vaults (#417, part B) ───────────────────────────────────

fn vault_input(name: &str, url: Option<&str>) -> common::vault::VaultInput {
    common::vault::VaultInput {
        name: name.to_string(),
        url: url.map(str::to_string),
        expected_updated_at: None,
    }
}

/// A vault is its owner's alone, its rules are checked against the
/// account's vaults under the account's lock (two saves at once can't give
/// two vaults one word), and a save lands only at the version it read.
#[sqlx::test(migrations = "../migrations")]
async fn a_vault_is_its_owners_and_two_saves_cannot_share_a_word(pool: PgPool) {
    use super::vault::{PgVaultRepo, VaultRepo};
    let repo = PgVaultRepo::new(pool.clone());
    let mine = repo
        .create(
            "alice",
            &vault_input("My Vault", Some("https://vault.example/?q={name}")),
        )
        .await
        .expect("alice's");
    assert_eq!(mine.slug, "my-vault");
    // Another account may have one of that name; alice may not twice.
    repo.create("bob", &vault_input("My Vault", None))
        .await
        .expect("bob's own");
    assert!(matches!(
        repo.create("alice", &vault_input("my vault", None)).await,
        Err(EmberTroveError::Validation(_))
    ));

    // Two at once, with one word between them: one lands.
    let at_once = |name: &'static str| {
        let repo = PgVaultRepo::new(pool.clone());
        tokio::spawn(async move { repo.create("alice", &vault_input(name, None)).await })
    };
    let (a, b) = (at_once("Work"), at_once("work"));
    let landed = [a.await.unwrap(), b.await.unwrap()]
        .iter()
        .filter(|r| r.is_ok())
        .count();
    assert_eq!(landed, 1);
    assert_eq!(repo.list("alice").await.unwrap().len(), 2);

    // Bob reaches none of alice's.
    let renamed = common::vault::VaultInput {
        expected_updated_at: Some(mine.updated_at),
        ..vault_input("Renamed", None)
    };
    assert!(matches!(
        repo.update("bob", mine.id, &renamed).await,
        Err(EmberTroveError::NotFound(_))
    ));
    assert!(matches!(
        repo.delete("bob", mine.id).await,
        Err(EmberTroveError::NotFound(_))
    ));

    // A save at an older version writes nothing; at its own it lands, and
    // the slug stays.
    let stale = common::vault::VaultInput {
        expected_updated_at: Some(Timestamp::UNIX_EPOCH),
        ..vault_input("Stale", None)
    };
    assert!(matches!(
        repo.update("alice", mine.id, &stale).await,
        Err(EmberTroveError::PreconditionFailed(_))
    ));
    let saved = repo
        .update("alice", mine.id, &renamed)
        .await
        .expect("saved");
    assert_eq!(
        (saved.name.as_str(), saved.slug.as_str()),
        ("Renamed", "my-vault")
    );
    assert_eq!(saved.url, None);
    assert!(saved.updated_at > mine.updated_at);
    assert!(matches!(
        repo.update("alice", mine.id, &renamed).await,
        Err(EmberTroveError::PreconditionFailed(_))
    ));

    repo.delete("alice", mine.id).await.expect("deleted");
    assert_eq!(repo.list("bob").await.unwrap().len(), 1);
}

/// Data health reads each body against its owner's registry: alice's own
/// vault is known to her and her words for it convert; the same text of
/// bob's names a vault he doesn't have.
#[sqlx::test(migrations = "../migrations")]
async fn data_health_reads_a_body_against_its_owners_own_vaults(pool: PgPool) {
    use super::data_health::{DataHealthRepo, PgDataHealthRepo};
    use super::vault::{PgVaultRepo, VaultRepo};
    use common::data_health::RuleId;
    PgVaultRepo::new(pool.clone())
        .create("alice", &vault_input("Home_Safe", None))
        .await
        .expect("vault");
    let text = "[Router](vault:home-safe) and home_safe:\"Wifi\"";
    let alices = insert_raw_node(&pool, "alice", "article", "a", text).await;
    insert_raw_node(&pool, "bob", "article", "b", text).await;
    // `_` is no wildcard: this one holds none of alice's words.
    insert_raw_node(&pool, "alice", "article", "c", "homeXsafe:\"x\"").await;

    let report = health(&pool, "alice").await;
    assert!(subjects(&report, RuleId::VaultReferenceMalformed).is_empty());
    assert_eq!(
        subjects(&report, RuleId::VaultReferenceConvertible),
        vec![alices]
    );
    let counts = PgDataHealthRepo::new(pool.clone())
        .counts_all()
        .await
        .expect("counts");
    let count = |rule| counts.iter().find(|c| c.rule == rule).map(|c| c.count);
    assert_eq!(count(RuleId::VaultReferenceMalformed), Some(1));
    assert_eq!(count(RuleId::VaultReferenceConvertible), Some(1));
}

/// Format 23: a backup carries every account's vaults; a restore of it
/// replaces them with what `restorable` lets through, and an older
/// archive leaves the live ones alone.
#[sqlx::test(migrations = "../migrations")]
async fn a_backup_carries_the_vaults_and_a_restore_replaces_them(pool: PgPool) {
    use super::vault::{PgVaultRepo, VaultRepo};
    let repo = PgVaultRepo::new(pool.clone());
    let kept = repo
        .create("alice", &vault_input("Kept", Some("https://vault.example")))
        .await
        .expect("kept");
    let mut tx = crate::backup::begin_snapshot(&pool).await.expect("begin");
    let mut data = crate::backup::read_snapshot(&mut tx).await.expect("read");
    drop(tx);
    let archived = data.vault_providers.clone().expect("format 23");
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].owner_id, "alice");
    assert_eq!(archived[0].vault, kept);

    // Made after the backup: the restore takes it away. A hand-edited
    // vault with an address the page must not open never lands.
    repo.create("alice", &vault_input("Later", None))
        .await
        .expect("later");
    let mut edited = archived[0].clone();
    edited.vault.id = uuid::Uuid::new_v4();
    edited.vault.slug = "evil".into();
    edited.vault.name = "Evil".into();
    edited.vault.url = Some("javascript:alert(1)".into());
    data.vault_providers = Some(vec![archived[0].clone(), edited]);
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");
    assert_eq!(repo.list("alice").await.unwrap(), vec![kept.clone()]);

    // An archive from before format 23 holds none: the live ones stay.
    data.vault_providers = None;
    let mut tx = pool.begin().await.expect("tx");
    crate::backup::restore_into(&mut tx, &data)
        .await
        .expect("restore");
    tx.commit().await.expect("commit");
    assert_eq!(repo.list("alice").await.unwrap(), vec![kept]);
}

/// #433: a person's marks are their own; reading twice keeps the first
/// time, a dismissal also reads, and the daily prune takes old marks only.
#[sqlx::test(migrations = "../migrations")]
async fn notification_marks_are_their_owners_and_old_ones_are_pruned(pool: PgPool) {
    use super::notification::{NotificationRepo, PgNotificationRepo};
    let repo = PgNotificationRepo::new(pool.clone());
    let a = "task:one:2026-12-07".to_string();
    let b = "event:two:2026-12-07".to_string();
    let both = vec![a.clone(), b.clone()];

    repo.mark_read("ann", std::slice::from_ref(&a))
        .await
        .unwrap();
    let first: (Timestamp,) =
        sqlx::query_as("SELECT read_at FROM notification_marks WHERE subject_id = 'ann'")
            .fetch_one(&pool)
            .await
            .unwrap();
    repo.mark_read("ann", &both).await.unwrap();
    let again: (Timestamp,) = sqlx::query_as(
        "SELECT read_at FROM notification_marks WHERE subject_id = 'ann' AND key = $1",
    )
    .bind(&a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(first.0, again.0, "a second read keeps the first time");
    repo.dismiss("ann", &b).await.unwrap();

    let mut marks = repo.marks("ann", &both).await.unwrap();
    marks.sort_by(|x, y| x.key.cmp(&y.key));
    assert_eq!(
        marks,
        vec![
            common::notification::Mark {
                key: b.clone(),
                read: true,
                dismissed: true
            },
            common::notification::Mark {
                key: a.clone(),
                read: true,
                dismissed: false
            },
        ]
    );
    // Another account sees none of them.
    assert!(repo.marks("bob", &both).await.unwrap().is_empty());
    repo.dismiss("bob", &a).await.unwrap();
    assert_eq!(repo.marks("ann", &both).await.unwrap().len(), 2);

    sqlx::query("UPDATE notification_marks SET created_at = now() - interval '31 days' WHERE subject_id = 'ann' AND key = $1")
        .bind(&a)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(repo.prune(30).await.unwrap(), 1);
    let left: Vec<String> = repo
        .marks("ann", &both)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.key)
        .collect();
    assert_eq!(left, vec![b]);
    assert_eq!(repo.marks("bob", &both).await.unwrap().len(), 1);
}

/// #455: who a Waiting task waits on, and since when.
mod task_waiting_tests {
    use super::*;
    use crate::repo::company::{CompanyRepo, PgCompanyRepo};
    use crate::repo::person::{PersonRepo, PgPersonRepo};
    use crate::repo::task_waiting::{PgTaskWaitingRepo, TaskWaitingRepo};
    use common::company::CompanyInput;
    use common::id::{CompanyId, NodeId, PersonId, TaskId};
    use common::person::PersonInput;
    use common::task::{TaskStatus, UpdateTaskRequest};
    use common::task_waiting::{PartyRef, WaitingParty};
    use uuid::Uuid;

    #[allow(clippy::expect_used)]
    fn day(d: u32) -> Date {
        common::when::ymd(2026, 12, d).expect("a day")
    }

    async fn project(pool: &PgPool, owner: &str) -> NodeId {
        let id = NodeId(insert_raw_node(pool, owner, "project", "P", "").await);
        own(pool, id, owner).await;
        id
    }

    #[allow(clippy::expect_used)]
    async fn person(pool: &PgPool, owner: &str, name: &str) -> PersonId {
        PgPersonRepo::new(pool.clone())
            .create(
                owner,
                &PersonInput {
                    display_name: name.into(),
                    ..Default::default()
                },
            )
            .await
            .expect("person")
            .id
    }

    #[allow(clippy::expect_used)]
    async fn company(pool: &PgPool, owner: &str, name: &str) -> CompanyId {
        PgCompanyRepo::new(pool.clone())
            .create(
                owner,
                &CompanyInput {
                    name: name.into(),
                    ..CompanyInput::default()
                },
            )
            .await
            .expect("company")
            .id
    }

    #[allow(clippy::expect_used)]
    async fn task(pool: &PgPool, node: NodeId, owner: &str) -> TaskId {
        PgTaskRepo::new(pool.clone())
            .create(
                node,
                owner,
                CreateTaskRequest {
                    node_id: Some(node),
                    ..task_req("t")
                },
            )
            .await
            .expect("task")
            .id
    }

    #[allow(clippy::expect_used)]
    async fn status(pool: &PgPool, t: TaskId, s: TaskStatus, today: Option<Date>) {
        PgTaskRepo::new(pool.clone())
            .update(
                t,
                "x",
                UpdateTaskRequest {
                    status: Some(s),
                    today,
                    ..Default::default()
                },
            )
            .await
            .expect("status");
    }

    #[allow(clippy::unwrap_used, clippy::type_complexity)]
    async fn row(
        pool: &PgPool,
        t: TaskId,
    ) -> Option<(Date, Option<String>, Option<Uuid>, Option<Uuid>)> {
        sqlx::query_as(
            "SELECT since, owner_id, person_id, company_id FROM task_waiting WHERE task_id = $1",
        )
        .bind(t.0)
        .fetch_optional(pool)
        .await
        .unwrap()
    }

    /// The day is stamped, with the caller's today, when a task becomes
    /// Waiting; a repeat of Waiting keeps it; leaving Waiting drops the
    /// row; coming back stamps afresh with no party.
    #[sqlx::test(migrations = "../migrations")]
    async fn the_day_follows_the_status(pool: PgPool) {
        let repo = PgTaskWaitingRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        let t = task(&pool, p, "ann").await;
        let ada = person(&pool, "ann", "Ada").await;
        assert_eq!(row(&pool, t).await, None);

        status(&pool, t, TaskStatus::Waiting, Some(day(3))).await;
        assert_eq!(row(&pool, t).await.map(|r| r.0), Some(day(3)));
        // Read with nobody named: a day and no party (a NULL owner once
        // made the read a 500).
        let read = repo.for_tasks(&[t], "ann").await.unwrap();
        assert_eq!(read[&t].since, day(3));
        assert_eq!(read[&t].on, None);
        repo.set(t, Some(PartyRef::Person(ada)), day(1), "ann")
            .await
            .unwrap();
        status(&pool, t, TaskStatus::Waiting, Some(day(5))).await;
        let kept = row(&pool, t).await.unwrap();
        assert_eq!(
            (kept.0, kept.2),
            (day(1), Some(ada.0)),
            "a repeat changes nothing"
        );

        status(&pool, t, TaskStatus::Open, Some(day(6))).await;
        assert_eq!(row(&pool, t).await, None);
        status(&pool, t, TaskStatus::Waiting, Some(day(7))).await;
        assert_eq!(row(&pool, t).await, Some((day(7), None, None, None)));
        // An older tab sends no day: the server's.
        status(&pool, t, TaskStatus::Done, None).await;
        status(&pool, t, TaskStatus::Waiting, None).await;
        assert!(row(&pool, t).await.is_some());
    }

    /// SECURITY: a party is the setter's own, found by id AND setter in
    /// the statement that writes; another account's reads as missing and
    /// writes nothing. The database's keys hold it for any other writer.
    #[sqlx::test(migrations = "../migrations")]
    async fn only_ones_own_party_is_set(pool: PgPool) {
        let repo = PgTaskWaitingRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        grant(&pool, p, "bob", "editor").await;
        let t = task(&pool, p, "ann").await;
        status(&pool, t, TaskStatus::Waiting, Some(day(3))).await;
        let anns = person(&pool, "ann", "Ada").await;
        let bobs = company(&pool, "bob", "Acme").await;

        let err = repo
            .set(t, Some(PartyRef::Person(anns)), day(2), "bob")
            .await
            .unwrap_err();
        assert!(matches!(err, EmberTroveError::NotFound(_)), "{err:?}");
        assert_eq!(row(&pool, t).await.unwrap().1, None, "nothing written");
        repo.set(t, Some(PartyRef::Company(bobs)), day(2), "bob")
            .await
            .unwrap();
        assert_eq!(
            row(&pool, t).await,
            Some((day(2), Some("bob".into()), None, Some(bobs.0)))
        );
        repo.set(t, None, day(1), "bob").await.unwrap();
        assert_eq!(row(&pool, t).await, Some((day(1), None, None, None)));

        // A raw write of ann's person under bob's name breaks the key.
        let raw = sqlx::query(
            "UPDATE task_waiting SET owner_id = 'bob', person_id = $2 WHERE task_id = $1",
        )
        .bind(t.0)
        .bind(anns.0)
        .execute(&pool)
        .await;
        assert!(raw.is_err());
    }

    /// SECURITY: a party is named to its owner, with its id; to another
    /// reader only while the party's owner can still open the node, and
    /// never with the id; otherwise "someone". Only Waiting live tasks.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_party_is_named_by_the_mentions_rule(pool: PgPool) {
        let repo = PgTaskWaitingRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        grant(&pool, p, "bob", "editor").await;
        grant(&pool, p, "cy", "viewer").await;
        let t = task(&pool, p, "ann").await;
        status(&pool, t, TaskStatus::Waiting, Some(day(3))).await;
        let acme = company(&pool, "bob", "Acme").await;
        repo.set(t, Some(PartyRef::Company(acme)), day(2), "bob")
            .await
            .unwrap();

        let told = |reader: &'static str| {
            let repo = &repo;
            async move {
                repo.for_tasks(&[t], reader)
                    .await
                    .unwrap()
                    .remove(&t)
                    .and_then(|w| w.on)
            }
        };
        assert_eq!(
            told("bob").await,
            Some(WaitingParty::Company {
                id: Some(acme),
                name: "Acme".into()
            })
        );
        assert_eq!(
            told("ann").await,
            Some(WaitingParty::Company {
                id: None,
                name: "Acme".into()
            })
        );
        assert_eq!(
            told("cy").await,
            Some(WaitingParty::Company {
                id: None,
                name: "Acme".into()
            })
        );
        // Bob loses the share: his company is no longer named to others.
        sqlx::query("DELETE FROM permissions WHERE node_id = $1 AND subject_id = 'bob'")
            .bind(p.0)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(told("ann").await, Some(WaitingParty::Someone));
        assert_eq!(told("cy").await, Some(WaitingParty::Someone));
        assert_eq!(
            told("bob").await,
            Some(WaitingParty::Company {
                id: Some(acme),
                name: "Acme".into()
            })
        );
        assert_eq!(repo.for_tasks(&[t], "ann").await.unwrap()[&t].since, day(2));

        // Not Waiting, or in the trash: nothing.
        sqlx::query("UPDATE node_tasks SET deleted_at = now() WHERE id = $1")
            .bind(t.0)
            .execute(&pool)
            .await
            .unwrap();
        assert!(repo.for_tasks(&[t], "ann").await.unwrap().is_empty());
    }

    /// A merge of two people (S8c): the Waiting tasks the one who goes
    /// is the party of wait on the kept person, with their day.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_merge_moves_a_tasks_party_to_the_kept_person(pool: PgPool) {
        let repo = PgTaskWaitingRepo::new(pool.clone());
        let people = PgPersonRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        let t = task(&pool, p, "ann").await;
        status(&pool, t, TaskStatus::Waiting, Some(day(3))).await;
        let ada = person(&pool, "ann", "Ada").await;
        let abe = person(&pool, "ann", "Abe").await;
        repo.set(t, Some(PartyRef::Person(abe)), day(2), "ann")
            .await
            .unwrap();
        let plan = people.merge_plan("ann", ada, abe).await.unwrap();
        people.merge("ann", ada, abe, &plan.token).await.unwrap();
        assert_eq!(
            row(&pool, t).await,
            Some((day(2), Some("ann".into()), Some(ada.0), None))
        );
    }

    #[allow(clippy::expect_used)]
    async fn snapshot(pool: &PgPool) -> common::backup::BackupData {
        let mut tx = crate::backup::begin_snapshot(pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        serde_json::from_str(&serde_json::to_string(&data).expect("write")).expect("read back")
    }

    #[allow(clippy::expect_used)]
    async fn restore(pool: &PgPool, data: &common::backup::BackupData) {
        let mut tx = pool.begin().await.expect("begin");
        crate::backup::restore_into(&mut tx, data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
    }

    /// Backup format 26: a Waiting task's day and party come back as they
    /// were; an edited archive can't put one account's person under
    /// another's name; an older archive keeps the live rows.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_tasks_waiting_on_comes_back_from_a_backup(pool: PgPool) {
        let repo = PgTaskWaitingRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        let t = task(&pool, p, "ann").await;
        status(&pool, t, TaskStatus::Waiting, Some(day(3))).await;
        let ada = person(&pool, "ann", "Ada").await;
        repo.set(t, Some(PartyRef::Person(ada)), day(2), "ann")
            .await
            .unwrap();
        let archive = snapshot(&pool).await;
        assert_eq!(archive.task_waiting.as_ref().map(Vec::len), Some(1));

        repo.set(t, None, day(1), "ann").await.unwrap();
        restore(&pool, &archive).await;
        let back = (day(2), Some("ann".to_string()), Some(ada.0), None);
        assert_eq!(row(&pool, t).await, Some(back.clone()));

        // SECURITY: Ada under another account's name: the day only.
        let mut edited = archive.clone();
        for r in edited.task_waiting.as_mut().unwrap() {
            r.owner_id = Some("bob".into());
        }
        restore(&pool, &edited).await;
        assert_eq!(row(&pool, t).await, Some((day(2), None, None, None)));

        // An archive from before format 26: the live row stays.
        restore(&pool, &archive).await;
        let mut older = archive.clone();
        older.task_waiting = None;
        restore(&pool, &older).await;
        assert_eq!(row(&pool, t).await, Some(back));
    }

    /// Migration 078 on the schema before it: a task already Waiting is
    /// given no day (none is made up, the completed_at rule), and stays
    /// Waiting.
    #[sqlx::test(migrations = false)]
    async fn migration_078_makes_up_no_day(pool: PgPool) {
        super::apply_migrations(&pool, |v| v < 78).await;
        let node = insert_raw_node(&pool, "ann", "project", "P", "").await;
        sqlx::query(
            "INSERT INTO node_tasks (node_id, owner_id, title, status) \
             VALUES ($1, 'ann', 'old', 'waiting')",
        )
        .bind(node)
        .execute(&pool)
        .await
        .unwrap();
        super::apply_migrations(&pool, |v| v == 78).await;
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM task_waiting")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 0);
        let waiting: i64 =
            sqlx::query_scalar("SELECT count(*) FROM node_tasks WHERE status = 'waiting'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(waiting, 1);
        super::apply_migrations(&pool, |v| v > 78).await;
    }

    /// A party deleted is cleared with its owner; the day stays.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_deleted_party_is_cleared_and_the_day_kept(pool: PgPool) {
        let repo = PgTaskWaitingRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        let t = task(&pool, p, "ann").await;
        status(&pool, t, TaskStatus::Waiting, Some(day(3))).await;
        let ada = person(&pool, "ann", "Ada").await;
        repo.set(t, Some(PartyRef::Person(ada)), day(2), "ann")
            .await
            .unwrap();
        PgPersonRepo::new(pool.clone())
            .delete("ann", ada)
            .await
            .unwrap();
        assert_eq!(row(&pool, t).await, Some((day(2), None, None, None)));
    }
}

/// #457: a debrief is one transaction.
mod debrief_tests {
    use super::*;
    use crate::repo::activity::ActivityActor;
    use crate::repo::debrief::{DebriefRepo, PgDebriefRepo};
    use crate::repo::event::EventRepo;
    use crate::repo::person::{PersonRepo, PgPersonRepo};
    use common::brief::BriefInput;
    use common::debrief::{Call, DebriefRequest, TheyOwe, WeOwe, plan};
    use common::id::{EventId, NodeId, PersonId};
    use common::person::PersonInput;
    use common::task_waiting::PartyRef;

    #[allow(clippy::expect_used)]
    fn day(d: u32) -> Date {
        common::when::ymd(2026, 12, d).expect("a day")
    }

    fn actor(who: &str) -> ActivityActor {
        ActivityActor {
            subject_id: who.to_string(),
            metadata: serde_json::json!({}),
        }
    }

    #[allow(clippy::expect_used)]
    async fn person(pool: &PgPool, owner: &str, name: &str) -> PersonId {
        PgPersonRepo::new(pool.clone())
            .create(
                owner,
                &PersonInput {
                    display_name: name.into(),
                    ..Default::default()
                },
            )
            .await
            .expect("person")
            .id
    }

    fn request(on: PartyRef, brief: Option<BriefInput>) -> DebriefRequest {
        DebriefRequest {
            event_id: None,
            note: "Pilot agreed.".into(),
            we_owe: vec![WeOwe {
                title: "Send quote".into(),
                due: Some(day(12)),
            }],
            they_owe: vec![TheyOwe {
                title: "Signed NDA".into(),
                on,
            }],
            brief,
            today: day(9),
        }
    }

    #[allow(clippy::unwrap_used)] // a test helper: a failed count fails the test
    async fn counts(pool: &PgPool, node: NodeId) -> (i64, i64, i64, i64) {
        let one = |sql: &'static str| async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(node.0)
                .fetch_one(pool)
                .await
                .unwrap()
        };
        (
            one("SELECT count(*) FROM node_notes WHERE node_id = $1").await,
            one("SELECT count(*) FROM node_tasks WHERE node_id = $1").await,
            one(
                "SELECT count(*) FROM task_waiting w JOIN node_tasks t ON t.id = w.task_id \
                 WHERE t.node_id = $1",
            )
            .await,
            one("SELECT count(*) FROM project_briefs WHERE node_id = $1").await,
        )
    }

    /// Everything lands: the note under its heading, an open task, a
    /// Waiting task on the caller's own person since the call, the Brief.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_debrief_lands_whole(pool: PgPool) {
        let node = NodeId(insert_raw_node(&pool, "ann", "project", "P", "").await);
        own(&pool, node, "ann").await;
        let ada = person(&pool, "ann", "Ada").await;
        let brief = BriefInput {
            headline: None,
            pitch: "Renewal in March".into(),
            points: vec![],
            expected_updated_at: None,
        };
        let event: uuid::Uuid = sqlx::query_scalar(
            "INSERT INTO events (owner_id, node_id, title, on_day) \
             VALUES ('ann', $1, 'Check-in call', $2) RETURNING id",
        )
        .bind(node.0)
        .bind(day(7))
        .fetch_one(&pool)
        .await
        .unwrap();
        let call = Call {
            id: EventId(event),
            title: "Check-in call",
            on_day: day(7),
        };
        let p = plan(&request(PartyRef::Person(ada), Some(brief)), Some(call)).unwrap();
        let made = PgDebriefRepo::new(pool.clone())
            .record(node, &actor("ann"), p)
            .await
            .unwrap();
        assert!(
            made.note
                .unwrap()
                .body
                .starts_with("**Debrief: Check-in call")
        );
        assert_eq!(made.we_owe.len(), 1);
        assert_eq!(made.we_owe[0].due_date, Some(day(12)));
        assert_eq!(made.they_owe[0].status, common::task::TaskStatus::Waiting);
        assert_eq!(made.brief.unwrap().pitch, "Renewal in March");
        let row: (Date, Option<String>, Option<uuid::Uuid>) = sqlx::query_as(
            "SELECT since, owner_id, person_id FROM task_waiting WHERE task_id = $1",
        )
        .bind(made.they_owe[0].id.0)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row, (day(7), Some("ann".into()), Some(ada.0)));
        assert_eq!(counts(&pool, node).await, (1, 2, 1, 1));
        // The note records its call (#460), and the lists say so.
        let events = crate::repo::event::PgEventRepo::new(pool.clone());
        let listed = events.list_for_node(node, "ann", false).await.unwrap();
        assert!(listed.events[0].debriefed);
        // A note in the trash debriefs nothing.
        sqlx::query("UPDATE node_notes SET deleted_at = now() WHERE debrief_of = $1")
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        let listed = events.list_for_node(node, "ann", false).await.unwrap();
        assert!(!listed.events[0].debriefed);
    }

    /// #460, format 27: a restore brings back which note debriefs which
    /// call, keeps the note's dates, and an older archive keeps the live
    /// links.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_brings_back_which_note_debriefs_which_call(pool: PgPool) {
        let node = NodeId(insert_raw_node(&pool, "ann", "project", "P", "").await);
        own(&pool, node, "ann").await;
        let event: uuid::Uuid = sqlx::query_scalar(
            "INSERT INTO events (owner_id, node_id, title, on_day) \
             VALUES ('ann', $1, 'Call', $2) RETURNING id",
        )
        .bind(node.0)
        .bind(day(7))
        .fetch_one(&pool)
        .await
        .unwrap();
        let (note, updated): (uuid::Uuid, common::when::Timestamp) = sqlx::query_as(
            "INSERT INTO node_notes (node_id, owner_id, body, debrief_of, created_at) \
             VALUES ($1, 'ann', 'said', $2, now() - interval '1 day') \
             RETURNING id, updated_at",
        )
        .bind(node.0)
        .bind(event)
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut tx = crate::backup::begin_snapshot(&pool).await.unwrap();
        let data = crate::backup::read_snapshot(&mut tx).await.unwrap();
        drop(tx);
        assert_eq!(data.debrief_links.as_deref().map(<[_]>::len), Some(1));
        let linked = || async {
            sqlx::query_as::<_, (Option<uuid::Uuid>, common::when::Timestamp)>(
                "SELECT debrief_of, updated_at FROM node_notes WHERE id = $1",
            )
            .bind(note)
            .fetch_one(&pool)
            .await
            .unwrap()
        };
        for archive in [
            data.clone(),
            common::backup::BackupData {
                debrief_links: None,
                ..data
            },
        ] {
            let mut tx = pool.begin().await.unwrap();
            crate::backup::restore_into(&mut tx, &archive)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            assert_eq!(linked().await, (Some(event), updated));
        }
    }

    /// #460 (D4): "No debrief needed" is each reader's own, and goes
    /// with its event.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_no_debrief_mark_is_its_readers_own(pool: PgPool) {
        let node = NodeId(insert_raw_node(&pool, "ann", "project", "P", "").await);
        own(&pool, node, "ann").await;
        sqlx::query(
            "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
             VALUES ($1, 'bob', 'viewer', 'ann')",
        )
        .bind(node.0)
        .execute(&pool)
        .await
        .unwrap();
        let event: uuid::Uuid = sqlx::query_scalar(
            "INSERT INTO events (owner_id, node_id, title, on_day) \
             VALUES ('ann', $1, 'Call', $2) RETURNING id",
        )
        .bind(node.0)
        .bind(day(7))
        .fetch_one(&pool)
        .await
        .unwrap();
        let events = crate::repo::event::PgEventRepo::new(pool.clone());
        events
            .set_no_debrief_needed(EventId(event), "bob", true)
            .await
            .unwrap();
        events
            .set_no_debrief_needed(EventId(event), "bob", true)
            .await
            .unwrap();
        let marked = |who: &'static str| {
            let events = &events;
            async move { events.list(who, day(1), day(30)).await.unwrap().events[0].no_debrief_needed }
        };
        assert!(marked("bob").await);
        assert!(!marked("ann").await);
        assert_eq!(
            events.review_of(EventId(event), "bob").await.unwrap(),
            (false, true)
        );
        events
            .set_no_debrief_needed(EventId(event), "bob", false)
            .await
            .unwrap();
        assert!(!marked("bob").await);
        // A mark on an event that is gone is a 404, and the mark goes with it.
        events
            .set_no_debrief_needed(EventId(event), "bob", true)
            .await
            .unwrap();
        sqlx::query("DELETE FROM events WHERE id = $1")
            .bind(event)
            .execute(&pool)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM review_marks")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
        assert!(matches!(
            events
                .set_no_debrief_needed(EventId(event), "bob", true)
                .await,
            Err(EmberTroveError::NotFound(_))
        ));
    }

    /// SECURITY: another account's person is refused in its insert, and
    /// the Brief, the note and the first task go with it. So does a Brief
    /// edited from a version that is no longer there.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_debrief_that_fails_anywhere_writes_nothing(pool: PgPool) {
        let node = NodeId(insert_raw_node(&pool, "ann", "project", "P", "").await);
        own(&pool, node, "ann").await;
        grant(&pool, node, "bob", "editor").await;
        let anns = person(&pool, "ann", "Ada").await;
        let brief = || BriefInput {
            headline: None,
            pitch: "New words".into(),
            points: vec![],
            expected_updated_at: None,
        };
        let repo = PgDebriefRepo::new(pool.clone());
        let p = plan(&request(PartyRef::Person(anns), Some(brief())), None).unwrap();
        let err = repo.record(node, &actor("bob"), p).await.unwrap_err();
        assert!(matches!(err, EmberTroveError::NotFound(_)), "{err:?}");
        assert_eq!(counts(&pool, node).await, (0, 0, 0, 0));

        // A Brief that exists now, edited as if there were none: 412.
        let first = plan(
            &DebriefRequest {
                note: String::new(),
                we_owe: vec![],
                they_owe: vec![],
                ..request(PartyRef::Person(anns), Some(brief()))
            },
            None,
        )
        .unwrap();
        repo.record(node, &actor("ann"), first).await.unwrap();
        let stale = plan(&request(PartyRef::Person(anns), Some(brief())), None).unwrap();
        let err = repo.record(node, &actor("ann"), stale).await.unwrap_err();
        assert!(
            matches!(err, EmberTroveError::PreconditionFailed(_)),
            "{err:?}"
        );
        assert_eq!(counts(&pool, node).await, (0, 0, 0, 1));
    }
}

/// #460 (D6): the review day is Friday until chosen, one row per account,
/// and the database refuses a number that is no day.
#[sqlx::test(migrations = "../migrations")]
async fn the_review_day_is_each_accounts_own(pool: PgPool) {
    use crate::repo::notification::{NotificationRepo, PgNotificationRepo};
    use common::review::ReviewSettings;
    let repo = PgNotificationRepo::new(pool.clone());
    assert_eq!(
        repo.review_settings("ann").await.unwrap(),
        ReviewSettings { weekday: 5 }
    );
    repo.set_review_settings("ann", ReviewSettings { weekday: 2 })
        .await
        .unwrap();
    repo.set_review_settings("ann", ReviewSettings { weekday: 7 })
        .await
        .unwrap();
    assert_eq!(
        repo.review_settings("ann").await.unwrap(),
        ReviewSettings { weekday: 7 }
    );
    assert_eq!(
        repo.review_settings("bob").await.unwrap(),
        ReviewSettings { weekday: 5 }
    );
    assert!(
        repo.set_review_settings("bob", ReviewSettings { weekday: 9 })
            .await
            .is_err()
    );
}

/// #467: the decision flag on a task.
mod decision_tests {
    use super::*;
    use common::backup::BackupData;
    use common::id::{NodeId, TaskId};

    #[allow(clippy::expect_used)]
    fn day(d: u32) -> Date {
        common::when::ymd(2026, 12, d).expect("a day")
    }

    async fn project(pool: &PgPool, owner: &str) -> NodeId {
        let id = NodeId(insert_raw_node(pool, owner, "project", "P", "").await);
        own(pool, id, owner).await;
        id
    }

    #[allow(clippy::expect_used)]
    async fn task(pool: &PgPool, node: NodeId) -> TaskId {
        PgTaskRepo::new(pool.clone())
            .create(
                node,
                "ann",
                CreateTaskRequest {
                    node_id: Some(node),
                    ..task_req("t")
                },
            )
            .await
            .expect("task")
            .id
    }

    #[allow(clippy::expect_used)]
    async fn patch(pool: &PgPool, t: TaskId, req: UpdateTaskRequest) -> Option<Date> {
        PgTaskRepo::new(pool.clone())
            .update(t, "ann", req)
            .await
            .expect("update")
            .decision_since
    }

    fn flag(on: bool, today: Option<Date>) -> UpdateTaskRequest {
        UpdateTaskRequest {
            decision: Some(on),
            today,
            ..Default::default()
        }
    }

    fn to(s: TaskStatus) -> UpdateTaskRequest {
        UpdateTaskRequest {
            status: Some(s),
            ..Default::default()
        }
    }

    #[allow(clippy::unwrap_used)]
    async fn stored(pool: &PgPool, t: TaskId) -> Option<Date> {
        sqlx::query_scalar("SELECT decision_since FROM node_tasks WHERE id = $1")
            .bind(t.0)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    /// Set with the setter's day, kept on a second set, cleared by
    /// `false`, untouched by a save that doesn't mention it.
    #[sqlx::test(migrations = "../migrations")]
    async fn the_flag_is_stamped_once_kept_and_cleared(pool: PgPool) {
        let p = project(&pool, "ann").await;
        let t = task(&pool, p).await;
        assert_eq!(stored(&pool, t).await, None, "a new task has none");
        assert_eq!(
            patch(&pool, t, flag(true, Some(day(3)))).await,
            Some(day(3))
        );
        assert_eq!(
            patch(&pool, t, flag(true, Some(day(9)))).await,
            Some(day(3)),
            "a second set keeps the day it was first asked"
        );
        let rename = UpdateTaskRequest {
            title: Some("renamed".into()),
            ..Default::default()
        };
        assert_eq!(patch(&pool, t, rename).await, Some(day(3)));
        assert_eq!(patch(&pool, t, flag(false, None)).await, None);
        // No day sent (an older client): the server's.
        assert!(patch(&pool, t, flag(true, None)).await.is_some());
    }

    /// Every way out of Open ends the flag, in the statement that writes
    /// the status: Waiting, Done, Cancelled, and the cascade's cancel.
    #[sqlx::test(migrations = "../migrations")]
    async fn leaving_open_by_any_write_clears_the_flag(pool: PgPool) {
        let p = project(&pool, "ann").await;
        for s in [TaskStatus::Waiting, TaskStatus::Done, TaskStatus::Cancelled] {
            let t = task(&pool, p).await;
            patch(&pool, t, flag(true, Some(day(3)))).await;
            assert_eq!(patch(&pool, t, to(s.clone())).await, None, "{s:?}");
            // Reopened, it stays clear.
            assert_eq!(patch(&pool, t, to(TaskStatus::Open)).await, None);
        }
        let t = task(&pool, p).await;
        patch(&pool, t, flag(true, Some(day(3)))).await;
        let mut conn = pool.acquire().await.unwrap();
        let n = crate::repo::task::cancel_open_on(&mut conn, &[t.0])
            .await
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(stored(&pool, t).await, None, "the cascade's cancel");
        // Reopened and flagged in one save.
        let both = UpdateTaskRequest {
            status: Some(TaskStatus::Open),
            ..flag(true, Some(day(5)))
        };
        assert_eq!(patch(&pool, t, both).await, Some(day(5)));
        // A flag on a stored task that is not Open (a write that raced the
        // route's check) is not stored, and is not a failed write.
        patch(&pool, t, to(TaskStatus::Waiting)).await;
        assert_eq!(patch(&pool, t, flag(true, Some(day(6)))).await, None);
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn the_database_refuses_a_flag_on_a_task_that_is_not_open(pool: PgPool) {
        let p = project(&pool, "ann").await;
        let t = task(&pool, p).await;
        let raw = sqlx::query(
            "UPDATE node_tasks SET status = 'waiting', decision_since = '2026-12-03' \
             WHERE id = $1",
        )
        .bind(t.0)
        .execute(&pool)
        .await;
        assert!(raw.is_err(), "migration 081's CHECK");
    }

    #[allow(clippy::expect_used)]
    async fn snapshot(pool: &PgPool) -> BackupData {
        let mut tx = crate::backup::begin_snapshot(pool).await.expect("begin");
        let data = crate::backup::read_snapshot(&mut tx).await.expect("read");
        drop(tx);
        serde_json::from_str(&serde_json::to_string(&data).expect("write")).expect("read back")
    }

    #[allow(clippy::expect_used)]
    async fn restore(pool: &PgPool, data: &BackupData) {
        let mut tx = pool.begin().await.expect("begin");
        crate::backup::restore_into(&mut tx, data)
            .await
            .expect("restore");
        tx.commit().await.expect("commit");
    }

    /// Format 28 carries the flag; an older archive (no field) and a
    /// hand-edited flag on a task that isn't Open restore with none.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_restore_brings_the_flag_back_on_open_tasks_only(pool: PgPool) {
        let p = project(&pool, "ann").await;
        let t = task(&pool, p).await;
        patch(&pool, t, flag(true, Some(day(3)))).await;
        let archive = snapshot(&pool).await;
        patch(&pool, t, flag(false, None)).await;
        restore(&pool, &archive).await;
        assert_eq!(stored(&pool, t).await, Some(day(3)));

        let mut older = serde_json::to_value(&archive).unwrap();
        for task in older["tasks"].as_array_mut().unwrap() {
            task.as_object_mut().unwrap().remove("decision_since");
        }
        let older: BackupData = serde_json::from_value(older).unwrap();
        restore(&pool, &older).await;
        assert_eq!(stored(&pool, t).await, None);

        let mut edited = archive.clone();
        for task in &mut edited.tasks {
            task.status = TaskStatus::Waiting;
        }
        restore(&pool, &edited).await;
        assert_eq!(stored(&pool, t).await, None, "not a failed restore");
    }

    /// #467: "Keep undated" writes a row only for the caller's own live
    /// task on a node they see, and the row goes with the task.
    #[sqlx::test(migrations = "../migrations")]
    async fn a_keep_is_only_of_ones_own_live_task_on_a_node_one_sees(pool: PgPool) {
        use crate::repo::review_kept::{PgReviewKeptRepo, ReviewKeptRepo};
        let repo = PgReviewKeptRepo::new(pool.clone());
        let p = project(&pool, "ann").await;
        let mine = task(&pool, p).await;
        assert!(repo.keep("ann", mine).await.unwrap());
        assert!(
            repo.keep("ann", mine).await.unwrap(),
            "a second keep renews it"
        );
        assert_eq!(repo.list("ann").await.unwrap().len(), 1);
        // Someone else, an admin included: nothing.
        assert!(!repo.keep("bob", mine).await.unwrap());
        assert!(repo.list("bob").await.unwrap().is_empty());
        assert!(
            !repo
                .keep("ann", TaskId(uuid::Uuid::new_v4()))
                .await
                .unwrap()
        );
        // Her own task on a node she no longer sees (a revoked share).
        let theirs = project(&pool, "bob").await;
        let hidden = PgTaskRepo::new(pool.clone())
            .create(
                theirs,
                "ann",
                CreateTaskRequest {
                    node_id: Some(theirs),
                    ..task_req("on bob's")
                },
            )
            .await
            .unwrap()
            .id;
        assert!(!repo.keep("ann", hidden).await.unwrap());
        // In the trash: nothing.
        let trashed = task(&pool, p).await;
        PgTaskRepo::new(pool.clone()).delete(trashed).await.unwrap();
        assert!(!repo.keep("ann", trashed).await.unwrap());
        // Deleted for good: the row goes with it.
        sqlx::query("DELETE FROM node_tasks WHERE id = $1")
            .bind(mine.0)
            .execute(&pool)
            .await
            .unwrap();
        assert!(repo.list("ann").await.unwrap().is_empty());
    }

    /// Migration 081 on the schema before it: every task keeps what it
    /// had, and none is flagged.
    #[sqlx::test(migrations = false)]
    async fn migration_081_flags_no_task(pool: PgPool) {
        super::apply_migrations(&pool, |v| v < 81).await;
        let node = insert_raw_node(&pool, "ann", "project", "P", "").await;
        for s in ["open", "waiting", "done", "cancelled"] {
            sqlx::query(
                "INSERT INTO node_tasks (node_id, owner_id, title, status, completed_at) \
                 VALUES ($1, 'ann', $2, $2::task_status, \
                         CASE WHEN $2 = 'done' THEN now() END)",
            )
            .bind(node)
            .bind(s)
            .execute(&pool)
            .await
            .unwrap();
        }
        let before: Vec<(String, String)> =
            sqlx::query_as("SELECT title, status::text FROM node_tasks ORDER BY title")
                .fetch_all(&pool)
                .await
                .unwrap();
        super::apply_migrations(&pool, |v| v == 81).await;
        let after: Vec<(String, String, Option<Date>)> = sqlx::query_as(
            "SELECT title, status::text, decision_since FROM node_tasks ORDER BY title",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            after,
            before
                .into_iter()
                .map(|(t, s)| (t, s, None))
                .collect::<Vec<_>>()
        );
        super::apply_migrations(&pool, |v| v > 81).await;
    }
}
