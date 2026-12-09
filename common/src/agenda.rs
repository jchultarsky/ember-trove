//! The Agenda on My Day (readiness, slice 4; #453): the reader's events
//! for today and the next two working days, each one click from its
//! Project's prep sheet (#449).
//!
//! - **Every event**, not only calls (owner decision, 2026-12-09): a
//!   label rule would be one more thing to keep up. A call is an event
//!   Muse adds with `events:write`, labelled `call`; the label is shown.
//! - **Working days**: today plus the next two weekdays, so on a Friday
//!   Monday is in view. A weekend event inside the window still shows.
//! - The days are the reader's own (`local_today` in the page), as on
//!   the Calendar. The events come from the calendar's read, which holds
//!   its own rule of sight.

use time::Weekday;

use crate::event::ListedEvent;
use crate::node::NodeType;
use crate::ontology::{Capability, allows};
use crate::plan::day_words;
use crate::when::Date;

/// How many working days after today the Agenda looks ahead.
pub const AHEAD_WORKING_DAYS: usize = 2;

fn is_weekend(day: Date) -> bool {
    matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday)
}

/// The days the Agenda reads, both included: from `today` to the
/// [`AHEAD_WORKING_DAYS`]th working day after it.
#[must_use]
pub fn window(today: Date) -> (Date, Date) {
    let mut last = today;
    let mut counted = 0;
    while counted < AHEAD_WORKING_DAYS {
        let Some(next) = last.next_day() else { break };
        last = next;
        if !is_weekend(last) {
            counted += 1;
        }
    }
    (today, last)
}

/// One day of the Agenda.
#[derive(Debug, Clone)]
pub struct AgendaDay {
    pub day: Date,
    /// "Today", "Tomorrow", or "Mon 14".
    pub words: String,
    /// Events with no time first, then by time, then by title.
    pub events: Vec<ListedEvent>,
}

/// The reader's events in the window, by day. Days with nothing are left
/// out, so an empty Agenda is an empty list.
#[must_use]
pub fn agenda(events: &[ListedEvent], today: Date) -> Vec<AgendaDay> {
    let (from, to) = window(today);
    let mut listed: Vec<&ListedEvent> = events
        .iter()
        .filter(|e| e.event.on_day >= from && e.event.on_day <= to)
        .collect();
    listed.sort_by(|a, b| {
        let key = |e: &ListedEvent| (e.event.on_day, e.event.at_time.is_some(), e.event.at_time);
        key(a)
            .cmp(&key(b))
            .then_with(|| a.event.title.cmp(&b.event.title))
    });
    let mut days: Vec<AgendaDay> = Vec::new();
    for e in listed {
        match days.last_mut() {
            Some(d) if d.day == e.event.on_day => d.events.push(e.clone()),
            _ => days.push(AgendaDay {
                day: e.event.on_day,
                words: day_words(e.event.on_day, today),
                events: vec![e.clone()],
            }),
        }
    }
    days
}

/// Whether a row offers its node's prep sheet: the node is one that has
/// one (a Project, the prep page's own rule).
#[must_use]
pub fn offers_prep(event: &ListedEvent) -> bool {
    event
        .node_kind
        .as_ref()
        .is_some_and(|kind: &NodeType| allows(kind, Capability::Plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::id::{EventId, NodeId};
    use crate::when::{TimeOfDay, Timestamp, ymd};
    use uuid::Uuid;

    /// 2026-12-11 is a Friday.
    fn day(d: u32) -> Date {
        ymd(2026, 12, d).unwrap()
    }

    fn event(title: &str, on: Date, at: Option<(u32, u32)>, kind: Option<NodeType>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: kind.as_ref().map(|_| NodeId(Uuid::from_u128(1))),
                title: title.into(),
                on_day: on,
                at_time: at.and_then(|(h, m)| TimeOfDay::from_hms(h, m, 0)),
                label: Some("call".into()),
                body: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            node_title: None,
            node_kind: kind,
            may_edit: true,
            people: Vec::new(),
            debriefed: false,
            no_debrief_needed: false,
        }
    }

    #[test]
    fn the_window_is_today_and_two_working_days() {
        assert_eq!(day(9).weekday(), Weekday::Wednesday);
        assert_eq!(window(day(9)), (day(9), day(11)), "Wed to Fri");
        assert_eq!(window(day(10)), (day(10), day(14)), "Thu to Mon");
        assert_eq!(window(day(11)), (day(11), day(15)), "Fri to Tue");
        assert_eq!(window(day(12)), (day(12), day(15)), "Sat to Tue");
        assert_eq!(window(day(13)), (day(13), day(15)), "Sun to Tue");
    }

    #[test]
    fn the_agenda_is_by_day_untimed_first_then_by_time() {
        let today = day(11);
        let events = vec![
            event("yesterday", day(10), None, None),
            event("monday late", day(14), Some((16, 0)), None),
            event(
                "friday 14:00",
                today,
                Some((14, 0)),
                Some(NodeType::Project),
            ),
            event("saturday", day(12), None, None),
            event("friday all day", today, None, None),
            event("friday 09:30", today, Some((9, 30)), None),
            event("wednesday", day(16), None, None),
            event("monday early", day(14), Some((8, 0)), None),
        ];
        let said: Vec<(String, Vec<String>)> = agenda(&events, today)
            .into_iter()
            .map(|d| {
                (
                    d.words,
                    d.events.into_iter().map(|e| e.event.title).collect(),
                )
            })
            .collect();
        let s = |x: &str| x.to_string();
        assert_eq!(
            said,
            [
                (
                    s("Today"),
                    vec![s("friday all day"), s("friday 09:30"), s("friday 14:00")]
                ),
                (s("Tomorrow"), vec![s("saturday")]),
                (s("Mon 14"), vec![s("monday early"), s("monday late")]),
            ]
        );
        assert!(agenda(&[], today).is_empty());
    }

    #[test]
    fn only_a_project_offers_its_prep_sheet() {
        assert!(offers_prep(&event(
            "p",
            day(11),
            None,
            Some(NodeType::Project)
        )));
        assert!(!offers_prep(&event(
            "a",
            day(11),
            None,
            Some(NodeType::Area)
        )));
        assert!(!offers_prep(&event("private", day(11), None, None)));
    }
}
