use big_gtk_kit::file_dialog::{self, FileRequest};
use gettextrs::{gettext, ngettext};
use gtk4::prelude::*;

use crate::platform::desktop;
use crate::{service, ui_async};

use super::super::context::WindowContext;
use super::super::list;

pub(super) fn install_import_action(context: &WindowContext) {
    let context_ref = context.clone();
    desktop::install_action(&*context.window, "import", move || {
        let context_inner = context_ref.clone();
        let parent = context_ref.window.clone();
        let request = FileRequest::open_file()
            .titled(gettext("Import WebApps"))
            .offering(gettext("ZIP files"), &["*.zip"]);
        file_dialog::present(Some(parent.upcast_ref()), request, move |answer| {
            let Some(path) = file_dialog::local_path(answer) else {
                return;
            };
            let context = context_inner;
            ui_async::run_with_result(
                move || service::import_webapps(&path),
                move |result| match result {
                    Ok((imported, duplicates)) => {
                        list::refresh_and_render(&context);
                        context.show_toast(&format_import_result_message(imported, duplicates));
                    }
                    Err(err) => {
                        context.show_toast(&format!("{}: {err}", gettext("Import failed")));
                    }
                },
            );
        });
    });
}

pub(super) fn install_export_action(context: &WindowContext) {
    let context_ref = context.clone();
    desktop::install_action(&*context.window, "export", move || {
        let context_inner = context_ref.clone();
        let parent = context_ref.window.clone();
        let request =
            FileRequest::save_file("webapps-export.zip").titled(gettext("Export WebApps"));
        file_dialog::present(Some(parent.upcast_ref()), request, move |answer| {
            let Some(path) = file_dialog::local_path(answer) else {
                return;
            };
            let context = context_inner;
            ui_async::run_with_result(
                move || service::export_webapps(&path),
                move |result| match result {
                    Ok(status) => {
                        context.show_toast(&export_status_message(&status));
                    }
                    Err(err) => {
                        context.show_toast(&format!("{}: {err}", gettext("Export failed")));
                    }
                },
            );
        });
    });
}

fn format_import_result_message(imported: usize, duplicates: usize) -> String {
    let plural = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let imported_text = ngettext(
        "Imported {count} WebApp.",
        "Imported {count} WebApps.",
        plural(imported),
    )
    .replace("{count}", &imported.to_string());
    if duplicates == 0 {
        return imported_text;
    }
    let skipped_text = ngettext(
        "Skipped {count} duplicate.",
        "Skipped {count} duplicates.",
        plural(duplicates),
    )
    .replace("{count}", &duplicates.to_string());
    format!("{imported_text} {skipped_text}")
}

fn export_status_message(status: &str) -> String {
    if status == "no_webapps" {
        gettext("No WebApps")
    } else {
        gettext("WebApps exported successfully")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_status_message_handles_empty_collection() {
        assert_eq!(export_status_message("no_webapps"), "No WebApps");
    }

    #[test]
    fn export_status_message_handles_success() {
        assert_eq!(export_status_message("ok"), "WebApps exported successfully");
    }

    #[test]
    fn format_import_result_message_interpolates_counts() {
        let message = format_import_result_message(3, 2);
        assert!(message.contains('3'));
        assert!(message.contains('2'));
    }
}
