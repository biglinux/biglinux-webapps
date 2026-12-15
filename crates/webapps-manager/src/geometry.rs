//! Persist and restore the main window's size across sessions, in a JSON file
//! inside [`webapps_core::config::config_dir`].

use std::path::{Path, PathBuf};

use gtk4 as gtk;
use gtk4::prelude::*;

use webapps_core::config;
use webapps_core::window_geometry::WindowGeometry;

const DEFAULT_WIDTH: i32 = 800;
const DEFAULT_HEIGHT: i32 = 650;
const MIN_SAVED: i32 = 200;

/// Build the JSON path for a given filename component.
pub fn geometry_path(filename: &str) -> PathBuf {
    config::config_dir().join(filename)
}

/// Size `window` from the saved geometry, or `(default_width, default_height)`
/// when none is usable.
pub fn load_geometry<W: IsA<gtk::Window>>(
    window: &W,
    path: &Path,
    default_width: i32,
    default_height: i32,
) {
    let Some(saved) = WindowGeometry::load(path) else {
        window.set_default_size(default_width, default_height);
        return;
    };
    window.set_default_size(saved.width, saved.height);
    if saved.maximized {
        window.upcast_ref::<gtk::Window>().maximize();
    }
}

/// Save the current geometry. Skips while the window is in fullscreen.
// legacy: migrate to big_app_kit::window_size::keep_window_size; webapps does not depend on
// big-app-kit yet.
pub fn save_geometry<W: IsA<gtk::Window>>(window: &W, path: &Path) {
    let window = window.upcast_ref::<gtk::Window>();
    if window.is_fullscreen() {
        return;
    }
    let (width, height) = if window.is_maximized() {
        // The allocation of a maximized window is the monitor's; keep the last
        // unmaximized size so restoring does not trap the user full-screen.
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
    if let Err(error) = geometry.save(path) {
        log::error!("Failed to save geometry to {}: {error:#}", path.display());
    }
}
