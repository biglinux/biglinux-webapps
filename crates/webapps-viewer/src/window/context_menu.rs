use gettextrs::gettext;
use gtk::glib::variant::ToVariant;
use gtk4 as gtk;
use webkit6 as webkit;
use webkit6::prelude::*;

use crate::platform::desktop;

pub(super) fn setup_context_menu(webview: &webkit::WebView) {
    use gtk::gio;

    let ctx_group = gio::SimpleActionGroup::new();
    let webview_ref = webview.downgrade();
    let action = desktop::install_string_action(&ctx_group, "open-link-browser", move |uri| {
        if let Some(webview) = webview_ref.upgrade() {
            super::navigation::hand_off(&webview, &uri, true);
        }
    });
    webview.insert_action_group("ctx", Some(&ctx_group));

    let action_ref = action;
    webview.connect_context_menu(move |_wv, menu, hit| {
        if let Some(uri) = hit.link_uri() {
            menu.append(&webkit::ContextMenuItem::new_separator());
            let target = uri.to_variant();
            let item = webkit::ContextMenuItem::from_gaction(
                &action_ref,
                &gettext("Open Link in Browser"),
                Some(&target),
            );
            menu.append(&item);
        }
        false
    });
}
