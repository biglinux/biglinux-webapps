use big_gtk_kit::alert::Alert;
use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;

pub fn confirm_dialog(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    cancel_label: &str,
    confirm_response: &str,
    confirm_label: &str,
    destructive: bool,
) -> Alert {
    let dialog = Alert::new(Some(parent), Some(heading), Some(body));
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("cancel"));
    dialog.add_response("cancel", cancel_label);
    dialog.add_response(confirm_response, confirm_label);
    if destructive {
        dialog.set_response_appearance(confirm_response, adw::ResponseAppearance::Destructive);
    }
    dialog
}

#[expect(
    clippy::disallowed_methods,
    reason = "kept: the welcome dialog is shown once per install, so a reused Alert saves nothing"
)]
pub fn content_dialog(heading: &str, close_label: &str) -> (adw::AlertDialog, gtk::Box) {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .close_response("close")
        .default_response("close")
        .build();
    dialog.add_response("close", close_label);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    dialog.set_extra_child(Some(&content));
    (dialog, content)
}
