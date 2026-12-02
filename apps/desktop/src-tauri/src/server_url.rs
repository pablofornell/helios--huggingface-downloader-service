//! Validation and normalization of the HGDS server address typed by the user.

use std::fmt;

use url::Url;

/// Longest address accepted, in bytes.
const MAX_LEN: usize = 2048;

/// Why an address was rejected. `Display` is shown to the user as is.
#[derive(Debug, PartialEq, Eq)]
pub enum ServerUrlError {
    Empty,
    TooLong,
    Invalid,
    UnsupportedScheme,
    HasCredentials,
    ReservedHost,
}

impl fmt::Display for ServerUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "Enter the address of your HGDS server.",
            Self::TooLong => "That address is too long.",
            Self::Invalid => "That does not look like a valid address. Try something like http://192.168.1.20:8080.",
            Self::UnsupportedScheme => "Only http:// and https:// addresses are supported.",
            Self::HasCredentials => "Remove the user name and password from the address.",
            Self::ReservedHost => "That address is reserved for the app itself. Enter the address of your HGDS server.",
        })
    }
}

/// Parses `input` and returns the server origin (scheme, host and port, path `/`).
///
/// Only `http` and `https` are accepted and credentials are refused. Path, query and
/// fragment are dropped. An address without a scheme is read as `http://`, which is
/// what a LAN server usually is.
pub fn normalize(input: &str) -> Result<Url, ServerUrlError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(ServerUrlError::Empty);
    }
    if input.len() > MAX_LEN {
        return Err(ServerUrlError::TooLong);
    }
    // The url crate silently drops tabs and newlines; refuse them instead.
    if input.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ServerUrlError::Invalid);
    }
    let with_scheme;
    let candidate = if input.contains("://") {
        input
    } else {
        with_scheme = format!("http://{input}");
        &with_scheme
    };
    let parsed = Url::parse(candidate).map_err(|_| ServerUrlError::Invalid)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ServerUrlError::UnsupportedScheme);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ServerUrlError::HasCredentials);
    }
    let Some(host) = parsed.host_str() else {
        return Err(ServerUrlError::Invalid);
    };
    // On Windows and Android the app's own pages are served from `tauri.localhost`. A
    // server there would count as a local page and get the app's commands.
    let host = host.trim_end_matches('.');
    if host == "tauri.localhost" || host.ends_with(".tauri.localhost") {
        return Err(ServerUrlError::ReservedHost);
    }
    // Rebuild from the origin so path, query and fragment cannot survive.
    Url::parse(&parsed.origin().ascii_serialization()).map_err(|_| ServerUrlError::Invalid)
}

/// What to call a refused address in a message: its origin, or just the scheme for
/// URLs that have none (`file:`, `data:`, ...).
pub fn describe_target(url: &Url) -> String {
    match url.scheme() {
        "http" | "https" => origin_string(url),
        scheme => format!("{scheme}:"),
    }
}

/// The origin as stored and shown: no trailing slash.
pub fn origin_string(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// Whether two URLs share scheme, host and port. `Url::origin` is opaque for
/// non-special schemes such as `tauri://`, so it cannot be compared directly.
pub fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(input: &str) -> String {
        origin_string(&normalize(input).unwrap_or_else(|e| panic!("{input}: {e:?}")))
    }

    #[test]
    fn accepts_http_and_https() {
        assert_eq!(ok("http://192.168.1.20:8080"), "http://192.168.1.20:8080");
        assert_eq!(ok("https://hgds.lan"), "https://hgds.lan");
    }

    #[test]
    fn normalizes_to_origin() {
        assert_eq!(
            ok("  http://Hgds.LAN:8080/app/page?x=1#frag  "),
            "http://hgds.lan:8080"
        );
        assert_eq!(ok("http://hgds.lan:80/"), "http://hgds.lan");
        assert_eq!(ok("https://hgds.lan:443"), "https://hgds.lan");
        assert_eq!(ok("https://hgds.lan:80"), "https://hgds.lan:80");
        assert_eq!(ok("http://[::1]:3000/x"), "http://[::1]:3000");
    }

    #[test]
    fn assumes_http_without_scheme() {
        assert_eq!(ok("192.168.1.20:8080"), "http://192.168.1.20:8080");
        assert_eq!(ok("hgds.lan"), "http://hgds.lan");
    }

    #[test]
    fn rejects_empty_and_garbage() {
        assert_eq!(normalize(""), Err(ServerUrlError::Empty));
        assert_eq!(normalize("   "), Err(ServerUrlError::Empty));
        assert_eq!(normalize("http://"), Err(ServerUrlError::Invalid));
        assert_eq!(
            normalize("http://exa mple.com"),
            Err(ServerUrlError::Invalid)
        );
        assert_eq!(normalize("http://host:99999"), Err(ServerUrlError::Invalid));
        assert_eq!(normalize("http://ho\nst"), Err(ServerUrlError::Invalid));
    }

    #[test]
    fn rejects_other_schemes() {
        for s in [
            "ftp://hgds.lan",
            "file:///etc/passwd",
            "javascript://%0Aalert(1)",
            "tauri://localhost",
            "ws://hgds.lan",
        ] {
            assert_eq!(normalize(s), Err(ServerUrlError::UnsupportedScheme), "{s}");
        }
        // No "://": read as http://javascript:alert(1), whose port is invalid.
        assert_eq!(
            normalize("javascript:alert(1)"),
            Err(ServerUrlError::Invalid)
        );
        assert!(normalize("data:text/html,hi").is_err());
    }

    #[test]
    fn rejects_credentials() {
        for s in [
            "http://user@hgds.lan",
            "http://user:pw@hgds.lan",
            "https://:pw@hgds.lan",
        ] {
            assert_eq!(normalize(s), Err(ServerUrlError::HasCredentials), "{s}");
        }
    }

    #[test]
    fn rejects_the_apps_own_host() {
        for s in [
            "tauri.localhost",
            "http://tauri.localhost",
            "https://tauri.localhost:8443/x",
            "http://TAURI.LOCALHOST",
            "http://tauri.localhost.",
            "http://a.tauri.localhost",
            "http://a.b.tauri.localhost:80",
            "tauri.localhost:3000",
        ] {
            assert_eq!(normalize(s), Err(ServerUrlError::ReservedHost), "{s}");
        }
        // Only that exact name and its subdomains.
        for s in [
            "http://mytauri.localhost",
            "http://tauri.localhost.example",
            "http://tauri-localhost",
            "http://localhost",
            "http://tauri.local",
        ] {
            assert!(normalize(s).is_ok(), "{s}");
        }
    }

    #[test]
    fn describes_refused_targets() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert_eq!(
            describe_target(&u("https://a.lan:8443/x?y")),
            "https://a.lan:8443"
        );
        assert_eq!(describe_target(&u("file:///etc/passwd")), "file:");
        assert_eq!(describe_target(&u("data:text/html,x")), "data:");
    }

    #[test]
    fn rejects_overlong() {
        let long = format!("http://{}.lan", "a".repeat(MAX_LEN));
        assert_eq!(normalize(&long), Err(ServerUrlError::TooLong));
    }

    #[test]
    fn same_origin_compares_scheme_host_port() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(same_origin(&u("http://a.lan/x"), &u("http://a.lan:80/y")));
        assert!(same_origin(
            &u("tauri://localhost/index.html"),
            &u("tauri://localhost/")
        ));
        assert!(!same_origin(&u("http://a.lan"), &u("https://a.lan")));
        assert!(!same_origin(&u("http://a.lan"), &u("http://a.lan:81")));
        assert!(!same_origin(&u("http://a.lan"), &u("http://b.lan")));
        assert!(!same_origin(
            &u("http://a.lan"),
            &u("http://a.lan.evil.com")
        ));
    }
}
