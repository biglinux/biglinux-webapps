//! Form sections of the webapp dialog: appearance, behavior, and website
//! inputs.

mod appearance;
mod behavior;
mod website;

pub(crate) use appearance::{build_appearance_section, AppearanceSection};
pub(crate) use behavior::{
    browser_label, build_behavior_section, update_browser_icon, BehaviorSection,
};
pub(crate) use website::{build_website_section, WebsiteSection};
