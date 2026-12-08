use crate::{config, models::WebApp};
use std::path::{Path, PathBuf};

pub fn icon_destination(webapp: &WebApp) -> Option<PathBuf> {
    let source = Path::new(webapp.app_icon.trim());
    if !source.is_absolute() {
        return None;
    }
    let ext = source
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let ext = if ["png", "svg", "ico", "webp", "jpg", "jpeg", "gif"].contains(&ext.as_str()) {
        ext.as_str()
    } else {
        "png"
    };
    let identity = webapp
        .desktop_file_name()
        .map(|name| name.as_str().trim_end_matches(".desktop").to_string())
        .unwrap_or_else(|| {
            super::paths::viewer_desktop_filename(&webapp.app_url)
                .trim_end_matches(".desktop")
                .to_string()
        });
    Some(webapp_icons_dir().join(format!("webapp-{identity}.{ext}")))
}

pub fn webapp_icons_dir() -> PathBuf {
    config::data_dir().join("icons")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_icons_have_no_destination() {
        for icon in ["", "firefox", "relative/icon.png"] {
            let app = WebApp {
                app_url: "https://spotify.com".into(),
                app_icon: icon.into(),
                ..WebApp::default()
            };
            assert!(icon_destination(&app).is_none(), "{icon:?}");
        }
    }
}
