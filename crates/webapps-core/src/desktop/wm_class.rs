use crate::models::{AppMode, WebApp};

use super::paths::viewer_app_id;

pub(super) fn derive_wm_class(webapp: &WebApp) -> String {
    match webapp.app_mode {
        // The viewer's GTK application id, so Wayland compositors can map its
        // window to this desktop entry and its icon.
        AppMode::App => viewer_application_id(&viewer_app_id(webapp)),
        // Chromium-family browsers (Brave/Chrome/Edge/Vivaldi/Chromium) ignore
        // `--class` when picking the xdg-shell `app_id` on Wayland; they
        // synthesize their own from the binary name, URL, and profile dir.
        // We mirror that synthesis here so `StartupWMClass` and the `.desktop`
        // filename both match what GNOME Shell actually sees, letting it
        // resolve the window to this entry (and its `Icon=`) without falling
        // back to the host browser's generic taskbar group.
        AppMode::Browser => chromium_browser_app_id(
            &chromium_short_name(webapp.browser_id().as_str()),
            &webapp.app_url,
            webapp.profile_kind().as_str(),
        ),
    }
}

/// GLib refuses an application id longer than this.
const MAX_APPLICATION_ID: usize = 255;

/// The viewer's GApplication id for `app_id`, valid by GLib's rules for every input:
/// an element may hold only ASCII letters, digits, `_` and `-` and must not start
/// with a digit, which a host such as `9gag.com` or an IP address would, and the
/// id holds at most 255 characters; a longer one keeps its start and a hash of
/// the whole id, so two long ids stay distinct.
pub fn viewer_application_id(app_id: &str) -> String {
    const PREFIX: &str = "br.com.biglinux.webapp.";
    let mut element: String = app_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // One character stays free for the `_` a leading digit needs.
    let room = MAX_APPLICATION_ID - PREFIX.len() - 1;
    if element.len() > room {
        let hash = format!("_{:016x}", super::paths::identity_hash(app_id));
        element.truncate(room - hash.len());
        element.push_str(&hash);
    }
    if element.is_empty() || element.starts_with(|c: char| c.is_ascii_digit()) {
        element.insert(0, '_');
    }
    format!("{PREFIX}{element}")
}

/// Canonical `.desktop` filename for a browser-mode webapp; the same string
/// as the synthesized Wayland `app_id`, suffixed with `.desktop`. Matching the
/// filename to the running window's `app_id` lets GNOME Shell resolve the
/// window to this entry directly (its primary lookup), bypassing the
/// `StartupWMClass` fallback path.
pub fn canonical_browser_desktop_filename(webapp: &WebApp) -> String {
    let id = chromium_browser_app_id(
        &chromium_short_name(webapp.browser_id().as_str()),
        &webapp.app_url,
        webapp.profile_kind().as_str(),
    );
    format!("{id}.desktop")
}

/// Predict the Wayland `app_id` Chromium-family browsers set when launched
/// with `--app=URL --profile-directory=PROFILE`.
///
/// Observed pattern (Brave 148 on GNOME 47 Wayland):
/// `{short}-{host}_{path-with-/-as-_}-{profile}`. For
/// `https://open.spotify.com/intl-pt/`, browser `brave`, profile `Default`
/// → `brave-open.spotify.com__intl-pt_-Default`.
pub fn chromium_browser_app_id(short: &str, url: &str, profile: &str) -> String {
    let (host, path) = parsed_host_and_path(url);
    let path_part = path.replace('/', "_");
    let path_separator = if path.is_empty() { "" } else { "_" };
    format!("{short}-{host}{path_separator}{path_part}-{profile}")
}

/// Chromium's compiled browser process name, which prefixes its Wayland app ID.
pub(super) fn chromium_short_name(browser_id: &str) -> String {
    if let Some(definition) = crate::browsers::find_def(browser_id)
        && !definition.wm_class_prefix.is_empty()
    {
        return definition.wm_class_prefix.clone();
    }

    let lower = browser_id.to_lowercase();
    if lower.contains("brave") {
        "brave".to_string()
    } else if lower.contains("vivaldi") {
        "vivaldi".to_string()
    } else if lower.contains("edge") {
        "microsoft-edge".to_string()
    } else if lower.contains("opera") {
        "opera".to_string()
    } else if lower.contains("chromium") {
        "chromium".to_string()
    } else if lower.contains("chrom") {
        "chrome".to_string()
    } else {
        // Fall back to the raw browser id; unknown forks will still produce a
        // unique-but-app_id-mismatched value, which is no worse than the
        // pre-fix behavior.
        browser_id.to_string()
    }
}

fn parsed_host_and_path(url: &str) -> (String, String) {
    if let Ok(parsed) = url::Url::parse(url) {
        let host = parsed.host_str().unwrap_or("").to_string();
        let path = parsed.path().to_string();
        return (host, path);
    }
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    match stripped.split_once('/') {
        Some((host, rest)) => (host.to_string(), format!("/{rest}")),
        None => (stripped.to_string(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shipped skel launcher must carry the app_id Chromium will report in
    /// its basename, `StartupWMClass` and `--class`; Plasma matches the running
    /// window against the basename first and falls back to the generic Wayland
    /// icon when nothing matches.
    #[test]
    fn shipped_skel_webapps_match_chromium_app_id() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../biglinux-webapps/etc/skel/.local/share/applications");
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("skel webapps dir").flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read skel launcher");
            let exec = text
                .lines()
                .find(|line| line.starts_with("Exec=") && line.contains("--app="))
                .expect("Exec with --app");
            let url = exec
                .split("--app=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .expect("app url");
            let profile = exec
                .split("--profile-directory=")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .expect("profile")
                .trim_matches('"');
            let browser_id = exec
                .split("filename=")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().nth(1))
                .expect("browser id")
                .trim_matches('"');
            let expected = chromium_browser_app_id(&chromium_short_name(browser_id), url, profile);
            assert_eq!(
                path.file_stem().and_then(|stem| stem.to_str()),
                Some(expected.as_str()),
                "{}",
                path.display()
            );
            assert!(
                text.lines()
                    .any(|line| line.strip_prefix("StartupWMClass=") == Some(expected.as_str())),
                "{}",
                path.display()
            );
            checked += 1;
        }
        assert!(checked > 0, "no skel launcher checked");
    }
}
