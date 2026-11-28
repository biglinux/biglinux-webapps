use std::cell::Cell;
use std::rc::Rc;

use glib::clone;
use gtk4 as gtk;
use libadwaita as adw;
use webkit6 as webkit;
use webkit6::prelude::*;

use crate::platform::desktop;

pub(super) fn register_fullscreen_actions(
    window: &adw::ApplicationWindow,
    app: &gtk::Application,
    toolbar: &adw::ToolbarView,
    is_fullscreen: &Rc<Cell<bool>>,
) {
    desktop::install_action(
        window,
        "toggle-fullscreen",
        clone!(
            #[weak]
            window,
            #[weak]
            toolbar,
            #[strong]
            is_fullscreen,
            move || {
                if is_fullscreen.get() {
                    is_fullscreen.set(false);
                    toolbar.set_reveal_top_bars(true);
                    window.unfullscreen();
                } else {
                    is_fullscreen.set(true);
                    toolbar.set_reveal_top_bars(false);
                    window.fullscreen();
                }
            }
        ),
    );
    app.set_accels_for_action("win.toggle-fullscreen", &["F11"]);

    let exit_fullscreen = desktop::install_action(
        window,
        "exit-fullscreen",
        clone!(
            #[weak]
            window,
            #[weak]
            toolbar,
            #[strong]
            is_fullscreen,
            move || {
                if is_fullscreen.get() {
                    is_fullscreen.set(false);
                    toolbar.set_reveal_top_bars(true);
                    window.unfullscreen();
                }
            }
        ),
    );
    app.set_accels_for_action("win.exit-fullscreen", &["Escape"]);
    // An enabled action consumes Escape before the page sees it; pages close
    // their own menus and players with it, so the action lives only while
    // the window is fullscreen.
    exit_fullscreen.set_enabled(window.is_fullscreen());
    window.connect_fullscreened_notify(move |window| {
        exit_fullscreen.set_enabled(window.is_fullscreen());
    });
}

pub(super) fn register_close_action(window: &adw::ApplicationWindow, app: &gtk::Application) {
    desktop::install_action(
        window,
        "close-window",
        clone!(
            #[weak]
            window,
            move || {
                window.close();
            }
        ),
    );
    app.set_accels_for_action("win.close-window", &["<Ctrl>w"]);
}

pub(super) fn register_url_focus_action(
    window: &adw::ApplicationWindow,
    app: &gtk::Application,
    toolbar: &adw::ToolbarView,
    url_bar: &gtk::Revealer,
    url_entry: &gtk::Entry,
    webview: &webkit::WebView,
) {
    desktop::install_action(
        window,
        "focus-url",
        clone!(
            #[weak]
            toolbar,
            #[weak]
            url_bar,
            #[weak]
            url_entry,
            #[weak]
            webview,
            move || {
                // The bar lives in the top bars, which auto-hide and fullscreen
                // keep hidden.
                toolbar.set_reveal_top_bars(true);
                url_bar.set_reveal_child(true);
                if let Some(uri) = webview.uri() {
                    url_entry.set_text(&uri);
                }
                url_entry.grab_focus();
                url_entry.select_region(0, -1);
            }
        ),
    );
    app.set_accels_for_action("win.focus-url", &["<Ctrl>l"]);
}
