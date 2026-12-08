use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use webapps_core::models::WebApp;

use crate::{service, ui_async};

use super::super::ui::DialogWidgets;
use super::super::validation::SaveValidationError;
use super::super::{DialogResult, validation};

// Handlers on widgets inside the dialog hold it weakly: a strong reference
// would keep every closed dialog alive.
pub(crate) fn setup_cancel_handler(widgets: &DialogWidgets) {
    let dialog = widgets.dialog.downgrade();
    widgets.cancel_button.connect_clicked(move |_| {
        if let Some(dialog) = dialog.upgrade() {
            dialog.close();
        }
    });
}

pub(crate) fn setup_save_handler(
    widgets: &DialogWidgets,
    webapp_cell: Rc<RefCell<WebApp>>,
    is_new: bool,
    on_done: impl Fn(DialogResult) + 'static,
) {
    let dialog = widgets.dialog.downgrade();
    let url_row = widgets.url_row.downgrade();
    let name_row = widgets.name_row.downgrade();
    let profile_entry = widgets.profile_entry.downgrade();
    let cancel_button = widgets.cancel_button.downgrade();
    let spinner_box = widgets.spinner_box.downgrade();
    // on_done fires at most once; wrap it so it can be moved into the worker
    // callback without Fn/FnOnce conflicts.
    let on_done = Rc::new(on_done);
    for row in [&widgets.url_row, &widgets.name_row, &widgets.profile_entry] {
        let dialog = dialog.clone();
        row.connect_changed(move |row| {
            clear_row_error(row);
            if let Some(dialog) = dialog.upgrade() {
                hide_save_error(&dialog);
            }
        });
    }
    widgets.save_button.connect_clicked(move |save_button| {
        let (
            Some(dialog),
            Some(url_row),
            Some(name_row),
            Some(profile_entry),
            Some(cancel_button),
            Some(spinner_box),
        ) = (
            dialog.upgrade(),
            url_row.upgrade(),
            name_row.upgrade(),
            profile_entry.upgrade(),
            cancel_button.upgrade(),
            spinner_box.upgrade(),
        )
        else {
            return;
        };
        let app = webapp_cell.borrow().clone();
        let app = match validation::validate_for_save(&app) {
            Ok(app) => app,
            Err(error) => {
                let (row, message) = match error {
                    SaveValidationError::EmptyName => (&name_row, gettext("Enter a name")),
                    SaveValidationError::EmptyUrl | SaveValidationError::InvalidUrl => {
                        (&url_row, gettext("Enter a valid web address"))
                    }
                    SaveValidationError::InvalidProfile(_) => (
                        &profile_entry,
                        if profile_entry.text().trim().is_empty() {
                            gettext("Enter a profile name")
                        } else {
                            gettext("A profile name cannot be . or .. or contain /")
                        },
                    ),
                };
                mark_row_error(row, &message);
                reveal_save_error(&dialog, &message);
                row.grab_focus();
                return;
            }
        };

        dialog.set_can_close(false);
        dialog.set_sensitive(false);
        save_button.set_sensitive(false);
        cancel_button.set_sensitive(false);
        spinner_box.set_visible(true);

        let save_button = save_button.downgrade();
        let on_done = on_done.clone();
        let app_for_log = app.clone();
        ui_async::run_with_result(
            move || {
                if is_new {
                    service::create_webapp(&app)
                } else {
                    service::update_webapp(&app)
                }
            },
            move |result| {
                dialog.set_can_close(true);
                dialog.set_sensitive(true);
                spinner_box.set_visible(false);
                match result {
                    Ok(()) => {
                        log::info!(
                            "Saved webapp '{}' mode={:?}",
                            app_for_log.app_name,
                            app_for_log.app_mode
                        );
                        dialog.close();
                        on_done(DialogResult { saved: true });
                    }
                    Err(err) => {
                        log::error!("Save webapp failed: {err}");
                        if let Some(save_button) = save_button.upgrade() {
                            save_button.set_sensitive(true);
                        }
                        cancel_button.set_sensitive(true);
                        let message = if err.is::<service::ProfileInUse>() {
                            gettext("Close this webapp before changing its address")
                        } else {
                            gettext("Failed to save webapp")
                        };
                        reveal_save_error(&dialog, &message);
                    }
                }
            },
        );
    });
}

pub(crate) fn setup_destroy_handler(
    dialog: &adw::Dialog,
    debounce_handle: Rc<RefCell<Option<glib::SourceId>>>,
) {
    // Cancel a pending detect-debounce when the dialog closes without saving —
    // otherwise the timeout fires after the widget tree is torn down and tries
    // to mutate already-dropped widgets.
    dialog.connect_closed(move |_| {
        if let Some(id) = debounce_handle.borrow_mut().take() {
            id.remove();
        }
    });
}

fn mark_row_error(row: &adw::EntryRow, message: &str) {
    row.add_css_class("error");
    row.update_state(&[gtk::accessible::State::Invalid(
        gtk::AccessibleInvalidState::True,
    )]);
    row.update_property(&[gtk::accessible::Property::Description(message)]);
}

pub(super) fn clear_row_error(row: &adw::EntryRow) {
    row.remove_css_class("error");
    row.reset_state(gtk::AccessibleState::Invalid);
    row.reset_property(gtk::AccessibleProperty::Description);
}

/// The banner `reveal_save_error` placed after the header, if any.
fn save_error_banner(dialog: &adw::Dialog) -> Option<adw::Banner> {
    dialog
        .child()?
        .first_child()?
        .next_sibling()?
        .downcast::<adw::Banner>()
        .ok()
}

pub(super) fn hide_save_error(dialog: &adw::Dialog) {
    if let Some(banner) = save_error_banner(dialog) {
        banner.set_revealed(false);
    }
}

fn reveal_save_error(dialog: &adw::Dialog, message: &str) {
    let Some(child) = dialog.child() else {
        return;
    };
    let Ok(container) = child.downcast::<gtk::Box>() else {
        return;
    };

    // The outer Box from shell.rs is [HeaderBar, Overlay]; insert the banner
    // between them. If an AdwBanner is already present (second child), reuse it.
    if let Some(banner) = save_error_banner(dialog) {
        banner.set_title(message);
        banner.set_revealed(true);
        return;
    }

    let banner = adw::Banner::new(message);
    banner.set_revealed(true);
    let header = container.first_child();
    container.insert_child_after(&banner, header.as_ref());
}
