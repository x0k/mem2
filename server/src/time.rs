//! Time handling.
//!
//! Every timestamp mem2 writes or filters on is UTC, rendered as
//! `YYYY-MM-DDTHH:MM:SS.mmmZ`. A single fixed format matters more than it looks:
//! `since`/`until` filters are string comparisons on the `captured_at` column, and
//! they are only chronological because the format is fixed-width, lexicographically
//! ordered and always UTC.

use anyhow::{Result, anyhow};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};

/// Current time in the canonical format.
pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A time `secs` away from now, in the canonical format. Negative reaches back.
pub fn in_secs(secs: i64) -> String {
    (Utc::now() + chrono::Duration::seconds(secs))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Parses a `since`/`until` filter.
///
/// Accepts a full RFC 3339 timestamp (`2026-11-01T09:30:00Z`, offsets allowed) or
/// a bare date (`2026-11-01`), which is what people actually type into a search
/// box. A bare date becomes the start of that day UTC, so `since=2026-11-01`
/// includes the whole of 1 November.
///
/// `until` semantics belong to the caller; here it is just the parsed instant.
pub fn parse_time_filter(raw: &str) -> Result<DateTime<Utc>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(anyhow!(
            "time filter is empty; expected an RFC 3339 timestamp like 2026-11-01T09:30:00Z \
             or a date like 2026-11-01"
        ));
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(d) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return Ok(Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("midnight")));
    }
    // Without the trailing Z, chrono's RFC3339 parser rejects it; treat a plain
    // "2026-11-01T09:30:00" as UTC rather than demanding a timezone.
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S") {
        return Ok(Utc.from_utc_datetime(&naive));
    }

    Err(anyhow!(
        "expected an RFC 3339 timestamp like 2026-11-01T09:30:00Z or a date like 2026-11-01, \
         got {raw:?}"
    ))
}

/// Renders a parsed filter back to the canonical column format.
pub fn fmt(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Whole days between `captured_at` and now. An unparseable timestamp is treated
/// as age zero, so a bad row follows the "young" branch rather than being
/// silently demoted.
pub fn age_days(captured_at: &str) -> i64 {
    DateTime::parse_from_rfc3339(captured_at)
        .map(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_days().max(0))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_format_is_fixed_width_utc() {
        let a = now_iso();
        let b = now_iso();
        assert_eq!(a.len(), b.len(), "{a} vs {b}");
        assert!(a.ends_with('Z'), "{a}");
        // Lexicographic order must equal chronological order.
        assert!(a.as_str() <= in_secs(60).as_str());
    }

    #[test]
    fn parses_rfc3339_with_and_without_offset() {
        assert_eq!(
            parse_time_filter("2026-11-01T09:30:00Z")
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "2026-11-01T09:30:00Z"
        );
        assert_eq!(
            parse_time_filter("2026-11-01T09:30:00+02:00")
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "2026-11-01T07:30:00Z"
        );
        assert_eq!(
            parse_time_filter("2026-11-01T09:30:00")
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "2026-11-01T09:30:00Z"
        );
    }

    #[test]
    fn a_bare_date_is_start_of_day_utc() {
        let dt = parse_time_filter("2026-11-01").unwrap();
        assert_eq!(fmt(dt), "2026-11-01T00:00:00.000Z");
    }

    #[test]
    fn rejects_garbage() {
        for bad in [
            "",
            "   ",
            "yesterday",
            "2026-13-01",
            "1 November 2026",
            "2026.11.01",
            "2026-11",
            "2026-11-01T99:99:99Z",
        ] {
            let err = parse_time_filter(bad).unwrap_err();
            assert!(err.to_string().contains("RFC 3339"), "{bad}: {err}");
        }
    }

    #[test]
    fn a_bare_date_is_accepted_because_that_is_what_people_type() {
        // `since=2026-11-01` from the web UI must parse; `rejects_garbage` must not
        // accidentally claim it is invalid.
        assert_eq!(
            fmt(parse_time_filter("2026-11-01").unwrap()),
            "2026-11-01T00:00:00.000Z"
        );
    }

    #[test]
    fn retry_offsets_move_forward() {
        let now = now_iso();
        let later = in_secs(15);
        assert!(later.as_str() > now.as_str());
    }

    #[test]
    fn age_days_counts_whole_days_and_treats_junk_as_new() {
        let ten_days_ago =
            fmt(Utc::now() - chrono::Duration::days(10) - chrono::Duration::hours(1));
        assert_eq!(age_days(&ten_days_ago), 10);
        assert_eq!(age_days("not a timestamp"), 0);
    }
}
