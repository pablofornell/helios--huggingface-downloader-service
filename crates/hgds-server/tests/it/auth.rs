//! Login, sessions, rate limiting, the request guard and error shapes.

use std::time::Duration;

use hgds_server::auth::Auth;
use hgds_server::config::Secret;
use serde_json::{Value, json};

use crate::common::{PASSWORD, TestApp, error_code, start_app, start_app_with};

async fn post_login(app: &TestApp, password: &str) -> reqwest::Response {
    app.client
        .post(app.url("/api/login"))
        .json(&json!({ "password": password }))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn health_is_public() {
    let app = start_app().await;
    let resp = app.client.get(app.url("/api/health")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(
        body,
        json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")})
    );
}

#[tokio::test]
async fn protected_routes_need_a_session() {
    let app = start_app().await;
    for path in [
        "/api/models",
        "/api/model?id=fake/ok",
        "/api/does-not-exist",
    ] {
        let resp = app.client.get(app.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 401, "{path}");
        assert_eq!(error_code(resp).await, "unauthorized");
    }
    // Logout requires a session too.
    let resp = app
        .client
        .post(app.url("/api/logout"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    assert_eq!(error_code(resp).await, "unauthorized");
    // A made-up cookie is no session.
    let resp = app.get("/api/models", "hgds_session=deadbeef").await;
    assert_eq!(resp.status(), 401);
    // Nothing reached the Hub.
    assert!(app.hub.requests().is_empty());
}

#[tokio::test]
async fn login_and_logout_flow() {
    let app = start_app().await;

    let resp = post_login(&app, "wrong").await;
    assert_eq!(resp.status(), 401);
    assert_eq!(error_code(resp).await, "invalid_password");

    let resp = post_login(&app, PASSWORD).await;
    assert_eq!(resp.status(), 204);
    let set_cookie = resp.headers()["set-cookie"].to_str().unwrap().to_owned();
    let mut parts = set_cookie.split("; ");
    let (name, token) = parts.next().unwrap().split_once('=').unwrap();
    assert_eq!(name, "hgds_session");
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    let attrs: Vec<&str> = parts.collect();
    assert_eq!(
        attrs,
        ["HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=2592000"]
    );

    let cookie = format!("hgds_session={token}");
    assert_eq!(app.get("/api/models", &cookie).await.status(), 200);

    let resp = app
        .client
        .post(app.url("/api/logout"))
        .header("cookie", &cookie)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 204);
    let cleared = resp.headers()["set-cookie"].to_str().unwrap();
    assert!(cleared.starts_with("hgds_session=;") && cleared.contains("Max-Age=0"));

    // The old token no longer works.
    assert_eq!(app.get("/api/models", &cookie).await.status(), 401);
}

#[tokio::test]
async fn each_login_gets_its_own_session() {
    let app = start_app().await;
    let a = app.login().await;
    let b = app.login().await;
    assert_ne!(a, b);
    assert_eq!(app.get("/api/models", &a).await.status(), 200);
    assert_eq!(app.get("/api/models", &b).await.status(), 200);
}

#[tokio::test]
async fn sixth_failed_login_in_a_minute_is_rate_limited() {
    let app = start_app().await;
    for _ in 0..5 {
        let resp = post_login(&app, "wrong").await;
        assert_eq!(resp.status(), 401);
    }
    // Even the right password is refused while limited.
    for password in ["wrong", PASSWORD] {
        let resp = post_login(&app, password).await;
        assert_eq!(resp.status(), 429);
        let retry: u64 = resp.headers()["retry-after"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!((1..=60).contains(&retry), "{retry}");
        assert_eq!(error_code(resp).await, "rate_limited");
    }
}

#[tokio::test]
async fn parallel_guesses_cannot_exceed_the_limit() {
    let app = start_app().await;
    let attempts = (0..20).map(|_| post_login(&app, "wrong"));
    let statuses: Vec<u16> = futures_util::future::join_all(attempts)
        .await
        .into_iter()
        .map(|r| r.status().as_u16())
        .collect();
    assert_eq!(
        statuses.iter().filter(|s| **s == 401).count(),
        5,
        "{statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|s| **s == 429).count(),
        15,
        "{statuses:?}"
    );
}

#[tokio::test]
async fn successful_logins_and_rejected_requests_do_not_count() {
    let app = start_app().await;
    for _ in 0..8 {
        assert_eq!(post_login(&app, PASSWORD).await.status(), 204);
    }
    // Requests stopped by the guard never reach the password check.
    for _ in 0..8 {
        let resp = app
            .client
            .post(app.url("/api/login"))
            .header("content-type", "text/plain")
            .body("x")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 415);
    }
    assert_eq!(post_login(&app, "wrong").await.status(), 401);
}

#[tokio::test]
async fn sessions_expire() {
    let app = start_app_with(|state| {
        state.auth = std::sync::Arc::new(
            Auth::new(&Secret::new(PASSWORD)).with_session_ttl(Duration::from_millis(300)),
        );
    })
    .await;
    let cookie = app.login().await;
    assert_eq!(app.get("/api/models", &cookie).await.status(), 200);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let resp = app.get("/api/models", &cookie).await;
    assert_eq!(resp.status(), 401);
    assert_eq!(error_code(resp).await, "unauthorized");
}

// ---- guard ----

async fn login_with(
    app: &TestApp,
    headers: &[(&str, &str)],
    content_type: Option<&str>,
) -> reqwest::Response {
    let mut rb = app.client.post(app.url("/api/login"));
    for (k, v) in headers {
        rb = rb.header(*k, *v);
    }
    if let Some(ct) = content_type {
        rb = rb.header("content-type", ct);
    }
    rb.body(json!({ "password": PASSWORD }).to_string())
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn guard_requires_json_content_type() {
    let app = start_app().await;
    for ct in [
        None,
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
        Some("application/jsonx"),
    ] {
        let resp = login_with(&app, &[], ct).await;
        assert_eq!(resp.status(), 415, "{ct:?}");
        assert_eq!(error_code(resp).await, "unsupported_media_type");
    }
    for ct in [
        "application/json",
        "application/json; charset=utf-8",
        "Application/JSON",
    ] {
        assert_eq!(login_with(&app, &[], Some(ct)).await.status(), 204, "{ct}");
    }
}

#[tokio::test]
async fn guard_checks_sec_fetch_site() {
    let app = start_app().await;
    for site in ["cross-site", "same-site", "bogus", ""] {
        let resp = login_with(&app, &[("sec-fetch-site", site)], Some("application/json")).await;
        assert_eq!(resp.status(), 403, "{site:?}");
        assert_eq!(error_code(resp).await, "forbidden_origin");
    }
    for site in ["same-origin", "none"] {
        let resp = login_with(&app, &[("sec-fetch-site", site)], Some("application/json")).await;
        assert_eq!(resp.status(), 204, "{site}");
    }
}

#[tokio::test]
async fn guard_compares_origin_with_host() {
    let app = start_app().await;
    let own = format!("http://{}", app.addr);
    let resp = login_with(&app, &[("origin", &own)], Some("application/json")).await;
    assert_eq!(resp.status(), 204);

    let other_port = format!("http://127.0.0.1:{}", app.addr.port() ^ 1);
    for origin in [
        "http://evil.example",
        "null",
        other_port.as_str(),
        "http://localhost:1",
    ] {
        let resp = login_with(&app, &[("origin", origin)], Some("application/json")).await;
        assert_eq!(resp.status(), 403, "{origin}");
        assert_eq!(error_code(resp).await, "forbidden_origin");
    }
}

#[tokio::test]
async fn guard_runs_before_the_session_check_and_covers_every_unsafe_route() {
    let app = start_app().await;
    let cookie = app.login().await;

    // Logout with a valid session but a foreign origin or wrong type is refused and keeps the session.
    let resp = app
        .client
        .post(app.url("/api/logout"))
        .header("cookie", &cookie)
        .header("origin", "http://evil.example")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);
    let resp = app
        .client
        .post(app.url("/api/logout"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);
    assert_eq!(app.get("/api/models", &cookie).await.status(), 200);

    // Any unsafe method, even on routes that do not exist, hits the guard first.
    for method in [
        reqwest::Method::PUT,
        reqwest::Method::DELETE,
        reqwest::Method::PATCH,
    ] {
        let resp = app
            .client
            .request(method.clone(), app.url("/api/jobs/x"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 415, "{method}");
    }
}

#[tokio::test]
async fn reads_ignore_origin_rules() {
    let app = start_app().await;
    let resp = app
        .client
        .get(app.url("/api/health"))
        .header("origin", "http://evil.example")
        .header("sec-fetch-site", "cross-site")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

// ---- error shapes ----

#[tokio::test]
async fn bad_input_gives_contract_errors() {
    let app = start_app().await;
    let cookie = app.login().await;

    // Broken JSON, wrong shape, missing field.
    for body in ["{not json", "[]", "{}", r#"{"password": 5}"#] {
        let resp = app
            .client
            .post(app.url("/api/login"))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "{body}");
        assert_eq!(error_code(resp).await, "invalid_request");
    }

    // The answer never repeats what was sent: it could be a password.
    for body in [
        r#"{"password": {"hunter2-secret": 1}}"#,
        r#"{"password": ["hunter2-secret"]}"#,
        r#""hunter2-secret""#,
        r#"{"password": "hunter2-secret", "password": "hunter2-secret"}"#,
        "hunter2-secret",
    ] {
        let resp = app
            .client
            .post(app.url("/api/login"))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "{body}");
        let text = resp.text().await.unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.contains("The login request is invalid."), "{text}");
    }

    // Query extractor rejections.
    for path in [
        "/api/models?sort=bogus",
        "/api/model",
        "/api/model?revision=main",
    ] {
        let resp = app.get(path, &cookie).await;
        assert_eq!(resp.status(), 400, "{path}");
        assert_eq!(error_code(resp).await, "invalid_request");
    }
}

#[tokio::test]
async fn unknown_routes_and_methods_are_json_404() {
    let app = start_app().await;
    let cookie = app.login().await;
    for path in ["/api/nope", "/api/models/extra", "/api/health/x"] {
        let resp = app.get(path, &cookie).await;
        assert_eq!(resp.status(), 404, "{path}");
        assert_eq!(error_code(resp).await, "not_found");
    }
    // Wrong method on a known route.
    let resp = app
        .client
        .post(app.url("/api/models"))
        .header("cookie", &cookie)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);
    assert_eq!(error_code(resp).await, "not_found");
}
