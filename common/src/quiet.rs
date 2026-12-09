//! Projects that have gone quiet (#443, readiness slice 1).
//!
//! A project of the reader's own that is still active, and that nobody has
//! touched for [`QUIET_AFTER_DAYS`], is offered for review on the
//! dashboard: park it (with a handover note in its Brief) or keep it
//! active. "Keep active" hides it until it has been quiet for another
//! [`QUIET_AFTER_DAYS`] after the keep.
//!
//! This module is the one rule. The repo reads the dates and this decides;
//! there is no SQL twin.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::NodeId;
use crate::when::{Duration, Timestamp};

/// How long a project must go untouched before it is offered for review
/// (owner decision of 2026-12-08: 60 days).
pub const QUIET_AFTER_DAYS: i64 = 60;

/// The dates that count as touching a project. Anyone's work counts: a
/// co-editor's note is a sign of life too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touches {
    /// The node's own last write (`nodes.updated_at`: title, body, state).
    pub node: Timestamp,
    /// The newest note written or edited on it, not in the trash.
    pub note: Option<Timestamp>,
    /// The newest change to one of its tasks, not in the trash.
    pub task: Option<Timestamp>,
    /// When its Brief was last saved.
    pub brief: Option<Timestamp>,
    /// The newest change to one of its events.
    pub event: Option<Timestamp>,
}

impl Touches {
    /// The latest of them all.
    #[must_use]
    pub fn last(&self) -> Timestamp {
        [self.note, self.task, self.brief, self.event]
            .into_iter()
            .flatten()
            .fold(self.node, Timestamp::max)
    }
}

/// Whether a project last touched at `last_touch`, and kept active by its
/// owner at `kept_at` (if ever), is offered for review at `now`.
#[must_use]
pub fn is_quiet(last_touch: Timestamp, kept_at: Option<Timestamp>, now: Timestamp) -> bool {
    let since = kept_at.map_or(last_touch, |kept| kept.max(last_touch));
    now - since >= Duration::days(QUIET_AFTER_DAYS)
}

/// One project in the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct QuietProject {
    pub node_id: NodeId,
    pub title: String,
    /// [`Touches::last`].
    pub last_touch: Timestamp,
    /// When its Brief was last saved; `None` when it has none.
    #[serde(default)]
    pub brief_updated_at: Option<Timestamp>,
}

/// The review: the reader's own quiet projects, the longest quiet first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct QuietReview {
    pub projects: Vec<QuietProject>,
    /// [`QUIET_AFTER_DAYS`], so the page says the same number.
    pub after_days: i64,
}

/// A candidate as the repo reads it: one of the reader's own active
/// projects with its dates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub node_id: NodeId,
    pub title: String,
    pub touches: Touches,
    pub kept_at: Option<Timestamp>,
}

/// The review of `candidates` at `now`: the quiet ones, the longest quiet
/// first (then by title, so the order is stable).
#[must_use]
pub fn review(candidates: Vec<Candidate>, now: Timestamp) -> QuietReview {
    let mut projects: Vec<QuietProject> = candidates
        .into_iter()
        .filter_map(|c| {
            let last_touch = c.touches.last();
            is_quiet(last_touch, c.kept_at, now).then_some(QuietProject {
                node_id: c.node_id,
                title: c.title,
                last_touch,
                brief_updated_at: c.touches.brief,
            })
        })
        .collect();
    projects.sort_by(|a, b| {
        a.last_touch
            .cmp(&b.last_touch)
            .then_with(|| a.title.cmp(&b.title))
    });
    QuietReview {
        projects,
        after_days: QUIET_AFTER_DAYS,
    }
}

/// The dashboard's one line, or `None` when there is nothing to review.
#[must_use]
pub fn notice(count: usize, after_days: i64) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!(
            "1 active project has been quiet for {after_days} days."
        )),
        n => Some(format!(
            "{n} active projects have been quiet for {after_days} days."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn day(n: i64) -> Timestamp {
        Timestamp::from_unix_seconds(1_800_000_000 + n * 86_400).expect("a valid instant")
    }

    fn only_node(at: Timestamp) -> Touches {
        Touches {
            node: at,
            note: None,
            task: None,
            brief: None,
            event: None,
        }
    }

    #[test]
    fn every_kind_of_touch_counts() {
        let base = only_node(day(0));
        assert_eq!(base.last(), day(0));
        for touched in [
            Touches {
                note: Some(day(5)),
                ..base
            },
            Touches {
                task: Some(day(5)),
                ..base
            },
            Touches {
                brief: Some(day(5)),
                ..base
            },
            Touches {
                event: Some(day(5)),
                ..base
            },
            Touches {
                node: day(5),
                ..base
            },
        ] {
            assert_eq!(touched.last(), day(5), "{touched:?}");
        }
        // An older date never moves it back.
        let older = Touches {
            node: day(10),
            note: Some(day(3)),
            ..base
        };
        assert_eq!(older.last(), day(10));
    }

    #[test]
    fn quiet_is_the_threshold_and_not_a_day_less() {
        assert!(!is_quiet(day(0), None, day(QUIET_AFTER_DAYS - 1)));
        assert!(is_quiet(day(0), None, day(QUIET_AFTER_DAYS)));
        assert!(is_quiet(day(0), None, day(QUIET_AFTER_DAYS + 100)));
    }

    #[test]
    fn a_kept_project_comes_back_after_another_period() {
        let kept = day(QUIET_AFTER_DAYS + 10);
        let now = day(QUIET_AFTER_DAYS + 20);
        assert!(
            !is_quiet(day(0), Some(kept), now),
            "kept, and not yet again"
        );
        assert!(is_quiet(
            day(0),
            Some(kept),
            day(QUIET_AFTER_DAYS + 10 + QUIET_AFTER_DAYS)
        ));
        // A keep older than the last touch changes nothing.
        assert!(!is_quiet(
            day(50),
            Some(day(0)),
            day(50 + QUIET_AFTER_DAYS - 1)
        ));
        assert!(is_quiet(day(50), Some(day(0)), day(50 + QUIET_AFTER_DAYS)));
    }

    #[test]
    fn the_review_lists_the_quiet_ones_longest_quiet_first() {
        let id = || NodeId(Uuid::new_v4());
        let now = day(200);
        let candidate = |title: &str, at: i64, kept: Option<i64>| Candidate {
            node_id: id(),
            title: title.into(),
            touches: Touches {
                brief: Some(day(at)),
                ..only_node(day(at))
            },
            kept_at: kept.map(day),
        };
        let review = review(
            vec![
                candidate("busy", 190, None),
                candidate("b quiet", 20, None),
                candidate("a quiet", 20, None),
                candidate("oldest", 1, None),
                candidate("kept", 1, Some(180)),
            ],
            now,
        );
        let titles: Vec<&str> = review.projects.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["oldest", "a quiet", "b quiet"]);
        assert_eq!(review.after_days, QUIET_AFTER_DAYS);
        assert_eq!(review.projects[0].brief_updated_at, Some(day(1)));
    }

    #[test]
    fn the_notice_counts_and_is_absent_when_nothing_is_quiet() {
        assert_eq!(notice(0, 60), None);
        assert_eq!(
            notice(1, 60).as_deref(),
            Some("1 active project has been quiet for 60 days.")
        );
        assert_eq!(
            notice(32, 60).as_deref(),
            Some("32 active projects have been quiet for 60 days.")
        );
    }
}
