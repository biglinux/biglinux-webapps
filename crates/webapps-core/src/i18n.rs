use gettextrs::{bindtextdomain, setlocale, textdomain, LocaleCategory};

const GETTEXT_DOMAIN: &str = "biglinux-webapps";

/// Initialize gettext at application startup.
///
/// # Safety
/// Call before starting other threads or installing signal handlers.
pub unsafe fn init() {
    // SAFETY: The caller guarantees single-threaded startup without signal handlers.
    unsafe { setlocale(LocaleCategory::LcAll, "") };
    let locale_dir = crate::config::share_dir().join("locale");
    if let Err(error) = bindtextdomain(GETTEXT_DOMAIN, &locale_dir) {
        log::warn!(
            "Cannot bind {GETTEXT_DOMAIN} to {}: {error}",
            locale_dir.display()
        );
    }
    if let Err(error) = textdomain(GETTEXT_DOMAIN) {
        log::warn!("Cannot select text domain {GETTEXT_DOMAIN}: {error}");
    }
}
