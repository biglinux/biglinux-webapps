//! In-app cheat-sheet for keyboard shortcuts (Ctrl+? / F1).
//!
//! Uses `AdwPreferencesDialog` + `AdwActionRow` instead of `GtkShortcutsWindow`.
//! The gtk-rs bindings for `ShortcutsWindow` don't expose programmatic section
//! insertion, and `AdwPreferencesDialog` covers the same use case with better
//! AT-SPI semantics (each row is announced individually).

use adw::prelude::*;
use gettextrs::gettext;
use gtk4 as gtk;
use libadwaita as adw;

use crate::platform::info_row::{InfoRow, InfoRowSpec};

pub(super) fn present(parent: &adw::ApplicationWindow) {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("General"))
        .build();
    add_shortcut(&group, &gettext("New WebApp"), "Ctrl+N");
    add_shortcut(&group, &gettext("Search"), "Ctrl+F");
    add_shortcut(&group, &gettext("Quit"), "Ctrl+Q");
    add_shortcut(&group, &gettext("Show this dialog"), "F1");

    let page = adw::PreferencesPage::builder()
        .title(gettext("Keyboard Shortcuts"))
        .icon_name("input-keyboard-symbolic")
        .build();
    page.add(&group);

    let dialog = adw::PreferencesDialog::builder()
        .title(gettext("Keyboard Shortcuts"))
        .build();
    dialog.add(&page);
    dialog.present(Some(parent));
}

fn add_shortcut(group: &adw::PreferencesGroup, label: &str, accel: &str) {
    let row = InfoRow::new(InfoRowSpec::new(label)).into_root();
    let accel_label = gtk::Label::builder()
        .label(format!("<tt>{}</tt>", glib::markup_escape_text(accel)))
        .use_markup(true)
        .build();
    accel_label.add_css_class("dim-label");
    // AdwActionRow names and describes itself through relations to its own
    // labels, which win over properties: describe it by the accelerator.
    row.update_relation(&[gtk::accessible::Relation::DescribedBy(&[
        accel_label.upcast_ref()
    ])]);
    row.add_suffix(&accel_label);
    group.add(&row);
}
