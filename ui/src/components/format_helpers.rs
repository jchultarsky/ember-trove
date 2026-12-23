//! Shared formatting helpers used by multiple UI components.
//!
//! Centralises locale-aware date/time formatting so every panel speaks
//! the same language without duplicating JS interop boilerplate.

use common::when::{Date, TimeOfDay, Timestamp, date_text};

/// Return today's date in the browser's local timezone.
///
/// Uses `js_sys::Date` to read the browser clock, which respects the OS
/// timezone setting.  Falls back to UTC if the conversion fails.
pub fn local_today() -> Date {
    let d = js_sys::Date::new_0();
    common::when::ymd(
        d.get_full_year() as i32,
        d.get_month() + 1, // JS months are 0-based
        d.get_date(),
    )
    .unwrap_or_else(|| Timestamp::now().date())
}

/// The date of `ts` in the browser's local timezone: the day a person
/// would say it happened on. Falls back to the UTC date.
pub fn local_date(ts: &Timestamp) -> Date {
    let d = js_date(ts);
    common::when::ymd(d.get_full_year() as i32, d.get_month() + 1, d.get_date())
        .unwrap_or_else(|| ts.date())
}

/// `ts` as the browser's own day and time, in the words a date box and a
/// time box hold (`YYYY-MM-DD`, `HH:MM`). [`place_in_time`] is the way back.
pub fn local_day_and_time(ts: &Timestamp) -> (String, String) {
    let d = js_date(ts);
    (
        date_text(local_date(ts)),
        format!("{:02}:{:02}", d.get_hours(), d.get_minutes()),
    )
}

/// Where a day and a time fall in the reader's own time: the day and time as
/// the reader's clock has them (the start of the day when it has no
/// time). For an event among notes in History, and a note's own date.
pub fn place_in_time(on_day: Date, at_time: Option<TimeOfDay>) -> Timestamp {
    let t = at_time.unwrap_or(TimeOfDay::MIDNIGHT);
    let local = js_sys::Date::new_with_year_month_day_hr_min_sec(
        on_day.year().unsigned_abs(),
        i32::from(u8::from(on_day.month())) - 1,
        i32::from(on_day.day()),
        i32::from(t.hour()),
        i32::from(t.minute()),
        0,
    );
    Timestamp::from_unix_millis(local.get_time() as i64)
        .unwrap_or_else(|| Timestamp::from_utc(on_day, t.inner()))
}

/// The current local time as a short clock label ("4:02 PM" / "16:02",
/// per the browser locale) via `Intl.DateTimeFormat`.
///
/// Uses `Date.prototype.toLocaleTimeString` through `js_sys` — no `eval`, so
/// it works under a CSP without `'unsafe-eval'` (the e2e/local nginx CSP;
/// an `eval` here silently returned nothing and rendered "Saved ·").
pub fn local_time_now() -> String {
    let opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&opts, &"hour".into(), &"numeric".into());
    let _ = js_sys::Reflect::set(&opts, &"minute".into(), &"2-digit".into());
    js_sys::Date::new_0()
        .to_locale_time_string_with_options("default", &opts)
        .into()
}

/// `Intl` options object from `(key, value)` pairs, for the locale formatters.
fn intl_options(pairs: &[(&str, &str)]) -> js_sys::Object {
    let opts = js_sys::Object::new();
    for (k, v) in pairs {
        let _ = js_sys::Reflect::set(&opts, &(*k).into(), &(*v).into());
    }
    opts
}

fn js_date(ts: &Timestamp) -> js_sys::Date {
    js_sys::Date::new(&(ts.unix_millis() as f64).into())
}

/// Format a UTC timestamp as a concise local date-time string via
/// `Date.prototype.toLocaleString` — no `eval` (CSP-safe) and no
/// `chrono-tz` / `time` WASM dependency.
///
/// Example output: `"Mar 25, 2026, 14:32"`
pub fn format_timestamp(ts: &Timestamp) -> String {
    let opts = intl_options(&[
        ("year", "numeric"),
        ("month", "short"),
        ("day", "numeric"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
    ]);
    let s: String = js_date(ts).to_locale_string("default", &opts).into();
    if s.is_empty() {
        ts.rfc3339()[..16].replace('T', " ")
    } else {
        s
    }
}

/// Short relative-time label for scannable lists (e.g. "just now", "2h ago",
/// "3d ago", or a short absolute date for anything older than a week).
/// Uses the browser clock via `js_sys::Date::now()` so the result reflects
/// the user's local time.
pub fn format_relative_short(ts: &Timestamp) -> String {
    let now_ms = js_sys::Date::now();
    let ts_ms = ts.unix_millis() as f64;
    let diff_secs = ((now_ms - ts_ms) / 1000.0) as i64;

    if diff_secs < 0 {
        return "just now".to_string();
    }
    if diff_secs < 45 {
        return "just now".to_string();
    }
    let diff_mins = diff_secs / 60;
    if diff_mins < 60 {
        return format!("{diff_mins}m ago");
    }
    let diff_hrs = diff_mins / 60;
    if diff_hrs < 24 {
        return format!("{diff_hrs}h ago");
    }
    let diff_days = diff_hrs / 24;
    if diff_days < 7 {
        return format!("{diff_days}d ago");
    }
    // Older than a week — show a short absolute date ("Apr 18") to remain scannable.
    let opts = intl_options(&[("month", "short"), ("day", "numeric")]);
    let s: String = js_date(ts).to_locale_date_string("default", &opts).into();
    if s.is_empty() {
        ts.rfc3339()[..10].to_string()
    } else {
        s
    }
}

/// Copy `text` to the clipboard via `navigator.clipboard.writeText`, reached
/// through `Reflect` — no `eval` (the old helpers built a JS string by hand,
/// which broke under a CSP without 'unsafe-eval') and no extra web-sys
/// features. Best-effort: the browser may refuse without a user gesture.
pub fn copy_to_clipboard(text: &str) {
    use wasm_bindgen::JsCast as _;
    let Some(win) = web_sys::window() else {
        return;
    };
    let get = |obj: &wasm_bindgen::JsValue, key: &str| js_sys::Reflect::get(obj, &key.into()).ok();
    let Some(clipboard) = get(&win.into(), "navigator").and_then(|n| get(&n, "clipboard")) else {
        return;
    };
    if let Some(write) =
        get(&clipboard, "writeText").and_then(|f| f.dyn_into::<js_sys::Function>().ok())
    {
        let _ = write.call1(&clipboard, &text.into());
    }
}

/// The toast for a share that didn't land (#234): `sw.js` sends the
/// browser to `/?capture=failed&reason=<auth|empty|status|exception>`.
#[must_use]
pub fn share_failure(reason: Option<&str>) -> String {
    match reason {
        Some("auth") => "The share didn\u{2019}t land: sign in, then share it again.".to_string(),
        Some("empty") => "Nothing was shared: it had no text or link.".to_string(),
        Some(r) if r.parse::<u16>().is_ok() => {
            format!("The share didn\u{2019}t land (the server answered {r}). Try again.")
        }
        _ => "The share didn\u{2019}t land. Try again.".to_string(),
    }
}

#[cfg(test)]
mod share_tests {
    use super::share_failure;

    #[test]
    fn a_failed_share_says_what_to_do() {
        assert!(share_failure(Some("auth")).contains("sign in"));
        assert!(share_failure(Some("500")).contains("500"));
        assert!(share_failure(Some("empty")).contains("Nothing was shared"));
        assert_eq!(share_failure(None), share_failure(Some("exception")));
    }
}
