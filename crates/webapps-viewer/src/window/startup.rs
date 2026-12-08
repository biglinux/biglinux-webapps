use std::{cell::Cell, rc::Rc};

use glib::clone;
use libadwaita as adw;
use webkit6 as webkit;
use webkit6::prelude::*;

/// Starts the first load once the window is mapped, after the loading veil
/// and the load handlers are connected.
pub(super) fn connect_initial_load(
    window: &adw::ApplicationWindow,
    webview: &webkit::WebView,
    url: &str,
) {
    let initial_url = url.to_string();
    let initial_load_started = Rc::new(Cell::new(false));
    window.connect_map(clone!(
        #[weak]
        webview,
        move |_| {
            if !initial_load_started.replace(true) {
                webview.load_uri(&initial_url);
            }
        }
    ));
}
