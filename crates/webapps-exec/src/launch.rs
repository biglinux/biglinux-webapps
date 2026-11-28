//! Browser command construction and execution.
//!
//! Firefox-family uses `exec()` to replace the launcher process, ensuring
//! session managers and taskbars track the correct PID.
//! Chromium-family spawns the browser in the background and exits.

use std::{convert::Infallible, os::unix::process::CommandExt, path::Path};

use webapps_core::subprocess::SubprocessSpec;
use webapps_core::{browsers::BrowserDef, config};

use crate::{wayland, Args};

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Launch a Firefox-like browser through `exec()`; returns only on failure.
///
/// Sets up the per-webapp profile directory (userChrome.css + user.js) on
/// first run, then replaces the current process with the browser. The Wayland
/// `app_id` is pinned to the `.desktop` basename via `MOZ_APP_REMOTINGNAME` so
/// the window carries the webapp icon and groups under its own taskbar entry.
pub fn firefox(
    args: &Args,
    browser_id: &str,
    def: Option<&'static BrowserDef>,
    icon: &str,
    is_flatpak: bool,
) -> Result<Infallible, String> {
    let profile_name = args.filename.trim_end_matches(".desktop");
    let profile_dir = config::profiles_dir()
        .join(browser_id)
        .join(profile_key(args));

    let previous = config::profiles_dir().join(browser_id).join(profile_name);
    migrate_named_profile(&previous, &profile_dir)
        .map_err(|error| format!("cannot preserve Firefox profile: {error}"))?;
    setup_firefox_profile(&profile_dir);

    // XApp accepts either a theme name or an absolute path here; pass the
    // raw Icon= value through so the manager's absolute path (the common
    // case after icon persistence at save time) is honored as-is.
    let (program, prefix_args) =
        base_spec(def, is_flatpak).ok_or_else(|| unregistered_browser(browser_id))?;
    // Firefox must replace this process so session managers track the browser
    // PID, not the launcher.
    let mut cmd = config::host_command(&program);
    cmd.args(&prefix_args)
        .env("XAPP_FORCE_GTKWINDOW_ICON", icon)
        // Wayland taskbar icon + grouping: the compositor (KDE/GNOME) maps a
        // window back to its `.desktop` (and thus its icon) only when the
        // Wayland `app_id` equals the `.desktop` *basename*. Firefox sets the
        // app_id from MOZ_APP_REMOTINGNAME (Mozilla bug 1859546; app_id must
        // match the desktop name, bug 1826330), so it must be `profile_name`
        // (= the installed `.desktop` basename), NOT the WM_CLASS. `--class`
        // below still carries the WM_CLASS for X11 grouping/StartupWMClass.
        .env("MOZ_APP_REMOTINGNAME", profile_name)
        .arg(format!("--class={}", args.class))
        .arg(format!("--name={profile_name}"))
        .arg("--profile")
        .arg(&profile_dir)
        .arg("--no-remote")
        .arg(&args.url);

    Err(format!("exec failed: {}", cmd.exec()))
}

/// Launch a Chromium-family browser in the background.
///
/// On Wayland with a `-BigWebApp`-suffixed desktop file, performs the
/// compositor icon-swap workaround before spawning the browser.
pub fn chromium(
    args: &Args,
    browser_id: &str,
    def: Option<&'static BrowserDef>,
    is_flatpak: bool,
) -> Result<(), String> {
    let (program, cmd_args) = build_chromium_spec(args, browser_id, def, is_flatpak)
        .ok_or_else(|| unregistered_browser(browser_id))?;

    let spawn = move || {
        SubprocessSpec::builder()
            .program(program.as_str())
            .on_host()
            .args(&cmd_args)
            .build()
            .spawn_detached()
            .map_err(|error| format!("failed to spawn browser: {error}"))
    };

    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    if args.filename.contains("-BigWebApp") && session == "wayland" {
        wayland::swap_and_launch(&args.filename, spawn)
    } else {
        spawn()
    }
}

/// Neither an installed `native_paths` entry nor a `flatpak_app_id` resolved, and
/// the id itself never becomes the program name.
fn unregistered_browser(browser_id: &str) -> String {
    format!("no installed program is registered for browser {browser_id:?}")
}

/// Grant a Flatpak app access to the webapp's data directory.
///
/// Runs `flatpak override --user --filesystem=<path> <app_id>` so the
/// sandboxed browser can read and write its profile data.
pub fn grant_flatpak_access(browser_id: &str, app_id: &str) {
    let data_dir = config::profiles_dir().join(browser_id);
    let status = SubprocessSpec::builder()
        .program("flatpak")
        .on_host()
        .args([
            "override",
            "--user",
            &format!("--filesystem={}", data_dir.display()),
            app_id,
        ])
        .build()
        .run();
    if let Err(e) = status {
        eprintln!("big-webapps-exec: flatpak override failed: {e}");
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Create a per-webapp Firefox profile with the webapp appearance CSS/JS.
///
/// Files are copied from `/usr/share/biglinux/webapps/profile/` only when
/// the `chrome/` subdirectory does not yet exist (first launch).
fn setup_firefox_profile(profile_dir: &Path) {
    let chrome_dir = profile_dir.join("chrome");
    if chrome_dir.exists() {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&chrome_dir) {
        eprintln!("big-webapps-exec: cannot create Firefox profile: {e}");
        return;
    }
    copy_profile_file(
        &config::share_dir().join("biglinux/webapps/profile/userChrome.css"),
        &chrome_dir.join("userChrome.css"),
    );
    copy_profile_file(
        &config::share_dir().join("biglinux/webapps/profile/user.js"),
        &profile_dir.join("user.js"),
    );
}

fn copy_profile_file(src: &Path, dst: &Path) {
    if let Err(e) = std::fs::copy(src, dst) {
        eprintln!("big-webapps-exec: cannot copy {}: {e}", src.display());
    }
}

/// Build `(program, argv_prefix)` for any browser (Flatpak or native).
///
/// For Flatpak: `("flatpak", ["run", "<app_id>"])`
/// For native: `("<binary_path>", [])`
///
/// Defense-in-depth: never falls back to `browser_id` as the program
/// name. If `def` does not resolve a known program (registered
/// `flatpak_app_id` for Flatpak, or an existing `native_paths` entry
/// for native), the function returns `None`. The caller must reject
/// the launch — passing `browser_id` to `Command::new` would let a
/// malicious or stale registry entry control the executed binary.
fn base_spec(def: Option<&BrowserDef>, is_flatpak: bool) -> Option<(String, Vec<String>)> {
    if is_flatpak {
        let app_id = def.and_then(|d| d.flatpak_app_id.as_deref())?;
        Some((
            "flatpak".to_string(),
            vec!["run".to_string(), app_id.to_string()],
        ))
    } else {
        let exec = def.and_then(webapps_core::browsers::native_browser_path)?;
        Some((exec, Vec::new()))
    }
}

/// Assemble the complete Chromium argv as `(program, args)`.
///
/// Always uses an isolated `--user-data-dir` so the webapp runs in its own
/// browser process. Sharing the browser's main user-data-dir routes the new
/// window through IPC into the existing process, causing the taskbar to group
/// the webapp under the browser's own entry instead of its own `.desktop`.
///
/// For sentinel profiles "Default" / "Browser" the data dir is per-webapp
/// (keyed by `args.filename`); custom names share their named dir across
/// webapps that opted in.
fn build_chromium_spec(
    args: &Args,
    browser_id: &str,
    def: Option<&BrowserDef>,
    is_flatpak: bool,
) -> Option<(String, Vec<String>)> {
    let (program, mut cmd_args) = base_spec(def, is_flatpak)?;

    let profile_dir = config::profiles_dir()
        .join(browser_id)
        .join(profile_key(args));
    let _ = std::fs::create_dir_all(&profile_dir);

    cmd_args.extend([
        "--no-default-browser-check".to_string(),
        "--no-first-run".to_string(),
        format!("--user-data-dir={}", profile_dir.display()),
        format!("--profile-directory={}", args.profile),
        format!("--class={}", args.class),
        format!("--app={}", args.url),
    ]);
    Some((program, cmd_args))
}

fn profile_key(args: &Args) -> &str {
    if args.profile == "Default" || args.profile == "Browser" {
        args.filename.trim_end_matches(".desktop")
    } else {
        &args.profile
    }
}

fn migrate_named_profile(previous: &Path, destination: &Path) -> std::io::Result<()> {
    if previous != destination && previous.is_dir() && !destination.exists() {
        std::fs::rename(previous, destination)?;
    }
    Ok(())
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    /// Guards: security refusal: a browser id never becomes the program name.
    #[test]
    fn unresolved_browser_has_no_program() {
        let unregistered = BrowserDef {
            id: "missing".into(),
            display_name: "Missing".into(),
            native_paths: vec!["/nonexistent/bin/missing".into()],
            wm_class_prefix: String::new(),
            desktop_pattern: String::new(),
            desktop_aliases: Vec::new(),
            firefox_like: false,
            flatpak_app_id: None,
            flatpak_id: None,
            legacy_flatpak_ids: Vec::new(),
        };
        assert!(base_spec(None, false).is_none());
        assert!(base_spec(None, true).is_none());
        assert!(base_spec(Some(&unregistered), false).is_none());
        assert!(base_spec(Some(&unregistered), true).is_none());
    }

    #[test]
    fn custom_profiles_share_a_name_and_default_profiles_remain_isolated() {
        let mut args = Args {
            filename: "first.desktop".into(),
            browser: "firefox".into(),
            class: "first".into(),
            profile: "Work Profile".into(),
            url: "https://example.com".into(),
        };
        assert_eq!(profile_key(&args), "Work Profile");
        args.filename = "second.desktop".into();
        assert_eq!(profile_key(&args), "Work Profile");
        args.profile = "Default".into();
        assert_eq!(profile_key(&args), "second");
        args.profile = "Browser".into();
        assert_eq!(profile_key(&args), "second");
    }
    #[test]
    fn named_profile_migration_preserves_existing_sessions_without_overwriting_shared_profiles() {
        let root = tempfile::tempdir().unwrap();
        let previous = root.path().join("app-id");
        let destination = root.path().join("Work Profile");
        std::fs::create_dir(&previous).unwrap();
        std::fs::write(previous.join("cookies.sqlite"), b"saved sessions").unwrap();
        migrate_named_profile(&previous, &destination).unwrap();
        assert_eq!(
            std::fs::read(destination.join("cookies.sqlite")).unwrap(),
            b"saved sessions"
        );
        assert!(!previous.exists());
        std::fs::create_dir(&previous).unwrap();
        std::fs::write(previous.join("cookies.sqlite"), b"another session").unwrap();
        migrate_named_profile(&previous, &destination).unwrap();
        assert_eq!(
            std::fs::read(destination.join("cookies.sqlite")).unwrap(),
            b"saved sessions"
        );
        assert_eq!(
            std::fs::read(previous.join("cookies.sqlite")).unwrap(),
            b"another session"
        );
    }
}
