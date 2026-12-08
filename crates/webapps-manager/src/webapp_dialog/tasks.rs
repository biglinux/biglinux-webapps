use crate::{favicon, ui_async};

/// Spawn favicon scrape; the callback always fires, with `None` when the site
/// could not be fetched, so callers can hide loading spinners and say why.
pub(super) fn detect_site_info(
    url: String,
    on_result: impl FnOnce(Option<favicon::SiteInfo>) + 'static,
) {
    ui_async::run_with_result_or_default(
        move || {
            favicon::fetch_site_info(&url)
                .inspect_err(|err| log::error!("Fetch site info: {err:#}"))
                .ok()
        },
        move |maybe_info| on_result(maybe_info.flatten()),
    );
}
