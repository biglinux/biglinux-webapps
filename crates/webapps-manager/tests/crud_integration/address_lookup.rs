//! The filename migration: one start looks the addresses up on a local site, the next
//! applies the answers.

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
pub(super) fn answering_site() -> String {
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

const MARKER: &str = ".desktop-filename-chromium-v3";
const ANSWERS: &str = ".desktop-filename-chromium-v3.pending";

fn finished() -> bool {
    config::data_dir().join(MARKER).exists() && !config::data_dir().join(ANSWERS).exists()
}

fn saved(name: &str) -> WebApp {
    let apps = service::load_webapps().webapps;
    let app = apps.into_iter().find(|app| app.app_name == name);
    app.expect("saved entry")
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

/// Guards: concurrency: the registry stays free for other writers during a lookup, and
/// the answer does not undo what they saved.
#[test]
#[serial]
fn entry_edited_during_lookup_left_alone() {
    let _sandbox = XdgSandbox::new();
    let site = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let host = site.local_addr().expect("local address");
    let mut edited = make_browser_app("Edited", &format!("http://{host}/before"));
    edited.app_file = "edited.desktop".into();
    save(vec![edited]);

    let lookup = std::thread::spawn(service::look_up_browser_addresses);
    let (mut silent, _) = site.accept().expect("lookup connects");
    service::create_webapp(&make_app("New", "https://example.com/new")).expect("create");
    assert!(!lookup.is_finished(), "create waited for the silent lookup");

    let mut apps = service::load_webapps().webapps;
    let entry = apps.iter_mut().find(|app| app.app_name == "Edited");
    entry.expect("edited entry").app_url = format!("http://{host}/after");
    save(apps.clone());
    requested_path(&mut silent);
    answer(&mut silent, "302 Found\r\nLocation: /before/pt/");
    let (mut redirected, _) = site.accept().expect("lookup follows");
    requested_path(&mut redirected);
    answer(&mut redirected, "200 OK");
    lookup.join().expect("lookup");

    assert_eq!(service::migrate_browser_desktop_filenames(), 0);
    assert_eq!(service::load_webapps().webapps, apps);
    assert!(!finished());
}

/// Guards: recovery: answers are applied without the network, and only the address that
/// got none is asked again.
#[test]
#[serial]
fn answers_applied_at_next_start() {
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
        let changed = service::migrate_browser_desktop_filenames();
        assert!(requests.lock().expect("request log").is_empty());
        service::look_up_browser_addresses();
        let mut asked = std::mem::take(&mut *requests.lock().expect("request log"));
        asked.sort();
        (changed, asked)
    };
    let paths = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect();

    assert_eq!(start(), (0, paths(&["/late", "/ready"])));
    assert_eq!(saved("Ready").app_file, "ready.desktop");
    assert_eq!(start(), (1, paths(&["/late"])));
    assert_ne!(saved("Ready").app_file, "ready.desktop");
    assert_eq!(saved("Late").app_file, "late.desktop");

    site_answers.store(true, Ordering::Relaxed);
    assert_eq!(start(), (0, paths(&["/late", "/late/pt/"])));
    assert!(!finished());
    assert_eq!(start(), (1, paths(&[])));
    assert_eq!(saved("Late").app_url, format!("http://{host}/late/pt/"));
    assert!(finished());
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
    service::look_up_browser_addresses();

    assert_eq!(service::migrate_browser_desktop_filenames(), 1);
    assert_ne!(saved("Closed").app_file, "closed.desktop");
    assert_eq!(saved("Open").app_file, "open.desktop");
    assert_eq!(fs::read(&launcher).expect("launcher kept"), b"launcher");
    assert_eq!(launchers().len(), 2);
    assert!(!finished());

    drop(cookies);
    assert_eq!(service::migrate_browser_desktop_filenames(), 1);
    let renamed = saved("Open").app_file;
    assert!(!launcher.exists());
    let profile = profiles.join(renamed.trim_end_matches(".desktop"));
    assert!(profile.join("Cookies").exists());
}

/// Guards: recovery: a start killed after it published the new launcher and removed the
/// old one, before or after the profile moved, is completed by the next.
#[test]
#[serial]
fn interrupted_start_completed() {
    for profile_moved in [false, true] {
        let _sandbox = XdgSandbox::new();
        let host = answering_site();
        let mut app = make_browser_app("Chat", &format!("http://{host}/chat"));
        app.app_file = "chat.desktop".into();
        save(vec![app.clone()]);
        service::look_up_browser_addresses();
        app.app_url = format!("http://{host}/chat/pt/");
        app.app_file = "brave-127.0.0.1__chat_pt_-Default.desktop".into();
        fs::create_dir_all(config::applications_dir()).expect("applications folder");
        fs::write(
            config::applications_dir().join(&app.app_file),
            webapps_core::desktop::generate_desktop_entry(&app),
        )
        .expect("published launcher");
        let profiles = config::profiles_dir().join("brave");
        let new_profile = profiles.join("brave-127.0.0.1__chat_pt_-Default");
        let profile = if profile_moved {
            new_profile.clone()
        } else {
            profiles.join("chat")
        };
        fs::create_dir_all(&profile).expect("profile");
        fs::write(profile.join("Cookies"), b"session").expect("cookies");

        assert_eq!(service::migrate_browser_desktop_filenames(), 1);

        assert_eq!(saved("Chat"), app);
        assert_eq!(launchers(), [app.app_file]);
        let cookies = fs::read(new_profile.join("Cookies")).expect("cookies kept");
        assert_eq!(cookies, b"session");
        assert!(finished());
    }
}

/// Guards: recovery: a launcher name one entry leaves can go to the next in the same
/// start, whose profile a later start must not take for the first one's.
#[test]
#[serial]
fn killed_start_keeps_profile_owner() {
    let _sandbox = XdgSandbox::new();
    let host = answering_site();
    let freed = "brave-127.0.0.1__chat-Default";
    let mut first = make_browser_app("First", &format!("http://{host}/chat"));
    first.app_file = format!("{freed}.desktop");
    let mut second = make_browser_app("Second", &format!("http://{host}/chat?room=1"));
    second.app_file = "second.desktop".into();
    save(vec![first, second]);
    service::look_up_browser_addresses();
    let answers = fs::read(config::data_dir().join(ANSWERS)).expect("answers");
    let profiles = config::profiles_dir().join("brave");
    fs::create_dir_all(profiles.join("second")).expect("profile");
    fs::write(profiles.join("second/Cookies"), b"session").expect("cookies");
    // The start stops where it reads the second launcher, a pipe, until it is written.
    fs::create_dir_all(config::applications_dir()).expect("applications folder");
    let pipe = config::applications_dir().join("second.desktop");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("run mkfifo").success());
    let start = std::thread::spawn(service::migrate_browser_desktop_filenames);
    let writer = fs::OpenOptions::new().write(true).open(&pipe);
    let registry = config::data_dir().join("webapps.json");
    let registry_at_kill = fs::read(&registry).expect("registry");
    drop(writer.expect("start reads the second launcher"));
    assert_eq!(start.join().expect("start"), 2);
    // What a kill leaves between the move of the second profile and its save.
    fs::write(&registry, registry_at_kill).expect("registry at the kill");
    fs::write(config::data_dir().join(ANSWERS), answers).expect("answers at the kill");
    fs::remove_file(config::data_dir().join(MARKER)).expect("no marker at the kill");

    service::migrate_browser_desktop_filenames();

    assert_eq!(saved("Second").app_file, format!("{freed}.desktop"));
    let cookies = fs::read(profiles.join(freed).join("Cookies")).expect("cookies kept");
    assert_eq!(cookies, b"session");
}

/// Guards: persisted data: the profile a start left behind under a freed launcher name is
/// not given to another webapp.
#[test]
#[serial]
fn left_profile_is_not_adopted() {
    let _sandbox = XdgSandbox::new();
    let mut chat = make_browser_app("Chat", &format!("http://{}/chat", answering_site()));
    chat.app_file = "chat.desktop".into();
    save(vec![chat.clone()]);
    service::look_up_browser_addresses();
    let left = config::profiles_dir()
        .join("brave")
        .join("brave-127.0.0.1__chat_pt_-Default");
    fs::create_dir_all(&left).expect("profile left behind");

    assert_eq!(service::migrate_browser_desktop_filenames(), 0);
    assert_eq!(saved("Chat"), chat);
}

/// Guards: persisted data: an applied answer does not move an address set back later,
/// while another address still waits for its answer.
#[test]
#[serial]
fn address_set_back_stays() {
    let _sandbox = XdgSandbox::new();
    let mut chat = make_browser_app("Chat", &format!("http://{}/chat", answering_site()));
    chat.app_file = "chat.desktop".into();
    // A closed local port never answers.
    let mut silent = make_browser_app("Silent", "http://127.0.0.1:9/silent");
    silent.app_file = "silent.desktop".into();
    save(vec![chat.clone(), silent.clone()]);
    service::look_up_browser_addresses();
    assert_eq!(service::migrate_browser_desktop_filenames(), 1);
    assert!(!finished());

    save(vec![chat.clone(), silent]);

    assert_eq!(service::migrate_browser_desktop_filenames(), 0);
    assert_eq!(saved("Chat"), chat);
}

/// Guards: recovery: a power loss can leave the answers empty or cut short.
#[test]
#[serial]
fn damaged_answers_asked_again() {
    for damaged in [b"".as_slice(), b"{\"http://", b"\xff", b"{}", b"null"] {
        let _sandbox = XdgSandbox::new();
        let mut app = make_browser_app("Chat", &format!("http://{}/chat", answering_site()));
        app.app_file = "chat.desktop".into();
        save(vec![app]);
        fs::write(config::data_dir().join(ANSWERS), damaged).expect("damaged answers");

        assert_eq!(service::migrate_browser_desktop_filenames(), 0);
        service::look_up_browser_addresses();
        assert_eq!(service::migrate_browser_desktop_filenames(), 1);
        assert!(finished());
    }
}
