use crate::platform::desktop;
use adw::prelude::*;
use glib::clone;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

/// Register window-scoped GActions backed by [`Gtk::Application::set_accels_for_action`].
///
/// GActions, rather than a raw `ShortcutController`, let menus show the
/// accelerators and let assistive technology find them.
pub(super) fn install_shortcuts(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    add_btn: &gtk::Button,
    search_btn: &gtk::ToggleButton,
) {
    let add_action = desktop::install_action(
        window,
        "add-webapp",
        clone!(
            #[weak]
            add_btn,
            move || add_btn.emit_clicked()
        ),
    );
    // Add stays off until browser detection finishes; the action follows it, so the
    // empty list's Add button and Ctrl+N are off too.
    add_btn
        .bind_property("sensitive", &add_action, "enabled")
        .sync_create()
        .build();
    app.set_accels_for_action("win.add-webapp", &["<Ctrl>n"]);

    desktop::install_action(
        window,
        "toggle-search",
        clone!(
            #[weak]
            search_btn,
            move || search_btn.set_active(!search_btn.is_active())
        ),
    );
    app.set_accels_for_action("win.toggle-search", &["<Ctrl>f"]);

    desktop::install_action(
        window,
        "quit",
        // Closing the window runs its close-request (geometry is saved there);
        // the application ends with its last window.
        clone!(
            #[weak]
            window,
            move || window.close()
        ),
    );
    app.set_accels_for_action("win.quit", &["<Ctrl>q"]);

    desktop::install_action(
        window,
        "shortcuts",
        clone!(
            #[weak]
            window,
            move || super::shortcuts_window::present(&window)
        ),
    );
    app.set_accels_for_action("win.shortcuts", &["<Ctrl>question", "F1"]);
}
