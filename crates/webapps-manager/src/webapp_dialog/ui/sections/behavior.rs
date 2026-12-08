use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk4 as gtk;
use libadwaita as adw;

use webapps_core::models::{BrowserCollection, BrowserId, WebApp};

use crate::platform::info_row::{InfoRow, InfoRowSpec};

pub(crate) struct BehaviorSection {
    pub browser_row: adw::ActionRow,
    pub browser_button: gtk::Button,
    pub browser_icon: gtk::Image,
    pub profile_row: adw::ExpanderRow,
    pub profile_entry: adw::EntryRow,
}

pub(crate) fn build_behavior_section(
    webapp: &WebApp,
    browsers: Rc<RefCell<BrowserCollection>>,
    drm_required: bool,
) -> BehaviorSection {
    let browser_row = InfoRow::new(InfoRowSpec::new(gettext("Browser"))).into_root();
    let browser_icon = gtk::Image::new();
    browser_icon.set_pixel_size(20);
    browser_icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    update_browser_icon(&browser_icon, webapp);
    browser_row.add_prefix(&browser_icon);
    browser_row.set_subtitle(&browser_label(
        &webapp.browser,
        &browsers.borrow(),
        drm_required,
    ));

    let browser_button = gtk::Button::with_label(&gettext("Select"));
    browser_button.set_valign(gtk::Align::Center);
    browser_row.add_suffix(&browser_button);
    browser_row.set_activatable_widget(Some(&browser_button));

    let profile_row = build_profile_row(webapp);
    let profile_entry = build_profile_entry(webapp);
    profile_row.add_row(&profile_entry);
    profile_row.set_visible(!webapp.browser_id().is_viewer());

    BehaviorSection {
        browser_row,
        browser_button,
        browser_icon,
        profile_row,
        profile_entry,
    }
}

pub(crate) fn update_browser_icon(image: &gtk::Image, webapp: &WebApp) {
    let icon_name = if webapp.browser_id().is_viewer() {
        "big-webapps".to_string()
    } else {
        webapps_core::models::Browser {
            browser_id: webapp.browser.clone(),
            is_default: false,
        }
        .icon_name()
    };
    crate::webapp_row::load_icon(image, &icon_name);
}

/// The browser row's subtitle. The internal browser lands on a DRM site only
/// when no external browser is installed, so the label says what will fail.
pub(crate) fn browser_label(
    browser_id: &str,
    browsers: &BrowserCollection,
    drm_required: bool,
) -> String {
    if BrowserId::from(browser_id).is_viewer() {
        return if drm_required {
            gettext("Internal Browser, which cannot play this site's protected media")
        } else {
            gettext("Internal Browser")
        };
    }
    browsers
        .get_by_id(browser_id)
        .map(|browser| browser.display_name().to_string())
        .unwrap_or_else(|| browser_id.to_string())
}

fn build_profile_row(webapp: &WebApp) -> adw::ExpanderRow {
    adw::ExpanderRow::builder()
        .title(gettext("Use named profile"))
        .subtitle(gettext(
            "By default, each webapp is isolated. A name shares sessions with webapps using the same browser and profile.",
        ))
        .show_enable_switch(true)
        .enable_expansion(webapp.has_custom_profile())
        .build()
}

fn build_profile_entry(webapp: &WebApp) -> adw::EntryRow {
    adw::EntryRow::builder()
        .title(gettext("Profile Name"))
        .text(&webapp.app_profile)
        .build()
}
