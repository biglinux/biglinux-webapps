use big_gtk_kit::alert::Alert;
use gtk4 as gtk;
use libadwaita::prelude::*;

pub fn confirm_dialog_with_cancel_id(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    cancel_response: &str,
    cancel_label: &str,
    confirm_response: &str,
    confirm_label: &str,
) -> Alert {
    let dialog = Alert::new(Some(parent), Some(heading), Some(body));
    dialog.set_close_response(cancel_response);
    dialog.set_default_response(Some(cancel_response));
    dialog.add_response(cancel_response, cancel_label);
    dialog.add_response(confirm_response, confirm_label);
    dialog
}
