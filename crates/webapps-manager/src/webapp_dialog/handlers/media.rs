use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use big_gtk_kit::file_dialog::{self, FileRequest};
use gettextrs::gettext;
use gtk4 as gtk;
use libadwaita as adw;

use webapps_core::models::WebApp;

use super::super::tasks;
use super::super::ui::DialogWidgets;

pub(crate) fn setup_detection_handler(widgets: &DialogWidgets, webapp_cell: Rc<RefCell<WebApp>>) {
    // Handlers hold sibling widgets weakly: two rows whose handlers hold each
    // other would never be freed.
    let name_row = widgets.name_row.downgrade();
    let favicon_flow = widgets.favicon_flow.downgrade();
    let icon_preview = widgets.icon_preview.downgrade();
    let spinner_box = widgets.spinner_box.downgrade();
    let caches = Rc::new(RefCell::new(Vec::new()));
    let closed_caches = caches.clone();
    widgets
        .dialog
        .connect_closed(move |_| closed_caches.borrow_mut().clear());
    let generation = Rc::new(std::cell::Cell::new(0u64));
    let closed = generation.clone();
    widgets
        .dialog
        .connect_closed(move |_| closed.set(closed.get().wrapping_add(1)));
    let save_on_change = widgets.save_button.downgrade();
    let save_button = widgets.save_button.downgrade();
    let changed = generation.clone();
    let spinner_on_change = spinner_box.clone();
    let flow_on_change = favicon_flow.clone();
    let preview_on_change = icon_preview.clone();
    let caches_on_change = caches.clone();
    let webapp_on_change = webapp_cell.clone();
    let name_on_change = name_row.clone();
    let detected_name = Rc::new(RefCell::new(String::new()));
    let detected_name_on_change = detected_name.clone();
    let (initial_icon, initial_icon_url) = {
        let webapp = webapp_cell.borrow();
        (webapp.app_icon.clone(), webapp.app_icon_url.clone())
    };
    widgets.url_row.connect_changed(move |_| {
        changed.set(changed.get().wrapping_add(1));
        if let (Some(spinner), Some(save)) = (spinner_on_change.upgrade(), save_on_change.upgrade())
        {
            spinner.set_visible(false);
            save.set_sensitive(true);
        }
        // A name and icons detected for the previous address belong to another site.
        let name_detected = {
            let detected = detected_name_on_change.borrow();
            !detected.is_empty() && webapp_on_change.borrow().app_name == *detected
        };
        if name_detected {
            detected_name_on_change.borrow_mut().clear();
            if let Some(name_row) = name_on_change.upgrade() {
                name_row.set_text("");
            }
        }
        let detected = {
            let webapp = webapp_on_change.borrow();
            let icon = std::path::Path::new(&webapp.app_icon);
            caches_on_change
                .borrow()
                .iter()
                .any(|cache: &tempfile::TempDir| icon.starts_with(cache.path()))
        };
        if let (Some(flow), Some(preview)) = (flow_on_change.upgrade(), preview_on_change.upgrade())
        {
            while let Some(child) = flow.first_child() {
                flow.remove(&child);
            }
            flow.set_visible(false);
            if detected {
                let mut webapp = webapp_on_change.borrow_mut();
                webapp.app_icon = initial_icon.clone();
                webapp.app_icon_url = initial_icon_url.clone();
                crate::webapp_row::load_icon(&preview, &initial_icon);
            }
        }
    });
    widgets.detect_button.connect_clicked(move |_| {
        let (
            Some(name_row),
            Some(favicon_flow),
            Some(icon_preview),
            Some(spinner_box),
            Some(save_button),
        ) = (
            name_row.upgrade(),
            favicon_flow.upgrade(),
            icon_preview.upgrade(),
            spinner_box.upgrade(),
            save_button.upgrade(),
        )
        else {
            return;
        };
        let url = webapp_cell.borrow().app_url.clone();
        if url.is_empty() {
            return;
        }

        save_button.set_sensitive(false);
        let caches = caches.clone();
        let request = generation.get().wrapping_add(1);
        generation.set(request);
        let generation = generation.clone();
        let original_name = webapp_cell.borrow().app_name.clone();
        let original_icon = webapp_cell.borrow().app_icon.clone();
        while let Some(child) = favicon_flow.first_child() {
            favicon_flow.remove(&child);
        }
        favicon_flow.set_visible(false);
        spinner_box.set_visible(true);
        let webapp_cell = webapp_cell.clone();
        let detected_name = detected_name.clone();
        tasks::detect_site_info(url, move |info| {
            if generation.get() != request {
                return;
            }
            spinner_box.set_visible(false);
            save_button.set_sensitive(true);
            let Some(info) = info else {
                show_detection_message(
                    &favicon_flow,
                    &gettext("Could not reach the site to detect its name and icon."),
                );
                return;
            };
            if let Some(cache) = info.cache {
                caches.borrow_mut().push(cache);
            }
            if original_name.is_empty()
                && webapp_cell.borrow().app_name.is_empty()
                && !info.title.is_empty()
            {
                name_row.set_text(&info.title);
                webapp_cell.borrow_mut().app_name = info.title.clone();
                detected_name.replace(info.title.clone());
            }
            if !info.icons.is_empty() {
                while let Some(child) = favicon_flow.first_child() {
                    favicon_flow.remove(&child);
                }
                for (index, candidate) in info.icons.iter().enumerate() {
                    let path = &candidate.path;
                    let image = gtk::Image::new();
                    image.set_pixel_size(48);
                    image.set_from_file(Some(path));
                    // Each icon is selectable; give it a distinct accessible name
                    // so screen-reader users can tell candidates apart.
                    let label =
                        gettext("Icon candidate {n}").replace("{n}", &(index + 1).to_string());
                    let quality = if candidate.scalable {
                        "SVG".to_owned()
                    } else {
                        format!("{} × {} px", candidate.width, candidate.height)
                    };
                    let label = if index == 0 {
                        gettext("Recommended icon")
                    } else {
                        label
                    };
                    image
                        .set_tooltip_text(Some(&format!("{label} — {quality}\n{}", candidate.url)));
                    image.update_property(&[gtk::accessible::Property::Label(&label)]);
                    favicon_flow.append(&image);
                }
                favicon_flow.set_visible(true);

                if let Some(first_icon) = info
                    .icons
                    .first()
                    .filter(|_| webapp_cell.borrow().app_icon == original_icon)
                {
                    let path = first_icon.path.to_string_lossy().to_string();
                    icon_preview.set_from_file(Some(&first_icon.path));
                    webapp_cell.borrow_mut().app_icon = path.clone();
                    webapp_cell.borrow_mut().app_icon_url = path;
                }
            } else {
                show_detection_message(
                    &favicon_flow,
                    &gettext("No icon with sufficient quality found (minimum 64 × 64 px)."),
                );
            }
        });
    });
}

fn show_detection_message(favicon_flow: &gtk::FlowBox, message: &str) {
    let label = gtk::Label::new(Some(message));
    label.set_wrap(true);
    favicon_flow.append(&label);
    favicon_flow.set_visible(true);
}

pub(crate) fn setup_favicon_picker(widgets: &DialogWidgets, webapp_cell: Rc<RefCell<WebApp>>) {
    let icon_preview = widgets.icon_preview.clone();
    widgets
        .favicon_flow
        .connect_child_activated(move |_, child| {
            if let Some(image) = child.child().and_then(|c| c.downcast::<gtk::Image>().ok())
                && let Some(file) = image.file()
            {
                let path = file.to_string();
                icon_preview.set_from_file(Some(&*path));
                webapp_cell.borrow_mut().app_icon = path.clone();
                webapp_cell.borrow_mut().app_icon_url = path;
            }
        });
}

pub(crate) fn setup_icon_picker(widgets: &DialogWidgets, webapp_cell: Rc<RefCell<WebApp>>) {
    let icon_preview = widgets.icon_preview.clone();
    let webapp_dialog = widgets.dialog.downgrade();
    widgets.icon_button.connect_clicked(move |_| {
        let Some(webapp_dialog) = webapp_dialog.upgrade() else {
            return;
        };
        let icon_preview = icon_preview.clone();
        let webapp_cell = webapp_cell.clone();
        // The file dialog needs a top-level GtkWindow; AdwDialog is not one, so
        // walk up to the ApplicationWindow via the widget tree root.
        let toplevel = webapp_dialog.root().and_downcast::<gtk::Window>();
        let request = FileRequest::open_file()
            .titled(gettext("Select Icon"))
            .offering_content(
                gettext("Images"),
                &["image/png", "image/svg+xml", "image/x-icon"],
            );
        file_dialog::present(toplevel.as_ref(), request, move |answer| {
            let Some(path) = file_dialog::local_path(answer) else {
                return;
            };
            let path_string = path.to_string_lossy().to_string();
            icon_preview.set_from_file(Some(&path));
            webapp_cell.borrow_mut().app_icon = path_string.clone();
            webapp_cell.borrow_mut().app_icon_url = path_string;
        });
    });
}
