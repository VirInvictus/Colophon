//! Read-only ingestion and metrics for KOReader's `statistics.sqlite3`.
//!
//! Colophon never opens KOReader's live database in place and never
//! writes to a path KOReader owns. Callers copy the file first (see
//! [`db::snapshot`]); this crate opens copies with
//! `SQLITE_OPEN_READ_ONLY` only.
//!
//! Layering:
//! - [`db`] — typed queries over the confirmed schema (RESEARCH.md §1):
//!   md5-merged books, raw `page_stat_data` events, and the canonical-
//!   axis page aggregates computed in SQL (D1: the `page_stat` view
//!   itself is never queried).
//! - [`metrics`] — pure derived-metric functions implementing `spec.md`'s
//!   normative definitions (sessions, streaks, coverage, capped totals,
//!   speed, completion detection).
//! - [`sidecar`] — reads KOReader's per-book `.sdr` sidecar (a Lua table,
//!   read as data and never run) for the user-declared finished status the
//!   stats DB doesn't carry.
//! - [`model`] — the plain types both share.
//! - [`wordcount`] — EPUB word counts and the partial-MD5 file identity
//!   for the user-provided library files (the word-count axis).

pub mod db;
mod luatable;
pub mod metrics;
pub mod model;
pub mod sidecar;
pub mod wordcount;

pub use db::{EXPECTED_SCHEMA_VERSION, StatsDb, snapshot};
pub use model::{
    Book, Completion, DayTotal, PageEvent, PageTotal, RescaledEvent, Session, SpeedPoint, Streak,
    Streaks,
};
pub use sidecar::{
    Anchor, Annotation, AnnotationGaps, AnnotationKind, ReadStatus, SidecarError, SidecarMeta,
};
