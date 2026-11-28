use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk4 as gtk;
use libadwaita as adw;

use webapps_core::models::WebApp;

use crate::platform::info_row::{InfoRow, InfoRowSpec};
use crate::platform::{desktop, dialogs};
use crate::{service, ui_async, webapp_row};

use super::super::context::WindowContext;
use super::super::list;
use super::super::state;

pub(super) fn install(context: &WindowContext) {
    let context_ref = context.clone();
    desktop::install_action(&*context.window, "remove-multiple", move || {
        open_dialog(&context_ref);
    });
}

fn open_dialog(context: &WindowContext) {
    let webapps = state::webapps_snapshot(&context.state);
    if webapps.is_empty() {
        context.show_toast(&gettext("No WebApps to remove"));
        return;
    }

    let dialog = adw::Dialog::builder()
        .title(gettext("Remove WebApps"))
        .content_width(480)
        .content_height(560)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let hint = gtk::Label::new(Some(&gettext(
        "Select the WebApps you want to remove. This cannot be undone.",
    )));
    hint.set_wrap(true);
    hint.set_xalign(0.0);
    hint.add_css_class("dim-label");
    hint.set_margin_start(12);
    hint.set_margin_end(12);
    hint.set_margin_top(12);
    hint.set_margin_bottom(6);
    root.append(&hint);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);

    let group = adw::PreferencesGroup::new();
    group.set_margin_start(12);
    group.set_margin_end(12);
    group.set_margin_top(6);
    group.set_margin_bottom(12);

    let select_all = gtk::CheckButton::with_label(&gettext("Select all"));
    let select_all_row = InfoRow::new(InfoRowSpec::new(gettext("Select all"))).into_root();
    select_all_row.set_activatable(true);
    select_all_row.add_prefix(&select_all);
    select_all_row.set_activatable_widget(Some(&select_all));
    group.add(&select_all_row);

    let selected: Rc<RefCell<Vec<(WebApp, gtk::CheckButton)>>> = Rc::new(RefCell::new(Vec::new()));

    for app in &webapps {
        // allow_markup() preserves the pre-escaped strings the legacy code passed in.
        let row = InfoRow::new(
            InfoRowSpec::new(glib_markup_escape(&app.app_name))
                .subtitle(glib_markup_escape(&app.app_url))
                .allow_markup(),
        )
        .into_root();
        row.set_activatable(true);

        let icon = gtk::Image::new();
        icon.set_pixel_size(32);
        icon.set_accessible_role(gtk::AccessibleRole::Presentation);
        webapp_row::load_icon(&icon, &app.app_icon);
        row.add_prefix(&icon);

        let check = gtk::CheckButton::new();
        row.add_suffix(&check);
        row.set_activatable_widget(Some(&check));
        group.add(&row);

        selected.borrow_mut().push((app.clone(), check));
    }

    // The checks, Select all and `selected` refer to each other; one strong
    // direction only, or the closed dialog is never freed.
    {
        let selected = Rc::downgrade(&selected);
        select_all.connect_toggled(move |button| {
            let Some(selected) = selected.upgrade() else {
                return;
            };
            let active = button.is_active();
            for (_, check) in selected.borrow().iter() {
                if check.is_active() != active {
                    check.set_active(active);
                }
            }
        });
    }

    {
        for (_, check) in selected.borrow().iter() {
            let select_all_ref = select_all.downgrade();
            let selected = Rc::downgrade(&selected);
            check.connect_toggled(move |_| {
                let (Some(select_all_ref), Some(selected)) =
                    (select_all_ref.upgrade(), selected.upgrade())
                else {
                    return;
                };
                let all_on = selected.borrow().iter().all(|(_, c)| c.is_active());
                let any_on = selected.borrow().iter().any(|(_, c)| c.is_active());
                select_all_ref.set_inconsistent(any_on && !all_on);
                if !select_all_ref.is_inconsistent() && select_all_ref.is_active() != all_on {
                    select_all_ref.set_active(all_on);
                }
            });
        }
    }

    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
    container.append(&group);
    scroll.set_child(Some(&container));
    root.append(&scroll);

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_box.set_halign(gtk::Align::End);
    btn_box.set_margin_top(8);
    btn_box.set_margin_bottom(12);
    btn_box.set_margin_end(12);

    let cancel_btn = gtk::Button::with_label(&gettext("Cancel"));
    let remove_btn = gtk::Button::with_label(&gettext("Remove Selected"));
    remove_btn.add_css_class("destructive-action");

    {
        let d = dialog.downgrade();
        cancel_btn.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }

    {
        let d = dialog.downgrade();
        let context = context.clone();
        remove_btn.connect_clicked(move |_| {
            let Some(d) = d.upgrade() else {
                return;
            };
            let to_delete: Vec<WebApp> = selected
                .borrow()
                .iter()
                .filter(|(_, check)| check.is_active())
                .map(|(app, _)| app.clone())
                .collect();

            if to_delete.is_empty() {
                context.show_toast(&gettext("Select at least one WebApp"));
                return;
            }

            confirm_and_delete(&context, to_delete, d);
        });
    }

    btn_box.append(&cancel_btn);
    btn_box.append(&remove_btn);
    root.append(&btn_box);

    toolbar.set_content(Some(&root));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(&*context.window));
}

fn confirm_and_delete(context: &WindowContext, to_delete: Vec<WebApp>, parent: adw::Dialog) {
    let count = to_delete.len();
    let heading = gettext("Remove Selected WebApps?");
    let body = ngettext(
        "This will remove {count} WebApp and its desktop entry. This cannot be undone.",
        "This will remove {count} WebApps and their desktop entries. This cannot be undone.",
        u32::try_from(count).unwrap_or(u32::MAX),
    )
    .replace("{count}", &count.to_string());

    let confirm = dialogs::confirm_dialog(
        &heading,
        &body,
        &gettext("Cancel"),
        "delete",
        &gettext("Remove"),
        true,
    );

    let context_cb = context.clone();
    confirm.connect_response(None, move |_, response| {
        if response != "delete" {
            return;
        }
        let apps = to_delete.clone();
        let context_done = context_cb.clone();
        let parent_close = parent.clone();
        ui_async::run_with_result(
            move || {
                let mut succeeded = 0usize;
                let mut failed = 0usize;
                for app in &apps {
                    match service::delete_webapp(app, false) {
                        Ok(()) => succeeded += 1,
                        Err(err) => {
                            failed += 1;
                            log::error!("Failed to remove {}: {err}", app.app_name);
                        }
                    }
                }
                (succeeded, failed)
            },
            move |(succeeded, failed)| {
                list::refresh_and_render(&context_done);
                let message = if failed == 0 {
                    ngettext(
                        "{count} WebApp removed",
                        "{count} WebApps removed",
                        u32::try_from(succeeded).unwrap_or(u32::MAX),
                    )
                    .replace("{count}", &succeeded.to_string())
                } else {
                    let plural = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
                    let removed = ngettext(
                        "{count} WebApp removed.",
                        "{count} WebApps removed.",
                        plural(succeeded),
                    )
                    .replace("{count}", &succeeded.to_string());
                    let failed_text = ngettext(
                        "{count} could not be removed.",
                        "{count} could not be removed.",
                        plural(failed),
                    )
                    .replace("{count}", &failed.to_string());
                    format!("{removed} {failed_text}")
                };
                context_done.show_toast(&message);
                parent_close.close();
            },
        );
    });
    confirm.present(Some(&*context.window));
}

fn glib_markup_escape(value: &str) -> String {
    gtk::glib::markup_escape_text(value).to_string()
}
