//! Who a Waiting task is waiting on, and since when (readiness, slice 2;
//! #455; migration 078).
//!
//! - A Waiting task is "they owe us" (owner decision, 2026-12-09: reuse
//!   tasks). Its party is a person or a company **of the setter's own**,
//!   and its day is stamped when the task becomes Waiting, in the reader's
//!   own calendar, and can be corrected ([`refusal`] keeps it sane).
//! - **Told by the mentions rule** (S9): a party's name goes to its owner,
//!   and to another reader of the task only while the party's owner can
//!   still open the task's node. Anyone else is told [`WaitingParty::Someone`]
//!   and no id. Only the owner is told the id (a link to the page).
//! - Never on [`crate::task::Task`]: a write's answer and a backup have no
//!   reader. It rides on `ListedTask` and `MyDayTask`, per reader.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{CompanyId, PersonId, TaskId};
use crate::when::Date;

/// The oldest a "since" day may be: about ten years. A typo of a year
/// (`2015` for `2025`) is refused, not stored.
pub const OLDEST_DAYS: i64 = 3653;

/// The words of a refused "since".
pub const SINCE_IN_THE_FUTURE: &str = "The day it has been waiting since can't be after today.";
pub const SINCE_TOO_OLD: &str = "The day it has been waiting since is more than ten years ago.";
/// A party set on a task that is not Waiting.
pub const NOT_WAITING: &str = "Only a Waiting task is waiting on someone.";

/// Who a task is waiting on, as one reader is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WaitingParty {
    /// `id` only for the person's owner.
    Person {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<PersonId>,
        name: String,
    },
    /// `id` only for the company's owner.
    Company {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<CompanyId>,
        name: String,
    },
    /// Someone this reader is not told of.
    Someone,
}

impl WaitingParty {
    /// The name this reader is told, if any.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            WaitingParty::Person { name, .. } | WaitingParty::Company { name, .. } => Some(name),
            WaitingParty::Someone => None,
        }
    }

    /// The party's page, for its owner only.
    #[must_use]
    pub fn link(&self) -> Option<String> {
        match self {
            WaitingParty::Person { id: Some(id), .. } => Some(format!("/people/{id}")),
            WaitingParty::Company { id: Some(id), .. } => Some(format!("/companies/{id}")),
            _ => None,
        }
    }
}

/// A Waiting task's party and day, for one reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Waiting {
    pub since: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<WaitingParty>,
}

/// A party named in a write: one of the caller's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartyRef {
    Person(PersonId),
    Company(CompanyId),
}

/// `PUT /tasks/{id}/waiting`: the whole of it. `on: null` clears the
/// party and keeps the day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WaitingInput {
    #[serde(default)]
    pub on: Option<PartyRef>,
    pub since: Date,
    /// The caller's own today: "since" is a day of their calendar.
    pub today: Date,
}

/// Why a write is refused, from the request alone.
#[must_use]
pub fn refusal(input: &WaitingInput) -> Option<&'static str> {
    let back = (input.today - input.since).whole_days();
    if back < 0 {
        Some(SINCE_IN_THE_FUTURE)
    } else if back > OLDEST_DAYS {
        Some(SINCE_TOO_OLD)
    } else {
        None
    }
}

/// How many of the reader's days it has waited (never below 0).
#[must_use]
pub fn days_waiting(since: Date, today: Date) -> i64 {
    (today - since).whole_days().max(0)
}

/// How long, in words: "since today", "1 day", "12 days".
#[must_use]
pub fn age_words(since: Date, today: Date) -> String {
    match days_waiting(since, today) {
        0 => "since today".into(),
        1 => "1 day".into(),
        n => format!("{n} days"),
    }
}

/// A row's words: "Waiting on Ada · 12 days", "Waiting on someone · 3
/// days", "Waiting · since today".
#[must_use]
pub fn row_words(w: &Waiting, today: Date) -> String {
    let age = age_words(w.since, today);
    match &w.on {
        Some(p) => format!("Waiting on {} · {age}", p.name().unwrap_or("someone")),
        None => format!("Waiting · {age}"),
    }
}

/// One row of an archive (backup format 26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WaitingRecord {
    pub task_id: TaskId,
    pub since: Date,
    #[serde(default)]
    pub owner_id: Option<String>,
    #[serde(default)]
    pub person_id: Option<PersonId>,
    #[serde(default)]
    pub company_id: Option<CompanyId>,
}

/// What a restore may write of `records`, against what the database
/// holds after it: a row only for a restored Waiting task, once; a party
/// only when it exists **and** is of the row's own account (and only one
/// of the two). Anything else keeps the day and drops the party: an
/// archive is a file someone can edit.
#[must_use]
pub fn restorable(
    records: &[WaitingRecord],
    waiting_tasks: &std::collections::HashSet<TaskId>,
    people: &std::collections::HashMap<PersonId, String>,
    companies: &std::collections::HashMap<CompanyId, String>,
) -> Vec<WaitingRecord> {
    let mut seen = std::collections::HashSet::new();
    records
        .iter()
        .filter(|r| waiting_tasks.contains(&r.task_id) && seen.insert(r.task_id))
        .map(|r| {
            let owner = r.owner_id.as_deref();
            let ours = |held: Option<&String>| held.is_some_and(|o| Some(o.as_str()) == owner);
            let (person, company) = match (r.person_id, r.company_id) {
                (Some(p), None) if ours(people.get(&p)) => (Some(p), None),
                (None, Some(c)) if ours(companies.get(&c)) => (None, Some(c)),
                _ => (None, None),
            };
            let has_party = person.is_some() || company.is_some();
            WaitingRecord {
                task_id: r.task_id,
                since: r.since,
                owner_id: if has_party { r.owner_id.clone() } else { None },
                person_id: person,
                company_id: company,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::ymd;
    use std::collections::{HashMap, HashSet};
    use uuid::Uuid;

    fn day(d: u32) -> Date {
        ymd(2026, 12, d).unwrap()
    }

    #[test]
    fn a_since_is_refused_in_the_future_or_ten_years_back() {
        let input = |since| WaitingInput {
            on: None,
            since,
            today: day(9),
        };
        assert_eq!(refusal(&input(day(9))), None);
        assert_eq!(refusal(&input(day(1))), None);
        assert_eq!(refusal(&input(day(10))), Some(SINCE_IN_THE_FUTURE));
        assert_eq!(
            refusal(&input(ymd(2015, 12, 1).unwrap())),
            Some(SINCE_TOO_OLD)
        );
    }

    #[test]
    fn a_rows_words_name_the_party_its_reader_is_told() {
        let ada = Some(WaitingParty::Person {
            id: None,
            name: "Ada".into(),
        });
        let w = |on| Waiting { since: day(1), on };
        assert_eq!(row_words(&w(ada), day(13)), "Waiting on Ada · 12 days");
        assert_eq!(
            row_words(&w(Some(WaitingParty::Someone)), day(2)),
            "Waiting on someone · 1 day"
        );
        assert_eq!(row_words(&w(None), day(1)), "Waiting · since today");
        // A day after the reader's today (another zone) is not negative.
        assert_eq!(age_words(day(5), day(4)), "since today");
    }

    #[test]
    fn only_the_owner_is_given_the_link() {
        let id = PersonId(Uuid::from_u128(7));
        assert_eq!(
            WaitingParty::Person {
                id: Some(id),
                name: "Ada".into()
            }
            .link(),
            Some(format!("/people/{id}"))
        );
        assert_eq!(
            WaitingParty::Person {
                id: None,
                name: "Ada".into()
            }
            .link(),
            None
        );
        assert_eq!(WaitingParty::Someone.link(), None);
        assert_eq!(WaitingParty::Someone.name(), None);
    }

    #[test]
    fn the_wire_shapes_are_stable() {
        let on = serde_json::to_value(WaitingParty::Company {
            id: None,
            name: "Acme".into(),
        })
        .unwrap();
        assert_eq!(on, serde_json::json!({"kind": "company", "name": "Acme"}));
        assert_eq!(
            serde_json::to_value(WaitingParty::Someone).unwrap(),
            serde_json::json!({"kind": "someone"})
        );
        let input: WaitingInput = serde_json::from_value(serde_json::json!({
            "on": {"person": Uuid::from_u128(1)}, "since": "2026-12-01", "today": "2026-12-09"
        }))
        .unwrap();
        assert_eq!(
            input.on,
            Some(PartyRef::Person(PersonId(Uuid::from_u128(1))))
        );
    }

    #[test]
    fn an_older_tabs_today_is_read_past_whatever_it_holds() {
        use crate::task::UpdateTaskRequest;
        let read =
            |v: serde_json::Value| -> UpdateTaskRequest { serde_json::from_value(v).unwrap() };
        assert_eq!(
            read(serde_json::json!({"today": "2026-12-09"})).today,
            Some(day(9))
        );
        assert_eq!(read(serde_json::json!({"today": "x"})).today, None);
        assert_eq!(read(serde_json::json!({"today": 7})).today, None);
        assert_eq!(read(serde_json::json!({})).today, None);
    }

    #[test]
    fn a_restore_keeps_a_party_only_of_the_rows_own_account() {
        let t = |n| TaskId(Uuid::from_u128(n));
        let p = PersonId(Uuid::from_u128(10));
        let c = CompanyId(Uuid::from_u128(20));
        let people = HashMap::from([(p, "ann".to_string())]);
        let companies = HashMap::from([(c, "bob".to_string())]);
        let waiting: HashSet<TaskId> = [t(1), t(2), t(3), t(4)].into();
        let rec = |task, owner: Option<&str>, person, company| WaitingRecord {
            task_id: task,
            since: day(1),
            owner_id: owner.map(str::to_string),
            person_id: person,
            company_id: company,
        };
        let got = restorable(
            &[
                rec(t(1), Some("ann"), Some(p), None),
                rec(t(2), Some("ann"), None, Some(c)), // bob's company under ann
                rec(t(3), Some("ann"), Some(p), Some(c)), // both
                rec(t(4), None, None, None),
                rec(t(4), Some("ann"), Some(p), None), // the same task again
                rec(t(5), Some("ann"), Some(p), None), // not a restored waiting task
            ],
            &waiting,
            &people,
            &companies,
        );
        assert_eq!(
            got,
            [
                rec(t(1), Some("ann"), Some(p), None),
                rec(t(2), None, None, None),
                rec(t(3), None, None, None),
                rec(t(4), None, None, None),
            ]
        );
    }
}
