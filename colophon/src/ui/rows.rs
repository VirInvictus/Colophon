//! Shared plain-GTK list rows (the adw::ActionRow replacements): a
//! title with an optional dim subtitle on the left, an optional suffix
//! widget trailing on the right, in the denser Phase 6 spacing.

use gtk::pango;
use gtk::prelude::*;

use crate::fmt::annotation_place;

/// A non-activatable list row. Long titles and subtitles ellipsize; the
/// subtitle carries itself as a tooltip so nothing is lost to the cut.
pub fn row(title: &str, subtitle: Option<&str>, suffix: Option<&gtk::Widget>) -> gtk::ListBoxRow {
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let title_label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    text.append(&title_label);
    if let Some(subtitle) = subtitle.filter(|s| !s.is_empty()) {
        let subtitle_label = gtk::Label::builder()
            .label(subtitle)
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .tooltip_text(subtitle)
            .css_classes(["caption", "dim-label"])
            .build();
        text.append(&subtitle_label);
    }
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&text);
    if let Some(suffix) = suffix {
        suffix.set_valign(gtk::Align::Center);
        content.append(suffix);
    }
    gtk::ListBoxRow::builder()
        .activatable(false)
        .child(&content)
        .build()
}

/// The common flavour: a dim value label as the suffix.
pub fn value_row(title: &str, value: &str, subtitle: Option<&str>) -> gtk::ListBoxRow {
    let value_label = gtk::Label::builder()
        .label(value)
        .xalign(1.0)
        .css_classes(["dim-label"])
        .build();
    row(title, subtitle, Some(value_label.upcast_ref()))
}

/// One annotation-browser row (spec.md "Annotation browser"): kind and
/// rescaled position as the small dim heading ("location unknown" when the
/// sidecar doesn't say), the device-captured
/// excerpt as wrapped body text, the user's note dim beneath it. A
/// bookmark has no text, so only the heading renders for it.
pub fn annotation_row(
    a: &colophon_core::sidecar::Annotation,
    activatable: bool,
) -> gtk::ListBoxRow {
    let kind = match a.kind {
        colophon_core::sidecar::AnnotationKind::Highlight => "Highlight",
        colophon_core::sidecar::AnnotationKind::Note => "Note",
        colophon_core::sidecar::AnnotationKind::Bookmark => "Bookmark",
    };
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    let heading = gtk::Label::builder()
        .label(format!("{kind} \u{b7} {}", annotation_place(a.position)))
        .xalign(0.0)
        .css_classes(["caption", "dim-label"])
        .build();
    content.append(&heading);
    if let Some(text) = a.text.as_deref().filter(|t| !t.is_empty()) {
        let excerpt = gtk::Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .build();
        content.append(&excerpt);
    }
    if let Some(note) = a.note.as_deref().filter(|n| !n.is_empty()) {
        let note_label = gtk::Label::builder()
            .label(note)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["dim-label"])
            .build();
        content.append(&note_label);
    }
    gtk::ListBoxRow::builder()
        .activatable(activatable)
        .child(&content)
        .build()
}
