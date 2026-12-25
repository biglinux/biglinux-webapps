//! Migration of legacy shell-based webapps into the current `WebApp` model:
//! parses the old shell wrappers and converts entries on import.

mod parse;
mod shell;

use std::collections::{BTreeMap, BTreeSet};
use std::{fs, io, thread};

use anyhow::{Context as _, Result, anyhow};

use webapps_core::config;
use webapps_core::desktop;
use webapps_core::models::{AppMode, WebApp, WebAppCollection};
use webapps_core::storage::replace_state;

use super::browser_url::resolve_browser_url;
use super::crud::{ProfileInUse, default_profile_dir, default_profile_move};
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
/// rename to the canonical scheme has reached every entry.
const BROWSER_FILENAME_MIGRATION_MARKER: &str = ".desktop-filename-chromium-v3";

/// The answers the next start applies: a JSON object from each address asked to the one
/// it redirects to. An entry already handled keeps its saved address answered by itself,
/// so an old answer never moves an address set back later.
const BROWSER_ADDRESS_ANSWERS: &str = ".desktop-filename-chromium-v3.pending";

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
/// Applies the answers [`look_up_browser_addresses`] saved, without the network. It runs
/// before the list loads, since rows and dialogs find their entry by its launcher.
pub fn migrate_browser_desktop_filenames() -> usize {
    count_or_log(BROWSER_FILENAME_MIGRATION_MARKER, apply_answers())
}

/// Ask where the Browser-mode addresses redirect and save the answers for
/// [`migrate_browser_desktop_filenames`]. An address that gets no answer is asked again
/// at the next start.
pub fn look_up_browser_addresses() {
    if let Err(error) = ask_addresses() {
        log::warn!("Look up the webapp addresses: {error:#}");
    }
}

pub fn persist_existing_icons() -> usize {
    migrate_once(ICON_PERSIST_MIGRATION_MARKER, None, true)
}

fn regenerate_desktops_once(mode: AppMode, marker: &str) -> usize {
    migrate_once(marker, Some(mode), false)
}

fn apply_answers() -> Result<usize> {
    let marker = config::data_dir().join(BROWSER_FILENAME_MIGRATION_MARKER);
    if marker.exists() {
        return Ok(0);
    }
    let mut transaction = RegistryTransaction::begin()?;
    let answers = read_answers()?;
    let mut kept_answers = BTreeMap::new();
    let mut count = 0;
    let mut finished = true;
    for app in transaction.collection.webapps.clone() {
        if app.app_mode != AppMode::Browser {
            continue;
        }
        let Some(answer) = answers.get(&app.app_url) else {
            finished = false;
            continue;
        };
        let mut updated = app.clone();
        updated.app_url.clone_from(answer);
        updated.app_file = desktop::canonical_browser_desktop_filename(&updated);
        if (updated.app_file == app.app_file && updated.app_url == app.app_url)
            || launcher_taken(&transaction, &app, &updated)
        {
            kept_answers.insert(app.app_url, answer.clone());
            continue;
        }
        let saved_url = updated.app_url.clone();
        match replace_entry(&mut transaction, &app, updated) {
            Ok(()) => {
                // The next entry can take the launcher and profile name this one left.
                transaction.commit()?;
                count += 1;
                kept_answers.entry(saved_url.clone()).or_insert(saved_url);
            }
            Err(error) if error.is::<ProfileInUse>() => {
                log::warn!("Renamed at a later start: {error:#}");
                finished = false;
                kept_answers.insert(app.app_url, answer.clone());
            }
            Err(error) => return Err(error),
        }
    }
    if count > 0 {
        desktop::refresh_desktop_database();
    }
    // Only after the registry: a start interrupted before this applies the answers again.
    if finished {
        replace_state(&marker, b"")?;
        match fs::remove_file(config::data_dir().join(BROWSER_ADDRESS_ANSWERS)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error).context("Remove the applied address answers");
            }
            _ => {}
        }
    } else if kept_answers != answers {
        save_answers(&kept_answers)?;
    }
    Ok(count)
}

fn ask_addresses() -> Result<()> {
    if config::data_dir()
        .join(BROWSER_FILENAME_MIGRATION_MARKER)
        .exists()
    {
        return Ok(());
    }
    let mut answers = read_answers()?;
    let unanswered: BTreeSet<String> = try_load_webapps()?
        .webapps
        .into_iter()
        .filter(|app| app.app_mode == AppMode::Browser && !answers.contains_key(&app.app_url))
        .map(|app| app.app_url)
        .collect();
    let unanswered: Vec<String> = unanswered.into_iter().collect();
    for batch in unanswered.chunks(PARALLEL_LOOKUPS) {
        let answered = look_up(batch);
        if !answered.is_empty() {
            answers.extend(answered);
            save_answers(&answers)?;
        }
    }
    Ok(())
}

fn save_answers(answers: &BTreeMap<String, String>) -> Result<()> {
    replace_state(
        &config::data_dir().join(BROWSER_ADDRESS_ANSWERS),
        &serde_json::to_vec(answers)?,
    )
}

/// A file cut short by a power loss counts as no answers, so the next lookup replaces it.
fn read_answers() -> Result<BTreeMap<String, String>> {
    let bytes = match fs::read(config::data_dir().join(BROWSER_ADDRESS_ANSWERS)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error).context("Read the saved address answers"),
    };
    Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        log::warn!("Ask every address again, the saved answers do not parse: {error}");
        BTreeMap::new()
    }))
}

/// Each address that got an answer, with the address it redirects to.
fn look_up(addresses: &[String]) -> Vec<(String, String)> {
    thread::scope(|scope| {
        let running: Vec<_> = addresses
            .iter()
            .map(|url| (url, scope.spawn(move || resolve_browser_url(url))))
            .collect();
        let mut answered = Vec::with_capacity(running.len());
        for (url, lookup) in running {
            match lookup
                .join()
                .unwrap_or_else(|_| Err(anyhow!("the lookup panicked")))
            {
                Ok(resolved) => answered.push((url.clone(), resolved)),
                Err(error) => {
                    log::warn!("No answer from {url}, asked again at the next start: {error:#}");
                }
            }
        }
        answered
    })
}

/// Whether another entry, a foreign file or a profile left behind has the launcher name of
/// `updated`. The very launcher `updated` gets is what a start interrupted before the
/// registry was saved left.
fn launcher_taken(transaction: &RegistryTransaction, app: &WebApp, updated: &WebApp) -> bool {
    let launcher = config::applications_dir().join(&updated.app_file);
    let published = fs::read(&launcher)
        .is_ok_and(|bytes| bytes == desktop::generate_desktop_entry(updated).as_bytes());
    let named_profile = updated.app_mode == AppMode::Browser && !updated.has_custom_profile();
    let taken = updated.app_file != app.app_file
        && (transaction
            .collection
            .webapps
            .iter()
            .any(|other| other.app_file == updated.app_file)
            || (!published
                && (launcher.exists()
                    || (named_profile && default_profile_dir(updated).exists()))));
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
    let profile_move = if renamed {
        default_profile_move(app, &updated)
            .with_context(|| format!("Keep the profile of {}", app.app_file))?
    } else {
        None
    };
    transaction.write(
        &config::applications_dir().join(&updated.app_file),
        desktop::generate_desktop_entry(&updated).as_bytes(),
    )?;
    if renamed {
        transaction.remove(&config::applications_dir().join(&app.app_file))?;
    }
    if let Some((profile, destination)) = profile_move {
        transaction.rename_unclaimed(&profile, &destination)?;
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
