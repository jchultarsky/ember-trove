//! `/notifications` (#433): the bell's list, for the reader's own day.

use common::{
    notification::{Dismiss, MarkRead, NotificationList},
    when::Date,
};

use super::{get_json, post_empty, post_json};
use crate::error::UiError;

/// The caller's list for `today` (the browser's own day).
pub async fn fetch_notifications(today: Date) -> Result<NotificationList, UiError> {
    get_json(&format!("/notifications?today={today}")).await
}

/// Marks the items named read, or every item of the list for `None`.
pub async fn mark_notifications_read(
    today: Date,
    keys: Option<Vec<String>>,
) -> Result<NotificationList, UiError> {
    post_json("/notifications/read", &MarkRead { today, keys }).await
}

/// Takes one item off the list.
pub async fn dismiss_notification(today: Date, key: String) -> Result<(), UiError> {
    post_empty("/notifications/dismiss", &Dismiss { today, key }).await
}

/// The caller's review day (#460, D6).
pub async fn fetch_review_day() -> Result<common::review::ReviewSettings, UiError> {
    get_json("/notifications/review-day").await
}

/// Sets the caller's review day (1 Monday to 7 Sunday).
pub async fn set_review_day(weekday: u8) -> Result<common::review::ReviewSettings, UiError> {
    super::put_json(
        "/notifications/review-day",
        &common::review::ReviewSettings { weekday },
    )
    .await
}
