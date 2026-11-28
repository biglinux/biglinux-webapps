//! WebKit permission request handling for the WebApp viewer (camera,
//! microphone, geolocation, notifications, etc.).

mod connect;

use std::collections::HashMap;
use std::path::Path;

use adw::prelude::*;
use gettextrs::gettext;
use libadwaita as adw;
use webkit6 as webkit;

use crate::platform::dialogs;

pub(super) use connect::connect_permission_requests;

/// Decision for an incoming WebKit permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PermissionDecision {
    /// Always allow — request is benign and a prompt would just be noise.
    Allow,
    /// Always deny — request is unsafe in a webapp context.
    Deny,
    /// Prompt the user; a deny is remembered under this key and never asked again.
    Prompt(&'static str),
    CameraAndMicrophone,
}

/// Classify a permission request into Allow/Deny/Prompt.
///
/// Default (unknown request types) is `Deny` — fail closed. Adding a new
/// permission to this match is a deliberate decision that should be reviewed.
pub(super) fn classify_request(request: &webkit::PermissionRequest) -> PermissionDecision {
    if let Some(umr) = request.downcast_ref::<webkit::UserMediaPermissionRequest>() {
        return media_decision(
            webkit6::functions::user_media_permission_is_for_audio_device(umr),
            webkit6::functions::user_media_permission_is_for_video_device(umr),
        );
    }
    if request.is::<webkit::GeolocationPermissionRequest>() {
        return PermissionDecision::Prompt("geolocation");
    }
    if request.is::<webkit::NotificationPermissionRequest>() {
        // Already mediated by the desktop notification framework — allowing the API
        // call lets the site post; the OS controls whether the user actually sees it.
        return PermissionDecision::Allow;
    }
    if request.is::<webkit::PointerLockPermissionRequest>() {
        // Required by gaming and some collaborative cursors (Discord screen-share preview).
        return PermissionDecision::Allow;
    }
    if request.is::<webkit::WebsiteDataAccessPermissionRequest>() {
        // Cross-site cookie access for embeds the user just navigated to.
        return PermissionDecision::Allow;
    }
    if request.is::<webkit::MediaKeySystemPermissionRequest>() {
        // EME / DRM (Netflix, Spotify) — webapps with `requires_drm` opt-in to this.
        return PermissionDecision::Allow;
    }
    if request.is::<webkit::DeviceInfoPermissionRequest>() {
        // Lists camera/microphone hardware → fingerprinting risk.
        return PermissionDecision::Deny;
    }
    if request.is::<webkit::ClipboardPermissionRequest>() {
        // Read access to clipboard → unsanitised data exfiltration vector.
        return PermissionDecision::Prompt("clipboard");
    }
    PermissionDecision::Deny
}

fn media_decision(audio: bool, video: bool) -> PermissionDecision {
    match (audio, video) {
        (true, true) => PermissionDecision::CameraAndMicrophone,
        (false, true) => PermissionDecision::Prompt("camera"),
        (true, false) => PermissionDecision::Prompt("microphone"),
        (false, false) => PermissionDecision::Deny,
    }
}

/// The remembered decisions; a missing file holds none.
///
/// # Errors
/// Fails when the file cannot be read or parsed, so a damaged file is never
/// replaced by a save that would drop its decisions.
pub(super) fn load_permissions(path: &Path) -> std::io::Result<HashMap<String, bool>> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(std::io::Error::other),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(error),
    }
}

pub(super) fn save_permissions(path: &Path, perms: &HashMap<String, bool>) {
    if let Ok(bytes) = serde_json::to_vec_pretty(perms) {
        if let Err(error) = webapps_core::storage::write_atomic(path, &bytes) {
            log::warn!("Save permissions: {error}");
        }
    }
}

/// Shows the prompt and reports `Some(true)` for Allow, `Some(false)` for Deny
/// and `None` when the dialog was dismissed without an answer.
pub(super) fn prompt_permission<F: FnOnce(Option<bool>) + 'static>(
    window: &adw::ApplicationWindow,
    perm_key: &str,
    on_result: F,
) {
    let (title, body) = match perm_key {
        "camera" => (
            gettext("Camera Access"),
            gettext("This webapp wants to use your camera. Allow?"),
        ),
        "microphone" => (
            gettext("Microphone Access"),
            gettext("This webapp wants to use your microphone. Allow?"),
        ),
        "geolocation" => (
            gettext("Location Access"),
            gettext("This webapp wants to access your location. Allow?"),
        ),
        "clipboard" => (
            gettext("Clipboard Access"),
            gettext("This webapp wants to read from your clipboard. Allow?"),
        ),
        _ => (
            gettext("Permission Request"),
            gettext("This webapp is requesting a special permission. Allow?"),
        ),
    };

    // Custom appearances (Destructive deny + Suggested allow). Build via the
    // confirm helper with cancel-id "deny" so the shared adapter owns layout,
    // then override the deny appearance after the fact.
    let dialog = dialogs::confirm_dialog_with_cancel_id(
        &title,
        &body,
        "deny",
        &gettext("Deny"),
        "allow",
        &gettext("Allow"),
        false,
    );
    dialog.set_response_appearance("deny", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("dismiss");

    let on_result = std::cell::RefCell::new(Some(on_result));
    dialog.connect_response(None, move |_dlg, response| {
        if let Some(callback) = on_result.borrow_mut().take() {
            callback(match response {
                "allow" => Some(true),
                "deny" => Some(false),
                _ => None,
            });
        }
    });

    dialog.present(Some(window));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_permissions_path(name: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "biglinux-webapps-{name}-{}-{unique}.json",
            std::process::id()
        ))
    }

    #[test]
    fn load_permissions_missing_file_returns_empty_map() {
        let path = temp_permissions_path("missing");
        assert!(load_permissions(&path).unwrap().is_empty());
    }

    #[test]
    fn damaged_permissions_file_refused() {
        let path = temp_permissions_path("damaged");
        std::fs::write(&path, b"{\"https://a.example|camera\": fal").unwrap();
        assert!(load_permissions(&path).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn combined_media_request_cannot_be_granted_with_camera_alone() {
        assert_eq!(
            media_decision(true, true),
            PermissionDecision::CameraAndMicrophone
        );
        assert_eq!(
            media_decision(false, true),
            PermissionDecision::Prompt("camera")
        );
        assert_eq!(
            media_decision(true, false),
            PermissionDecision::Prompt("microphone")
        );
        assert_eq!(media_decision(false, false), PermissionDecision::Deny);
    }

    #[test]
    fn save_permissions_round_trips_json() {
        let path = temp_permissions_path("roundtrip");
        let mut perms = HashMap::new();
        perms.insert("camera".to_string(), true);
        perms.insert("microphone".to_string(), false);

        save_permissions(&path, &perms);

        assert_eq!(load_permissions(&path).unwrap(), perms);
        let _ = std::fs::remove_file(path);
    }
}
