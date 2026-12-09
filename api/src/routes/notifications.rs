//! `/notifications` (#433): the bell's list, worked out for the reader's own
//! day when it is read (`common::notification`).
//!
//! SECURITY: always the caller's own (`&claims.sub`, no admin bypass for
//! whose list it is). Each item comes from a read that already holds the
//! reader's rule of sight: the Calendar's tasks and events (nodes they own
//! or were given), their own People, their own tokens, their own Data
//! health. The admin alone is told of a late automatic backup. A write
//! marks only keys of the list as it is now. No token may call these
//! routes (`common::api_token::ROUTES` lists none). Nothing here is logged
//! with its words.

use axum::{
    Extension, Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
};
use common::{
    auth::AuthClaims,
    notification::{
        self, Dismiss, MarkRead, Notification, NotificationList, ReadersDay, plausible_today,
    },
    when::{Date, Timestamp},
};

use crate::{
    auth::permissions::{is_admin, subject_scope},
    error::ApiError,
    state::AppState,
};

/// Mounts under `/notifications`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list))
        .route("/read", post(mark_read))
        .route("/dismiss", post(dismiss))
        .route("/review-day", get(review_day).put(set_review_day))
}

fn check_today(today: Date) -> Result<(), ApiError> {
    if plausible_today(today, Timestamp::now()) {
        Ok(())
    } else {
        Err(ApiError::Validation(
            "today must be the reader's own day".to_string(),
        ))
    }
}

/// Every item of the caller's list for `today`, before their marks.
async fn current(
    state: &AppState,
    claims: &AuthClaims,
    today: Date,
) -> Result<Vec<Notification>, ApiError> {
    let me = claims.sub.as_str();
    let now = Timestamp::now();
    let mut items = Vec::new();

    let mut tasks = state
        .tasks
        .list_by_due_range(me, subject_scope(claims), today, today)
        .await?;
    // The names in their titles, as this reader is told them (#426).
    crate::routes::tasks::name_feed(state, claims, &mut tasks).await?;
    items.extend(
        tasks
            .iter()
            .filter_map(|t| notification::task_due(t, today)),
    );

    let events = state.events.list(me, today, today).await?;
    items.extend(
        events
            .events
            .iter()
            .filter_map(|e| notification::event(e, today)),
    );

    if is_admin(claims) {
        let newest = state
            .backup
            .list_all()
            .await?
            .into_iter()
            .filter(common::backup::BackupJob::is_automatic)
            .map(|b| b.created_at)
            .max();
        items.extend(notification::backup_overdue(newest, now, today));
    }

    let birthdays = state.people.birthdays(me, today, today).await?;
    items.extend(
        birthdays
            .iter()
            .filter_map(|b| notification::birthday(b, today)),
    );

    let tokens = state.api_tokens.list(me).await?;
    items.extend(
        tokens
            .iter()
            .filter_map(|t| notification::token_expiring(t, now)),
    );

    let findings: u64 = state
        .data_health
        .report_for(me)
        .await?
        .iter()
        .map(|r| r.count)
        .sum();
    items.extend(notification::data_health(findings, today));

    // The weekly review (#460, D6), on the caller's own review day.
    let weekday = state
        .notifications
        .review_settings(me)
        .await?
        .weekday()
        .unwrap_or(common::review::DEFAULT_WEEKDAY);
    items.extend(notification::weekly_review(today, weekday));

    Ok(items)
}

async fn answer(
    state: &AppState,
    claims: &AuthClaims,
    today: Date,
) -> Result<NotificationList, ApiError> {
    let items = current(state, claims, today).await?;
    let keys: Vec<String> = items.iter().map(|n| n.key.clone()).collect();
    let marks = state.notifications.marks(&claims.sub, &keys).await?;
    Ok(notification::assemble(items, &marks))
}

/// GET /notifications?today=YYYY-MM-DD: the caller's list for their day.
async fn list(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(day): Query<ReadersDay>,
) -> Result<Json<NotificationList>, ApiError> {
    check_today(day.today)?;
    Ok(Json(answer(&state, &claims, day.today).await?))
}

/// POST /notifications/read: marks the items named (all of the list when
/// none are) read, and answers the list.
async fn mark_read(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(body): Json<MarkRead>,
) -> Result<Json<NotificationList>, ApiError> {
    check_today(body.today)?;
    let items = current(&state, &claims, body.today).await?;
    let keys = notification::markable(&items, body.keys.as_deref());
    state.notifications.mark_read(&claims.sub, &keys).await?;
    Ok(Json(answer(&state, &claims, body.today).await?))
}

/// POST /notifications/dismiss: takes one item off the list. An item that
/// is not on it is the same 204: there is nothing to tell apart.
async fn dismiss(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(body): Json<Dismiss>,
) -> Result<StatusCode, ApiError> {
    check_today(body.today)?;
    let items = current(&state, &claims, body.today).await?;
    let wanted = [body.key];
    if let Some(key) = notification::markable(&items, Some(&wanted)).first() {
        state.notifications.dismiss(&claims.sub, key).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// GET /notifications/review-day: the caller's review day (1 Monday to 7
/// Sunday; Friday when they chose none).
async fn review_day(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<common::review::ReviewSettings>, ApiError> {
    Ok(Json(
        state.notifications.review_settings(&claims.sub).await?,
    ))
}

/// PUT /notifications/review-day: sets it, for the caller alone. A number
/// that is no day is a 422, decided from the request alone.
async fn set_review_day(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(body): Json<common::review::ReviewSettings>,
) -> Result<Json<common::review::ReviewSettings>, ApiError> {
    if body.weekday().is_none() {
        return Err(ApiError::Validation(
            "weekday must be 1 (Monday) to 7 (Sunday)".to_string(),
        ));
    }
    state
        .notifications
        .set_review_settings(&claims.sub, body)
        .await?;
    Ok(Json(body))
}
