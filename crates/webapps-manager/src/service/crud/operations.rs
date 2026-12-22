use super::super::{browser_url::resolve_browser_url, transaction::RegistryTransaction};
use super::{
    cleanup::{cleanup_deleted_app, cleanup_unused_icon},
    validation::validate_webapp,
};
use anyhow::{Context, Result, bail};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use webapps_core::{
    desktop,
    models::{AppMode, ProfileKind, WebApp},
};

/// # Errors
/// Fails when the webapp is invalid, its desktop file name is taken, or a write fails;
/// the transaction then rolls back.
pub fn create_webapp(webapp: &WebApp) -> Result<()> {
    let mut app = prepare_webapp(webapp, true)?;
    let mut transaction = RegistryTransaction::begin()?;
    ensure_available(&transaction, &app.app_file, None)?;
    install(&mut transaction, &mut app)?;
    transaction.collection.add(app);
    transaction.commit()?;
    desktop::refresh_desktop_database();
    Ok(())
}

/// # Errors
/// Fails when the webapp is invalid or no longer saved, its new desktop file name is
/// taken, or a write fails; the transaction then rolls back.
pub fn update_webapp(webapp: &WebApp) -> Result<()> {
    let mut app = prepare_webapp(webapp, false)?;
    let mut transaction = RegistryTransaction::begin()?;
    let previous = transaction
        .collection
        .webapps
        .iter()
        .find(|candidate| candidate.app_file == webapp.app_file)
        .cloned()
        .context("Webapp no longer exists; reload the list")?;
    ensure_available(&transaction, &app.app_file, Some(&previous.app_file))?;
    install(&mut transaction, &mut app)?;
    if app.app_file != previous.app_file {
        transaction.remove(&desktop::desktop_file_path(&previous))?;
        keep_default_profile(&mut transaction, &previous, &app)?;
    }
    transaction.collection.remove_by_file(&previous.app_file);
    transaction.collection.add(app);
    transaction.commit()?;
    cleanup_unused_icon(&previous.app_icon, &transaction.collection);
    desktop::refresh_desktop_database();
    Ok(())
}

/// # Errors
/// Fails when the webapp is no longer saved or invalid, or a removal fails; the
/// transaction then rolls back.
pub fn delete_webapp(webapp: &WebApp, delete_profile: bool) -> Result<()> {
    let mut transaction = RegistryTransaction::begin()?;
    let app = transaction
        .collection
        .webapps
        .iter()
        .find(|candidate| candidate.app_file == webapp.app_file)
        .cloned()
        .context("Webapp no longer exists; reload the list")?;
    validate_webapp(&app)?;
    transaction.remove(&desktop::desktop_file_path(&app))?;
    transaction.collection.remove_by_file(&app.app_file);
    transaction.commit()?;
    cleanup_after_commit(&app, delete_profile, &transaction);
    desktop::refresh_desktop_database();
    Ok(())
}

/// # Errors
/// Fails when a saved webapp is invalid or a removal fails; the transaction then rolls
/// back.
pub fn delete_all_webapps() -> Result<()> {
    let mut transaction = RegistryTransaction::begin()?;
    let apps = transaction.collection.webapps.clone();
    for app in &apps {
        validate_webapp(app)?;
        transaction.remove(&desktop::desktop_file_path(app))?;
    }
    transaction.collection.webapps.clear();
    transaction.commit()?;
    for app in &apps {
        cleanup_after_commit(app, false, &transaction);
    }
    desktop::refresh_desktop_database();
    Ok(())
}

fn prepare_webapp(webapp: &WebApp, is_new: bool) -> Result<WebApp> {
    validate_webapp(webapp)?;
    let mut app = webapp.clone();
    app.app_url = app.normalized_url()?.into_string();
    if app.app_mode == AppMode::Browser {
        let unchanged_launch = !is_new
            && crate::service::try_load_webapps()?
                .webapps
                .iter()
                .any(|previous| {
                    previous.app_file == app.app_file
                        && previous.app_url == app.app_url
                        && previous.browser == app.browser
                        && previous.app_profile == app.app_profile
                });
        if unchanged_launch {
            return Ok(app);
        }
        app.app_url = resolve_browser_url(&app.app_url);
        app.app_file = desktop::canonical_browser_desktop_filename(&app);
    } else if is_new || app.app_file.is_empty() {
        app.app_file = desktop::viewer_desktop_filename(&app.app_url);
    }
    validate_webapp(&app)?;
    Ok(app)
}

fn ensure_available(
    transaction: &RegistryTransaction,
    filename: &str,
    previous: Option<&str>,
) -> Result<()> {
    if previous == Some(filename) {
        return Ok(());
    }
    if transaction
        .collection
        .webapps
        .iter()
        .any(|app| app.app_file == filename)
        || webapps_core::config::applications_dir()
            .join(filename)
            .exists()
    {
        bail!("A webapp already uses this launcher; choose a different browser or profile");
    }
    Ok(())
}

pub(super) fn install(transaction: &mut RegistryTransaction, app: &mut WebApp) -> Result<()> {
    if let Some(target) = desktop::icon_destination(app) {
        let bytes = std::fs::read(&app.app_icon).context("Read selected icon")?;
        transaction.write(&target, &bytes)?;
        app.app_icon = target.to_string_lossy().into_owned();
    }
    app.app_icon_url = app.app_icon.clone();
    transaction.write(
        &desktop::desktop_file_path(app),
        desktop::generate_desktop_entry(app).as_bytes(),
    )
}

/// Refusal to move a profile its browser still has open.
#[derive(Debug)]
pub struct ProfileInUse;

impl std::fmt::Display for ProfileInUse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the webapp's browser profile is open")
    }
}

impl std::error::Error for ProfileInUse {}

/// Default and Browser profiles live under the launcher's name (big-webapps-exec
/// keys them by the `.desktop` stem), so a renamed launcher takes its profile
/// along; a different browser cannot read it and starts fresh.
///
/// An unowned directory already sitting at the destination is moved aside
/// (`.orphan`) instead of blocking the move: keeping both copies would leave
/// the renamed launcher reading the stale one and the person logged out.
pub(in crate::service) fn keep_default_profile(
    transaction: &mut RegistryTransaction,
    previous: &WebApp,
    app: &WebApp,
) -> Result<()> {
    if !shares_default_profile(previous, app) {
        return Ok(());
    }
    let browser_dir = webapps_core::config::profiles_dir().join(app.browser_id().as_str());
    let stem = |webapp: &WebApp| webapp.app_file.trim_end_matches(".desktop").to_string();
    let profile = browser_dir.join(stem(previous));
    let destination = browser_dir.join(stem(app));
    let destination_exists = destination.symlink_metadata().is_ok();
    if profile_open(&profile) || (destination_exists && profile_open(&destination)) {
        return Err(ProfileInUse.into());
    }
    if profile_rename_conflict(&transaction.collection.webapps, previous, app) {
        bail!("the browser profile belongs to another webapp");
    }
    // Without a source there is nothing to move: leaving the destination alone
    // keeps the launcher usable, while moving it aside would empty it.
    if destination_exists && profile.exists() {
        // A source that resolves to the destination (a symlinked profile) must
        // not archive it: the source would dangle and the final rename would
        // leave a self-referential link with the session stranded in .orphan.
        let resolves_to_same = fs::canonicalize(&profile)
            .ok()
            .zip(fs::canonicalize(&destination).ok())
            .is_some_and(|(source, destination)| source == destination);
        if resolves_to_same {
            return Ok(());
        }
        let orphan = unused_orphan_path(&destination, &transaction.collection.webapps)?;
        transaction.rename_unclaimed(&destination, &orphan)?;
        log::warn!(
            "Moved unowned profile {} to {}",
            destination.display(),
            orphan.display()
        );
    }
    transaction.rename_unclaimed(&profile, &destination)
}

/// Directory holding `webapp`'s browser data. Mirrors `big-webapps-exec`'s
/// `profile_key`: sentinel profiles are keyed by the launcher stem, custom
/// ones by their shared name.
pub(in crate::service) fn profile_dir(webapp: &WebApp) -> PathBuf {
    let browser_dir = webapps_core::config::profiles_dir().join(webapp.browser_id().as_str());
    match webapp.profile_kind() {
        ProfileKind::Custom(name) => browser_dir.join(name),
        ProfileKind::Default | ProfileKind::Browser => {
            browser_dir.join(webapp.app_file.trim_end_matches(".desktop"))
        }
    }
}

/// Whether `path` is another webapp's browser data directory. Shared custom
/// profiles mean a path can have several owners; `previous` is excluded
/// because its own directory is the source of the rename.
fn profile_owned_elsewhere(webapps: &[WebApp], previous: &WebApp, path: &Path) -> bool {
    webapps
        .iter()
        .any(|other| other.app_file != previous.app_file && profile_dir(other) == path)
}

/// Whether renaming `previous`'s launcher to `app` would move a profile that
/// another webapp keys its data under, as source or destination. Only
/// launcher-keyed profiles move, so shared custom profiles never conflict.
pub(in crate::service) fn profile_rename_conflict(
    webapps: &[WebApp],
    previous: &WebApp,
    app: &WebApp,
) -> bool {
    if !shares_default_profile(previous, app) {
        return false;
    }
    let source = profile_dir(previous);
    let destination = profile_dir(app);
    profile_owned_elsewhere(webapps, previous, &destination)
        || (source.exists() && profile_owned_elsewhere(webapps, previous, &source))
}

/// A sibling of `destination` free for the unowned profile, so nothing is
/// overwritten. A dangling symlink counts as occupied (renaming onto it
/// fails), and so does a registered profile path, whose directory may only
/// appear on its first launch. Only a missing candidate is free: other lookup
/// errors are propagated instead of being mistaken for an empty path.
fn unused_orphan_path(destination: &Path, webapps: &[WebApp]) -> io::Result<PathBuf> {
    let parent = destination.parent().unwrap_or_else(|| Path::new(""));
    let name = destination
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let mut index = 0;
    loop {
        let suffix = if index == 0 {
            ".orphan".to_string()
        } else {
            format!(".orphan-{index}")
        };
        let candidate = parent.join(format!("{name}{suffix}"));
        let registered = webapps
            .iter()
            .any(|webapp| profile_dir(webapp) == candidate);
        let occupied = match candidate.symlink_metadata() {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => registered,
            Err(error) => return Err(error),
        };
        if !occupied {
            return Ok(candidate);
        }
        index += 1;
    }
}

/// Whether both launchers key their profile under the same browser directory,
/// so renaming one to the other also renames its profile.
fn shares_default_profile(previous: &WebApp, app: &WebApp) -> bool {
    app.app_mode == AppMode::Browser
        && previous.app_mode == AppMode::Browser
        && app.browser == previous.browser
        && !app.has_custom_profile()
        && !previous.has_custom_profile()
}

/// A browser moved off its open profile keeps writing to the old path and splits the
/// person's sessions between two folders. Chromium-family browsers keep a
/// `SingletonLock` link and Firefox a `lock` link in an open profile, but a killed
/// browser leaves its link behind and a Flatpak browser writes a PID from its own
/// namespace into it, so the link only says whether to look and an open file decides.
fn profile_open(profile: &Path) -> bool {
    let locked = ["SingletonLock", "lock"]
        .into_iter()
        .any(|name| fs::symlink_metadata(profile.join(name)).is_ok());
    if !locked {
        return false;
    }
    // Descriptors name the resolved path, which differs where the home is a symlink.
    let Ok(profile) = fs::canonicalize(profile) else {
        return true;
    };
    file_open_under(&profile)
}

/// Whether a process holds a file under `dir`; other users' descriptors cannot be
/// read and do not count. Without a readable `/proc` the answer is yes. Inside the
/// Flatpak sandbox `/proc` lists only the sandbox's processes, so a host browser
/// goes unseen there.
fn file_open_under(dir: &Path) -> bool {
    let Ok(processes) = fs::read_dir("/proc") else {
        return true;
    };
    processes.flatten().any(|process| {
        let is_pid = process
            .file_name()
            .to_str()
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        is_pid
            && fs::read_dir(process.path().join("fd"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|fd| fs::read_link(fd.path()).is_ok_and(|target| target.starts_with(dir)))
    })
}

fn cleanup_after_commit(app: &WebApp, delete_profile: bool, transaction: &RegistryTransaction) {
    if let Err(err) = cleanup_deleted_app(app, delete_profile, &transaction.collection) {
        log::warn!("Webapp removed; profile cleanup failed: {err:#}");
    }
}
