//! Checks that a server address belongs to an HGDS server, before navigating to it.
//!
//! The check is `GET {origin}/api/health`, which must answer 200 with JSON that has
//! `"status": "ok"` and a `"version"` string. A bare TCP connect is not enough: a server
//! that accepts the connection and drops it would leave the window on a blank error page.

use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::LOCATION;
use reqwest::redirect::Policy;
use url::Url;

use crate::server_url::{describe_target, same_origin};

/// Upper bound for the whole check: name lookup, connection, TLS, request and body.
pub const TIMEOUT: Duration = Duration::from_secs(4);

/// The health answer is a few dozen bytes. More than this is not an HGDS server.
const MAX_BODY: u64 = 4096;

/// Why the address was not accepted.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Nothing answered: refused, no route, unknown name.
    Unreachable(String),
    /// A connection was made but the answer did not complete in time.
    Timeout,
    /// The HTTPS certificate is not trusted (self-signed, expired, wrong name...).
    Certificate,
    /// Something answered, but not like HGDS: wrong status, not JSON, dropped connection.
    NotHgds,
    /// The server sent the client to another origin (`http://host`, `https://host`...).
    Redirect(String),
}

impl Failure {
    /// Value of the `error` parameter of the setup page for this failure.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable(_) => "unreachable",
            Self::Timeout => "timeout",
            Self::Certificate => "certificate",
            Self::NotHgds => "not-hgds",
            Self::Redirect(_) => "redirect",
        }
    }

    /// Message for the user; the setup page shows the same text for the same `code`.
    pub fn message(&self, origin: &str) -> String {
        match self {
            Self::Unreachable(_) => format!(
                "Could not reach {origin}. Check that it is running and that you are on the same network, or enter a different address."
            ),
            Self::Timeout => format!(
                "{origin} did not answer in time. Check that it is the HGDS server, that it is running and that you are on the same network, or enter a different address."
            ),
            Self::Certificate => format!(
                "{origin} uses a certificate that this computer does not trust, for example a self-signed one. Use an address with a trusted certificate."
            ),
            Self::NotHgds => format!(
                "{origin} answered, but it is not an HGDS server. Check the address and the port."
            ),
            Self::Redirect(to) => format!(
                "The server sent the app to a different address: {to}. Enter that address if you trust it."
            ),
        }
    }
}

/// Asks `server` (an origin) for its health, within [`TIMEOUT`].
/// Blocking: call it off the main thread (e.g. from `spawn_blocking`).
pub fn check(server: &Url) -> Result<(), Failure> {
    let server = server.clone();
    let (tx, rx) = mpsc::channel();
    // A thread of our own, so that the HTTP client never runs inside the caller's
    // async runtime and we can stop waiting even if it hangs.
    std::thread::spawn(move || {
        let _ = tx.send(probe(&server));
    });
    rx.recv_timeout(TIMEOUT).unwrap_or(Err(Failure::Timeout))
}

fn probe(server: &Url) -> Result<(), Failure> {
    let client = Client::builder()
        // A redirect is never followed: the window would be denied there anyway.
        .redirect(Policy::none())
        .timeout(TIMEOUT)
        // A LAN server is contacted directly, as the web view does.
        .no_proxy()
        .user_agent(concat!("hgds-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| Failure::Unreachable(e.to_string()))?;
    let health = server.join("/api/health").expect("static path");
    let response = client
        .get(health)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(classify)?;

    let status = response.status();
    if status.is_redirection() {
        return Err(redirect_failure(server, &response));
    }
    if status != reqwest::StatusCode::OK {
        return Err(Failure::NotHgds);
    }
    let mut body = Vec::new();
    response
        .take(MAX_BODY + 1)
        .read_to_end(&mut body)
        .map_err(|e| {
            if is_timeout_io(&e) {
                Failure::Timeout
            } else {
                Failure::NotHgds
            }
        })?;
    if body.len() as u64 > MAX_BODY || !is_health(&body) {
        return Err(Failure::NotHgds);
    }
    Ok(())
}

/// The failure for a 3xx answer: another origin is named, anything else is not HGDS.
fn redirect_failure(server: &Url, response: &reqwest::blocking::Response) -> Failure {
    let target = response
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| server.join(v).ok());
    match target {
        Some(to) if !same_origin(&to, server) => Failure::Redirect(describe_target(&to)),
        _ => Failure::NotHgds,
    }
}

/// `{"status":"ok","version":"..."}`, the answer documented in docs/api.md.
fn is_health(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body).is_ok_and(|v| {
        v.get("status").and_then(|s| s.as_str()) == Some("ok")
            && v.get("version").is_some_and(serde_json::Value::is_string)
    })
}

fn classify(e: reqwest::Error) -> Failure {
    if e.is_timeout() {
        return Failure::Timeout;
    }
    let chain = error_chain(&e);
    if is_certificate_error(&chain) {
        return Failure::Certificate;
    }
    if e.is_connect() {
        return Failure::Unreachable(chain);
    }
    // Connected, then the connection broke or the answer was not HTTP.
    Failure::NotHgds
}

/// All messages of an error and its causes, `: ` separated.
fn error_chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        text.push_str(": ");
        text.push_str(&s.to_string());
        source = s.source();
    }
    text
}

/// rustls and the platform verifier both say "certificate" (`invalid peer certificate: ...`).
fn is_certificate_error(chain: &str) -> bool {
    let chain = chain.to_ascii_lowercase();
    chain.contains("certificate") || chain.contains("unknownissuer")
}

/// A read that ran into the client's overall time limit.
fn is_timeout_io(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::TimedOut
        || e.get_ref()
            .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
            .is_some_and(reqwest::Error::is_timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_url::origin_string;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    const HEALTH: &str = r#"{"status":"ok","version":"0.1.0"}"#;

    /// A throwaway server: runs `handler` for every connection, counts them and keeps
    /// the first request line it saw.
    struct Stub {
        url: Url,
        hits: Arc<AtomicUsize>,
        first_line: Arc<std::sync::Mutex<String>>,
    }

    fn stub(handler: impl Fn(TcpStream) + Send + Sync + 'static) -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let first_line = Arc::new(std::sync::Mutex::new(String::new()));
        let (h, f) = (hits.clone(), first_line.clone());
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                h.fetch_add(1, Ordering::SeqCst);
                let handler = handler.clone();
                let f = f.clone();
                std::thread::spawn(move || {
                    if let Some(line) = read_head(&conn) {
                        let mut first = f.lock().unwrap();
                        if first.is_empty() {
                            *first = line;
                        }
                    }
                    handler(conn);
                });
            }
        });
        Stub {
            url,
            hits,
            first_line,
        }
    }

    /// Reads up to the end of the request head; returns the request line.
    fn read_head(mut conn: &TcpStream) -> Option<String> {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if conn.read(&mut byte).ok()? == 0 {
                return None;
            }
            head.push(byte[0]);
        }
        String::from_utf8_lossy(&head)
            .lines()
            .next()
            .map(str::to_string)
    }

    fn reply(mut conn: TcpStream, status: &str, headers: &str, body: &str) {
        let _ = write!(
            conn,
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    fn json_server(body: &'static str) -> Stub {
        stub(move |c| reply(c, "200 OK", "Content-Type: application/json\r\n", body))
    }

    #[test]
    fn accepts_the_health_answer_and_asks_the_right_path() {
        let s = json_server(HEALTH);
        assert_eq!(check(&s.url), Ok(()));
        assert_eq!(*s.first_line.lock().unwrap(), "GET /api/health HTTP/1.1");
    }

    #[test]
    fn accepts_extra_fields() {
        let s = json_server(r#"{"status":"ok","version":"2.0.0","extra":[1]}"#);
        assert_eq!(check(&s.url), Ok(()));
    }

    #[test]
    fn a_dropped_connection_is_not_hgds() {
        let s = stub(drop);
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
    }

    #[test]
    fn a_half_answer_is_not_hgds() {
        let s = stub(|mut c| {
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n{\"sta");
        });
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
    }

    #[test]
    fn a_page_that_is_not_json_is_not_hgds() {
        let s = stub(|c| {
            reply(
                c,
                "200 OK",
                "Content-Type: text/html\r\n",
                "<html>hi</html>",
            )
        });
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
    }

    #[test]
    fn other_json_is_not_hgds() {
        for body in [
            r#"{"status":"ok"}"#,
            r#"{"status":"ok","version":1}"#,
            r#"{"status":"error","version":"0.1.0"}"#,
            r#"{"status":true,"version":"0.1.0"}"#,
            r#"["ok"]"#,
            "null",
            "",
        ] {
            let s = json_server(body);
            assert_eq!(check(&s.url), Err(Failure::NotHgds), "{body}");
        }
    }

    #[test]
    fn a_status_other_than_200_is_not_hgds() {
        for status in [
            "404 Not Found",
            "401 Unauthorized",
            "500 Internal Server Error",
        ] {
            let s = stub(move |c| reply(c, status, "", HEALTH));
            assert_eq!(check(&s.url), Err(Failure::NotHgds), "{status}");
        }
    }

    #[test]
    fn an_oversized_body_is_not_hgds() {
        let pad = " ".repeat(10_000);
        let body: &'static str = Box::leak(format!("{HEALTH}{pad}").into_boxed_str());
        let s = json_server(body);
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
    }

    #[test]
    fn an_endless_body_is_cut_off() {
        let s = stub(|mut c| {
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let chunk = [b' '; 8192];
            while c.write_all(&chunk).is_ok() {}
        });
        let start = Instant::now();
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_redirect_to_another_origin_is_named_and_not_followed() {
        let other = json_server(HEALTH);
        let to = format!("{}/x", other.url);
        let s = stub(move |c| reply(c, "302 Found", &format!("Location: {to}\r\n"), ""));
        let expected = origin_string(&other.url);
        assert_eq!(check(&s.url), Err(Failure::Redirect(expected)));
        assert_eq!(
            other.hits.load(Ordering::SeqCst),
            0,
            "redirect was followed"
        );
    }

    #[test]
    fn a_redirect_to_another_scheme_is_named() {
        let s = stub(|c| {
            reply(
                c,
                "301 Moved Permanently",
                "Location: https://hgds.example/api/health\r\n",
                "",
            )
        });
        assert_eq!(
            check(&s.url),
            Err(Failure::Redirect("https://hgds.example".into()))
        );
    }

    #[test]
    fn a_redirect_to_a_relative_path_on_the_same_origin_is_not_hgds() {
        let s = stub(|c| reply(c, "307 Temporary Redirect", "Location: /login\r\n", ""));
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
        assert_eq!(s.hits.load(Ordering::SeqCst), 1, "redirect was followed");
    }

    #[test]
    fn a_redirect_without_a_usable_location_is_not_hgds() {
        let s = stub(|c| reply(c, "302 Found", "", ""));
        assert_eq!(check(&s.url), Err(Failure::NotHgds));
    }

    #[test]
    fn refused_when_nothing_listens() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        assert!(matches!(check(&url), Err(Failure::Unreachable(_))));
    }

    #[test]
    fn a_server_that_never_answers_times_out_in_four_seconds() {
        let s = stub(|c| {
            std::thread::sleep(Duration::from_secs(30));
            drop(c);
        });
        let start = Instant::now();
        assert_eq!(check(&s.url), Err(Failure::Timeout));
        let took = start.elapsed();
        assert!(took >= Duration::from_secs(3), "{took:?}");
        assert!(took < Duration::from_secs(6), "{took:?}");
    }

    #[test]
    fn a_slowly_dripping_body_hits_the_total_limit() {
        let s = stub(|mut c| {
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n");
            for _ in 0..1000 {
                if c.write_all(b" ").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let start = Instant::now();
        assert_eq!(check(&s.url), Err(Failure::Timeout));
        assert!(start.elapsed() < Duration::from_secs(6));
    }

    #[test]
    fn https_to_a_plain_http_server_fails() {
        let s = json_server(HEALTH);
        let url = Url::parse(&s.url.as_str().replace("http://", "https://")).unwrap();
        assert!(check(&url).is_err());
    }

    #[test]
    fn certificate_errors_are_recognised() {
        for text in [
            "error sending request: client error (Connect): invalid peer certificate: UnknownIssuer",
            "invalid peer certificate: Expired",
            "invalid peer certificate: NotValidForName",
            "received fatal alert: BadCertificate",
        ] {
            assert!(is_certificate_error(text), "{text}");
        }
        for text in [
            "Connection refused (os error 111)",
            "dns error: failed to lookup address information",
            "connection closed before message completed",
        ] {
            assert!(!is_certificate_error(text), "{text}");
        }
    }

    #[test]
    fn every_failure_has_a_code_and_a_message() {
        for (f, code) in [
            (Failure::Unreachable("x".into()), "unreachable"),
            (Failure::Timeout, "timeout"),
            (Failure::Certificate, "certificate"),
            (Failure::NotHgds, "not-hgds"),
            (Failure::Redirect("http://a.lan".into()), "redirect"),
        ] {
            assert_eq!(f.code(), code);
            assert!(f.message("http://hgds.lan").contains(match f {
                Failure::Redirect(_) => "http://a.lan",
                _ => "http://hgds.lan",
            }));
        }
    }
}
