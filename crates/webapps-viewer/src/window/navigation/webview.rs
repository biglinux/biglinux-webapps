use glib::clone;
use gtk4 as gtk;
use gtk4::gio;
use libadwaita as adw;
use libadwaita::prelude::*;
use webkit6 as webkit;
use webkit6::prelude::*;

pub(crate) fn connect_navigation_controls(
    window: &adw::ApplicationWindow,
    webview: &webkit::WebView,
    title_widget: &adw::WindowTitle,
    back_btn: &gtk::Button,
    forward_btn: &gtk::Button,
    reload_btn: &gtk::Button,
) {
    back_btn.connect_clicked(clone!(
        #[weak]
        webview,
        move |_| {
            webview.go_back();
        }
    ));
    forward_btn.connect_clicked(clone!(
        #[weak]
        webview,
        move |_| {
            webview.go_forward();
        }
    ));
    reload_btn.connect_clicked(clone!(
        #[weak]
        webview,
        move |_| {
            webview.reload();
        }
    ));

    webview.connect_title_notify(clone!(
        #[weak]
        title_widget,
        #[weak]
        window,
        move |wv| {
            if let Some(title) = wv.title() {
                let title = title.to_string();
                if !title.is_empty() {
                    title_widget.set_title(&title);
                    window.set_title(Some(&title));
                }
            }
        }
    ));

    webview.connect_uri_notify(clone!(
        #[weak]
        title_widget,
        #[weak]
        back_btn,
        #[weak]
        forward_btn,
        move |wv| {
            if let Some(uri) = wv.uri() {
                title_widget.set_subtitle(&uri);
            }
            back_btn.set_sensitive(wv.can_go_back());
            forward_btn.set_sensitive(wv.can_go_forward());
        }
    ));

    webview.connect_load_changed(clone!(
        #[weak]
        back_btn,
        #[weak]
        forward_btn,
        move |wv, _event| {
            back_btn.set_sensitive(wv.can_go_back());
            forward_btn.set_sensitive(wv.can_go_forward());
        }
    ));
}

pub(crate) fn connect_new_window_requests(webview: &webkit::WebView) {
    webview.connect_create(|wv, action| {
        let request = action.request()?;
        let uri = request.uri().map(|g| g.to_string())?;

        let current = wv.uri().map(|g| g.to_string()).unwrap_or_default();
        if is_same_origin(&current, &uri) {
            wv.load_uri(&uri);
        } else {
            hand_off(wv, &uri, false);
        }
        None
    });
}

#[derive(Debug, PartialEq, Eq)]
enum Handoff {
    /// Web and mail links go to the system browser or mail client.
    Open,
    /// Another app's scheme (tel:, zoommtg:, spotify:) opens only after the
    /// person confirms, since the page chose it.
    Ask,
    /// Local files and script or inline documents never leave the webapp.
    Refuse,
}

fn handoff_for(uri: &str) -> Handoff {
    let Ok(url) = url::Url::parse(uri) else {
        return Handoff::Refuse;
    };
    match url.scheme() {
        "http" | "https" | "mailto" => Handoff::Open,
        "file" | "javascript" | "data" | "blob" | "about" | "filesystem" | "view-source" => {
            Handoff::Refuse
        }
        _ => Handoff::Ask,
    }
}

/// Opens `uri` outside the webapp: a link a page opened in a new window, or one
/// the person chose from the context menu (`chosen`), where a local file of a
/// `file://` webapp may open too after confirmation.
pub(crate) fn hand_off(webview: &webkit::WebView, uri: &str, chosen: bool) {
    let handoff = match handoff_for(uri) {
        Handoff::Refuse
            if chosen
                && is_file_url(uri)
                && webview.uri().is_some_and(|page| is_file_url(&page)) =>
        {
            Handoff::Ask
        }
        handoff => handoff,
    };
    match handoff {
        Handoff::Open => launch(webview, uri),
        Handoff::Ask => {
            let dialog = crate::platform::dialogs::confirm_dialog_with_cancel_id(
                webview,
                &gettextrs::gettext("Open in Another Application?"),
                uri,
                "cancel",
                &gettextrs::gettext("Cancel"),
                "open",
                &gettextrs::gettext("Open"),
            );
            let webview_ref = webview.downgrade();
            let uri = uri.to_string();
            dialog.choose(move |response| {
                if response == "open"
                    && let Some(webview) = webview_ref.upgrade()
                {
                    launch(&webview, &uri);
                }
            });
        }
        Handoff::Refuse => log::warn!("Refusing to open {uri} outside the webapp"),
    }
}

fn is_file_url(uri: &str) -> bool {
    url::Url::parse(uri).is_ok_and(|url| url.scheme() == "file")
}

fn launch(webview: &webkit::WebView, uri: &str) {
    let window = webview.root().and_downcast::<gtk::Window>();
    let web_link = url::Url::parse(uri).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
    let webview_ref = webview.downgrade();
    let target = uri.to_string();
    gtk::UriLauncher::new(uri).launch(window.as_ref(), None::<&gio::Cancellable>, move |result| {
        let Err(err) = result else {
            return;
        };
        // A chooser the person closed is an answer, not a missing browser.
        if err.matches(gtk::DialogError::Dismissed) || err.matches(gio::IOErrorEnum::Cancelled) {
            return;
        }
        log::warn!("Failed to open {target} in its default handler: {err}");
        // With no system browser, a web link still opens here.
        if let Some(webview) = webview_ref.upgrade().filter(|_| web_link) {
            webview.load_uri(&target);
        }
    });
}

fn is_same_origin(current: &str, target: &str) -> bool {
    let Ok(current) = url::Url::parse(current) else {
        // No origin context → treat as same-origin to preserve current behaviour for
        // about:blank, data: URIs and pre-load callbacks.
        return true;
    };
    let Ok(target) = url::Url::parse(target) else {
        return true;
    };
    let (Some(current), Some(target)) = (creator_url(current), creator_url(target)) else {
        return false;
    };

    current.scheme() == target.scheme()
        && current.host_str() == target.host_str()
        && current.port_or_known_default() == target.port_or_known_default()
}

/// A page shows its own attachments and print previews as `blob:<origin>/<id>`,
/// which belong to the origin that created them.
fn creator_url(url: url::Url) -> Option<url::Url> {
    if url.scheme() == "blob" {
        url::Url::parse(url.path()).ok()
    } else {
        Some(url)
    }
}

#[cfg(test)]
mod tests {
    use super::{Handoff, handoff_for, is_same_origin};

    #[test]
    fn same_host_and_scheme_is_same_origin() {
        assert!(is_same_origin(
            "https://example.com/page",
            "https://example.com/other",
        ));
    }

    #[test]
    fn different_host_is_cross_origin() {
        assert!(!is_same_origin(
            "https://example.com/page",
            "https://attacker.com/page",
        ));
    }

    #[test]
    fn different_scheme_is_cross_origin() {
        assert!(!is_same_origin(
            "https://example.com/page",
            "http://example.com/page",
        ));
    }

    #[test]
    fn different_port_is_cross_origin() {
        assert!(!is_same_origin(
            "https://example.com/page",
            "https://example.com:8443/page",
        ));
    }

    #[test]
    fn handoff_by_scheme() {
        for uri in [
            "https://other.example/",
            "http://other.example/",
            "mailto:a@b.example",
        ] {
            assert_eq!(handoff_for(uri), Handoff::Open, "{uri}");
        }
        for uri in [
            "tel:+5511999999999",
            "zoommtg://zoom.us/join",
            "ssh://host.example",
        ] {
            assert_eq!(handoff_for(uri), Handoff::Ask, "{uri}");
        }
        for uri in [
            "file:///home/user/run.sh",
            "javascript:alert(1)",
            "data:text/html,x",
            "blob:https://a.example/1",
            "not a uri",
        ] {
            assert_eq!(handoff_for(uri), Handoff::Refuse, "{uri}");
        }
    }

    #[test]
    fn blob_takes_its_creator_origin() {
        for (current, target, same) in [
            ("https://a.test/chat", "blob:https://a.test/1", true),
            ("https://a.test/chat", "blob:https://b.test/1", false),
            ("https://a.test/chat", "blob:null/1", false),
            ("https://a.test/chat", "data:text/html,x", false),
            ("blob:https://a.test/1", "https://a.test/other", true),
            ("blob:https://a.test/1", "blob:https://a.test/2", true),
            ("blob:https://a.test/1", "https://b.test/", false),
        ] {
            assert_eq!(
                is_same_origin(current, target),
                same,
                "{current} -> {target}"
            );
        }
    }

    #[test]
    fn missing_current_origin_treated_as_same() {
        // about:blank / first load callbacks must not be hijacked
        assert!(is_same_origin("", "https://example.com/page"));
    }
}
