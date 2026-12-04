//! Dates and times, on the `time` crate (2026-12-04).
//!
//! The workspace used `chrono` until RUSTSEC-2026-0543 marked it
//! unmaintained. `time` is what sqlx 0.8 supports besides it (`jiff` comes
//! with sqlx 0.9). Its default text forms differ from chrono's, and those
//! forms are a contract: the API's JSON, every backup archive, the
//! `expected_updated_at` a page sends back, and the fingerprints a draft
//! is checked against. So the two types whose text differs are ours:
//!
//! - [`Timestamp`]: an instant, always UTC, written exactly as chrono wrote
//!   a `DateTime<Utc>` (RFC 3339, `Z`, the fraction in 0, 3, 6 or 9
//!   digits), and read from any RFC 3339 offset.
//! - [`TimeOfDay`]: a wall-clock time, written as chrono wrote a
//!   `NaiveTime` (`14:30:00`, a fraction only when there is one), and
//!   read from `HH:MM` too, as a time input sends it.
//!
//! A calendar day is `time::Date` itself: its human-readable form is
//! chrono's (`2026-12-03`). `the_text_is_chronos` pins all three.

use std::fmt;
use std::ops::{Add, AddAssign, Sub, SubAssign};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

pub use time::{Date, Duration, Month, Time, Weekday};

/// An instant, always held in UTC. See the module's notes on its text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    /// 1970-01-01T00:00:00Z.
    pub const UNIX_EPOCH: Timestamp = Timestamp(OffsetDateTime::UNIX_EPOCH);

    /// Now, by the system clock (in a browser, by `Date.now()`).
    pub fn now() -> Self {
        Timestamp(OffsetDateTime::now_utc())
    }

    /// Any offset, moved to UTC.
    pub fn from_offset(t: OffsetDateTime) -> Self {
        Timestamp(t.to_offset(UtcOffset::UTC))
    }

    /// A UTC day and time of day.
    pub fn from_utc(day: Date, at: Time) -> Self {
        Timestamp(day.with_time(at).assume_utc())
    }

    /// Midnight UTC at the start of `day`.
    pub fn start_of(day: Date) -> Self {
        Self::from_utc(day, Time::MIDNIGHT)
    }

    /// Microseconds since the epoch; `None` outside the range `time` holds.
    pub fn from_unix_micros(micros: i64) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1_000)
            .ok()
            .map(Timestamp)
    }

    /// Milliseconds since the epoch; `None` outside the range `time` holds.
    pub fn from_unix_millis(millis: i64) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * 1_000_000)
            .ok()
            .map(Timestamp)
    }

    /// Whole seconds since the epoch; `None` outside the range `time` holds.
    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp(seconds)
            .ok()
            .map(Timestamp)
    }

    /// A UTC date and time; `None` when there is no such moment.
    pub fn utc(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Option<Self> {
        let at = Time::from_hms(
            u8::try_from(hour).ok()?,
            u8::try_from(minute).ok()?,
            u8::try_from(second).ok()?,
        )
        .ok()?;
        Some(Self::from_utc(ymd(year, month, day)?, at))
    }

    /// Whole seconds since the epoch.
    pub fn unix_seconds(self) -> i64 {
        self.0.unix_timestamp()
    }

    /// Milliseconds since the epoch.
    pub fn unix_millis(self) -> i64 {
        // In range for every year `time` holds (±9999).
        (self.0.unix_timestamp_nanos() / 1_000_000) as i64
    }

    /// Microseconds since the epoch: the database's grain.
    pub fn unix_micros(self) -> i64 {
        (self.0.unix_timestamp_nanos() / 1_000) as i64
    }

    /// `None` past the range `time` holds.
    pub fn checked_add(self, d: Duration) -> Option<Self> {
        self.0.checked_add(d).map(Timestamp)
    }

    /// `None` past the range `time` holds.
    pub fn checked_sub(self, d: Duration) -> Option<Self> {
        self.0.checked_sub(d).map(Timestamp)
    }

    /// The UTC calendar day.
    pub fn date(self) -> Date {
        self.0.date()
    }

    /// The UTC time of day.
    pub fn time(self) -> Time {
        self.0.time()
    }

    /// The `time` value, for formatting and for a local offset.
    pub fn inner(self) -> OffsetDateTime {
        self.0
    }

    /// Cut to whole microseconds, the database's grain.
    pub fn to_micros(self) -> Self {
        let nanos = self.0.nanosecond();
        // A nanosecond count stays in range when made smaller.
        Timestamp(
            self.0
                .replace_nanosecond(nanos - nanos % 1_000)
                .unwrap_or(self.0),
        )
    }

    /// The text: RFC 3339 in UTC, as chrono wrote it.
    pub fn rfc3339(self) -> String {
        let t = self.0;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}Z",
            t.year(),
            u8::from(t.month()),
            t.day(),
            t.hour(),
            t.minute(),
            t.second(),
            fraction(t.nanosecond()),
        )
    }

    /// Read RFC 3339 with any offset; `None` when it isn't.
    pub fn parse(s: &str) -> Option<Self> {
        OffsetDateTime::parse(s, &Rfc3339)
            .ok()
            .map(Self::from_offset)
    }
}

/// chrono's `AutoSi` fraction: none, or 3, 6 or 9 digits, the fewest that
/// hold it.
fn fraction(nanos: u32) -> String {
    if nanos == 0 {
        String::new()
    } else if nanos.is_multiple_of(1_000_000) {
        format!(".{:03}", nanos / 1_000_000)
    } else if nanos.is_multiple_of(1_000) {
        format!(".{:06}", nanos / 1_000)
    } else {
        format!(".{nanos:09}")
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.rfc3339())
    }
}

impl fmt::Debug for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.rfc3339())
    }
}

impl std::str::FromStr for Timestamp {
    type Err = WhenError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(WhenError::NotAnInstant)
    }
}

impl From<OffsetDateTime> for Timestamp {
    fn from(t: OffsetDateTime) -> Self {
        Self::from_offset(t)
    }
}

impl Add<Duration> for Timestamp {
    type Output = Timestamp;
    fn add(self, d: Duration) -> Timestamp {
        Timestamp(self.0 + d)
    }
}

impl AddAssign<Duration> for Timestamp {
    fn add_assign(&mut self, d: Duration) {
        self.0 += d;
    }
}

impl Sub<Duration> for Timestamp {
    type Output = Timestamp;
    fn sub(self, d: Duration) -> Timestamp {
        Timestamp(self.0 - d)
    }
}

impl SubAssign<Duration> for Timestamp {
    fn sub_assign(&mut self, d: Duration) {
        self.0 -= d;
    }
}

impl Sub for Timestamp {
    type Output = Duration;
    fn sub(self, other: Timestamp) -> Duration {
        self.0 - other.0
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.rfc3339())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<str>::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("not an RFC 3339 instant"))
    }
}

/// A time of day with no zone. See the module's notes on its text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeOfDay(Time);

impl TimeOfDay {
    pub const MIDNIGHT: TimeOfDay = TimeOfDay(Time::MIDNIGHT);

    pub fn new(t: Time) -> Self {
        TimeOfDay(t)
    }

    /// `None` for an hour, minute or second out of range.
    pub fn from_hms(hour: u32, minute: u32, second: u32) -> Option<Self> {
        Time::from_hms(
            u8::try_from(hour).ok()?,
            u8::try_from(minute).ok()?,
            u8::try_from(second).ok()?,
        )
        .ok()
        .map(TimeOfDay)
    }

    pub fn inner(self) -> Time {
        self.0
    }

    pub fn hour(self) -> u8 {
        self.0.hour()
    }

    pub fn minute(self) -> u8 {
        self.0.minute()
    }

    pub fn second(self) -> u8 {
        self.0.second()
    }

    /// Read `HH:MM`, `HH:MM:SS` or `HH:MM:SS.fff…`, as chrono did.
    pub fn parse(s: &str) -> Option<Self> {
        let (hms, frac) = match s.split_once('.') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        let mut parts = hms.split(':');
        let two = |p: Option<&str>| -> Option<u8> {
            let p = p?;
            (p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        };
        let hour = two(parts.next())?;
        let minute = two(parts.next())?;
        let second = match parts.next() {
            Some(p) => two(Some(p))?,
            None if frac.is_none() => 0,
            None => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        let nanos = match frac {
            None => 0,
            Some(f) if (1..=9).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit()) => {
                let digits: u32 = f.parse().ok()?;
                digits * 10u32.pow(9 - f.len() as u32)
            }
            Some(_) => return None,
        };
        Time::from_hms_nano(hour, minute, second, nanos)
            .ok()
            .map(TimeOfDay)
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let t = self.0;
        write!(
            f,
            "{:02}:{:02}:{:02}{}",
            t.hour(),
            t.minute(),
            t.second(),
            fraction(t.nanosecond())
        )
    }
}

impl fmt::Debug for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::str::FromStr for TimeOfDay {
    type Err = WhenError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(WhenError::NotATime)
    }
}

impl Serialize for TimeOfDay {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TimeOfDay {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<str>::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("not a time of day"))
    }
}

/// Text that is not a date or time. Names no value: it can reach a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WhenError {
    #[error("not an RFC 3339 instant")]
    NotAnInstant,
    #[error("not a time of day")]
    NotATime,
    #[error("not a date (YYYY-MM-DD)")]
    NotADate,
}

/// `YYYY-MM-DD`, as chrono's `NaiveDate` read and wrote it.
pub fn parse_date(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year: i32 = s.get(0..4)?.parse().ok()?;
    let month: u8 = s.get(5..7)?.parse().ok()?;
    let day: u8 = s.get(8..10)?.parse().ok()?;
    if !s
        .bytes()
        .enumerate()
        .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

/// A day as `YYYY-MM-DD`.
pub fn date_text(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// A calendar day; `None` when there is no such day.
pub fn ymd(year: i32, month: u32, day: u32) -> Option<Date> {
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    Date::from_calendar_date(year, month, u8::try_from(day).ok()?).ok()
}

/// Days from `a` to `b` (negative when `b` is earlier).
pub fn days_between(a: Date, b: Date) -> i64 {
    (b - a).whole_days()
}

// ── strftime, for the handful of patterns the app uses ───────────────────────

/// `strftime`-style text, for what chrono's `format("…")` wrote. Knows
/// `%Y %m %d %-d %H %M %S %-I %p %a %A %b %B %%`; any other `%x` is
/// written as it stands (`the_patterns_read_as_chrono_wrote_them`).
pub trait Strf {
    fn strf(&self, pattern: &str) -> String;
}

impl Strf for Date {
    fn strf(&self, pattern: &str) -> String {
        strftime(Some(*self), None, pattern)
    }
}

impl Strf for Timestamp {
    /// In UTC.
    fn strf(&self, pattern: &str) -> String {
        strftime(Some(self.date()), Some(self.time()), pattern)
    }
}

impl Strf for TimeOfDay {
    fn strf(&self, pattern: &str) -> String {
        strftime(None, Some(self.0), pattern)
    }
}

impl Strf for OffsetDateTime {
    /// In the value's own offset (a local time in the browser).
    fn strf(&self, pattern: &str) -> String {
        strftime(Some(self.date()), Some(self.time()), pattern)
    }
}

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

/// The English name of a weekday, as `%A` writes it.
pub fn weekday_name(w: Weekday) -> &'static str {
    match w {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

/// The English name of a month, as `%B` writes it.
pub fn month_name(m: Month) -> &'static str {
    MONTHS[usize::from(u8::from(m)) - 1]
}

fn strftime(day: Option<Date>, at: Option<Time>, pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = chars.next();
        let unpadded = spec == Some('-');
        if unpadded {
            spec = chars.next();
        }
        let num = |n: u32, width: usize| {
            if unpadded {
                n.to_string()
            } else {
                format!("{n:0width$}")
            }
        };
        let piece = match (spec, day, at) {
            (Some('Y'), Some(d), _) => format!("{:04}", d.year()),
            (Some('m'), Some(d), _) => num(u32::from(u8::from(d.month())), 2),
            (Some('d'), Some(d), _) => num(u32::from(d.day()), 2),
            (Some('a'), Some(d), _) => weekday_name(d.weekday())[..3].to_string(),
            (Some('A'), Some(d), _) => weekday_name(d.weekday()).to_string(),
            (Some('b'), Some(d), _) => month_name(d.month())[..3].to_string(),
            (Some('B'), Some(d), _) => month_name(d.month()).to_string(),
            (Some('H'), _, Some(t)) => num(u32::from(t.hour()), 2),
            (Some('M'), _, Some(t)) => num(u32::from(t.minute()), 2),
            (Some('S'), _, Some(t)) => num(u32::from(t.second()), 2),
            (Some('I'), _, Some(t)) => num(u32::from((t.hour() + 11) % 12 + 1), 2),
            (Some('p'), _, Some(t)) => if t.hour() < 12 { "AM" } else { "PM" }.to_string(),
            (Some('%'), _, _) => "%".to_string(),
            (Some(other), _, _) => format!("%{}{other}", if unpadded { "-" } else { "" }),
            (None, _, _) => "%".to_string(),
        };
        out.push_str(&piece);
    }
    out
}

// ── utoipa: both are strings on the wire ─────────────────────────────────────

impl utoipa::PartialSchema for Timestamp {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .format(Some(utoipa::openapi::SchemaFormat::KnownFormat(
                utoipa::openapi::KnownFormat::DateTime,
            )))
            .into()
    }
}

impl utoipa::ToSchema for Timestamp {}

impl utoipa::PartialSchema for TimeOfDay {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .examples(["14:30:00"])
            .into()
    }
}

impl utoipa::ToSchema for TimeOfDay {}

// ── sqlx (the API only) ──────────────────────────────────────────────────────

#[cfg(feature = "sqlx")]
mod db {
    use super::{Time, TimeOfDay, Timestamp};
    use sqlx::encode::IsNull;
    use sqlx::error::BoxDynError;
    use sqlx::postgres::{PgArgumentBuffer, PgHasArrayType, PgTypeInfo, PgValueRef};
    use sqlx::{Decode, Encode, Postgres, Type};
    use time::OffsetDateTime;

    impl Type<Postgres> for Timestamp {
        fn type_info() -> PgTypeInfo {
            <OffsetDateTime as Type<Postgres>>::type_info()
        }
        fn compatible(ty: &PgTypeInfo) -> bool {
            <OffsetDateTime as Type<Postgres>>::compatible(ty)
        }
    }

    impl PgHasArrayType for Timestamp {
        fn array_type_info() -> PgTypeInfo {
            <OffsetDateTime as PgHasArrayType>::array_type_info()
        }
    }

    impl Encode<'_, Postgres> for Timestamp {
        fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
            <OffsetDateTime as Encode<Postgres>>::encode_by_ref(&self.0, buf)
        }
    }

    impl<'r> Decode<'r, Postgres> for Timestamp {
        fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
            Ok(Timestamp::from_offset(<OffsetDateTime as Decode<
                Postgres,
            >>::decode(value)?))
        }
    }

    impl Type<Postgres> for TimeOfDay {
        fn type_info() -> PgTypeInfo {
            <Time as Type<Postgres>>::type_info()
        }
    }

    impl Encode<'_, Postgres> for TimeOfDay {
        fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
            <Time as Encode<Postgres>>::encode_by_ref(&self.0, buf)
        }
    }

    impl<'r> Decode<'r, Postgres> for TimeOfDay {
        fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
            Ok(TimeOfDay(<Time as Decode<Postgres>>::decode(value)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The strings are what chrono 0.4.45 wrote for the same values
    /// (checked side by side on 2026-12-04). Every archive and every
    /// page's `expected_updated_at` holds this text.
    #[test]
    fn the_text_is_chronos() {
        let at = |s: &str| Timestamp::parse(s).unwrap();
        for s in [
            "2026-12-03T20:36:53Z",
            "2026-12-03T20:36:53.100Z",
            "2026-12-03T20:36:53.035840Z",
            "2026-12-03T20:36:53.035843Z",
            "2026-12-03T20:36:53.000000001Z",
            "0001-01-01T00:00:00Z",
        ] {
            assert_eq!(serde_json::to_value(at(s)).unwrap(), s);
        }
        // Any offset is read, and written back in UTC.
        assert_eq!(
            at("2026-12-03T21:36:53.5+01:00").to_string(),
            "2026-12-03T20:36:53.500Z"
        );
        let day = parse_date("2026-12-03").unwrap();
        assert_eq!(serde_json::to_value(day).unwrap(), "2026-12-03");
        assert_eq!(
            serde_json::from_value::<Date>("2026-12-03".into()).unwrap(),
            day
        );
        let t = |s: &str| TimeOfDay::parse(s).unwrap();
        assert_eq!(serde_json::to_value(t("14:30")).unwrap(), "14:30:00");
        assert_eq!(serde_json::to_value(t("14:30:00")).unwrap(), "14:30:00");
        assert_eq!(
            serde_json::to_value(t("14:30:00.000005")).unwrap(),
            "14:30:00.000005"
        );
        assert_eq!(
            serde_json::to_value(t("09:05:07.25")).unwrap(),
            "09:05:07.250"
        );
    }

    #[test]
    fn nothing_else_is_read() {
        // (A space for the `T` is read, as chrono read it.)
        for s in ["", "2026-12-03", "2026-12-03T20:36:53", "yesterday"] {
            assert!(Timestamp::parse(s).is_none(), "{s}");
        }
        for s in [
            "",
            "9:05",
            "14",
            "14:30:",
            "24:00",
            "14:60",
            "14:30:00.",
            "14:30.5",
            "14:30:00.1234567890",
            "14:30:00:00",
        ] {
            assert!(TimeOfDay::parse(s).is_none(), "{s}");
        }
        for s in [
            "",
            "2026-2-3",
            "2026-02-30",
            "26-12-03",
            "2026/12/03",
            "+026-12-03",
        ] {
            assert!(parse_date(s).is_none(), "{s}");
        }
    }

    #[test]
    fn the_unix_counts_round_trip() {
        let t = Timestamp::parse("2026-12-03T20:36:53.035843Z").unwrap();
        assert_eq!(Timestamp::from_unix_micros(t.unix_micros()), Some(t));
        assert_eq!(t.unix_millis(), t.unix_micros() / 1_000);
        assert_eq!(t.unix_seconds(), 1_796_330_213);
        assert_eq!(Timestamp::UNIX_EPOCH.unix_micros(), 0);
        let fine = Timestamp::parse("2026-12-03T20:36:53.035843999Z").unwrap();
        assert_eq!(fine.to_micros(), t);
    }

    /// What chrono wrote for 2026-03-01 (a Sunday) at 09:05:07, and at
    /// 21:40.
    #[test]
    fn the_patterns_read_as_chrono_wrote_them() {
        let day = ymd(2026, 3, 1).unwrap();
        let t = Timestamp::utc(2026, 3, 1, 9, 5, 7).unwrap();
        let evening = TimeOfDay::from_hms(21, 40, 0).unwrap();
        assert_eq!(day.strf("%b %-d"), "Mar 1");
        assert_eq!(day.strf("%a %-d %b"), "Sun 1 Mar");
        assert_eq!(day.strf("%A, %B %-d"), "Sunday, March 1");
        assert_eq!(day.strf("%a %-d %b %Y"), "Sun 1 Mar 2026");
        assert_eq!(day.strf("%b %d, %Y"), "Mar 01, 2026");
        assert_eq!(day.strf("%a, %b %-d, %Y"), "Sun, Mar 1, 2026");
        assert_eq!(day.strf("%Y-%m-%d"), "2026-03-01");
        assert_eq!(t.strf("%Y-%m-%dT%H:%M:%SZ"), "2026-03-01T09:05:07Z");
        assert_eq!(t.strf("%Y%m%dT%H%M"), "20260301T0905");
        assert_eq!(t.strf("%b %-d, %Y %H:%M UTC"), "Mar 1, 2026 09:05 UTC");
        assert_eq!(evening.strf("%H:%M"), "21:40");
        assert_eq!(evening.strf("%-I:%M %p"), "9:40 PM");
        assert_eq!(TimeOfDay::MIDNIGHT.strf("%-I:%M %p"), "12:00 AM");
        assert_eq!(
            TimeOfDay::from_hms(12, 0, 0).unwrap().strf("%-I:%M %p"),
            "12:00 PM"
        );
        assert_eq!(day.strf("100%% %q"), "100% %q");
    }

    #[test]
    fn days_and_spans() {
        let a = ymd(2026, 2, 27).unwrap();
        let b = ymd(2026, 3, 1).unwrap();
        assert_eq!(days_between(a, b), 2);
        assert_eq!(days_between(b, a), -2);
        assert_eq!(date_text(b), "2026-03-01");
        let t = Timestamp::start_of(b);
        assert_eq!(t.to_string(), "2026-03-01T00:00:00Z");
        assert_eq!((t + Duration::hours(25)).date(), ymd(2026, 3, 2).unwrap());
        assert_eq!(t - (t - Duration::days(1)), Duration::days(1));
    }
}
