//! Binary entrypoint for the WebApp Viewer: parses CLI args (URL, window
//! title, profile) and launches the WebKit-based viewer window.
//!
//! - `platform`: GTK building blocks (actions, dialogs, info rows).
//! - `window`: the viewer window, its WebView session and its actions.

mod platform;
mod window;

use clap::Parser;
use libadwaita as adw;

use adw::prelude::*;

#[derive(Parser, Debug)]
#[command(name = "big-webapps-viewer", about = "BigLinux WebApp Viewer")]
struct Cli {
    /// URL to load
    #[arg(long)]
    url: String,

    /// Window title
    #[arg(long, default_value = "WebApp")]
    name: String,

    /// Icon name or path
    #[arg(long, default_value = "")]
    icon: String,

    /// Unique application ID for profile isolation
    #[arg(long)]
    app_id: String,

    /// Hide the headerbar by default; reveal it on top-edge hover.
    #[arg(long)]
    auto_hide_headerbar: bool,

    /// Files that launchers written by older versions still pass (`%f`); the
    /// manager rewrites those launchers, and the viewer ignores the files.
    #[arg(hide = true)]
    _files: Vec<String>,
}

fn main() -> glib::ExitCode {
    // SAFETY: No threads or signal handlers have been started.
    unsafe { webapps_core::i18n::init() };
    init_logger();
    let cli = Cli::parse();

    let mut url = cli.url.clone();
    if !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("file://") {
        url = format!("https://{url}");
    }

    let app = adw::Application::builder()
        .application_id(webapps_core::desktop::viewer_application_id(&cli.app_id))
        .build();

    let name = cli.name.clone();
    let icon = cli.icon.clone();
    let app_id = cli.app_id.clone();
    let auto_hide_headerbar = cli.auto_hide_headerbar;

    // A second launch reaches this process; a second window would open a second
    // WebKit session on the same cookie jar, so the open window is raised.
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let win = window::build(app, &url, &name, &icon, &app_id, auto_hide_headerbar);
        win.present();
    });

    // run with empty args — clap already consumed CLI args, prevent GLib re-parsing
    app.run_with_args::<&str>(&[])
}

fn init_logger() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
}

#[cfg(test)]
mod tests {
    #[test]
    fn application_ids_pass_glib_validation() {
        let long = "a".repeat(400);
        for app_id in [
            "gmailcom_0a",
            "9gagcom_0a",
            "192_168_0_1",
            "a.b c",
            "",
            &long,
        ] {
            let id = webapps_core::desktop::viewer_application_id(app_id);
            assert!(gio::Application::id_is_valid(&id), "{id}");
        }
    }
}
