//! Reads KOReader's per-book `.sdr` sidecar: the Lua table KOReader writes
//! next to each book (`<book>.sdr/metadata.<ext>.lua`). The stats DB carries
//! no user-declared "finished" flag; the sidecar's `summary.status` is the
//! only source of one, alongside `percent_finished` and the
//! `partial_md5_checksum` that joins back to `book.md5`.
//!
//! The file is untrusted (it holds highlight text and notes, and the user
//! can pick any `.lua`), so it is read as data and never run: `luatable`
//! accepts only the table literals KOReader writes, within fixed limits.
//! Invalid UTF-8 is repaired lossily rather than dropping the whole file.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::luatable::{self, MAX_BYTES, Table, TableError, Value};

/// Why a sidecar was refused. Messages carry no path and no file content.
#[derive(Debug)]
pub enum SidecarError {
    /// The file couldn't be opened or read.
    Io(io::Error),
    /// A folder, pipe, or device rather than a regular file.
    NotAFile,
    /// The table itself was refused.
    Table(TableError),
    /// A field Colophon relies on holds the wrong kind of value.
    WrongType(&'static str),
}

impl fmt::Display for SidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::NotAFile => write!(f, "not a regular file"),
            Self::Table(e) => write!(f, "{e}"),
            Self::WrongType(field) => write!(f, "unexpected value for {field}"),
        }
    }
}

impl std::error::Error for SidecarError {}

impl From<TableError> for SidecarError {
    fn from(e: TableError) -> Self {
        Self::Table(e)
    }
}

/// The user-declared reading status from the sidecar's `summary.status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadStatus {
    Reading,
    Complete,
    Abandoned,
    /// Any other value KOReader might write, preserved verbatim.
    Other(String),
}

impl ReadStatus {
    fn parse(s: &str) -> Self {
        match s {
            "reading" => Self::Reading,
            "complete" => Self::Complete,
            "abandoned" => Self::Abandoned,
            other => Self::Other(other.to_string()),
        }
    }

    /// Whether this declares the book finished.
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Complete)
    }
}

/// KOReader's three annotation kinds, from `getBookmarkType`: a bookmark has
/// no drawer, a note carries a `note`, otherwise it is a highlight
/// (RESEARCH.md §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationKind {
    Bookmark,
    Highlight,
    Note,
}

/// Where KOReader itself anchors an annotation, kept as recorded. It is
/// never converted between kinds or turned into a position.
#[derive(Debug, Clone, PartialEq)]
pub enum Anchor {
    /// Reflowable books (EPUB and friends): a crengine XPointer.
    XPointer(String),
    /// A page in a paged document (PDF, DjVu), for a page bookmark.
    Page(i64),
    /// A point on a page in a paged document, for a highlight.
    Point { page: Option<i64>, x: f64, y: f64 },
}

impl Anchor {
    fn read(value: &Value) -> Option<Self> {
        match value {
            Value::Str(_) => value.as_text().map(Self::XPointer),
            Value::Table(t) => Some(Self::Point {
                page: t.get("page").and_then(Value::as_i64),
                x: t.get("x")?.as_f64()?,
                y: t.get("y")?.as_f64()?,
            }),
            _ => value.as_i64().map(Self::Page),
        }
    }
}

/// One annotation. What was captured and where it sits are independent:
/// a note is worth showing even when nothing says how far through the book
/// it is, so every location field is optional and none is ever guessed.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub kind: AnnotationKind,
    /// Position in `(0, 1]` through the book, rescaled off the sidecar's own
    /// page count so it lands correctly on whatever the current pagination
    /// is. `None` when the page or the page count is missing or they
    /// disagree.
    pub position: Option<f64>,
    /// The page in the sidecar's own pagination, as recorded.
    pub pageno: Option<i64>,
    /// The printed page label, for books that carry one. Not a page index:
    /// it can be a roman numeral or restart partway through.
    pub page_label: Option<String>,
    /// The highlighted excerpt, when the device captured one.
    pub text: Option<String>,
    /// The user's note attached to the annotation.
    pub note: Option<String>,
    /// When it was captured, in KOReader's own format (local time, no zone).
    pub datetime: Option<String>,
    /// KOReader's anchors for the start and end.
    pub start: Option<Anchor>,
    pub end: Option<Anchor>,
}

/// What a sidecar's annotation list held that couldn't be read. Counts
/// only: the content is private, so it never reaches a message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnnotationGaps {
    /// Entries kept without a field that held the wrong kind of value.
    pub partial: usize,
    /// Entries dropped whole: not a table, or nothing usable in it.
    pub rejected: usize,
    /// The list itself wasn't a table.
    pub unreadable_list: bool,
}

/// The fields Colophon reads from a sidecar. All optional: sidecars vary by
/// KOReader version and document type.
#[derive(Debug, Clone, PartialEq)]
pub struct SidecarMeta {
    /// Joins to `book.md5` (KOReader's partial MD5).
    pub partial_md5: Option<String>,
    /// Fraction in `[0, 1]` KOReader records as read.
    pub percent_finished: Option<f64>,
    /// The user-declared status, if any.
    pub status: Option<ReadStatus>,
    /// Highlights, notes, and bookmarks, in the sidecar's own order.
    pub annotations: Vec<Annotation>,
    /// What the annotation list held that couldn't be read.
    pub annotation_gaps: AnnotationGaps,
}

/// Reads one optional field, telling absent apart from the wrong type.
fn field<T>(
    table: &Table,
    name: &'static str,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, SidecarError> {
    table
        .get(name)
        .map(|v| read(v).ok_or(SidecarError::WrongType(name)))
        .transpose()
}

/// Parses a sidecar from raw bytes (a Lua `return { ... }` file).
pub fn parse_sidecar_bytes(bytes: &[u8]) -> Result<SidecarMeta, SidecarError> {
    let table = luatable::parse(bytes)?;
    let partial_md5 = field(&table, "partial_md5_checksum", Value::as_text)?;
    let percent_finished = field(&table, "percent_finished", Value::as_f64)?;
    let status = match table.get("summary") {
        Some(summary) => {
            let summary = summary
                .as_table()
                .ok_or(SidecarError::WrongType("summary"))?;
            field(summary, "status", Value::as_text)?.map(|s| ReadStatus::parse(&s))
        }
        None => None,
    };
    let (annotations, annotation_gaps) = parse_annotations(&table);
    Ok(SidecarMeta {
        partial_md5,
        percent_finished,
        status,
        annotations,
        annotation_gaps,
    })
}

fn parse_annotations(table: &Table) -> (Vec<Annotation>, AnnotationGaps) {
    let mut out = Vec::new();
    let mut gaps = AnnotationGaps::default();
    let Some(list) = table.get("annotations") else {
        return (out, gaps);
    };
    let Some(list) = list.as_table() else {
        gaps.unreadable_list = true;
        return (out, gaps);
    };
    let doc_pages = table.get("doc_pages").and_then(Value::as_i64);
    for item in list.items().values() {
        match item
            .as_table()
            .and_then(|row| parse_annotation(row, doc_pages))
        {
            Some((annotation, complete)) => {
                gaps.partial += usize::from(!complete);
                out.push(annotation);
            }
            None => gaps.rejected += 1,
        }
    }
    (out, gaps)
}

/// One annotation, and whether every field present could be read. `None`
/// when the row has neither content nor a location.
fn parse_annotation(row: &Table, doc_pages: Option<i64>) -> Option<(Annotation, bool)> {
    let mut complete = true;
    let mut text_field = |name| {
        let value = row.get(name)?;
        let text = value.as_text();
        complete &= text.is_some();
        text
    };
    let note = text_field("note");
    let text = text_field("text");
    let datetime = text_field("datetime");
    let page_label = text_field("pageref");
    let mut anchor = |name| {
        let value = row.get(name)?;
        let anchor = Anchor::read(value);
        complete &= anchor.is_some();
        anchor
    };
    // `page` is the start of every annotation, and all a bookmark has.
    let page = anchor("page");
    let start = anchor("pos0").or(page);
    let end = anchor("pos1");
    let pageno = row.get("pageno").and_then(Value::as_i64);
    complete &= pageno.is_some() || row.get("pageno").is_none();

    let has = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.is_empty());
    if !has(&note) && !has(&text) && pageno.is_none() && start.is_none() {
        return None;
    }
    // getBookmarkType precedence: note wins, then highlight, else bookmark.
    let kind = if has(&note) {
        AnnotationKind::Note
    } else if row.get("drawer").is_some() || has(&text) {
        AnnotationKind::Highlight
    } else {
        AnnotationKind::Bookmark
    };
    // The sidecar's page count may differ from the current pagination, so
    // the page becomes a fraction of the book. A page outside that count is
    // left unplaced: clamping would mark a spot nothing recorded.
    let position = pageno
        .zip(doc_pages)
        .filter(|(page, pages)| (1..=*pages).contains(page))
        .map(|(page, pages)| page as f64 / pages as f64);
    let annotation = Annotation {
        kind,
        position,
        pageno,
        page_label,
        text,
        note,
        datetime,
        start,
        end,
    };
    Some((annotation, complete))
}

/// Reads a sidecar's bytes, never more than [`MAX_BYTES`]. A pipe or device
/// is refused before it is opened, since opening one can block.
pub fn read_sidecar_file(path: &Path) -> Result<Vec<u8>, SidecarError> {
    let meta = std::fs::metadata(path).map_err(SidecarError::Io)?;
    if !meta.is_file() {
        return Err(SidecarError::NotAFile);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(SidecarError::Io)?;
    if bytes.len() > MAX_BYTES {
        return Err(TableError::TooLarge.into());
    }
    Ok(bytes)
}

/// Parses a single `<book>.sdr/metadata.*.lua` file.
pub fn parse_sidecar_file(path: &Path) -> Result<SidecarMeta, SidecarError> {
    parse_sidecar_bytes(&read_sidecar_file(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_percent_and_md5() {
        // Synthetic sidecar (fabricated md5, not a real book's).
        let chunk = br#"
            return {
                ["partial_md5_checksum"] = "abc123def456",
                ["percent_finished"] = 1,
                ["summary"] = {
                    ["status"] = "complete",
                    ["modified"] = "2026-07-03",
                },
            }
        "#;
        let meta = parse_sidecar_bytes(chunk).unwrap();
        assert_eq!(meta.partial_md5.as_deref(), Some("abc123def456"));
        assert_eq!(meta.percent_finished, Some(1.0));
        assert_eq!(meta.status, Some(ReadStatus::Complete));
        assert!(meta.status.unwrap().is_finished());
    }

    #[test]
    fn parses_and_classifies_annotations() {
        let chunk = br#"
            return {
                ["doc_pages"] = 100,
                ["annotations"] = {
                    { ["pageno"] = 50, ["drawer"] = "lighten", ["text"] = "a line" },
                    { ["pageno"] = 80, ["text"] = "another", ["note"] = "my note" },
                    { ["pageno"] = 10 },
                },
            }
        "#;
        let meta = parse_sidecar_bytes(chunk).unwrap();
        assert_eq!(meta.annotations.len(), 3);
        // Highlight at 50%, note at 80%, bookmark at 10%.
        assert_eq!(meta.annotations[0].kind, AnnotationKind::Highlight);
        assert!((meta.annotations[0].position.unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(meta.annotations[1].kind, AnnotationKind::Note);
        assert_eq!(meta.annotations[2].kind, AnnotationKind::Bookmark);
    }

    #[test]
    fn annotations_carry_their_content_through() {
        // The browser shows the excerpt and note verbatim, and the page
        // the sidecar recorded, alongside the rescaled position.
        let chunk = br#"
            return {
                ["doc_pages"] = 200,
                ["annotations"] = {
                    { ["pageno"] = 50, ["drawer"] = "lighten", ["text"] = "the excerpt" },
                    { ["pageno"] = 80, ["text"] = "another", ["note"] = "why I marked it" },
                    { ["pageno"] = 10 },
                },
            }
        "#;
        let meta = parse_sidecar_bytes(chunk).unwrap();
        assert_eq!(meta.annotations[0].text.as_deref(), Some("the excerpt"));
        assert_eq!(meta.annotations[0].note, None);
        assert_eq!(meta.annotations[0].pageno, Some(50));
        assert_eq!(meta.annotations[1].note.as_deref(), Some("why I marked it"));
        assert_eq!(meta.annotations[1].pageno, Some(80));
        assert_eq!(meta.annotations[2].text, None);
        assert_eq!(meta.annotations[2].note, None);
        assert_eq!(meta.annotations[2].pageno, Some(10));
        assert!((meta.annotations[0].position.unwrap() - 0.25).abs() < 1e-9);
    }

    #[test]
    fn tolerates_missing_fields_and_bad_utf8() {
        let meta = parse_sidecar_bytes(br#"return { ["percent_finished"] = 0.5 }"#).unwrap();
        assert_eq!(meta.partial_md5, None);
        assert_eq!(meta.status, None);
        assert_eq!(meta.percent_finished, Some(0.5));

        // Invalid UTF-8 inside a string is repaired, not fatal.
        let mut bytes = br#"return { ["partial_md5_checksum"] = "ab"#.to_vec();
        bytes.push(0xff);
        bytes.extend_from_slice(br#"" }"#);
        assert!(parse_sidecar_bytes(&bytes).is_ok());
    }

    #[test]
    fn read_status_parses_known_and_unknown() {
        let mk = |s: &str| {
            let chunk = format!(r#"return {{ ["summary"] = {{ ["status"] = "{s}" }} }}"#);
            parse_sidecar_bytes(chunk.as_bytes())
                .unwrap()
                .status
                .unwrap()
        };
        assert_eq!(mk("reading"), ReadStatus::Reading);
        assert_eq!(mk("complete"), ReadStatus::Complete);
        assert_eq!(mk("abandoned"), ReadStatus::Abandoned);
        assert_eq!(mk("dnf"), ReadStatus::Other("dnf".into()));
        assert!(!ReadStatus::Reading.is_finished());
        assert!(ReadStatus::Complete.is_finished());
    }

    fn parse(chunk: &str) -> SidecarMeta {
        parse_sidecar_bytes(chunk.as_bytes()).unwrap()
    }

    #[test]
    fn content_survives_an_unknown_page_count() {
        for doc_pages in ["", "doc_pages = 0,", "doc_pages = -5,", "doc_pages = {},"] {
            let meta = parse(&format!(
                "return {{ {doc_pages} annotations = {{
                    {{ pageno = 12, drawer = 'lighten', text = 'kept' }},
                }} }}"
            ));
            let a = &meta.annotations[0];
            assert_eq!(a.text.as_deref(), Some("kept"), "{doc_pages}");
            assert_eq!(a.kind, AnnotationKind::Highlight);
            assert_eq!((a.position, a.pageno), (None, Some(12)));
            assert_eq!(meta.annotation_gaps, AnnotationGaps::default());
        }
    }

    #[test]
    fn content_survives_a_missing_page() {
        let meta = parse(
            "return { doc_pages = 100, annotations = {
                { note = 'why', text = 'excerpt', drawer = 'lighten',
                  page = '/body/p[1].0', pos0 = '/body/p[1].0', pos1 = '/body/p[1].9',
                  pageref = 'xii', datetime = '2026-07-08 18:08:38' },
                { page = '/body/p[7].0' },
            } }",
        );
        assert_eq!(
            meta.annotations[0],
            Annotation {
                kind: AnnotationKind::Note,
                position: None,
                pageno: None,
                page_label: Some("xii".into()),
                text: Some("excerpt".into()),
                note: Some("why".into()),
                datetime: Some("2026-07-08 18:08:38".into()),
                start: Some(Anchor::XPointer("/body/p[1].0".into())),
                end: Some(Anchor::XPointer("/body/p[1].9".into())),
            }
        );
        // A page bookmark has only `page` to say where it is.
        assert_eq!(meta.annotations[1].kind, AnnotationKind::Bookmark);
        assert_eq!(
            meta.annotations[1].start,
            Some(Anchor::XPointer("/body/p[7].0".into()))
        );
    }

    #[test]
    fn a_page_outside_the_book_is_kept_but_never_placed() {
        let meta = parse(
            "return { doc_pages = 100, annotations = {
                { pageno = -3, text = 'a' }, { pageno = 0, text = 'b' },
                { pageno = 101, text = 'c' }, { pageno = 100, text = 'd' },
            } }",
        );
        let got: Vec<_> = meta
            .annotations
            .iter()
            .map(|a| (a.pageno.unwrap(), a.position))
            .collect();
        assert_eq!(got, [(-3, None), (0, None), (101, None), (100, Some(1.0))]);
    }

    #[test]
    fn a_malformed_row_costs_only_itself() {
        let meta = parse(
            "return { doc_pages = 100, annotations = {
                [1] = { pageno = 10, text = 'good' },
                [2] = 'not a table',
                [3] = {},
                [4] = { pageno = 'ten', text = 'page unreadable' },
                [5] = { pageno = 50, text = {}, note = 'text unreadable' },
                [7] = { pageno = 90, text = 'past a hole' },
            } }",
        );
        let texts: Vec<_> = meta.annotations.iter().map(|a| a.text.as_deref()).collect();
        assert_eq!(
            texts,
            [
                Some("good"),
                Some("page unreadable"),
                None,
                Some("past a hole")
            ]
        );
        assert_eq!(meta.annotations[2].note.as_deref(), Some("text unreadable"));
        assert_eq!(
            meta.annotation_gaps,
            AnnotationGaps {
                partial: 2,
                rejected: 2,
                unreadable_list: false
            }
        );

        // The rest of the sidecar still counts when the list doesn't.
        let meta = parse("return { summary = { status = 'complete' }, annotations = 3 }");
        assert_eq!(meta.status, Some(ReadStatus::Complete));
        assert!(meta.annotation_gaps.unreadable_list);
    }

    #[test]
    fn the_same_text_at_two_anchors_stays_two_annotations() {
        let meta = parse(
            "return { annotations = {
                { text = 'again', drawer = 'lighten', pos0 = '/p[1].0', pos1 = '/p[1].5' },
                { text = 'again', drawer = 'lighten', pos0 = '/p[9].0', pos1 = '/p[9].5' },
            } }",
        );
        assert_eq!(meta.annotations.len(), 2);
        assert_ne!(meta.annotations[0].start, meta.annotations[1].start);
    }

    #[test]
    fn paged_documents_keep_page_anchors() {
        let meta = parse(
            "return { doc_pages = 10, annotations = {
                { page = 4, pageno = 4, drawer = 'lighten', text = 'pdf',
                  pos0 = { page = 4, x = 10.5, y = 20, zoom = 1.2 },
                  pos1 = { page = 4, x = 90, y = 24.25 } },
                { page = 7, pageno = 7 },
                { page = 8, pageno = 8, text = 'bad point', pos0 = { page = 8 } },
            } }",
        );
        let point = |x, y| Anchor::Point {
            page: Some(4),
            x,
            y,
        };
        assert_eq!(meta.annotations[0].start, Some(point(10.5, 20.0)));
        assert_eq!(meta.annotations[0].end, Some(point(90.0, 24.25)));
        assert_eq!(meta.annotations[1].start, Some(Anchor::Page(7)));
        assert_eq!(meta.annotations[2].start, Some(Anchor::Page(8)));
        assert_eq!(meta.annotation_gaps.partial, 1);
    }

    #[test]
    fn a_wrong_typed_field_is_refused_by_name() {
        for (chunk, name) in [
            (
                "return { partial_md5_checksum = {} }",
                "partial_md5_checksum",
            ),
            ("return { percent_finished = 'lots' }", "percent_finished"),
            ("return { summary = 3 }", "summary"),
        ] {
            let err = parse_sidecar_bytes(chunk.as_bytes()).unwrap_err();
            assert!(matches!(err, SidecarError::WrongType(n) if n == name));
        }
    }

    #[test]
    fn only_bounded_regular_files_are_read() {
        let dir = std::env::temp_dir().join(format!("colophon-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // Sparse, so the oversized file costs no disk.
        let huge = dir.join("huge.lua");
        File::create(&huge)
            .unwrap()
            .set_len(MAX_BYTES as u64 * 64)
            .unwrap();
        assert!(matches!(
            read_sidecar_file(&huge),
            Err(SidecarError::Table(TableError::TooLarge))
        ));
        assert!(matches!(
            read_sidecar_file(&dir),
            Err(SidecarError::NotAFile)
        ));
        assert!(matches!(
            read_sidecar_file(Path::new("/dev/zero")),
            Err(SidecarError::NotAFile)
        ));
        assert!(matches!(
            read_sidecar_file(&dir.join("absent.lua")),
            Err(SidecarError::Io(_))
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The gitignored real sidecars copied from the device; skips cleanly
    /// when they are absent (matches the live-sample DB test).
    fn samples_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../research/samples")
    }

    #[test]
    fn parses_real_finished_sidecar_when_present() {
        // The known real sidecar copied from the device (gitignored);
        // parses as a finished book carrying its md5 join key.
        let path = samples_dir().join("Royal Assassin - Robin Hobb (1705).sdr/metadata.epub.lua");
        if !path.exists() {
            eprintln!("skipping: real sidecar sample absent");
            return;
        }
        let meta = parse_sidecar_file(&path).unwrap();
        assert_eq!(meta.status, Some(ReadStatus::Complete));
        assert_eq!(meta.percent_finished, Some(1.0));
        assert!(meta.partial_md5.is_some_and(|md5| !md5.is_empty()));
    }
}
