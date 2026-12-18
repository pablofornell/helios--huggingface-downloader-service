//! Links that leave the app: only plain `https://huggingface.co/...` and the download links
//! of the saved server go to the system browser.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use url::{Host, Url};

use crate::server_url::same_origin;

/// At most one browser launch per this interval, so a page cannot spam the desktop.
const MIN_INTERVAL: Duration = Duration::from_secs(1);

/// Whether `url` may be handed to the system browser: `https`, host exactly
/// `huggingface.co` (no subdomain, no trailing dot), default port, no user info.
pub fn is_huggingface(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(url.host(), Some(Host::Domain("huggingface.co")))
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

/// Whether `url` is a download link of the saved server. Such a link needs no login, so the
/// system browser can use it, with its own list of downloads and its own resume.
pub fn is_download(url: &Url, server: Option<&Url>) -> bool {
    server.is_some_and(|s| same_origin(url, s))
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with("/api/download/")
}

/// Allows one event per [`MIN_INTERVAL`].
pub struct RateLimit {
    last: Mutex<Option<Instant>>,
}

impl RateLimit {
    pub const fn new() -> Self {
        Self {
            last: Mutex::new(None),
        }
    }

    /// True (and the slot is taken) when the last allowed event is old enough.
    pub fn allow(&self, now: Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        match *last {
            Some(prev) if now.saturating_duration_since(prev) < MIN_INTERVAL => false,
            _ => {
                *last = Some(now);
                true
            }
        }
    }
}

/// Opens `url` in the system browser if a rule and the rate limit allow it.
/// The launch runs on its own thread because the opener waits for the helper program.
/// Returns whether a launch was started.
pub fn open_in_browser(url: &Url, server: Option<&Url>, limit: &RateLimit) -> bool {
    if !(is_huggingface(url) || is_download(url, server)) || !limit.allow(Instant::now()) {
        return false;
    }
    // `Url::as_str` is the serialized form: it starts with `http` and has no spaces.
    let target = url.as_str().to_owned();
    std::thread::spawn(move || {
        if let Err(e) = tauri_plugin_opener::open_url(&target, None::<&str>) {
            eprintln!("hgds-desktop: could not open the browser: {e}");
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hf(s: &str) -> bool {
        is_huggingface(&Url::parse(s).unwrap())
    }

    #[test]
    fn accepts_plain_huggingface_urls() {
        assert!(hf("https://huggingface.co/"));
        assert!(hf("https://huggingface.co/meta-llama/Llama-3?x=1#files"));
        assert!(hf("https://HuggingFace.CO/models"));
        assert!(hf("https://huggingface.co:443/models"));
    }

    #[test]
    fn rejects_other_hosts() {
        for s in [
            "https://www.huggingface.co/",
            "https://hub.huggingface.co/",
            "https://huggingface.co.evil.example/",
            "https://evilhuggingface.co/",
            "https://huggingface.com/",
            "https://huggingface.co./",
            "https://hugg\u{131}ngface.co/",
            "https://huggingface.co%2eevil.example/",
            "https://127.0.0.1/",
            "https://[::1]/",
        ] {
            assert!(!hf(s), "{s}");
        }
    }

    #[test]
    fn rejects_other_schemes_ports_and_user_info() {
        for s in [
            "http://huggingface.co/",
            "ftp://huggingface.co/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "https://huggingface.co:8443/",
            "https://huggingface.co:80/",
            "https://user@huggingface.co/",
            "https://user:pw@huggingface.co/",
            "https://:pw@huggingface.co/",
            "https://evil.example@huggingface.co.evil.example/",
            "https://huggingface.co@evil.example/",
            "https://huggingface.co:pw@evil.example/",
        ] {
            assert!(!hf(s), "{s}");
        }
    }

    #[test]
    fn only_downloads_of_the_saved_server() {
        let server = Url::parse("http://nas.lan:8750").unwrap();
        let ok = |s: &str| is_download(&Url::parse(s).unwrap(), Some(&server));
        assert!(ok("http://nas.lan:8750/api/download/abc/model.tar"));
        for s in [
            "http://nas.lan:8750/",
            "http://nas.lan:8750/api/jobs",
            "http://nas.lan:8750/api/download/../jobs",
            "http://nas.lan/api/download/abc/model.tar",
            "https://nas.lan:8750/api/download/abc/model.tar",
            "http://evil.example/api/download/abc/model.tar",
            "http://nas.lan:8750@evil.example/api/download/abc/x",
            "http://user@nas.lan:8750/api/download/abc/x",
            "file:///api/download/abc/x",
        ] {
            assert!(!ok(s), "{s}");
        }
        let link = Url::parse("http://nas.lan:8750/api/download/abc/x").unwrap();
        assert!(!is_download(&link, None));
    }

    #[test]
    fn rate_limit_allows_one_per_interval() {
        let limit = RateLimit::new();
        let t0 = Instant::now();
        assert!(limit.allow(t0));
        assert!(!limit.allow(t0));
        assert!(!limit.allow(t0 + Duration::from_millis(999)));
        assert!(limit.allow(t0 + Duration::from_millis(1000)));
        assert!(!limit.allow(t0 + Duration::from_millis(1500)));
        assert!(limit.allow(t0 + Duration::from_millis(2000)));
    }

    #[test]
    fn denied_urls_do_not_use_the_rate_limit_slot() {
        let limit = RateLimit::new();
        assert!(!open_in_browser(
            &Url::parse("http://huggingface.co/").unwrap(),
            None,
            &limit
        ));
        assert!(limit.allow(Instant::now()));
    }
}
