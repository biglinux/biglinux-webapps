//! Window geometry: persistence of size across sessions.
use std::path::Path;

use adw::prelude::*;
use libadwaita as adw;
use webapps_core::window_geometry::WindowGeometry;

const DEFAULT_WIDTH: i32 = 1024;
const DEFAULT_HEIGHT: i32 = 720;
const MIN_SAVED: i32 = 200;

/// Size `window` from the saved geometry; the window keeps its defaults when none
/// is usable.
pub(super) fn load_geometry(window: &adw::ApplicationWindow, config_path: &Path) {
    let Some(saved) = WindowGeometry::load(config_path) else {
        return;
    };
    window.set_default_size(saved.width, saved.height);
    if saved.maximized {
        window.maximize();
    }
}

/// Save the window geometry. Skips while in fullscreen.
// legacy: migrate to big_app_kit::window_size::keep_window_size; webapps does not depend on
// big-app-kit yet.
pub(super) fn save_geometry(window: &adw::ApplicationWindow, config_path: &Path) {
    if window.is_fullscreen() {
        return;
    }
    // The allocation of a maximized window is the monitor's; default_size()
    // keeps the last unmaximized size.
    let (width, height) = if window.is_maximized() {
        let (width, height) = window.default_size();
        (
            if width > 0 { width } else { DEFAULT_WIDTH },
            if height > 0 { height } else { DEFAULT_HEIGHT },
        )
    } else {
        (
            window.width().max(MIN_SAVED),
            window.height().max(MIN_SAVED),
        )
    };
    let geometry = WindowGeometry {
        width,
        height,
        maximized: window.is_maximized(),
    };
    if let Err(error) = geometry.save(config_path) {
        log::error!("Failed to save geometry: {error:#}");
    }
}
