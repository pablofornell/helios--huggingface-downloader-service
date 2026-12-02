//! Links that leave the app: only plain `https://huggingface.co/...` goes to the system browser.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use url::{Host, Url};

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

/// Opens `url` in the system browser if the rule and the rate limit allow it.
/// The launch runs on its own thread because the opener waits for the helper program.
/// Returns whether a launch was started.
pub fn open_in_browser(url: &Url, limit: &RateLimit) -> bool {
    if !is_huggingface(url) || !limit.allow(Instant::now()) {
        return false;
    }
    // `Url::as_str` is the serialized form: it starts with `https:` and has no spaces.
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
            &limit
        ));
        assert!(limit.allow(Instant::now()));
    }
}
