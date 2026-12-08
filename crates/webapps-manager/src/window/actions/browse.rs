use std::path::Path;

use gtk::{gio, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use crate::platform::desktop;

use webapps_core::config;

use super::super::context::WindowContext;

pub(super) fn install(context: &WindowContext) {
    let window = context.window.downgrade();
    desktop::install_action(&*context.window, "browse-apps", move || {
        open_folder(window.upgrade().as_ref(), &config::applications_dir());
    });

    let window = context.window.downgrade();
    desktop::install_action(&*context.window, "browse-profiles", move || {
        // Browsers create their profile folder on first launch.
        let path = config::profiles_dir();
        if let Err(error) = std::fs::create_dir_all(&path) {
            log::warn!("Create {}: {error}", path.display());
        }
        open_folder(window.upgrade().as_ref(), &path);
    });
}

/// Opens `path` in the file manager, which the compositor raises because the
/// launch carries an activation token for `window`.
fn open_folder(window: Option<&adw::ApplicationWindow>, path: &Path) {
    let file = gio::File::for_path(path);
    gtk::FileLauncher::new(Some(&file)).launch(window, None::<&gio::Cancellable>, |result| {
        if let Err(error) = result {
            log::warn!("Open folder in file manager: {error}");
        }
    });
}
