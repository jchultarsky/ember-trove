//! A person's birthday, and the days it falls on (S11b, #383; ONTOLOGY
//! §11: "People's birthdays are computed from the Person record and shown
//! yearly — never stored as Events").
//!
//! Owner decision, 2026-11-30: a birthday is **a month and a day, with the
//! year when it is known**. There is no time zone in it and no timestamp is
//! ever made of it. An age is said only when there is a year.
//!
//! SECURITY: a birthday is personal data about someone who is not a user.
//! It is its owner's alone, like the rest of a [`crate::person::Person`]:
//! it never rides on what a sharee is told of a member
//! ([`crate::person::MembershipView::redacted`]), and a message about one
//! names the field, never the value.

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::PersonId;

/// The earliest and the latest year a birthday may carry. The database's
/// CHECK is the same pair (migration 064).
pub const MIN_YEAR: i32 = 1800;
pub const MAX_YEAR: i32 = 2200;

/// A year that has a 29 February, to check a day against its month when no
/// year is given.
const A_LEAP_YEAR: i32 = 2000;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A month and a day, and the year when it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
pub struct Birthday {
    /// 1 to 12.
    pub month: u32,
    /// 1 to the last day of the month; 29 February only without a year or
    /// in a year that has one.
    pub day: u32,
    #[serde(default)]
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BirthdayError {
    /// No such day in that month (or in that year's February).
    NotADay,
    /// The year is outside [`MIN_YEAR`]..=[`MAX_YEAR`].
    YearOutOfRange,
    /// A form holds part of one: a day without a month, a year alone.
    Incomplete,
}

impl std::fmt::Display for BirthdayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Names no value: the message reaches a log.
        match self {
            Self::NotADay => write!(f, "the birthday is not a day of that month"),
            Self::YearOutOfRange => write!(
                f,
                "the birthday's year must be between {MIN_YEAR} and {MAX_YEAR}"
            ),
            Self::Incomplete => write!(f, "a birthday needs a month and a day"),
        }
    }
}

impl Birthday {
    /// This birthday, if it is a real day.
    pub fn checked(self) -> Result<Self, BirthdayError> {
        if let Some(year) = self.year
            && !(MIN_YEAR..=MAX_YEAR).contains(&year)
        {
            return Err(BirthdayError::YearOutOfRange);
        }
        NaiveDate::from_ymd_opt(self.year.unwrap_or(A_LEAP_YEAR), self.month, self.day)
            .map(|_| self)
            .ok_or(BirthdayError::NotADay)
    }

    /// The day it falls on in `year`. A 29 February falls on the 28th in a
    /// year that has none (developer's choice, #383). `None` for a year
    /// before the person was born, or a birthday that is not a day.
    #[must_use]
    pub fn in_year(self, year: i32) -> Option<NaiveDate> {
        if self.year.is_some_and(|born| year < born) {
            return None;
        }
        NaiveDate::from_ymd_opt(year, self.month, self.day).or_else(|| {
            (self.month == 2 && self.day == 29)
                .then(|| NaiveDate::from_ymd_opt(year, 2, 28))
                .flatten()
        })
    }

    /// How old the person turns in `year`: only with a known year, and
    /// never for the year they were born in.
    #[must_use]
    pub fn age_in(self, year: i32) -> Option<u32> {
        let born = self.year?;
        year.checked_sub(born)
            .and_then(|age| u32::try_from(age).ok())
            .filter(|age| *age > 0)
    }

    /// Each day it falls on between two days, both included, in order.
    #[must_use]
    pub fn falls_in(self, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        (from.year()..=to.year())
            .filter_map(|year| self.in_year(year))
            .filter(|day| (from..=to).contains(day))
            .collect()
    }

    /// As a person's card says it: "14 March", or "14 March 1980".
    #[must_use]
    pub fn words(self) -> String {
        let month = month_name(self.month).unwrap_or("?");
        match self.year {
            Some(year) => format!("{} {month} {year}", self.day),
            None => format!("{} {month}", self.day),
        }
    }

    /// Whether two birthdays can be one person's: the same month and day,
    /// and years that don't disagree (one unknown, or both the same).
    #[must_use]
    pub fn agrees_with(self, other: Birthday) -> bool {
        self.month == other.month
            && self.day == other.day
            && match (self.year, other.year) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
    }
}

/// The birthday a form's three boxes hold: none when all are blank, and a
/// refusal for half of one. The month is its number, as a `<select>` has
/// it.
pub fn from_fields(month: &str, day: &str, year: &str) -> Result<Option<Birthday>, BirthdayError> {
    let (month, day, year) = (month.trim(), day.trim(), year.trim());
    if month.is_empty() && day.is_empty() && year.is_empty() {
        return Ok(None);
    }
    if month.is_empty() || day.is_empty() {
        return Err(BirthdayError::Incomplete);
    }
    let number = |text: &str| text.parse::<u32>().map_err(|_| BirthdayError::NotADay);
    let year = match year {
        "" => None,
        typed => Some(
            typed
                .parse::<i32>()
                .map_err(|_| BirthdayError::YearOutOfRange)?,
        ),
    };
    Birthday {
        month: number(month)?,
        day: number(day)?,
        year,
    }
    .checked()
    .map(Some)
}

/// The name of a month by its number, for a form's choices.
#[must_use]
pub fn month_name(month: u32) -> Option<&'static str> {
    usize::try_from(month)
        .ok()
        .and_then(|m| m.checked_sub(1))
        .and_then(|m| MONTHS.get(m))
        .copied()
}

/// One of the owner's People and a day their birthday falls on. What
/// `GET /people/birthdays` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BirthdayOn {
    pub person_id: PersonId,
    pub display_name: String,
    pub on_day: NaiveDate,
    /// How old they turn that day, when the year is known.
    #[serde(default)]
    pub age: Option<u32>,
}

impl BirthdayOn {
    /// The line a calendar shows: "Ada Lovelace", or "Ada Lovelace turns 40".
    #[must_use]
    pub fn words(&self) -> String {
        match self.age {
            Some(age) => format!("{} turns {age}", self.display_name),
            None => self.display_name.clone(),
        }
    }
}

/// The birthdays that fall between two days, both included: by day, then
/// by name, then by id (so two people of one name keep their order).
#[must_use]
pub fn in_window<'a>(
    people: impl IntoIterator<Item = (PersonId, &'a str, Birthday)>,
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<BirthdayOn> {
    let mut found: Vec<BirthdayOn> = people
        .into_iter()
        .flat_map(|(person_id, name, birthday)| {
            birthday
                .falls_in(from, to)
                .into_iter()
                .map(move |on_day| BirthdayOn {
                    person_id,
                    display_name: name.to_string(),
                    on_day,
                    age: birthday.age_in(on_day.year()),
                })
        })
        .collect();
    found.sort_by(|a, b| {
        (a.on_day, a.display_name.to_lowercase(), a.person_id.0).cmp(&(
            b.on_day,
            b.display_name.to_lowercase(),
            b.person_id.0,
        ))
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn b(month: u32, day: u32, year: Option<i32>) -> Birthday {
        Birthday { month, day, year }
    }

    #[test]
    fn a_birthday_is_a_real_day_of_its_month() {
        assert!(b(3, 14, None).checked().is_ok());
        assert!(b(12, 31, Some(1980)).checked().is_ok());
        for bad in [b(0, 1, None), b(13, 1, None), b(4, 31, None), b(1, 0, None)] {
            assert_eq!(bad.checked(), Err(BirthdayError::NotADay), "{bad:?}");
        }
    }

    #[test]
    fn the_29th_of_february_needs_no_year_or_a_year_that_has_one() {
        assert!(b(2, 29, None).checked().is_ok());
        assert!(b(2, 29, Some(1996)).checked().is_ok());
        assert_eq!(b(2, 29, Some(1997)).checked(), Err(BirthdayError::NotADay));
        // 1900 had none: divisible by 100 and not by 400.
        assert_eq!(b(2, 29, Some(1900)).checked(), Err(BirthdayError::NotADay));
        assert_eq!(b(2, 30, None).checked(), Err(BirthdayError::NotADay));
    }

    #[test]
    fn a_year_is_within_the_range_the_database_keeps() {
        assert!(b(1, 1, Some(MIN_YEAR)).checked().is_ok());
        assert!(b(1, 1, Some(MAX_YEAR)).checked().is_ok());
        for year in [MIN_YEAR - 1, MAX_YEAR + 1, 0, -44, i32::MAX, i32::MIN] {
            assert_eq!(
                b(1, 1, Some(year)).checked(),
                Err(BirthdayError::YearOutOfRange)
            );
        }
    }

    #[test]
    fn a_refusal_names_no_value() {
        for e in [
            BirthdayError::NotADay,
            BirthdayError::YearOutOfRange,
            BirthdayError::Incomplete,
        ] {
            let said = e.to_string();
            assert!(!said.contains("29") && !said.contains("1997"), "{said}");
        }
    }

    #[test]
    fn it_falls_on_its_day_every_year() {
        assert_eq!(b(3, 14, None).in_year(2026), Some(day(2026, 3, 14)));
        assert_eq!(b(3, 14, Some(1980)).in_year(2027), Some(day(2027, 3, 14)));
    }

    #[test]
    fn the_29th_of_february_falls_on_the_28th_in_a_year_without_one() {
        let leapling = b(2, 29, Some(1996));
        assert_eq!(leapling.in_year(2028), Some(day(2028, 2, 29)));
        assert_eq!(leapling.in_year(2027), Some(day(2027, 2, 28)));
        assert_eq!(leapling.in_year(2100), Some(day(2100, 2, 28)));
        // Only that day moves: a day that never exists falls nowhere.
        assert_eq!(b(2, 30, None).in_year(2027), None);
        assert_eq!(b(4, 31, None).in_year(2027), None);
    }

    #[test]
    fn nobody_has_a_birthday_before_they_were_born() {
        let born = b(6, 1, Some(2025));
        assert_eq!(born.in_year(2024), None);
        assert_eq!(born.in_year(2025), Some(day(2025, 6, 1)));
        assert!(born.falls_in(day(2020, 1, 1), day(2024, 12, 31)).is_empty());
    }

    #[test]
    fn an_age_is_said_only_with_a_year_and_never_for_the_year_of_birth() {
        assert_eq!(b(3, 14, None).age_in(2026), None);
        assert_eq!(b(3, 14, Some(1986)).age_in(2026), Some(40));
        assert_eq!(b(3, 14, Some(2026)).age_in(2026), None);
        assert_eq!(b(3, 14, Some(2030)).age_in(2026), None);
        // No overflow on years no check let through.
        assert_eq!(b(3, 14, Some(i32::MIN)).age_in(i32::MAX), None);
    }

    #[test]
    fn a_window_holds_each_day_it_falls_on_and_both_ends() {
        let ada = b(12, 10, None);
        assert_eq!(
            ada.falls_in(day(2026, 12, 10), day(2026, 12, 10)),
            vec![day(2026, 12, 10)]
        );
        assert!(ada.falls_in(day(2026, 12, 11), day(2027, 12, 9)).is_empty());
        // Across a year end, and more than one year.
        assert_eq!(
            b(1, 2, None).falls_in(day(2026, 12, 1), day(2028, 1, 31)),
            vec![day(2027, 1, 2), day(2028, 1, 2)]
        );
        // The ends the wrong way round hold nothing.
        assert!(ada.falls_in(day(2027, 1, 1), day(2026, 1, 1)).is_empty());
    }

    #[test]
    fn a_leaplings_day_is_found_in_a_window_that_holds_only_the_28th() {
        assert_eq!(
            b(2, 29, None).falls_in(day(2027, 2, 28), day(2027, 2, 28)),
            vec![day(2027, 2, 28)]
        );
        // And not twice in a leap year.
        assert_eq!(
            b(2, 29, None).falls_in(day(2028, 2, 1), day(2028, 3, 1)),
            vec![day(2028, 2, 29)]
        );
    }

    #[test]
    fn a_card_says_the_day_and_the_year_when_known() {
        assert_eq!(b(3, 14, None).words(), "14 March");
        assert_eq!(b(12, 1, Some(1815)).words(), "1 December 1815");
        // A month no check let through is not a panic.
        assert_eq!(b(0, 1, None).words(), "1 ?");
        assert_eq!(b(13, 1, None).words(), "1 ?");
    }

    #[test]
    fn two_birthdays_agree_unless_the_day_or_two_known_years_differ() {
        assert!(b(3, 14, None).agrees_with(b(3, 14, Some(1980))));
        assert!(b(3, 14, Some(1980)).agrees_with(b(3, 14, Some(1980))));
        assert!(!b(3, 14, Some(1980)).agrees_with(b(3, 14, Some(1981))));
        assert!(!b(3, 14, None).agrees_with(b(3, 15, None)));
        assert!(!b(3, 14, None).agrees_with(b(4, 14, None)));
    }

    #[test]
    fn a_forms_three_boxes_are_a_birthday_none_or_a_refusal() {
        assert_eq!(from_fields("", " ", ""), Ok(None));
        assert_eq!(from_fields("3", " 14 ", ""), Ok(Some(b(3, 14, None))));
        assert_eq!(
            from_fields("12", "10", "1815"),
            Ok(Some(b(12, 10, Some(1815))))
        );
        // Half of one is said, not dropped.
        for (m, d, y) in [
            ("3", "", ""),
            ("", "14", ""),
            ("", "", "1980"),
            ("3", "", "1980"),
        ] {
            assert_eq!(
                from_fields(m, d, y),
                Err(BirthdayError::Incomplete),
                "{m}/{d}/{y}"
            );
        }
        assert_eq!(from_fields("2", "30", ""), Err(BirthdayError::NotADay));
        assert_eq!(from_fields("3", "x", ""), Err(BirthdayError::NotADay));
        assert_eq!(from_fields("3", "-1", ""), Err(BirthdayError::NotADay));
        assert_eq!(
            from_fields("3", "14", "soon"),
            Err(BirthdayError::YearOutOfRange)
        );
        assert_eq!(
            from_fields("3", "14", "1066"),
            Err(BirthdayError::YearOutOfRange)
        );
        assert_eq!(from_fields("2", "29", "1997"), Err(BirthdayError::NotADay));
    }

    #[test]
    fn every_month_has_a_name_and_nothing_else_does() {
        assert_eq!(month_name(1), Some("January"));
        assert_eq!(month_name(12), Some("December"));
        assert_eq!((month_name(0), month_name(13)), (None, None));
    }

    #[test]
    fn the_windows_birthdays_come_by_day_then_by_name() {
        let id = |n: u128| PersonId(Uuid::from_u128(n));
        let people = [
            (id(1), "Zed", b(12, 10, Some(1986))),
            (id(2), "ada", b(12, 10, None)),
            (id(3), "Bob", b(12, 2, Some(2026))),
            (id(4), "Nobody here", b(6, 1, None)),
        ];
        let found = in_window(
            people.iter().map(|(i, n, d)| (*i, *n, *d)),
            day(2026, 12, 1),
            day(2026, 12, 31),
        );
        let said: Vec<String> = found.iter().map(BirthdayOn::words).collect();
        assert_eq!(said, ["Bob", "ada", "Zed turns 40"]);
        assert_eq!(found[0].on_day, day(2026, 12, 2));
        assert_eq!(found[2].age, Some(40));
    }
}
