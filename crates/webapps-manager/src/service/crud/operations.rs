use super::super::{browser_url::resolve_browser_url, transaction::RegistryTransaction};
use super::{
    cleanup::{cleanup_deleted_app, cleanup_unused_icon},
    validation::validate_webapp,
};
use anyhow::{Context, Result, bail};
use std::{
    fs,
    path::{Path, PathBuf},
};
use webapps_core::{
    desktop,
    models::{AppMode, WebApp},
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
        if let Some((profile, destination)) = default_profile_move(&previous, &app)? {
            transaction.rename_unclaimed(&profile, &destination)?;
        }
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
        match resolve_browser_url(&app.app_url) {
            Ok(resolved) => app.app_url = resolved,
            Err(error) => log::warn!("Keep {} as typed: {error:#}", app.app_url),
        }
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
/// along; a different browser cannot read it and starts fresh. Returns the folder to
/// move and its destination, and refuses with [`ProfileInUse`] while a browser has it open.
pub(in crate::service) fn default_profile_move(
    previous: &WebApp,
    app: &WebApp,
) -> Result<Option<(PathBuf, PathBuf)>> {
    if app.app_mode != AppMode::Browser
        || previous.app_mode != AppMode::Browser
        || app.browser != previous.browser
        || app.has_custom_profile()
        || previous.has_custom_profile()
    {
        return Ok(None);
    }
    let profile = default_profile_dir(previous);
    let destination = default_profile_dir(app);
    if !destination.exists() && profile_open(&profile) {
        return Err(ProfileInUse.into());
    }
    Ok(Some((profile, destination)))
}

/// Where the Default or Browser profile of `app` lives.
pub(in crate::service) fn default_profile_dir(app: &WebApp) -> PathBuf {
    webapps_core::config::profiles_dir()
        .join(app.browser_id().as_str())
        .join(app.app_file.trim_end_matches(".desktop"))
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
