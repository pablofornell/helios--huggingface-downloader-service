//! Password login, in-memory sessions, login rate limiting and the
//! cross-origin request guard.
//!
//! Sessions live only in memory: restarting the server logs everyone out.
//! The rate limit keys on the TCP peer address; forwarding headers are
//! deliberately ignored because nothing here sits behind a trusted proxy.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Extension, Request, State};
use axum::http::header::{CONTENT_TYPE, COOKIE, HOST, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;

use crate::api::{ApiError, ApiJson, AppState, ErrorCode};
use crate::config::Secret;

pub const COOKIE_NAME: &str = "hgds_session";
pub const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_SESSIONS: usize = 256;
const MAX_TRACKED_ADDRESSES: usize = 4096;
const LOGIN_WINDOW: Duration = Duration::from_secs(60);
const LOGIN_MAX_ATTEMPTS: usize = 5;

type TokenKey = [u8; 32];

fn token_key(token: &str) -> TokenKey {
    Sha256::digest(token.as_bytes()).into()
}

/// Identifies the session of the current request (set by [`require_session`]).
#[derive(Clone, Copy)]
pub struct SessionKey(TokenKey);

/// Sessions and the login limiter. Shared through `AppState`.
pub struct Auth {
    password_hash: [u8; 32],
    session_ttl: Duration,
    sessions: Mutex<HashMap<TokenKey, Instant>>,
    limiter: Mutex<LoginLimiter>,
}

impl Auth {
    pub fn new(password: &Secret) -> Self {
        Self {
            password_hash: Sha256::digest(password.expose().as_bytes()).into(),
            session_ttl: SESSION_TTL,
            sessions: Mutex::new(HashMap::new()),
            limiter: Mutex::new(LoginLimiter::default()),
        }
    }

    /// Overrides the session lifetime (tests use a short one).
    pub fn with_session_ttl(mut self, ttl: Duration) -> Self {
        self.session_ttl = ttl;
        self
    }

    /// Constant-time comparison: both sides are hashed first so the length is not leaked either.
    fn password_matches(&self, candidate: &str) -> bool {
        let hash: [u8; 32] = Sha256::digest(candidate.as_bytes()).into();
        bool::from(hash.ct_eq(&self.password_hash))
    }

    /// Creates a session and returns its token (64 hex characters, 256 random bits).
    fn create_session(&self, now: Instant) -> String {
        let mut bytes = [0u8; 32];
        rand::fill(&mut bytes);
        let token = hex::encode(bytes);

        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, expires| *expires > now);
        if sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = sessions.iter().min_by_key(|(_, e)| **e).map(|(k, _)| *k)
        {
            sessions.remove(&oldest);
        }
        sessions.insert(token_key(&token), now + self.session_ttl);
        token
    }

    fn validate(&self, token: &str, now: Instant) -> Option<SessionKey> {
        let key = token_key(token);
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        match sessions.get(&key) {
            Some(expires) if *expires > now => Some(SessionKey(key)),
            Some(_) => {
                sessions.remove(&key);
                None
            }
            None => None,
        }
    }

    /// Whether the session still exists and has not expired. Event streams ask this.
    pub(crate) fn is_active(&self, key: SessionKey, now: Instant) -> bool {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.get(&key.0).is_some_and(|expires| *expires > now)
    }

    fn revoke(&self, key: SessionKey) {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key.0);
    }

    fn limiter(&self) -> std::sync::MutexGuard<'_, LoginLimiter> {
        self.limiter.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Counts login attempts per address in a sliding window. An attempt is
/// recorded *before* the password is checked, so parallel guesses cannot
/// slip past the limit; a successful login takes its attempt back.
#[derive(Default)]
struct LoginLimiter {
    attempts: HashMap<IpAddr, VecDeque<Instant>>,
}

impl LoginLimiter {
    /// Records an attempt, or returns the seconds to wait when the address is over its limit.
    fn begin(&mut self, ip: IpAddr, now: Instant) -> Result<(), u64> {
        if let Some(queue) = self.attempts.get_mut(&ip) {
            while queue
                .front()
                .is_some_and(|t| now.duration_since(*t) >= LOGIN_WINDOW)
            {
                queue.pop_front();
            }
            if queue.len() >= LOGIN_MAX_ATTEMPTS {
                let oldest = queue.front().copied().unwrap_or(now);
                let wait = (oldest + LOGIN_WINDOW).saturating_duration_since(now);
                let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
                return Err(secs.max(1));
            }
        } else if self.attempts.len() >= MAX_TRACKED_ADDRESSES {
            self.make_room(now);
        }
        self.attempts.entry(ip).or_default().push_back(now);
        Ok(())
    }

    /// Takes back the latest attempt of an address after a successful login.
    fn forgive(&mut self, ip: IpAddr) {
        if let Some(queue) = self.attempts.get_mut(&ip) {
            queue.pop_back();
            if queue.is_empty() {
                self.attempts.remove(&ip);
            }
        }
    }

    /// Drops expired entries, then the least recently active address if still full.
    fn make_room(&mut self, now: Instant) {
        self.attempts.retain(|_, q| {
            q.back()
                .is_some_and(|t| now.duration_since(*t) < LOGIN_WINDOW)
        });
        if self.attempts.len() >= MAX_TRACKED_ADDRESSES {
            let stalest = self
                .attempts
                .iter()
                .min_by_key(|(_, q)| q.back().copied())
                .map(|(ip, _)| *ip);
            if let Some(ip) = stalest {
                self.attempts.remove(&ip);
            }
        }
    }
}

/// IPv4-mapped IPv6 becomes IPv4, and IPv6 is keyed by its /64 so rotating
/// through a single prefix does not reset the limit.
fn limiter_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let mut octets = v6.octets();
                octets[8..].fill(0);
                IpAddr::V6(Ipv6Addr::from(octets))
            }
        },
    }
}

// ---- cookies ----

fn session_cookie(token: &str, ttl: Duration) -> String {
    format!(
        "{COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
        ttl.as_secs()
    )
}

fn clearing_cookie() -> String {
    format!("{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(k, v)| (k == name).then_some(v))
}

fn with_cookie(mut response: Response, cookie: &str) -> Response {
    if let Ok(v) = HeaderValue::from_str(cookie) {
        response.headers_mut().append(SET_COOKIE, v);
    }
    response
}

// ---- handlers and middleware ----

#[derive(Deserialize)]
pub struct LoginBody {
    password: String,
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<ApiJson<LoginBody>, ApiError>,
) -> Result<Response, ApiError> {
    // The message of the parser can repeat the body, with the password.
    let ApiJson(body) = body.map_err(|e| ApiError::new(e.code, "The login request is invalid."))?;
    let ip = limiter_key(peer.ip());
    if let Err(wait) = state.auth.limiter().begin(ip, Instant::now()) {
        return Err(ApiError::new(
            ErrorCode::RateLimited,
            "Too many login attempts. Try again later.",
        )
        .with_retry_after(wait));
    }
    if !state.auth.password_matches(&body.password) {
        return Err(ApiError::new(
            ErrorCode::InvalidPassword,
            "The password is wrong.",
        ));
    }
    state.auth.limiter().forgive(ip);
    let token = state.auth.create_session(Instant::now());
    Ok(with_cookie(
        StatusCode::NO_CONTENT.into_response(),
        &session_cookie(&token, state.auth.session_ttl),
    ))
}

/// Ends the session of the request (a session is required to reach it).
pub async fn logout(
    State(state): State<AppState>,
    Extension(key): Extension<SessionKey>,
) -> Response {
    state.auth.revoke(key);
    with_cookie(StatusCode::NO_CONTENT.into_response(), &clearing_cookie())
}

/// Rejects requests without a valid session cookie.
pub async fn require_session(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let key = cookie_value(req.headers(), COOKIE_NAME)
        .and_then(|token| state.auth.validate(token, Instant::now()));
    match key {
        Some(key) => {
            req.extensions_mut().insert(key);
            next.run(req).await
        }
        None => ApiError::new(ErrorCode::Unauthorized, "Log in first.").into_response(),
    }
}

/// CSRF defence for everything that is not GET or HEAD: the browser's own
/// `Sec-Fetch-Site`, an `Origin` that matches `Host`, and a JSON content type
/// (which a cross-site form cannot send without a preflight).
pub async fn guard(req: Request, next: Next) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD)
        && let Err(e) = check_unsafe_request(req.headers(), req.uri())
    {
        return e.into_response();
    }
    next.run(req).await
}

fn check_unsafe_request(headers: &HeaderMap, uri: &Uri) -> Result<(), ApiError> {
    let forbidden = || {
        ApiError::new(
            ErrorCode::ForbiddenOrigin,
            "Cross-origin requests are not allowed.",
        )
    };

    if let Some(site) = headers.get("sec-fetch-site")
        && !matches!(site.to_str(), Ok("same-origin" | "none"))
    {
        return Err(forbidden());
    }
    if let Some(origin) = headers.get(ORIGIN) {
        let host = headers
            .get(HOST)
            .and_then(|h| h.to_str().ok())
            .or_else(|| uri.authority().map(|a| a.as_str()));
        match (origin.to_str(), host) {
            (Ok(origin), Some(host)) if origin_matches_host(origin, host) => {}
            _ => return Err(forbidden()),
        }
    }
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(ApiError::new(
            ErrorCode::UnsupportedMediaType,
            "Send Content-Type: application/json (use {} when there is no body).",
        ));
    }
    Ok(())
}

/// Compares host and port of an `Origin` with the `Host` header (default ports
/// count as equal to explicit ones; the scheme is not compared so a TLS
/// terminating proxy keeps working).
fn origin_matches_host(origin: &str, host: &str) -> bool {
    let plain = |u: &Url| {
        u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
    };
    let Ok(origin) = Url::parse(origin) else {
        return false;
    };
    if !matches!(origin.scheme(), "http" | "https") || !plain(&origin) {
        return false;
    }
    let Ok(host) = Url::parse(&format!("{}://{host}", origin.scheme())) else {
        return false;
    };
    plain(&host)
        && host.path() == "/"
        && origin.host_str() == host.host_str()
        && origin.port_or_known_default() == host.port_or_known_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> Auth {
        Auth::new(&Secret::new("correct horse"))
    }

    #[test]
    fn password_comparison() {
        let a = auth();
        assert!(a.password_matches("correct horse"));
        assert!(!a.password_matches("correct hors"));
        assert!(!a.password_matches(""));
        assert!(!a.password_matches("Correct horse"));
    }

    #[test]
    fn sessions_expire_after_thirty_days() {
        let a = auth();
        let t0 = Instant::now();
        let token = a.create_session(t0);
        assert_eq!(token.len(), 64);
        assert!(a.validate(&token, t0).is_some());
        assert!(
            a.validate(&token, t0 + SESSION_TTL - Duration::from_secs(1))
                .is_some()
        );
        assert!(a.validate(&token, t0 + SESSION_TTL).is_none());
        // Expired sessions are removed, not just ignored.
        assert!(a.sessions.lock().unwrap().is_empty());
        assert!(a.validate("not a token", t0).is_none());
    }

    #[test]
    fn tokens_are_unique_and_revocable() {
        let a = auth();
        let t0 = Instant::now();
        let t1 = a.create_session(t0);
        let t2 = a.create_session(t0);
        assert_ne!(t1, t2);
        let key = a.validate(&t1, t0).unwrap();
        a.revoke(key);
        assert!(a.validate(&t1, t0).is_none());
        assert!(a.validate(&t2, t0).is_some());
    }

    #[test]
    fn session_count_is_bounded() {
        let a = auth();
        let t0 = Instant::now();
        let first = a.create_session(t0);
        for i in 1..(MAX_SESSIONS + 50) {
            a.create_session(t0 + Duration::from_millis(i as u64));
            assert!(a.sessions.lock().unwrap().len() <= MAX_SESSIONS);
        }
        // The oldest session was the one evicted.
        assert!(a.validate(&first, t0).is_none());
    }

    #[test]
    fn limiter_blocks_sixth_attempt_then_recovers() {
        let mut l = LoginLimiter::default();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let t0 = Instant::now();
        for i in 0..5 {
            assert!(l.begin(ip, t0 + Duration::from_secs(i)).is_ok());
        }
        let wait = l.begin(ip, t0 + Duration::from_secs(10)).unwrap_err();
        assert_eq!(wait, 50);
        // Another address is unaffected.
        assert!(l.begin("10.0.0.2".parse().unwrap(), t0).is_ok());
        // After the oldest attempt leaves the window one slot is free again.
        assert!(l.begin(ip, t0 + Duration::from_secs(60)).is_ok());
        assert!(l.begin(ip, t0 + Duration::from_secs(60)).is_err());
    }

    #[test]
    fn limiter_forgives_success_and_is_bounded() {
        let mut l = LoginLimiter::default();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let t0 = Instant::now();
        for _ in 0..20 {
            l.begin(ip, t0).unwrap();
            l.forgive(ip);
        }
        assert!(l.attempts.is_empty());

        for i in 0..(MAX_TRACKED_ADDRESSES as u32 + 100) {
            let ip = IpAddr::from(std::net::Ipv4Addr::from(0x0a00_0000 + i));
            l.begin(ip, t0 + Duration::from_millis(u64::from(i)))
                .unwrap();
            assert!(l.attempts.len() <= MAX_TRACKED_ADDRESSES);
        }
    }

    #[test]
    fn limiter_key_groups_ipv6_prefix_and_mapped_v4() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:bbbb::2".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(limiter_key(a), limiter_key(b));
        assert_ne!(limiter_key(a), limiter_key(c));
        assert_eq!(
            limiter_key("::ffff:10.1.2.3".parse().unwrap()),
            "10.1.2.3".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn origin_host_comparison() {
        assert!(origin_matches_host(
            "http://localhost:8750",
            "localhost:8750"
        ));
        assert!(origin_matches_host(
            "http://LocalHost:8750",
            "localhost:8750"
        ));
        assert!(origin_matches_host("https://hgds.lan", "hgds.lan"));
        assert!(origin_matches_host("https://hgds.lan", "hgds.lan:443"));
        assert!(origin_matches_host("http://[::1]:8750", "[::1]:8750"));
        assert!(!origin_matches_host(
            "http://localhost:8751",
            "localhost:8750"
        ));
        assert!(!origin_matches_host("http://evil.test", "localhost:8750"));
        assert!(!origin_matches_host(
            "http://localhost:8750.evil.test",
            "localhost:8750"
        ));
        assert!(!origin_matches_host("null", "localhost:8750"));
        assert!(!origin_matches_host("file://x", "x"));
        assert!(!origin_matches_host("http://a", "a/evil"));
        assert!(!origin_matches_host("http://a", "u@a"));
    }

    #[test]
    fn cookie_parsing() {
        let mut h = HeaderMap::new();
        h.append(
            COOKIE,
            HeaderValue::from_static("a=1; hgds_session=tok; b=2"),
        );
        assert_eq!(cookie_value(&h, COOKIE_NAME), Some("tok"));
        assert_eq!(cookie_value(&h, "missing"), None);
        // A cookie whose name merely ends with ours does not match.
        let mut h = HeaderMap::new();
        h.append(COOKIE, HeaderValue::from_static("xhgds_session=tok"));
        assert_eq!(cookie_value(&h, COOKIE_NAME), None);
    }
}
