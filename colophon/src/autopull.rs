//! Device auto-pull support (spec "Device auto-pull"): sidecar origin
//! bookkeeping and the re-copy pass that runs before an automatic import.
//! Std-only and window-free so it stays unit-testable; the mount watch and
//! import trigger live in `ui::window`.

use std::fs;
use std::path::{Path, PathBuf};

use colophon_core::sidecar::{self, SidecarError, SidecarMeta};

/// Remember where a sidecar was attached from, as `<md5>.origin` beside the
/// cached `<md5>.lua`. Best-effort: auto-pull is an enhancement, so a
/// failure to record the origin must never fail the attach itself.
pub fn remember_origin(sidecar_dir: &Path, md5: &str, origin: &Path) {
    let _ = fs::create_dir_all(sidecar_dir);
    let _ = fs::write(
        sidecar_dir.join(format!("{}.origin", md5.to_lowercase())),
        origin.display().to_string(),
    );
}

/// Every remembered (md5, origin path) pair in the cache dir.
pub fn origins(sidecar_dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(sidecar_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("origin") {
            continue;
        }
        let Some(md5) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Ok(raw) = fs::read_to_string(&path) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                out.push((md5.to_string(), PathBuf::from(trimmed)));
            }
        }
    }
    out
}

/// Whether a sidecar belongs to the book with `md5`. Some document types
/// carry no checksum to check, and those are taken on the user's word.
fn belongs_to(meta: &SidecarMeta, md5: &str) -> bool {
    meta.partial_md5
        .as_ref()
        .is_none_or(|file_md5| file_md5.eq_ignore_ascii_case(md5))
}

/// Verify a user-picked sidecar and cache it for the book with `md5`. The
/// cache receives the very bytes that were checked, not a second read of a
/// file that may have changed. The error is a message for the user.
pub fn attach_sidecar(sidecar_dir: &Path, md5: &str, source: &Path) -> Result<(), String> {
    let read = |e| format!("Couldn't read that sidecar: {e}");
    let bytes = sidecar::read_sidecar_file(source).map_err(read)?;
    let meta = sidecar::parse_sidecar_bytes(&bytes).map_err(read)?;
    if !belongs_to(&meta, md5) {
        return Err("That sidecar belongs to a different book".into());
    }
    fs::create_dir_all(sidecar_dir)
        .and_then(|()| {
            fs::write(
                sidecar_dir.join(format!("{}.lua", md5.to_lowercase())),
                bytes,
            )
        })
        .map_err(|e| format!("Couldn't save the sidecar: {e}"))?;
    remember_origin(sidecar_dir, md5, source);
    Ok(())
}

/// What a sidecar refresh did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SidecarRefresh {
    pub refreshed: usize,
    /// Origins that were there but couldn't be parsed.
    pub rejected: usize,
}

/// Re-copy every cached sidecar whose remembered origin is readable and
/// still verifies (same md5 join as attach). Missing or mismatched origins
/// are skipped, refused ones are counted, and in every case the cache keeps
/// its last good copy.
pub fn refresh_sidecars(sidecar_dir: &Path) -> SidecarRefresh {
    let mut out = SidecarRefresh::default();
    for (md5, origin) in origins(sidecar_dir) {
        let Ok(bytes) = sidecar::read_sidecar_file(&origin).inspect_err(|e| {
            out.rejected += usize::from(!matches!(e, SidecarError::Io(_)));
        }) else {
            continue;
        };
        let Ok(meta) = sidecar::parse_sidecar_bytes(&bytes) else {
            out.rejected += 1;
            continue;
        };
        if belongs_to(&meta, &md5)
            && fs::write(sidecar_dir.join(format!("{md5}.lua")), bytes).is_ok()
        {
            out.refreshed += 1;
        }
    }
    out
}

/// Re-copy every cached EPUB whose remembered origin is readable and
/// still verifies by its own partial MD5 (the same checksum the attach
/// matched against; spec "User-provided book files (EPUB)").
pub fn refresh_epubs(library_dir: &Path) -> usize {
    let mut refreshed = 0;
    for (md5, origin) in origins(library_dir) {
        match colophon_core::wordcount::partial_md5(&origin) {
            Ok(got) if got.eq_ignore_ascii_case(&md5) => {}
            _ => continue,
        }
        let dest = library_dir.join(format!("{md5}.epub"));
        if fs::copy(&origin, &dest).is_ok() {
            refreshed += 1;
        }
    }
    refreshed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("colophon-autopull-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_sidecar(path: &Path, md5: &str, status: &str) {
        fs::write(
            path,
            format!(
                "return {{ partial_md5_checksum = \"{md5}\", \
                 summary = {{ status = \"{status}\" }} }}"
            ),
        )
        .unwrap();
    }

    #[test]
    fn origin_round_trips() {
        let cache = temp_dir("roundtrip");
        remember_origin(
            &cache,
            "ABC123",
            Path::new("/mnt/Kindle/Books/x.sdr/metadata.epub.lua"),
        );
        let got = origins(&cache);
        assert_eq!(
            got,
            vec![(
                "abc123".to_string(),
                PathBuf::from("/mnt/Kindle/Books/x.sdr/metadata.epub.lua")
            )]
        );
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn refresh_copies_verified_origins() {
        let cache = temp_dir("refresh");
        let device = temp_dir("refresh-device");
        let origin = device.join("metadata.epub.lua");
        write_sidecar(&origin, "abc123", "reading");
        remember_origin(&cache, "abc123", &origin);
        write_sidecar(&cache.join("abc123.lua"), "abc123", "reading");

        // Device copy advances; refresh must pull the new content in.
        write_sidecar(&origin, "abc123", "complete");
        assert_eq!(
            refresh_sidecars(&cache),
            SidecarRefresh {
                refreshed: 1,
                rejected: 0
            }
        );
        let cached = fs::read_to_string(cache.join("abc123.lua")).unwrap();
        assert!(cached.contains("complete"));
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&device);
    }

    #[test]
    fn refresh_skips_missing_and_mismatched_origins() {
        let cache = temp_dir("skip");
        let device = temp_dir("skip-device");

        // Origin vanished (device gone): skipped, cache untouched.
        remember_origin(&cache, "gone11", device.join("nope.lua").as_path());
        write_sidecar(&cache.join("gone11.lua"), "gone11", "reading");

        // Origin now holds a different book: skipped, cache untouched.
        let swapped = device.join("swapped.lua");
        write_sidecar(&swapped, "other9", "complete");
        remember_origin(&cache, "swap22", &swapped);
        write_sidecar(&cache.join("swap22.lua"), "swap22", "reading");

        assert_eq!(refresh_sidecars(&cache), SidecarRefresh::default());
        let kept = fs::read_to_string(cache.join("swap22.lua")).unwrap();
        assert!(kept.contains("reading"));
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&device);
    }

    #[test]
    fn a_refused_origin_is_counted_and_costs_no_other_book() {
        let cache = temp_dir("refused");
        let device = temp_dir("refused-device");
        let bad = device.join("bad.lua");
        fs::write(&bad, "while true do end").unwrap();
        remember_origin(&cache, "bad111", &bad);
        write_sidecar(&cache.join("bad111.lua"), "bad111", "reading");
        let good = device.join("good.lua");
        write_sidecar(&good, "good22", "complete");
        remember_origin(&cache, "good22", &good);

        assert_eq!(
            refresh_sidecars(&cache),
            SidecarRefresh {
                refreshed: 1,
                rejected: 1
            }
        );
        let kept = fs::read_to_string(cache.join("bad111.lua")).unwrap();
        assert!(kept.contains("reading"), "last good copy survives");
        assert_eq!(fs::read_to_string(&bad).unwrap(), "while true do end");
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&device);
    }

    #[test]
    fn attach_caches_only_a_verified_sidecar() {
        let cache = temp_dir("attach");
        let device = temp_dir("attach-device");
        let source = device.join("metadata.epub.lua");

        write_sidecar(&source, "other9", "complete");
        let err = attach_sidecar(&cache, "abc123", &source).unwrap_err();
        assert!(err.contains("different book"));

        fs::write(&source, "return { a = f() }").unwrap();
        let err = attach_sidecar(&cache, "abc123", &source).unwrap_err();
        assert!(err.contains("contains code"));
        assert!(!cache.join("abc123.lua").exists());
        assert!(origins(&cache).is_empty());

        write_sidecar(&source, "ABC123", "complete");
        attach_sidecar(&cache, "ABC123", &source).unwrap();
        assert_eq!(
            fs::read(cache.join("abc123.lua")).unwrap(),
            fs::read(&source).unwrap()
        );
        assert_eq!(origins(&cache), vec![("abc123".to_string(), source)]);
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&device);
    }
}
