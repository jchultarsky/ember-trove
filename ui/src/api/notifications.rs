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
