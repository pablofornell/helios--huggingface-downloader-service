//! Hub client behaviour, through the HTTP API and directly.

use std::time::Duration;

use hgds_server::config::Secret;
use hgds_server::db::RepoKind;
use hgds_server::hub::{Credential, HubClient, HubError, HubOptions, TokenSource};
use serde_json::Value;
use url::Url;

use crate::common::{FakeHub, HF_TOKEN, TestApp, error_code, start_app, start_app_with};

async fn get_json(app: &TestApp, cookie: &str, path: &str) -> (u16, Value) {
    let resp = app.get(path, cookie).await;
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap())
}

fn hub_client(hub: &FakeHub, token: Option<&str>) -> HubClient {
    HubClient::new(
        Url::parse(&hub.url()).unwrap(),
        token.map(Secret::new).as_ref(),
    )
    .unwrap()
}

// ---- search ----

#[tokio::test]
async fn search_pages_with_the_hubs_cursor() {
    let app = start_app().await;
    let cookie = app.login().await;

    let (status, page) = get_json(&app, &cookie, "/api/models?q=gpt&sort=downloads").await;
    assert_eq!(status, 200);
    assert_eq!(page["items"].as_array().unwrap().len(), 30);
    assert_eq!(page["next_cursor"], "Y3Vyc29yOjMw==");
    assert_eq!(
        page["items"][0],
        serde_json::json!({
            "kind": "model", "id": "org/model-0", "author": "org", "downloads": 1000, "likes": 0,
            "last_modified": "2026-01-01T00:00:00Z", "pipeline_tag": "text-generation",
            "library_name": "transformers", "tags": ["gguf"], "gated": false, "private": false
        })
    );

    // The client sends the cursor back percent-encoded.
    let (status, page) = get_json(
        &app,
        &cookie,
        "/api/models?q=gpt&sort=downloads&cursor=Y3Vyc29yOjMw%3D%3D",
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(page["items"].as_array().unwrap().len(), 15);
    assert_eq!(page["items"][0]["id"], "org/model-30");
    assert_eq!(page["next_cursor"], Value::Null);

    let sent = app.hub.requests();
    assert_eq!(sent.len(), 2);
    let first = &sent[0].path_and_query;
    for needle in [
        "search=gpt",
        "sort=downloads",
        "direction=-1",
        "limit=30",
        "expand=lastModified",
        "expand=pipeline_tag",
        "expand=library_name",
        "expand=gated",
        "expand=private",
        "expand=tags",
    ] {
        assert!(first.contains(needle), "{needle} missing in {first}");
    }
    assert!(!first.contains("cursor"));
    // The Hub received the decoded cursor value (re-encoded on the wire).
    assert!(
        sent[1].path_and_query.contains("cursor=Y3Vyc29yOjMw%3D%3D"),
        "{}",
        sent[1].path_and_query
    );
}

#[tokio::test]
async fn sort_task_and_library_map_to_hub_parameters() {
    let app = start_app().await;
    let cookie = app.login().await;
    for (query, expect) in [
        ("", "sort=trendingScore"),
        ("sort=trending", "sort=trendingScore"),
        ("sort=likes", "sort=likes"),
        ("sort=modified", "sort=lastModified"),
        (
            "task=text-generation&library=gguf",
            "pipeline_tag=text-generation",
        ),
        ("task=text-generation&library=gguf", "filter=gguf"),
    ] {
        let (status, _) = get_json(&app, &cookie, &format!("/api/models?{query}")).await;
        assert_eq!(status, 200, "{query}");
        let last = app.hub.requests().pop().unwrap().path_and_query;
        assert!(last.contains(expect), "{expect} missing in {last}");
    }
    // No search text: no `search` parameter at all.
    let (_, _) = get_json(&app, &cookie, "/api/models?q=").await;
    assert!(
        !app.hub
            .requests()
            .pop()
            .unwrap()
            .path_and_query
            .contains("search=")
    );
}

#[tokio::test]
async fn search_validates_input_before_calling_the_hub() {
    let app = start_app().await;
    let cookie = app.login().await;
    let long_q = "x".repeat(201);
    for path in [
        "/api/models?cursor=bad%20cursor".to_owned(),
        "/api/models?cursor=a%26b".to_owned(),
        format!("/api/models?cursor={}", "A".repeat(2049)),
        format!("/api/models?q={long_q}"),
        "/api/models?task=a%20b".to_owned(),
        "/api/models?library=%3Cscript%3E".to_owned(),
    ] {
        let resp = app.get(&path, &cookie).await;
        assert_eq!(resp.status(), 400, "{path}");
        assert_eq!(error_code(resp).await, "invalid_request");
    }
    assert!(app.hub.requests().is_empty());
}

#[tokio::test]
async fn search_tolerates_sparse_results_and_gated_variants() {
    let app = start_app().await;
    let cookie = app.login().await;
    let (status, page) = get_json(&app, &cookie, "/api/models?q=minimal").await;
    assert_eq!(status, 200);
    assert_eq!(
        page["items"][0],
        serde_json::json!({
            "kind": "model", "id": "gpt2", "author": null, "downloads": 0, "likes": 0, "last_modified": null,
            "pipeline_tag": null, "library_name": null, "tags": [], "gated": true, "private": false
        })
    );
    assert_eq!(page["items"][1]["gated"], true);
    assert_eq!(page["items"][1]["private"], true);
    assert_eq!(page["next_cursor"], Value::Null);
}

#[tokio::test]
async fn search_errors_are_mapped() {
    let app = start_app().await;
    let cookie = app.login().await;
    for (q, status, code) in [
        ("error-401", 403, "hf_forbidden"),
        ("error-500", 502, "hf_unavailable"),
        ("error-429", 503, "hf_rate_limited"),
    ] {
        let resp = app.get(&format!("/api/models?q={q}"), &cookie).await;
        assert_eq!(resp.status(), status, "{q}");
        if code == "hf_rate_limited" {
            assert_eq!(resp.headers()["retry-after"], "9");
        }
        assert_eq!(error_code(resp).await, code);
    }
}

#[tokio::test]
async fn datasets_are_searched_with_their_own_parameters() {
    let app = start_app().await;
    let cookie = app.login().await;
    let query = "kind=dataset&q=sp500&sort=likes&task=question-answering&library=parquet";
    let (status, page) = get_json(&app, &cookie, &format!("/api/models?{query}")).await;
    assert_eq!(status, 200, "{page}");
    // The fake Hub sends a pipeline tag and a library even for a dataset.
    assert_eq!(
        page["items"][0],
        serde_json::json!({
            "kind": "dataset", "id": "org/model-0", "author": "org", "downloads": 1000,
            "likes": 0, "last_modified": "2026-01-01T00:00:00Z", "pipeline_tag": null,
            "library_name": null, "tags": ["gguf"], "gated": false, "private": false
        })
    );
    let cursor = "cursor=Y3Vyc29yOjMw%3D%3D";
    assert_eq!(page["next_cursor"], "Y3Vyc29yOjMw==");
    let (status, page) = get_json(&app, &cookie, &format!("/api/models?{query}&{cursor}")).await;
    assert_eq!((status, &page["next_cursor"]), (200, &Value::Null));
    for sent in app.hub.requests() {
        let sent = sent.path_and_query;
        assert!(sent.starts_with("/api/datasets?"), "{sent}");
        for part in [
            "search=sp500",
            "sort=likes",
            "filter=task_categories%3Aquestion-answering&filter=format%3Aparquet",
            "expand=author",
            "expand=gated",
            "expand=private",
        ] {
            assert!(sent.contains(part), "{part} missing in {sent}");
        }
        // The real Hub answers with an error to these.
        for part in ["pipeline_tag", "library_name"] {
            assert!(!sent.contains(part), "{part} in {sent}");
        }
    }
    // Absent and `model` are the same.
    for query in ["q=gpt", "kind=model&q=gpt"] {
        let (_, page) = get_json(&app, &cookie, &format!("/api/models?{query}")).await;
        assert_eq!(page["items"][0]["kind"], "model");
        let sent = app.hub.requests().pop().unwrap().path_and_query;
        assert!(sent.starts_with("/api/models?"), "{sent}");
    }
}

#[tokio::test]
async fn any_other_kind_is_refused() {
    let app = start_app().await;
    let cookie = app.login().await;
    for kind in ["space", "Dataset", "datasets", "", "dataset%20"] {
        for path in ["models?q=x", "model?id=fake/ok", "access?id=fake/ok"] {
            let resp = app.get(&format!("/api/{path}&kind={kind}"), &cookie).await;
            assert_eq!(resp.status(), 400, "{path} {kind}");
            assert_eq!(error_code(resp).await, "invalid_request");
        }
    }
    assert!(app.hub.requests().is_empty());
}

#[tokio::test]
async fn a_model_cannot_have_the_owner_datasets() {
    let app = start_app().await;
    let cookie = app.login().await;
    for id in ["datasets/x", "Datasets/x", "DATASETS/x", "datasets"] {
        for path in ["model", "access"] {
            for kind in ["", "&kind=model"] {
                let resp = app
                    .get(&format!("/api/{path}?id={id}{kind}"), &cookie)
                    .await;
                assert_eq!(resp.status(), 400, "{path} {id}");
                assert_eq!(error_code(resp).await, "invalid_request");
            }
        }
    }
    assert!(app.hub.requests().is_empty());
}

// ---- authors ----

#[tokio::test]
async fn author_is_passed_to_the_hub_search() {
    let app = start_app().await;
    let cookie = app.login().await;
    let cursor = "cursor=Y3Vyc29yOjMw%3D%3D";
    for (query, path, parts) in [
        (
            "author=Qwen&q=gpt&sort=likes&task=text-generation&library=gguf".to_owned(),
            "/api/models?",
            vec![
                "author=Qwen",
                "search=gpt",
                "sort=likes",
                "pipeline_tag=text-generation",
                "filter=gguf",
            ],
        ),
        (
            format!("kind=dataset&author=julien-c&library=parquet&{cursor}"),
            "/api/datasets?",
            vec!["author=julien-c", "filter=format%3Aparquet", cursor],
        ),
    ] {
        let (status, page) = get_json(&app, &cookie, &format!("/api/models?{query}")).await;
        assert_eq!(status, 200, "{query} {page}");
        let sent = app.hub.requests().pop().unwrap().path_and_query;
        assert!(sent.starts_with(path), "{sent}");
        for part in parts {
            assert!(sent.contains(part), "{part} missing in {sent}");
        }
    }
    // Empty means no filter.
    for query in ["author=", "q=x"] {
        let (status, _) = get_json(&app, &cookie, &format!("/api/models?{query}")).await;
        assert_eq!(status, 200, "{query}");
        let sent = app.hub.requests().pop().unwrap().path_and_query;
        assert!(!sent.contains("author="), "{sent}");
    }
}

#[tokio::test]
async fn an_invalid_author_never_reaches_the_hub() {
    let app = start_app().await;
    let cookie = app.login().await;
    let long = "x".repeat(97);
    for name in [
        "a/b",
        "a%2Fb",
        "..",
        "a..b",
        ".a",
        "-a",
        "a%20b",
        "%20a",
        "a%0Ab",
        "a%00b",
        "a%3Fb",
        "a%23b",
        "%C3%BC",
        long.as_str(),
    ] {
        for path in [
            format!("/api/models?author={name}"),
            format!("/api/models?kind=dataset&author={name}"),
            format!("/api/author?name={name}"),
        ] {
            let resp = app.get(&path, &cookie).await;
            assert_eq!(resp.status(), 400, "{path}");
            assert_eq!(error_code(resp).await, "invalid_request", "{path}");
        }
    }
    for path in ["/api/author", "/api/author?name="] {
        let resp = app.get(path, &cookie).await;
        assert_eq!(resp.status(), 400, "{path}");
        assert_eq!(error_code(resp).await, "invalid_request", "{path}");
    }
    assert!(app.hub.requests().is_empty());
}

#[tokio::test]
async fn an_organization_profile_matches_the_contract() {
    let app = start_app().await;
    let cookie = app.login().await;
    let (status, body) = get_json(&app, &cookie, "/api/author?name=Qwen").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        serde_json::json!({
            "name": "Qwen", "fullname": "Qwen", "kind": "org", "num_models": 471,
            "num_datasets": 13, "num_followers": 124125, "verified": false, "pro": false
        })
    );
    let sent = app.hub.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].path_and_query, "/api/organizations/Qwen/overview");
    assert_eq!(
        sent[0].authorization.as_deref(),
        Some(format!("Bearer {HF_TOKEN}").as_str())
    );

    // Missing fields are null or false; the name is the one asked for.
    let (status, body) = get_json(&app, &cookie, "/api/author?name=sparse-org").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        serde_json::json!({
            "name": "sparse-org", "fullname": null, "kind": "org", "num_models": null,
            "num_datasets": null, "num_followers": null, "verified": true, "pro": false
        })
    );
}

#[tokio::test]
async fn a_user_profile_is_asked_for_after_the_organization() {
    let app = start_app().await;
    let cookie = app.login().await;
    let (status, body) = get_json(&app, &cookie, "/api/author?name=julien-c").await;
    assert_eq!(status, 200);
    // Neither the avatar nor the organizations of the user.
    assert_eq!(
        body,
        serde_json::json!({
            "name": "julien-c", "fullname": "Julien Chaumond", "kind": "user", "num_models": 53,
            "num_datasets": 27, "num_followers": 5441, "verified": false, "pro": true
        })
    );
    let sent: Vec<String> = app
        .hub
        .requests()
        .into_iter()
        .map(|r| r.path_and_query)
        .collect();
    assert_eq!(
        sent,
        [
            "/api/organizations/julien-c/overview",
            "/api/users/julien-c/overview"
        ]
    );

    // A user name in another case: the name after the Hub's redirect, because the
    // `author=` search needs the right case.
    let (status, body) = get_json(&app, &cookie, "/api/author?name=Julien-C").await;
    assert_eq!(status, 200);
    assert_eq!(body["name"], "julien-c");
    assert_eq!(body["kind"], "user");

    // The Hub answers 401 for an unknown organization without a token.
    let (status, body) = get_json(&app, &cookie, "/api/author?name=user-401").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        serde_json::json!({
            "name": "user-401", "fullname": null, "kind": "user", "num_models": null,
            "num_datasets": null, "num_followers": null, "verified": false, "pro": false
        })
    );
}

#[tokio::test]
async fn author_errors_are_mapped_to_the_contract() {
    let app = start_app().await;
    let cookie = app.login().await;
    for (name, status, code, retry_after, calls) in [
        ("nobody", 404, "hf_not_found", None, 2),
        ("ghost-401", 404, "hf_not_found", None, 2),
        ("limited", 503, "hf_rate_limited", Some("11"), 1),
        ("user-limited", 503, "hf_rate_limited", Some("13"), 2),
        ("boom", 502, "hf_unavailable", None, 1),
        ("garbage", 502, "hf_unavailable", None, 1),
    ] {
        let before = app.hub.requests().len();
        let resp = app.get(&format!("/api/author?name={name}"), &cookie).await;
        assert_eq!(resp.status(), status, "{name}");
        assert_eq!(
            resp.headers()
                .get("retry-after")
                .map(|v| v.to_str().unwrap()),
            retry_after,
            "{name}"
        );
        assert_eq!(error_code(resp).await, code, "{name}");
        assert_eq!(app.hub.requests().len() - before, calls, "{name}");
    }
    // The route needs a session.
    let resp = app
        .client
        .get(app.url("/api/author?name=Qwen"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn author_without_a_reachable_hub_is_hf_unavailable() {
    let hub = HubClient::new(Url::parse("http://127.0.0.1:1").unwrap(), None).unwrap();
    let err = hub.author_info("Qwen").await.unwrap_err();
    assert!(matches!(err, HubError::Unavailable(_)), "{err:?}");
}

// ---- model info ----

#[tokio::test]
async fn dataset_info_matches_the_contract() {
    let app = start_app().await;
    let cookie = app.login().await;
    // Asked for after the model with the same id: the cache keeps them apart.
    let (_, model) = get_json(&app, &cookie, "/api/model?id=fake/ok").await;
    let (status, body) = get_json(&app, &cookie, "/api/model?id=fake/ok&kind=dataset").await;
    assert_eq!(status, 200);
    let mut expected = model.clone();
    expected["kind"] = "dataset".into();
    expected["pipeline_tag"] = Value::Null;
    expected["library_name"] = Value::Null;
    assert_eq!(body, expected);
    assert_eq!(model["kind"], "model");
    let sent = app.hub.requests();
    assert_eq!(
        sent[1].path_and_query,
        "/api/datasets/fake/ok/revision/main?blobs=true"
    );
    // Both come from the cache now.
    for (path, kind) in [("", "model"), ("&kind=dataset", "dataset")] {
        let path = format!("/api/model?id=fake/ok{path}");
        let (_, body) = get_json(&app, &cookie, &path).await;
        assert_eq!(body["kind"], kind);
    }
    assert_eq!(app.hub.requests().len(), 2);
}

#[tokio::test]
async fn model_info_matches_the_contract() {
    let app = start_app().await;
    let cookie = app.login().await;
    let (status, body) = get_json(&app, &cookie, "/api/model?id=fake/ok").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        serde_json::json!({
            "kind": "model", "id": "fake/ok", "author": "fake", "commit": "1".repeat(40), "revision": "main",
            "downloads": 12, "likes": 3, "last_modified": "2024-04-08T18:00:37Z",
            "pipeline_tag": "text-generation", "library_name": "transformers", "license": "mit",
            "tags": ["license:mit", "gguf"], "gated": false, "private": false, "total_size": 1791,
            "files": [
                {"path": ".gitattributes", "size": 791, "lfs": false},
                {"path": "a/model.safetensors", "size": 1000, "lfs": true}
            ]
        })
    );
    let sent = app.hub.requests();
    assert_eq!(
        sent[0].path_and_query,
        "/api/models/fake/ok/revision/main?blobs=true"
    );
}

#[tokio::test]
async fn model_info_keeps_blob_ids_and_lfs_hashes_for_the_downloader() {
    let app = start_app().await;
    let hub = hub_client(&app.hub, None);
    let info = hub
        .model_info(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    assert_eq!(info.commit, "1".repeat(40));
    assert_eq!(info.files[0].blob_id, "8".repeat(40));
    assert_eq!(info.files[0].sha256, None);
    assert_eq!(info.files[1].blob_id, "c".repeat(40));
    // The Hub's hash is normalized to lowercase.
    assert_eq!(
        info.files[1].sha256.as_deref(),
        Some("e".repeat(64).as_str())
    );
}

#[tokio::test]
async fn gated_variants_become_a_boolean() {
    let app = start_app().await;
    let cookie = app.login().await;
    for (id, expect) in [
        ("fake/ok", false),
        ("fake/gated-auto", true),
        ("fake/gated-manual", true),
        ("fake/gated-true", true),
    ] {
        let (status, body) = get_json(&app, &cookie, &format!("/api/model?id={id}")).await;
        assert_eq!(status, 200, "{id}");
        assert_eq!(body["gated"], expect, "{id}");
        assert!(body["license"].is_null() || id == "fake/ok");
    }
}

#[tokio::test]
async fn revision_with_slash_is_one_encoded_segment() {
    let app = start_app().await;
    let cookie = app.login().await;
    let (status, body) = get_json(&app, &cookie, "/api/model?id=fake/ok&revision=refs/pr/1").await;
    assert_eq!(status, 200);
    assert_eq!(body["revision"], "refs/pr/1");
    assert_eq!(
        app.hub.requests()[0].path_and_query,
        "/api/models/fake/ok/revision/refs%2Fpr%2F1?blobs=true"
    );
    // Empty revision means the default.
    let (_, body) = get_json(&app, &cookie, "/api/model?id=fake/ok&revision=").await;
    assert_eq!(body["revision"], "main");
}

#[tokio::test]
async fn invalid_ids_and_revisions_never_reach_the_hub() {
    let app = start_app().await;
    let cookie = app.login().await;
    for query in [
        "id=..%2Fetc",
        "id=a/b/c",
        "id=.hidden",
        "id=a/.hidden",
        "id=a%2F..%2Fb",
        "id=a..b",
        "id=",
        "id=fake/ok%3Fx=1",
        "id=fake/ok&revision=..",
        "id=fake/ok&revision=a/../b",
        "id=fake/ok&revision=a%3Fb",
        "id=fake/ok&revision=a%23b",
    ] {
        let resp = app.get(&format!("/api/model?{query}"), &cookie).await;
        assert_eq!(resp.status(), 400, "{query}");
        assert_eq!(error_code(resp).await, "invalid_request", "{query}");
    }
    assert!(app.hub.requests().is_empty());
}

#[tokio::test]
async fn hub_errors_are_mapped_to_the_contract() {
    let app = start_app().await;
    let cookie = app.login().await;
    for (id, status, code, retry_after) in [
        ("fake/private", 403, "hf_forbidden", None),
        ("fake/forbidden", 403, "hf_forbidden", None),
        ("fake/missing", 404, "hf_not_found", None),
        ("fake/limited", 503, "hf_rate_limited", Some("17")),
        ("fake/limited-rl", 503, "hf_rate_limited", Some("42")),
        ("fake/boom", 502, "hf_unavailable", None),
        ("fake/unavailable", 502, "hf_unavailable", None),
        ("fake/teapot", 502, "hf_unavailable", None),
        ("fake/garbage", 502, "hf_unavailable", None),
        ("fake/badsha", 502, "hf_unavailable", None),
        ("fake/evilpath", 502, "hf_unavailable", None),
    ] {
        let resp = app.get(&format!("/api/model?id={id}"), &cookie).await;
        assert_eq!(resp.status(), status, "{id}");
        assert_eq!(
            resp.headers()
                .get("retry-after")
                .map(|v| v.to_str().unwrap()),
            retry_after,
            "{id}"
        );
        assert_eq!(error_code(resp).await, code, "{id}");
    }
}

#[tokio::test]
async fn unreachable_hub_is_hf_unavailable() {
    let app = start_app_with(|state| {
        // Nothing listens on port 1.
        state.hub = HubClient::new(Url::parse("http://127.0.0.1:1").unwrap(), None).unwrap();
    })
    .await;
    let cookie = app.login().await;
    let resp = app.get("/api/model?id=fake/ok", &cookie).await;
    assert_eq!(resp.status(), 502);
    assert_eq!(error_code(resp).await, "hf_unavailable");
    let resp = app.get("/api/models", &cookie).await;
    assert_eq!(resp.status(), 502);
}

#[tokio::test]
async fn slow_hub_times_out() {
    let app = start_app_with(|_| {}).await;
    let options = HubOptions {
        api_timeout: Duration::from_millis(300),
        ..HubOptions::default()
    };
    let hub = HubClient::with_options(Url::parse(&app.hub.url()).unwrap(), None, options).unwrap();
    let started = std::time::Instant::now();
    let err = hub
        .model_info(RepoKind::Model, "fake/slow", "main")
        .await
        .unwrap_err();
    assert!(matches!(err, HubError::Unavailable(m) if m.contains("in time")));
    assert!(started.elapsed() < Duration::from_secs(2));
}

// ---- cache ----

#[tokio::test]
async fn model_info_is_cached_for_a_while() {
    let app = start_app().await;
    let hub = hub_client(&app.hub, None);
    hub.model_info(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    hub.model_info(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    assert_eq!(app.hub.requests().len(), 1);
    // Another revision is another entry.
    hub.model_info(RepoKind::Model, "fake/ok", "refs/pr/2")
        .await
        .unwrap();
    assert_eq!(app.hub.requests().len(), 2);
    // A fresh lookup always asks the Hub and refreshes the cache.
    hub.model_info_fresh(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    assert_eq!(app.hub.requests().len(), 3);
    // Errors are not cached.
    assert!(
        hub.model_info(RepoKind::Model, "fake/boom", "main")
            .await
            .is_err()
    );
    assert!(
        hub.model_info(RepoKind::Model, "fake/boom", "main")
            .await
            .is_err()
    );
    assert_eq!(app.hub.requests().len(), 5);
}

#[tokio::test]
async fn cache_entries_expire() {
    let app = start_app().await;
    let options = HubOptions {
        cache_ttl: Duration::from_millis(200),
        ..HubOptions::default()
    };
    let hub = HubClient::with_options(Url::parse(&app.hub.url()).unwrap(), None, options).unwrap();
    hub.model_info(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    hub.model_info(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    assert_eq!(app.hub.requests().len(), 2);
}

// ---- token handling ----

#[tokio::test]
async fn token_is_sent_to_the_hub_base_only() {
    let app = start_app().await;
    let cookie = app.login().await;
    get_json(&app, &cookie, "/api/model?id=fake/ok").await;
    get_json(&app, &cookie, "/api/models").await;
    for r in app.hub.requests() {
        assert_eq!(
            r.authorization.as_deref(),
            Some(format!("Bearer {HF_TOKEN}").as_str())
        );
    }

    // Without a token nothing is sent.
    let hub = hub_client(&app.hub, None);
    hub.model_info_fresh(RepoKind::Model, "fake/ok", "main")
        .await
        .unwrap();
    assert_eq!(app.hub.requests().last().unwrap().authorization, None);
}

#[tokio::test]
async fn token_does_not_follow_downloads_to_other_hosts() {
    let hub_server = FakeHub::start().await;
    let cdn = FakeHub::start().await;
    let client = hub_client(&hub_server, Some(HF_TOKEN));

    // A file URL on the Hub host carries the token.
    let own = client
        .resolve_url(RepoKind::Model, "fake/ok", &"1".repeat(40), "a/file.bin")
        .unwrap();
    assert_eq!(own.host_str(), Some("127.0.0.1"));
    let resp = client.download_request(&own).send().await.unwrap();
    assert_eq!(resp.status(), 404);
    assert_eq!(
        hub_server.requests()[0].authorization.as_deref(),
        Some(format!("Bearer {HF_TOKEN}").as_str())
    );

    // A URL on another host (same loopback machine, different name) does not.
    let other = Url::parse(&format!("http://localhost:{}/cdn/file", cdn.addr.port())).unwrap();
    let resp = client.download_request(&other).send().await.unwrap();
    assert_eq!(resp.text().await.unwrap(), "cdn-bytes");
    assert_eq!(cdn.requests().len(), 1);
    assert_eq!(cdn.requests()[0].authorization, None);

    // Same host, other port: also a different origin.
    let other_port = Url::parse(&format!("{}/cdn/file", cdn.url())).unwrap();
    client.download_request(&other_port).send().await.unwrap();
    assert_eq!(cdn.requests()[1].authorization, None);

    // A redirect from the Hub to another host drops the token on the way.
    cdn_redirect_check(&hub_server, &cdn, &client).await;
}

async fn cdn_redirect_check(hub_server: &FakeHub, cdn: &FakeHub, client: &HubClient) {
    hub_server.set_redirect(format!("http://localhost:{}", cdn.addr.port()));
    let url = client
        .resolve_url(RepoKind::Model, "fake/ok", &"1".repeat(40), "big.bin")
        .unwrap();
    let before = cdn.requests().len();
    let resp = client.download_request(&url).send().await.unwrap();
    assert_eq!(resp.text().await.unwrap(), "cdn-bytes");
    let cdn_requests = cdn.requests();
    assert_eq!(cdn_requests.len(), before + 1);
    assert_eq!(cdn_requests.last().unwrap().authorization, None);
    // The Hub itself did see the token on the first hop.
    assert_eq!(
        hub_server
            .requests()
            .last()
            .unwrap()
            .authorization
            .as_deref(),
        Some(format!("Bearer {HF_TOKEN}").as_str())
    );
}

// ---- change of the token ----

#[tokio::test]
async fn a_late_answer_for_the_old_token_is_not_cached() {
    let hub = FakeHub::start().await;
    let client = hub_client(&hub, Some("hf_old"));
    // A clone, like the one of the queue.
    let clone = client.clone();
    let late =
        tokio::spawn(async move { clone.model_info(RepoKind::Model, "fake/slow", "main").await });
    while hub.requests().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let new = Credential::new(&Secret::new("hf_new"), TokenSource::Ui, None).unwrap();
    client.set_credential(Some(new));
    late.await.unwrap().unwrap();
    client
        .model_info(RepoKind::Model, "fake/slow", "main")
        .await
        .unwrap();
    client
        .model_info(RepoKind::Model, "fake/slow", "main")
        .await
        .unwrap();
    let sent: Vec<_> = hub
        .requests()
        .into_iter()
        .map(|r| r.authorization.unwrap())
        .collect();
    assert_eq!(sent, ["Bearer hf_old", "Bearer hf_new"]);
}

#[test]
fn the_token_is_never_in_debug_output() {
    let c = Credential::new(&Secret::new("hf_hidden"), TokenSource::Ui, None).unwrap();
    assert!(!format!("{c:?}").contains("hf_hidden"));
}
