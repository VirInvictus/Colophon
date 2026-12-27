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

/// One annotation: its kind, its fractional position through the book
/// (rescaled off the sidecar's own page count, so it lands correctly on
/// whatever the current pagination is), and the content the annotation
/// browser shows. `text` is the device-captured excerpt, `note` the
/// user's note; a bookmark carries neither.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub kind: AnnotationKind,
    /// Position in `[0, 1]` through the book.
    pub position: f64,
    /// The page in the sidecar's own pagination.
    pub pageno: i64,
    /// The highlighted excerpt, when the device captured one.
    pub text: Option<String>,
    /// The user's note attached to the annotation.
    pub note: Option<String>,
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
    /// Highlights, notes, and bookmarks as position markers.
    pub annotations: Vec<Annotation>,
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
    // Annotations carry a per-book page count that may differ from the
    // current pagination, so rescale each to a fraction of the book.
    let doc_pages = field(&table, "doc_pages", Value::as_i64)?.filter(|&p| p > 0);
    let annotations = match (doc_pages, table.get("annotations")) {
        (Some(pages), Some(list)) => {
            let list = list
                .as_table()
                .ok_or(SidecarError::WrongType("annotations"))?;
            parse_annotations(list, pages)?
        }
        _ => Vec::new(),
    };
    Ok(SidecarMeta {
        partial_md5,
        percent_finished,
        status,
        annotations,
    })
}

fn parse_annotations(list: &Table, doc_pages: i64) -> Result<Vec<Annotation>, SidecarError> {
    let mut out = Vec::new();
    for item in list.items().values() {
        let a = item
            .as_table()
            .ok_or(SidecarError::WrongType("annotations"))?;
        let Some(pageno) = field(a, "pageno", Value::as_i64)? else {
            continue;
        };
        let note = field(a, "note", Value::as_text)?;
        let text = field(a, "text", Value::as_text)?;
        let drawer = field(a, "drawer", Value::as_text)?;
        // getBookmarkType precedence: note wins, then highlight, else bookmark.
        let kind = if note.as_deref().is_some_and(|n| !n.is_empty()) {
            AnnotationKind::Note
        } else if drawer.is_some() || text.as_deref().is_some_and(|t| !t.is_empty()) {
            AnnotationKind::Highlight
        } else {
            AnnotationKind::Bookmark
        };
        let position = (pageno as f64 / doc_pages as f64).clamp(0.0, 1.0);
        out.push(Annotation {
            kind,
            position,
            pageno,
            text,
            note,
        });
    }
    Ok(out)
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
        assert!((meta.annotations[0].position - 0.5).abs() < 1e-9);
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
        assert_eq!(meta.annotations[0].pageno, 50);
        assert_eq!(meta.annotations[1].note.as_deref(), Some("why I marked it"));
        assert_eq!(meta.annotations[1].pageno, 80);
        assert_eq!(meta.annotations[2].text, None);
        assert_eq!(meta.annotations[2].note, None);
        assert_eq!(meta.annotations[2].pageno, 10);
        assert!((meta.annotations[0].position - 0.25).abs() < 1e-9);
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
