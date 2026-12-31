//! Personal API tokens (#412): a credential for an agent or a script, made
//! by a person for themself, narrower than their session.
//!
//! - A token acts as its owner **without any role**: an admin's token is
//!   an ordinary account (its claims carry no `admin`), so it reads what
//!   the owner owns or was given, never every account's nodes.
//! - It reaches only the routes [`scope_for`] names for one of its
//!   [`Scope`]s. Every other route, including any added later, is refused
//!   (403): the list is the whole of what a token may call.
//! - The secret is `et_pat_` and 64 hex characters (256 random bits). The
//!   server keeps its SHA-256 and a short [`display_prefix`]; the secret is
//!   answered once, when the token is made.
//! - It expires ([`EXPIRY_DAYS`], at most [`MAX_DAYS`]) and can be revoked.
//!   Tokens are managed with a session only.

use crate::node::NodeStatus;
use crate::when::Timestamp;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What every secret starts with, so the API can tell a token from a
/// Cognito JWT in the same header.
pub const SECRET_PREFIX: &str = "et_pat_";
/// Hex characters after [`SECRET_PREFIX`] (32 random bytes).
pub const SECRET_HEX_LEN: usize = 64;
/// Characters of the secret after the prefix kept for the list.
pub const SHOWN_HEX: usize = 6;
/// The expiry choices offered, in days; [`DEFAULT_DAYS`] is preselected.
pub const EXPIRY_DAYS: [u16; 3] = [7, 30, 90];
pub const DEFAULT_DAYS: u16 = 30;
/// The longest a token may live (also a CHECK in migration 068).
pub const MAX_DAYS: u16 = 90;
/// Tokens an account may have that are neither revoked nor expired.
pub const MAX_ACTIVE: i64 = 10;
pub const MAX_NAME: usize = 80;
pub const MAX_NOTE: usize = 500;
/// The last-used snapshot is written at most once per this many seconds.
pub const LAST_USED_EVERY_SECS: i64 = 60;

/// What a token may do.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
pub enum Scope {
    /// Read nodes, their links, notes, tasks and History; search; the graph.
    #[serde(rename = "nodes:read")]
    NodesRead,
    /// Add notes to nodes the owner may edit (stage 2). Never edit (that
    /// is [`Scope::NotesEdit`]) or delete one ([`Scope::NotesDelete`]).
    #[serde(rename = "notes:write")]
    NotesWrite,
    /// Change a node's body and a Project's Brief (stage 3), always at a
    /// stated version, and park or re-activate a Project (#465). Never a
    /// title, a status, a link, a task or a delete, and never close a
    /// Project: that is [`Scope::ProjectsClose`].
    #[serde(rename = "nodes:write")]
    NodesWrite,
    /// Look up the owner's People to match a name or an address (owner
    /// decision, 2026-12-06): name, company line, position and email
    /// addresses only (`common::person_directory`). Its own scope, so a
    /// token that reads nodes doesn't also read contacts.
    #[serde(rename = "people:read")]
    PeopleRead,
    /// Add tasks to Projects the owner may edit, and change them (owner
    /// decision, 2026-12-06). Never delete, restore or reorder one, nor
    /// touch its dependencies.
    #[serde(rename = "tasks:write")]
    TasksWrite,
    /// Create a node (owner decision, 2026-12-06: create only). Never
    /// delete, rename or change its status; a body afterwards needs
    /// `nodes:write`.
    #[serde(rename = "nodes:create")]
    NodesCreate,
    /// Make a link between two nodes, a home included, under the app's
    /// rules. Never delete (that is `edges:delete`) or convert one.
    #[serde(rename = "edges:write")]
    EdgesWrite,
    /// Add a person to the registry and put a person on a node. Never
    /// change or delete an existing person, nor change or remove a
    /// membership.
    #[serde(rename = "people:write")]
    PeopleWrite,
    /// Read the calendar's events and a node's events.
    #[serde(rename = "events:read")]
    EventsRead,
    /// Add an event, and name a person on one. Never change or delete an
    /// event.
    #[serde(rename = "events:write")]
    EventsWrite,
    /// Close a Project, complete or cancelled (#465, owner decision
    /// 2026-12-13), with `nodes:write`, which opens the state route. Its
    /// own scope because a token gets no confirmation: closing cancels
    /// the open tasks and sub-Projects under the project, and re-opening
    /// it brings none of them back. `nodes:write` alone must not be able
    /// to cancel work in bulk.
    #[serde(rename = "projects:close")]
    ProjectsClose,
    /// List, add, remove and reorder the owner's **node** favorites in the
    /// sidebar (#472, owner decision 2026-12-14). Never a web link
    /// (`favorite::token_sees`), and never the node-wide pin flag.
    #[serde(rename = "favorites:write")]
    FavoritesWrite,
    /// List a node's attachments and download one (#488, owner decision
    /// 2026-12-15). Its own scope: a file can hold far more than a note,
    /// so neither `nodes:read` nor `files:write` opens it.
    #[serde(rename = "files:read")]
    FilesRead,
    /// Upload a file to a node the owner may edit (#488), up to
    /// [`MAX_UPLOAD_BYTES`]. Never read, replace or delete one.
    #[serde(rename = "files:write")]
    FilesWrite,
    /// Delete a file from a node the owner may edit (#517, owner decision
    /// 2026-12-19). Its own scope, implied by nothing: it is the one token
    /// write that can't be undone (no trash, no version), so a token that
    /// uploads must not also be able to destroy.
    #[serde(rename = "files:delete")]
    FilesDelete,
    /// Change a node's title (#517, owner decision 2026-12-19), with
    /// `nodes:write`, which opens the save route. Its own scope because a
    /// title has no version: the way back is the `renamed` line in
    /// Activity, which holds the old title.
    #[serde(rename = "nodes:rename")]
    NodesRename,
    /// Set a node to draft or published (owner decision, 2026-12-24), with
    /// `nodes:write`, which opens the save route. Never archived: that
    /// hides a node from every list. Its own scope, so no token made
    /// before it can say a node is finished. Both are labels: neither
    /// changes who can see the node.
    #[serde(rename = "nodes:publish")]
    NodesPublish,
    /// Read one person's whole card (#494, owner decision 2026-12-16):
    /// phones, postal addresses, the birthday and the notes too. Its own
    /// scope: `people:read` was limited to the matching fields, and a
    /// token that holds it must not gain the rest.
    #[serde(rename = "people:details")]
    PeopleDetails,
    /// Change fields of a person (#494), at the version that was read
    /// (`common::person::PersonPatch`). Never delete or merge one.
    #[serde(rename = "people:edit")]
    PeopleEdit,
    /// Create a tag, and put one of the owner's tags on a node the owner
    /// may edit or take it off (#507). Never rename or delete a tag:
    /// deleting one takes it off every node at once. Reading the tags
    /// stays `nodes:read`'s.
    #[serde(rename = "tags:write")]
    TagsWrite,
    /// Change the words or the date of a note the owner wrote, typed in the
    /// app or not (#520; owner decision 2026-12-23, which lifted "only a note written
    /// with a token"), at the version that was read. Never a colour, never
    /// a delete. Its own scope, implied by nothing: a note has no versions,
    /// so the words replaced are gone.
    #[serde(rename = "notes:edit")]
    NotesEdit,
    /// Delete a note its owner may delete in the app, typed there or not
    /// (owner decision, 2026-12-23: the owner writes through an assistant,
    /// so who typed a note says nothing about whose it is), at the version
    /// that was read. Never a restore. Its own scope, implied by nothing: a
    /// token that adds or corrects notes must not also be able to take
    /// them off a node.
    #[serde(rename = "notes:delete")]
    NotesDelete,
    /// Delete saved versions of a node its owner owns (owner decision,
    /// 2026-12-25), so that a password taken out of a body can be taken
    /// out of its history too. Never the current text. Its own scope,
    /// implied by nothing, `nodes:write` least of all: the versions are
    /// the way back from what a `nodes:write` token does to a body, and
    /// this one can't be undone.
    #[serde(rename = "versions:delete")]
    VersionsDelete,
    /// Remove a link the owner could remove in the app (#567): an editor
    /// of its source, or of either end for a home or a `related_to` link.
    /// Never a wiki link, never a conversion, never the bulk "links not
    /// shown" clear. Its own scope, implied by nothing: `edges:write`
    /// creates and never deletes (owner decision, 2026-12-06), and a link
    /// has no History, so a removed one leaves no trail to remake it from.
    #[serde(rename = "edges:delete")]
    EdgesDelete,
    /// Delete a task the owner could delete in the app (#572): one on a
    /// node they may edit. Never a restore, a reorder or a dependency.
    /// Its own scope, implied by nothing: `tasks:write` adds and changes
    /// and never deletes (owner decision, 2026-12-06). The delete is the
    /// app's own (the trash), but the app has no page that lists deleted
    /// tasks and no token restores one, so to its owner a task deleted
    /// this way is gone.
    #[serde(rename = "tasks:delete")]
    TasksDelete,
}

/// The largest file a token may upload: the app's own limit (#517, owner
/// decision 2026-12-19; it was 10 MB since #488). SECURITY: the tradeoff
/// taken is that a leaked `files:write` token fills the store five times
/// faster; `files:write` stays a scope nothing else implies.
///
/// The route's body limit is the same number and counts the multipart
/// framing too, so it is the one that refuses first today. The check in
/// `read_upload` stays, so a token's limit holds by itself if the two
/// numbers ever differ again.
pub const MAX_UPLOAD_BYTES: usize = crate::attachment::MAX_BYTES;

/// The refusal of a token's upload past [`MAX_UPLOAD_BYTES`].
pub const UPLOAD_TOO_LARGE: &str = "a token may upload a file of up to 50 MB";

impl Scope {
    pub const ALL: &'static [Scope] = &[
        Scope::NodesRead,
        Scope::NotesWrite,
        Scope::NodesWrite,
        Scope::PeopleRead,
        Scope::TasksWrite,
        Scope::NodesCreate,
        Scope::EdgesWrite,
        Scope::PeopleWrite,
        Scope::EventsRead,
        Scope::EventsWrite,
        Scope::ProjectsClose,
        Scope::FavoritesWrite,
        Scope::FilesRead,
        Scope::FilesWrite,
        Scope::PeopleDetails,
        Scope::PeopleEdit,
        Scope::TagsWrite,
        Scope::FilesDelete,
        Scope::NodesRename,
        Scope::NodesPublish,
        Scope::NotesEdit,
        Scope::NotesDelete,
        Scope::VersionsDelete,
        Scope::EdgesDelete,
        Scope::TasksDelete,
    ];

    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Scope::NodesRead => "nodes:read",
            Scope::NotesWrite => "notes:write",
            Scope::NodesWrite => "nodes:write",
            Scope::PeopleRead => "people:read",
            Scope::TasksWrite => "tasks:write",
            Scope::NodesCreate => "nodes:create",
            Scope::EdgesWrite => "edges:write",
            Scope::PeopleWrite => "people:write",
            Scope::EventsRead => "events:read",
            Scope::EventsWrite => "events:write",
            Scope::ProjectsClose => "projects:close",
            Scope::FavoritesWrite => "favorites:write",
            Scope::FilesRead => "files:read",
            Scope::FilesWrite => "files:write",
            Scope::PeopleDetails => "people:details",
            Scope::PeopleEdit => "people:edit",
            Scope::TagsWrite => "tags:write",
            Scope::FilesDelete => "files:delete",
            Scope::NodesRename => "nodes:rename",
            Scope::NodesPublish => "nodes:publish",
            Scope::NotesEdit => "notes:edit",
            Scope::NotesDelete => "notes:delete",
            Scope::VersionsDelete => "versions:delete",
            Scope::EdgesDelete => "edges:delete",
            Scope::TasksDelete => "tasks:delete",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Scope> {
        Scope::ALL.iter().copied().find(|x| x.as_str() == s)
    }

    /// What a token without it can't do, after "Can't" (#485).
    #[must_use]
    pub fn missing_words(&self) -> &'static str {
        match self {
            Scope::NodesRead => "read nodes",
            Scope::NotesWrite => "add notes",
            Scope::NodesWrite => "change bodies and Briefs or park Projects",
            Scope::PeopleRead => "look up people",
            Scope::TasksWrite => "add or change tasks",
            Scope::NodesCreate => "create nodes",
            Scope::EdgesWrite => "link nodes",
            Scope::PeopleWrite => "add people",
            Scope::EventsRead => "read events",
            Scope::EventsWrite => "add events or debriefs",
            Scope::ProjectsClose => "close Projects",
            Scope::FavoritesWrite => "manage Favorites",
            Scope::FilesRead => "read files",
            Scope::FilesWrite => "upload files",
            Scope::PeopleDetails => "read people's full cards",
            Scope::PeopleEdit => "change people",
            Scope::TagsWrite => "create or attach tags",
            Scope::FilesDelete => "delete files",
            Scope::NodesRename => "rename nodes",
            Scope::NodesPublish => "publish nodes",
            Scope::NotesEdit => "correct notes",
            Scope::NotesDelete => "delete notes",
            Scope::VersionsDelete => "delete saved versions",
            Scope::EdgesDelete => "remove links",
            Scope::TasksDelete => "delete tasks",
        }
    }

    /// What it grants, in words, for the page.
    #[must_use]
    pub fn describes(&self) -> &'static str {
        match self {
            Scope::NodesRead => {
                "Read your nodes, their links, notes, tasks and History; search; the graph. \
                 Nothing can be changed. People need people:read; companies, events, files and the \
                 export stay closed."
            }
            Scope::NotesWrite => {
                "Add notes to nodes you can edit. It can't change or delete a note (those \
                 are notes:edit and notes:delete), and each note it adds says so in History."
            }
            Scope::NodesWrite => {
                "Change the body of a node you can edit, and a Project's Brief, always at the \
                 version it read. Park a Project or make it active again. The body before the \
                 change stays in Versions and the old Brief in History; all of it says the token \
                 made the change. Nothing else can be changed or deleted; closing a Project \
                 needs projects:close, a new title nodes:rename, and Draft or Published \
                 nodes:publish."
            }
            Scope::PeopleRead => {
                "Look up your People: each one's name, company, position and email addresses, \
                 to match a name or an address to the right person. Never a phone number, a \
                 postal address, a birthday or the notes. Also who is on a node you can read, \
                 by name and role only. Nothing can be changed."
            }
            Scope::TasksWrite => {
                "Add tasks to Projects you can edit, and change them: title, notes, due \
                 date, priority, state, done. Deleting a task needs tasks:delete; a token \
                 can't restore or reorder a task, or change what it waits for."
            }
            Scope::NodesCreate => {
                "Create nodes. A token can't delete one; to change a body afterwards it needs \
                 nodes:write, to rename it nodes:rename too, and to set it to Draft or \
                 Published nodes:publish too. The creation says \
                 \"via an API token\" in Activity."
            }
            Scope::EdgesWrite => {
                "Link two nodes you may link, a home included, under the same rules as the \
                 app. Removing a link needs edges:delete; a token can't convert one."
            }
            Scope::PeopleWrite => {
                "Add people to your People, and put one of your people on a node you own. \
                 Changing a person needs people:edit. A token can't delete a person, or \
                 change or remove someone's place on a node."
            }
            Scope::EventsRead => {
                "Read your calendar's events and a node's events, with the people you named \
                 on them."
            }
            Scope::EventsWrite => {
                "Add events, name one of your people on an event, write the debrief note of \
                 a call, and mark a call \"No debrief needed\" or take that mark off. Tasks in \
                 a debrief need tasks:write too. A token can't change or delete an event."
            }
            Scope::FilesRead => {
                "List the files attached to a node you can read, and download them. Nothing \
                 can be changed."
            }
            Scope::FilesWrite => {
                "Attach a file of up to 50 MB to a node you can edit. Activity says the token \
                 did it. Reading a file needs files:read, and deleting one files:delete."
            }
            Scope::PeopleDetails => {
                "Read a person's full card: phone numbers, postal addresses, birthday and your \
                 notes about them, beside the name, company, position and email addresses. To \
                 find the person it needs people:read too. Nothing can be changed."
            }
            Scope::PeopleEdit => {
                "Change the fields of a person in your People, at the version it read (which \
                 needs people:details). Fields it doesn't name stay as they are. There is no \
                 history of a person: a value it replaces is gone. A token can't delete or \
                 merge people."
            }
            Scope::TagsWrite => {
                "Create tags, and put one of your tags on a node you can edit or take it \
                 off (someone else's tag only off a node you own). Activity says the token \
                 did it. A token can't rename or delete a tag; \
                 to read the tags it needs nodes:read."
            }
            Scope::FilesDelete => {
                "Delete a file from a node you can edit. This can't be undone: there is no \
                 trash for files, and the stored file is removed. Activity says the token did \
                 it. To find a file's id it needs files:read."
            }
            Scope::NodesRename => {
                "Change the title of a node you can edit, at the version it read; it needs \
                 nodes:write too. A title has no versions: Activity keeps the old one and says \
                 the token made the change, and [[links]] to the old title stop leading to the \
                 node, as after a rename in the app."
            }
            Scope::NodesPublish => {
                "Set a node you can edit to Draft or Published, at the version it read; it \
                 needs nodes:write too. Both are labels: neither changes who can see the node. \
                 A token can't archive a node, but setting an archived one to Draft or Published \
                 brings it back to your lists. History says the token made the change."
            }
            Scope::NotesEdit => {
                "Change the text or the date of a note of yours, typed in the app or written \
                 with a token, on a node you can still edit, at the version it read. Never its colour. A note \
                 has no versions: the words it replaces are gone. The note says its words were edited \
                 and names this token to you. Deleting a note needs notes:delete; to read one \
                 it needs nodes:read."
            }
            Scope::NotesDelete => {
                "Delete a note you could delete in the app, typed there or written with a \
                 token, at the version it read: your own on a node you can edit, and anyone's \
                 on a node you own. History says that a note was deleted with a token, not what \
                 it said. It stays in the trash for 30 days: you can restore your own from \
                 Notes, Deleted notes. A token can't. To read a note it \
                 needs nodes:read."
            }
            Scope::VersionsDelete => {
                "Delete saved versions of a node you own: one, or one and every older one. \
                 This can't be undone: the text is removed, not hidden. Never the node's \
                 current text. Together with nodes:write it can replace a body and leave no \
                 way back. Activity says how many the token deleted. To read the versions it \
                 needs nodes:read."
            }
            Scope::EdgesDelete => {
                "Remove a link you could remove in the app: one that starts at a node you \
                 can edit, and a node's home or a \"related to\" link from either end. A node \
                 whose home is removed can be given a new one with edges:write. Never a \
                 [[wiki link]], which follows the text. Nothing records a removed link: to \
                 put it back, make it again. To find a link's id it needs nodes:read."
            }
            Scope::TasksDelete => {
                "Delete a task on a Project you can edit, as you could in the app. A token \
                 can't bring one back, and the app has no list of deleted tasks: to put it \
                 back, add it again. Tasks that waited for it stop waiting. Nothing on the \
                 Project records the delete. To find a task's id it needs nodes:read."
            }
            Scope::ProjectsClose => {
                "Close a Project you can edit, as complete or cancelled; it needs nodes:write \
                 too. There is no confirmation: what is still open under the project closes \
                 with it (its open tasks are cancelled, its open sub-Projects closed), and \
                 re-opening the project does not bring them back. History says the token \
                 made the change."
            }
            Scope::FavoritesWrite => {
                "Add a node you can read to your sidebar Favorites, remove one, and put them \
                 in order. A token sees and changes node favorites only: never your web links, \
                 and never a node's pin on the dashboard."
            }
        }
    }
}

/// Every route a token may call: method, route pattern (under `/api`, as
/// the router matched it) and the scope it needs. Anything else is refused.
///
/// SECURITY: only add a route here after asking what it answers. The
/// export, the list of people (but its directory), companies, webhooks, permissions,
/// admin, metrics, backups, auth and token routes are left out on purpose.
pub const ROUTES: &[(&str, &str, Scope)] = &[
    ("GET", "/nodes", Scope::NodesRead),
    ("GET", "/nodes/titles", Scope::NodesRead),
    ("POST", "/nodes/lookup", Scope::NodesRead),
    ("POST", "/nodes/resolve-titles", Scope::NodesRead),
    ("GET", "/nodes/slug/{slug}", Scope::NodesRead),
    ("GET", "/nodes/{id}", Scope::NodesRead),
    ("GET", "/nodes/{id}/neighbors", Scope::NodesRead),
    ("GET", "/nodes/{id}/backlinks", Scope::NodesRead),
    ("GET", "/nodes/{id}/edges", Scope::NodesRead),
    ("GET", "/nodes/{id}/blockers", Scope::NodesRead),
    ("GET", "/nodes/{id}/home", Scope::NodesRead),
    ("GET", "/nodes/{id}/tags", Scope::NodesRead),
    ("GET", "/nodes/{id}/activity", Scope::NodesRead),
    ("GET", "/nodes/{id}/versions", Scope::NodesRead),
    ("GET", "/nodes/{node_id}/notes", Scope::NodesRead),
    ("GET", "/nodes/{node_id}/tasks", Scope::NodesRead),
    ("GET", "/nodes/{node_id}/brief", Scope::NodesRead),
    ("POST", "/search", Scope::NodesRead),
    ("GET", "/graph", Scope::NodesRead),
    ("GET", "/tags", Scope::NodesRead),
    // notes:write (stage 2): adding a note, never changing or deleting one.
    ("POST", "/nodes/{node_id}/notes", Scope::NotesWrite),
    ("POST", "/notes", Scope::NotesWrite),
    // notes:edit (#520): the text and date of the owner's note, at its version
    // (`note_edit_refusal`; the rest is the repo's `correct`).
    ("PATCH", "/notes/{note_id}", Scope::NotesEdit),
    // notes:delete: a note to the trash, by the session's own rule, at its
    // version (`NOTE_DELETE_NEEDS_VERSION`; the rest is the repo's
    // `delete_at`).
    // The restore stays closed: it could bring back what a person deleted.
    ("DELETE", "/notes/{note_id}", Scope::NotesDelete),
    // versions:delete: saved versions of a node the owner owns, never the
    // current text. The restore stays closed to every token.
    ("DELETE", "/nodes/{id}/versions", Scope::VersionsDelete),
    (
        "DELETE",
        "/nodes/{id}/versions/{version_id}",
        Scope::VersionsDelete,
    ),
    // nodes:write (stage 3): a body (and nothing else of the node, checked
    // in the route; a title also needs `nodes:rename`, `rename_refusal`,
    // and draft or published `nodes:publish`, `publish_refusal`)
    // and a Brief, each at a stated version.
    ("PUT", "/nodes/{id}", Scope::NodesWrite),
    ("PUT", "/nodes/{node_id}/brief", Scope::NodesWrite),
    // Park and make active; closing also needs `projects:close`, checked
    // by the route from the state asked for (`state_change_refusal`).
    ("PUT", "/nodes/{id}/project-state", Scope::NodesWrite),
    // people:read: the directory only, never `/people` itself (whole
    // cards) or a person's other routes.
    ("GET", "/people/directory", Scope::PeopleRead),
    ("POST", "/people/directory/search", Scope::PeopleRead),
    ("GET", "/people/directory/{id}", Scope::PeopleRead),
    // Who is on a node (#451, owner decision 2026-12-09): name and role
    // only, always, as a sharee sees them (the route redacts for a token).
    ("GET", "/nodes/{node_id}/people", Scope::PeopleRead),
    // One person's card, and a change to one (#494). The PUT, which
    // replaces the whole card, stays closed: a field a token left out
    // would be erased, and a person has no versions to go back to.
    ("GET", "/people/{id}", Scope::PeopleDetails),
    ("PATCH", "/people/{id}", Scope::PeopleEdit),
    // tasks:write: create and update, under the routes' own rights checks.
    // Never delete, restore, reorder or the dependency routes.
    ("POST", "/nodes/{node_id}/tasks", Scope::TasksWrite),
    ("POST", "/tasks", Scope::TasksWrite),
    ("PATCH", "/tasks/{id}", Scope::TasksWrite),
    // tasks:delete (#572): one task, under the route's own rights check
    // (`require_task_editor`). Restore, reorder and every dependency
    // route stay closed to every token.
    ("DELETE", "/tasks/{id}", Scope::TasksDelete),
    // The create scopes (owner decision, 2026-12-06): create, never change
    // or delete. Each route keeps its own rights checks.
    ("POST", "/nodes", Scope::NodesCreate),
    ("POST", "/edges", Scope::EdgesWrite),
    // edges:delete (#567): one link, under the route's own rights checks
    // (`EdgeType::removable_by`). The conversion, the home route (it
    // replaces a home, hidden ones included) and the bulk "not shown"
    // clear stay closed to every token.
    ("DELETE", "/edges/{id}", Scope::EdgesDelete),
    ("POST", "/people", Scope::PeopleWrite),
    ("POST", "/nodes/{node_id}/people", Scope::PeopleWrite),
    ("GET", "/events", Scope::EventsRead),
    ("GET", "/events/{id}", Scope::EventsRead),
    ("GET", "/nodes/{id}/events", Scope::EventsRead),
    ("POST", "/events", Scope::EventsWrite),
    ("PUT", "/events/{id}/people/{person_id}", Scope::EventsWrite),
    // The debrief (#487, owner decision 2026-12-15): what a token's may
    // hold is `debrief_refusal`. The mark is the owner's own screen state.
    ("POST", "/nodes/{node_id}/debrief", Scope::EventsWrite),
    ("PUT", "/events/{id}/no-debrief-needed", Scope::EventsWrite),
    (
        "DELETE",
        "/events/{id}/no-debrief-needed",
        Scope::EventsWrite,
    ),
    // Files (#488). Delete is `files:delete`'s alone (#517): neither
    // other files scope opens it.
    ("GET", "/nodes/{id}/attachments", Scope::FilesRead),
    ("GET", "/attachments/{id}/download", Scope::FilesRead),
    ("POST", "/nodes/{id}/attachments", Scope::FilesWrite),
    ("DELETE", "/attachments/{id}", Scope::FilesDelete),
    // favorites:write (#472): the owner's node favorites only, decided in
    // the routes (`favorite::token_sees`).
    ("GET", "/favorites", Scope::FavoritesWrite),
    ("POST", "/favorites", Scope::FavoritesWrite),
    ("DELETE", "/favorites/{id}", Scope::FavoritesWrite),
    ("PATCH", "/favorites/reorder", Scope::FavoritesWrite),
    // tags:write (#507): create, attach, detach. A tag's rename and
    // delete stay closed to every token.
    ("POST", "/tags", Scope::TagsWrite),
    ("POST", "/nodes/{id}/tags/{tag_id}", Scope::TagsWrite),
    ("DELETE", "/nodes/{id}/tags/{tag_id}", Scope::TagsWrite),
];

/// Why a token's `PUT /nodes/{id}` is refused, from the request alone, or
/// `None` when it may go on (stage 3). A token changes a body and, with
/// `nodes:rename` ([`rename_refusal`]), a title, and with `nodes:publish`
/// ([`publish_refusal`]), draft or published; nothing else. It always
/// says which version it read: an agent has no tab to excuse a save
/// without one.
#[must_use]
pub fn body_save_refusal(req: &crate::node::UpdateNodeRequest) -> Option<&'static str> {
    if req.metadata.is_some() || req.project_status.is_some() {
        return Some("a token may change a node's body, title and status only");
    }
    if req.status == Some(NodeStatus::Archived) {
        return Some("a token can't archive a node; the status may be draft or published");
    }
    if req.body.is_none() && req.title.is_none() && req.status.is_none() {
        return Some("a token's save must carry the body, a title or a status");
    }
    if req.expected_updated_at.is_none() {
        return Some("a token's save must carry expected_updated_at, the version it read");
    }
    None
}

/// Why a token's save may not carry a title, from its scopes and the
/// request alone, or `None` when it may (#517). The route needs
/// `nodes:write` (the scope table); a title needs [`Scope::NodesRename`]
/// as well, so no `nodes:write` token made before it can rename.
#[must_use]
pub fn rename_refusal(
    scopes: &[Scope],
    req: &crate::node::UpdateNodeRequest,
) -> Option<&'static str> {
    (req.title.is_some() && !scopes.contains(&Scope::NodesRename))
        .then_some("this token's scopes don't include renaming a node; a title needs nodes:rename")
}

/// Why a token's save may not carry draft or published, from its scopes
/// and the request alone, or `None` when it may (owner decision,
/// 2026-12-24). The route needs `nodes:write`; this needs
/// [`Scope::NodesPublish`] as well. Archived is no scope's to give:
/// [`body_save_refusal`] refuses it whatever the token holds.
#[must_use]
pub fn publish_refusal(
    scopes: &[Scope],
    req: &crate::node::UpdateNodeRequest,
) -> Option<&'static str> {
    let labels = matches!(req.status, Some(NodeStatus::Draft | NodeStatus::Published));
    (labels && !scopes.contains(&Scope::NodesPublish)).then_some(
        "this token's scopes don't include publishing a node; draft or published needs nodes:publish",
    )
}

/// Why a token's `PATCH /notes/{note_id}` is refused, from the request
/// alone, or `None` when it may go on (#520). A token changes a note's
/// words and nothing else, and always says which version it read: a note
/// has no versions, so it must never write over an edit it has not seen.
///
/// A colour is refused, not dropped (#465's lesson: a field read past
/// reads as "it worked"); the edit leaves the stored colour.
#[must_use]
pub fn note_edit_refusal(color_sent: bool, version_sent: bool) -> Option<&'static str> {
    if color_sent {
        return Some("a token may change a note's text and date, not its colour");
    }
    (!version_sent).then_some(
        "a token's edit must carry expected_updated_at, the note's updated_at as it read it",
    )
}

/// The 422 of a token's `DELETE /notes/{note_id}` that names no version,
/// from the request alone. The version is required: the note may
/// have been edited since, and a token must not delete words it has not
/// seen.
pub const NOTE_DELETE_NEEDS_VERSION: &str =
    "a token's delete must carry ?expected_updated_at=, the note's updated_at as it read it";

/// The 412 of a token's edit or delete of a note changed since it was read.
pub const NOTE_CHANGED: &str =
    "the note changed since it was read; read it again and send its updated_at";

/// Why a token may not declare `state` on a Project, from its scopes
/// alone, or `None` when it may (#465). The route needs `nodes:write`
/// (the scope table); a close, complete or cancelled, needs
/// [`Scope::ProjectsClose`] as well, because a token's close cascades with
/// no confirmation.
#[must_use]
pub fn state_change_refusal(
    scopes: &[Scope],
    state: crate::project_state::ProjectState,
) -> Option<&'static str> {
    (state.is_terminal() && !scopes.contains(&Scope::ProjectsClose)).then_some(
        "this token's scopes don't include closing a project (complete or cancelled); \
         it needs projects:close",
    )
}

/// Why a token's debrief is refused, from its scopes and the request
/// alone, or `None` when it may go on (#487).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebriefRefusal {
    /// Names no call: that is a plain note, which is `notes:write`'s.
    NoCall,
    /// Holds a Brief, which has its own route, version check and scope.
    Brief,
    /// Holds tasks, which need `tasks:write`.
    Tasks,
}

impl DebriefRefusal {
    #[must_use]
    pub fn says(self) -> &'static str {
        match self {
            DebriefRefusal::NoCall => "a token's debrief must name its call (event_id)",
            DebriefRefusal::Brief => {
                "a token's debrief can't carry a Brief; save it with PUT /nodes/{id}/brief, \
                 which needs nodes:write"
            }
            DebriefRefusal::Tasks => {
                "this token's scopes don't include adding tasks; a debrief with tasks needs \
                 tasks:write"
            }
        }
    }
}

#[must_use]
pub fn debrief_refusal(
    scopes: &[Scope],
    req: &crate::debrief::DebriefRequest,
) -> Option<DebriefRefusal> {
    if req.event_id.is_none() {
        return Some(DebriefRefusal::NoCall);
    }
    if req.brief.is_some() {
        return Some(DebriefRefusal::Brief);
    }
    if !(req.we_owe.is_empty() && req.they_owe.is_empty()) && !scopes.contains(&Scope::TasksWrite) {
        return Some(DebriefRefusal::Tasks);
    }
    None
}

/// How a change made with a token says so on a page (#412): with the
/// token's name when the reader was told it (the one who made the change),
/// plainly otherwise. `None` for a change made in the app.
#[must_use]
pub fn via_words(via_token: bool, name: Option<&str>) -> Option<String> {
    via_token.then(|| match name {
        Some(name) => format!("via API token \u{201c}{name}\u{201d}"),
        None => "via an API token".to_string(),
    })
}

/// The name of the token behind a change, as `reader` may be told it: to
/// the person who made the change (`author`), and to nobody else.
#[must_use]
pub fn name_for<'a>(reader: &str, author: &str, name: Option<&'a str>) -> Option<&'a str> {
    (reader == author).then_some(name).flatten()
}

/// A matched route as [`ROUTES`] spells it: without the `/api` the router
/// is nested under in production, and without a trailing slash. The one
/// reading of a pattern, for the gate and for the usage counter alike
/// (2026-12-21: the counter compared the pattern as matched, and counted
/// every production call as `closed`).
#[must_use]
pub fn bare_pattern(pattern: &str) -> &str {
    let pattern = pattern.strip_prefix("/api").unwrap_or(pattern);
    if pattern.len() > 1 {
        pattern.strip_suffix('/').unwrap_or(pattern)
    } else {
        pattern
    }
}

/// The scope a call needs, or `None` when no token may make it. `pattern`
/// is the matched route, with or without the `/api` it is nested under.
#[must_use]
pub fn scope_for(method: &str, pattern: &str) -> Option<Scope> {
    let pattern = bare_pattern(pattern);
    ROUTES
        .iter()
        .find(|(m, p, _)| *m == method && *p == pattern)
        .map(|(_, _, s)| *s)
}

/// What a token is told to call instead, when it asks for a person by a
/// route not open to it (#451). `/people` gives whole cards and stays
/// closed; the directory is how a token finds a person, under
/// `people:read`. A refusal that said only "no token may
/// call it" read as "there is no way in".
pub const PEOPLE_DIRECTORY_HINT: &str = "To find a person, people:read opens \
     GET /api/people/directory, POST /api/people/directory/search {\"q\": ...} \
     and GET /api/people/directory/{id}";

/// What a token is told to call instead of `PUT /people/{id}` (#494).
pub const PEOPLE_EDIT_HINT: &str = "To change a person, people:edit opens \
     PATCH /api/people/{id} with expected_updated_at and the fields to change";

/// [`PEOPLE_EDIT_HINT`] for a person's PUT, and
/// [`PEOPLE_DIRECTORY_HINT`] for a read of people that no token may make:
/// a `GET` of `/people`, of a person or of a node's people, or a `POST`
/// that searches or looks up people. `path` is the path as asked (a
/// route pattern works too). Never for a route a scope opens.
#[must_use]
pub fn instead(method: &str, path: &str) -> Option<&'static str> {
    if scope_for(method, path).is_some() {
        return None;
    }
    let path = path.strip_prefix("/api").unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    let of_people = path == "/people"
        || (path.starts_with("/people/") && !path.starts_with("/people/directory"));
    if method == "PUT"
        && path
            .strip_prefix("/people/")
            .is_some_and(|id| !id.contains('/'))
    {
        return Some(PEOPLE_EDIT_HINT);
    }
    let reads = method == "GET"
        || (method == "POST" && (path.ends_with("/search") || path.ends_with("/lookup")));
    (of_people && reads).then_some(PEOPLE_DIRECTORY_HINT)
}

/// The one route every token may call whatever its scopes: what the
/// token itself is (`GET /api/tokens/current`). It answers the calling
/// token's own record and nothing else, so an agent can see its expiry
/// coming instead of meeting a 401.
pub const SELF_ROUTE: (&str, &str) = ("GET", "/tokens/current");

/// Whether a token with `scopes` may call `method` `pattern`: its own
/// record, or a route of one of its scopes. The auth layer's one rule.
#[must_use]
pub fn token_may_call(scopes: &[Scope], method: &str, pattern: &str) -> bool {
    (method, bare_pattern(pattern)) == SELF_ROUTE
        || scope_for(method, pattern).is_some_and(|s| scopes.contains(&s))
}

/// Whether `value` (an `Authorization: Bearer` value) has a token's shape.
/// A value that starts with the prefix is a token, well formed or not: it
/// never falls back to another kind of credential.
#[must_use]
pub fn is_token(value: &str) -> bool {
    value.starts_with(SECRET_PREFIX)
}

/// Whether a token-shaped value is well formed (lower-case hex body).
#[must_use]
pub fn well_formed(value: &str) -> bool {
    value.strip_prefix(SECRET_PREFIX).is_some_and(|hex| {
        hex.len() == SECRET_HEX_LEN
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The part of a secret kept to tell tokens apart in the list.
#[must_use]
pub fn display_prefix(secret: &str) -> String {
    let end = SECRET_PREFIX.len() + SHOWN_HEX;
    format!("{}\u{2026}", secret.get(..end).unwrap_or(SECRET_PREFIX))
}

/// A token's state at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TokenStatus {
    Active,
    Expired,
    Revoked,
}

/// Why a token was refused: the code of its 401, so a client can say why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Invalid,
    Expired,
    Revoked,
}

impl Refusal {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::Invalid => "token_invalid",
            Refusal::Expired => "token_expired",
            Refusal::Revoked => "token_revoked",
        }
    }
}

/// The state of a token with these dates at `now`. Revoked wins.
#[must_use]
pub fn status_at(
    expires_at: Timestamp,
    revoked_at: Option<Timestamp>,
    now: Timestamp,
) -> TokenStatus {
    if revoked_at.is_some() {
        TokenStatus::Revoked
    } else if now >= expires_at {
        TokenStatus::Expired
    } else {
        TokenStatus::Active
    }
}

/// Days a token marked "expires soon" has left, at most.
pub const SOON_DAYS: i64 = 7;

/// Whole days from `now` until `expires_at` (0 on its last day, negative
/// once past).
#[must_use]
pub fn days_left(expires_at: Timestamp, now: Timestamp) -> i64 {
    (expires_at - now).whole_days()
}

/// How long is left, in words, for a hint beside the absolute date.
#[must_use]
pub fn expiry_hint(expires_at: Timestamp, now: Timestamp) -> String {
    if now >= expires_at {
        return "expired".to_string();
    }
    match days_left(expires_at, now) {
        0 => "less than a day left".to_string(),
        1 => "1 day left".to_string(),
        n => format!("{n} days left"),
    }
}

/// An active token close to its end.
#[must_use]
pub fn expires_soon(expires_at: Timestamp, now: Timestamp) -> bool {
    now < expires_at && days_left(expires_at, now) < SOON_DAYS
}

/// A token as listed: never its secret or its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TokenSummary {
    pub id: uuid::Uuid,
    pub name: String,
    pub note: Option<String>,
    /// `et_pat_ab12cd…`
    pub prefix: String,
    pub scopes: Vec<Scope>,
    pub status: TokenStatus,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    /// Method and route pattern of the last call, e.g. `GET /api/nodes/{id}`.
    pub last_used_route: Option<String>,
    pub last_used_status: Option<i32>,
}

/// `POST /tokens`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateToken {
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    pub scopes: Vec<Scope>,
    pub days: u16,
}

/// The answer to `POST /tokens`: the only time the secret is sent.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreatedToken {
    pub token: TokenSummary,
    pub secret: String,
}

impl std::fmt::Debug for CreatedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedToken")
            .field("token", &self.token)
            .field("secret", &"[hidden]")
            .finish()
    }
}

/// `GET /tokens/current`: the calling token, as it may know itself. No
/// note (the owner's words about it), no last call, never a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TokenSelf {
    pub id: uuid::Uuid,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<Scope>,
    pub expires_at: Timestamp,
    /// Whole days left (0 on the last day).
    pub days_left: i64,
    /// Under [`SOON_DAYS`] left: time to ask the owner to renew it.
    pub renew_soon: bool,
}

impl TokenSelf {
    #[must_use]
    pub fn of(t: &TokenSummary, now: Timestamp) -> TokenSelf {
        TokenSelf {
            id: t.id,
            name: t.name.clone(),
            prefix: t.prefix.clone(),
            scopes: t.scopes.clone(),
            expires_at: t.expires_at,
            days_left: days_left(t.expires_at, now).max(0),
            renew_soon: expires_soon(t.expires_at, now),
        }
    }
}

/// `POST /tokens/{id}/renew`: how long the new secret lives, and the
/// scopes it holds (#481). With no `scopes` the new token keeps the old
/// one's, as before.
///
/// Scopes change only by a renewal, never on a token in place: a renewal
/// makes a new secret and stops the old one, so a secret that may have
/// leaked never gains a power it did not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RenewToken {
    pub days: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<Scope>>,
}

/// Whether a token in this state may be renewed: an active or expired
/// one. A revoked token was stopped on purpose (it may have leaked): it
/// gets a new token made by hand, never a renewal of the old.
#[must_use]
pub fn renewable(status: TokenStatus) -> bool {
    status != TokenStatus::Revoked
}

/// The lifetime choice a token was made with, read from its dates: the
/// nearest of [`EXPIRY_DAYS`]. The page offers it first on Renew.
#[must_use]
pub fn lifetime_days(created_at: Timestamp, expires_at: Timestamp) -> u16 {
    let hours = (expires_at - created_at).whole_hours();
    EXPIRY_DAYS
        .iter()
        .copied()
        .min_by_key(|d| (i64::from(*d) * 24 - hours).abs())
        .unwrap_or(DEFAULT_DAYS)
}

/// Check a renewal's lifetime.
pub fn renew_days(req: &RenewToken) -> Result<u16, TokenError> {
    if EXPIRY_DAYS.contains(&req.days) {
        Ok(req.days)
    } else {
        Err(TokenError::Days)
    }
}

/// Check a renewal's scopes (#481): none keeps the old token's; a list is
/// checked as a create's (sorted, each once, at least one).
pub fn renew_scopes(req: &RenewToken) -> Result<Option<Vec<Scope>>, TokenError> {
    let Some(asked) = &req.scopes else {
        return Ok(None);
    };
    let mut scopes = asked.clone();
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() {
        return Err(TokenError::NoScope);
    }
    Ok(Some(scopes))
}

/// The form's scopes after `scope` is ticked (`on`) or unticked (#481):
/// ticking `nodes:write` also ticks `projects:close`, which can then be
/// unticked on its own (owner decision, 2026-12-15). Unticking
/// `nodes:write` unticks `projects:close` too: it opens no route alone.
#[must_use]
pub fn ticked(current: &[Scope], scope: Scope, on: bool) -> Vec<Scope> {
    let mut next: Vec<Scope> = current.iter().copied().filter(|s| *s != scope).collect();
    if on {
        next.push(scope);
        if scope == Scope::NodesWrite && !next.contains(&Scope::ProjectsClose) {
            next.push(Scope::ProjectsClose);
        }
    } else if scope == Scope::NodesWrite {
        // None of them opens a route alone. `nodes:rename` (#517) and
        // `nodes:publish` are never ticked for anyone: each is chosen, or
        // the token can't do it.
        next.retain(|s| {
            !matches!(
                s,
                Scope::ProjectsClose | Scope::NodesRename | Scope::NodesPublish
            )
        });
    }
    next.sort();
    next
}

/// What a token with these scopes can't do though another scope would let
/// it, for its row on the page (#485); `None` when it holds every scope.
/// Closing Projects comes first: its absence stalls work that
/// `nodes:write` seems to allow. It needs `nodes:write` as well, so a
/// token with `projects:close` alone still can't.
#[must_use]
pub fn cant_words(scopes: &[Scope]) -> Option<String> {
    let closes = scopes.contains(&Scope::ProjectsClose) && scopes.contains(&Scope::NodesWrite);
    let missing: Vec<&str> = (!closes)
        .then_some(Scope::ProjectsClose)
        .into_iter()
        .chain(
            Scope::ALL
                .iter()
                .copied()
                .filter(|s| *s != Scope::ProjectsClose && !scopes.contains(s)),
        )
        .map(|s| s.missing_words())
        .collect();
    (!missing.is_empty()).then(|| format!("Can\u{2019}t: {}.", missing.join(", ")))
}

/// A create request, checked and trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewToken {
    pub name: String,
    pub note: Option<String>,
    pub scopes: Vec<Scope>,
    pub days: u16,
}

/// Why a create request was refused. The words name a field and a limit,
/// never a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("a token needs a name of 1 to {MAX_NAME} characters")]
    Name,
    #[error(
        "a token's note is at most {MAX_NOTE} characters, on one line or several, with no control characters"
    )]
    Note,
    #[error("a token needs at least one scope")]
    NoScope,
    #[error("a token lives 7, 30 or 90 days")]
    Days,
}

fn plain(s: &str, multiline: bool) -> bool {
    s.chars()
        .all(|c| !c.is_control() || (multiline && (c == '\n' || c == '\r' || c == '\t')))
}

/// Check a create request.
pub fn normalize(req: &CreateToken) -> Result<NewToken, TokenError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || !plain(name, false) {
        return Err(TokenError::Name);
    }
    let note = match req.note.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(n) if n.chars().count() <= MAX_NOTE && plain(n, true) => Some(n.to_string()),
        Some(_) => return Err(TokenError::Note),
    };
    let mut scopes = req.scopes.clone();
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() {
        return Err(TokenError::NoScope);
    }
    if !EXPIRY_DAYS.contains(&req.days) {
        return Err(TokenError::Days);
    }
    Ok(NewToken {
        name: name.to_string(),
        note,
        scopes,
        days: req.days,
    })
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_refused_read_of_people_points_to_the_directory() {
        for (method, path) in [
            ("GET", "/api/people"),
            ("GET", "/people/"),
            // A path as asked, which is no route pattern.
            ("GET", "/api/people/6f1c0d3e-0000-4000-8000-000000000001"),
            ("GET", "/api/people/{id}/companies"),
            ("POST", "/api/people/search"),
            ("POST", "/api/people/lookup"),
        ] {
            assert_eq!(
                instead(method, path),
                Some(PEOPLE_DIRECTORY_HINT),
                "{method} {path}"
            );
        }
        for (method, path) in [
            // A scope opens these: no hint.
            ("GET", "/api/people/directory"),
            ("POST", "/api/people/directory/search"),
            (
                "GET",
                "/api/people/directory/6f1c0d3e-0000-4000-8000-000000000001",
            ),
            ("POST", "/api/people"),
            ("POST", "/api/nodes/{node_id}/people"),
            ("GET", "/api/nodes/{node_id}/people"),
            // Not a read, or not about people.
            ("DELETE", "/api/people/{id}"),
            ("GET", "/api/companies"),
            ("GET", "/api/recent"),
            ("GET", "/api/peoplex"),
        ] {
            assert_eq!(instead(method, path), None, "{method} {path}");
        }
        // Every route it names is one people:read opens.
        for (method, path) in [
            ("GET", "/people/directory"),
            ("POST", "/people/directory/search"),
            ("GET", "/people/directory/{id}"),
        ] {
            assert_eq!(scope_for(method, path), Some(Scope::PeopleRead));
            assert!(PEOPLE_DIRECTORY_HINT.contains(&format!("{method} /api{path}")));
        }
    }
    use super::*;
    use crate::when::Duration;

    #[test]
    fn every_token_may_read_itself_and_nothing_more_by_that_rule() {
        for scopes in [
            vec![Scope::NodesRead],
            vec![Scope::NotesWrite],
            vec![Scope::NodesWrite],
        ] {
            assert!(token_may_call(&scopes, "GET", "/api/tokens/current"));
            assert!(token_may_call(&scopes, "GET", "/tokens/current"));
            // The token routes themselves stay closed.
            for (m, p) in [
                ("GET", "/api/tokens"),
                ("POST", "/api/tokens"),
                ("GET", "/api/tokens/{id}"),
                ("POST", "/api/tokens/{id}/renew"),
                ("POST", "/api/tokens/{id}/revoke"),
                ("POST", "/api/tokens/revoke-all"),
                ("DELETE", "/api/tokens/{id}"),
                ("PUT", "/api/tokens/current"),
            ] {
                assert!(!token_may_call(&scopes, m, p), "{m} {p}");
            }
        }
        assert!(token_may_call(
            &[Scope::NodesRead],
            "GET",
            "/api/nodes/{id}"
        ));
        assert!(!token_may_call(
            &[Scope::NotesWrite],
            "GET",
            "/api/nodes/{id}"
        ));
        assert!(ROUTES.iter().all(|(m, p, _)| (*m, *p) != SELF_ROUTE));
    }

    #[test]
    fn a_renewal_keeps_or_replaces_the_scopes_and_never_holds_none() {
        let keep = RenewToken {
            days: 7,
            scopes: None,
        };
        assert_eq!(renew_scopes(&keep), Ok(None));
        let asked = RenewToken {
            days: 7,
            scopes: Some(vec![
                Scope::ProjectsClose,
                Scope::NodesWrite,
                Scope::NodesWrite,
            ]),
        };
        let mut both = vec![Scope::NodesWrite, Scope::ProjectsClose];
        both.sort();
        assert_eq!(renew_scopes(&asked), Ok(Some(both)));
        let none = RenewToken {
            days: 7,
            scopes: Some(vec![]),
        };
        assert_eq!(renew_scopes(&none), Err(TokenError::NoScope));
        // An older page's body, with no scopes, still reads.
        let old: RenewToken = serde_json::from_str(r#"{"days":30}"#).unwrap();
        assert_eq!(old.scopes, None);
    }

    #[test]
    fn ticking_nodes_write_also_ticks_projects_close_which_can_be_unticked() {
        let on = ticked(&[Scope::NodesRead], Scope::NodesWrite, true);
        assert!(on.contains(&Scope::NodesWrite) && on.contains(&Scope::ProjectsClose));
        assert!(on.contains(&Scope::NodesRead));
        let parked_only = ticked(&on, Scope::ProjectsClose, false);
        assert!(parked_only.contains(&Scope::NodesWrite));
        assert!(!parked_only.contains(&Scope::ProjectsClose));
        // Ticking something else never adds it back.
        let more = ticked(&parked_only, Scope::NotesWrite, true);
        assert!(!more.contains(&Scope::ProjectsClose));
        // Unticking nodes:write takes projects:close with it.
        let off = ticked(&on, Scope::NodesWrite, false);
        assert_eq!(off, vec![Scope::NodesRead]);
        // #517: nodes:rename is never ticked for anyone, and goes with
        // nodes:write, which it needs.
        assert!(!on.contains(&Scope::NodesRename));
        let renames = ticked(&on, Scope::NodesRename, true);
        assert!(renames.contains(&Scope::NodesRename));
        // nodes:publish the same.
        assert!(!on.contains(&Scope::NodesPublish));
        let renames = ticked(&renames, Scope::NodesPublish, true);
        assert!(renames.contains(&Scope::NodesPublish));
        assert_eq!(
            ticked(&renames, Scope::NodesWrite, false),
            vec![Scope::NodesRead]
        );
        assert_eq!(
            ticked(&[], Scope::FilesWrite, true),
            vec![Scope::FilesWrite]
        );
        // Other scopes are ticked and unticked alone.
        assert_eq!(
            ticked(&[], Scope::NotesWrite, true),
            vec![Scope::NotesWrite]
        );
        assert_eq!(
            ticked(&[Scope::NotesWrite], Scope::NotesWrite, false),
            vec![]
        );
    }

    #[test]
    fn a_tokens_row_says_what_it_cannot_do() {
        assert_eq!(cant_words(Scope::ALL), None);
        let without = |gone: &[Scope]| -> Vec<Scope> {
            Scope::ALL
                .iter()
                .copied()
                .filter(|s| !gone.contains(s))
                .collect()
        };
        assert_eq!(
            cant_words(&without(&[Scope::ProjectsClose])).as_deref(),
            Some("Can\u{2019}t: close Projects.")
        );
        // Each missing scope is said, and only the missing ones.
        for s in Scope::ALL {
            let said = cant_words(&without(&[*s])).unwrap();
            assert!(said.contains(s.missing_words()), "{said}");
        }
        assert_eq!(
            cant_words(&without(&[Scope::TasksWrite, Scope::ProjectsClose])).as_deref(),
            Some("Can\u{2019}t: close Projects, add or change tasks.")
        );
        // projects:close opens nothing without nodes:write.
        assert_eq!(
            cant_words(&without(&[Scope::NodesWrite])).as_deref(),
            Some("Can\u{2019}t: close Projects, change bodies and Briefs or park Projects.")
        );
    }

    #[test]
    fn a_renewal_keeps_the_lifetime_offered_and_refuses_a_revoked_token() {
        let t0 = Timestamp::now();
        for d in EXPIRY_DAYS {
            let end = t0 + Duration::days(i64::from(d)) + Duration::seconds(3);
            assert_eq!(lifetime_days(t0, end), d);
        }
        assert_eq!(lifetime_days(t0, t0 + Duration::days(8)), 7);
        assert_eq!(lifetime_days(t0, t0 + Duration::days(70)), 90);
        assert!(renewable(TokenStatus::Active));
        assert!(renewable(TokenStatus::Expired));
        assert!(!renewable(TokenStatus::Revoked));
        assert_eq!(
            renew_days(&RenewToken {
                days: 7,
                scopes: None
            }),
            Ok(7)
        );
        assert_eq!(
            renew_days(&RenewToken {
                days: 365,
                scopes: None
            }),
            Err(TokenError::Days)
        );
    }

    #[test]
    fn a_token_reads_its_expiry_and_no_more_of_its_record() {
        let now = Timestamp::now();
        let t = TokenSummary {
            id: uuid::Uuid::new_v4(),
            name: "Muse".into(),
            note: Some("the owner's words".into()),
            prefix: "et_pat_ab12cd\u{2026}".into(),
            scopes: vec![Scope::NotesWrite],
            status: TokenStatus::Active,
            created_at: now,
            expires_at: now + Duration::days(3) + Duration::hours(1),
            revoked_at: None,
            last_used_at: Some(now),
            last_used_route: Some("GET /api/nodes".into()),
            last_used_status: Some(200),
        };
        let me = TokenSelf::of(&t, now);
        assert_eq!(me.days_left, 3);
        assert!(me.renew_soon);
        let json = serde_json::to_value(&me).unwrap();
        for k in [
            "note",
            "last_used_at",
            "last_used_route",
            "secret",
            "token_hash",
        ] {
            assert!(json.get(k).is_none(), "{k}");
        }
    }

    #[test]
    fn only_listed_routes_are_open_to_a_token() {
        assert_eq!(scope_for("GET", "/api/nodes/{id}"), Some(Scope::NodesRead));
        assert_eq!(scope_for("GET", "/nodes/{id}"), Some(Scope::NodesRead));
        assert_eq!(scope_for("GET", "/api/nodes/"), Some(Scope::NodesRead));
        assert_eq!(scope_for("POST", "/api/search"), Some(Scope::NodesRead));
        // PUT /nodes/{id} is nodes:write's (stage 3), and no other scope's.
        assert_eq!(scope_for("PUT", "/api/nodes/{id}"), Some(Scope::NodesWrite));
        for (m, p) in [
            ("DELETE", "/api/nodes/{id}"),
            ("GET", "/api/export"),
            ("GET", "/api/nodes/{id}/export"),
            ("GET", "/api/people"),
            ("POST", "/api/people/search"),
            ("GET", "/api/people/{id}/mentions"),
            ("GET", "/api/people/birthdays"),
            ("PUT", "/api/people/{id}"),
            // `DELETE /tasks/{id}` is `tasks:delete`'s (#572); these stay shut.
            ("POST", "/api/tasks/{id}/restore"),
            ("PUT", "/api/tasks/reorder"),
            ("POST", "/api/tasks/{id}/dependencies"),
            ("DELETE", "/api/tasks/{id}/dependencies/{other}"),
            ("GET", "/api/companies"),
            ("POST", "/api/companies/{id}/accounts/{account_id}/reveal"),
            ("PUT", "/api/events/{id}"),
            ("DELETE", "/api/events/{id}"),
            ("DELETE", "/api/events/{id}/people/{person_id}"),
            // `DELETE /edges/{id}` is `edges:delete`'s (#567); these stay shut.
            ("POST", "/api/edges/{id}/convert"),
            ("PUT", "/api/nodes/{id}/home"),
            ("DELETE", "/api/nodes/{id}/edges/not-shown"),
            ("DELETE", "/api/people/{id}"),
            ("PUT", "/api/nodes/{node_id}/people/{membership_id}"),
            ("DELETE", "/api/nodes/{node_id}/people/{membership_id}"),
            ("POST", "/api/people/{id}/merge"),
            ("PATCH", "/api/nodes/{id}"),
            ("DELETE", "/api/nodes/{id}/attachments/{attachment_id}"),
            ("GET", "/api/webhooks"),
            ("GET", "/api/nodes/{id}/permissions"),
            ("GET", "/api/admin/users"),
            ("GET", "/api/admin/backups"),
            ("GET", "/api/metrics"),
            ("GET", "/api/auth/me"),
            ("GET", "/api/tokens"),
            ("POST", "/api/tokens"),
            ("POST", "/api/usage"),
            ("GET", "/api/something/new"),
        ] {
            assert_eq!(scope_for(m, p), None, "{m} {p} must be closed to a token");
        }
    }

    #[test]
    fn closing_a_project_needs_projects_close_and_parking_does_not() {
        use crate::project_state::ProjectState;
        assert_eq!(
            scope_for("PUT", "/api/nodes/{id}/project-state"),
            Some(Scope::NodesWrite)
        );
        let write = [Scope::NodesRead, Scope::NodesWrite];
        let close = [Scope::NodesWrite, Scope::ProjectsClose];
        for state in [ProjectState::Active, ProjectState::Parked] {
            assert_eq!(state_change_refusal(&write, state), None, "{state:?}");
            assert_eq!(state_change_refusal(&close, state), None, "{state:?}");
        }
        for state in [ProjectState::Complete, ProjectState::Cancelled] {
            let why = state_change_refusal(&write, state).expect("refused");
            assert!(why.contains("projects:close"), "{why}");
            assert_eq!(state_change_refusal(&close, state), None, "{state:?}");
        }
        // projects:close alone doesn't open the route: nodes:write does.
        assert!(!token_may_call(
            &[Scope::ProjectsClose],
            "PUT",
            "/api/nodes/{id}/project-state"
        ));
        assert_eq!(Scope::parse("projects:close"), Some(Scope::ProjectsClose));
    }

    #[test]
    fn a_tokens_debrief_names_its_call_and_holds_no_brief_and_tasks_only_by_scope() {
        let req = |v: serde_json::Value| -> crate::debrief::DebriefRequest {
            serde_json::from_value(v).unwrap()
        };
        let id = uuid::Uuid::from_u128(1);
        let events = [Scope::EventsWrite];
        let both = [Scope::EventsWrite, Scope::TasksWrite];
        let note = req(serde_json::json!({"event_id": id, "note": "n", "today": "2026-12-15"}));
        assert_eq!(debrief_refusal(&events, &note), None);
        let no_call = req(serde_json::json!({"note": "n", "today": "2026-12-15"}));
        assert_eq!(
            debrief_refusal(&both, &no_call),
            Some(DebriefRefusal::NoCall)
        );
        let brief = req(
            serde_json::json!({"event_id": id, "note": "n", "today": "2026-12-15",
            "brief": {"headline": "h"}}),
        );
        assert_eq!(debrief_refusal(&both, &brief), Some(DebriefRefusal::Brief));
        for tasks in [
            serde_json::json!({"event_id": id, "today": "2026-12-15",
                "we_owe": [{"title": "t"}]}),
            serde_json::json!({"event_id": id, "today": "2026-12-15",
                "they_owe": [{"title": "t", "on": {"person": id}}]}),
        ] {
            let tasks = req(tasks);
            assert_eq!(
                debrief_refusal(&events, &tasks),
                Some(DebriefRefusal::Tasks)
            );
            assert_eq!(debrief_refusal(&both, &tasks), None);
        }
        assert!(DebriefRefusal::Tasks.says().contains("tasks:write"));
    }

    #[test]
    fn each_files_scope_opens_its_own_routes_and_nothing_else_implies_one() {
        let read = [
            ("GET", "/api/nodes/{id}/attachments"),
            ("GET", "/api/attachments/{id}/download"),
        ];
        let up = ("POST", "/api/nodes/{id}/attachments");
        for s in Scope::ALL {
            for (m, p) in read {
                assert_eq!(token_may_call(&[*s], m, p), *s == Scope::FilesRead, "{s:?}");
            }
            assert_eq!(
                token_may_call(&[*s], up.0, up.1),
                *s == Scope::FilesWrite,
                "{s:?}"
            );
            // #517: the delete is its own scope's; an upload-only or a
            // read-only token destroys nothing.
            assert_eq!(
                token_may_call(&[*s], "DELETE", "/api/attachments/{id}"),
                *s == Scope::FilesDelete,
                "{s:?}"
            );
        }
        assert_eq!(Scope::parse("files:read"), Some(Scope::FilesRead));
        assert_eq!(Scope::parse("files:write"), Some(Scope::FilesWrite));
        assert_eq!(Scope::parse("files:delete"), Some(Scope::FilesDelete));
        assert!(Scope::FilesDelete.describes().contains("can't be undone"));
        // A token's limit is the app's (#517), and both refusals name it.
        assert_eq!(MAX_UPLOAD_BYTES, crate::attachment::MAX_BYTES);
        let megabytes = format!("{} MB", MAX_UPLOAD_BYTES / 1024 / 1024);
        assert!(UPLOAD_TOO_LARGE.contains(&megabytes));
        assert!(Scope::FilesWrite.describes().contains(&megabytes));
    }

    /// #494: a person's card and a change to it are two scopes that no
    /// other one implies, `people:read` and `people:write` included.
    #[test]
    fn a_persons_card_and_a_change_to_it_are_their_own_scopes() {
        for s in Scope::ALL {
            let one = [*s];
            let may = |m, p| token_may_call(&one, m, p);
            assert_eq!(may("GET", "/api/people/{id}"), *s == Scope::PeopleDetails);
            assert_eq!(may("PATCH", "/api/people/{id}"), *s == Scope::PeopleEdit);
            for (m, p) in [
                ("PUT", "/api/people/{id}"),
                ("DELETE", "/api/people/{id}"),
                ("GET", "/api/people"),
                ("POST", "/api/people/{id}/merge"),
            ] {
                assert!(!may(m, p), "{s:?} {m} {p}");
            }
        }
        assert_eq!(Scope::parse("people:details"), Some(Scope::PeopleDetails));
        assert_eq!(Scope::parse("people:edit"), Some(Scope::PeopleEdit));
        assert_eq!(
            instead("PUT", "/api/people/6f1c0d3e-0000-4000-8000-000000000001"),
            Some(PEOPLE_EDIT_HINT)
        );
        assert_eq!(instead("PUT", "/api/people/x/companies/y"), None);
        assert_eq!(instead("DELETE", "/api/people/x"), None);
    }

    #[test]
    fn favorites_write_opens_the_favorites_and_never_the_pin() {
        let fav = [Scope::FavoritesWrite];
        for (m, p) in [
            ("GET", "/api/favorites"),
            ("POST", "/api/favorites"),
            ("DELETE", "/api/favorites/{id}"),
            ("PATCH", "/api/favorites/reorder"),
        ] {
            assert!(token_may_call(&fav, m, p), "{m} {p}");
            assert!(!token_may_call(&[Scope::NodesWrite], m, p), "{m} {p}");
        }
        // The node-wide pin flag stays closed to every token.
        for s in Scope::ALL {
            assert!(
                !token_may_call(&[*s], "PUT", "/api/nodes/{id}/pin"),
                "{s:?}"
            );
        }
        assert_eq!(Scope::parse("favorites:write"), Some(Scope::FavoritesWrite));
    }

    #[test]
    fn tags_write_creates_and_attaches_tags_and_never_renames_or_deletes_one() {
        let tags = [Scope::TagsWrite];
        for (m, p) in [
            ("POST", "/api/tags"),
            ("POST", "/api/nodes/{id}/tags/{tag_id}"),
            ("DELETE", "/api/nodes/{id}/tags/{tag_id}"),
        ] {
            assert!(token_may_call(&tags, m, p), "{m} {p}");
            // Its own scope: no other one opens a tag write.
            for s in Scope::ALL.iter().filter(|s| **s != Scope::TagsWrite) {
                assert!(!token_may_call(&[*s], m, p), "{s:?} {m} {p}");
            }
        }
        // A rename and a delete stay closed to every token: deleting a
        // tag takes it off every node at once.
        for s in Scope::ALL {
            for m in ["PUT", "DELETE"] {
                assert!(!token_may_call(&[*s], m, "/api/tags/{id}"), "{s:?} {m}");
            }
        }
        // Reading the tags is nodes:read's, not this scope's.
        assert!(!token_may_call(&tags, "GET", "/api/tags"));
        assert!(!token_may_call(&tags, "GET", "/api/nodes/{id}/tags"));
        assert_eq!(Scope::parse("tags:write"), Some(Scope::TagsWrite));
    }

    #[test]
    fn a_tokens_note_edit_carries_its_version_and_no_colour() {
        assert_eq!(note_edit_refusal(false, true), None);
        let no_version = note_edit_refusal(false, false).expect("refused");
        assert!(no_version.contains("expected_updated_at"), "{no_version}");
        // A colour is refused whether or not the version came with it.
        for version in [true, false] {
            let colour = note_edit_refusal(true, version).expect("refused");
            assert!(colour.contains("colour"), "{colour}");
        }
        assert_eq!(Scope::parse("notes:edit"), Some(Scope::NotesEdit));
        // Ticked for nobody, and ticking anything else doesn't bring it.
        for s in Scope::ALL.iter().filter(|s| **s != Scope::NotesEdit) {
            assert!(!ticked(&[], *s, true).contains(&Scope::NotesEdit), "{s:?}");
        }
        assert!(
            Scope::NotesEdit
                .describes()
                .contains("words it replaces are gone")
        );
    }

    #[test]
    fn deleting_a_note_is_its_own_scope_and_no_token_restores_one() {
        assert_eq!(Scope::parse("notes:delete"), Some(Scope::NotesDelete));
        for s in Scope::ALL {
            assert_eq!(
                token_may_call(&[*s], "DELETE", "/api/notes/{note_id}"),
                *s == Scope::NotesDelete,
                "{s:?}"
            );
            // The restore is nobody's.
            assert!(
                !token_may_call(&[*s], "POST", "/api/notes/{note_id}/restore"),
                "{s:?}"
            );
            // Nor is the list of what is in the trash.
            assert!(!token_may_call(&[*s], "GET", "/api/notes/trash"), "{s:?}");
            // Ticking anything else doesn't bring it.
            if *s != Scope::NotesDelete {
                assert!(
                    !ticked(&[], *s, true).contains(&Scope::NotesDelete),
                    "{s:?}"
                );
            }
        }
    }

    /// #567: removing a link is `edges:delete`'s alone. `edges:write` still
    /// only creates, and no other way of taking links away is opened.
    #[test]
    fn removing_a_link_is_its_own_scope_that_nothing_else_brings() {
        assert_eq!(Scope::parse("edges:delete"), Some(Scope::EdgesDelete));
        for s in Scope::ALL {
            assert_eq!(
                token_may_call(&[*s], "DELETE", "/api/edges/{id}"),
                *s == Scope::EdgesDelete,
                "{s:?}"
            );
            if *s != Scope::EdgesDelete {
                assert!(
                    !ticked(&[], *s, true).contains(&Scope::EdgesDelete),
                    "{s:?}"
                );
            }
            // No scope converts a link, replaces a home through the home
            // route, or clears a node's hidden links in bulk.
            for (m, p) in [
                ("POST", "/api/edges/{id}/convert"),
                ("PUT", "/api/nodes/{id}/home"),
                ("DELETE", "/api/nodes/{id}/home"),
                ("DELETE", "/api/nodes/{id}/edges/not-shown"),
            ] {
                assert!(!token_may_call(&[*s], m, p), "{s:?}: {m} {p}");
            }
        }
        // It makes nothing and reads nothing: a link's id takes `nodes:read`.
        assert!(!token_may_call(&[Scope::EdgesDelete], "POST", "/api/edges"));
        assert!(!token_may_call(
            &[Scope::EdgesDelete],
            "GET",
            "/api/nodes/{id}/edges"
        ));
        assert!(token_may_call(
            &[Scope::NodesRead],
            "GET",
            "/api/nodes/{id}/edges"
        ));
        assert!(Scope::EdgesDelete.describes().contains("make it again"));
    }

    /// #572: deleting a task is `tasks:delete`'s alone. `tasks:write` still
    /// adds and changes only, and nothing brings a deleted task back.
    #[test]
    fn deleting_a_task_is_its_own_scope_that_nothing_else_brings() {
        assert_eq!(Scope::parse("tasks:delete"), Some(Scope::TasksDelete));
        for s in Scope::ALL {
            assert_eq!(
                token_may_call(&[*s], "DELETE", "/api/tasks/{id}"),
                *s == Scope::TasksDelete,
                "{s:?}"
            );
            if *s != Scope::TasksDelete {
                assert!(
                    !ticked(&[], *s, true).contains(&Scope::TasksDelete),
                    "{s:?}"
                );
            }
            // No scope restores or reorders a task, or touches what one
            // waits for.
            for (m, p) in [
                ("POST", "/api/tasks/{id}/restore"),
                ("PUT", "/api/tasks/reorder"),
                ("POST", "/api/tasks/{id}/dependencies"),
                ("DELETE", "/api/tasks/{id}/dependencies/{other}"),
                ("DELETE", "/api/tasks/{id}/dependencies/not-shown"),
            ] {
                assert!(!token_may_call(&[*s], m, p), "{s:?}: {m} {p}");
            }
        }
        // It adds, changes and reads nothing: a task's id takes `nodes:read`.
        for (m, p) in [
            ("POST", "/api/tasks"),
            ("POST", "/api/nodes/{node_id}/tasks"),
            ("PATCH", "/api/tasks/{id}"),
            ("GET", "/api/nodes/{id}/tasks"),
        ] {
            assert!(!token_may_call(&[Scope::TasksDelete], m, p), "{m} {p}");
        }
        assert!(Scope::TasksDelete.describes().contains("add it again"));
    }

    #[test]
    fn deleting_versions_is_its_own_scope_that_nothing_else_brings() {
        assert_eq!(Scope::parse("versions:delete"), Some(Scope::VersionsDelete));
        for s in Scope::ALL {
            for p in [
                "/api/nodes/{id}/versions",
                "/api/nodes/{id}/versions/{version_id}",
            ] {
                assert_eq!(
                    token_may_call(&[*s], "DELETE", p),
                    *s == Scope::VersionsDelete,
                    "{s:?} {p}"
                );
            }
            if *s != Scope::VersionsDelete {
                assert!(
                    !ticked(&[], *s, true).contains(&Scope::VersionsDelete),
                    "{s:?}"
                );
            }
        }
        // It reads nothing: finding the version takes `nodes:read`.
        assert!(!token_may_call(
            &[Scope::VersionsDelete],
            "GET",
            "/api/nodes/{id}/versions"
        ));
        assert!(
            Scope::VersionsDelete
                .describes()
                .contains("can't be undone")
        );
    }

    #[test]
    fn nodes_read_only_reads_and_notes_write_only_adds_notes() {
        for (m, p, s) in ROUTES {
            match s {
                // The POSTs are reads that carry typed text in a body (#393).
                Scope::NodesRead => assert!(
                    *m == "GET"
                        || ["/nodes/lookup", "/nodes/resolve-titles", "/search"].contains(p),
                    "{m} {p}"
                ),
                Scope::NotesWrite => assert!(
                    *m == "POST" && ["/nodes/{node_id}/notes", "/notes"].contains(p),
                    "{m} {p}"
                ),
                Scope::NodesWrite => assert!(
                    *m == "PUT"
                        && [
                            "/nodes/{id}",
                            "/nodes/{node_id}/brief",
                            "/nodes/{id}/project-state"
                        ]
                        .contains(p),
                    "{m} {p}"
                ),
                // No route of its own: the state route checks it (#465).
                Scope::ProjectsClose => panic!("projects:close opens no route: {m} {p}"),
                // The directory and nothing else of People; the one POST
                // is its search, which carries the typed text in a body.
                Scope::NodesCreate => assert!(*m == "POST" && *p == "/nodes", "{m} {p}"),
                Scope::EdgesWrite => assert!(*m == "POST" && *p == "/edges", "{m} {p}"),
                // One link by its id (#567); never the conversion, the
                // home route or the bulk clear.
                Scope::EdgesDelete => {
                    assert!(*m == "DELETE" && *p == "/edges/{id}", "{m} {p}");
                }
                Scope::PeopleWrite => assert!(
                    *m == "POST" && ["/people", "/nodes/{node_id}/people"].contains(p),
                    "{m} {p}"
                ),
                // One card, and a change to one; never the PUT (#494).
                Scope::PeopleDetails => {
                    assert!(*m == "GET" && *p == "/people/{id}", "{m} {p}");
                }
                Scope::PeopleEdit => {
                    assert!(*m == "PATCH" && *p == "/people/{id}", "{m} {p}");
                }
                Scope::EventsRead => assert!(*m == "GET", "{m} {p}"),
                Scope::EventsWrite => assert!(
                    (*m == "POST" && *p == "/events")
                        || (*m == "PUT" && *p == "/events/{id}/people/{person_id}")
                        || (*m == "POST" && *p == "/nodes/{node_id}/debrief")
                        || (["PUT", "DELETE"].contains(m)
                            && *p == "/events/{id}/no-debrief-needed"),
                    "{m} {p}"
                ),
                Scope::FilesRead => assert!(
                    *m == "GET"
                        && ["/nodes/{id}/attachments", "/attachments/{id}/download"].contains(p),
                    "{m} {p}"
                ),
                Scope::FilesWrite => {
                    assert!(*m == "POST" && *p == "/nodes/{id}/attachments", "{m} {p}");
                }
                Scope::FilesDelete => {
                    assert!(*m == "DELETE" && *p == "/attachments/{id}", "{m} {p}");
                }
                // Opens no route of its own (#517): a title rides on
                // `nodes:write`'s save (`rename_refusal`).
                // `nodes:publish` the same (`publish_refusal`).
                Scope::NodesRename | Scope::NodesPublish => panic!("{m} {p}"),
                Scope::NotesEdit => {
                    assert!(*m == "PATCH" && *p == "/notes/{note_id}", "{m} {p}");
                }
                Scope::NotesDelete => {
                    assert!(*m == "DELETE" && *p == "/notes/{note_id}", "{m} {p}");
                }
                Scope::VersionsDelete => assert!(
                    *m == "DELETE"
                        && ["/nodes/{id}/versions", "/nodes/{id}/versions/{version_id}"]
                            .contains(p),
                    "{m} {p}"
                ),
                // One task by its id (#572); never the restore.
                Scope::TasksDelete => {
                    assert!(*m == "DELETE" && *p == "/tasks/{id}", "{m} {p}");
                }
                Scope::TasksWrite => assert!(
                    (*m == "POST" && ["/nodes/{node_id}/tasks", "/tasks"].contains(p))
                        || (*m == "PATCH" && *p == "/tasks/{id}"),
                    "{m} {p}"
                ),
                // The directory and a node's members (#451, name and role
                // only), nothing else of People.
                Scope::PeopleRead => assert!(
                    (p.starts_with("/people/directory")
                        && (*m == "GET" || *p == "/people/directory/search"))
                        || (*m == "GET" && *p == "/nodes/{node_id}/people"),
                    "{m} {p}"
                ),
                // Create, attach, detach (#507); never a rename or delete.
                Scope::TagsWrite => assert!(
                    [
                        ("POST", "/tags"),
                        ("POST", "/nodes/{id}/tags/{tag_id}"),
                        ("DELETE", "/nodes/{id}/tags/{tag_id}"),
                    ]
                    .contains(&(*m, *p)),
                    "{m} {p}"
                ),
                // The favorites routes and nothing else (#472); which
                // favorites is the routes' rule (`favorite::token_sees`).
                Scope::FavoritesWrite => assert!(
                    p.starts_with("/favorites")
                        && [
                            ("GET", "/favorites"),
                            ("POST", "/favorites"),
                            ("DELETE", "/favorites/{id}"),
                            ("PATCH", "/favorites/reorder"),
                        ]
                        .contains(&(*m, *p)),
                    "{m} {p}"
                ),
            }
        }
        // No token restores a note, and `notes:write` adds nothing else.
        // The edit is `notes:edit`'s alone (#520).
        for s in Scope::ALL {
            assert_eq!(
                token_may_call(&[*s], "PATCH", "/api/notes/{note_id}"),
                *s == Scope::NotesEdit,
                "{s:?}"
            );
        }
        for (m, p) in [
            ("POST", "/api/notes/{note_id}/restore"),
            ("POST", "/api/notes/feed"),
            ("DELETE", "/api/nodes/{id}"),
            ("DELETE", "/api/nodes/{node_id}/brief"),
            ("GET", "/api/nodes/{id}/project-state/cascade"),
            ("PUT", "/api/nodes/{id}/home"),
            ("POST", "/api/nodes/{id}/versions/{version_id}/restore"),
            ("POST", "/api/nodes/{id}/duplicate"),
            ("POST", "/api/captures"),
        ] {
            assert_eq!(scope_for(m, p), None, "{m} {p}");
        }
        assert_eq!(
            scope_for("POST", "/api/nodes/{node_id}/tasks"),
            Some(Scope::TasksWrite)
        );
        assert_eq!(scope_for("POST", "/api/nodes"), Some(Scope::NodesCreate));
        assert_eq!(scope_for("POST", "/api/edges"), Some(Scope::EdgesWrite));
        assert_eq!(scope_for("GET", "/api/events"), Some(Scope::EventsRead));
        assert_eq!(
            scope_for("PATCH", "/api/tasks/{id}"),
            Some(Scope::TasksWrite)
        );
        assert_eq!(
            scope_for("POST", "/api/nodes/{node_id}/notes/"),
            Some(Scope::NotesWrite)
        );
        assert_eq!(scope_for("POST", "/api/notes/"), Some(Scope::NotesWrite));
        assert_eq!(
            scope_for("GET", "/api/people/directory/{id}"),
            Some(Scope::PeopleRead)
        );
        assert_eq!(scope_for("PUT", "/api/nodes/{id}"), Some(Scope::NodesWrite));
    }

    #[test]
    fn a_tokens_body_save_changes_the_body_at_a_stated_version_and_nothing_else() {
        let ok = crate::node::UpdateNodeRequest {
            title: None,
            body: Some("text".into()),
            metadata: None,
            status: None,
            project_status: None,
            expected_updated_at: Some(Timestamp::now()),
        };
        assert_eq!(body_save_refusal(&ok), None);
        let bad = |f: fn(&mut crate::node::UpdateNodeRequest)| {
            let mut r = ok.clone();
            f(&mut r);
            body_save_refusal(&r)
        };
        let body_only = Some("a token may change a node's body, title and status only");
        assert_eq!(bad(|r| r.metadata = Some(serde_json::json!({}))), body_only);
        assert_eq!(
            bad(|r| r.status = Some(NodeStatus::Archived)),
            Some("a token can't archive a node; the status may be draft or published")
        );
        assert_eq!(bad(|r| r.project_status = Some(None)), body_only);
        assert!(bad(|r| r.body = None).is_some());
        assert!(bad(|r| r.expected_updated_at = None).is_some());
        // #517: a title may ride along, or go alone, still at a version.
        assert_eq!(bad(|r| r.title = Some("t".into())), None);
        let title_only = |r: &mut crate::node::UpdateNodeRequest| {
            r.title = Some("t".into());
            r.body = None;
        };
        assert_eq!(bad(title_only), None);
        assert!(
            bad(|r| {
                r.title = Some("t".into());
                r.body = None;
                r.expected_updated_at = None;
            })
            .is_some()
        );
    }

    /// #517: a title needs `nodes:rename`; no other scope renames, and the
    /// scope refuses nothing of a save that carries no title.
    #[test]
    fn a_title_in_a_tokens_save_needs_nodes_rename() {
        let save = |title: Option<&str>| crate::node::UpdateNodeRequest {
            title: title.map(str::to_string),
            body: Some("text".into()),
            metadata: None,
            status: None,
            project_status: None,
            expected_updated_at: Some(Timestamp::now()),
        };
        let every_other: Vec<Scope> = Scope::ALL
            .iter()
            .copied()
            .filter(|s| *s != Scope::NodesRename)
            .collect();
        let why = rename_refusal(&every_other, &save(Some("New"))).expect("refused");
        assert!(why.contains("nodes:rename"), "{why}");
        assert_eq!(rename_refusal(&every_other, &save(None)), None);
        let both = [Scope::NodesWrite, Scope::NodesRename];
        assert_eq!(rename_refusal(&both, &save(Some("New"))), None);
        // The scope opens no route: alone it can't reach the save at all.
        assert!(!token_may_call(
            &[Scope::NodesRename],
            "PUT",
            "/api/nodes/{id}"
        ));
        assert!(ROUTES.iter().all(|(_, _, s)| *s != Scope::NodesRename));
        assert_eq!(Scope::parse("nodes:rename"), Some(Scope::NodesRename));
    }

    /// Draft or published needs `nodes:publish`; no other scope sets it,
    /// the scope refuses nothing of a save that carries no status, and
    /// archived is refused whatever the token holds.
    #[test]
    fn draft_or_published_in_a_tokens_save_needs_nodes_publish() {
        let save = |status: Option<NodeStatus>| crate::node::UpdateNodeRequest {
            title: None,
            body: None,
            metadata: None,
            status,
            project_status: None,
            expected_updated_at: Some(Timestamp::now()),
        };
        let every_other: Vec<Scope> = Scope::ALL
            .iter()
            .copied()
            .filter(|s| *s != Scope::NodesPublish)
            .collect();
        let both = [Scope::NodesWrite, Scope::NodesPublish];
        for status in [NodeStatus::Draft, NodeStatus::Published] {
            let req = save(Some(status));
            let why = publish_refusal(&every_other, &req).expect("refused");
            assert!(why.contains("nodes:publish"), "{why}");
            assert_eq!(publish_refusal(&both, &req), None);
            // A status may go alone, still at a version.
            assert_eq!(body_save_refusal(&req), None);
            let mut unversioned = req.clone();
            unversioned.expected_updated_at = None;
            assert!(body_save_refusal(&unversioned).is_some());
            // Each part of a save needs its own scope.
            let mut titled = req;
            titled.title = Some("t".into());
            assert!(rename_refusal(&both, &titled).is_some());
        }
        assert_eq!(publish_refusal(&every_other, &save(None)), None);
        assert!(body_save_refusal(&save(None)).is_some());
        assert!(body_save_refusal(&save(Some(NodeStatus::Archived))).is_some());
        // The scope opens no route: alone it can't reach the save at all.
        assert!(!token_may_call(
            &[Scope::NodesPublish],
            "PUT",
            "/api/nodes/{id}"
        ));
        assert_eq!(Scope::parse("nodes:publish"), Some(Scope::NodesPublish));
    }

    #[test]
    fn a_change_made_with_a_token_says_so() {
        assert_eq!(
            via_words(true, Some("Muse")).as_deref(),
            Some("via API token \u{201c}Muse\u{201d}")
        );
        assert_eq!(via_words(true, None).as_deref(), Some("via an API token"));
        assert_eq!(via_words(false, Some("Muse")), None);
    }

    #[test]
    fn a_tokens_name_goes_to_the_one_who_made_the_change() {
        assert_eq!(name_for("a", "a", Some("Muse")), Some("Muse"));
        assert_eq!(name_for("b", "a", Some("Muse")), None);
        assert_eq!(name_for("a", "a", None), None);
    }

    #[test]
    fn a_token_is_told_by_its_prefix_and_shape() {
        let good = format!("{SECRET_PREFIX}{}", "a1".repeat(32));
        assert!(is_token(&good) && well_formed(&good));
        assert!(is_token("et_pat_short") && !well_formed("et_pat_short"));
        assert!(!well_formed(&format!("{SECRET_PREFIX}{}", "A1".repeat(32))));
        assert!(!is_token("eyJhbGciOi.jwt.value"));
        assert_eq!(display_prefix(&good), "et_pat_a1a1a1\u{2026}");
    }

    #[test]
    fn revoked_wins_and_expiry_is_inclusive() {
        let now = Timestamp::now();
        let later = now + Duration::days(1);
        assert_eq!(status_at(later, None, now), TokenStatus::Active);
        assert_eq!(status_at(now, None, now), TokenStatus::Expired);
        assert_eq!(status_at(later, Some(now), now), TokenStatus::Revoked);
    }

    #[test]
    fn a_create_request_is_checked() {
        let ok = CreateToken {
            name: "  Assistant  ".into(),
            note: Some("  ".into()),
            scopes: vec![Scope::NodesRead, Scope::NodesRead],
            days: 30,
        };
        let n = normalize(&ok).unwrap();
        assert_eq!(
            (n.name.as_str(), n.note, n.scopes, n.days),
            ("Assistant", None, vec![Scope::NodesRead], 30)
        );
        let bad = |f: fn(&mut CreateToken)| {
            let mut r = ok.clone();
            f(&mut r);
            normalize(&r).unwrap_err()
        };
        assert_eq!(bad(|r| r.name = " ".into()), TokenError::Name);
        assert_eq!(bad(|r| r.name = "x".repeat(MAX_NAME + 1)), TokenError::Name);
        assert_eq!(bad(|r| r.name = "a\u{0}b".into()), TokenError::Name);
        assert_eq!(
            bad(|r| r.note = Some("n".repeat(MAX_NOTE + 1))),
            TokenError::Note
        );
        assert_eq!(bad(|r| r.scopes.clear()), TokenError::NoScope);
        assert_eq!(bad(|r| r.days = 365), TokenError::Days);
        assert_eq!(bad(|r| r.days = 0), TokenError::Days);
    }

    #[test]
    fn scopes_are_written_as_their_names() {
        assert_eq!(
            serde_json::to_string(&Scope::NodesRead).unwrap(),
            "\"nodes:read\""
        );
        for s in Scope::ALL {
            assert_eq!(Scope::parse(s.as_str()), Some(*s));
        }
        assert!(serde_json::from_str::<Scope>("\"nodes:delete\"").is_err());
    }

    #[test]
    fn the_secret_is_never_in_a_debug_line() {
        let now = Timestamp::now();
        let c = CreatedToken {
            secret: "et_pat_secretvalue".into(),
            token: TokenSummary {
                id: uuid::Uuid::nil(),
                name: "n".into(),
                note: None,
                prefix: "et_pat_secret\u{2026}".into(),
                scopes: vec![],
                status: TokenStatus::Active,
                created_at: now,
                expires_at: now,
                revoked_at: None,
                last_used_at: None,
                last_used_route: None,
                last_used_status: None,
            },
        };
        assert!(!format!("{c:?}").contains("secretvalue"));
    }

    #[test]
    fn the_time_left_is_said_in_days() {
        let now = Timestamp::now();
        assert_eq!(expiry_hint(now + Duration::days(30), now), "30 days left");
        assert_eq!(expiry_hint(now + Duration::hours(25), now), "1 day left");
        assert_eq!(
            expiry_hint(now + Duration::hours(2), now),
            "less than a day left"
        );
        assert_eq!(expiry_hint(now, now), "expired");
        assert!(expires_soon(now + Duration::days(6), now));
        assert!(!expires_soon(now + Duration::days(8), now));
        assert!(
            !expires_soon(now - Duration::days(1), now),
            "expired is not soon"
        );
    }
}
