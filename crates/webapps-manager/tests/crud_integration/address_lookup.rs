//! The filename migration against a local site that stays silent or fails at first.

use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use webapps_manager::service;

fn save(apps: Vec<WebApp>) {
    service::save_webapps(&WebAppCollection { webapps: apps }).expect("save collection");
}

fn requested_path(stream: &mut TcpStream) -> String {
    let mut request = [0; 2048];
    let length = stream.read(&mut request).expect("read request");
    let request = String::from_utf8_lossy(&request[..length]);
    request
        .split_whitespace()
        .nth(1)
        .expect("request path")
        .to_owned()
}

fn answer(stream: &mut TcpStream, head: &str) {
    write!(
        stream,
        "HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .expect("answer request");
}

/// The host of a site that redirects `/chat` to its Portuguese page.
fn answering_site() -> String {
    let site = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let host = site.local_addr().expect("local address");
    std::thread::spawn(move || {
        for mut stream in site.incoming().flatten() {
            match requested_path(&mut stream).as_str() {
                "/chat" => answer(&mut stream, "302 Found\r\nLocation: /chat/pt/"),
                _ => answer(&mut stream, "200 OK"),
            }
        }
    });
    host.to_string()
}

/// Renames the launcher of one entry to that of its redirect, and returns the entry as
/// a list or dialog loaded before the rename still holds it.
fn entry_loaded_before_rename() -> WebApp {
    let host = answering_site();
    let mut app = make_browser_app("Chat", &format!("http://{host}/chat"));
    app.app_file = "chat.desktop".into();
    app.app_profile = "Work".into();
    save(vec![app]);
    let loaded = service::load_webapps().webapps.remove(0);
    assert_eq!(service::migrate_browser_desktop_filenames(), 1);
    loaded
}

fn launchers() -> Vec<String> {
    fs::read_dir(config::applications_dir())
        .expect("applications folder")
        .map(|entry| {
            let name = entry.expect("launcher").file_name();
            name.into_string().expect("UTF-8 launcher name")
        })
        .filter(|name| name.ends_with(".desktop"))
        .collect()
}

/// Guards: concurrency: an edit or browser change begun before the background rename is
/// saved, under the launcher the rename gave.
#[test]
#[serial]
fn edit_begun_before_rename_saved() {
    let edits: [fn(&mut WebApp); 2] = [
        |app| app.app_name = "Edited".into(),
        |app| {
            app.app_name = "Edited".into();
            app.browser = BrowserId::VIEWER.into();
            app.app_mode = AppMode::App;
        },
    ];
    for edit in edits {
        let _sandbox = XdgSandbox::new();
        let mut loaded = entry_loaded_before_rename();
        let renamed = service::load_webapps().webapps.remove(0);
        assert_ne!(renamed.app_file, loaded.app_file);

        edit(&mut loaded);
        service::update_webapp(&loaded).expect("save the edit");

        let saved = service::load_webapps().webapps;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].app_name, "Edited");
        assert_eq!(saved[0].app_mode, loaded.app_mode);
        assert_eq!(saved[0].app_file, renamed.app_file);
        assert_eq!(launchers(), [renamed.app_file]);
    }
}

/// Guards: concurrency: an address typed before the background rename names the launcher,
/// also when that is the name the rename replaced.
#[test]
#[serial]
fn address_edit_after_rename_names_launcher() {
    let _sandbox = XdgSandbox::new();
    let mut app = make_browser_app("Chat", &format!("http://{}/chat", answering_site()));
    let canonical = "brave-127.0.0.1__chat-Default.desktop";
    app.app_file = canonical.into();
    save(vec![app.clone()]);
    assert_eq!(service::migrate_browser_desktop_filenames(), 1);

    app.app_url.push_str("?room=1");
    service::update_webapp(&app).expect("save the edit");

    assert_eq!(service::load_webapps().webapps[0].app_file, canonical);
    assert_eq!(launchers(), [canonical]);
}

/// Guards: concurrency: a list loaded before the background rename still removes.
#[test]
#[serial]
fn entry_loaded_before_rename_removed() {
    let _sandbox = XdgSandbox::new();
    let loaded = entry_loaded_before_rename();
    assert!(
        !service::profile_shared(&loaded),
        "its own renamed entry counted as another user of the profile"
    );

    service::delete_webapp(&loaded, false).expect("remove");

    assert!(service::load_webapps().webapps.is_empty());
    assert_eq!(launchers(), Vec::<String>::new());
}

/// Guards: persisted data: a launcher name freed by the rename goes to no other entry,
/// which a list loaded before would remove in place of its own.
#[test]
#[serial]
fn freed_launcher_name_stays_free() {
    let _sandbox = XdgSandbox::new();
    let mut moved = make_browser_app("Moved", &format!("http://{}/chat", answering_site()));
    moved.app_file = "brave-127.0.0.1__chat-Default.desktop".into();
    // A closed local port: the entry is named by its address, which is the freed name.
    let mut other = make_browser_app("Other", "http://127.0.0.1:9/chat");
    other.app_file = "other.desktop".into();
    save(vec![moved.clone(), other]);
    assert_eq!(service::migrate_browser_desktop_filenames(), 1);

    service::delete_webapp(&moved, false).expect("remove");

    let left = service::load_webapps().webapps;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].app_name, "Other");
}

/// Guards: concurrency: the registry stays free for other writers during a lookup, and
/// the lookup's result does not undo what they saved.
#[test]
#[serial]
fn registry_free_during_silent_lookup() {
    let _sandbox = XdgSandbox::new();
    let site = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let host = site.local_addr().expect("local address");
    let mut edited = make_browser_app("Edited", &format!("http://{host}/before"));
    edited.app_file = "edited.desktop".into();
    save(vec![edited]);

    let migration = std::thread::spawn(service::migrate_browser_desktop_filenames);
    let (mut silent, _) = site.accept().expect("lookup connects");
    service::create_webapp(&make_app("New", "https://example.com/new")).expect("create");
    assert!(
        !migration.is_finished(),
        "create waited for the silent lookup"
    );

    let mut apps = service::load_webapps().webapps;
    let entry = apps
        .iter_mut()
        .find(|app| app.app_name == "Edited")
        .expect("edited entry");
    entry.app_url = format!("http://{host}/after");
    save(apps.clone());
    requested_path(&mut silent);
    answer(&mut silent, "200 OK");

    assert_eq!(migration.join().expect("migration"), 0);
    let saved: Vec<_> = service::load_webapps()
        .webapps
        .into_iter()
        .map(|app| (app.app_url, app.app_file))
        .collect();
    let expected: Vec<_> = apps
        .into_iter()
        .map(|app| (app.app_url, app.app_file))
        .collect();
    assert_eq!(saved, expected);
}

/// Guards: recovery: only the address that got no answer is asked again, until it is
/// answered.
#[test]
#[serial]
fn failed_lookup_retried_next_start() {
    let _sandbox = XdgSandbox::new();
    let site = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let host = site.local_addr().expect("local address");
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let served = Arc::clone(&requests);
    let site_answers = Arc::new(AtomicBool::new(false));
    let answers = Arc::clone(&site_answers);
    std::thread::spawn(move || {
        for mut stream in site.incoming().flatten() {
            let path = requested_path(&mut stream);
            served.lock().expect("request log").push(path.clone());
            match path.as_str() {
                "/late" if !answers.load(Ordering::Relaxed) => {}
                "/late" => answer(&mut stream, "302 Found\r\nLocation: /late/pt/"),
                _ => answer(&mut stream, "200 OK"),
            }
        }
    });
    let mut ready = make_browser_app("Ready", &format!("http://{host}/ready"));
    ready.app_file = "ready.desktop".into();
    let mut late = make_browser_app("Late", &format!("http://{host}/late"));
    late.app_file = "late.desktop".into();
    save(vec![ready, late]);
    // One start of the manager: the entries it changed and the addresses it asked for.
    let start = || {
        requests.lock().expect("request log").clear();
        let changed = service::migrate_browser_desktop_filenames();
        let mut asked = requests.lock().expect("request log").clone();
        asked.sort();
        (changed, asked)
    };
    let paths = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect();
    let late_url = || {
        service::load_webapps()
            .webapps
            .into_iter()
            .find(|app| app.app_name == "Late")
            .expect("late entry")
            .app_url
    };

    assert_eq!(start(), (2, paths(&["/late", "/ready"])));
    assert!(service::browser_desktop_filenames_pending());
    assert_eq!(start(), (0, paths(&["/late"])));
    assert_eq!(late_url(), format!("http://{host}/late"));

    site_answers.store(true, Ordering::Relaxed);
    assert_eq!(start(), (1, paths(&["/late", "/late/pt/"])));
    assert_eq!(late_url(), format!("http://{host}/late/pt/"));
    assert_eq!(start(), (0, paths(&[])));
    assert!(!service::browser_desktop_filenames_pending());
}

/// Guards: persisted data: an entry whose browser has its profile open stays whole until
/// a later start, and the others are renamed.
#[test]
#[serial]
fn open_profile_delays_only_its_entry() {
    let _sandbox = XdgSandbox::new();
    let host = answering_site();
    let mut open = make_browser_app("Open", &format!("http://{host}/open"));
    open.app_file = "open.desktop".into();
    let mut closed = make_browser_app("Closed", &format!("http://{host}/closed"));
    closed.app_file = "closed.desktop".into();
    save(vec![open, closed]);
    fs::create_dir_all(config::applications_dir()).expect("applications folder");
    let launcher = config::applications_dir().join("open.desktop");
    fs::write(&launcher, b"launcher").expect("launcher");
    let profiles = config::profiles_dir().join("brave");
    fs::create_dir_all(profiles.join("open")).expect("profile");
    std::os::unix::fs::symlink("host-2", profiles.join("open/SingletonLock")).expect("lock");
    let cookies = fs::File::create(profiles.join("open/Cookies")).expect("cookies");
    let saved_file = |name: &str| {
        let apps = service::load_webapps().webapps;
        let app = apps.into_iter().find(|app| app.app_name == name);
        app.expect("saved entry").app_file
    };

    assert_eq!(service::migrate_browser_desktop_filenames(), 1);
    assert_ne!(saved_file("Closed"), "closed.desktop");
    assert_eq!(saved_file("Open"), "open.desktop");
    assert_eq!(fs::read(&launcher).expect("launcher kept"), b"launcher");
    assert_eq!(launchers().len(), 2);
    assert!(service::browser_desktop_filenames_pending());

    drop(cookies);
    assert_eq!(service::migrate_browser_desktop_filenames(), 1);
    let renamed = saved_file("Open");
    assert_ne!(renamed, "open.desktop");
    assert!(!launcher.exists());
    let profile = profiles.join(renamed.trim_end_matches(".desktop"));
    assert!(profile.join("Cookies").exists());
    assert!(!service::browser_desktop_filenames_pending());
}
