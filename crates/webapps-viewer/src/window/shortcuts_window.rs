//! Cheat-sheet dialog (Ctrl+? / F1) listing viewer shortcuts.
//!
//! Uses `AdwPreferencesDialog` instead of `GtkShortcutsWindow` because the
//! gtk-rs bindings don't expose programmatic section insertion; the preferences
//! dialog gives the same result with better AT-SPI semantics.

use adw::prelude::*;
use gettextrs::gettext;
use gtk4 as gtk;
use libadwaita as adw;

use crate::platform::info_row::{InfoRow, InfoRowSpec};

pub(super) fn present(parent: &adw::ApplicationWindow) {
    let navigation = build_group(
        &gettext("Navigation"),
        &[
            (gettext("Focus address bar"), "Ctrl+L"),
            (gettext("Reload page"), "Ctrl+R"),
            (gettext("Go back"), "Alt+←"),
            (gettext("Go forward"), "Alt+→"),
        ],
    );

    let view = build_group(
        &gettext("View"),
        &[
            (gettext("Toggle fullscreen"), "F11"),
            (gettext("Zoom In"), "Ctrl++"),
            (gettext("Zoom Out"), "Ctrl+-"),
            (gettext("Reset Zoom"), "Ctrl+0"),
        ],
    );

    let window_group = build_group(
        &gettext("Window"),
        &[
            (gettext("Close window"), "Ctrl+W"),
            (gettext("Show this dialog"), "F1"),
        ],
    );

    let page = adw::PreferencesPage::builder()
        .title(gettext("Keyboard Shortcuts"))
        .icon_name("input-keyboard-symbolic")
        .build();
    page.add(&navigation);
    page.add(&view);
    page.add(&window_group);

    let dialog = adw::PreferencesDialog::builder()
        .title(gettext("Keyboard Shortcuts"))
        .build();
    dialog.add(&page);
    dialog.present(Some(parent));
}

fn build_group(title: &str, rows: &[(String, &str)]) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    for (label, accel) in rows {
        let row = InfoRow::new(InfoRowSpec::new(label.as_str())).into_root();
        let accel_label = gtk::Label::builder()
            .label(format!("<tt>{}</tt>", gtk::glib::markup_escape_text(accel)))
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
    group
}
