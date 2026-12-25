use anyhow::Result;
use std::path::PathBuf;

use webapps_core::config;
use webapps_core::models::{ProfileKind, WebApp};

use super::super::repository::load_webapps;

pub fn profile_shared(webapp: &WebApp) -> bool {
    let collection = load_webapps();
    collection.webapps.iter().any(|app| {
        app.app_file != webapp.app_file
            && app.browser_id() == webapp.browser_id()
            && app.profile_kind() == webapp.profile_kind()
    })
}

pub(super) fn profile_dir_for(webapp: &WebApp) -> Result<Option<PathBuf>> {
    let ProfileKind::Custom(profile_name) = webapp.profile_kind() else {
        return Ok(None);
    };

    webapp.browser_id().validate()?;
    ProfileKind::Custom(profile_name.clone()).validate()?;

    Ok(Some(
        config::profiles_dir()
            .join(webapp.browser_id().as_str())
            .join(profile_name),
    ))
}
