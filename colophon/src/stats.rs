//! Display-side aggregate math for the two content surfaces: the
//! "All Books" overview and the per-book detail. Pure and GTK-free;
//! everything computes from in-memory `LibraryEntry` data, so the junk
//! filter applies by simply passing the filtered entry set.
//!
//! Device-parity rules (spec.md): the per-book estimates use KOReader's
//! own math: capped `avg_time` (computed from the raw rows onto the
//! canonical page axis since D1; the `page_stat` view itself is never
//! queried), time left = pages left x avg_time, finish date = today +
//! time_left / (capped time per reading day).

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use chrono::{Datelike, Duration, NaiveDate, TimeZone};
use colophon_core::metrics::{self, Bucket, DayStart, logical_date};
use colophon_core::model::{DayTotal, PageEvent, SpeedPoint, Streaks};

use crate::library::LibraryEntry;

pub struct Overview {
    pub total_secs: i64,
    pub unique_pages: i64,
    pub books: usize,
    pub active_days: usize,
    pub busiest: Option<(NaiveDate, i64)>,
    pub daily: BTreeMap<NaiveDate, DayTotal>,
    pub streaks: Streaks,
    /// Mean seconds per weekday (Mon..Sun), normalized by how many of
    /// that weekday elapsed between the first reading day and `today`
    /// (not by days-with-data; raw sums skew toward old data).
    pub weekday_avg_secs: [i64; 7],
    /// Weekday x hour-of-day seconds (Mon..Sun rows), whole history.
    pub hourly: [[i64; 24]; 7],
    /// Seconds per calendar month from the first reading month through
    /// `today`'s month, empty months included (rendered, not skipped).
    pub monthly: Vec<(NaiveDate, i64)>,
    /// Reading speed over time (pages/hour per bucket, keyed by bucket
    /// start): daily buckets under ~10 weeks of history, weekly after.
    pub speed: Vec<(NaiveDate, SpeedPoint)>,
    pub speed_bucket: Bucket,
    /// Reading speed resolved by local clock hour (0..24), windowed like
    /// the speed trend. Zero points for hours with no reading.
    pub speed_by_hour: [SpeedPoint; 24],
    /// Whole-history cumulative reading time: `(day, cumulative seconds)`
    /// at each active day. Window-independent (an odometer starts at zero,
    /// so a shorter window never rebases it).
    pub cumulative: Vec<(NaiveDate, i64)>,
    pub sessions: SessionSummary,
    /// Series in the library, most-recently-read first (whole-library,
    /// window-independent).
    pub series: Vec<SeriesStat>,
    /// Authors in the library, most-read first (whole-library,
    /// window-independent).
    pub authors: Vec<AuthorStat>,
    /// All-time personal bests (whole-history, window-independent).
    pub records: Records,
    /// Unfinished books left untouched for a while (whole-history).
    pub forgotten: Vec<ForgottenBook>,
    /// Whole-history composite recap (window-independent).
    pub recap: Recap,
    /// Words read summed over the books whose EPUB is provided (spec.md
    /// "Lifetime words read"); 0 until any EPUB is provided.
    pub lifetime_words: u64,
    /// Provided books' word counts bucketed (<50k, 50-100k, 100-150k,
    /// 150-250k, 250k+); `None` below three provided books (spec.md
    /// "Book-length distribution").
    pub length_distribution: Option<[u32; 5]>,
    /// Words in book over the finished books with a provided EPUB (the
    /// Length axis' samples).
    pub finished_book_words: Vec<u64>,
    /// True WPM over the same books with at least 300 s of reading (the
    /// Pace axis' samples).
    pub finished_book_wpms: Vec<f64>,
    /// Finished works with finish dates, most-recent first (whole-history).
    pub finished_books: Vec<FinishedBook>,
    /// This window against the previous equal-length window; `None` for
    /// all-time or when the previous window had no reading.
    pub period_delta: Option<PeriodDelta>,
}

/// One series' library-wide aggregate (spec.md "Series"). Files of one
/// work (same title in a series) count once toward `books`/`finished`.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesStat {
    pub name: String,
    pub books: usize,
    pub finished: usize,
    pub total_secs: i64,
}

/// The series name from a Calibre-style `"Name #index"` string, or `None`
/// for the empty / `"N/A"` placeholders KOReader writes when metadata is
/// absent.
fn series_name(raw: &Option<String>) -> Option<String> {
    let s = raw.as_deref()?.trim();
    let name = s.rsplit_once(" #").map(|(n, _)| n).unwrap_or(s).trim();
    (!name.is_empty() && name != "N/A").then(|| name.to_string())
}

/// Groups the filtered entries by series. A work counts as finished if any
/// of its files reached the end (furthest position, spec.md); read time
/// sums across all files of the series.
pub fn series_breakdown(entries: &[Rc<LibraryEntry>]) -> Vec<SeriesStat> {
    struct Acc {
        /// title -> finished-by-any-file
        works: HashMap<String, bool>,
        secs: i64,
        last_open: i64,
    }
    let mut map: HashMap<String, Acc> = HashMap::new();
    for entry in entries {
        let Some(name) = series_name(&entry.book.series) else {
            continue;
        };
        let finished = entry.is_finished();
        let acc = map.entry(name).or_insert(Acc {
            works: HashMap::new(),
            secs: 0,
            last_open: 0,
        });
        let title = entry.book.title.trim().to_string();
        let slot = acc.works.entry(title).or_insert(false);
        *slot = *slot || finished;
        acc.secs += entry.book.total_read_time;
        acc.last_open = acc.last_open.max(entry.book.last_open);
    }
    let mut out: Vec<(i64, SeriesStat)> = map
        .into_iter()
        .map(|(name, acc)| {
            (
                acc.last_open,
                SeriesStat {
                    name,
                    books: acc.works.len(),
                    finished: acc.works.values().filter(|&&f| f).count(),
                    total_secs: acc.secs,
                },
            )
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    out.into_iter().map(|(_, s)| s).collect()
}

/// One author's library-wide aggregate (spec.md "Rollups (series, author)").
/// Files of one work (same title) count once toward `books`/`finished`;
/// read time sums across all of the author's files. Ranked by time.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthorStat {
    pub name: String,
    pub books: usize,
    pub finished: usize,
    pub total_secs: i64,
}

/// The author string as KOReader stores it, or `None` for the empty / `"N/A"`
/// placeholders. Not split into co-authors (KOReader keeps one field).
fn author_name(raw: &str) -> Option<String> {
    let s = raw.trim();
    (!s.is_empty() && s != "N/A").then(|| s.to_string())
}

/// Groups the filtered entries by author (spec.md "Author affinity"), ranked
/// by total read time. A work counts as finished if any of its files reached
/// the end (furthest position); whole-library, like [`series_breakdown`].
pub fn author_breakdown(entries: &[Rc<LibraryEntry>]) -> Vec<AuthorStat> {
    struct Acc {
        /// title -> finished-by-any-file
        works: HashMap<String, bool>,
        secs: i64,
    }
    let mut map: HashMap<String, Acc> = HashMap::new();
    for entry in entries {
        let Some(name) = author_name(&entry.book.authors) else {
            continue;
        };
        let finished = entry.is_finished();
        let acc = map.entry(name).or_insert(Acc {
            works: HashMap::new(),
            secs: 0,
        });
        let title = entry.book.title.trim().to_string();
        let slot = acc.works.entry(title).or_insert(false);
        *slot = *slot || finished;
        acc.secs += entry.book.total_read_time;
    }
    let mut out: Vec<AuthorStat> = map
        .into_iter()
        .map(|(name, acc)| AuthorStat {
            name,
            books: acc.works.len(),
            finished: acc.works.values().filter(|&&f| f).count(),
            total_secs: acc.secs,
        })
        .collect();
    out.sort_by(|a, b| {
        b.total_secs
            .cmp(&a.total_secs)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// The author-diversity Variety trait (spec.md "Reader profile"): `1 - HHI`
/// over authors by read time, `None` below three distinct authors where the
/// index is too sensitive to the count to mean anything. Whole-library, so
/// unlike the three window traits it does not move with the time window.
/// Median of a sample, None when empty.
fn median(values: Vec<f64>) -> Option<f64> {
    let mut values = values;
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Some(if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    })
}

/// Length axis (spec.md "Reading personality, Length axis"): short to
/// long from the median words in book over finished books with provided
/// EPUBs, calibrated 30k to 150k; suppressed below three such books.
fn length_trait(samples: &[u64]) -> Option<ProfileTrait> {
    if samples.len() < 3 {
        return None;
    }
    let median = median(samples.iter().map(|w| *w as f64).collect::<Vec<_>>())?;
    let pos = ((median - 30_000.0) / 120_000.0).clamp(0.0, 1.0);
    let label = if pos <= 1.0 / 3.0 {
        "Short-book reader"
    } else if pos >= 2.0 / 3.0 {
        "Long-book reader"
    } else {
        "Mid-length reader"
    };
    Some(ProfileTrait {
        label,
        detail: format!("median {:.0}k words", median / 1000.0),
    })
}

/// Pace axis (spec.md "Reading personality, Pace axis"): savorer to
/// speed-reader from the median true WPM over the same books,
/// calibrated 140 to 360 WPM; suppressed below three books.
fn pace_trait(samples: &[f64]) -> Option<ProfileTrait> {
    if samples.len() < 3 {
        return None;
    }
    let median = median(samples.to_vec())?;
    let pos = ((median - 140.0) / 220.0).clamp(0.0, 1.0);
    let label = if pos <= 1.0 / 3.0 {
        "Savorer"
    } else if pos >= 2.0 / 3.0 {
        "Speed-reader"
    } else {
        "Steady pacer"
    };
    Some(ProfileTrait {
        label,
        detail: format!("median {:.0} WPM", median),
    })
}

fn variety_trait(authors: &[AuthorStat]) -> Option<ProfileTrait> {
    if authors.len() < 3 {
        return None;
    }
    let total: i64 = authors.iter().map(|a| a.total_secs).sum();
    if total <= 0 {
        return None;
    }
    let hhi: f64 = authors
        .iter()
        .map(|a| {
            let share = a.total_secs as f64 / total as f64;
            share * share
        })
        .sum();
    let variety = 1.0 - hhi;
    let (label, detail) = if variety <= 0.45 {
        (
            "Focused reader",
            format!("{} authors, one leads", authors.len()),
        )
    } else if variety >= 0.72 {
        (
            "Eclectic reader",
            format!("spread across {} authors", authors.len()),
        )
    } else {
        ("Varied reader", format!("{} authors", authors.len()))
    };
    Some(ProfileTrait { label, detail })
}

/// All-time personal bests (spec.md "Records"). Whole-history, so unlike the
/// windowed totals tiles these never move with the time-window selector.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Records {
    pub longest_session_secs: i64,
    pub longest_session_date: Option<NaiveDate>,
    pub biggest_day_secs: i64,
    pub biggest_day_date: Option<NaiveDate>,
    pub most_pages: i64,
    pub most_pages_date: Option<NaiveDate>,
}

impl Records {
    /// No reading anywhere yet; the card is hidden.
    pub fn is_empty(&self) -> bool {
        self.biggest_day_date.is_none()
    }
}

/// The all-time records from the whole-history [`SessionSummary`] (already
/// computed once by the caller and shared with the recap) and the
/// whole-history daily map. Biggest day and most-pages come straight off the
/// daily totals.
pub fn personal_records(
    sessions: &SessionSummary,
    daily: &BTreeMap<NaiveDate, DayTotal>,
) -> Records {
    let biggest_day = daily.iter().max_by_key(|(_, t)| t.seconds);
    let most_pages_day = daily.iter().max_by_key(|(_, t)| t.pages);
    Records {
        longest_session_secs: sessions.longest_secs,
        longest_session_date: sessions.longest_date,
        biggest_day_secs: biggest_day.map(|(_, t)| t.seconds).unwrap_or(0),
        biggest_day_date: biggest_day.map(|(d, _)| *d),
        most_pages: most_pages_day.map(|(_, t)| i64::from(t.pages)).unwrap_or(0),
        most_pages_date: most_pages_day.map(|(d, _)| *d),
    }
}

/// A whole-history reading recap (spec.md "Recap"): the composite highlights,
/// window-independent.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Recap {
    pub books_started: usize,
    pub books_finished: usize,
    pub total_secs: i64,
    pub longest_streak_days: u32,
    pub sessions: usize,
    pub most_active_month: Option<(NaiveDate, i64)>,
}

impl Recap {
    /// Finished share of started works in `[0, 1]`, or `None` before any
    /// book has been started (spec.md "Completion rate").
    pub fn completion_rate(&self) -> Option<f64> {
        (self.books_started > 0).then_some(self.books_finished as f64 / self.books_started as f64)
    }
}

impl Recap {
    /// Nothing read yet; the card is hidden.
    pub fn is_empty(&self) -> bool {
        self.total_secs == 0
    }
}

/// The current-window total against the immediately preceding equal-length
/// window (spec.md "Period-over-period"). `None` unless a finite window is
/// selected and the prior window had reading (so no fake infinite % jump).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeriodDelta {
    pub current_secs: i64,
    pub prev_secs: i64,
    /// `(current - prev) / prev`.
    pub pct: f64,
}

/// A book with logged reading that was left unfinished and untouched for a
/// while (spec.md "Forgotten books").
#[derive(Debug, Clone, PartialEq)]
pub struct ForgottenBook {
    pub title: String,
    pub author: String,
    pub last_read: NaiveDate,
    pub days_since: i64,
}

/// Days a book must sit untouched before it counts as set aside.
const FORGOTTEN_DAYS: i64 = 30;

/// Unfinished books whose most recent reading day is more than
/// [`FORGOTTEN_DAYS`] before `today`, most-forgotten first. Files of one work
/// (same title) collapse to one entry: the work is skipped if any file
/// reached the end, and dated by the most recently read file (so reading one
/// copy recently keeps the work off the list).
pub fn forgotten_books<Tz: TimeZone>(
    entries: &[Rc<LibraryEntry>],
    tz: &Tz,
    day_start: DayStart,
    today: NaiveDate,
) -> Vec<ForgottenBook> {
    struct Acc {
        finished: bool,
        last_read: NaiveDate,
        author: String,
    }
    let mut by_work: HashMap<(String, String), Acc> = HashMap::new();
    for entry in entries {
        let Some(last_read) = entry
            .events
            .iter()
            .map(|e| logical_date(e.start_time, tz, day_start))
            .max()
        else {
            continue;
        };
        let finished = entry.is_finished();
        let key = crate::library::group_key(&entry.book);
        let acc = by_work.entry(key).or_insert(Acc {
            finished: false,
            last_read,
            author: entry.book.authors.clone(),
        });
        acc.finished |= finished;
        if last_read >= acc.last_read {
            acc.last_read = last_read;
            acc.author = entry.book.authors.clone();
        }
    }
    let mut out: Vec<ForgottenBook> = by_work
        .into_iter()
        .filter(|(_, a)| !a.finished)
        .filter_map(|(key, a)| {
            let days_since = (today - a.last_read).num_days();
            (days_since > FORGOTTEN_DAYS).then_some(ForgottenBook {
                // The work's title alone; the author is already on the book.
                title: key.0,
                author: a.author,
                last_read: a.last_read,
                days_since,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.days_since
            .cmp(&a.days_since)
            .then_with(|| a.title.cmp(&b.title))
    });
    out
}

/// A finished work and the date it was finished (spec.md "Completions
/// timeline"). Finish date is a detected read-through's end when there is
/// one, otherwise the last reading day (e.g. a book declared finished via its
/// sidecar without KOReader logging a full read-through).
#[derive(Debug, Clone, PartialEq)]
pub struct FinishedBook {
    pub title: String,
    pub author: String,
    pub finish_date: NaiveDate,
    pub total_secs: i64,
    /// The finish date came from a detected read-through, not the fallback.
    pub from_completion: bool,
}

/// Finished works with their finish dates, most-recent first (spec.md
/// "Completions timeline"). Whole-history. Files of one work collapse to the
/// most recent finish.
pub fn finished_timeline<Tz: TimeZone>(
    entries: &[Rc<LibraryEntry>],
    tz: &Tz,
    day_start: DayStart,
) -> Vec<FinishedBook> {
    let mut by_work: HashMap<(String, String), FinishedBook> = HashMap::new();
    for entry in entries {
        if !entry.is_finished() {
            continue;
        }
        let completion_end = book_completions(entry)
            .last()
            .map(|c| logical_date(c.end_time, tz, day_start));
        let last_read = entry
            .events
            .iter()
            .map(|e| logical_date(e.start_time, tz, day_start))
            .max();
        let Some(finish_date) = completion_end.or(last_read) else {
            continue;
        };
        let key = crate::library::group_key(&entry.book);
        let candidate = FinishedBook {
            title: entry.book.title.trim().to_string(),
            author: entry.book.authors.clone(),
            finish_date,
            total_secs: entry.book.total_read_time,
            from_completion: completion_end.is_some(),
        };
        by_work
            .entry(key)
            .and_modify(|f| {
                if finish_date > f.finish_date {
                    *f = candidate.clone();
                }
            })
            .or_insert(candidate);
    }
    let mut out: Vec<FinishedBook> = by_work.into_values().collect();
    out.sort_by(|a, b| {
        b.finish_date
            .cmp(&a.finish_date)
            .then_with(|| a.title.cmp(&b.title))
    });
    out
}

#[derive(Debug, Default, PartialEq)]
pub struct SessionSummary {
    pub count: usize,
    pub median_secs: i64,
    /// Time-weighted "typical" session: the length at or below which half of
    /// total reading time accumulates. Unlike the plain median it is robust
    /// to many tiny sessions (e.g. KOReader tinkering) that hold little time,
    /// so it is what the reader profile classifies session style on.
    pub typical_secs: i64,
    pub longest_secs: i64,
    pub longest_date: Option<NaiveDate>,
    /// Session-length histogram; bucket bounds in `SESSION_BUCKETS`.
    pub histogram: [u32; 6],
    /// Sessions by local start hour (00..23).
    pub starts_by_hour: [u32; 24],
    /// Mean sessions per day *with reading* (not per calendar day).
    pub per_active_day: f64,
}

/// Histogram bucket labels and upper bounds in seconds; the last bucket
/// is open-ended.
pub const SESSION_BUCKETS: [(&str, i64); 6] = [
    ("<5m", 300),
    ("5\u{2013}15m", 900),
    ("15\u{2013}30m", 1800),
    ("30\u{2013}60m", 3600),
    ("1\u{2013}2h", 7200),
    (">2h", i64::MAX),
];

/// The window-independent part of the overview: the whole-history
/// aggregates that a time-window selection never touches (streaks, the
/// year heatmap's daily map, monthly bars) plus the flattened event list
/// they were built from. Computing these is the expensive half of the
/// overview (`daily_totals` alone is the single biggest render cost), so
/// the window caches an `OverviewBase` and only recomputes it when the
/// filtered entry set changes (junk toggle, re-import), not on every
/// window toggle.
pub struct OverviewBase {
    all_events: Vec<PageEvent>,
    daily: BTreeMap<NaiveDate, DayTotal>,
    streaks: Streaks,
    monthly: Vec<(NaiveDate, i64)>,
    cumulative: Vec<(NaiveDate, i64)>,
    series: Vec<SeriesStat>,
    authors: Vec<AuthorStat>,
    records: Records,
    forgotten: Vec<ForgottenBook>,
    recap: Recap,
    lifetime_words: u64,
    length_distribution: Option<[u32; 5]>,
    finished_book_words: Vec<u64>,
    finished_book_wpms: Vec<f64>,
    finished_books: Vec<FinishedBook>,
}

/// Builds the window-independent aggregates once for a filtered entry set.
pub fn overview_base<Tz: TimeZone>(
    entries: &[Rc<LibraryEntry>],
    tz: &Tz,
    day_start: DayStart,
    today: NaiveDate,
) -> OverviewBase {
    let all_events: Vec<PageEvent> = entries
        .iter()
        .flat_map(|e| e.events.iter().copied())
        .collect();
    let daily = metrics::daily_totals(&all_events, tz, day_start);
    let days = daily.keys().copied().collect();
    let streaks = metrics::streaks(&days, today);
    let monthly = monthly_totals(&daily, today);
    let cumulative = cumulative_time(&daily);
    // One whole-history session pass, shared by the records card and the
    // recap's session count.
    let all_sessions = session_summary(&all_events, tz, day_start);
    let records = personal_records(&all_sessions, &daily);
    let finished_works: std::collections::HashSet<(String, String)> = entries
        .iter()
        .filter(|e| e.is_finished())
        .map(|e| crate::library::group_key(&e.book))
        .collect();
    let started_works: std::collections::HashSet<(String, String)> = entries
        .iter()
        .filter(|e| !e.events.is_empty())
        .map(|e| crate::library::group_key(&e.book))
        .collect();
    let recap = Recap {
        books_started: started_works.len(),
        books_finished: finished_works.len(),
        total_secs: daily.values().map(|t| t.seconds).sum(),
        longest_streak_days: streaks.longest.map(|s| s.days).unwrap_or(0),
        sessions: all_sessions.count,
        most_active_month: monthly
            .iter()
            .copied()
            .filter(|(_, s)| *s > 0)
            .max_by_key(|(_, s)| *s),
    };
    // The word axis (spec.md "Lifetime words read", "Book-length
    // distribution", "Reading personality, Length/Pace axis"): derived
    // from the provided EPUBs' word counts already carried per entry.
    let mut lifetime_words = 0u64;
    let mut all_word_counts: Vec<u64> = Vec::new();
    let mut finished_book_words: Vec<u64> = Vec::new();
    let mut finished_book_wpms: Vec<f64> = Vec::new();
    for e in entries {
        let Some(words) = e.word_count else {
            continue;
        };
        all_word_counts.push(words);
        if e.book.pages.is_some() {
            let words_read = (words as f64 * metrics::coverage(&e.events)).round() as u64;
            lifetime_words += words_read;
            if e.is_finished() {
                finished_book_words.push(words);
                let uncapped: i64 = e.events.iter().map(|ev| ev.duration).sum();
                if uncapped >= 300 {
                    finished_book_wpms.push(words_read as f64 / (uncapped as f64 / 60.0));
                }
            }
        }
    }
    let length_distribution = if all_word_counts.len() >= 3 {
        let mut buckets = [0u32; 5];
        for words in &all_word_counts {
            let slot = match *words {
                0..=49_999 => 0,
                50_000..=99_999 => 1,
                100_000..=149_999 => 2,
                150_000..=249_999 => 3,
                _ => 4,
            };
            buckets[slot] += 1;
        }
        Some(buckets)
    } else {
        None
    };

    OverviewBase {
        all_events,
        daily,
        streaks,
        records,
        forgotten: forgotten_books(entries, tz, day_start, today),
        recap,
        finished_books: finished_timeline(entries, tz, day_start),
        monthly,
        cumulative,
        series: series_breakdown(entries),
        authors: author_breakdown(entries),
        lifetime_words,
        length_distribution,
        finished_book_words,
        finished_book_wpms,
    }
}

/// Computes the overview from a cached [`OverviewBase`]. `window_days =
/// None` means all-time; `Some(n)` scopes the totals tiles and the
/// behaviour charts (hourly, speed, sessions, weekday) to the last `n`
/// *logical* days ending today (not "last n days with data",
/// Kodashboard's KPI bug). The whole-history sections (streaks, year
/// heatmap, monthly) come straight from the base: windowing a streak or a
/// year grid would just lie.
/// The recap composite scoped to one calendar year (spec.md "Recap,
/// per-year variant"): a finished work counts to the year of its finish
/// date, a started work to the year of its first reading day, and time,
/// sessions, the longest streak, and the most-active month are the
/// year's own. Reads only the cached base and the entries, so it never
/// re-opens events; the choice of year belongs to the card alone.
pub fn recap_for_year<Tz: TimeZone>(
    base: &OverviewBase,
    entries: &[Rc<LibraryEntry>],
    tz: &Tz,
    day_start: DayStart,
    year: i32,
    today: NaiveDate,
) -> Recap {
    let events: Vec<PageEvent> = base
        .all_events
        .iter()
        .filter(|e| logical_date(e.start_time, tz, day_start).year() == year)
        .copied()
        .collect();
    let days: std::collections::BTreeSet<NaiveDate> = base
        .daily
        .keys()
        .filter(|d| d.year() == year)
        .copied()
        .collect();
    let sessions = session_summary(&events, tz, day_start);
    let started_works: std::collections::HashSet<(String, String)> = entries
        .iter()
        .filter(|e| {
            e.events
                .first()
                .is_some_and(|first| logical_date(first.start_time, tz, day_start).year() == year)
        })
        .map(|e| crate::library::group_key(&e.book))
        .collect();
    Recap {
        books_started: started_works.len(),
        books_finished: base
            .finished_books
            .iter()
            .filter(|f| f.finish_date.year() == year)
            .count(),
        total_secs: days
            .iter()
            .filter_map(|d| base.daily.get(d))
            .map(|t| t.seconds)
            .sum(),
        longest_streak_days: metrics::streaks(&days, today)
            .longest
            .map(|s| s.days)
            .unwrap_or(0),
        sessions: sessions.count,
        most_active_month: base
            .monthly
            .iter()
            .copied()
            .filter(|(m, s)| m.year() == year && *s > 0)
            .max_by_key(|(_, s)| *s),
    }
}

pub fn overview_windowed<Tz: TimeZone>(
    base: &OverviewBase,
    entries: &[Rc<LibraryEntry>],
    tz: &Tz,
    day_start: DayStart,
    today: NaiveDate,
    window_days: Option<i64>,
) -> Overview {
    let cutoff = window_days.map(|n| today - Duration::days(n - 1));
    let in_window =
        |e: &PageEvent| cutoff.is_none_or(|c| logical_date(e.start_time, tz, day_start) >= c);
    let windowed: Vec<PageEvent> = base
        .all_events
        .iter()
        .copied()
        .filter(|e| in_window(e))
        .collect();
    let windowed_daily = match cutoff {
        Some(c) => base.daily.range(c..).map(|(d, t)| (*d, *t)).collect(),
        None => base.daily.clone(),
    };

    // Windowed totals: event sums, not the cached book counters (those
    // are all-time only; for all-time the two reconcile exactly).
    let mut unique_pages = 0;
    let mut books = 0usize;
    for entry in entries {
        let events: Vec<PageEvent> = entry
            .events
            .iter()
            .copied()
            .filter(|e| in_window(e))
            .collect();
        if events.is_empty() {
            continue;
        }
        books += 1;
        if let Some(pages) = entry.book.pages {
            unique_pages += metrics::unique_pages_read(metrics::coverage(&events), pages);
        }
    }

    // Denominator span for the weekday averages: the window's own calendar
    // start, clamped to the day history actually begins so a young library
    // isn't divided by weekdays that predate it. Deriving it from
    // `windowed_daily`'s first key instead would silently reintroduce the
    // "last n days with data" skew this function's contract rules out.
    let history_start = base.daily.keys().next().copied();
    let weekday_since = match (cutoff, history_start) {
        (Some(c), Some(h)) => c.max(h),
        (None, Some(h)) => h,
        _ => today,
    };

    let speed_bucket = speed_bucket_for(windowed_daily.keys().next().copied(), today);
    let speed = metrics::speed_series(&windowed, tz, speed_bucket, day_start)
        .into_iter()
        .collect();

    let total_secs: i64 = windowed.iter().map(|e| e.duration).sum();
    // This window vs the equal-length window immediately before it. Only for
    // a finite window with a non-empty prior period (else a fake infinite %).
    let period_delta = window_days.and_then(|n| {
        let prev_start = today - Duration::days(2 * n - 1);
        let prev_end = today - Duration::days(n); // the day before this window
        let prev_secs: i64 = base
            .all_events
            .iter()
            .filter(|e| {
                let d = logical_date(e.start_time, tz, day_start);
                d >= prev_start && d <= prev_end
            })
            .map(|e| e.duration)
            .sum();
        (prev_secs > 0).then_some(PeriodDelta {
            current_secs: total_secs,
            prev_secs,
            pct: (total_secs - prev_secs) as f64 / prev_secs as f64,
        })
    });

    Overview {
        total_secs,
        unique_pages,
        books,
        active_days: windowed_daily.len(),
        busiest: windowed_daily
            .iter()
            .max_by_key(|(_, t)| t.seconds)
            .map(|(d, t)| (*d, t.seconds)),
        weekday_avg_secs: weekday_averages(&windowed_daily, weekday_since, today),
        hourly: metrics::hourly_profile(&windowed, tz, day_start),
        monthly: base.monthly.clone(),
        speed,
        speed_bucket,
        speed_by_hour: metrics::speed_by_hour(&windowed, tz),
        cumulative: base.cumulative.clone(),
        sessions: session_summary(&windowed, tz, day_start),
        daily: base.daily.clone(),
        streaks: base.streaks,
        series: base.series.clone(),
        authors: base.authors.clone(),
        lifetime_words: base.lifetime_words,
        length_distribution: base.length_distribution,
        finished_book_words: base.finished_book_words.clone(),
        finished_book_wpms: base.finished_book_wpms.clone(),
        records: base.records.clone(),
        forgotten: base.forgotten.clone(),
        recap: base.recap.clone(),
        finished_books: base.finished_books.clone(),
        period_delta,
    }
}

/// The speed-trend bucket rule, shared with the per-book trend so the
/// two series stay commensurable.
pub fn speed_bucket_for(first: Option<NaiveDate>, today: NaiveDate) -> Bucket {
    match first {
        Some(first) if (today - first).num_days() > 70 => Bucket::Week,
        _ => Bucket::Day,
    }
}

/// Seconds per month, first reading month through today's month, empty
/// months rendered as zeros.
pub fn monthly_totals(
    daily: &BTreeMap<NaiveDate, DayTotal>,
    today: NaiveDate,
) -> Vec<(NaiveDate, i64)> {
    let Some((&first, _)) = daily.iter().next() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut month = first.with_day(1).expect("day 1 exists");
    let last = today.with_day(1).expect("day 1 exists");
    while month <= last {
        out.push((month, 0));
        month = next_month(month);
    }
    for (date, day) in daily {
        let key = date.with_day(1).expect("day 1 exists");
        if let Some(slot) = out.iter_mut().find(|(m, _)| *m == key) {
            slot.1 += day.seconds;
        }
    }
    out
}

/// Running total of daily reading seconds from the first reading day
/// onward, one point per active day (spec.md "Cumulative reading curve").
/// Whole-history: the reading odometer, so the window never rebases it.
fn cumulative_time(daily: &BTreeMap<NaiveDate, DayTotal>) -> Vec<(NaiveDate, i64)> {
    let mut running = 0i64;
    daily
        .iter()
        .map(|(date, total)| {
            running += total.seconds;
            (*date, running)
        })
        .collect()
}

fn next_month(month: NaiveDate) -> NaiveDate {
    let (year, m) = (month.year(), month.month());
    if m == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).expect("valid date")
    } else {
        NaiveDate::from_ymd_opt(year, m + 1, 1).expect("valid date")
    }
}

pub fn session_summary<Tz: TimeZone>(
    events: &[PageEvent],
    tz: &Tz,
    day_start: DayStart,
) -> SessionSummary {
    let sessions = metrics::sessions(events, colophon_core::model::DEFAULT_SESSION_GAP_SECS);
    if sessions.is_empty() {
        return SessionSummary::default();
    }
    let mut lengths: Vec<i64> = sessions.iter().map(|s| s.seconds).collect();
    lengths.sort_unstable();
    let longest = sessions
        .iter()
        .max_by_key(|s| s.seconds)
        .expect("non-empty");

    // Time-weighted typical session: walk the sorted lengths accumulating
    // duration and stop at the halfway point of total reading time. A pile
    // of tiny (tinkering) sessions barely moves it, so it reflects how long
    // real reading sittings run, not how many trivial ones exist.
    let total: i64 = lengths.iter().sum();
    let mut acc = 0i64;
    let mut typical_secs = *lengths.last().expect("non-empty");
    for &len in &lengths {
        acc += len;
        if acc * 2 >= total {
            typical_secs = len;
            break;
        }
    }

    let mut histogram = [0u32; 6];
    for &len in &lengths {
        let slot = SESSION_BUCKETS
            .iter()
            .position(|(_, bound)| len < *bound)
            .unwrap_or(SESSION_BUCKETS.len() - 1);
        histogram[slot] += 1;
    }

    let mut starts_by_hour = [0u32; 24];
    let mut active_days = std::collections::BTreeSet::new();
    for session in &sessions {
        let local = tz
            .timestamp_opt(session.start_time, 0)
            .single()
            .expect("epoch timestamp maps to exactly one instant");
        starts_by_hour[chrono::Timelike::hour(&local) as usize] += 1;
        active_days.insert(logical_date(session.start_time, tz, day_start));
    }
    let per_active_day = sessions.len() as f64 / active_days.len().max(1) as f64;

    SessionSummary {
        count: sessions.len(),
        median_secs: lengths[lengths.len() / 2],
        typical_secs,
        longest_secs: longest.seconds,
        longest_date: Some(logical_date(longest.start_time, tz, day_start)),
        histogram,
        starts_by_hour,
        per_active_day,
    }
}

/// A single reader-profile trait: a plain-language label and the number
/// behind it (spec.md "Reader profile").
pub struct ProfileTrait {
    pub label: &'static str,
    pub detail: String,
}

/// The three synthesised reader-profile traits, or `None` when there is too
/// little reading in the window for them to mean anything.
pub struct ReaderProfile {
    pub chronotype: ProfileTrait,
    pub session_style: ProfileTrait,
    pub weekly_rhythm: ProfileTrait,
    /// Author-diversity trait; `None` below three distinct authors.
    pub variety: Option<ProfileTrait>,
    /// Word-count traits; `None` below three finished books with a
    /// provided EPUB (spec.md word-count lane).
    pub length: Option<ProfileTrait>,
    pub pace: Option<ProfileTrait>,
}

/// Below this much reading in the window the profile is suppressed rather
/// than reporting noise (spec.md "Reader profile").
const PROFILE_MIN_SECS: i64 = 3600;

/// Synthesises the reader profile from an already-computed [`Overview`]
/// (classification only, no new data). Respects the window through the
/// Overview's windowed hourly/session/weekday fields.
pub fn reader_profile(o: &Overview) -> Option<ReaderProfile> {
    if o.total_secs < PROFILE_MIN_SECS || o.sessions.count == 0 {
        return None;
    }

    // Chronotype: the peak hour of the whole-week hour-of-day totals.
    let mut hours = [0i64; 24];
    for row in &o.hourly {
        for (h, secs) in row.iter().enumerate() {
            hours[h] += secs;
        }
    }
    let peak = (0..24).max_by_key(|&h| hours[h]).unwrap_or(0) as u32;
    let chronotype = ProfileTrait {
        label: match peak {
            5..=10 => "Early bird",
            11..=16 => "Daytime reader",
            17..=20 => "Evening reader",
            _ => "Night owl",
        },
        detail: format!("peak around {}", crate::fmt::hour_label(peak)),
    };

    // Session style from the time-weighted typical session, not the plain
    // median: a heap of tiny device-tinkering sessions drags the median down
    // and mislabels a real reader a "Sipper", but holds little actual time so
    // it barely moves the typical (spec.md "Reader profile").
    let typical = o.sessions.typical_secs;
    let session_style = if typical >= 45 * 60 {
        ProfileTrait {
            label: "Marathoner",
            detail: format!("typical session {}", crate::fmt::humanize_secs(typical)),
        }
    } else if typical <= 10 * 60 {
        ProfileTrait {
            label: "Sipper",
            detail: format!(
                "short sittings, typically {}",
                crate::fmt::humanize_secs(typical)
            ),
        }
    } else {
        ProfileTrait {
            label: "Steady",
            detail: format!("typical session {}", crate::fmt::humanize_secs(typical)),
        }
    };

    // Weekly rhythm: Sat/Sun mean vs Mon-Fri mean.
    let weekday_mean = o.weekday_avg_secs[0..5].iter().sum::<i64>() as f64 / 5.0;
    let weekend_mean = o.weekday_avg_secs[5..7].iter().sum::<i64>() as f64 / 2.0;
    let weekly_rhythm = if weekday_mean <= 0.0 {
        ProfileTrait {
            label: if weekend_mean > 0.0 {
                "Weekend reader"
            } else {
                "All week"
            },
            detail: "weekends only".into(),
        }
    } else {
        let ratio = weekend_mean / weekday_mean;
        if ratio >= 1.3 {
            ProfileTrait {
                label: "Weekend reader",
                detail: format!("{ratio:.1}x more on weekends"),
            }
        } else if ratio <= 0.77 {
            ProfileTrait {
                label: "Weekday reader",
                detail: format!("{:.1}x more on weekdays", 1.0 / ratio.max(0.01)),
            }
        } else {
            ProfileTrait {
                label: "All week",
                detail: "weekdays and weekends alike".into(),
            }
        }
    };

    Some(ReaderProfile {
        chronotype,
        session_style,
        weekly_rhythm,
        variety: variety_trait(&o.authors),
        length: length_trait(&o.finished_book_words),
        pace: pace_trait(&o.finished_book_wpms),
    })
}

/// Mean seconds per weekday, denominator = occurrences of that weekday in
/// [`since`, today] inclusive. Empty history yields zeros.
///
/// `since` is the caller's business precisely because it must not be read
/// off `daily`'s own first key: inside a time window that would make the
/// denominator "days since your first *active* day in the window", which
/// inflates every bar whenever a window opens on a quiet stretch. See the
/// call in [`overview_windowed`].
pub fn weekday_averages(
    daily: &BTreeMap<NaiveDate, DayTotal>,
    since: NaiveDate,
    today: NaiveDate,
) -> [i64; 7] {
    if daily.is_empty() {
        return [0; 7];
    }
    let mut totals = [0i64; 7];
    for (date, day) in daily {
        totals[date.weekday().num_days_from_monday() as usize] += day.seconds;
    }
    let mut out = [0i64; 7];
    for (weekday, total) in totals.into_iter().enumerate() {
        let count = weekday_occurrences(since, today, weekday);
        out[weekday] = if count > 0 { total / count } else { 0 };
    }
    out
}

/// How many times weekday `w` (0 = Monday) occurs in [from, to] inclusive.
fn weekday_occurrences(from: NaiveDate, to: NaiveDate, weekday: usize) -> i64 {
    if to < from {
        return 0;
    }
    let span_days = (to - from).num_days() + 1;
    let first_w = from.weekday().num_days_from_monday() as i64;
    let offset = (weekday as i64 - first_w).rem_euclid(7);
    if offset >= span_days {
        0
    } else {
        (span_days - offset - 1) / 7 + 1
    }
}

/// Per-page reading intensity for the activity strip (spec.md Tier A
/// #5), on the stable current page axis. Display uses sqrt scaling
/// capped at the 90th percentile (KoShelf's numbers), so one page you
/// fell asleep on doesn't flatten the rest of the book.
pub struct PageActivity {
    /// The book's current page count (the x axis).
    pub pages: i64,
    /// (page, total seconds, read count), sorted by page; only pages
    /// with any activity appear.
    pub per_page: Vec<(i64, i64, u32)>,
    /// 90th-percentile of the nonzero per-page seconds; the display cap.
    pub cap_secs: i64,
}

pub fn page_activity(entry: &LibraryEntry) -> PageActivity {
    // Already reduced to one row per page by the `page_totals` query, in
    // page order; keep only pages with real (positive-duration) reads.
    let per_page: Vec<(i64, i64, u32)> = entry
        .page_totals
        .iter()
        .filter(|pt| pt.reads > 0)
        .map(|pt| (pt.page, pt.secs, pt.reads))
        .collect();

    let mut durations: Vec<i64> = per_page.iter().map(|&(_, secs, _)| secs).collect();
    durations.sort_unstable();
    let cap_secs = if durations.is_empty() {
        0
    } else {
        durations[(durations.len() * 9 / 10).min(durations.len() - 1)]
    };

    PageActivity {
        pages: entry.book.pages.unwrap_or(0),
        per_page,
        cap_secs,
    }
}

/// Furthest position at/after which a book counts as reached-the-end
/// (spec.md): the last-2 % endpoint the completion detector also uses.
pub const FINISHED_THRESHOLD: f64 = 0.98;

/// Per-book reading progress for the positional span bar (spec.md
/// "Per-book progress display"): the merged read spans, the furthest
/// position reached, and whether that reached the end. `finished` here is
/// *inferred*; the `.sdr` declared status overrides it when the user has
/// provided the book's sidecar.
pub struct Progress {
    pub spans: Vec<(f64, f64)>,
    pub furthest: f64,
    pub finished: bool,
    /// Interval-union unique pages logged, out of `pages`. `None` when the
    /// book's page count is unknown (the stat hides rather than zeroing).
    pub unique_pages: Option<i64>,
    pub pages: Option<i64>,
}

pub fn progress(entry: &LibraryEntry) -> Progress {
    let spans = metrics::coverage_spans(&entry.events);
    let furthest = metrics::furthest_position(&entry.events);
    Progress {
        spans,
        furthest,
        finished: entry.is_finished(),
        unique_pages: entry.unique_pages,
        pages: entry.book.pages,
    }
}

/// Inferred read-throughs for one book (spec.md "Completion").
pub fn book_completions(entry: &LibraryEntry) -> Vec<colophon_core::Completion> {
    // Completions are page-derived: an unknown page count hides them.
    let Some(pages) = entry.book.pages else {
        return Vec::new();
    };
    metrics::completions(&entry.events, pages, &metrics::CompletionConfig::default())
}

pub struct BookDetail {
    /// Uncapped total, the raw sum ("total time spent on this book").
    pub total_secs: i64,
    /// Capped total, what the device shows as "time spent reading".
    pub capped_secs: i64,
    pub days_reading: usize,
    pub avg_secs_per_day: i64,
    pub avg_secs_per_page: Option<f64>,
    pub start_date: Option<NaiveDate>,
    pub last_date: Option<NaiveDate>,
    pub sessions: usize,
    pub longest_session_secs: i64,
    /// KOReader's estimate: (pages - last_page) * capped avg_time.
    pub est_secs_left: Option<i64>,
    /// KOReader's estimate: today + time_left / (capped secs per day).
    pub est_finish: Option<NaiveDate>,
    /// How much to trust the estimate, from the evidence behind it
    /// ("high"/"medium"/"low"); `None` when there is no estimate.
    pub est_confidence: Option<&'static str>,
    /// Recent-pace read: this book's last 7 days vs the 7 before, when it
    /// has been read recently.
    pub momentum: Option<Momentum>,
    /// Current-axis pages visited more than once (re-read detection).
    pub revisited_pages: usize,
    /// Words in the book, from the user-provided EPUB (spec.md "Words in
    /// book"); `None` without one, which hides the word rows.
    pub words: Option<u64>,
    /// `round(words x coverage)`: the words on the pages actually logged
    /// (spec.md "Words read"). `None` when the words or the page count
    /// are unknown.
    pub words_read: Option<u64>,
    /// True words per minute (spec.md "True WPM"): words read over
    /// uncapped minutes, shown from 300 s of reading.
    pub wpm: Option<f64>,
}

/// A per-book recent-pace read (spec.md "Reading momentum").
#[derive(Debug, Clone, PartialEq)]
pub struct Momentum {
    pub label: &'static str,
    pub detail: String,
}

/// One book's annotations as the cross-book browser shows them (spec.md
/// "Annotation browser (cross-book)"): the group is the book, the entries
/// are that book's annotations in book order.
#[derive(Debug, Clone)]
pub struct CrossBookAnnotationGroup {
    pub book_id: i64,
    pub book_title: String,
    pub entries: Vec<colophon_core::sidecar::Annotation>,
    pub gaps: colophon_core::sidecar::AnnotationGaps,
}

/// Every annotation from every provided sidecar, grouped by book in
/// library order (the order the sidebar shows). Hidden upstream when no
/// provided sidecar carries annotations (the data-provision principle).
pub fn annotations_across_books(entries: &[Rc<LibraryEntry>]) -> Vec<CrossBookAnnotationGroup> {
    entries
        .iter()
        .filter(|e| !e.annotations.is_empty())
        .map(|e| CrossBookAnnotationGroup {
            book_id: e.book.id,
            book_title: crate::library::display_title(&e.book).to_string(),
            entries: annotations_in_book_order(&e.annotations),
            gaps: e.annotation_gaps,
        })
        .collect()
}

/// Browser order for a book's sidecar annotations (spec.md "Annotation
/// browser"): book order by rescaled position, ties broken by the
/// sidecar's own page. Annotations with no known position follow, in the
/// sidecar's own order.
pub fn annotations_in_book_order(
    annotations: &[colophon_core::sidecar::Annotation],
) -> Vec<colophon_core::sidecar::Annotation> {
    use std::cmp::Ordering;
    let mut out = annotations.to_vec();
    out.sort_by(|a, b| match (a.position, b.position) {
        (Some(x), Some(y)) => x.total_cmp(&y).then_with(|| a.pageno.cmp(&b.pageno)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    out
}

pub fn book_detail<Tz: TimeZone>(
    entry: &LibraryEntry,
    tz: &Tz,
    day_start: DayStart,
    today: NaiveDate,
) -> BookDetail {
    let book = &entry.book;
    let events = &entry.events;

    let dates: std::collections::BTreeSet<NaiveDate> = events
        .iter()
        .filter(|e| e.duration > 0)
        .map(|e| logical_date(e.start_time, tz, day_start))
        .collect();
    let days_reading = dates.len();

    let sessions = metrics::sessions(events, colophon_core::model::DEFAULT_SESSION_GAP_SECS);
    let avg_secs_per_page = metrics::avg_seconds_per_page(entry.capped_secs, entry.view_pages);

    // KOReader's time-left/finish-date math (main.lua:1641-1643), capped
    // numbers throughout, so Colophon never contradicts the device.
    let pages_left = book
        .pages
        .and_then(|pages| entry.last_page.map(|lp| (pages - lp).max(0)));
    let est_secs_left =
        pages_left.and_then(|left| avg_secs_per_page.map(|avg| (left as f64 * avg) as i64));
    let est_finish = est_secs_left.and_then(|left| {
        if days_reading == 0 || entry.capped_secs == 0 {
            return None;
        }
        let per_day = entry.capped_secs as f64 / days_reading as f64;
        let days = (left as f64 / per_day).ceil() as i64;
        today.checked_add_signed(Duration::days(days))
    });
    // How trustworthy that estimate is, from how many days feed the pace.
    let est_confidence = est_finish.map(|_| match days_reading {
        d if d >= 7 => "high",
        d if d >= 3 => "medium",
        _ => "low",
    });

    let momentum = reading_momentum(events, tz, day_start, today);

    let mut detail = BookDetail {
        total_secs: book.total_read_time,
        capped_secs: entry.capped_secs,
        days_reading,
        avg_secs_per_day: if days_reading > 0 {
            entry.capped_secs / days_reading as i64
        } else {
            0
        },
        avg_secs_per_page,
        start_date: dates.iter().next().copied(),
        last_date: dates.iter().next_back().copied(),
        sessions: sessions.len(),
        longest_session_secs: sessions.iter().map(|s| s.seconds).max().unwrap_or(0),
        est_secs_left,
        est_finish,
        est_confidence,
        momentum,
        revisited_pages: entry.page_totals.iter().filter(|p| p.reads > 1).count(),
        words: entry.word_count,
        words_read: None,
        wpm: None,
    };
    // The word axis (spec.md "Words read", "True WPM"): carried from the
    // page coverage, and hidden with the page-derived stats when the
    // page count is unknown. WPM runs on the uncapped time and only
    // shows from 300 s of reading.
    if let Some(words) = entry.word_count
        && book.pages.is_some()
    {
        let coverage = metrics::coverage(events);
        let words_read = (words as f64 * coverage).round() as u64;
        detail.words_read = Some(words_read);
        let uncapped: i64 = events.iter().map(|e| e.duration).sum();
        if uncapped >= 300 {
            detail.wpm = Some(words_read as f64 / (uncapped as f64 / 60.0));
        }
    }
    detail
}

/// This book's last 7 days against the 7 before them (spec.md "Reading
/// momentum"). `None` when it has not been read in the last 7 days (there is
/// no current pace to describe). Going from nothing to something reads as
/// picking up.
fn reading_momentum<Tz: TimeZone>(
    events: &[PageEvent],
    tz: &Tz,
    day_start: DayStart,
    today: NaiveDate,
) -> Option<Momentum> {
    let last_start = today - Duration::days(6);
    let prev_start = today - Duration::days(13);
    let prev_end = today - Duration::days(7);
    let sum_between = |lo: NaiveDate, hi: NaiveDate| -> i64 {
        events
            .iter()
            .filter(|e| {
                let d = logical_date(e.start_time, tz, day_start);
                d >= lo && d <= hi
            })
            .map(|e| e.duration)
            .sum()
    };
    let last = sum_between(last_start, today);
    if last == 0 {
        return None;
    }
    let prev = sum_between(prev_start, prev_end);
    let (label, detail) = if prev == 0 {
        (
            "Picking up",
            format!("{} this week", crate::fmt::humanize_secs(last)),
        )
    } else {
        let ratio = last as f64 / prev as f64;
        if ratio >= 1.15 {
            ("Picking up", format!("{ratio:.1}x last week"))
        } else if ratio <= 0.85 {
            (
                "Slowing down",
                format!("{:.1}x less than last week", 1.0 / ratio.max(0.01)),
            )
        } else {
            ("Holding steady", "about the same as last week".into())
        }
    };
    Some(Momentum { label, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use colophon_core::Book;

    fn date(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn ts(y: i32, m: u32, d: u32, h: u32) -> i64 {
        Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap().timestamp()
    }

    fn ev(page: i64, start_time: i64, duration: i64) -> PageEvent {
        PageEvent {
            book_id: 1,
            page,
            start_time,
            duration,
            total_pages: 100,
        }
    }

    /// One-shot overview (base + windowed), exercising the real two-step
    /// path the window drives via its cache.
    fn overview<Tz: TimeZone>(
        entries: &[Rc<LibraryEntry>],
        tz: &Tz,
        today: NaiveDate,
        window_days: Option<i64>,
    ) -> Overview {
        let base = overview_base(entries, tz, DayStart::MIDNIGHT, today);
        overview_windowed(&base, entries, tz, DayStart::MIDNIGHT, today, window_days)
    }

    fn entry(events: Vec<PageEvent>) -> Rc<LibraryEntry> {
        titled_entry(events, "T", "A")
    }

    #[expect(dead_code, reason = "retained for future D3 variant tests")]
    fn events_for(title: &str) -> Vec<PageEvent> {
        // Deterministic filler reads; the D3 tests only exercise grouping.
        let n = if title.contains('B') || title.ends_with('B') {
            2
        } else {
            3
        };
        (1..=n)
            .map(|p| PageEvent {
                book_id: 1,
                page: p,
                start_time: p * 1000,
                duration: 600,
                total_pages: 100,
            })
            .collect()
    }

    fn titled_entry(events: Vec<PageEvent>, title: &str, authors: &str) -> Rc<LibraryEntry> {
        let total: i64 = events.iter().map(|e| e.duration).sum();
        Rc::new(LibraryEntry {
            book: Book {
                id: 1,
                all_ids: vec![1],
                title: title.into(),
                authors: authors.into(),
                notes: 0,
                highlights: 0,
                pages: Some(100),
                series: None,
                language: None,
                md5: None,
                total_read_time: total,
                total_read_pages: 0,
                last_open: 0,
            },
            unique_pages: Some(0),
            events,
            page_totals: Vec::new(),
            capped_secs: total,
            view_pages: 50,
            last_page: Some(50),
            declared_status: None,
            sidecar_error: None,
            annotations: Vec::new(),
            annotation_gaps: Default::default(),
            word_count: None,
        })
    }

    #[test]
    fn weekday_occurrences_counts_inclusively() {
        // 2026-06-29 is a Monday; two full weeks = 2 of each weekday.
        assert_eq!(
            weekday_occurrences(date("2026-06-29"), date("2026-07-12"), 0),
            2
        );
        // Mon..Wed span contains one Monday, one Wednesday, zero Fridays.
        assert_eq!(
            weekday_occurrences(date("2026-06-29"), date("2026-07-01"), 0),
            1
        );
        assert_eq!(
            weekday_occurrences(date("2026-06-29"), date("2026-07-01"), 2),
            1
        );
        assert_eq!(
            weekday_occurrences(date("2026-06-29"), date("2026-07-01"), 4),
            0
        );
    }

    #[test]
    fn weekday_averages_normalize_by_elapsed_weekdays() {
        // Reading 600 s on each of two consecutive Mondays, today is the
        // second Monday: average Monday = 600, not 1200 (raw-sum skew).
        let mut daily = BTreeMap::new();
        daily.insert(
            date("2026-06-29"),
            DayTotal {
                seconds: 600,
                ..Default::default()
            },
        );
        daily.insert(
            date("2026-07-06"),
            DayTotal {
                seconds: 600,
                ..Default::default()
            },
        );
        let avg = weekday_averages(&daily, date("2026-06-29"), date("2026-07-06"));
        assert_eq!(avg[0], 600);
        assert_eq!(avg[1], 0);
    }

    #[test]
    fn weekday_averages_divide_by_the_window_not_the_first_active_day() {
        // One Monday's reading inside a window that opened three Mondays
        // earlier. The denominator must be the window's four Mondays, not
        // the one-and-a-bit since reading resumed: taking the span from the
        // map's own first key is the "last n days with data" skew.
        let mut daily = BTreeMap::new();
        daily.insert(
            date("2026-07-20"),
            DayTotal {
                seconds: 3600,
                ..Default::default()
            },
        );
        let today = date("2026-07-30");

        let windowed = weekday_averages(&daily, date("2026-07-01"), today);
        assert_eq!(windowed[0], 900, "3600s over the window's four Mondays");

        // The old behaviour, kept here as the thing we must not do: spanning
        // from the first active day sees only two Mondays and doubles it.
        let from_first_active = weekday_averages(&daily, date("2026-07-20"), today);
        assert_eq!(from_first_active[0], 1800);
    }

    #[test]
    fn weekday_averages_are_empty_without_history() {
        let daily = BTreeMap::new();
        assert_eq!(
            weekday_averages(&daily, date("2026-07-01"), date("2026-07-30")),
            [0; 7]
        );
    }

    #[test]
    fn monthly_totals_render_empty_months() {
        let mut daily = BTreeMap::new();
        daily.insert(
            date("2026-03-15"),
            DayTotal {
                seconds: 100,
                ..Default::default()
            },
        );
        daily.insert(
            date("2026-06-01"),
            DayTotal {
                seconds: 200,
                ..Default::default()
            },
        );
        let months = monthly_totals(&daily, date("2026-07-03"));
        let expected = [
            (date("2026-03-01"), 100),
            (date("2026-04-01"), 0),
            (date("2026-05-01"), 0),
            (date("2026-06-01"), 200),
            (date("2026-07-01"), 0),
        ];
        assert_eq!(months, expected);
    }

    #[test]
    fn session_summary_buckets_and_records() {
        // Three sessions: 2 min, 20 min, 90 min, on different days.
        let mut events = Vec::new();
        for (day, pages) in [(1, 2), (2, 20), (3, 90)] {
            for i in 0..pages {
                events.push(ev(i + 1, ts(2026, 7, day, 10) + i * 60, 60));
            }
        }
        let summary = session_summary(&events, &Utc, DayStart::MIDNIGHT);
        assert_eq!(summary.count, 3);
        assert_eq!(summary.median_secs, 20 * 60);
        // Most reading time is in the 90-min session, so that is the typical.
        assert_eq!(summary.typical_secs, 90 * 60);
        assert_eq!(summary.longest_secs, 90 * 60);
        assert_eq!(summary.longest_date, Some(date("2026-07-03")));
        assert_eq!(summary.histogram, [1, 0, 1, 0, 1, 0]);
    }

    #[test]
    fn typical_session_ignores_tinkering_noise() {
        // 30 one-minute tinkering sessions, then 5 real 20-minute reads.
        let mut events = Vec::new();
        for d in 1..=30 {
            events.push(ev(1, ts(2026, 5, d, 8), 60));
        }
        for d in 1..=5 {
            for i in 0..20 {
                events.push(ev(i + 1, ts(2026, 6, d, 8) + i * 60, 60));
            }
        }
        let s = session_summary(&events, &Utc, DayStart::MIDNIGHT);
        // The plain median is dragged to the tiny end (would read "Sipper")...
        assert_eq!(s.median_secs, 60);
        // ...but the time-weighted typical reflects the real 20-minute reads.
        assert_eq!(s.typical_secs, 20 * 60);
    }

    #[test]
    fn overview_picks_daily_then_weekly_speed_buckets() {
        // 9 days of history: daily buckets.
        let young = entry(vec![ev(1, ts(2026, 6, 24, 10), 60)]);
        let ov = overview(&[young], &Utc, date("2026-07-03"), None);
        assert_eq!(ov.speed_bucket, Bucket::Day);

        // Half a year: weekly buckets.
        let old = entry(vec![ev(1, ts(2026, 1, 1, 10), 60)]);
        let ov = overview(&[old], &Utc, date("2026-07-03"), None);
        assert_eq!(ov.speed_bucket, Bucket::Week);
        assert!(!ov.speed.is_empty());
    }

    #[test]
    fn overview_window_scopes_totals_but_not_history() {
        // One old book (June 1) and one recent (July 2-3).
        let old = entry(vec![ev(1, ts(2026, 6, 1, 10), 600)]);
        let recent = entry(vec![
            ev(1, ts(2026, 7, 2, 10), 60),
            ev(2, ts(2026, 7, 3, 10), 120),
        ]);
        let ov = overview(&[old, recent], &Utc, date("2026-07-03"), Some(30));

        // Windowed tiles: only the recent book's events count.
        assert_eq!(ov.total_secs, 180);
        assert_eq!(ov.books, 1);
        assert_eq!(ov.active_days, 2);

        // Whole-history sections still see June: monthly covers Jun+Jul,
        // and the daily map keeps the old day for the year heatmap.
        assert_eq!(ov.monthly.len(), 2);
        assert!(ov.daily.contains_key(&date("2026-06-01")));

        // A 1-day window cuts yesterday's event too.
        let recent2 = entry(vec![
            ev(1, ts(2026, 7, 2, 10), 60),
            ev(2, ts(2026, 7, 3, 10), 120),
        ]);
        let ov = overview(&[recent2], &Utc, date("2026-07-03"), Some(1));
        assert_eq!(ov.total_secs, 120);
    }

    #[test]
    fn session_summary_tracks_starts_and_density() {
        // Two sessions on one day (10:00, 21:00), one the next (10:00).
        let mut events = vec![
            ev(1, ts(2026, 7, 1, 10), 60),
            ev(2, ts(2026, 7, 1, 21), 60),
            ev(3, ts(2026, 7, 2, 10), 60),
        ];
        events.sort_by_key(|e| e.start_time);
        let summary = session_summary(&events, &Utc, DayStart::MIDNIGHT);
        assert_eq!(summary.count, 3);
        assert_eq!(summary.starts_by_hour[10], 2);
        assert_eq!(summary.starts_by_hour[21], 1);
        assert!((summary.per_active_day - 1.5).abs() < 1e-9);
    }

    #[test]
    fn overview_sums_and_streaks() {
        let a = entry(vec![
            ev(1, ts(2026, 7, 2, 10), 60),
            ev(2, ts(2026, 7, 3, 10), 120),
        ]);
        let b = entry(vec![ev(1, ts(2026, 7, 3, 12), 30)]);
        let ov = overview(&[a, b], &Utc, date("2026-07-03"), None);
        assert_eq!(ov.books, 2);
        assert_eq!(ov.total_secs, 210);
        assert_eq!(ov.active_days, 2);
        assert_eq!(ov.streaks.current.unwrap().days, 2);
        assert_eq!(ov.busiest.unwrap().0, date("2026-07-03"));
        assert_eq!(ov.busiest.unwrap().1, 150);
    }

    #[test]
    fn day_start_moves_the_bucket_boundary_everywhere() {
        // One sitting spanning midnight: 2026-07-01 23:30 and 2026-07-02
        // 00:30. Under a 04:00 day start both events share the logical
        // day 2026-07-01, which moves the daily map, the windowed
        // overview, and the book's last-read date together; midnight
        // keeps the plain two-day split.
        let events = vec![
            ev(1, ts(2026, 7, 1, 23) + 1800, 600),
            ev(2, ts(2026, 7, 2, 0) + 1800, 600),
        ];
        let entries = vec![entry(events)];
        let day_start = DayStart(4 * 60);

        let base = overview_base(&entries, &Utc, day_start, date("2026-07-02"));
        assert_eq!(base.daily.len(), 1);
        assert!(base.daily.contains_key(&date("2026-07-01")));

        let overview = overview_windowed(
            &base,
            &entries,
            &Utc,
            day_start,
            date("2026-07-02"),
            Some(30),
        );
        assert_eq!(overview.total_secs, 1200);
        assert_eq!(overview.active_days, 1);

        let detail = book_detail(&entries[0], &Utc, day_start, date("2026-07-02"));
        assert_eq!(detail.last_date, Some(date("2026-07-01")));

        let base_midnight = overview_base(&entries, &Utc, DayStart::MIDNIGHT, date("2026-07-02"));
        assert_eq!(base_midnight.daily.len(), 2);
    }

    fn annotation(
        kind: colophon_core::sidecar::AnnotationKind,
    ) -> colophon_core::sidecar::Annotation {
        colophon_core::sidecar::Annotation {
            kind,
            position: None,
            pageno: None,
            page_label: None,
            text: None,
            note: None,
            datetime: None,
            start: None,
            end: None,
        }
    }

    #[test]
    fn unplaced_annotations_follow_in_their_own_order() {
        use colophon_core::sidecar::{Annotation, AnnotationKind};
        let mk = |text: &str, position: Option<f64>, pageno: Option<i64>| Annotation {
            position,
            pageno,
            text: Some(text.into()),
            ..annotation(AnnotationKind::Highlight)
        };
        let ordered = annotations_in_book_order(&[
            mk("z, page out of range", None, Some(900)),
            mk("late", Some(0.9), Some(90)),
            mk("a, no page", None, None),
            mk("early", Some(0.1), Some(10)),
            mk("m, page only", None, Some(3)),
        ]);
        let texts: Vec<_> = ordered.iter().filter_map(|a| a.text.as_deref()).collect();
        assert_eq!(
            texts,
            [
                "early",
                "late",
                "z, page out of range",
                "a, no page",
                "m, page only"
            ]
        );
    }

    #[test]
    fn annotations_list_in_book_order_not_creation_order() {
        use colophon_core::sidecar::{Annotation, AnnotationKind};
        let mk = |position: f64, pageno: i64, kind: AnnotationKind| Annotation {
            position: Some(position),
            pageno: Some(pageno),
            ..annotation(kind)
        };
        // The sidecar stores creation order: a bookmark added late sits
        // behind pages of later highlights.
        let annos = vec![
            mk(0.6, 120, AnnotationKind::Highlight),
            mk(0.2, 40, AnnotationKind::Bookmark),
            mk(0.4, 80, AnnotationKind::Note),
        ];
        let ordered = annotations_in_book_order(&annos);
        let positions: Vec<_> = ordered.iter().filter_map(|a| a.position).collect();
        assert_eq!(positions, vec![0.2, 0.4, 0.6]);
        assert_eq!(ordered[0].kind, AnnotationKind::Bookmark);
        // No annotations: nothing to list, the section stays hidden.
        assert!(annotations_in_book_order(&[]).is_empty());
    }

    #[test]
    fn book_detail_uses_koreader_estimate_math() {
        // 50 view-pages read in 5000 s capped over one day; avg_time =
        // 100 s/page; 50 pages left => 5000 s left; per-day = 5000 =>
        // finish tomorrow.
        let events: Vec<_> = (1..=50)
            .map(|p| ev(p, ts(2026, 7, 3, 8) + p * 100, 100))
            .collect();
        let e = entry(events);
        let d = book_detail(&e, &Utc, DayStart::MIDNIGHT, date("2026-07-03"));
        assert_eq!(d.days_reading, 1);
        assert_eq!(d.avg_secs_per_page, Some(100.0));
        assert_eq!(d.est_secs_left, Some(5000));
        assert_eq!(d.est_finish, Some(date("2026-07-04")));
        assert_eq!(d.sessions, 1);
        assert_eq!(d.longest_session_secs, 5000);
        assert_eq!(d.start_date, Some(date("2026-07-03")));
    }

    #[test]
    fn page_activity_aggregates_on_the_stable_axis() {
        use colophon_core::PageTotal;
        let mut e = entry(Vec::new());
        // page_totals arrive pre-grouped, one row per page, ordered by page.
        // Page 5 read twice (100 s), page 6 once (30 s); ten light pages to
        // give the percentile something to cap against.
        let mut page_totals = vec![
            PageTotal {
                page: 5,
                secs: 100,
                reads: 2,
            },
            PageTotal {
                page: 6,
                secs: 30,
                reads: 1,
            },
        ];
        for p in 10..20 {
            page_totals.push(PageTotal {
                page: p,
                secs: 10,
                reads: 1,
            });
        }
        Rc::get_mut(&mut e).unwrap().page_totals = page_totals;

        let activity = page_activity(&e);
        assert_eq!(activity.pages, 100);
        assert_eq!(activity.per_page[0], (5, 100, 2));
        assert_eq!(activity.per_page[1], (6, 30, 1));
        assert_eq!(activity.per_page.len(), 12);
        // p90 of [10x10, 30, 100]: index (12-1)*9/10 = 9 -> 30.
        assert_eq!(activity.cap_secs, 30);
    }

    fn base_overview() -> Overview {
        Overview {
            lifetime_words: 0,
            length_distribution: None,
            finished_book_words: Vec::new(),
            finished_book_wpms: Vec::new(),
            total_secs: 7200,
            unique_pages: 0,
            books: 1,
            active_days: 3,
            busiest: None,
            daily: BTreeMap::new(),
            streaks: colophon_core::Streaks::default(),
            weekday_avg_secs: [0; 7],
            hourly: [[0i64; 24]; 7],
            monthly: Vec::new(),
            speed: Vec::new(),
            speed_bucket: Bucket::Day,
            speed_by_hour: [SpeedPoint {
                pages: 0,
                seconds: 0,
                pages_per_hour: 0.0,
            }; 24],
            cumulative: Vec::new(),
            sessions: SessionSummary {
                count: 3,
                median_secs: 1800,
                ..Default::default()
            },
            series: Vec::new(),
            authors: Vec::new(),
            records: Records::default(),
            forgotten: Vec::new(),
            recap: Recap::default(),
            finished_books: Vec::new(),
            period_delta: None,
        }
    }

    #[test]
    fn reader_profile_classifies_traits() {
        let mut o = base_overview();
        o.hourly[2][23] = 1000; // Wednesday 23:00 is the peak hour
        o.sessions.typical_secs = 50 * 60; // marathoner (classified on typical)
        o.weekday_avg_secs = [100, 100, 100, 100, 100, 400, 400]; // weekend-heavy
        let p = reader_profile(&o).expect("enough data");
        assert_eq!(p.chronotype.label, "Night owl");
        assert_eq!(p.session_style.label, "Marathoner");
        assert_eq!(p.weekly_rhythm.label, "Weekend reader");
        assert!(p.variety.is_none()); // no authors in the base fixture
    }

    #[test]
    fn series_breakdown_groups_dedupes_and_skips_placeholders() {
        let mk = |title: &str, series: Option<&str>, last: i64| {
            // Reading pages 1..=last of 100; last==100 reaches the end.
            let events: Vec<_> = (1..=last).map(|p| ev(p, p * 60, 60)).collect();
            let mut e = entry(events);
            let b = Rc::get_mut(&mut e).unwrap();
            b.book.title = title.into();
            b.book.series = series.map(|s| s.into());
            b.book.total_read_time = last * 60;
            e
        };
        let entries = vec![
            mk("Novel One", Some("Series One #2"), 100), // finished
            mk("Novel Two", Some("Series Two #21"), 50), // two files,
            mk("Novel Two", Some("Series Two #21"), 40), // one work
            mk("A README", Some("N/A"), 30),             // skipped
            mk("Loose", None, 20),                       // skipped
        ];
        let series = series_breakdown(&entries);
        assert_eq!(series.len(), 2);
        let series_one = series.iter().find(|s| s.name == "Series One").unwrap();
        assert_eq!((series_one.books, series_one.finished), (1, 1));
        let series_two = series.iter().find(|s| s.name == "Series Two").unwrap();
        assert_eq!((series_two.books, series_two.finished), (1, 0)); // two files, one work
        assert_eq!(series_two.total_secs, (50 + 40) * 60); // both files' time
    }

    #[test]
    fn author_breakdown_ranks_by_time_dedupes_and_skips_placeholders() {
        let mk = |title: &str, author: &str, last: i64| {
            // Reading pages 1..=last of 100; last==100 reaches the end.
            let events: Vec<_> = (1..=last).map(|p| ev(p, p * 60, 60)).collect();
            let mut e = entry(events);
            let b = Rc::get_mut(&mut e).unwrap();
            b.book.title = title.into();
            b.book.authors = author.into();
            b.book.total_read_time = last * 60;
            e
        };
        let entries = vec![
            mk("Alpha", "Robin Hobb", 100),     // finished
            mk("Beta", "Robin Hobb", 30),       // second work, same author
            mk("Gamma", "Terry Pratchett", 50), // two files,
            mk("Gamma", "Terry Pratchett", 40), // one work
            mk("Loose", "", 40),                // skipped (no author)
            mk("Placeholder", "N/A", 40),       // skipped
        ];
        let authors = author_breakdown(&entries);
        assert_eq!(authors.len(), 2);
        // Ranked by time: Hobb 130 min > Pratchett 90 min.
        assert_eq!(authors[0].name, "Robin Hobb");
        assert_eq!((authors[0].books, authors[0].finished), (2, 1));
        assert_eq!(authors[0].total_secs, (100 + 30) * 60);
        assert_eq!(authors[1].name, "Terry Pratchett");
        assert_eq!((authors[1].books, authors[1].finished), (1, 0)); // two files, one work
        assert_eq!(authors[1].total_secs, (50 + 40) * 60);
    }

    #[test]
    fn length_and_pace_traits_classify_and_suppress() {
        // Below three finished books: suppressed.
        assert!(length_trait(&[40_000, 50_000]).is_none());
        assert!(pace_trait(&[150.0, 200.0]).is_none());
        // Median words 40k -> short; 90k -> mid; 160k -> long.
        assert_eq!(
            length_trait(&[35_000, 40_000, 45_000]).unwrap().label,
            "Short-book reader"
        );
        assert_eq!(
            length_trait(&[85_000, 90_000, 95_000]).unwrap().label,
            "Mid-length reader"
        );
        assert_eq!(
            length_trait(&[150_000, 160_000, 170_000]).unwrap().label,
            "Long-book reader"
        );
        // Pace: 150/200/250 WPM -> savorer (median 200 sits in the low third).
        assert_eq!(pace_trait(&[150.0, 200.0, 250.0]).unwrap().label, "Savorer");
        assert_eq!(
            pace_trait(&[240.0, 300.0, 350.0]).unwrap().label,
            "Speed-reader"
        );
        assert_eq!(
            pace_trait(&[200.0, 240.0, 280.0]).unwrap().label,
            "Steady pacer"
        );
    }

    #[test]
    fn variety_trait_thresholds_and_suppression() {
        let mk = |name: &str, secs: i64| AuthorStat {
            name: name.into(),
            books: 1,
            finished: 0,
            total_secs: secs,
        };
        // Under three distinct authors: suppressed.
        assert!(variety_trait(&[mk("A", 100), mk("B", 100)]).is_none());
        // One author dominates among three: 1 - HHI = 0.185 -> focused.
        let focused = variety_trait(&[mk("A", 900), mk("B", 50), mk("C", 50)]).unwrap();
        assert_eq!(focused.label, "Focused reader");
        // Five even authors: 1 - HHI = 0.8 -> eclectic.
        let even5: Vec<_> = ["A", "B", "C", "D", "E"]
            .iter()
            .map(|n| mk(n, 100))
            .collect();
        assert_eq!(variety_trait(&even5).unwrap().label, "Eclectic reader");
        // Three even authors: 1 - HHI = 0.667 -> varied (between the poles).
        let even3: Vec<_> = ["A", "B", "C"].iter().map(|n| mk(n, 100)).collect();
        assert_eq!(variety_trait(&even3).unwrap().label, "Varied reader");
    }

    #[test]
    fn personal_records_finds_all_time_bests() {
        let mut events = Vec::new();
        // Jun 1: pages 1..=5, 60s each -> 300s, 5 pages.
        for p in 1..=5 {
            events.push(ev(p, ts(2026, 6, 1, 8) + p * 100, 60));
        }
        // Jun 2: pages 6..=20 back to back -> one 1800s session, 15 pages.
        for p in 6..=20 {
            events.push(ev(p, ts(2026, 6, 2, 8) + (p - 6) * 130, 120));
        }
        let daily = metrics::daily_totals(&events, &Utc, DayStart::MIDNIGHT);
        let sessions = session_summary(&events, &Utc, DayStart::MIDNIGHT);
        let records = personal_records(&sessions, &daily);
        assert_eq!(records.biggest_day_date, Some(date("2026-06-02")));
        assert_eq!(records.biggest_day_secs, 1800);
        assert_eq!(records.most_pages, 15);
        assert_eq!(records.most_pages_date, Some(date("2026-06-02")));
        assert_eq!(records.longest_session_date, Some(date("2026-06-02")));
        assert_eq!(records.longest_session_secs, 1800);
    }

    #[test]
    fn forgotten_books_lists_stale_unfinished_deduped_by_work() {
        let today = date("2026-07-05");
        // Read pages 1..=last of 100 on a given June day.
        let mk = |title: &str, day: u32, last: i64| {
            let events: Vec<_> = (1..=last)
                .map(|p| ev(p, ts(2026, 6, day, 8) + p, 60))
                .collect();
            let mut e = entry(events);
            Rc::get_mut(&mut e).unwrap().book.title = title.into();
            e
        };
        let entries = vec![
            mk("Stale", 1, 40),    // Jun 1 -> 34d ago, unfinished -> forgotten
            mk("Recent", 20, 40),  // Jun 20 -> 15d ago -> not forgotten
            mk("Done", 1, 100),    // Jun 1 but reached the end -> skipped
            mk("TwoFile", 1, 40),  // old copy of a work,
            mk("TwoFile", 25, 30), // recent copy dates the work -> not forgotten
        ];
        let forgotten = forgotten_books(&entries, &Utc, DayStart::MIDNIGHT, today);
        assert_eq!(
            forgotten
                .iter()
                .map(|f| f.title.as_str())
                .collect::<Vec<_>>(),
            ["Stale"]
        );
        assert_eq!(forgotten[0].days_since, 34);
    }

    #[test]
    fn period_delta_compares_to_previous_window_or_none() {
        let today = date("2026-07-30");
        let mut events = Vec::new();
        for p in 1..=10 {
            events.push(ev(p, ts(2026, 6, 15, 8) + p, 60)); // previous 30d: 600s
        }
        for p in 1..=20 {
            events.push(ev(p, ts(2026, 7, 15, 8) + p, 60)); // current 30d: 1200s
        }
        let mk = || entry(events.clone());
        let d = overview(&[mk()], &Utc, today, Some(30))
            .period_delta
            .expect("finite window with prior data");
        assert_eq!((d.current_secs, d.prev_secs), (1200, 600));
        assert!((d.pct - 1.0).abs() < 1e-9); // +100%
        // All-time has no previous period.
        assert!(overview(&[mk()], &Utc, today, None).period_delta.is_none());
    }

    #[test]
    fn period_delta_none_when_prior_window_empty() {
        let today = date("2026-07-30");
        let events: Vec<_> = (1..=5).map(|p| ev(p, ts(2026, 7, 15, 8) + p, 60)).collect();
        assert!(
            overview(&[entry(events)], &Utc, today, Some(30))
                .period_delta
                .is_none()
        );
    }

    #[test]
    fn recap_composes_whole_history_highlights() {
        let today = date("2026-07-30");
        let mk = |title: &str, day: u32, last: i64| {
            let events: Vec<_> = (1..=last)
                .map(|p| ev(p, ts(2026, 7, day, 8) + p, 60))
                .collect();
            let mut e = entry(events);
            Rc::get_mut(&mut e).unwrap().book.title = title.into();
            e
        };
        let entries = vec![
            mk("Done", 5, 100),     // reached the end
            mk("AlsoDone", 6, 100), // reached the end
            mk("WIP", 7, 40),       // unfinished
        ];
        let recap = overview(&entries, &Utc, today, None).recap;
        assert_eq!(recap.books_started, 3);
        assert_eq!(recap.books_finished, 2);
        assert!((recap.completion_rate().unwrap() - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(recap.total_secs, (100 + 100 + 40) * 60);
        assert_eq!(
            recap.most_active_month,
            Some((date("2026-07-01"), (100 + 100 + 40) * 60))
        );
        assert!(recap.sessions >= 1);
    }

    #[test]
    fn recap_for_year_scopes_every_number() {
        let today = date("2026-07-30");
        let mk = |title: &str, year: i32, month: u32, day: u32, last: i64| {
            let events: Vec<_> = (1..=last)
                .map(|p| ev(p, ts(year, month, day, 8) + p, 60))
                .collect();
            let mut e = entry(events);
            Rc::get_mut(&mut e).unwrap().book.title = title.into();
            e
        };
        let entries = vec![
            mk("DoneThisYear", 2026, 7, 5, 100), // finished in 2026
            mk("DoneLastYear", 2025, 7, 5, 100), // finished in 2025
            mk("WIP", 2026, 7, 7, 40),           // started 2026, unfinished
        ];
        let base = overview_base(&entries, &Utc, DayStart::MIDNIGHT, today);

        let y2026 = recap_for_year(&base, &entries, &Utc, DayStart::MIDNIGHT, 2026, today);
        assert_eq!(y2026.books_started, 2);
        assert_eq!(y2026.books_finished, 1);
        assert_eq!(y2026.total_secs, (100 + 40) * 60);
        assert_eq!(
            y2026.most_active_month,
            Some((date("2026-07-01"), (100 + 40) * 60))
        );
        assert_eq!(y2026.longest_streak_days, 1);

        let y2025 = recap_for_year(&base, &entries, &Utc, DayStart::MIDNIGHT, 2025, today);
        assert_eq!(y2025.books_started, 1);
        assert_eq!(y2025.books_finished, 1);
        assert_eq!(y2025.total_secs, 100 * 60);
        assert_eq!(
            y2025.most_active_month,
            Some((date("2025-07-01"), 100 * 60))
        );

        // A year with no reading is empty, not zeros-dressed-up.
        let y2024 = recap_for_year(&base, &entries, &Utc, DayStart::MIDNIGHT, 2024, today);
        assert!(y2024.is_empty());
    }

    #[test]
    fn annotations_group_by_book_in_library_order() {
        use colophon_core::sidecar::Annotation;
        let ann = |position: f64| Annotation {
            position: Some(position),
            pageno: Some(1),
            ..annotation(colophon_core::sidecar::AnnotationKind::Highlight)
        };
        let mk = |id: i64, title: &str, mut anns: Vec<Annotation>| {
            anns.sort_by(|a, b| a.position.partial_cmp(&b.position).unwrap());
            let mut e = entry(Vec::new());
            let book = Rc::get_mut(&mut e).unwrap();
            book.book.id = id;
            book.book.title = title.into();
            book.annotations = anns;
            e
        };
        // Library order is the order given: Annotated, Bare, AlsoAnnotated.
        let entries = vec![
            mk(1, "Annotated", vec![ann(0.5), ann(0.1)]),
            mk(2, "Bare", Vec::new()),
            mk(3, "AlsoAnnotated", vec![ann(0.9)]),
        ];
        let groups = annotations_across_books(&entries);
        assert_eq!(
            groups
                .iter()
                .map(|g| g.book_title.as_str())
                .collect::<Vec<_>>(),
            ["Annotated", "AlsoAnnotated"]
        );
        // Entries within a book are in book order, not sidecar order.
        assert_eq!(groups[0].entries.len(), 2);
        assert!(groups[0].entries[0].position < groups[0].entries[1].position);
    }

    #[test]
    fn finished_timeline_dates_and_orders_finished_works() {
        let mk = |title: &str, day: u32, last: i64| {
            let events: Vec<_> = (1..=last)
                .map(|p| ev(p, ts(2026, 7, day, 8) + p, 60))
                .collect();
            let mut e = entry(events);
            Rc::get_mut(&mut e).unwrap().book.title = title.into();
            e
        };
        let entries = vec![
            mk("Early", 5, 100), // read to the end on Jul 5 -> finished
            mk("Late", 20, 100), // read to the end on Jul 20 -> finished
            mk("WIP", 10, 40),   // unfinished -> excluded
        ];
        let tl = finished_timeline(&entries, &Utc, DayStart::MIDNIGHT);
        assert_eq!(
            tl.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(),
            ["Late", "Early"] // most-recent finish first
        );
        assert_eq!(tl[0].finish_date, date("2026-07-20"));
        assert!(tl[0].from_completion); // a full sequential read is detected
    }

    #[test]
    fn reading_momentum_reads_recent_pace() {
        let today = date("2026-07-20");
        // A page turn of `secs` on a given July day. Last 7d = Jul 14..20,
        // previous 7d = Jul 7..13.
        let day = |d: u32, secs: i64| ev(1, ts(2026, 7, d, 8), secs);
        let label = |events: &[PageEvent]| {
            reading_momentum(events, &Utc, DayStart::MIDNIGHT, today).map(|m| m.label)
        };
        assert_eq!(label(&[day(15, 200), day(9, 100)]), Some("Picking up"));
        assert_eq!(label(&[day(15, 100), day(9, 300)]), Some("Slowing down"));
        assert_eq!(label(&[day(15, 100), day(9, 100)]), Some("Holding steady"));
        assert_eq!(label(&[day(15, 100)]), Some("Picking up")); // nothing before
        assert_eq!(label(&[day(1, 100)]), None); // no reading in the last week
    }

    #[test]
    fn estimate_confidence_scales_with_days_of_evidence() {
        // n distinct reading days, unfinished (last_page 50 of 100).
        let conf = |n: i64| {
            let events: Vec<_> = (1..=n)
                .map(|d| ev(d, ts(2026, 7, d as u32, 8), 60))
                .collect();
            book_detail(&entry(events), &Utc, DayStart::MIDNIGHT, date("2026-07-20")).est_confidence
        };
        assert_eq!(conf(2), Some("low"));
        assert_eq!(conf(3), Some("medium"));
        assert_eq!(conf(7), Some("high"));
    }

    #[test]
    fn reader_profile_suppressed_without_enough_reading() {
        let mut o = base_overview();
        o.total_secs = 600; // under the hour threshold
        assert!(reader_profile(&o).is_none());
    }

    #[test]
    fn progress_marks_finished_despite_a_leading_gap() {
        // A mid-book-install case: KOReader logged pages 60..=100 of a
        // 100-page book (read from ~59% to the end); the first ~59% was
        // read before KOReader. Furthest reaches the end -> finished, even
        // though coverage (unique pages) is only ~41%.
        let events: Vec<_> = (60..=100)
            .map(|p| ev(p, ts(2026, 6, 1, 8) + p * 60, 60))
            .collect();
        let mut e = entry(events);
        Rc::get_mut(&mut e).unwrap().unique_pages = Some(41);
        let p = progress(&e);
        assert!(p.finished);
        assert!((p.furthest - 1.0).abs() < 1e-9);
        // One contiguous span starting at ~59%, not anchored at 0.
        assert_eq!(p.spans.len(), 1);
        assert!(p.spans[0].0 > 0.5);
    }

    #[test]
    fn progress_not_finished_when_the_end_is_unreached() {
        // Read only the first 40%: not finished, furthest ~0.40.
        let events: Vec<_> = (1..=40)
            .map(|p| ev(p, ts(2026, 6, 1, 8) + p * 60, 60))
            .collect();
        let p = progress(&entry(events));
        assert!(!p.finished);
        assert!((p.furthest - 0.40).abs() < 1e-9);
        assert_eq!(p.spans.len(), 1);
        assert!((p.spans[0].0).abs() < 1e-9); // anchored at the start
    }

    #[test]
    fn book_completions_plumb_through() {
        // A full read at one page a minute is one completion.
        let events: Vec<_> = (1..=100)
            .map(|p| ev(p, ts(2026, 6, 1, 8) + p * 60, 60))
            .collect();
        let e = entry(events);
        let completions = book_completions(&e);
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].pages_read, 100);
    }

    #[test]
    fn book_detail_handles_no_data() {
        let e = Rc::new(LibraryEntry {
            capped_secs: 0,
            view_pages: 0,
            last_page: Some(0),
            events: Vec::new(),
            page_totals: Vec::new(),
            unique_pages: Some(0),
            book: entry(Vec::new()).book.clone(),
            declared_status: None,
            sidecar_error: None,
            annotations: Vec::new(),
            annotation_gaps: Default::default(),
            word_count: None,
        });
        let d = book_detail(&e, &Utc, DayStart::MIDNIGHT, date("2026-07-03"));
        assert_eq!(d.days_reading, 0);
        assert_eq!(d.avg_secs_per_page, None);
        assert_eq!(d.est_finish, None);
        assert_eq!(d.sessions, 0);
    }
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 4).unwrap()
    }

    /// A work with a configurable title/author and finished state. Finished:
    /// a full 100-page read-through, recent. Abandoned: two pages, ancient.
    fn titled_work(title: &str, author: &str, finished: bool, old: bool) -> Rc<LibraryEntry> {
        let pages: Vec<i64> = if finished {
            (1..=100).collect()
        } else {
            vec![1, 2]
        };
        let base = if old { 0 } else { 20_000_000 };
        let events: Vec<PageEvent> = pages
            .iter()
            .enumerate()
            .map(|(i, p)| PageEvent {
                book_id: 1,
                page: *p,
                start_time: base + i as i64 * 86_400,
                duration: 600,
                total_pages: 100,
            })
            .collect();
        titled_entry(events, title, author)
    }

    #[test]
    fn same_title_different_authors_survive_as_separate_works() {
        let entries = vec![
            titled_work("Same Title", "Author A", true, false),
            titled_work("Same Title", "Author B", false, true),
        ];
        let forgotten = forgotten_books(&entries, &Utc, DayStart::MIDNIGHT, today());
        assert_eq!(forgotten.len(), 1, "the abandoned work must survive");
        assert_eq!(forgotten[0].author, "Author B");

        let tl = finished_timeline(&entries, &Utc, DayStart::MIDNIGHT);
        assert_eq!(tl.len(), 1, "the finished work must survive");
        assert_eq!(tl[0].author, "Author A");
    }

    #[test]
    fn one_work_two_files_still_collapses() {
        // The Jingo case: same title AND author, two files. Grouping
        // collapses them; a finished copy keeps the work off the list.
        let entries = vec![
            titled_work("Jingo", "Terry Pratchett", true, false),
            titled_work("Jingo", "Terry Pratchett", false, true),
        ];
        let forgotten = forgotten_books(&entries, &Utc, DayStart::MIDNIGHT, today());
        assert_eq!(forgotten.len(), 0);
    }
}
