use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, RequestBuilder, ResponseExt};

#[derive(Debug, Clone)]
pub struct RequestHeaders {
    user_agent: String,
    accept: String,
}

#[derive(Debug, Clone)]
pub struct ByteResponse {
    pub status: u16,
    pub final_url: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct StreamResponse {
    pub final_url: String,
}

impl RequestHeaders {
    pub fn browser() -> Self {
        Self {
            user_agent:
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/120 Safari/537.36"
                    .to_string(),
            accept: "text/html,application/xhtml+xml,application/xml;q=0.9,image/*,*/*;q=0.8"
                .to_string(),
        }
    }
}

/// # Errors
/// Fails when the request cannot be sent or the decoded body exceeds `max_bytes`.
pub fn http_get_bytes_capped(
    url: &str,
    headers: &RequestHeaders,
    max_bytes: u64,
    timeout: Duration,
) -> Result<ByteResponse> {
    let requested = parse(url)?;
    let mut response = request(&requested, headers, &[], timeout)
        .call()
        .with_context(|| format!("GET {url}"))?;
    let content_type = response
        .headers()
        .get("Content-Type")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned);
    let bytes = response
        .body_mut()
        .with_config()
        .limit(max_bytes)
        .read_to_vec()
        .with_context(|| format!("read {url}"))?;
    Ok(ByteResponse {
        status: response.status().as_u16(),
        final_url: final_url(&requested, &response),
        content_type,
        bytes,
    })
}

/// Follows up to 10 redirects, returns the answer reached even when it redirects again,
/// and leaves the body unread.
///
/// # Errors
/// Fails when no HTTP answer arrives within `timeout`, or a redirect names an address
/// that cannot be requested.
pub fn http_get_stream_with_extra_headers(
    url: &str,
    headers: &RequestHeaders,
    extra_headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<StreamResponse> {
    let requested = parse(url)?;
    let response = request(&requested, headers, extra_headers, timeout)
        .config()
        .max_redirects_will_error(false)
        .build()
        .call()
        .with_context(|| format!("GET {url}"))?;
    Ok(StreamResponse {
        final_url: final_url(&requested, &response),
    })
}

/// The url crate encodes what `http::Uri` refuses (spaces, IDN hosts).
fn parse(url: &str) -> Result<url::Url> {
    url::Url::parse(url).with_context(|| format!("Parse {url}"))
}

/// The address after redirects, with the requested fragment. ureq keeps every
/// hop as an `http::Uri`, which holds no fragment, so one a redirect names is
/// lost.
fn final_url(requested: &url::Url, response: &ureq::http::Response<ureq::Body>) -> String {
    let Ok(mut reached) = url::Url::parse(&response.get_uri().to_string()) else {
        return requested.to_string();
    };
    reached.set_fragment(requested.fragment());
    reached.into()
}

fn request(
    url: &url::Url,
    headers: &RequestHeaders,
    extra_headers: &[(&str, &str)],
    timeout: Duration,
) -> RequestBuilder<ureq::typestate::WithoutBody> {
    let mut request = agent()
        .get(url.as_str())
        .config()
        .timeout_global(Some(timeout))
        .build()
        .header("User-Agent", &headers.user_agent)
        .header("Accept", &headers.accept);
    for (name, value) in extra_headers {
        request = request.header(*name, *value);
    }
    request
}

/// One agent, so connections and TLS sessions are reused across requests.
/// Status codes are returned, not raised: callers decide what a 404 means.
fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .max_redirects(10)
            .http_status_as_error(false)
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .new_agent()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{ok_response, serve};

    /// Guards: hostile input: the only bound on page, manifest and icon bodies.
    #[test]
    fn body_over_cap_refused() {
        let url = serve(ok_response("text/plain", &[b'x'; 101]));
        let fetch = |max| {
            http_get_bytes_capped(
                &url,
                &RequestHeaders::browser(),
                max,
                Duration::from_secs(5),
            )
        };
        assert!(fetch(100).is_err());
        assert_eq!(fetch(101).unwrap().bytes.len(), 101);
    }

    /// Guards: persisted format: a browser-mode address is saved as `final_url`,
    /// so a hash route must survive a request that is not redirected.
    #[test]
    fn final_url_keeps_requested_fragment() {
        let url = serve(ok_response("text/html", b"ok"));
        let response = http_get_stream_with_extra_headers(
            &format!("{url}app#/home"),
            &RequestHeaders::browser(),
            &[],
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(response.final_url, format!("{url}app#/home"));
    }

    /// Spaces and other characters the url crate percent-encodes are sent, not
    /// refused before the request.
    #[test]
    fn unencoded_path_is_sent() {
        let url = serve(ok_response("text/plain", b"ok"));
        let response = http_get_bytes_capped(
            &format!("{url}a b"),
            &RequestHeaders::browser(),
            10,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(response.final_url, format!("{url}a%20b"));
    }

    /// Guards: regression: CDNs send manifests gzip-encoded unasked. The body is
    /// Python's `gzip.compress(b'{"name":"Example"}', mtime=0)`.
    #[test]
    fn gzip_body_decoded_before_cap() {
        const GZIP: [u8; 38] = [
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 202, 75, 204, 77, 85, 178, 82, 114, 173,
            72, 204, 45, 200, 73, 85, 170, 5, 0, 250, 1, 130, 43, 18, 0, 0, 0,
        ];
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            GZIP.len()
        )
        .into_bytes();
        response.extend_from_slice(&GZIP);
        let url = serve(response);
        let fetch = |max| {
            http_get_bytes_capped(
                &url,
                &RequestHeaders::browser(),
                max,
                Duration::from_secs(5),
            )
        };
        assert_eq!(fetch(18).unwrap().bytes, br#"{"name":"Example"}"#);
        assert!(fetch(17).is_err());
    }
}
