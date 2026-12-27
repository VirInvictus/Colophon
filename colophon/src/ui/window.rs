//! The main window: import/refresh flows, banner, toasts, and the
//! library stack. All database work happens in `crate::loader` on
//! blocking threads; results hop back here via weak refs.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use chrono::Local;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};

use crate::library::LibraryEntry;
use crate::loader::LibrarySnapshot;
use crate::ui::library_view::Selection;
use crate::{autopull, library, loader, paths, settings, stats};

mod imp {
    use super::*;
    use crate::ui::book_page::BookPage;
    use crate::ui::book_row::BookRow;
    use crate::ui::library_view::LibraryView;
    use crate::ui::overview_page::OverviewPage;
    use gtk::CompositeTemplate;

    #[derive(CompositeTemplate, Default)]
    #[template(file = "window.ui")]
    pub struct ColophonWindow {
        #[template_child]
        pub paned: TemplateChild<gtk::Paned>,
        #[template_child]
        pub sidebar_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub schema_banner: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub schema_banner_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub toast_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub toast_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub library_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub library_view: TemplateChild<LibraryView>,
        #[template_child]
        pub refresh_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub content_title: TemplateChild<gtk::Label>,
        #[template_child]
        pub content_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub placeholder_detail: TemplateChild<gtk::Label>,
        #[template_child]
        pub overview_page: TemplateChild<OverviewPage>,
        #[template_child]
        pub book_page: TemplateChild<BookPage>,
        /// Pending auto-hide for the visible toast; cancelled when a newer
        /// toast replaces it (newest wins).
        pub toast_timeout: RefCell<Option<glib::SourceId>>,
        /// Unfiltered master copy; refilter() derives the visible groups.
        pub entries: RefCell<Vec<Rc<LibraryEntry>>>,
        /// Cached window-independent overview aggregates for the current
        /// filtered entry set, tagged with the date they were built for.
        /// Invalidated whenever the filtered set changes (junk toggle,
        /// re-import) so window toggles never recompute the expensive
        /// whole-history math. See `stats::OverviewBase`.
        pub overview_base: RefCell<Option<(chrono::NaiveDate, stats::OverviewBase)>>,
        pub selection: RefCell<Selection>,
        /// Reentrancy guard for import/refresh.
        pub loading: Cell<bool>,
        /// Whether the remembered source path was readable at the last
        /// mount-table check; auto-pull fires only on absent → present.
        pub device_present: Cell<bool>,
        /// Keeps the kernel mount-table watch alive for the window's life.
        pub mount_monitor: RefCell<Option<gio::UnixMountMonitor>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ColophonWindow {
        const NAME: &'static str = "ColophonWindow";
        type Type = super::ColophonWindow;
        type ParentType = gtk::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            LibraryView::ensure_type();
            BookRow::ensure_type();
            OverviewPage::ensure_type();
            BookPage::ensure_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ColophonWindow {
        fn constructed(&self) {
            self.parent_constructed();
            let window = self.obj();
            crate::ui::actions::install_window_actions(&window);
            window.restore_geometry();
            self.library_view.set_selection_handler(glib::clone!(
                #[weak]
                window,
                move |selection| window.on_select(selection)
            ));
            self.overview_page.set_on_window_changed(glib::clone!(
                #[weak]
                window,
                move || window.refresh_content()
            ));
            self.overview_page.set_on_year_changed(glib::clone!(
                #[weak]
                window,
                move || window.refresh_content()
            ));
            self.overview_page.set_on_annotation_activated(glib::clone!(
                #[weak]
                window,
                move |book_id| window.on_select(crate::ui::library_view::Selection::Book(book_id))
            ));
            window.watch_mounts();

            // 6e keyboard pass: Escape anywhere in the main window
            // returns to the library (reshowing the sidebar if hidden).
            let key = gtk::EventControllerKey::new();
            key.connect_key_pressed(glib::clone!(
                #[weak]
                window,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, keyval, _, _| {
                    if keyval == gdk::Key::Escape {
                        window.back_to_library();
                        glib::Propagation::Stop
                    } else {
                        glib::Propagation::Proceed
                    }
                }
            ));
            window.add_controller(key);
        }
    }

    impl WidgetImpl for ColophonWindow {}

    impl WindowImpl for ColophonWindow {
        fn close_request(&self) -> glib::Propagation {
            self.obj().save_geometry();
            self.parent_close_request()
        }
    }

    impl ApplicationWindowImpl for ColophonWindow {}
}

glib::wrapper! {
    pub struct ColophonWindow(ObjectSubclass<imp::ColophonWindow>)
        @extends gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
                    gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl ColophonWindow {
    pub fn new(app: &gtk::Application) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    /// Newest-wins transient notice in the content overlay. Auto-pull can
    /// emit two in quick succession (sidecars, then the import result);
    /// cancelling the pending hide keeps the newest visible for its full
    /// four seconds.
    pub fn show_toast(&self, message: &str) {
        let imp = self.imp();
        imp.toast_label.set_text(message);
        imp.toast_revealer.set_reveal_child(true);
        if let Some(previous) = imp.toast_timeout.take() {
            previous.remove();
        }
        let weak = self.downgrade();
        imp.toast_timeout.replace(Some(glib::timeout_add_local_once(
            std::time::Duration::from_secs(4),
            move || {
                if let Some(window) = weak.upgrade() {
                    window.imp().toast_timeout.replace(None);
                    window.imp().toast_revealer.set_reveal_child(false);
                }
            },
        )));
    }

    /// Escape: back to the library, reshowing the sidebar if hidden and
    /// moving focus into it.
    fn back_to_library(&self) {
        let imp = self.imp();
        imp.sidebar_box.set_visible(true);
        imp.library_view.child_focus(gtk::DirectionType::TabForward);
    }

    /// F9: show/hide the library sidebar. The paned collapses to the
    /// surviving child on its own; the held position comes back with the
    /// sidebar. Visibility deliberately isn't persisted (spec "Design
    /// language"): every launch starts with the sidebar shown.
    pub fn toggle_sidebar(&self) {
        let imp = self.imp();
        let show = !imp.sidebar_box.is_visible();
        imp.sidebar_box.set_visible(show);
        // Keep keyboard focus somewhere useful on either side of the flip.
        if show {
            imp.library_view.child_focus(gtk::DirectionType::TabForward);
        } else {
            imp.content_stack
                .child_focus(gtk::DirectionType::TabForward);
        }
    }

    /// Kick the initial load: open the existing snapshot if there is one,
    /// otherwise show the empty state.
    pub fn startup_load(&self) {
        let snapshot = paths::snapshot_path();
        if !snapshot.exists() {
            self.imp().library_stack.set_visible_child_name("empty");
            return;
        }
        self.imp().library_stack.set_visible_child_name("loading");
        let sidecar_dir = paths::sidecar_dir();
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || loader::load_snapshot(&snapshot, Some(&sidecar_dir)))
                    .await;
            let Some(window) = weak.upgrade() else { return };
            match result {
                Ok(Ok(snap)) => window.apply_snapshot(snap),
                Ok(Err(err)) => {
                    window.imp().library_stack.set_visible_child_name("empty");
                    window.show_toast(&format!("Couldn't read saved statistics: {err:#}"));
                }
                Err(_) => window.show_toast("Background load crashed"),
            }
        });
    }

    /// Watch the kernel mount table and auto-pull when the remembered
    /// source path transitions absent → present (the device got mounted).
    /// Spec "Device auto-pull".
    fn watch_mounts(&self) {
        self.probe_device_present();
        let monitor = gio::UnixMountMonitor::get();
        monitor.connect_mounts_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.probe_device_present();
            }
        ));
        self.imp().mount_monitor.replace(Some(monitor));
    }

    /// Whether the remembered source path currently exists, probed off the
    /// main thread: the path can live on a FUSE/sshfs mount, where a bare
    /// `exists()` blocks for as long as the mount hangs, and this runs at
    /// startup and on every mount-table change. An absent → present
    /// transition triggers the auto-pull.
    fn probe_device_present(&self) {
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let present =
                gio::spawn_blocking(move || settings::source_path().is_some_and(|p| p.exists()))
                    .await
                    .unwrap_or(false);
            if let Some(window) = weak.upgrade() {
                let was = window.imp().device_present.replace(present);
                if present && !was {
                    window.auto_pull();
                }
            }
        });
    }

    /// Re-copy attached sidecars from their remembered origins, then
    /// re-import the stats db through the normal validated pipeline.
    /// No-op unless the remembered source path is readable.
    pub fn auto_pull(&self) {
        if self.imp().loading.get() {
            return;
        }
        let Some(source) = settings::source_path() else {
            return;
        };
        let sidecar_dir = paths::sidecar_dir();
        let epub_dir = paths::library_dir();
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            // Same off-main-thread rule as `probe_device_present`: the
            // source can sit on a hung mount, and this runs on the UI
            // thread's executor.
            let readable = gio::spawn_blocking({
                let source = source.clone();
                move || source.exists()
            })
            .await
            .unwrap_or(false);
            if !readable {
                return;
            }
            let (sidecars, epubs) = gio::spawn_blocking(move || {
                (
                    autopull::refresh_sidecars(&sidecar_dir),
                    autopull::refresh_epubs(&epub_dir),
                )
            })
            .await
            .unwrap_or_default();
            let refreshed = sidecars.refreshed + epubs;
            let Some(window) = weak.upgrade() else { return };
            if refreshed > 0 {
                window.show_toast(&format!(
                    "Refreshed {refreshed} provided file{} from the device",
                    if refreshed == 1 { "" } else { "s" }
                ));
            }
            window.start_import(source, sidecars.rejected);
        });
    }

    pub fn act_import(&self) {
        if self.imp().loading.get() {
            return;
        }
        let sqlite = gtk::FileFilter::new();
        sqlite.set_name(Some("SQLite databases"));
        sqlite.add_pattern("*.sqlite3");
        sqlite.add_pattern("*.sqlite");
        sqlite.add_pattern("*.db");
        let all = gtk::FileFilter::new();
        all.set_name(Some("All files"));
        all.add_pattern("*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&sqlite);
        filters.append(&all);

        let dialog = gtk::FileDialog::builder()
            .title("Choose a KOReader statistics.sqlite3")
            .filters(&filters)
            .build();
        if let Some(dir) = settings::source_path().and_then(|p| p.parent().map(PathBuf::from)) {
            dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
        }

        let weak = self.downgrade();
        dialog.open(Some(self), gio::Cancellable::NONE, move |result| {
            let Some(window) = weak.upgrade() else { return };
            match result {
                Ok(file) => match file.path() {
                    Some(path) => window.start_import(path, 0),
                    None => window.show_toast("Only local files are supported"),
                },
                Err(err) if err.matches(gtk::DialogError::Dismissed) => {}
                Err(err) => window.show_toast(&format!("Couldn't open file: {err}")),
            }
        });
    }

    pub fn act_refresh(&self) {
        let Some(source) = settings::source_path() else {
            // Nothing remembered (or no schema installed): pick a file.
            self.act_import();
            return;
        };
        if !source.exists() {
            self.show_toast(&format!(
                "Source not found at {} \u{2014} is the device mounted?",
                source.display()
            ));
            return;
        }
        self.start_import(source, 0);
    }

    /// `rejected_sidecars` is how many sidecars the refresh just before this
    /// import refused. The import's own toast carries it, since that one
    /// replaces any toast still showing.
    fn start_import(&self, source: PathBuf, rejected_sidecars: usize) {
        if self.imp().loading.get() {
            return;
        }
        self.set_busy(true);
        if self.imp().entries.borrow().is_empty() {
            self.imp().library_stack.set_visible_child_name("loading");
        }

        let sidecar_dir = paths::sidecar_dir();
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let task_source = source.clone();
            let result = gio::spawn_blocking(move || {
                loader::import(
                    &task_source,
                    &paths::staging_dir(),
                    &paths::snapshot_path(),
                    Some(&sidecar_dir),
                )
            })
            .await;

            let Some(window) = weak.upgrade() else { return };
            window.set_busy(false);
            match result {
                Ok(Ok(snap)) => {
                    // Persist the source only after a validated import.
                    if let Some(s) = settings::settings() {
                        let _ =
                            s.set_string(settings::KEY_SOURCE_PATH, &source.display().to_string());
                    }
                    let count = snap.entries.len();
                    let name = source
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| source.display().to_string());
                    window.apply_snapshot(snap);
                    let rejected = match rejected_sidecars {
                        0 => String::new(),
                        1 => "; 1 sidecar couldn't be read".into(),
                        n => format!("; {n} sidecars couldn't be read"),
                    };
                    window.show_toast(&format!("Imported {count} books from {name}{rejected}"));
                }
                Ok(Err(err)) => {
                    if window.imp().entries.borrow().is_empty() {
                        window.imp().library_stack.set_visible_child_name("empty");
                    }
                    window.show_toast(&format!("Import failed: {err:#}"));
                }
                Err(_) => window.show_toast("Import crashed in the background"),
            }
        });
    }

    fn apply_snapshot(&self, snap: LibrarySnapshot) {
        let imp = self.imp();

        if snap.schema_version == colophon_core::EXPECTED_SCHEMA_VERSION {
            imp.schema_banner.set_reveal_child(false);
        } else {
            imp.schema_banner_label.set_text(&format!(
                "Unfamiliar schema version {} (expected {}); numbers may be off",
                snap.schema_version,
                colophon_core::EXPECTED_SCHEMA_VERSION
            ));
            imp.schema_banner.set_reveal_child(true);
        }

        let has_books = !snap.entries.is_empty();
        imp.entries
            .replace(snap.entries.into_iter().map(Rc::new).collect());

        // A re-import may have dropped the selected book (or renumbered
        // ids); fall back to the overview rather than a stale page.
        let selection = *imp.selection.borrow();
        if let Selection::Book(id) = selection {
            let still_there = imp.entries.borrow().iter().any(|e| e.book.id == id);
            if !still_there {
                imp.selection.replace(Selection::Overview);
            }
        }

        self.refilter();
        imp.library_stack
            .set_visible_child_name(if has_books { "list" } else { "empty" });
    }

    /// Persist and apply a theme selection, then redraw the visible page
    /// so the cairo charts pick up the new palette (CSS-styled widgets
    /// restyle themselves when the provider swaps).
    pub fn apply_theme(&self, selection: &str) {
        if let Some(s) = settings::settings() {
            let _ = s.set_string(settings::KEY_THEME, selection);
        }
        crate::theme::set(selection);
        self.refresh_content();
    }

    /// Persist a new reading-day start (minutes past midnight; spec.md
    /// "Day"), then rebuild everything keyed on the old day buckets: the
    /// cached whole-history aggregates are dropped and the visible page
    /// re-renders under the new logical days.
    pub fn apply_day_start(&self, minutes: u16) {
        if let Some(s) = settings::settings() {
            let _ = s.set_int(settings::KEY_DAY_START_MINUTES, i32::from(minutes));
        }
        self.imp().overview_base.replace(None);
        self.refresh_content();
    }

    /// Takes a user-provided `.sdr` sidecar for the book with `md5`, copies
    /// it into the app's own cache, remembers where it came from (so
    /// auto-pull can keep it fresh), and reloads so the declared status
    /// appears. Rejects a file that belongs to a different book. Any
    /// problem is a toast, never a crash. The file can be large, or sit on
    /// a hung mount, so the work stays off the main thread.
    pub fn add_sidecar_for(&self, md5: &str, source: &std::path::Path) {
        let md5 = md5.to_string();
        let source = source.to_path_buf();
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let attached = gio::spawn_blocking(move || {
                autopull::attach_sidecar(&paths::sidecar_dir(), &md5, &source)
            })
            .await
            .unwrap_or_else(|_| Err("Couldn't read that sidecar".into()));
            let Some(window) = weak.upgrade() else { return };
            match attached {
                Ok(()) => {
                    window.show_toast("Sidecar added");
                    window.startup_load();
                }
                Err(message) => window.show_toast(&message),
            }
        });
    }

    /// Takes a user-provided EPUB for the book with `md5`: verifies it
    /// by KOReader's partial MD5 against the book's own identity, copies
    /// it into the app-owned library cache, and remembers the origin for
    /// auto-pull (spec.md "User-provided book files (EPUB)"). A file
    /// that does not match the book is refused with a toast, which is
    /// also the honest outcome for a re-downloaded edition of the same
    /// title. Any problem is a toast, never a crash.
    pub fn add_epub_for(&self, md5: &str, source: &std::path::Path) {
        let md5 = md5.to_string();
        let source = source.to_path_buf();
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            // The verification walks the whole file: off the main thread.
            let verified = gio::spawn_blocking({
                let source = source.clone();
                let md5 = md5.clone();
                move || {
                    colophon_core::wordcount::partial_md5(&source)
                        .map(|got| got.eq_ignore_ascii_case(&md5))
                        .unwrap_or(false)
                }
            })
            .await
            .unwrap_or(false);
            let Some(window) = weak.upgrade() else { return };
            if !verified {
                window.show_toast(
                    "That file's checksum doesn't match this book (a re-downloaded edition?)",
                );
                return;
            }
            let dest = paths::epub_for(&md5);
            let saved = std::fs::create_dir_all(paths::library_dir())
                .and_then(|_| std::fs::copy(&source, &dest).map(|_| ()));
            match saved {
                Ok(()) => {
                    autopull::remember_origin(&paths::library_dir(), &md5, &source);
                    window.show_toast("Book file added; word stats are in");
                    window.startup_load();
                }
                Err(e) => window.show_toast(&format!("Couldn't save the book file: {e}")),
            }
        });
    }

    fn junk_filter_on(&self) -> bool {
        self.lookup_action("junk-filter")
            .and_then(|a| a.state())
            .and_then(|v| v.get::<bool>())
            .unwrap_or(true)
    }

    /// The entries the current junk-filter state admits. Library-wide
    /// widgets respect the filter too (spec.md "Junk filter").
    fn filtered_entries(&self) -> Vec<Rc<LibraryEntry>> {
        let junk_filter = self.junk_filter_on();
        self.imp()
            .entries
            .borrow()
            .iter()
            .filter(|e| {
                !junk_filter
                    || !e
                        .book
                        .is_junk(colophon_core::model::DEFAULT_JUNK_THRESHOLD_SECS)
            })
            .cloned()
            .collect()
    }

    /// Re-derives the visible groups from the unfiltered master list and
    /// the junk-filter action state, then refreshes the content pane.
    /// Pure recompute; no db round-trip.
    pub fn refilter(&self) {
        // The filtered entry set is about to change (junk toggle or a fresh
        // import), so the cached whole-history overview aggregates no longer
        // apply. Drop them; refresh_content rebuilds on demand.
        self.imp().overview_base.replace(None);

        let entries = self.imp().entries.borrow();
        let groups = library::grouped(
            &entries,
            self.junk_filter_on(),
            colophon_core::model::DEFAULT_JUNK_THRESHOLD_SECS,
        );
        drop(entries);

        // If the selected book just got junk-filtered away, fall back.
        let selection = *self.imp().selection.borrow();
        if let Selection::Book(id) = selection {
            let visible = groups
                .iter()
                .flat_map(|g| &g.entries)
                .any(|e| e.book.id == id);
            if !visible {
                self.imp().selection.replace(Selection::Overview);
            }
        }

        self.imp()
            .library_view
            .set_groups(&groups, *self.imp().selection.borrow());
        self.refresh_content();
    }

    fn on_select(&self, selection: Selection) {
        if *self.imp().selection.borrow() == selection {
            return;
        }
        self.imp().selection.replace(selection);
        self.refresh_content();
    }

    /// The toolbar title label and the window title both follow the
    /// content pane, so compositor bars stay meaningful.
    fn set_content_title(&self, title: &str) {
        self.imp().content_title.set_text(title);
        let window_title = if title == "Colophon" {
            String::from("Colophon")
        } else {
            format!("{title} \u{b7} Colophon")
        };
        self.set_title(Some(&window_title));
    }

    /// Renders the content pane for the current selection.
    fn refresh_content(&self) {
        let imp = self.imp();
        let entries = self.filtered_entries();
        // The logical reading day (spec.md "Day"): every day-keyed number
        // below is bucketed under the configured day start, and "today"
        // means the logical today.
        let day_start = settings::day_start();
        let now = Local::now().timestamp();
        let today = colophon_core::metrics::logical_date(now, &Local, day_start);

        // Test the *filtered* set: with the junk filter on and every book
        // below the threshold there is nothing to show, and rendering the
        // overview anyway produced a dashboard of zeros instead of the
        // empty state. Say which of the two emptinesses it is, so the
        // prompt to import never appears to someone who already has.
        if entries.is_empty() {
            imp.placeholder_detail
                .set_text(if imp.entries.borrow().is_empty() {
                    "Import statistics to see your reading here."
                } else {
                    "Every book is filtered out. Turn off the junk filter in the menu to see them."
                });
            imp.content_stack.set_visible_child_name("placeholder");
            self.set_content_title("Colophon");
            return;
        }

        match *imp.selection.borrow() {
            Selection::Overview => {
                // Reuse the cached whole-history aggregates if they were
                // built for today's date and the current filtered set;
                // otherwise build them once. Window toggles hit the cache.
                let mut cache = imp.overview_base.borrow_mut();
                if cache.as_ref().is_none_or(|(day, _)| *day != today) {
                    *cache = Some((
                        today,
                        stats::overview_base(&entries, &Local, day_start, today),
                    ));
                }
                let (_, base) = cache.as_ref().expect("just populated");
                let overview = stats::overview_windowed(
                    base,
                    &entries,
                    &Local,
                    day_start,
                    today,
                    imp.overview_page.window_days(),
                );
                // The recap card's year selection (spec.md "Recap,
                // per-year variant") and the cross-book annotation
                // browser both derive from the filtered entry set.
                let year_recap = imp
                    .overview_page
                    .recap_year()
                    .map(|y| stats::recap_for_year(base, &entries, &Local, day_start, y, today));
                let annotation_groups = stats::annotations_across_books(&entries);
                drop(cache);
                imp.overview_page
                    .set_data(&overview, today, year_recap.as_ref());
                imp.overview_page.set_annotations(&annotation_groups);
                imp.content_stack.set_visible_child_name("overview");
                self.set_content_title("All Books");
            }
            Selection::Book(id) => {
                let Some(entry) = entries.iter().find(|e| e.book.id == id) else {
                    imp.content_stack.set_visible_child_name("placeholder");
                    return;
                };
                let detail = stats::book_detail(entry, &Local, day_start, today);
                imp.book_page.set_book(entry, &detail, day_start);

                // Speed trend: this book against the library baseline,
                // bucketed by the library's full span so the series stay
                // commensurable.
                let all_events: Vec<colophon_core::PageEvent> = entries
                    .iter()
                    .flat_map(|e| e.events.iter().copied())
                    .collect();
                let first_day = all_events
                    .iter()
                    .map(|e| colophon_core::metrics::logical_date(e.start_time, &Local, day_start))
                    .min();
                let bucket = stats::speed_bucket_for(first_day, today);
                let to_points = |events: &[colophon_core::PageEvent]| {
                    colophon_core::metrics::speed_series(events, &Local, bucket, day_start)
                        .iter()
                        .map(|(date, point)| crate::charts::line::speed_point(*date, point))
                        .collect::<Vec<_>>()
                };
                imp.book_page
                    .set_speed(to_points(&entry.events), to_points(&all_events), bucket);

                imp.content_stack.set_visible_child_name("book");
                self.set_content_title(crate::library::display_title(&entry.book));
            }
        }
    }

    fn set_busy(&self, busy: bool) {
        self.imp().loading.set(busy);
        self.imp().refresh_button.set_sensitive(!busy);
    }

    fn restore_geometry(&self) {
        let Some(s) = settings::settings() else {
            self.set_default_size(1000, 700);
            self.imp().paned.set_position(320);
            return;
        };
        self.set_default_size(
            s.int(settings::KEY_WINDOW_WIDTH),
            s.int(settings::KEY_WINDOW_HEIGHT),
        );
        if s.boolean(settings::KEY_WINDOW_MAXIMIZED) {
            self.maximize();
        }
        self.imp()
            .paned
            .set_position(s.int(settings::KEY_SIDEBAR_WIDTH));
    }

    fn save_geometry(&self) {
        let Some(s) = settings::settings() else {
            return;
        };
        let _ = s.set_boolean(settings::KEY_WINDOW_MAXIMIZED, self.is_maximized());
        if !self.is_maximized() {
            let (width, height) = self.default_size();
            let _ = s.set_int(settings::KEY_WINDOW_WIDTH, width);
            let _ = s.set_int(settings::KEY_WINDOW_HEIGHT, height);
        }
        // Saved on close, not per notify::position: a drag fires that
        // signal on every pixel and would hammer dconf.
        let _ = s.set_int(settings::KEY_SIDEBAR_WIDTH, self.imp().paned.position());
    }
}
