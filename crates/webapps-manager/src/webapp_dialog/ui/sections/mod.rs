//! Form sections of the webapp dialog: appearance, behavior, and website
//! inputs.

mod appearance;
mod behavior;
mod website;

pub(crate) use appearance::{AppearanceSection, build_appearance_section};
pub(crate) use behavior::{
    BehaviorSection, browser_label, build_behavior_section, update_browser_icon,
};
pub(crate) use website::{WebsiteSection, build_website_section};
