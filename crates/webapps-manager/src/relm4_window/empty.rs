//! Empty-state surface for the webapps list.

use gettextrs::gettext;
use libadwaita as adw;
use relm4::gtk;

use crate::platform::status_page::{build_empty_state, EmptyStateSpec};

/// Build the manager's empty-state spec.
///
/// Its button activates `win.add-webapp`.
#[must_use]
pub fn build_spec() -> EmptyStateSpec {
    EmptyStateSpec::new("big-webapps", gettext("No WebApps yet"))
        .with_body(gettext(
            "Turn any website into a desktop app. Press Add to get started.",
        ))
        .with_action(gettext("Add WebApp"), "win.add-webapp")
}

/// The page shown when a search matches no webapp; the list is not empty.
#[must_use]
pub fn no_results_spec() -> EmptyStateSpec {
    EmptyStateSpec::new("edit-find-symbolic", gettext("No WebApps Match"))
        .with_body(gettext("Try a different name or address."))
}

/// Realise a spec into an [`adw::StatusPage`] + optional CTA button.
///
/// Returns the page and the button itself so callers can wire signals without
/// re-walking the widget tree.
#[must_use]
pub fn build_page(spec: &EmptyStateSpec) -> (adw::StatusPage, Option<gtk::Button>) {
    build_empty_state(spec)
}
