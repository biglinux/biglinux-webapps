//! Wayland taskbar icon workaround for BigLinux WebApps.
//!
//! On Wayland, compositors identify windows by `app-id`, derived from the
//! desktop file name. When a browser launches a webapp it reports the
//! browser's own app-id, not the webapp-specific one. The workaround
//! temporarily replaces the browser's generic desktop file with the
//! webapp-specific file so the compositor picks up the correct icon.
//!
//! An advisory lock on `big-webapps-<name>.desktop.lock` in the runtime dir
//! serializes concurrent launches:
//! only its holder restores a backup left by a crash, swaps and restores. The
//! kernel drops the lock when the process exits.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// Settle time given to the compositor to re-read the desktop file after swap.
/// GNOME and KDE pick the new icon up well under this limit on current hardware;
/// slower compositors can override via `BIG_WEBAPPS_SWAP_SETTLE_MS`.
const DEFAULT_SWAP_SETTLE_MS: u64 = 500;
const ENV_SWAP_SETTLE_MS: &str = "BIG_WEBAPPS_SWAP_SETTLE_MS";

fn swap_settle() -> Duration {
    let ms = std::env::var(ENV_SWAP_SETTLE_MS)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .unwrap_or(DEFAULT_SWAP_SETTLE_MS);
    Duration::from_millis(ms)
}

/// Perform the desktop-file icon swap, call `launch`, then restore.
///
/// Launches without swapping when another `big-webapps-exec` holds the lock or
/// there is no original desktop file to stand in for.
pub fn swap_and_launch<T>(filename: &str, launch: impl FnOnce() -> T) -> T {
    let apps_dir = webapps_core::config::applications_dir();
    // Locks go to the runtime dir, which the session empties, so none stays
    // among the launchers.
    let lock_dir =
        std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| apps_dir.clone(), PathBuf::from);
    swap_in(&apps_dir, &lock_dir, filename, swap_settle(), launch)
}

fn swap_in<T>(
    apps_dir: &Path,
    lock_dir: &Path,
    filename: &str,
    settle: Duration,
    launch: impl FnOnce() -> T,
) -> T {
    let full_path = apps_dir.join(filename);
    let orig_name = original_desktop_name(filename);
    let orig_path = apps_dir.join(&orig_name);
    let bkp_path = apps_dir.join(format!(
        "{}-bkp.desktop",
        orig_name.trim_end_matches(".desktop")
    ));
    let lock_path = lock_dir.join(format!("big-webapps-{orig_name}.lock"));

    let Some(_lock) = try_lock(&lock_path) else {
        return launch();
    };
    // A backup only exists when a previous holder crashed mid-swap.
    if bkp_path.exists() {
        let _ = fs::rename(&bkp_path, &orig_path);
    }
    if orig_path == full_path || !orig_path.is_file() || fs::rename(&orig_path, &bkp_path).is_err()
    {
        return launch();
    }
    let _ = fs::copy(&full_path, &orig_path);
    thread::sleep(settle);

    let launched = launch();

    thread::sleep(settle);
    let _ = fs::rename(&bkp_path, &orig_path);
    launched
}

// Helpers

/// Derive the "original" desktop file name by stripping the `-BigWebApp<N>` suffix.
///
/// `"Gmail-BigWebApp1.desktop"` → `"Gmail.desktop"`
fn original_desktop_name(filename: &str) -> String {
    if let Some(pos) = filename.find("-BigWebApp") {
        let after = &filename[pos + "-BigWebApp".len()..];
        if after.starts_with(|c: char| c.is_ascii_digit()) {
            return format!("{}.desktop", &filename[..pos]);
        }
    }
    filename.to_string()
}

/// The open lock file while this process holds its exclusive lock; `None` when
/// another process holds it or the file cannot be opened. The file is never
/// removed, so every launcher locks the same inode.
fn try_lock(path: &PathBuf) -> Option<fs::File> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_GUARD: Mutex<()> = Mutex::new(());

    #[test]
    fn original_desktop_name_strips_big_webapp_suffix() {
        assert_eq!(
            original_desktop_name("Gmail-BigWebApp1.desktop"),
            "Gmail.desktop"
        );
    }

    #[test]
    fn original_desktop_name_keeps_unrelated_filenames() {
        assert_eq!(original_desktop_name("Gmail.desktop"), "Gmail.desktop");
    }

    #[test]
    fn original_desktop_name_requires_digit_after_suffix() {
        // "Gmail-BigWebAppish" is not a generated suffix
        assert_eq!(
            original_desktop_name("Gmail-BigWebAppish.desktop"),
            "Gmail-BigWebAppish.desktop"
        );
    }

    fn launch_in(apps_dir: &Path, filename: &str) -> Vec<String> {
        swap_in(apps_dir, apps_dir, filename, Duration::ZERO, || ());
        let mut names: Vec<String> = fs::read_dir(apps_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.ends_with(".lock"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn swap_without_original_leaves_no_copy() {
        let apps = tempfile::tempdir().unwrap();
        fs::write(apps.path().join("Gmail-BigWebApp1.desktop"), "webapp").unwrap();
        assert_eq!(
            launch_in(apps.path(), "Gmail-BigWebApp1.desktop"),
            ["Gmail-BigWebApp1.desktop"]
        );
    }

    #[test]
    fn swap_restores_original_and_crash_backup() {
        let apps = tempfile::tempdir().unwrap();
        fs::write(apps.path().join("Gmail-BigWebApp1.desktop"), "webapp").unwrap();
        fs::write(apps.path().join("Gmail-bkp.desktop"), "original").unwrap();
        fs::write(apps.path().join("Gmail.desktop"), "webapp").unwrap();
        assert_eq!(
            launch_in(apps.path(), "Gmail-BigWebApp1.desktop"),
            ["Gmail-BigWebApp1.desktop", "Gmail.desktop"]
        );
        assert_eq!(
            fs::read_to_string(apps.path().join("Gmail.desktop")).unwrap(),
            "original"
        );
    }

    #[test]
    fn swap_skipped_while_another_launch_holds_lock() {
        let apps = tempfile::tempdir().unwrap();
        fs::write(apps.path().join("Gmail-BigWebApp1.desktop"), "webapp").unwrap();
        fs::write(apps.path().join("Gmail.desktop"), "original").unwrap();
        let _held = try_lock(&apps.path().join("big-webapps-Gmail.desktop.lock")).unwrap();
        let seen = swap_in(
            apps.path(),
            apps.path(),
            "Gmail-BigWebApp1.desktop",
            Duration::ZERO,
            || fs::read_to_string(apps.path().join("Gmail.desktop")).unwrap(),
        );
        assert_eq!(seen, "original");
    }

    #[test]
    fn swap_settle_falls_back_to_default_when_env_missing() {
        let _guard = ENV_GUARD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::env::remove_var(ENV_SWAP_SETTLE_MS);
        assert_eq!(swap_settle(), Duration::from_millis(DEFAULT_SWAP_SETTLE_MS));
    }

    #[test]
    fn swap_settle_honours_env_override() {
        let _guard = ENV_GUARD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::env::set_var(ENV_SWAP_SETTLE_MS, "1234");
        assert_eq!(swap_settle(), Duration::from_millis(1234));
        std::env::remove_var(ENV_SWAP_SETTLE_MS);
    }

    #[test]
    fn swap_settle_ignores_non_numeric_env() {
        let _guard = ENV_GUARD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::env::set_var(ENV_SWAP_SETTLE_MS, "not-a-number");
        assert_eq!(swap_settle(), Duration::from_millis(DEFAULT_SWAP_SETTLE_MS));
        std::env::remove_var(ENV_SWAP_SETTLE_MS);
    }
}
