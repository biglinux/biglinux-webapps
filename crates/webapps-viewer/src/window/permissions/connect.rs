use super::PermissionDecision;
use libadwaita as adw;
use std::path::Path;
use webkit6 as webkit;
use webkit6::prelude::*;

pub(crate) fn connect_permission_requests(
    window: &adw::ApplicationWindow,
    webview: &webkit::WebView,
    perm_path: &Path,
) {
    let weak_window = window.downgrade();
    let perm_path = perm_path.to_path_buf();
    webview.connect_permission_request(move |wv, request| {
        let Some(window) = weak_window.upgrade() else {
            request.deny();
            return true;
        };
        match super::classify_request(request) {
            PermissionDecision::Allow => request.allow(),
            PermissionDecision::Deny => request.deny(),
            PermissionDecision::Prompt(key) => {
                prompt_keys(&window, wv, request, &perm_path, vec![key])
            }
            PermissionDecision::CameraAndMicrophone => prompt_keys(
                &window,
                wv,
                request,
                &perm_path,
                vec!["camera", "microphone"],
            ),
        }
        true
    });
}

fn scoped_key(uri: &str, permission: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    Some(format!(
        "{}|{permission}",
        url.origin().ascii_serialization()
    ))
}

fn prompt_keys(
    window: &adw::ApplicationWindow,
    webview: &webkit::WebView,
    request: &webkit::PermissionRequest,
    path: &Path,
    mut keys: Vec<&'static str>,
) {
    let Some(key) = keys.pop() else {
        request.allow();
        return;
    };
    let uri = webview.uri().unwrap_or_default().to_string();
    let Some(scoped) = scoped_key(&uri, key) else {
        request.deny();
        return;
    };
    if super::load_permissions(path).is_ok_and(|saved| saved.get(&scoped) == Some(&false)) {
        request.deny();
        return;
    }
    // WebKit does not expose the requesting frame origin; never reuse an allow for another frame.
    let request = request.clone();
    let window = window.clone();
    let webview = webview.downgrade();
    let path = path.to_path_buf();
    super::prompt_permission(&window.clone(), key, move |answer| {
        let Some(webview) = webview.upgrade() else {
            request.deny();
            return;
        };
        match settle(answer, &uri, webview.uri().as_deref()) {
            Settlement::Allow => prompt_keys(&window, &webview, &request, &path, keys),
            Settlement::DenyOnce => request.deny(),
            Settlement::DenyAndRemember => {
                request.deny();
                remember_deny(&path, scoped);
            }
        }
    });
}

#[derive(Debug, PartialEq, Eq)]
enum Settlement {
    Allow,
    DenyOnce,
    DenyAndRemember,
}

/// An answer counts only for the page it was asked on, and only an explicit
/// Deny is remembered: a dismissed prompt asks again next time.
fn settle(answer: Option<bool>, prompted_uri: &str, current_uri: Option<&str>) -> Settlement {
    if current_uri != Some(prompted_uri) {
        return Settlement::DenyOnce;
    }
    match answer {
        Some(true) => Settlement::Allow,
        Some(false) => Settlement::DenyAndRemember,
        None => Settlement::DenyOnce,
    }
}

fn remember_deny(path: &Path, scoped: String) {
    match super::load_permissions(path) {
        Ok(mut saved) => {
            saved.insert(scoped, false);
            super::save_permissions(path, &saved);
        }
        Err(error) => log::warn!("Keeping {}: {error}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deny_keeps_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("permissions.json");
        let damaged = b"{\"https://a.example|camera\": fal";
        std::fs::write(&path, damaged).unwrap();
        remember_deny(&path, "https://a.example|microphone".into());
        assert_eq!(std::fs::read(&path).unwrap(), damaged);
    }

    #[test]
    fn answer_applies_to_prompted_page_only() {
        let page = "https://a.example/call";
        assert_eq!(settle(Some(true), page, Some(page)), Settlement::Allow);
        assert_eq!(
            settle(Some(false), page, Some(page)),
            Settlement::DenyAndRemember
        );
        assert_eq!(settle(None, page, Some(page)), Settlement::DenyOnce);
        for current in [
            Some("https://a.example/other"),
            Some("https://b.example/call"),
            None,
        ] {
            assert_eq!(settle(Some(true), page, current), Settlement::DenyOnce);
        }
    }

    #[test]
    fn permission_scope_includes_scheme_host_and_port() {
        let key = scoped_key("https://example.com/a", "camera");
        assert_eq!(key, scoped_key("https://example.com/b", "camera"));
        for uri in [
            "http://example.com",
            "https://other.com",
            "https://example.com:8443",
        ] {
            assert_ne!(key, scoped_key(uri, "camera"));
        }
        assert_ne!(key, scoped_key("https://example.com", "microphone"));
        assert!(scoped_key("file:///tmp/index.html", "camera").is_none());
    }
}
