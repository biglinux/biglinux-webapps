//! Migration of legacy shell-based webapps into the current `WebApp` model:
//! parses the old shell wrappers and converts entries on import.

mod parse;
mod shell;

use std::collections::{BTreeSet, HashMap};
use std::{fs, io, thread};

use anyhow::{Context as _, Result, anyhow};

use webapps_core::config;
use webapps_core::desktop;
use webapps_core::models::{AppMode, WebApp, WebAppCollection};

use super::browser_url::resolve_browser_url;
use super::crud::{ProfileInUse, keep_default_profile};
use super::transaction::RegistryTransaction;
use super::{save_webapps, try_load_webapps, webapps_json_path};

/// Marker indicating the viewer-mode `StartupWMClass` realignment migration ran.
///
/// v1 aligned `StartupWMClass` with the viewer's host-only GTK application ID.
/// v2 moved viewer IDs to host+path. v3 keeps existing viewer identities stable
/// and only uses path-aware IDs for newly created entries, so WebKit cookies do
/// not move just because the URL derivation changed. v4 rewrites
/// `StartupWMClass` for ids starting with a digit, which GLib refuses as an
/// application id element. v5 drops the `MimeType` and `%f` file arguments,
/// which the viewer no longer accepts.
const WMCLASS_MIGRATION_MARKER: &str = ".desktop-wmclass-aligned-v5";

/// Marker for the browser-mode realignment migration.
///
/// Pre-fix browser-mode `.desktop` entries set `StartupWMClass` to a value
/// (`<browser-prefix>-<url>-Default`) that did not match what Chromium
/// reports, and `big-webapps-exec` never forwarded `--class` to the browser,
/// so the launched window's WM_CLASS came from the URL alone. The mismatch
/// caused taskbars to group webapp windows under the host browser's own
/// `.desktop` entry. This marker records that the one-shot regeneration with
/// the corrected derivation has run; v3 also drops the `MimeType` and `%f`
/// file arguments, which no launcher reads.
const BROWSER_WMCLASS_MIGRATION_MARKER: &str = ".desktop-wmclass-browser-v3";

/// Marker for the icon-persistence migration.
///
/// Pre-fix entries kept `Icon=` pointing at a volatile favicon cache path or
/// at a bare stem in `~/.local/share/icons/` that no icon theme indexed, so
/// GNOME Shell taskbars fell back to a generic glyph. This marker records
/// that the one-shot pass re-persisted each webapp's icon into our data dir
/// and rewrote `Icon=` to the stable absolute path.
const ICON_PERSIST_MIGRATION_MARKER: &str = ".desktop-icon-persisted-v1";

/// Marker for the Browser-mode `.desktop` filename realignment.
///
/// Chromium-family browsers ignore `--class` when picking the xdg-shell
/// `app_id` on Wayland; they synthesize one from the binary name, host,
/// path, and profile dir (e.g. `brave-open.spotify.com__intl-pt_-Default`).
/// GNOME Shell's primary window→.desktop lookup matches that `app_id`
/// against the `.desktop` basename, so pre-fix entries (whose filenames used
/// `__` separators and no browser prefix) lost the icon mapping and fell back
/// to the host browser's taskbar group. v2 additionally pre-follows redirects
/// (Spotify → `/intl-pt/` on pt-BR locale) so the prediction matches the
/// post-redirect app_id Brave actually emits. This marker records that the
/// rename to the canonical scheme has run and no address is left pending.
const BROWSER_FILENAME_MIGRATION_MARKER: &str = ".desktop-filename-chromium-v3";

/// The addresses, one per line, whose redirect lookup got no answer or whose entry could
/// not be renamed yet. While it exists the filename migration looks up only these.
const BROWSER_FILENAME_MIGRATION_PENDING: &str = ".desktop-filename-chromium-v3.pending";

/// Bounds the threads and connections of a first run over a large registry.
const PARALLEL_LOOKUPS: usize = 16;

pub fn migrate_legacy_desktops() -> usize {
    let json_path = webapps_json_path();
    if json_path.exists() {
        return 0;
    }

    let apps_dir = config::applications_dir();
    let entries = match fs::read_dir(&apps_dir) {
        Ok(entries) => entries,
        Err(_) => return 0,
    };

    let webapps = collect_legacy_webapps(entries);
    persist_migrated_webapps(webapps)
}

/// Regenerate `AppMode::App` desktop entries once, so existing installs pick
/// up the corrected viewer app ID, desktop filename, and storage layout.
pub fn regenerate_app_mode_desktops() -> usize {
    regenerate_desktops_once(AppMode::App, WMCLASS_MIGRATION_MARKER)
}

/// Regenerate `AppMode::Browser` desktop entries once, so existing installs
/// pick up the corrected `StartupWMClass` and `--class` argument.
pub fn regenerate_browser_mode_desktops() -> usize {
    regenerate_desktops_once(AppMode::Browser, BROWSER_WMCLASS_MIGRATION_MARKER)
}

/// Rename every Browser-mode `.desktop` so its basename matches
/// the Wayland `app_id` Chromium synthesizes at launch; without this, GNOME
/// Shell can't map the running window to the entry and falls back to the
/// generic host-browser icon. Returns the number of entries changed.
///
/// Waits on the network, so it runs apart from the work a start waits for. An
/// address that gets no answer names its entry as saved and is looked up again on
/// the next call, as is one whose entry has its browser profile open.
pub fn migrate_browser_desktop_filenames() -> usize {
    count_or_log(BROWSER_FILENAME_MIGRATION_MARKER, rename_browser_desktops())
}

/// Whether [`migrate_browser_desktop_filenames`] still has work: a start after it
/// needs no thread for it.
pub fn browser_desktop_filenames_pending() -> bool {
    !config::data_dir()
        .join(BROWSER_FILENAME_MIGRATION_MARKER)
        .exists()
}

pub fn persist_existing_icons() -> usize {
    migrate_once(ICON_PERSIST_MIGRATION_MARKER, None, true)
}

fn regenerate_desktops_once(mode: AppMode, marker: &str) -> usize {
    migrate_once(marker, Some(mode), false)
}

fn rename_browser_desktops() -> Result<usize> {
    let marker = config::data_dir().join(BROWSER_FILENAME_MIGRATION_MARKER);
    if marker.exists() {
        return Ok(0);
    }
    let pending_path = config::data_dir().join(BROWSER_FILENAME_MIGRATION_PENDING);
    let pending: Option<BTreeSet<String>> = match fs::read_to_string(&pending_path) {
        Ok(addresses) => Some(addresses.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("Read the pending addresses"),
    };
    let addresses: BTreeSet<String> = try_load_webapps()?
        .webapps
        .into_iter()
        .filter(|app| app.app_mode == AppMode::Browser)
        .map(|app| app.app_url)
        .filter(|url| pending.as_ref().is_none_or(|pending| pending.contains(url)))
        .collect();
    let lookups = look_up(&addresses);

    let mut transaction = RegistryTransaction::begin()?;
    if marker.exists() {
        return Ok(0);
    }
    let (count, still_pending) = apply_lookups(&mut transaction, &lookups)?;
    if count == 0 && pending.as_ref() == Some(&still_pending) {
        return Ok(0);
    }
    if still_pending.is_empty() {
        transaction.write(&marker, b"")?;
        transaction.remove(&pending_path)?;
    } else {
        let lines: Vec<String> = still_pending.into_iter().collect();
        transaction.write(&pending_path, lines.join("\n").as_bytes())?;
    }
    transaction.commit()?;
    if count > 0 {
        desktop::refresh_desktop_database();
    }
    Ok(count)
}

fn look_up(addresses: &BTreeSet<String>) -> HashMap<&str, Result<String>> {
    let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
    let mut lookups = HashMap::with_capacity(addresses.len());
    for batch in addresses.chunks(PARALLEL_LOOKUPS) {
        thread::scope(|scope| {
            let running: Vec<_> = batch
                .iter()
                .map(|&url| (url, scope.spawn(move || resolve_browser_url(url))))
                .collect();
            for (url, lookup) in running {
                let resolved = lookup
                    .join()
                    .unwrap_or_else(|_| Err(anyhow!("the lookup panicked")));
                if let Err(error) = &resolved {
                    log::warn!("No answer from {url}, asked again at the next start: {error:#}");
                }
                lookups.insert(url, resolved);
            }
        });
    }
    lookups
}

/// Returns the number of entries changed and the addresses to look up at the next start.
fn apply_lookups(
    transaction: &mut RegistryTransaction,
    lookups: &HashMap<&str, Result<String>>,
) -> Result<(usize, BTreeSet<String>)> {
    let mut still_pending = BTreeSet::new();
    let mut count = 0;
    for app in transaction.collection.webapps.clone() {
        if app.app_mode != AppMode::Browser {
            continue;
        }
        // An address saved during the lookups was resolved by whoever saved it.
        let Some(lookup) = lookups.get(app.app_url.as_str()) else {
            continue;
        };
        let mut updated = app.clone();
        match lookup {
            Ok(resolved) => updated.app_url.clone_from(resolved),
            Err(_) => {
                still_pending.insert(app.app_url.clone());
            }
        }
        updated.app_file = desktop::canonical_browser_desktop_filename(&updated);
        // A list still open may hold this name for the entry that just left it.
        if transaction
            .renamed_launchers
            .contains_key(&updated.app_file)
        {
            still_pending.insert(app.app_url);
            continue;
        }
        if (updated.app_file == app.app_file && updated.app_url == app.app_url)
            || launcher_taken(transaction, &app, &updated)
        {
            continue;
        }
        match replace_entry(transaction, &app, updated) {
            Ok(()) => count += 1,
            Err(error) if error.is::<ProfileInUse>() => {
                log::warn!("Renamed at a later start: {error:#}");
                still_pending.insert(app.app_url);
            }
            Err(error) => return Err(error),
        }
    }
    Ok((count, still_pending))
}

fn launcher_taken(transaction: &RegistryTransaction, app: &WebApp, updated: &WebApp) -> bool {
    let taken = updated.app_file != app.app_file
        && (transaction
            .collection
            .webapps
            .iter()
            .any(|other| other.app_file == updated.app_file)
            || config::applications_dir().join(&updated.app_file).exists());
    if taken {
        log::warn!(
            "Keeping {} as is: {} is already taken",
            app.app_file,
            updated.app_file
        );
    }
    taken
}

/// Publishes `updated` in place of `app`: its launcher, its Default profile and its
/// registry entry. Refuses with [`ProfileInUse`] before it changes anything.
fn replace_entry(
    transaction: &mut RegistryTransaction,
    app: &WebApp,
    updated: WebApp,
) -> Result<()> {
    let renamed = app.app_file != updated.app_file && !app.app_file.is_empty();
    if renamed {
        keep_default_profile(transaction, app, &updated)
            .with_context(|| format!("Keep the profile of {}", app.app_file))?;
    }
    transaction.write(
        &config::applications_dir().join(&updated.app_file),
        desktop::generate_desktop_entry(&updated).as_bytes(),
    )?;
    if renamed {
        transaction.remove(&config::applications_dir().join(&app.app_file))?;
        transaction
            .renamed_launchers
            .insert(app.app_file.clone(), updated.app_file.clone());
    }
    transaction.collection.remove_by_file(&app.app_file);
    transaction.collection.add(updated);
    Ok(())
}

fn migrate_once(marker_name: &str, mode: Option<AppMode>, icons: bool) -> usize {
    let result = (|| -> Result<usize> {
        let mut transaction = RegistryTransaction::begin()?;
        let marker = config::data_dir().join(marker_name);
        if marker.exists() {
            return Ok(0);
        }
        let snapshot = transaction.collection.webapps.clone();
        let mut count = 0;
        for app in &snapshot {
            if mode.is_some_and(|mode| app.app_mode != mode) {
                continue;
            }
            let mut updated = app.clone();
            if updated.desktop_file_name().is_none() {
                updated.app_file = desktop::viewer_desktop_filename(&updated.app_url);
            }
            if launcher_taken(&transaction, app, &updated) {
                continue;
            }
            if icons && let Some(destination) = desktop::icon_destination(&updated) {
                let bytes = fs::read(&updated.app_icon)?;
                transaction.write(&destination, &bytes)?;
                updated.app_icon = destination.to_string_lossy().into_owned();
                updated.app_icon_url = updated.app_icon.clone();
            }
            if mode == Some(AppMode::App) {
                migrate_viewer_storage(&updated, &snapshot, &mut transaction)?;
            }
            replace_entry(&mut transaction, app, updated)?;
            count += 1;
        }
        transaction.write(&marker, b"")?;
        transaction.commit()?;
        desktop::refresh_desktop_database();
        Ok(count)
    })();
    count_or_log(marker_name, result)
}

fn count_or_log(marker_name: &str, result: Result<usize>) -> usize {
    match result {
        Ok(count) => count,
        Err(error) => {
            log::warn!("Migration {marker_name}: {error:#}");
            0
        }
    }
}

fn migrate_viewer_storage(
    app: &WebApp,
    apps: &[WebApp],
    transaction: &mut RegistryTransaction,
) -> anyhow::Result<()> {
    let old_id = desktop::legacy_host_desktop_file_id(&app.app_url);
    let new_id = desktop::viewer_app_id(app);
    if old_id == new_id
        || super::crud::PROGRAM_ENTRIES.contains(&old_id.as_str())
        || apps
            .iter()
            .filter(|other| {
                other.app_mode == AppMode::App
                    && desktop::legacy_host_desktop_file_id(&other.app_url) == old_id
            })
            .count()
            > 1
    {
        return Ok(());
    }
    transaction.rename_unclaimed(
        &config::config_dir().join(format!("{old_id}.json")),
        &config::config_dir().join(format!("{new_id}.json")),
    )?;
    transaction.rename_unclaimed(
        &config::data_dir().join(&old_id),
        &config::data_dir().join(&new_id),
    )?;
    transaction.rename_unclaimed(
        &config::cache_dir().join(&old_id),
        &config::cache_dir().join(&new_id),
    )
}

fn collect_legacy_webapps(entries: fs::ReadDir) -> Vec<WebApp> {
    let mut webapps = Vec::new();

    for entry in entries.flatten() {
        let filename = entry.file_name().to_string_lossy().to_string();
        if !filename.ends_with(".desktop") {
            continue;
        }

        let content = match fs::read_to_string(entry.path()) {
            Ok(content) => content,
            Err(_) => continue,
        };

        if !is_legacy_big_webapps_entry(&content) {
            continue;
        }

        if let Some(app) = parse::parse_legacy_desktop(&filename, &content) {
            webapps.push(app);
        }
    }

    webapps
}

fn is_legacy_big_webapps_entry(content: &str) -> bool {
    content.contains("big-webapps-exec") || content.contains("big-webapps-viewer")
}

fn persist_migrated_webapps(webapps: Vec<WebApp>) -> usize {
    let count = webapps.len();
    if count == 0 {
        return 0;
    }

    let collection = WebAppCollection { webapps };
    if let Err(error) = save_webapps(&collection) {
        log::error!("Save migrated webapps: {error}");
        return 0;
    }

    log::info!("Migrated {count} legacy webapps");
    count
}
