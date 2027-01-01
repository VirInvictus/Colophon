# Patchnotes

## v2.7.1 (2026-12-31): Refresh CI and GTK dependencies

A maintenance release with no change to reading data or app features.

- Refresh the pinned `dtolnay/rust-toolchain` action to `d915a31` (#14).
  The action still installs the stable toolchain with rustfmt and clippy.
- Replace GTK's yanked transitive `field-offset` 0.3.6 with 0.3.8.
  The Cargo advisory gate remains strict; the regenerated Flatpak cargo
  sources match the lockfile, including the removed build dependencies.
- Thanks to Dependabot for the CI update.

## v2.7.0 (2026-12-27): Keep every captured note and highlight

Colophon was quietly leaving out some of the annotations in your
sidecars. Nothing on your device was ever changed or lost; they just
weren't shown.

- **Annotations no longer need a page number to appear (#13).** If a
  sidecar didn't record the book's page count, all of its highlights,
  notes, and bookmarks were skipped. If one entry had no page, that entry
  was. They are now listed after the others, marked "location unknown".
- **Markers show only real places.** An entry whose page falls outside
  the book used to be drawn at the very start or end of the activity
  strip. It now gets no marker, and the list says its location is
  unknown.
- **One damaged entry costs only itself.** It used to make Colophon
  refuse the whole sidecar, finished status included. Now the rest is
  read, and the book's page says how many entries couldn't be.
- **The overview's annotation list shows your notes.** When an entry had
  both an excerpt and a note, only the excerpt was listed. Entries there
  now look the same as on the book's page, with the full text of both.
- **KOReader's own details are kept as recorded.** Colophon now reads
  each annotation's exact anchors, capture time, and printed page label.
  Nothing displays them yet.

## v2.6.3 (2026-12-27): Read sidecars without running them

A safety fix for the `.sdr` sidecars you give Colophon. None of your
numbers change.

- **Sidecars are read, never run (#12).** KOReader saves a sidecar as a
  Lua table, and Colophon used to load it by running it in a sandboxed
  Lua VM. The sandbox kept a file away from your disk and network, but
  nothing limited its time or memory, so a damaged or hostile file could
  hang the app or exhaust memory. A small parser now reads the table as
  plain data and refuses anything else. It takes regular files up to
  16 MiB, 64 levels of nesting, and 1,000,000 entries.
- **A sidecar that can't be read says so.** It used to look exactly like
  having no sidecar. The book's page now gives the reason, with the line
  number where there is one, and offers to replace the file. When
  auto-pull meets a bad sidecar on the device, the import message counts
  it and Colophon keeps its last good copy. One bad file never affects
  another book.
- **Adding a sidecar no longer blocks the window.** The file is read in
  the background, and the copy Colophon keeps is the exact data it
  checked.
- **One dependency fewer.** `mlua` and its bundled Lua build are gone.
- **Release titles lose their stray `##`.** The release workflow now
  strips the heading marker from the title on GitHub. The notes
  themselves are still the tag's text, unchanged.
- **Clippy is green again.** Rust 1.101 flags closures around simple
  arithmetic; the two it found are gone, with no change in behavior.

## v2.6.2 (2026-11-17)

A release-engineering fix, cutting its own proof: nothing in the app
changes, and no number moves.

- **Releases are minted from a deterministic read of the annotated
  tag.** release.yml created GitHub Releases with `gh --notes-from-tag`,
  which is unreliable inside Actions: actions/checkout rewrites the
  pushed tag ref to the commit it points at, the annotated tag object
  is gone locally, and gh can silently fall back to the commit message.
  That is exactly what damaged the v2.5.0 and v2.6.0 release bodies
  (repaired in place 2026-11-17 from their tag messages; v2.6.1 got the
  correct body by luck, which is the flakiness that made the bug
  dangerous). The workflow now force-restores the annotated tag object
  after checkout, refuses a lightweight tag with a loud error, and
  writes the verbatim patchnotes entry as the release body with the
  entry's heading line as the title. This release is the end-to-end
  proof: the body below comes from the new path and is byte-identical
  to the tag's annotation.

## v2.6.1 (2026-11-17)

A maintenance release from the CI-repair lane: nothing you see moves,
and none of your numbers change. The continuous-integration gate had
been red for every run since 2026-11-01, and the advisory database it
checks against had grown well past what the original triage recorded;
this release clears it.

- **The SQLite shipped inside Colophon is patched.** rusqlite moves to
  0.41.1, which carries libsqlite3-sys 0.39.1, the fix for
  CVE-2026-119375 in the bundled SQLite. That matters more than it
  sounds: the import dialog accepts any `*.db` file, so SQLite's file
  parser is squarely in Colophon's attack surface.
- **The zip crate moves from 2.4.2 to 9.7.0.** Six RustSec advisories
  against the 2.x line (SUID/SGID preservation, symlink escapes,
  permissions applied through symlinks, a symlink-size extraction
  abort, AES-authentication skipping, local-header name mismatch), each
  fixed only in 9.x. The EPUB reader now skips entries whose names
  cannot be resolved against the central directory (zip 9 makes that
  resolution fallible); every readable document still counts, and no
  word count moves.
- **chrono's "unmaintained" flag is on the record.** RUSTSEC-2026-0543
  marks every chrono 0.4 version unmaintained and offers no upgrade
  path, so no lockfile bump can clear it. The advisory gate's config
  now ignores that one advisory with the reasoning written beside it;
  migrating the metric layer's timezone math to another time crate
  stays a deliberate future project, not a CI fix.
- **The toolchain floor rises to Rust 1.89**, rusqlite 0.41's own
  requirement, and two clippy lints new in stable 1.100 are chased with
  mechanical rewrites (`as_chunks`, `is_multiple_of`).
- **CI action bumps ride along**: the Swatinem/rust-cache 2.9.3 and
  dtolnay/rust-toolchain pins, via the two dependabot PRs the red gate
  had been blocking.

Suite 134 green across the workspace; clippy `-D warnings`, fmt clean,
advisories gate clear.

## v2.6.0 (2026-09-15)

The word-count axis: Colophon's numbers gain a unit that no reading
device reports.

- **Give Colophon a book's EPUB and it can see words.** On the book
  page, "Add EPUB..." takes the book's file; Colophon verifies it is
  really that book (KOReader's own content checksum) and keeps its own
  copy, refreshing it from the remembered origin when the device
  appears, exactly like sidecars. The book page then shows words in
  the book, words read (the share of pages you actually logged,
  carried onto the word axis), and a true words-per-minute pace over
  uncapped reading time from five minutes of reading. A file that does
  not match the book is refused; a book without a provided EPUB shows
  no word stats, like every other provided-file feature.
- **The overview counts what it all adds up to.** Lifetime words read
  when any EPUB is provided, and a book-length distribution (the
  provided books bucketed by size) once there are three.
- **The reading personality grows two word-count traits.** Length
  (short- to long-book reader, from the median size of your finished
  provided books) and Pace (savorer to speed-reader, from their true
  WPM), each appearing from three finished books.

Suite 134 green across the workspace; clippy `-D warnings`, fmt clean.

## v2.5.0 (2026-09-15)

History gets room to breathe: the year calendar pages, the recap can be
read year by year, and your annotations gather in one place.

- **The year heatmap shows a whole year, and you can page through them.**
  It used to be a rolling 52-week window, which silently clipped a
  January the moment the year turned. It now shows one calendar year at
  a time, with arrows stepping back through the past and forward
  toward today; the current year is the default.
- **The recap card reads by year.** Books finished, completion rate,
  total time, longest streak, sessions, and the most-active month are
  all available for any single year, with the whole-history recap
  (now labelled "All time") still the default. The year choice belongs
  to the card; it never moves the time window above.
- **An Annotations section on the overview.** Every highlight, note,
  and bookmark from every sidecar you have provided, listed in book
  order under its book's name. Selecting an entry opens that book's
  page. As always with provided files, the section stays hidden until
  at least one sidecar carries annotations.

Suite 126 green across the workspace; clippy `-D warnings`, fmt clean.

## v2.4.1 (2026-09-15)

A hardening release from the final audit. No new features, and none of
your numbers move.

- **A corrupt or foreign database can no longer crash the app.** The
  import dialog accepts any `*.db`, and a file carrying timestamps no
  calendar can name used to panic the day and hour charts when they
  rendered. Events outside an honest epoch window (1970 through 9999)
  are now dropped once at load, the same graceful treatment relative
  dates already had.
- **A bad import can no longer touch your good snapshot.** Staged
  imports used to be validated by reading the book table only, so a
  database that opened but could not be fully loaded was promoted and
  failed afterwards, clobbering the snapshot it was supposed to be
  checked against. Validation now fully loads the staged copy first,
  and the promote-refuses path has an end-to-end test.
- **The year heatmap tooltip names books.** The spec promised
  "time + pages + books"; the count was already computed and now shows.
- **The import path no longer stats the source on the UI thread.** The
  source path can live on a network mount; the startup and
  mount-change probes moved off the main thread so a hung mount cannot
  freeze the window.
- **Read-through dates follow the reading day.** A book finished just
  after midnight under a non-midnight day start showed one day late;
  completion rows now use the logical day.
- **The shortcuts window no longer documents a sidebar-resize
  accelerator that does not exist.** Nothing ever bound F8, and GTK
  gives paned dividers no keyboard path; the false row is dropped.

Under the hood: the comment layer caught up with the post-D1 data
path, CLAUDE.md synced with the 2026-09-12 decisions, and the spec,
README, and RESEARCH records had their truth fixes (the junk threshold
is fixed, not configurable; Tier B renumbered 10-17; the default theme
is Follow-system, not Dragon). An advisory gate (cargo-deny) joined
CI, a SECURITY policy and a justfile landed, the MSRV is declared
(1.85), CI actions are SHA-pinned with a versioned Fedora container,
releases are now cut automatically from tags, and the approved
removals shipped (the unused directory-scan API and all_events;
rescaled_events stays as the test oracle).

Suite 124 green across the workspace; clippy `-D warnings`, fmt clean.

## v2.4.0 (2026-09-06)

Your margins, readable.

- **The annotations browser.** A book whose sidecar you have provided now
  lists its highlights, notes, and bookmarks on the book page, in book
  order. Each entry names what it is and where it falls (as a percent of
  the book), shows the device-captured excerpt wrapped to full width, and
  your own note beneath it in the dim style; bookmarks, which carry no
  text, list as their position alone. KOReader stores annotations in the
  order you made them, so Colophon orders them by where they fall in the
  book instead. Books without a provided sidecar show nothing new, as
  always. The activity-strip markers and the counts on the stat cards are
  unchanged.

Suite 119 green across the workspace; clippy `-D warnings` and fmt clean.

## v2.3.1 (2026-09-06)

- **The Flatpak build is offline-capable.** Every crate dependency is now
  vendored into the build (`generated-sources.json`, generated from
  `Cargo.lock`), so the build sandbox needs no network access and the
  `--share=network` build-time escape hatch is gone. Verified with a real
  local `flatpak-builder` run: the app builds and runs under the GNOME 50
  runtime with no network. This closes the one gap between the manifest and
  a Flathub submission (the app-id question is a separate, workspace-wide
  decision). Nothing about the app itself changed.

Suite 117 green across the workspace; clippy `-D warnings` and fmt clean.

## v2.3.0 (2026-09-06)

For night owls: the reading day can start when yours does.

- **A configurable day start.** Preferences gains a "Reading day" group:
  pick the minute past midnight your reading day begins (arrows step 30
  minutes, or type HH:MM; the default 00:00 is the plain calendar day).
  With a 04:00 day start, reading done between midnight and 04:00 counts
  toward the previous day, so one late-night sitting reads as one day
  everywhere a day appears: daily totals, streaks, the year heatmap,
  monthly bars, speed buckets, the 30/90/365-day windows, and every
  displayed date, including "today" in the streak rules. The change
  applies live. What never moves: the clock hours. The when-do-I-read
  heatmap still shows the real hour you read, and speed by hour and
  session starts stay on the clock.

Suite 117 green across the workspace; clippy `-D warnings` and fmt clean.

## v2.2.0 (2026-09-04)

**Data-quality fixes from the 2026-09-04 audit (D1-D3), each with its spec
amendment as the first step.**

- **D1 — merged books no longer conflate pagination axes.** `page_totals`
  and `rescaled_events` rescale every merged row's events onto the
  *canonical* row's page count in SQL (the canonical page count is bound as
  a parameter; the per-row `book` JOIN is gone). Previously the `page_stat`
  view rescaled each row against its own `pages`, so merged rows recorded
  under different paginations summed positions from two different axes into
  one bucket. Zero-`total_pages` rows drop out exactly as they did in the
  view (the division yields NULL and the fan-out predicate rejects them).
- **D2 — an unknown page count hides page-derived stats instead of
  printing confident zeros.** `Book::pages` is now `Option<i64>`; a book
  whose page count KOReader never learned hides unique pages, rescaled
  positions, completions, capped totals, and the per-page strip, while its
  time-derived stats keep rendering. `unique_pages_read` and
  `rescaled_last_page` keep `i64` signatures; the `Option` is unwrapped at
  the loader boundary.
- **D3 — library-wide aggregations key on the full work identity.**
  `forgotten_books`, `finished_timeline`, and the Recap's started/finished
  sets now key on `library::group_key`'s `(title, authors)` instead of the
  trimmed title alone, so two different works sharing a title no longer
  collide (and the Recap's completion rate stops undercounting). The
  title-keyed sites *inside* series/author buckets are correct and
  untouched; the Jingo one-work-two-files case has a test proving the fix
  doesn't overshoot.

Suite 112 green across the workspace; clippy `-D warnings` and fmt clean.

## v2.1.1 — 2026-08-09

A maintenance release: five fixes out of a full-repo sweep, plus some
tidying underneath. Nothing about how you import or what is stored changed.

- **Fixed: weekday averages were inflated inside a time window.** The
  weekday bars divide each weekday's total by how many times that weekday
  came around, so a long history doesn't out-shout a short one. Inside a
  30/90/365-day window it was dividing by the days since your first
  *active* day in that window instead of by the window itself, so any
  window that opened on a quiet stretch reported bars that were too tall.
  The denominator is now the window's own span, clamped to the day your
  history actually starts so a young library isn't measured against
  weekdays that predate it. All-time was always correct and is unchanged.
- **Fixed: a failed import left a copy of the database behind.** The
  staging area was only cleared after a successful import, so a copy
  interrupted halfway (the device unplugged mid-read) or a file that failed
  validation stranded a whole snapshot in Colophon's data directory until
  the next import happened to overwrite it. It is now cleared whatever
  happens. As before, a failed import cannot touch your good snapshot.
- **Fixed: an empty library after filtering showed a dashboard of zeros.**
  With the junk filter on and every book below the threshold, the overview
  rendered anyway, all zeros. It now shows the empty state, and says which
  emptiness it is: nothing imported yet, or everything filtered out. It no
  longer tells you to import statistics you already imported.
- **Fixed: a book with no title showed a blank window title.** The library
  list and the book page both fall back to "(untitled)"; the toolbar and
  the window title did not, so a titleless book gave compositor bars and
  window switchers a stray "· Colophon". All three now agree.
- **Fixed: reading-speed tooltips could name the wrong point.** On a dense
  series in a narrow pane the nearest-point search compared distances as
  whole pixels, so several points within a pixel of the cursor tied and the
  earliest one won. It compares real distances now.

Under the hood: two unused dependencies dropped (`thiserror`, and
`rusqlite`'s `time` feature, which pulled in five crates nothing used), the
month-name table and the speed-chart labels each collapsed to one
definition instead of three and two, and the six chart widgets now share
one initialiser, which puts the weak-reference discipline that a listener
leak once hid in exactly one place. The vendored KOReader plugin source
under `research/` gained a README recording that it is AGPL and why it is
not part of the build.

## v2.1.0 — 2026-07-16

Two new overview charts, both from the stats database alone (no new
dependencies, no reading of your library files).

- **Speed by hour of day.** A 24-bar companion under the reading-speed
  trend: pages per hour by clock hour. The when-do-I-read heatmap already
  shows *when* you read; this shows *how fast*, so the two read together.
  Do you actually slow down late, or are you sharper at night? Windowed
  with the 30/90/365/all selector, like the trend itself. Hover a bar for
  the pages and time behind it.
- **Reading over time.** A cumulative "odometer" line: your total reading
  time built up across every active day, from the first day to the last.
  A big push shows as a steep stretch, a quiet spell as a plateau. It is
  whole-history by nature, so the window selector leaves it alone, and it
  only gets richer as your history grows.

## v2.0.1 — 2026-07-16

- **Fixed: the accent colour no longer flashes across the window on a bare
  modifier press.** Pressing a modifier on its own (say, starting a
  workspace-switch chord on a tiling WM) puts GTK into keyboard-focus
  mode, and the stylesheet's universal `*:focus-visible` rule then
  outlined every widget in the focus chain at once. The focus ring is now
  scoped to the discrete interactive controls (buttons, entries, switches,
  dropdowns, and friends); lists and grids already show their position
  through the selection background. Same fix as Conservatory v0.3.7, where
  the bug was first spotted.

## v2.0.0 — 2026-07-10

The look is now Colophon's own. libadwaita is gone; GTK4 stays.

- **The whole design language changed.** Flat, square, hard-edged: 1px
  borders, no rounded corners, no shadows, denser spacing. Every rule comes
  from an app-generated stylesheet driven by the same `Theme` that colours
  the charts, so the eight palettes and Follow-system mode carry over
  unchanged. A slim flat toolbar carries the title and the Import, Refresh,
  and menu buttons; there are no window buttons anywhere (the compositor
  owns window management; Ctrl+Q still quits).
- **Layout is manual, the tiling way.** The adaptive split view became a
  plain paned layout: F9 shows and hides the library sidebar, the divider
  position persists across launches, and the app never reshuffles itself on
  resize.
- **Follow-system dark/light now reads the desktop portal directly**
  (org.freedesktop.portal.Settings over D-Bus). On a session without a
  settings portal backend it quietly defaults to the dark palette. Fixed
  themes force their own polarity exactly as before.
- **The in-app themes now always win.** The stylesheet registers above the
  user-CSS priority level, so a global ~/.config/gtk-4.0/gtk.css skin (say,
  a system-wide Kanagawa GTK theme) no longer half-overrides the palette
  you picked in Preferences. This had been silently wrong on themed
  systems.
- **Nothing about the data changed.** Imports, refresh, auto-pull, the junk
  filter, sidecar attachment, every chart and card, and all keyboard
  shortcuts behave exactly as in 1.1.0; the app still runs fine under
  GNOME. A small bonus: the window title now follows the selected book, so
  compositor bars and window switchers read usefully.

Under the hood: adw widgets were replaced by plain GTK plus a few small
owned ones (a width clamp, shared list rows, toast and banner revealers),
chart redraws on theme change go through a weak-ref registry (fixing a slow
listener leak), and CI builds without libadwaita. Colophon is the
portfolio's pilot for this migration; the pattern now rolls out to the
sibling apps.

## v1.1.0 — 2026-07-09

Plug in the Kindle and the numbers are already right.

- **Device auto-pull.** Colophon now re-imports on its own: at launch, and
  the moment a mount makes your remembered source path readable. It still
  reads only paths you explicitly gave it (the statistics database you
  picked, the sidecars you attached), still copies rather than opening
  anything in place, and still never writes to the device. The import goes
  through the same staging, validate, promote pipeline as ever, so a bad or
  half-written file can never clobber a good snapshot.
- **Sidecars stay fresh too.** Attaching a `.sdr` now remembers where it
  came from; auto-pull re-copies each attached sidecar from that origin,
  re-verified against the book's md5 before it replaces the cached copy. A
  missing or mismatched origin is skipped and your last good copy stays.
- Mount detection watches the kernel mount table through gio. No polling,
  no daemon, no new dependency.

Also in this release, groundwork for the Hyprland-native design (Phase 6):
the design decisions are locked in the spec, and a `COLOPHON_FLAT=1`
environment gate previews the flat look. Default appearance is unchanged.

## v1.0.0 — 2026-07-05

Colophon is 1.0.

Nothing new ships in this release; everything already does. This is the
version that says the app is complete against what it set out to be. KOReader
quietly keeps a detailed record of how you read, and every existing way to
look at it was a web dashboard or a self-hosted service. Colophon is a
desktop app that reads a copy of that record, never touches your device, and
as of 1.0 it does the whole job.

What that job turned out to be:

- **A library** you import from a copy of your statistics database, junk
  reads filtered, two files of one book grouped without being merged.
- **An overview dashboard**: windowed totals with a trend against the
  previous equal window, streaks, a year heatmap and a when-do-I-read grid,
  reading-speed trends, session analytics, weekday and monthly bars, series
  and author rollups, a finished-books timeline, a reading-personality card,
  records, a recap, and a set-aside rail.
- **Per-book detail**: an honest positional progress bar, stat cards that
  reproduce KOReader's own math so the numbers match your device, a finish
  estimate with a confidence and a recent-pace momentum read, a per-page
  activity strip, and inferred read-throughs.
- **Sidecars you provide yourself**: hand Colophon a book's `.sdr` file and
  it takes the device's finished verdict as authoritative and marks your
  highlights where they fall in the book. It never reaches into your device
  for them.
- **Eight themes**, hand-drawn cairo charts, and a Meson plus Flatpak build.

Everything past here is post-1.0 and optional. The big one is a word-count
axis, which would mean reading your library files and is a deliberate scope
decision rather than a slip-in; the rest is on the roadmap. 98 tests.

## v0.19.0 — 2026-07-05

Your highlights, where they fall in the book.

When you provide a book's `.sdr` sidecar (the same file that carries its
finished status), the book page's activity strip now marks where your
annotations sit: highlights and notes in the accent colour, bookmarks
muted, each placed at its true position through the book. KOReader records
an annotation against the page count it had at the time, so Colophon
rescales every marker onto the current pagination, the same trick it uses
for reading position, and a marker lands in the right place even if you have
since changed the font size.

This completes the sidecar picture: hand Colophon a book's sidecar and it
reads both the device's finished verdict and the shape of your reading in
the margins. Books without a sidecar simply show no markers. 98 tests.

## v0.18.0 — 2026-07-05

The books you have finished, on a timeline.

The overview gains a **Finished books** section: every book you have
completed, most recent first, with the date you finished it and the time it
took. The finish date is the end of the detected read-through when Colophon
can see one; for a book you finished off the device (known only from its
sidecar) it falls back to the last day you read it, so it still takes its
place. Two files of one work count once, dated by the later finish.

It stays hidden until you have finished something, and grows into a real
year-over-year record as you read. 97 tests.

## v0.17.0 — 2026-07-05

You hand Colophon the files. It never reaches into your device.

The previous release read the declared finished status by pointing Colophon
at a folder on your device and scanning it. That is the wrong shape: it
means the app rummaging through your files. This release inverts it to match
how the stats database already works, you give Colophon exactly the files
you want it to see, nothing more.

Each book's page now has an **Add file** button. Give it that book's `.sdr`
sidecar and Colophon checks it really belongs to the book, keeps its own
copy, and reads the device's finished/reading/abandoned status from it. A
book you have not provided a sidecar for simply keeps the inferred status,
and its page invites you to add one. The old library-folder setting is gone.

The same principle now holds for anything Colophon might need beyond the
stats database: if a stat needs a file you have not given it, that stat
stays hidden until you do. 96 tests, including a per-book round-trip that
reconciles a real finished book from its cached sidecar.

## v0.16.0 — 2026-07-05

A fairer read on how you read.

The reading personality judged your session style from the plain median
session length, which a heap of tiny sessions (fiddling with KOReader
settings, quick dictionary lookups, opening a book to check something) drags
right down. That mislabelled steady readers as "Sipper" on the strength of
noise that holds almost no actual reading time.

Session style now classifies on a time-weighted typical session: the length
at or below which half of your total reading time has accumulated. Thirty
one-minute tinkering sessions barely register against a handful of real
half-hour reads, so the label reflects how long you actually sit and read.
The session list still reports the plain median as a factual stat. 96 tests.

## v0.15.0 — 2026-07-05

The device gets the final say on "finished".

Until now Colophon guessed whether a book was finished from how far into it
you read. That misses books you finished partly off the device (read the
last stretch on a jailbroken Kindle before KOReader was logging, say), and
it can't tell a genuinely abandoned book from one you simply stopped near
the end. KOReader already records your own verdict in each book's `.sdr`
sidecar; Colophon now reads it.

Point Colophon at your **KOReader library folder** in Preferences (read
only, and optional). It scans the folder for the sidecars, matches each to
your stats by content hash, and takes the declared status as authoritative:
finished, reading, or abandoned. That reconciled verdict drives the
Finished marker and every finished count (series, authors, recap,
completion rate), and the book page shows the device's status directly.
Leave the folder unset and everything falls back to the old inference, so
nothing changes until you opt in. The sidecar is parsed in a locked-down
Lua sandbox and the folder is never written to.

New dependency: `mlua` (a sandboxed Lua VM, vendored and built from source
like the bundled SQLite), for reading the Lua sidecars. 95 tests, including
a round-trip that reconciles a real finished book from its sidecar.

## v0.14.0 — 2026-07-05

Trajectory: where each book is heading, and how many you finish.

The book page gains two reads on a book in progress. **Momentum** compares
its last 7 days to the 7 before (picking up, slowing down, or holding
steady), shown only while the book is currently being read. And the
time-left estimate now carries a **confidence**, high, medium, or low,
from how many days of reading stand behind the pace, so a guess from two
sittings is not dressed up as certainty.

The **Recap** card gains a **completion** figure: the share of the books
you have started that you actually finished, counting two files of one work
once.

All from data already loaded, no new dependencies. 90 tests.

## v0.13.0 — 2026-07-05

A recap, and a sense of trend.

The overview gains a **Recap** card: a whole-history snapshot of your
reading, books finished, total time, longest streak, sessions, and your
most-active month. It is always all-time, so it holds still and stays
meaningful even when you narrow the window above it.

The **total time** tile now carries a trend: with a 30, 90, or 365-day
window selected it shows the change against the equal-length window just
before it (up, down, or flat). All-time shows no arrow, and neither does a
window whose previous period had no reading, so it never claims an infinite
jump from nothing.

Both come from data already loaded, no new dependencies. 88 tests.

## v0.12.0 — 2026-07-05

Bests, and books you set down.

The overview gains a **Records** card: your longest single reading session,
your biggest reading day by time, and the most pages you turned in a day,
each with the date it happened. These are all-time bests, so unlike the
totals tiles above them they hold still when you change the time window.

It also gains a **Set aside** section: books you started, never finished,
and have not opened in over a month, most-neglected first. Two files of one
work count once, and reading either copy recently keeps the work off the
list. It stays hidden when nothing qualifies.

Both come from data already loaded, no new dependencies. 85 tests.

## v0.11.0 — 2026-07-05

Two more ways to read the same data.

The overview gains an **Authors** section: your most-read authors ranked
by time, each row showing how many of their books your history covers,
how many you have finished, and the total time. Like the Series section it
is whole-library, so it does not move with the time-window selector; two
files of one work count once, and books without author metadata are left
out.

The **Reading personality** card can now grow a fourth trait, **Variety**:
whether you concentrate on a few authors (focused) or range widely
(eclectic), measured as author diversity over your reading time. It shows
once the library holds at least three distinct authors, below which the
measure is too sensitive to the author count to mean anything.

Both come from data already loaded, no new dependencies. 83 tests.

## v0.10.0 — 2026-07-05

More from the data you already have.

The overview gains a **Series** section: books grouped by their series
metadata (Calibre-style "Name #index"), each row showing how many works
it holds, how many you have finished, and total time. Two files of one
work (the same title appearing twice) count once; books without series
metadata are left out.

The book page gains **re-read detection**: "Pages revisited", the count
of current-axis pages read more than once, shown when there are any.

Both come straight from data already loaded, no new dependencies. Series
composition is whole-library, so it does not move with the time-window
selector. 81 tests.

## v0.9.0 — 2026-07-05

Reading personality.

The All Books overview gains a "Reading personality" section: three
plain-language traits synthesised from the behaviour data the charts
already show, no new data required. Chronotype (early bird, daytime,
evening, night owl) from your peak reading hour; session style
(marathoner, steady, sipper) from your median sitting; and weekly rhythm
(weekday, weekend, all-week reader) from how your weekday and weekend
averages compare. Each trait names the number behind it, the section
respects the time-window selector, and it hides itself when there is too
little reading in the window to say anything honest.

80 tests.

## v0.8.0 — 2026-07-05

Themes.

Colophon was Kanagawa Dragon only (with a plain accent-on-Adwaita light
mode). It now ships eight palettes: Kanagawa Dragon, Kanagawa Wave,
Kanagawa Lotus, Gruvbox Dark, Gruvbox Light, Nord, Rosé Pine, and
Solarized Light, plus a Follow-system mode that tracks the desktop
light/dark preference (Dragon when dark, Lotus when light).

Pick one in the new Preferences dialog (Ctrl+comma). A single theme
definition drives both the libadwaita colours and the chart palette, so
the whole window and every graph reflow together, live, the moment you
switch.

Under the hood the two static CSS sheets are gone: the stylesheet is
generated from the active theme, and the cairo charts read it at draw
time. New GSettings key `theme`. 77 tests.

## v0.7.0 — 2026-07-05

Honest per-book progress.

The per-book progress bar was showing interval-union coverage (unique
pages logged, as a fraction of the whole book) as a single left-anchored
fill. For a book read partly outside KOReader (say, started on a stock
Kindle and resumed in KOReader after a mid-book jailbreak), that reads as
"partly done" when the book was actually finished: KOReader only logged
the pages it saw.

It is now a positional span bar. It draws *where* in the book reading was
logged (read regions filled, unlogged gaps empty) on the page axis, with a
marker at the furthest position reached, so a book read from the middle
onward reads honestly instead of looking half-finished. When the furthest
position reaches the end (within the last 2 %, the endpoint the completion
detector already uses), the book gets a Finished marker. The caption names
the gap: "600 of 866 pages logged (69%), ~31% read before KOReader."

Two new pure, tested core metrics back it: `coverage_spans` (the merged
read intervals) and `furthest_position` (the progress measure, unaffected
by an unlogged leading gap). The `.sdr` sidecar's user-declared finished
flag will override the inference once sidecars are in scope.

74 tests.

## v0.6.0 — 2026-07-04

A performance pass for large libraries (Phase 4), measured against a
synthetic multi-year database rather than the tiny real sample.

Colophon no longer holds KOReader's fanned-out `page_stat` view in memory.
That view rescales every stored row across the current page axis (up to
about 1000x), and the old load pulled all of it into memory for every
book. Now a per-page `GROUP BY` reduction (one row per current-axis page)
feeds the capped totals and the activity strip, and the last-read page is
recovered from the most recent raw event instead of a second scan of the
view. The numbers are identical, locked by a parity test against the old
path; on a synthetic 200-book, four-year, 222k-event database the resident
set drops from 27 MB to 19 MB (103k rows held instead of 367k), and the
saving grows with the library.

The All Books overview now caches its whole-history aggregates: the daily
map behind streaks, the year heatmap, and the monthly bars. They are
rebuilt only when the filtered set changes (a junk-filter toggle or a
re-import), not on every time-window switch. Switching windows recomputes
just the windowed behaviour charts, so narrowing to a recent window went
from about 20 ms to 3 ms and the all-time view from 44 ms to 23 ms on that
same database. First render and junk-filter toggles are unchanged by
design.

Under the hood: a new ignored measurement harness
(`colophon-core/tests/perf.rs`) generates a deterministic multi-year
fixture and reports load, render, and memory numbers, so future changes
are measured rather than guessed. 70 tests.

## v0.5.0 — 2026-07-03

Time windows, the per-book speed overlay, and session patterns.

The All Books overview gains a 30d / 90d / 365d / all-time selector. It
scopes the totals tiles and the behaviour charts (when-do-I-read, speed,
sessions, weekday averages) to calendar windows ending today; streaks,
the year heatmap, and the monthly bars deliberately stay whole-history,
since windowing a streak or a year grid would just lie. Windowed totals
are computed from event sums (identical to the device counters for
all-time, verified against the sample).

The book page gets its own reading-speed trend with the library baseline
muted behind it, on the same bucket so the two series are comparable
(the line chart grew date-scaled multi-series support). Session
analytics add sessions-per-active-day and a starts-by-hour chart with
per-bar tooltips (bar charts now support tooltips generally). Read-
through cards carry pages/day over the calendar span, completing the
book-velocity item.

68 tests (new: window scoping, session starts/density).

## v0.4.0 — 2026-07-03

The Tier A widgets land: the analytics nobody else ships.

On the All Books overview: a weekday-by-hour "When do I read" heatmap
over the whole history (per-cell tooltips; the aggregate profile KOReader
only shows one day at a time), a reading-speed trend (pages/hour as a
cairo line/area chart, daily buckets while the history is young and
weekly past ten weeks, nearest-point tooltips), session analytics (a
session-length histogram from under-5-minutes to over-2-hours, with
count, median, and longest-session records), and the monthly distribution
with empty months rendered rather than skipped.

On the book page: the per-page activity strip (per-page time and read
count on the stable page axis, sqrt scaling capped at the 90th
percentile, pixel-binned so long books stay readable, per-range
tooltips), which doubles as the "did it drag in the middle" velocity
view; and read-through cards from the completion detector (dates, time,
sessions, pages/hour, coverage), hidden for books with none.

New core metric: `hourly_profile` (weekday x hour bucketing, attribution
by start time). Two new chart widgets (hour heatmap, line chart) plus the
activity strip, all on the same cairo scaffolding. 66 tests.

## v0.3.0 — 2026-07-03

Phase 3 opens: the charting decision is settled and the first widgets
ship on two new content surfaces.

The sidebar gains an "All Books" entry (Brandon's request) above the book
list. Selecting it shows the library-wide overview: totals tiles (time,
pages read, books, active days, busiest day), current and longest streak
tiles with date ranges, a GitHub-style year heatmap (quantized intensity,
per-day tooltips, grid sized to the history), and average time by weekday
(normalized by weekdays elapsed, strongest day highlighted). Selecting a
book shows the per-book page: interval-union progress bar and the
device-parity stat cards (capped "as shown on device" total with the
uncapped sum alongside, days reading, averages, sessions, and KOReader's
own time-left and finish-date estimate math). Both surfaces respect the
junk filter and recompute live when it toggles.

Charting verdict: custom cairo drawing on GtkDrawingArea, no charting
crate. The heatmap and bar chart shipped as production widgets with
shared Kanagawa ramps for light and dark, a discrete intensity quantizer,
and theme-reactive redraws. Zero new dependencies.

59 tests (new: overview/book-detail aggregate math, weekday
normalization, heat quantizer).

## v0.2.0 — 2026-07-03

Phase 2: the real app shell. The placeholder window is gone; Colophon now
opens, imports, and shows a library.

The window is a NavigationSplitView (library sidebar, detail pane
reserved for Phase 3) built from composite templates in the Viaduct house
shape. Imports always snapshot: the chosen file is copied to a staging
dir, validated, and only then promoted to the app's canonical copy, so no
user-chosen database is ever opened in place and a bad pick can't destroy
a good snapshot. Refresh (Ctrl+R/F5) re-imports from the remembered
source. An adw::Banner warns on unfamiliar schema versions instead of
refusing. The library list shows total time, interval-union unique pages,
and relative last-open per book; same-title/author copies group under a
header row without being merged in data; a persisted junk filter (default
on, 5 minutes) hides plugin READMEs and other accidental "books".
Kanagawa Dragon theming applies in full on dark and as accents on light,
following the system preference live. All database work runs off the main
thread via gio::spawn_blocking; no new dependencies.

53 tests across the workspace (11 new app-side: formatting, grouping,
staged-import protocol), plus a headless screenshot smoke run against the
real sample data.

## v0.1.0 — 2026-07-03

Phase 0 research completed and Phase 1 ingestion core shipped.

Research: KOReader's built-in stats UI surveyed from the on-device plugin
source; KoInsight, KoShelf, Kodashboard, and readingstreak.koplugin read in
depth. Findings, converged conventions (session gap, streak rule, md5
identity, capped/uncapped totals), and the underexplored territory Colophon
targets are all in `RESEARCH.md`. `spec.md` is locked for v1: normative
derived-metric definitions plus a three-tier widget catalogue. The `.sdr`
sidecar format is documented (Tier C until a sample is copied).

Code: `colophon-core` grew its real query layer (read-only opens only;
md5-merged books; raw `page_stat_data` events and the rescaled `page_stat`
view; WAL-safe `snapshot()` that never opens the source) and a pure
derived-metric layer (sessions, daily totals, streaks, interval-union
coverage, KOReader-parity capped totals, reading-speed series, completion
detection). 42 tests, including a schema-verbatim synthetic fixture builder
and a live-sample reconciliation test that skips when the gitignored Kindle
copy is absent.

## v0.0.1 — 2026-07-03

Initial scaffolding. Cargo workspace (`colophon-core` + `colophon`), empty
GTK4/libadwaita shell window, standard portfolio doc set. No KOReader data
has been read yet — Phase 0 research is the next step, not implementation.
