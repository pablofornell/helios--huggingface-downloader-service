//! Quick "is anything listening there" probe used before navigating to the server.

use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use url::Url;

/// Upper bound for the whole probe, name lookup included.
pub const TIMEOUT: Duration = Duration::from_secs(4);

/// Tries a TCP connect to the host and port of `server`, within [`TIMEOUT`].
/// Blocking: call it off the main thread (e.g. from `spawn_blocking`).
pub fn check(server: &Url) -> Result<(), String> {
    let server = server.clone();
    let (tx, rx) = mpsc::channel();
    // The lookup is blocking and has no timeout of its own, so it runs in a thread we can
    // stop waiting for.
    std::thread::spawn(move || {
        let _ = tx.send(connect(&server, Instant::now() + TIMEOUT));
    });
    rx.recv_timeout(TIMEOUT)
        .unwrap_or_else(|_| Err("timed out".into()))
}

fn connect(server: &Url, deadline: Instant) -> Result<(), String> {
    let addrs: Vec<SocketAddr> = server.socket_addrs(|| None).map_err(|e| e.to_string())?;
    let mut last = String::from("no address");
    for addr in addrs {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out".into());
        }
        match TcpStream::connect_timeout(&addr, left) {
            Ok(_) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn connects_to_a_listener() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "http://127.0.0.1:{}",
            l.local_addr().unwrap().port()
        ))
        .unwrap();
        assert!(check(&url).is_ok());
    }

    #[test]
    fn refused_when_nothing_listens() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        assert!(check(&url).is_err());
    }
}
