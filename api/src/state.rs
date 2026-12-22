use std::{sync::Arc, time::Instant};

use axum_extra::extract::cookie::Key;
use sqlx::PgPool;

use crate::{
    admin::UserDirectory,
    auth::{AuthConfig, demoted::DemotedSet, oidc::OidcClient, suspended::SuspendedSet},
    config::Config,
    notify::SesNotifier,
    object_store::ObjectStore,
    repo::{
        account::AccountRepo, activity::ActivityRepo, attachment::AttachmentRepo,
        backup::BackupRepo, data_health::DataHealthRepo, edge::EdgeRepo,
        editor_pref::EditorPrefRepo, favorite::FavoriteRepo, graph::GraphRepo, node::NodeRepo,
        node_link::NodeLinkRepo, node_version::NodeVersionRepo, note::NoteRepo,
        object_deletion::ObjectDeletionRepo, permission::PermissionRepo, person::PersonRepo,
        pkce::PkceRepo, search::SearchRepo, search_presets::SearchPresetRepo, tag::TagRepo,
        task::TaskRepo, template::TemplateRepo, webhook::WebhookRepo,
    },
};

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// The suspended-account list (#239).
    pub accounts: Arc<dyn AccountRepo>,
    /// The same list in memory, checked on every request (#239).
    pub suspended: SuspendedSet,
    /// When each account lost its admin role, checked on every request.
    pub demoted: DemotedSet,
    pub nodes: Arc<dyn NodeRepo>,
    pub edges: Arc<dyn EdgeRepo>,
    pub tags: Arc<dyn TagRepo>,
    pub tasks: Arc<dyn TaskRepo>,
    pub notes: Arc<dyn NoteRepo>,
    /// Inbox captures (#234). Owner-scoped, no admin bypass.
    pub captures: Arc<dyn crate::repo::capture::CaptureRepo>,
    pub attachments: Arc<dyn AttachmentRepo>,
    pub permissions: Arc<dyn PermissionRepo>,
    /// People and memberships (#147). Owner-scoped, no admin bypass.
    pub people: Arc<dyn PersonRepo>,
    /// Companies (S10a, #368). Owner-scoped, no admin bypass.
    pub companies: Arc<dyn crate::repo::company::CompanyRepo>,
    /// Links between People and Companies (S10b, #373). Owner-scoped, no
    /// admin bypass.
    pub company_links: Arc<dyn crate::repo::company_link::CompanyLinkRepo>,
    /// A company's account numbers (S10c, #376), as ciphertext.
    /// Owner-scoped, no admin bypass.
    pub company_accounts: Arc<dyn crate::repo::company_account::CompanyAccountRepo>,
    /// The keys that encrypt fields at rest (S10c; rotation 2026-12-05).
    /// `None` when `DATA_KEY` is not set: account numbers are then
    /// switched off.
    pub data_key: Option<Arc<crate::data_key::Keyring>>,
    /// Events (S11a, #379). On a node an event follows the node's
    /// rights; on none it is its owner's alone, no admin bypass. The
    /// routes decide which.
    pub events: Arc<dyn crate::repo::event::EventRepo>,
    /// Mentions of people in text (S9). Reads only: the rows are written
    /// by the statements that write the text. Each read is for a reader
    /// in person.
    pub mentions: Arc<dyn crate::repo::mention::MentionRepo>,
    /// Project Briefs (#282). Keyed by node; routes check node rights.
    pub briefs: Arc<dyn crate::repo::brief::BriefRepo>,
    /// Focus (#282). Private to each account, no admin bypass.
    pub focus: Arc<dyn crate::repo::project_focus::FocusRepo>,
    /// Tasks that wait for other tasks (S5d). Keyed by task; routes check
    /// the rights on each task's node.
    pub task_dependencies: Arc<dyn crate::repo::task_dependency::TaskDependencyRepo>,
    pub task_waiting: Arc<dyn crate::repo::task_waiting::TaskWaitingRepo>,
    pub debriefs: Arc<dyn crate::repo::debrief::DebriefRepo>,
    pub search: Arc<dyn SearchRepo>,
    pub graph: Arc<dyn GraphRepo>,
    pub backup: Arc<dyn BackupRepo>,
    pub favorites: Arc<dyn FavoriteRepo>,
    pub activity: Arc<dyn ActivityRepo>,
    /// The data-health report (#208). Owner-scoped, no admin bypass.
    pub data_health: Arc<dyn DataHealthRepo>,
    pub node_versions: Arc<dyn NodeVersionRepo>,
    pub templates: Arc<dyn TemplateRepo>,
    pub search_presets: Arc<dyn SearchPresetRepo>,
    pub node_links: Arc<dyn NodeLinkRepo>,
    pub webhooks: Arc<dyn WebhookRepo>,
    pub editor_prefs: Arc<dyn EditorPrefRepo>,
    /// The Recent list (#422): owner-only, no token access.
    pub recent: Arc<dyn crate::repo::recent::RecentRepo>,
    /// The review of quiet projects (#443).
    pub quiet: Arc<dyn crate::repo::quiet::QuietRepo>,
    /// "Keep undated" in the weekly review (#467): owner-only, no token
    /// access.
    pub review_kept: Arc<dyn crate::repo::review_kept::ReviewKeptRepo>,
    /// The account's own vaults (#417, part B): owner-only, no token access.
    pub vaults: Arc<dyn crate::repo::vault::VaultRepo>,
    /// What a person did with their notifications (#433): owner-only, no
    /// token access.
    pub notifications: Arc<dyn crate::repo::notification::NotificationRepo>,
    /// Anonymous usage counters (`common::usage`): no account in any row.
    pub usage: Arc<dyn crate::repo::usage::UsageRepo>,
    /// Calls made with API tokens, counted in memory and written to
    /// `usage` once a minute (#470): routes and outcomes only, no token.
    pub api_usage: Arc<std::sync::Mutex<common::usage::ApiCounter>>,
    /// Personal API tokens (#412): hashes only, owner-scoped.
    pub api_tokens: Arc<dyn crate::repo::api_token::ApiTokenRepo>,
    pub object_store: Arc<dyn ObjectStore>,
    /// Stored files waiting to be deleted (#239).
    pub object_deletions: Arc<dyn ObjectDeletionRepo>,
    /// Set while a background drain runs, so deletes in a burst start one.
    pub draining: Arc<std::sync::atomic::AtomicBool>,
    pub oidc: Option<Arc<OidcClient>>,
    /// Cognito admin client — `None` when `COGNITO_USER_POOL_ID` is not set.
    pub cognito_admin: Option<Arc<dyn UserDirectory>>,
    /// SES notifier — `None` when `SES_FROM_EMAIL` is not set.
    pub notifier: Option<Arc<SesNotifier>>,
    pub cookie_key: Key,
    pub auth: AuthConfig,
    pub config: Config,
    /// Process start time — used to compute uptime in the metrics endpoint.
    pub started_at: Instant,
    /// Process-lifetime HTTP request counters, surfaced in the metrics endpoint.
    pub request_metrics: Arc<crate::routes::metrics::RequestMetrics>,
    /// Short-lived PKCE verifier store — keyed by OAuth state parameter.
    /// Backed by Postgres so in-flight logins survive an API restart/redeploy.
    pub pkce: Arc<dyn PkceRepo>,
}

/// `PrivateCookieJar` needs `FromRef<AppState>` for `Key` to derive
/// the encryption key from shared state.
impl axum::extract::FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.cookie_key.clone()
    }
}

impl AppState {
    /// Count a call made with an API token (#470). Never fails: a poisoned
    /// lock still holds a counter, and a count is not worth a panic.
    pub fn count_api_call(&self, route: common::usage::ApiRoute, status: u16) {
        self.api_usage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .count(route, status);
    }

    /// Count what a token did, under the name the app counts the same
    /// thing by (`common::usage::Event::ViaToken`). Call it only once the
    /// write has succeeded.
    pub fn count_token_action(&self, action: common::usage::Action) {
        self.api_usage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .did(action);
    }

    /// Write what was counted since the last write. A failed write is
    /// logged and dropped, as a browser's failed send is.
    pub async fn flush_api_usage(&self) {
        let tally = self
            .api_usage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if tally.is_empty() {
            return;
        }
        if let Err(e) = self.usage.record(&tally).await {
            tracing::warn!(?e, "api usage counts not recorded");
        }
    }

    /// Delete queued files from storage in the background, now rather
    /// than at the next daily drain (#239). Best effort: what fails stays
    /// queued.
    pub fn drain_object_deletions(&self) {
        use std::sync::atomic::Ordering;
        // One at a time: a running drain keeps going until the queue is
        // empty, so a second would only repeat its deletes.
        if self
            .draining
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let queue = self.object_deletions.clone();
        let store = self.object_store.clone();
        let draining = self.draining.clone();
        tokio::spawn(async move {
            crate::object_store::outbox::drain(queue.as_ref(), store.as_ref()).await;
            draining.store(false, Ordering::Release);
        });
    }
}
