mod admin;
mod auth;
mod backfill;
mod backup;
mod cli;
mod config;
mod data_key;
mod error;
mod key_rotation;
mod notify;
mod object_store;
mod repo;
mod routes;
mod ssrf;
mod state;
mod webhook_dispatch;

#[cfg(test)]
mod tests;

use common::when::{Duration, Timestamp};
use std::{net::SocketAddr, sync::Arc};

use axum_extra::extract::cookie::Key;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use admin::CognitoAdminClient;
use auth::{AuthConfig, oidc::OidcClient};
use config::Config;
use notify::SesNotifier;
use object_store::s3::S3ObjectStore;
use repo::{
    activity::PgActivityRepo, attachment::PgAttachmentRepo, backup::PgBackupRepo, edge::PgEdgeRepo,
    editor_pref::PgEditorPrefRepo, favorite::PgFavoriteRepo, graph::PgGraphRepo, node::PgNodeRepo,
    node_link::PgNodeLinkRepo, node_version::PgNodeVersionRepo, note::PgNoteRepo,
    permission::PgPermissionRepo, pkce::PgPkceRepo, search::PgSearchRepo,
    search_presets::PgSearchPresetRepo, tag::PgTagRepo, task::PgTaskRepo, template::PgTemplateRepo,
    webhook::PgWebhookRepo,
};
use state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // A server-side command (`backup create`) runs instead of serving. Parse
    // first, so a typo fails before anything connects.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = cli::parse(&args).map_err(|usage| anyhow::anyhow!(usage))?;

    // A command logs errors only, whatever RUST_LOG says: its output reaches
    // the release workflow, and the startup lines name config (the SES
    // sender, the Cognito pool) that has no business there.
    let filter = if command.is_some() {
        tracing_subscriber::EnvFilter::new("error")
    } else {
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())
    };
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = Config::from_env()?;

    // The data key (S10c). Unset: account numbers are off. Set and wrong:
    // stop, so a typo can't switch encryption off quietly. The error
    // names the variable and the rule, never the value.
    // `DATA_KEY_PREVIOUS` is set during a rotation only (2026-12-05).
    let data_key = data_key::Keyring::from_env()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .map(Arc::new);
    if let Some(keys) = &data_key {
        tracing::info!("data key set: account numbers are encrypted at rest");
        if keys.previous().is_some() {
            tracing::info!(
                "{} set: numbers made with it are still read; run `data-key rotate`",
                data_key::PREVIOUS_VAR
            );
        }
    } else {
        tracing::info!("DATA_KEY not set: account numbers are switched off");
    }

    let pool = repo::pool_options()
        .max_connections(10)
        .connect(&config.database_url)
        .await?;

    tracing::info!("database connection pool established");

    // Run pending migrations on startup.
    sqlx::migrate!("../migrations")
        .run(&pool)
        .await
        .map_err(|e| anyhow::anyhow!("database migration failed: {e}"))?;
    tracing::info!("database migrations complete");
    backfill::run_all(&pool).await;

    // OIDC discovery — fetch endpoints and JWKS from Cognito (optional for local dev).
    // A command signs no one in: skip discovery, so a Cognito hiccup can't
    // fail a backup.
    let oidc = if command.is_some() {
        None
    } else if let (Some(issuer), Some(client_id), Some(client_secret)) = (
        &config.oidc_issuer,
        &config.oidc_client_id,
        &config.oidc_client_secret,
    ) {
        let client = OidcClient::discover(issuer, client_id.clone(), client_secret.clone()).await?;

        Some(Arc::new(client))
    } else {
        tracing::warn!("OIDC not configured — auth endpoints will be disabled");
        None
    };

    let auth = AuthConfig {
        issuer: config.oidc_issuer.clone().unwrap_or_default(),
        client_id: config.oidc_client_id.clone().unwrap_or_default(),
        client_secret: config.oidc_client_secret.clone().unwrap_or_default(),
        frontend_url: config.frontend_url.clone(),
        api_external_url: config.api_external_url.clone(),
        cookie_secure: config.cookie_secure,
    };

    // Derive cookie encryption key from hex-encoded COOKIE_KEY.
    let key_bytes = hex::decode(&config.cookie_key)
        .map_err(|e| anyhow::anyhow!("COOKIE_KEY is not valid hex: {e}"))?;

    // SECURITY: Reject trivially weak keys (all zeros, all same byte).
    if key_bytes.iter().all(|&b| b == key_bytes[0]) {
        anyhow::bail!(
            "COOKIE_KEY is trivially weak (all identical bytes). \
             Generate a secure key with: openssl rand -hex 64"
        );
    }

    let cookie_key = Key::from(&key_bytes);

    let object_store: Arc<dyn object_store::ObjectStore> =
        if let (Some(bucket), Some(access_key), Some(secret_key)) = (
            config.s3_bucket.as_deref(),
            config.s3_access_key.as_deref(),
            config.s3_secret_key.as_deref(),
        ) {
            Arc::new(
                S3ObjectStore::new(
                    bucket,
                    &config.s3_region,
                    access_key,
                    secret_key,
                    config.s3_endpoint.as_deref(),
                )
                .map_err(|e| anyhow::anyhow!("S3 init failed: {e}"))?,
            )
        } else {
            tracing::warn!("S3 not configured — attachment upload/download will be unavailable");
            Arc::new(object_store::NullObjectStore)
        };

    // Cognito Admin client — optional; enabled when COGNITO_USER_POOL_ID is set.
    let cognito_admin = if let Some(pool_id) = config.cognito_user_pool_id.clone() {
        tracing::info!("Cognito admin client enabled (pool: {pool_id})");
        let client: Arc<dyn admin::UserDirectory> =
            Arc::new(CognitoAdminClient::new(&config.cognito_region, pool_id).await);
        Some(client)
    } else {
        tracing::info!("COGNITO_USER_POOL_ID not set — /admin/* endpoints disabled");
        None
    };

    // SES notifier — optional; enabled when SES_FROM_EMAIL is set.
    let notifier = if let Some(from_email) = config.ses_from_email.clone() {
        tracing::info!("SES notifier enabled (from: {from_email})");
        Some(Arc::new(
            SesNotifier::new(from_email, config.frontend_url.clone()).await,
        ))
    } else {
        tracing::info!("SES_FROM_EMAIL not set — invite email notifications disabled");
        None
    };

    // Suspended accounts (#239). A failed load stops startup, like a failed
    // migration: serving without the list would let suspended sessions in.
    let accounts: Arc<dyn repo::account::AccountRepo> =
        Arc::new(repo::account::PgAccountRepo::new(pool.clone()));
    let suspended = auth::suspended::SuspendedSet::new(
        accounts
            .suspended()
            .await
            .map_err(|e| anyhow::anyhow!("loading suspended accounts failed: {e}"))?,
    );

    // Removed admin roles. Also stops startup when it can't be read:
    // serving without it would give a demoted admin the role back.
    let demoted = auth::demoted::DemotedSet::new(
        accounts
            .demotions()
            .await
            .map_err(|e| anyhow::anyhow!("loading admin demotions failed: {e}"))?,
    );

    let state = AppState {
        accounts,
        suspended,
        demoted,
        started_at: std::time::Instant::now(),
        request_metrics: Arc::new(routes::metrics::RequestMetrics::default()),
        nodes: Arc::new(PgNodeRepo::new(pool.clone())),
        edges: Arc::new(PgEdgeRepo::new(pool.clone())),
        tags: Arc::new(PgTagRepo::new(pool.clone())),
        tasks: Arc::new(PgTaskRepo::new(pool.clone())),
        notes: Arc::new(PgNoteRepo::new(pool.clone())),
        captures: Arc::new(repo::capture::PgCaptureRepo::new(pool.clone())),
        attachments: Arc::new(PgAttachmentRepo::new(pool.clone())),
        permissions: Arc::new(PgPermissionRepo::new(pool.clone())),
        people: Arc::new(repo::person::PgPersonRepo::new(pool.clone())),
        companies: Arc::new(repo::company::PgCompanyRepo::new(pool.clone())),
        company_links: Arc::new(repo::company_link::PgCompanyLinkRepo::new(pool.clone())),
        company_accounts: Arc::new(repo::company_account::PgCompanyAccountRepo::new(
            pool.clone(),
        )),
        data_key,
        events: Arc::new(repo::event::PgEventRepo::new(pool.clone())),
        mentions: Arc::new(repo::mention::PgMentionRepo::new(pool.clone())),
        briefs: Arc::new(repo::brief::PgBriefRepo::new(pool.clone())),
        focus: Arc::new(repo::project_focus::PgFocusRepo::new(pool.clone())),
        task_waiting: Arc::new(repo::task_waiting::PgTaskWaitingRepo::new(pool.clone())),
        debriefs: Arc::new(repo::debrief::PgDebriefRepo::new(pool.clone())),
        task_dependencies: Arc::new(repo::task_dependency::PgTaskDependencyRepo::new(
            pool.clone(),
        )),
        data_health: Arc::new(repo::data_health::PgDataHealthRepo::new(pool.clone())),
        search: Arc::new(PgSearchRepo::new(pool.clone())),
        graph: Arc::new(PgGraphRepo::new(pool.clone())),
        backup: Arc::new(PgBackupRepo::new(pool.clone())),
        favorites: Arc::new(PgFavoriteRepo::new(pool.clone())),
        activity: Arc::new(PgActivityRepo::new(pool.clone())),
        node_versions: Arc::new(PgNodeVersionRepo::new(pool.clone())),
        templates: Arc::new(PgTemplateRepo::new(pool.clone())),
        search_presets: Arc::new(PgSearchPresetRepo::new(pool.clone())),
        node_links: Arc::new(PgNodeLinkRepo::new(pool.clone())),
        webhooks: Arc::new(PgWebhookRepo::new(pool.clone())),
        editor_prefs: Arc::new(PgEditorPrefRepo::new(pool.clone())),
        recent: Arc::new(repo::recent::PgRecentRepo::new(pool.clone())),
        quiet: Arc::new(repo::quiet::PgQuietRepo::new(pool.clone())),
        review_kept: Arc::new(repo::review_kept::PgReviewKeptRepo::new(pool.clone())),
        notifications: Arc::new(repo::notification::PgNotificationRepo::new(pool.clone())),
        vaults: Arc::new(repo::vault::PgVaultRepo::new(pool.clone())),
        usage: Arc::new(repo::usage::PgUsageRepo::new(pool.clone())),
        api_usage: Arc::default(),
        api_tokens: Arc::new(repo::api_token::PgApiTokenRepo::new(pool.clone())),
        object_store,
        object_deletions: Arc::new(repo::object_deletion::PgObjectDeletionRepo::new(
            pool.clone(),
        )),
        draining: Arc::default(),
        oidc,
        cognito_admin,
        notifier,
        cookie_key,
        auth,
        config: config.clone(),
        pkce: Arc::new(PgPkceRepo::new(pool.clone())),
        pool,
    };

    // A command runs once and exits: no background loops, no listener.
    if let Some(command) = command {
        return cli::run(command, &state).await;
    }

    // Spawn a background task that sweeps expired PKCE entries every 5 minutes.
    // Without this, abandoned OAuth flows accumulate unboundedly in the table.
    {
        let pkce = state.pkce.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
            loop {
                interval.tick().await;
                match pkce.sweep_expired(repo::pkce::PKCE_TTL).await {
                    Ok(removed) if removed > 0 => {
                        tracing::debug!(removed, "PKCE store: swept expired entries");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "PKCE sweep failed"),
                }
            }
        });
    }

    // Re-read the suspended list, so a change made by another instance (or
    // directly in the table) applies within a minute (#239).
    {
        let accounts = state.accounts.clone();
        let suspended = state.suspended.clone();
        let demoted = state.demoted.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(auth::suspended::REFRESH_INTERVAL);
            interval.tick().await; // the first tick is immediate; startup just loaded it
            loop {
                interval.tick().await;
                if let Err(e) = suspended.refresh(|| accounts.suspended()).await {
                    tracing::warn!(
                        ?e,
                        "suspended accounts refresh failed; keeping the last list"
                    );
                }
                match accounts.demotions().await {
                    Ok(rows) => demoted.merge(rows).await,
                    Err(e) => {
                        tracing::warn!(?e, "admin demotions refresh failed; keeping the last");
                    }
                }
            }
        });
    }

    // Purge task/note tombstones older than the retention window, at startup
    // (first interval tick fires immediately) and then daily. Soft-deleted
    // rows back the UI's undo toast; after 30 days "deleted means deleted".
    {
        /// How long soft-deleted tasks/notes are kept before hard deletion.
        const TOMBSTONE_RETENTION_DAYS: i64 = 30;
        let tasks = state.tasks.clone();
        let notes = state.notes.clone();
        let captures = state.captures.clone();
        let accounts = state.accounts.clone();
        let object_deletions = state.object_deletions.clone();
        let object_store = state.object_store.clone();
        let usage = state.usage.clone();
        let notifications = state.notifications.clone();
        // Calls made with API tokens are written once a minute (#470).
        let counted = state.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                interval.tick().await;
                counted.flush_api_usage().await;
            }
        });
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(24 * 3600));
            loop {
                interval.tick().await;
                // Notification marks keep common::notification::MARK_KEPT_DAYS.
                match notifications
                    .prune(common::notification::MARK_KEPT_DAYS)
                    .await
                {
                    Ok(pruned) if pruned > 0 => {
                        tracing::info!(pruned, "pruned old notification marks")
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "notification mark prune failed"),
                }
                // Usage counters keep common::usage::KEPT_DAYS days.
                match usage.sweep().await {
                    Ok(swept) if swept > 0 => tracing::info!(swept, "swept old usage counts"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "usage sweep failed"),
                }
                let cutoff = Timestamp::now() - Duration::days(TOMBSTONE_RETENTION_DAYS);
                match tasks.purge_deleted_before(cutoff).await {
                    Ok(purged) if purged > 0 => {
                        tracing::info!(purged, "purged expired task tombstones");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "task tombstone purge failed"),
                }
                match notes.purge_deleted_before(cutoff).await {
                    Ok(purged) if purged > 0 => {
                        tracing::info!(purged, "purged expired note tombstones");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "note tombstone purge failed"),
                }
                match captures.purge_deleted_before(cutoff).await {
                    Ok(purged) if purged > 0 => {
                        tracing::info!(purged, "purged expired capture tombstones");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "capture tombstone purge failed"),
                }
                // A deleted account stays refused for a day (#239): the
                // longest a Cognito ID token issued before the deletion lives.
                let token_cutoff = Timestamp::now() - Duration::days(1);
                // First purge each deleted account again: anything written
                // after its purge (a request already in flight) goes too.
                match accounts.deleted().await {
                    Ok(subjects) => {
                        for subject in subjects {
                            if let Err(e) = accounts.purge(&subject, None).await {
                                tracing::warn!(?e, "re-purging a deleted account failed");
                            }
                        }
                    }
                    Err(e) => tracing::warn!(?e, "listing deleted accounts failed"),
                }
                match accounts.purge_deleted_before(token_cutoff).await {
                    Ok(purged) if purged > 0 => {
                        tracing::info!(purged, "dropped expired deleted-account rows");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(?e, "deleted-account row purge failed"),
                }
                // A demotion row matters only while a token from before it
                // can be alive: the same day.
                if let Err(e) = accounts.purge_demotions_before(token_cutoff).await {
                    tracing::warn!(?e, "admin demotion row purge failed");
                }
                // Retry stored files that couldn't be deleted yet (#239).
                object_store::outbox::drain(object_deletions.as_ref(), object_store.as_ref()).await;
            }
        });
    }

    let app = axum::Router::new().nest("/api", routes::build_router(state)?);

    let addr = format!("{}:{}", config.host, config.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("ember-trove-api listening on {addr}");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
