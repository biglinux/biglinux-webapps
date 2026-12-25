use std::cell::{Cell, RefCell};
use std::rc::Rc;

use libadwaita as adw;

use relm4::component::Controller;
use webapps_core::models::BrowserCollection;

use crate::relm4_window::list::WebAppListController;

use super::state::SharedState;

/// Window-scoped context shared between handlers + actions.
///
/// `list` is the Relm4 controller that owns row rendering; calling
/// [`WebAppListController`] inputs replaces the old `populate_list` flow.
///
/// `reload_generation` serialises the off-loaded post-mutation reloads
/// (`list::refresh_and_render`): each reload bumps it and captures the new
/// value, then a result that finished after a newer reload was kicked off is
/// dropped so rapid save/delete sequences can't repaint stale data.
///
/// While `starting`, the startup work may still give one webapp's launcher name to
/// another, so no list is shown and a reload waits for its end.
#[derive(Clone)]
pub(super) struct WindowContext {
    pub state: SharedState,
    pub browsers: Rc<RefCell<BrowserCollection>>,
    pub window: Rc<adw::ApplicationWindow>,
    pub toast: Rc<adw::ToastOverlay>,
    pub list: Rc<Controller<WebAppListController>>,
    pub reload_generation: Rc<Cell<u64>>,
    pub starting: Rc<Cell<bool>>,
}

impl WindowContext {
    pub fn show_toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(3);
        self.toast.add_toast(toast);
    }
}
