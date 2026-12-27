pub mod admin;
pub mod api_tokens;
pub mod attachments;
pub mod auth;
pub mod backup;
pub mod briefs;
pub(crate) mod capability;
pub mod captures;
pub mod companies;
pub mod data_health;
pub mod debrief;
pub mod edges;
pub mod editor_prefs;
pub mod events;
pub mod export;
pub mod favorites;
pub mod graph;
pub mod inbox;
pub mod metrics;
pub mod node_links;
pub mod nodes;
pub mod notes;
pub mod notifications;
pub(crate) mod own_mentions;
pub mod people;
pub mod permissions;
pub mod project_focus;
pub mod quiet;
pub mod recent;
pub mod review_kept;
pub mod search;
pub mod search_presets;
pub mod tags;
pub mod tasks;
pub mod templates;
pub mod usage;
pub mod vaults;
pub mod webhooks;

use axum::http::{Method, StatusCode, header};
use axum::{Json, Router, extract::State, middleware, routing::get};
use common::when::Timestamp;

use serde_json::{Value, json};
use std::time::Duration;
use tower_governor::{
    GovernorLayer, governor::GovernorConfigBuilder, key_extractor::SmartIpKeyExtractor,
};
use tower_http::LatencyUnit;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::{auth::middleware::require_auth, state::AppState};

/// Per-IP budget for the write (mutating-method) rate limiter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RateLimitBudget {
    /// Milliseconds to replenish one token.
    replenish_ms: u64,
    /// Bucket size — the largest burst allowed before throttling.
    burst: u32,
}

/// Production budget: 10 req/s sustained, burst of 100.
const PROD_RATE_LIMIT: RateLimitBudget = RateLimitBudget {
    replenish_ms: 100,
    burst: 100,
};

/// Playwright stack only. The whole suite shares one client IP and writes its
/// fixtures through the API, so on a fast runner it outruns the production
/// budget and specs fail on HTTP 429 (2026-10-16, flaky on develop CI).
const E2E_RATE_LIMIT: RateLimitBudget = RateLimitBudget {
    replenish_ms: 1,
    burst: 10_000,
};

/// Choose the rate-limit budget (it applies to every method; see
/// `build_router`).
///
/// SECURITY: the e2e budget needs BOTH the `e2e-bypass` cargo feature (which no
/// release image is built with — the caller passes `cfg!`, a compile-time
/// constant) AND `E2E_AUTH_BYPASS=1` at runtime: the same double gate as the
/// auth bypass in `auth::middleware`. Everything else gets `PROD_RATE_LIMIT`.
fn rate_limit_budget(e2e_bypass_compiled: bool, bypass_env: Option<&str>) -> RateLimitBudget {
    if e2e_bypass_compiled && bypass_env == Some("1") {
        E2E_RATE_LIMIT
    } else {
        PROD_RATE_LIMIT
    }
}

pub fn build_router(state: AppState) -> anyhow::Result<Router> {
    // --- Rate limiting -------------------------------------------------------
    // PROD_RATE_LIMIT per peer IP (see rate_limit_budget for the e2e case),
    // on EVERY method, reads included. This comment used to say "mutating
    // methods only" (#258): tower_governor has no method filter by default
    // and none was ever set, so the code never did that.
    //
    // In production every request comes through nginx first, whose `/api/`
    // limit is the same budget (deploy/nginx.prod.conf; the test
    // `nginx_api_limit_matches_the_production_budget` holds the two
    // together). It was 2 r/s with a burst of 30 until the owner's decision
    // on #258 (2026-11-10): pages that fan out got a 429. This limiter also
    // covers a request that reaches the API some other way.
    // SmartIpKeyExtractor reads X-Real-IP / X-Forwarded-For (set by nginx) and
    // falls back to ConnectInfo<SocketAddr> for direct connections.
    let budget = rate_limit_budget(
        cfg!(feature = "e2e-bypass"),
        std::env::var("E2E_AUTH_BYPASS").ok().as_deref(),
    );
    if budget != PROD_RATE_LIMIT {
        tracing::warn!(
            ?budget,
            "e2e bypass armed: rate limit relaxed (NEVER in production)"
        );
    }
    let governor_conf = GovernorConfigBuilder::default()
        .key_extractor(SmartIpKeyExtractor)
        .per_millisecond(budget.replenish_ms)
        .burst_size(budget.burst)
        .finish()
        .ok_or_else(|| anyhow::anyhow!("invalid rate-limit governor config"))?;
    let governor_limiter = governor_conf.limiter().clone();
    // Spawn background task to evict stale IP entries from the limiter's map.
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            governor_limiter.retain_recent();
        }
    });
    let rate_limit = GovernorLayer::new(std::sync::Arc::new(governor_conf));

    // --- CORS ----------------------------------------------------------------
    // SECURITY: Fail hard if FRONTEND_URL is not a valid header value.
    // Silently falling back to AllowOrigin::any() with credentials would be an
    // open CORS policy — any origin could make authenticated cross-site requests.
    let origin = AllowOrigin::exact(state.auth.frontend_url.parse().map_err(|e| {
        anyhow::anyhow!(
            "FRONTEND_URL '{}' is not a valid CORS origin: {e}",
            state.auth.frontend_url
        )
    })?);

    // With allow_credentials(true), headers and methods must be explicit (not Any).
    let cors = CorsLayer::new()
        .allow_origin(origin)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::PATCH,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::ACCEPT,
            header::COOKIE,
        ])
        // Expose X-Request-Id so clients can correlate logs with server traces.
        .expose_headers([header::HeaderName::from_static("x-request-id")])
        .allow_credentials(true);

    // Protected routes — require a valid JWT.
    let protected = Router::new()
        .merge(auth::protected_router())
        .nest("/nodes", nodes::router())
        .nest("/nodes/{node_id}/tasks", tasks::node_task_router())
        .nest("/tasks", tasks::task_router())
        .nest("/my-day", tasks::my_day_router())
        .nest("/calendar", tasks::calendar_router())
        .nest("/dashboard/projects", tasks::dashboard_router())
        .nest("/dashboard/activity", tasks::dashboard_activity_router())
        .nest("/dashboard/quiet", quiet::router())
        .nest("/review/kept-tasks", review_kept::router())
        .nest("/inbox", inbox::router())
        .nest("/captures", captures::router())
        .nest("/companies", companies::router())
        .nest("/events", events::router())
        .nest("/nodes/{node_id}/notes", notes::node_note_router())
        .nest("/notes", notes::note_router())
        .nest("/edges", edges::router())
        .nest("/tags", tags::router())
        .nest("/attachments", attachments::router())
        .nest("/search", search::router())
        .nest("/graph", graph::router())
        .nest("/permissions", permissions::router())
        .nest("/favorites", favorites::router())
        .nest("/people", people::router())
        .nest("/nodes/{node_id}/people", people::node_router())
        .nest("/nodes/{node_id}/brief", briefs::node_router())
        .nest("/nodes/{node_id}/debrief", debrief::node_router())
        .nest("/focus", project_focus::router())
        .nest("/templates", templates::router())
        .nest("/search-presets", search_presets::router())
        .nest("/nodes/{node_id}/links", node_links::router())
        .nest("/webhooks", webhooks::router())
        .nest("/export", export::router())
        .nest("/admin", admin::router())
        .nest("/admin/backups", backup::router())
        .nest("/admin/usage", usage::admin_router())
        .nest("/metrics", metrics::router())
        .nest("/usage", usage::router())
        .nest("/tokens", api_tokens::router())
        .nest("/editor-prefs", editor_prefs::router())
        .nest("/recent", recent::router())
        .nest("/notifications", notifications::router())
        .nest("/vaults", vaults::router())
        .nest("/data-health", data_health::router())
        // Inner layer: runs after `require_auth` has put the claims in place.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::auth::suspended::reject_suspended,
        ))
        .layer(middleware::from_fn_with_state(state.clone(), require_auth));

    // Rate-limited public routes (auth callbacks) + protected routes. Every
    // public endpoint sits behind the governor. Health is intentionally
    // excluded: monitoring tools must never be rate-limited. (Public share
    // links, the one unauthenticated content route, were removed in #147.)
    let rate_limited = Router::new()
        .merge(auth::public_router())
        .merge(protected)
        .layer(rate_limit);

    // Public routes — no auth required.
    let router = Router::new()
        .route("/health", get(health))
        .merge(rate_limited)
        // Unknown /api/* paths: a plain 404, as before, but now through the
        // layers below, so they are counted and logged under "(unmatched)".
        // (Nested under /api, this router's missing fallback meant the outer
        // router's, which has no layers.)
        .fallback(|| async { StatusCode::NOT_FOUND })
        // A refusal in plain text (an extractor's, the rate limiter's) is
        // answered as `{"error": …}`, like every other error (#412).
        .layer(middleware::from_fn(crate::error::json_refusals))
        .layer(cors)
        // 30-second request timeout — returns 408 Request Timeout.
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(30),
        ))
        // Count every response by status class and its latency per route
        // (includes /health). Outside the timeout, so a request that hits it
        // is counted as the 408 it returns, with its full time: the slowest
        // requests are the ones a latency figure must not drop. Latency is
        // to the response head; a streamed body (export, backup, files)
        // keeps going after it.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            metrics::track_requests,
        ))
        // Structured per-request tracing: one span per request carrying the
        // method, the matched route pattern and X-Request-Id; the response is
        // logged at INFO with its latency in µs. Never the raw URI: it held
        // ids and search terms (`q=`), user content in the log (P0, 2026-11-02).
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(
                    DefaultOnResponse::new()
                        .level(Level::INFO)
                        .latency_unit(LatencyUnit::Micros),
                ),
        )
        // Propagate X-Request-Id from requests; generate one if absent.
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .with_state(state);
    Ok(router)
}

/// The span every request is logged under: its route label (method and
/// matched pattern, `metrics::route_label`) and request id.
fn request_span<B>(req: &axum::http::Request<B>) -> tracing::Span {
    let route = metrics::route_label(
        req.method().as_str(),
        req.extensions().get::<axum::extract::MatchedPath>(),
    );
    let request_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("-");
    tracing::info_span!("request", route = %route, request_id = %request_id)
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let db_status = sqlx::query("SELECT 1")
        .fetch_optional(&state.pool)
        .await
        .map(|r| if r.is_some() { "ok" } else { "error" })
        .unwrap_or("error");

    Json(json!({
        "status": if db_status == "ok" { "ok" } else { "degraded" },
        "service": "ember-trove-api",
        "version": env!("CARGO_PKG_VERSION"),
        "timestamp": Timestamp::now().rfc3339(),
        "database": db_status
    }))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use tower_governor::governor::GovernorConfigBuilder;

    use super::{E2E_RATE_LIMIT, PROD_RATE_LIMIT, RateLimitBudget, rate_limit_budget};

    /// Verify that every rate-limit budget we can select at startup is valid
    /// (non-zero period and burst size) and therefore `finish()` returns `Some`.
    #[test]
    fn governor_config_is_valid() {
        use tower_governor::key_extractor::SmartIpKeyExtractor;
        for budget in [PROD_RATE_LIMIT, E2E_RATE_LIMIT] {
            let conf = GovernorConfigBuilder::default()
                .key_extractor(SmartIpKeyExtractor)
                .per_millisecond(budget.replenish_ms)
                .burst_size(budget.burst)
                .finish();
            assert!(
                conf.is_some(),
                "governor config must be valid for {budget:?}"
            );
        }
    }

    /// SECURITY: pin the production budget so it can't be loosened by accident.
    #[test]
    fn production_budget_is_ten_per_second_burst_hundred() {
        assert_eq!(
            PROD_RATE_LIMIT,
            RateLimitBudget {
                replenish_ms: 100,
                burst: 100
            }
        );
    }

    /// The number after `key` on the one line of the production nginx config
    /// that contains every string in `on_line_with`.
    fn nginx_number(on_line_with: &[&str], key: &str) -> u64 {
        let conf = include_str!("../../../deploy/nginx.prod.conf");
        let lines: Vec<&str> = conf
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter(|l| on_line_with.iter().all(|w| l.contains(w)))
            .collect();
        assert_eq!(lines.len(), 1, "one line with {on_line_with:?}: {lines:?}");
        let after = lines[0].split(key).nth(1).unwrap();
        let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().unwrap()
    }

    /// nginx's general `/api/` limit equals the API's own (#258, owner
    /// decision 2026-11-10). It was 2 r/s with a burst of 30, so a page that
    /// fans out got a 429 from nginx long before the API's limit. SECURITY:
    /// a change to either number has to be made in both places, on purpose.
    #[test]
    fn nginx_api_limit_matches_the_production_budget() {
        let conf = include_str!("../../../deploy/nginx.prod.conf");
        assert!(
            conf.contains("zone=api:10m rate=10r/s;"),
            "the api zone is stated per second"
        );
        let per_second = nginx_number(&["limit_req_zone", "zone=api:"], "rate=");
        let burst = nginx_number(&["limit_req ", "zone=api "], "burst=");
        assert_eq!(per_second, 1000 / PROD_RATE_LIMIT.replenish_ms);
        assert_eq!(burst, u64::from(PROD_RATE_LIMIT.burst));
    }

    /// SECURITY: the limiter keys on the first `X-Forwarded-For` address
    /// (`SmartIpKeyExtractor`). The edge proxy must state the address it
    /// saw, never pass on what the client sent: with
    /// `$proxy_add_x_forwarded_for` a client could spend someone else's
    /// allowance, or use a fresh one per request.
    #[test]
    fn the_edge_proxy_never_forwards_a_client_supplied_address() {
        let conf = include_str!("../../../deploy/nginx.prod.conf");
        let set: Vec<&str> = conf
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("proxy_set_header") && l.contains("X-Forwarded-For"))
            .collect();
        assert_eq!(set.len(), 4, "every proxied location sets it: {set:?}");
        for line in set {
            assert!(line.ends_with("$remote_addr;"), "{line}");
        }
    }

    /// SECURITY (2026-11-18): the production proxy's access log holds a
    /// request's path and never its query string, which carries what a
    /// person typed into a search (`/api/people?q=…`) and the sign-in
    /// callback's `code`. The Referer is left out too: it is one more
    /// URL. Every `server` names the format, because an `access_log`
    /// there replaces the image's default, which writes the whole request
    /// line.
    #[test]
    fn the_proxys_access_log_keeps_no_query_string() {
        let conf = include_str!("../../../deploy/nginx.prod.conf");
        let code: Vec<&str> = conf
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .collect();
        let servers = code.iter().filter(|l| **l == "server {").count();
        let logs: Vec<&&str> = code
            .iter()
            .filter(|l| l.starts_with("access_log"))
            .collect();
        assert_eq!(servers, 2, "the http and the https server");
        assert_eq!(logs.len(), servers, "one access_log per server: {logs:?}");
        for line in logs {
            assert_eq!(line.trim(), "access_log /var/log/nginx/access.log noquery;");
        }
        // The format itself, up to the `;` that ends it.
        let all = code.join("\n");
        let start = all.find("log_format noquery").expect("the format");
        let format = &all[start..start + all[start..].find(';').expect("its end")];
        for kept_out in [
            "$args",
            "$query_string",
            "$is_args",
            "$http_referer",
            "$arg_",
        ] {
            assert!(!format.contains(kept_out), "{kept_out} in {format}");
        }
        // `$request` is the whole first line and `$request_uri` the path
        // with its query: of that family only the method and the time.
        for (at, _) in format.match_indices("$request") {
            let rest = &format[at + "$request".len()..];
            assert!(
                ["_method", "_time"].iter().any(|ok| rest.starts_with(ok)),
                "$request{} in {format}",
                rest.chars().take(12).collect::<String>()
            );
        }
        assert!(format.contains("$request_method $uri "), "{format}");
        assert_eq!(all.matches("log_format").count(), 1, "no other format");
    }

    /// SECURITY (2026-12-27): no other site is told Trove's address. The
    /// proxy and the UI container both send the policy and a browser obeys
    /// the last one, so every copy says the same.
    #[test]
    fn no_other_site_is_sent_a_referer() {
        for (file, conf, copies) in [
            (
                "nginx.prod.conf",
                include_str!("../../../deploy/nginx.prod.conf"),
                1,
            ),
            ("nginx.conf", include_str!("../../../deploy/nginx.conf"), 3),
            (
                "nginx.local-auth.conf",
                include_str!("../../../deploy/nginx.local-auth.conf"),
                3,
            ),
        ] {
            let set: Vec<&str> = conf
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with("add_header Referrer-Policy"))
                .collect();
            assert_eq!(set.len(), copies, "{file}: {set:?}");
            for line in set {
                assert_eq!(
                    line, "add_header Referrer-Policy \"same-origin\" always;",
                    "{file}"
                );
            }
        }
    }

    /// S10c: the production API is handed `DATA_KEY` from the host's env
    /// file. Without this line a key set there would never reach the API,
    /// and account numbers would be off with nothing said. Optional
    /// (`:-`): an installation without one still starts.
    #[test]
    fn the_production_api_is_handed_the_data_key() {
        let compose = include_str!("../../../deploy/docker-compose.prod.yml");
        assert!(
            compose.contains("DATA_KEY: ${DATA_KEY:-}"),
            "deploy/docker-compose.prod.yml must pass DATA_KEY to the api"
        );
        // And the key being replaced, during a rotation (2026-12-05):
        // without it the server can't read the old numbers meanwhile.
        assert!(
            compose.contains("DATA_KEY_PREVIOUS: ${DATA_KEY_PREVIOUS:-}"),
            "deploy/docker-compose.prod.yml must pass DATA_KEY_PREVIOUS to the api"
        );
        for file in [
            compose,
            include_str!("../../../deploy/docker-compose.yml"),
            include_str!("../../../deploy/.env.prod.template"),
        ] {
            assert!(
                !file.contains("DATA_KEY: ${COOKIE_KEY") && !file.contains("DATA_KEY=${COOKIE_KEY"),
                "the data key is never the cookie key"
            );
        }
    }

    /// SECURITY (2026-11-18): Postgres logs an error's message and never
    /// its DETAIL. A CHECK that refuses a row writes "Failing row contains
    /// (…)" there otherwise: a Person's contact details, on a restore of a
    /// bad archive. The flag is on the production database's command line.
    #[test]
    fn the_production_database_logs_errors_tersely() {
        let compose = include_str!("../../../deploy/docker-compose.prod.yml");
        let args: Vec<&str> = compose
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("- "))
            .map(|l| l.trim_start_matches("- ").trim())
            .collect();
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-c" && w[1] == "log_error_verbosity=terse"),
            "{args:?}"
        );
    }

    /// SECURITY: the sign-in routes keep their own, tighter nginx limits.
    #[test]
    fn nginx_auth_limits_stay_tighter_than_the_api_limit() {
        // Both are per minute: 30 r/m is 0.5 r/s, 120 r/m is 2 r/s.
        assert_eq!(nginx_number(&["limit_req_zone", "zone=auth:"], "rate="), 30);
        assert_eq!(nginx_number(&["limit_req ", "zone=auth "], "burst="), 10);
        assert_eq!(
            nginx_number(&["limit_req_zone", "zone=authsession:"], "rate="),
            120
        );
        assert_eq!(
            nginx_number(&["limit_req ", "zone=authsession "], "burst="),
            30
        );
        let conf = include_str!("../../../deploy/nginx.prod.conf");
        assert!(conf.contains("zone=auth:10m rate=30r/m;"));
        assert!(conf.contains("zone=authsession:10m rate=120r/m;"));
    }

    /// SECURITY: without the `e2e-bypass` feature (every release image), the
    /// environment can never select the e2e budget — not even E2E_AUTH_BYPASS=1.
    #[test]
    fn release_builds_ignore_the_bypass_env() {
        for env in [None, Some("1"), Some("0"), Some("true")] {
            assert_eq!(
                rate_limit_budget(false, env),
                PROD_RATE_LIMIT,
                "env={env:?}"
            );
        }
    }

    /// e2e builds stay on the production budget unless explicitly armed with
    /// exactly "1" — the same rule as the auth bypass.
    #[test]
    fn e2e_builds_need_the_bypass_armed() {
        for env in [None, Some("0"), Some("true"), Some("")] {
            assert_eq!(rate_limit_budget(true, env), PROD_RATE_LIMIT, "env={env:?}");
        }
        assert_eq!(rate_limit_budget(true, Some("1")), E2E_RATE_LIMIT);
    }

    /// The e2e budget must actually be looser, or the flake it fixes returns.
    /// Checked at compile time: a constant comparison can't fail at runtime,
    /// so a runtime `assert!` here was only ever a lint
    /// (`clippy::assertions_on_constants`).
    const _: () = {
        assert!(E2E_RATE_LIMIT.burst > PROD_RATE_LIMIT.burst);
        assert!(E2E_RATE_LIMIT.replenish_ms < PROD_RATE_LIMIT.replenish_ms);
    };
}
