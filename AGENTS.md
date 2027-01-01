# AGENTS.md — Colophon

Per-project guidance. Overrides `~/.zcode/AGENTS.md` (the house file)
where the two conflict; read the house file first for the general house
style (portfolio doc set, git habits, prose style, etc.); this file only
covers what's specific to Colophon.

## What this project is

A native GTK4 desktop app (no libadwaita since v2.0.0) that turns
KOReader's reading statistics into attractive, varied graphs and widgets. The explicit reason
it exists: every KOReader stats tool Brandon has found is a web dashboard or
a self-hosted Docker instance, and he doesn't want that. See `README.md` and
`spec.md`.

## Where this stands right now (prose written 2026-07-16 at v2.1.0; current release v2.7.1)

**Shipped 2.1.** Phases 0 through 4.6 plus Phase 7 (device auto-pull,
v1.1.0) and Phase 6 (the de-adwaita migration, v2.0.0) are complete. Two
releases followed the migration: **v2.0.1** scoped the focus ring to
discrete interactive controls (`button`/`entry`/`switch`/`scale`
`:focus-visible`), ending the accent flash a bare modifier press used to
fire across every widget in the focus chain; **v2.1.0** added the
speed-by-hour chart and the cumulative reading curve. **v2.2.0**
(2026-09-04) closed the three latent defects the 2026-08-09 sweep had
carried, as D1-D3. **v2.3.0** (2026-09-06) shipped the Phase 5 day-start
shift: spec "Day" defines the logical reading day, core `DayStart` plumbs
through every day-bucketed metric, and the `day-start-minutes` GSettings
key gets a Preferences row. **v2.3.1** (2026-09-06) vendored the Flatpak
cargo sources (`generated-sources.json` + `scripts/
flatpak-cargo-generator.py`), closing the offline-build gap. **v2.4.0**
(2026-09-06) shipped the annotation browser: `sidecar::Annotation` now
carries page/excerpt/note and the book page lists them per spec
"Annotation browser". The
spec is fully built and the app is the portfolio's de-adwaita pilot, the
template for Atrium/Conservatory/Viaduct/Framework. Scaffolding was
Sonnet's, everything since is Fable's. Phase 6e's scriptable polish tail
shipped with the migration (2026-07-10); what remains of Phase 6 is only
Brandon's hands-on confirmation pass (roadmap 6e). Phase 5 is the
post-1.0 candidate list, and each item needs its own go/no-go; the big
one, a word-count axis, was GO'd 2026-09-12 and shipped as v2.6.0
(spec amended first; the granted zip dependency; EPUBs provisioned on
the sidecar pattern: explicit path, partial-MD5 verified, cached,
origin remembered for auto-pull). The blitz also shipped the GO'd year
pager, per-year recap, and cross-book annotation browser (v2.5.0);
declined and recorded: export PNG/CSV, dragon-themer/custom palettes.
**v2.6.1** (2026-11-17) is a dependency-security maintenance release:
the cargo-deny advisories gate is green again (rusqlite 0.41.1 carries
the bundled-SQLite CVE fix; zip sits on its fixed 9.x line), the
chrono-unmaintained advisory is ignored with its rationale recorded in
`deny.toml`, and the MSRV floor is dependency-driven at 1.89.
**v2.6.2** (2026-11-17) ports release.yml to a deterministic read of the
annotated tag (issue #8: `--notes-from-tag` can silently fall back to
the commit message under Actions; the v2.5.0/v2.6.0 release bodies were
repaired in place from their tag messages, 2026-11-17).
**v2.6.3** (2026-12-27) replaced the `mlua` VM with a passive parser
(issue #12): `luatable.rs` reads KOReader's table literals under fixed
limits and never runs them. Don't bring a Lua VM back for this.
**v2.7.0** (2026-12-27) split annotation content from position (issue
#13): `Annotation::position` is optional, only placed entries get a
marker, and a malformed row costs only itself (`AnnotationGaps` counts
what was lost).
**v2.7.1** (2026-12-31) refreshes the pinned Rust toolchain action
and replaces yanked field-offset 0.3.6 with 0.3.8, retaining the
RustSec gate and synchronizing the Flatpak vendor sources (#14).

Phase 6f opened later for packaging: the Flatpak moved to the GNOME 50
runtime and the build was verified for real (2026-07-23), and the cargo
sources are vendored (v2.3.1), so 6f has nothing left open.

**Read `roadmap.md`'s "Known defects" section for the metric layer's
history before touching it.** The 2026-08-09 sweep fixed five live bugs and
carried three latent ones with their triggers and fix shapes: merged books
conflating two page axes (`db.rs` `page_totals`/`rescaled_events`), a NULL
`pages` silently zeroing a book's page-derived stats, and three
library-wide aggregations in `stats.rs` deduping on title alone where
`library.rs::group_key`'s `(title, authors)` is the project's definition of
a work. v2.2.0 closed all three; the section stays as the record of what
moved and why.

Architecture worth knowing before you touch code:

- **`colophon-core`** is the read-only ingestion + pure derived-metric layer:
  the typed query layer over the confirmed KOReader schema (md5-merged books,
  raw events, and the D1 canonical-axis page aggregates computed in SQL from
  the raw rows rather than the `page_stat` view, which is never queried),
  WAL-safe `snapshot()` (the source
  db is never opened in place), the metric functions (sessions, daily totals,
  streaks, interval-union coverage, capped/uncapped totals, speed series,
  completion detection), and `sidecar` (over `luatable`, a passive
  bounded reader for KOReader's Lua tables; joins `partial_md5_checksum` → `book.md5`).
- **`colophon`** is the plain-GTK4 app: a GtkPaned shell with one flat
  headerbar and an F9 sidebar toggle (Viaduct-style composite templates,
  GSettings, `gio::spawn_blocking` for db work, no tokio). Sidebar "All
  Books" overview + per-book detail, both respecting the junk filter.
  Overview aggregates live in `src/stats.rs` (pure, tested), split into
  `OverviewBase` (window-independent, cached) and the windowed charts so a
  window toggle stays cheap. Charts are custom cairo on `GtkDrawingArea`
  (`src/charts/`), no charting crate. Eight themes drive both the
  app-owned generated stylesheet and the chart colours from one `Theme`;
  the provider registers just above USER priority so a global
  ~/.config/gtk-4.0/gtk.css skin can't half-override the in-app palettes.
  Follow-system dark/light reads org.freedesktop.portal.Settings over gio
  D-Bus (dark default when no portal answers); small owned widgets replace
  the adw ones (`ui/clamp.rs`, `ui/rows.rs`, the toast/banner revealers in
  `window.ui`).
- **Packaging**: Meson wrapper + `.desktop` + AppStream metainfo + Flatpak
  (`org.virinvictus.Colophon.json`, GNOME 50, `--filesystem=host:ro`).
  Crate sources are vendored (`generated-sources.json`, regen:
  `uv run scripts/flatpak-cargo-generator.py Cargo.lock -o
  generated-sources.json`), so the build needs no network; regen is part of
  any dependency change. The app-id migrates to
  io.github.virinvictus.Colophon (decided 2026-09-12); the rename and the
  Flathub submission prep ride the lane-order call.

Standing rules that still bind post-1.0: every new widget's metric lands in
`spec.md` first; ask before adding any dependency; Colophon reads only
paths the user has explicitly given it (the remembered stats-db source and
each attached sidecar's remembered origin; auto-pull keeps those fresh on
mount, see spec "Device auto-pull"), never scans or discovers device files,
and any stat needing a file the user has not provided stays hidden until
they add it.

Real sample databases and `.sdr` sidecars from Brandon's own Kindle live at
`research/samples/` (**gitignored, never commit them**); the on-device plugin
Lua source is checked into `research/koreader-plugin-src/`. Standing errand:
re-import `statistics.sqlite3` after finishing each book so the completions
timeline and estimate-accuracy data grow richer over time.

## Spec discipline

`spec.md`'s derived-metric definitions are normative: if a widget shows a
number KOReader also shows, it must use KOReader's math (capped totals for
its "time spent reading" and estimates) so the app never disagrees with
the device. New metrics must be defined in `spec.md` before they're built.

## Hard constraints

- **Read-only, always.** Colophon must never open KOReader's live database
  file in place, and must never write anything to a path KOReader owns.
  Always operate on a copy. This is non-negotiable: it's someone's actual
  reading history and device state. (The house rules this section used to
  restate, no-Docker and local-first, live in `~/.zcode/AGENTS.md`; the
  no-Docker rule is the entire reason this project exists instead of the
  web dashboards it replaced.)

## Stack

Rust 2024, plain GTK4 (v4_16; libadwaita removed in v2.0.0), `rusqlite`
(read-only opens only). Two-crate workspace (`colophon-core`, `colophon`),
matching the shape of `Viaduct`/`Conservatory` rather than Atrium's
six-crate split; this project doesn't need that much separation yet.
Charts are hand-drawn cairo (decided Phase 3; no charting crate).

Toolchain floor: `rust-version = 1.89`, dependency-driven since v2.6.1
(rusqlite 0.41, the first line carrying the libsqlite3-sys advisory
floor, needs 1.89; the highest source feature, `#[expect]`, is 1.81).
There is
deliberately **no** rust-toolchain.toml (recorded decision, 2026-09-15):
each environment pins its own Rust where it matters (CI on stable in the
pinned Fedora 44 container, the Flatpak on the runtime's
`rust-stable//25.08` extension, local dev on the rustup default), and a
repo pin would bind only local dev while needing a forever-bump.

## Naming

"Colophon": a printer's mark historically placed at the end of a book
recording production details (press, date, edition). The metaphor: this app
is the technical production record of *how a book was read*, not printed.
Fits the workspace's book-craft naming vein (`Bindery`, `oceanstrip`) without
colliding with anything else in `~/.gitrepos/`.

## Release flow

Commit and push verified work (the standing push grant in the global file;
force-pushes still need approval), wait for CI to go green, then tag:
annotated `vX.Y.Z` at the release commit, message = that release's
patchnotes entry verbatim (`--cleanup=verbatim`; the full tag procedure
lives in `~/.zcode/AGENTS.md`). Version carriers: `VERSION`, the
workspace `Cargo.toml`, and the Meson wrapper's `project(... version:)`,
plus the AppStream metainfo and README Status line riding
the same release commit.
