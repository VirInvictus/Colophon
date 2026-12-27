//! Human-readable formatting helpers. Pure and GTK-free so they're unit
//! testable; `now` is injected rather than read from the clock.

use chrono::{DateTime, Datelike, Local, TimeZone};

/// "10h 1m", "10h", "45m", or "<1m" for anything under a minute.
pub fn humanize_secs(secs: i64) -> String {
    if secs < 60 {
        return "<1m".into();
    }
    let hours = secs / 3600;
    let minutes = (secs % 3600) / 60;
    match (hours, minutes) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Relative rendering of a unix timestamp against `now`'s local calendar:
/// "never" (epoch 0 / unset), "today", "yesterday", "N days ago",
/// "N weeks ago", "N months ago", then an absolute "Mon YYYY".
pub fn relative_date(epoch_secs: i64, now: DateTime<Local>) -> String {
    if epoch_secs <= 0 {
        return "never".into();
    }
    let Some(then) = now.timezone().timestamp_opt(epoch_secs, 0).single() else {
        return "never".into();
    };
    // Calendar-day difference, not 24-hour windows: reading at 23:50
    // yesterday is "yesterday" even if it was ten minutes ago.
    let days = (now.date_naive() - then.date_naive()).num_days();
    match days {
        i64::MIN..=-1 => "in the future".into(), // clock skew; don't lie confidently
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=13 => format!("{days} days ago"),
        14..=60 => format!("{} weeks ago", days / 7),
        61..=365 => format!("{} months ago", days / 30),
        _ => format!("{} {}", month_abbr(then.month()), then.year()),
    }
}

/// Absolute short date: "Jul 24 2026".
pub fn short_date(date: chrono::NaiveDate) -> String {
    format!(
        "{} {} {}",
        month_abbr(date.month()),
        date.day(),
        date.year()
    )
}

/// Grouping separators for big counts: 1234567 becomes "1,234,567".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let head = digits.len().rem_euclid(3);
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (i - head).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A read-through's calendar span: "Jul 3 – Jul 19", or the single date
/// when both ends fall on the same day.
pub fn date_span(start: chrono::NaiveDate, end: chrono::NaiveDate) -> String {
    if start == end {
        short_date(start)
    } else {
        format!("{} \u{2013} {}", short_date(start), short_date(end))
    }
}

/// Hour-of-day (0..=23) as a friendly clock label: "midnight", "noon",
/// "7 AM", "10 PM".
pub fn hour_label(hour: u32) -> String {
    match hour % 24 {
        0 => "midnight".into(),
        12 => "noon".into(),
        h if h < 12 => format!("{h} AM"),
        h => format!("{} PM", h - 12),
    }
}

/// "Jan".."Dec". The single copy of this table: the year heatmap's month
/// ruler and the monthly bar chart's labels both come through here.
pub fn month_abbr(month: u32) -> &'static str {
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(month as usize) - 1]
}

/// Where an annotation sits, as a percent of the book.
pub fn annotation_place(position: Option<f64>) -> String {
    position.map_or_else(
        || "location unknown".into(),
        |p| format!("{:.0}%", p * 100.0),
    )
}

/// What a sidecar's annotation list held that couldn't be read, in one
/// line, or `None` when all of it was.
pub fn annotation_gaps(gaps: &colophon_core::sidecar::AnnotationGaps) -> Option<String> {
    if gaps.unreadable_list {
        return Some("This sidecar's annotations couldn't be read".into());
    }
    let count = |n: usize| match n {
        1 => "1 annotation".to_string(),
        n => format!("{n} annotations"),
    };
    let rejected =
        (gaps.rejected > 0).then(|| format!("{} couldn't be read", count(gaps.rejected)));
    let partial = (gaps.partial > 0).then(|| format!("{} only partly read", count(gaps.partial)));
    match (rejected, partial) {
        (Some(r), Some(p)) => Some(format!("{r}, {p}")),
        (r, p) => r.or(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 7, 3, 12, 0, 0).unwrap()
    }

    fn ts(y: i32, m: u32, d: u32, h: u32) -> i64 {
        Local
            .with_ymd_and_hms(y, m, d, h, 0, 0)
            .unwrap()
            .timestamp()
    }

    #[test]
    fn humanize_covers_the_shapes() {
        assert_eq!(humanize_secs(0), "<1m");
        assert_eq!(humanize_secs(59), "<1m");
        assert_eq!(humanize_secs(60), "1m");
        assert_eq!(humanize_secs(3600), "1h");
        assert_eq!(humanize_secs(3661), "1h 1m");
        assert_eq!(humanize_secs(36060), "10h 1m");
    }

    #[test]
    fn hour_label_reads_like_a_clock() {
        assert_eq!(hour_label(0), "midnight");
        assert_eq!(hour_label(7), "7 AM");
        assert_eq!(hour_label(12), "noon");
        assert_eq!(hour_label(22), "10 PM");
    }

    #[test]
    fn thousands_groups_from_the_right() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn date_spans_collapse_to_one_day() {
        let a: chrono::NaiveDate = "2026-07-03".parse().unwrap();
        let b: chrono::NaiveDate = "2026-07-19".parse().unwrap();
        assert_eq!(date_span(a, b), "Jul 3 2026 \u{2013} Jul 19 2026");
        assert_eq!(date_span(a, a), "Jul 3 2026");
    }

    #[test]
    fn relative_date_uses_calendar_days() {
        assert_eq!(relative_date(0, now()), "never");
        assert_eq!(relative_date(ts(2026, 7, 3, 1), now()), "today");
        // Late last night is still "yesterday" even though it's < 24 h ago.
        assert_eq!(relative_date(ts(2026, 7, 2, 23), now()), "yesterday");
        assert_eq!(relative_date(ts(2026, 6, 30, 12), now()), "3 days ago");
        assert_eq!(relative_date(ts(2026, 6, 15, 12), now()), "2 weeks ago");
        assert_eq!(relative_date(ts(2026, 4, 1, 12), now()), "3 months ago");
        assert_eq!(relative_date(ts(2024, 11, 20, 12), now()), "Nov 2024");
    }

    #[test]
    fn annotation_place_never_invents_a_percent() {
        assert_eq!(annotation_place(Some(0.354)), "35%");
        assert_eq!(annotation_place(None), "location unknown");
    }

    #[test]
    fn annotation_gaps_read_as_one_line() {
        let line = |rejected, partial, unreadable_list| {
            annotation_gaps(&colophon_core::sidecar::AnnotationGaps {
                partial,
                rejected,
                unreadable_list,
            })
        };
        assert_eq!(line(0, 0, false), None);
        assert_eq!(
            line(1, 0, false).as_deref(),
            Some("1 annotation couldn't be read")
        );
        assert_eq!(
            line(2, 1, false).as_deref(),
            Some("2 annotations couldn't be read, 1 annotation only partly read")
        );
        assert!(line(0, 0, true).is_some());
    }
}
