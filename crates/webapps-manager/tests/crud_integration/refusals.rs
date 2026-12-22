//! Refusals on imported archives and on registry entries that name paths outside
//! their directories. Each test asserts the refusal and that nothing outside was
//! read, written or removed.

use super::*;
use std::process::Command;

fn write_registry(apps: &[WebApp]) {
    let registry = config::data_dir().join("webapps.json");
    fs::create_dir_all(config::data_dir()).expect("create data dir");
    fs::write(registry, serde_json::to_vec(apps).expect("encode registry"))
        .expect("write registry");
}

/// Zips `webapps.json` and one icon with 7z, then renames the icon entry to
/// `icon_entry`, which may hold a name no file system path can.
fn archive(apps: &serde_json::Value, icon_entry: &str, icon: &[u8]) -> std::path::PathBuf {
    let stage = config::cache_dir().join("archive-stage");
    fs::create_dir_all(stage.join("icons")).expect("create stage");
    fs::write(stage.join("webapps.json"), apps.to_string()).expect("write manifest");
    fs::write(stage.join("icons/icon.png"), icon).expect("write icon");
    let zip = config::cache_dir().join("import.zip");
    let zip_arg = zip.to_str().expect("UTF-8 temp path");
    let run = |args: &[&str]| {
        let status = Command::new("7z")
            .args(args)
            .current_dir(&stage)
            .output()
            .expect("7z is required by the import tests")
            .status;
        assert!(status.success(), "7z {args:?}");
    };
    run(&["a", "-tzip", "-bd", "-y", zip_arg, "webapps.json", "icons"]);
    if icon_entry != "icons/icon.png" {
        run(&["rn", "-bd", zip_arg, "icons/icon.png", icon_entry]);
    }
    zip
}

fn imported_app(icon: &str) -> serde_json::Value {
    serde_json::json!([{
        "app_name": "Imported", "app_url": "https://example.com/imported",
        "browser": BrowserId::VIEWER, "app_mode": "app", "app_icon": icon
    }])
}

#[test]
#[serial]
fn import_traversal_entry_refused() {
    let _sandbox = XdgSandbox::new();
    let zip = archive(
        &imported_app("icons/icon.png"),
        "icons/../../evil.png",
        b"x",
    );
    assert!(webapps_manager::service::import_webapps(&zip).is_err());
    assert!(!config::cache_dir().join("evil.png").exists());
    assert!(
        !config::cache_dir()
            .parent()
            .unwrap()
            .join("evil.png")
            .exists()
    );
    assert!(webapps_manager::service::load_webapps().webapps.is_empty());
}

#[test]
#[serial]
fn import_host_icon_path_refused() {
    let _sandbox = XdgSandbox::new();
    let secret = config::data_dir().join("secret.png");
    fs::create_dir_all(config::data_dir()).unwrap();
    fs::write(&secret, b"private").unwrap();
    let zip = archive(
        &imported_app(secret.to_str().unwrap()),
        "icons/icon.png",
        b"x",
    );
    assert!(webapps_manager::service::import_webapps(&zip).is_err());
    assert!(webapps_manager::service::load_webapps().webapps.is_empty());
}

#[test]
#[serial]
fn import_size_and_count_caps() {
    let _sandbox = XdgSandbox::new();
    let oversized = vec![0_u8; 50 * 1024 * 1024 + 1];
    let zip = archive(
        &imported_app("icons/icon.png"),
        "icons/icon.png",
        &oversized,
    );
    assert!(webapps_manager::service::import_webapps(&zip).is_err());

    let many = serde_json::Value::Array(
        (0..1001)
            .map(|index| serde_json::json!({"app_name": format!("App{index}"), "app_url": "https://example.com/"}))
            .collect(),
    );
    let zip = archive(&many, "icons/icon.png", b"x");
    assert!(webapps_manager::service::import_webapps(&zip).is_err());
    assert!(webapps_manager::service::load_webapps().webapps.is_empty());
}

#[test]
#[serial]
fn registry_paths_outside_directories_survive_delete() {
    let _sandbox = XdgSandbox::new();
    let outside_launcher = config::applications_dir().join("../victim.desktop");
    let outside_icon = config::data_dir().join("victim.png");
    let victim_profile = config::profiles_dir().join("victim");
    fs::create_dir_all(config::applications_dir()).unwrap();
    fs::create_dir_all(config::data_dir()).unwrap();
    fs::create_dir_all(&victim_profile).unwrap();
    fs::write(&outside_launcher, b"keep").unwrap();
    fs::write(&outside_icon, b"keep").unwrap();

    let mut nested_file = make_browser_app("NestedFile", "https://example.com/a");
    nested_file.app_file = "../victim.desktop".into();
    let mut nested_profile = make_browser_app("NestedProfile", "https://example.com/b");
    nested_profile.app_file = "nested-profile.desktop".into();
    nested_profile.app_profile = "../victim".into();
    let mut foreign_icon = make_app("ForeignIcon", "https://example.com/c");
    foreign_icon.app_icon = outside_icon.to_string_lossy().into_owned();
    write_registry(&[
        nested_file.clone(),
        nested_profile.clone(),
        foreign_icon.clone(),
    ]);

    assert!(webapps_manager::service::delete_webapp(&nested_file, false).is_err());
    assert!(webapps_manager::service::delete_webapp(&nested_profile, true).is_err());
    webapps_manager::service::delete_webapp(&foreign_icon, false).unwrap();

    assert!(outside_launcher.is_file());
    assert!(outside_icon.is_file());
    assert!(victim_profile.is_dir());
}

#[test]
#[serial]
fn migration_skips_only_colliding_launcher() {
    let _sandbox = XdgSandbox::new();
    // A closed local port: the redirect lookup fails fast and keeps the URL.
    let url = "http://127.0.0.1:9/app";
    let mut first = make_browser_app("First", url);
    first.app_file = "a-BigWebApp1.desktop".into();
    let mut second = make_browser_app("Second", url);
    second.app_file = "a-BigWebApp2.desktop".into();
    let mut other = make_browser_app("Other", "http://127.0.0.1:9/other");
    other.app_file = "b-BigWebApp1.desktop".into();
    write_registry(&[first, second, other]);

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        2
    );
    let files: Vec<String> = webapps_manager::service::load_webapps()
        .webapps
        .into_iter()
        .map(|app| app.app_file)
        .collect();
    assert!(
        files.contains(&"a-BigWebApp2.desktop".to_string()),
        "{files:?}"
    );
    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        0
    );
}

#[test]
#[serial]
fn migration_matches_the_profile_suffix_chromium_reports() {
    let _sandbox = XdgSandbox::new();
    // Chromium synthesizes the Wayland app_id from the profile directory it
    // runs with, so a launcher named after the `Default` sentinel can never
    // match a window launched with `--profile-directory=Browser`.
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_profile = "Browser".into();
    app.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    write_registry(&[app]);

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        1
    );
    let mut webapps = webapps_manager::service::load_webapps().webapps;
    assert_eq!(
        webapps.remove(0).app_file,
        "brave-127.0.0.1__app-Browser.desktop"
    );
}

#[test]
#[serial]
fn migration_moves_profile_around_an_unowned_destination() {
    let _sandbox = XdgSandbox::new();
    // A leftover profile at the destination must not strand the launcher's
    // real profile: it is moved aside and the session follows the launcher.
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_profile = "Browser".into();
    app.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    write_registry(&[app]);
    let browser_dir = config::profiles_dir().join("brave");
    let source = browser_dir.join("brave-127.0.0.1__app-Default");
    let destination = browser_dir.join("brave-127.0.0.1__app-Browser");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("Cookies"), b"session").unwrap();
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("stale"), b"orphan").unwrap();

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        1
    );
    let mut webapps = webapps_manager::service::load_webapps().webapps;
    assert_eq!(
        webapps.remove(0).app_file,
        "brave-127.0.0.1__app-Browser.desktop"
    );
    assert_eq!(fs::read(destination.join("Cookies")).unwrap(), b"session");
    let mut orphans: Vec<_> = fs::read_dir(&browser_dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".orphan"))
        .collect();
    assert_eq!(orphans.len(), 1);
    assert_eq!(
        fs::read(orphans.remove(0).path().join("stale")).unwrap(),
        b"orphan"
    );
}

#[test]
#[serial]
fn migration_keeps_destination_when_source_profile_is_absent() {
    let _sandbox = XdgSandbox::new();
    // Nothing to move: the destination must not be pushed aside.
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_profile = "Browser".into();
    app.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    write_registry(&[app]);
    let browser_dir = config::profiles_dir().join("brave");
    let destination = browser_dir.join("brave-127.0.0.1__app-Browser");
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("stale"), b"orphan").unwrap();

    webapps_manager::service::migrate_browser_desktop_filenames();
    assert_eq!(fs::read(destination.join("stale")).unwrap(), b"orphan");
    let orphans = fs::read_dir(&browser_dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".orphan"))
        .count();
    assert_eq!(orphans, 0);
}

#[test]
#[serial]
fn migration_skips_profile_owned_by_another_webapp() {
    let _sandbox = XdgSandbox::new();
    // A custom profile name can equal another launcher's stem; moving it
    // aside would break the webapp that owns it.
    let mut chat = make_browser_app("Chat", "http://127.0.0.1:9/app");
    chat.app_profile = "Browser".into();
    chat.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    let mut owner = make_browser_app("Owner", "http://127.0.0.1:9/owner");
    owner.app_profile = "brave-127.0.0.1__app-Browser".into();
    owner.app_file = "owner-launcher.desktop".into();
    write_registry(&[chat, owner]);
    let browser_dir = config::profiles_dir().join("brave");
    fs::create_dir_all(browser_dir.join("brave-127.0.0.1__app-Default")).unwrap();
    fs::create_dir_all(browser_dir.join("brave-127.0.0.1__app-Browser")).unwrap();
    fs::write(
        browser_dir.join("brave-127.0.0.1__app-Browser/Cookies"),
        b"owner",
    )
    .unwrap();

    webapps_manager::service::migrate_browser_desktop_filenames();
    let webapps = webapps_manager::service::load_webapps().webapps;
    let chat = webapps.iter().find(|app| app.app_name == "Chat").unwrap();
    assert_eq!(chat.app_file, "brave-127.0.0.1__app-Default.desktop");
    assert_eq!(
        fs::read(browser_dir.join("brave-127.0.0.1__app-Browser/Cookies")).unwrap(),
        b"owner"
    );
}

#[test]
#[serial]
fn migration_avoids_a_dangling_orphan_symlink() {
    let _sandbox = XdgSandbox::new();
    // exists() follows symlinks, so a dangling one must still count as taken.
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_profile = "Browser".into();
    app.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    write_registry(&[app]);
    let browser_dir = config::profiles_dir().join("brave");
    let source = browser_dir.join("brave-127.0.0.1__app-Default");
    let destination = browser_dir.join("brave-127.0.0.1__app-Browser");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("Cookies"), b"session").unwrap();
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("stale"), b"orphan").unwrap();
    let dangling = browser_dir.join("brave-127.0.0.1__app-Browser.orphan");
    std::os::unix::fs::symlink("missing-target", &dangling).unwrap();

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        1
    );
    assert!(
        fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(destination.join("Cookies")).unwrap(), b"session");
    assert_eq!(
        fs::read(browser_dir.join("brave-127.0.0.1__app-Browser.orphan-1/stale")).unwrap(),
        b"orphan"
    );
}

#[test]
#[serial]
fn migration_skips_profile_shared_as_source() {
    let _sandbox = XdgSandbox::new();
    // Another webapp can own the source stem as its custom profile; moving it
    // would take that webapp's session away.
    let mut chat = make_browser_app("Chat", "http://127.0.0.1:9/app");
    chat.app_profile = "Browser".into();
    chat.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    let mut owner = make_browser_app("Owner", "http://127.0.0.1:9/owner");
    owner.app_profile = "brave-127.0.0.1__app-Default".into();
    owner.app_file = "owner-launcher.desktop".into();
    write_registry(&[chat, owner]);
    let browser_dir = config::profiles_dir().join("brave");
    let source = browser_dir.join("brave-127.0.0.1__app-Default");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("Cookies"), b"shared").unwrap();

    webapps_manager::service::migrate_browser_desktop_filenames();
    let webapps = webapps_manager::service::load_webapps().webapps;
    let chat = webapps.iter().find(|app| app.app_name == "Chat").unwrap();
    assert_eq!(chat.app_file, "brave-127.0.0.1__app-Default.desktop");
    assert_eq!(fs::read(source.join("Cookies")).unwrap(), b"shared");
}

#[test]
#[serial]
fn migration_avoids_orphan_path_registered_as_profile() {
    let _sandbox = XdgSandbox::new();
    // A registered custom profile owns its path even before the directory
    // exists; archiving into it would hand our data to that webapp.
    let mut chat = make_browser_app("Chat", "http://127.0.0.1:9/app");
    chat.app_profile = "Browser".into();
    chat.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    let mut owner = make_browser_app("Owner", "http://127.0.0.1:9/owner");
    owner.app_profile = "brave-127.0.0.1__app-Browser.orphan".into();
    owner.app_file = "owner-launcher.desktop".into();
    write_registry(&[chat, owner]);
    let browser_dir = config::profiles_dir().join("brave");
    let source = browser_dir.join("brave-127.0.0.1__app-Default");
    let destination = browser_dir.join("brave-127.0.0.1__app-Browser");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("Cookies"), b"session").unwrap();
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("stale"), b"orphan").unwrap();

    webapps_manager::service::migrate_browser_desktop_filenames();
    assert_eq!(fs::read(destination.join("Cookies")).unwrap(), b"session");
    assert!(
        !browser_dir
            .join("brave-127.0.0.1__app-Browser.orphan")
            .exists()
    );
    assert_eq!(
        fs::read(browser_dir.join("brave-127.0.0.1__app-Browser.orphan-1/stale")).unwrap(),
        b"orphan"
    );
}

#[test]
#[serial]
fn migration_replaces_a_dangling_destination_symlink() {
    let _sandbox = XdgSandbox::new();
    // exists() follows symlinks; a dangling one at the destination must be
    // moved aside instead of making the rename fail.
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_profile = "Browser".into();
    app.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    write_registry(&[app]);
    let browser_dir = config::profiles_dir().join("brave");
    let source = browser_dir.join("brave-127.0.0.1__app-Default");
    let destination = browser_dir.join("brave-127.0.0.1__app-Browser");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("Cookies"), b"session").unwrap();
    std::os::unix::fs::symlink("missing-target", &destination).unwrap();

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        1
    );
    assert_eq!(fs::read(destination.join("Cookies")).unwrap(), b"session");
    assert!(
        fs::symlink_metadata(browser_dir.join("brave-127.0.0.1__app-Browser.orphan"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
#[serial]
fn migration_keeps_destination_when_source_resolves_to_it() {
    let _sandbox = XdgSandbox::new();
    // Archiving the destination would strand the session behind a
    // self-referential symlink.
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_profile = "Browser".into();
    app.app_file = "brave-127.0.0.1__app-Default.desktop".into();
    write_registry(&[app]);
    let browser_dir = config::profiles_dir().join("brave");
    let destination = browser_dir.join("brave-127.0.0.1__app-Browser");
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("Cookies"), b"session").unwrap();
    let source = browser_dir.join("brave-127.0.0.1__app-Default");
    std::os::unix::fs::symlink(&destination, &source).unwrap();

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        1
    );
    assert_eq!(fs::read(destination.join("Cookies")).unwrap(), b"session");
    assert!(
        fs::symlink_metadata(&source)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let orphans = fs::read_dir(&browser_dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".orphan"))
        .count();
    assert_eq!(orphans, 0);
}

#[test]
#[serial]
fn migration_renames_webapps_sharing_a_custom_profile() {
    let _sandbox = XdgSandbox::new();
    // Shared custom profiles never move, so they must not block the rename.
    let mut first = make_browser_app("First", "http://127.0.0.1:9/a");
    first.app_profile = "Work".into();
    first.app_file = "first-old.desktop".into();
    let mut second = make_browser_app("Second", "http://127.0.0.1:9/b");
    second.app_profile = "Work".into();
    second.app_file = "second-old.desktop".into();
    write_registry(&[first, second]);

    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        2
    );
    let webapps = webapps_manager::service::load_webapps().webapps;
    let files: Vec<&str> = webapps.iter().map(|app| app.app_file.as_str()).collect();
    assert!(
        files.contains(&"brave-127.0.0.1__a-Work.desktop"),
        "{files:?}"
    );
    assert!(
        files.contains(&"brave-127.0.0.1__b-Work.desktop"),
        "{files:?}"
    );
}

#[test]
#[serial]
fn migration_moves_default_profile_once_closed() {
    let _sandbox = XdgSandbox::new();
    let mut app = make_browser_app("Chat", "http://127.0.0.1:9/app");
    app.app_file = "a-BigWebApp1.desktop".into();
    write_registry(&[app]);
    let old_profile = config::profiles_dir().join("brave/a-BigWebApp1");
    fs::create_dir_all(&old_profile).unwrap();
    fs::write(old_profile.join("Cookies"), b"session").unwrap();
    std::os::unix::fs::symlink("host-2", old_profile.join("SingletonLock")).unwrap();
    let cookies = fs::File::open(old_profile.join("Cookies")).unwrap();

    // With the browser open the migration waits for the next start.
    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        0
    );
    assert_eq!(
        webapps_manager::service::load_webapps().webapps[0].app_file,
        "a-BigWebApp1.desktop"
    );
    drop(cookies);
    assert_eq!(
        webapps_manager::service::migrate_browser_desktop_filenames(),
        1
    );
    let renamed = webapps_manager::service::load_webapps().webapps.remove(0);
    let new_profile = config::profiles_dir()
        .join("brave")
        .join(renamed.app_file.trim_end_matches(".desktop"));
    assert_eq!(fs::read(new_profile.join("Cookies")).unwrap(), b"session");
    assert!(!old_profile.exists());
}
