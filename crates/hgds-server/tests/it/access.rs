//! Access to gated models: the profile, the form, the status and the request.

use reqwest::Method;
use serde_json::{Value, json};

use crate::api_app::{Api, Options, expect_error, status_json};
use crate::support::GatedModel;

const ID: &str = "org/gated";
const TERMS: &str = "I accept the terms";

type FileReply = (u16, Vec<(&'static str, String)>);

fn refused(status: u16, code: &str, message: &str) -> FileReply {
    let headers = vec![
        ("x-error-code", code.to_owned()),
        ("x-error-message", message.to_owned()),
    ];
    (status, headers)
}

fn restricted() -> FileReply {
    refused(
        403,
        "GatedRepo",
        "Access to model org/gated is restricted and you are not in the authorized list. Visit \
         https://huggingface.co/org/gated to ask for access.",
    )
}

fn pending() -> FileReply {
    refused(
        403,
        "GatedRepo",
        "Your request to access model org/gated is awaiting a review from the repo authors.",
    )
}

fn rejected() -> FileReply {
    refused(
        403,
        "GatedRepo",
        "Your request to access model org/gated has been rejected by the repo's authors.",
    )
}

const FORM: &str = r#"{"Name":"text","Date of birth":"date_picker","Country":"country",
    "Job title":{"type":"select","options":["Student",{"label":"Other","value":"other"}]},
    "geo":"ip_location","I accept the terms":"checkbox"}"#;

fn info(gated: &str, card: &str) -> String {
    format!(
        r#"{{"id":"{ID}","gated":{gated},"cardData":{card},"siblings":[
            {{"rfilename":".gitattributes"}},{{"rfilename":"LICENSE"}},
            {{"rfilename":"README.md"}},{{"rfilename":"a/model.safetensors"}}]}}"#
    )
}

fn model() -> GatedModel {
    GatedModel {
        info: info(
            "\"manual\"",
            &format!(
                r#"{{"license":"other","extra_gated_heading":"Heading","extra_gated_prompt":"**Read**",
                "extra_gated_description":"About","extra_gated_button_content":"Send",
                "extra_gated_fields":{FORM}}}"#
            ),
        ),
        file: restricted(),
        ask: (303, Some(format!("/{ID}"))),
        file_after: Some(pending()),
    }
}

fn with_fields(fields: &str) -> GatedModel {
    GatedModel {
        info: info("\"auto\"", &format!(r#"{{"extra_gated_fields":{fields}}}"#)),
        ..model()
    }
}

fn answers() -> Value {
    json!({"Name": "Ada Byron", "Date of birth": "1990-01-31", "Country": "GB",
           "Job title": "other", TERMS: true})
}

fn profile() -> Value {
    json!({"first_name": "Ada", "last_name": "Byron", "email": "ada@example.org",
           "date_of_birth": "1990-01-31", "country": "GB", "affiliation": "Lab",
           "job_title": "Other", "website": "", "intended_use": "", "accept_terms": false,
           "custom": [{"label": "Phone", "value": "1"}]})
}

async fn start(model: GatedModel) -> Api {
    let api = Api::start().await;
    api.net.set_gated(ID, model);
    api
}

async fn access(api: &Api) -> Value {
    let (status, body) = status_json(api.get(&format!("/api/access?id={ID}")).await).await;
    assert_eq!(status, 200, "{body}");
    body
}

/// Sends the answers for the form that the Hub has now.
async fn ask(api: &Api, answers: Value) -> reqwest::Response {
    let form_id = access(api).await["form_id"].clone();
    ask_for(api, &form_id, answers).await
}

async fn ask_for(api: &Api, form_id: &Value, answers: Value) -> reqwest::Response {
    let body = json!({"id": ID, "form_id": form_id, "answers": answers});
    api.post("/api/access", body).await
}

/// Takes the id of the form, which is not part of the comparisons.
fn without_form_id(mut body: Value) -> Value {
    let form_id = body.as_object_mut().unwrap().remove("form_id").unwrap();
    let hex = form_id.as_str().unwrap();
    assert!(hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    body
}

#[tokio::test]
async fn the_access_routes_need_a_session() {
    let api = start(model()).await;
    let path = format!("/api/access?id={ID}");
    for (method, path) in [
        (Method::GET, "/api/access-profile"),
        (Method::PUT, "/api/access-profile"),
        (Method::GET, path.as_str()),
        (Method::POST, "/api/access"),
    ] {
        let resp = api.send(method, path, Some(profile()), None).await;
        expect_error(resp, 401, "unauthorized").await;
    }
    assert!(api.net.gated_seen().is_empty() && api.net.asked().is_empty());
}

// ---- profile ----

#[tokio::test]
async fn the_profile_is_saved_as_a_whole() {
    let api = start(model()).await;
    let (status, body) = status_json(api.get("/api/access-profile").await).await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"first_name": "", "last_name": "", "email": "", "date_of_birth": "",
               "country": "", "affiliation": "", "job_title": "", "website": "",
               "intended_use": "", "accept_terms": false, "custom": []})
    );
    let (status, body) = status_json(api.put("/api/access-profile", profile()).await).await;
    assert_eq!((status, &body), (200, &profile()));
    let (_, body) = status_json(api.get("/api/access-profile").await).await;
    assert_eq!(body, profile());

    let mut bad = Vec::new();
    for (key, value) in [
        ("date_of_birth", json!("1990-02-30")),
        ("country", json!("Spain")),
        ("email", json!("x".repeat(501))),
        ("email", json!(1)),
        ("accept_terms", json!("yes")),
        (
            "custom",
            json!([{"label": "A", "value": "1"}, {"label": "a", "value": "2"}]),
        ),
        ("custom", json!([{"label": "A"}])),
        ("unknown", json!("x")),
    ] {
        let mut p = profile();
        p[key] = value;
        bad.push(p);
    }
    let mut missing = profile();
    missing.as_object_mut().unwrap().remove("website");
    bad.push(missing);
    bad.push(json!([]));
    for p in bad {
        let resp = api.put("/api/access-profile", p).await;
        expect_error(resp, 400, "invalid_request").await;
    }
    let (_, body) = status_json(api.get("/api/access-profile").await).await;
    assert_eq!(body, profile());
    // Saving a profile, even with accepted terms, never asks for anything.
    let mut p = profile();
    p["accept_terms"] = json!(true);
    assert_eq!(api.put("/api/access-profile", p).await.status(), 200);
    access(&api).await;
    assert!(api.net.asked().is_empty());
}

#[tokio::test]
async fn a_broken_saved_profile_is_like_none() {
    let api = start(model()).await;
    api.state.db.set_access_profile("{broken").unwrap();
    let (status, body) = status_json(api.get("/api/access-profile").await).await;
    assert_eq!((status, &body["email"]), (200, &json!("")));
    access(&api).await;
    let (status, _) = status_json(api.put("/api/access-profile", profile()).await).await;
    assert_eq!(status, 200);
}

// ---- form and status ----

#[tokio::test]
async fn the_form_with_and_without_a_profile() {
    let api = start(model()).await;
    let page = format!("http://{}/{ID}", api.net.hub);
    let expected = |values: [Value; 5]| {
        let [name, born, country, job, terms] = values;
        json!({
            "kind": "model", "id": ID, "gated": "manual", "status": "none", "heading": "Heading",
            "prompt": "**Read**", "description": "About", "button": "Send", "page_url": page,
            "fields": [
                {"name": "Name", "type": "text", "options": [], "value": name},
                {"name": "Date of birth", "type": "date_picker", "options": [], "value": born},
                {"name": "Country", "type": "country", "options": [], "value": country},
                {"name": "Job title", "type": "select", "value": job, "options": [
                    {"label": "Student", "value": "Student"},
                    {"label": "Other", "value": "other"}]},
                {"name": TERMS, "type": "checkbox", "options": [], "value": terms},
            ]
        })
    };
    let empty = ["", "", "", ""].map(|v| json!(v));
    let [a, b, c, d] = empty;
    let first = access(&api).await;
    let form_id = first["form_id"].clone();
    assert_eq!(without_form_id(first), expected([a, b, c, d, json!(false)]));
    let mut p = profile();
    p["accept_terms"] = json!(true);
    api.put("/api/access-profile", p).await;
    let filled = ["Ada Byron", "1990-01-31", "GB", "other"].map(|v| json!(v));
    let [a, b, c, d] = filled;
    let second = access(&api).await;
    // The same form with other answers.
    assert_eq!(second["form_id"], form_id);
    assert_eq!(without_form_id(second), expected([a, b, c, d, json!(true)]));
    // Every request carries the token; the file is asked for with HEAD only.
    let seen = api.net.gated_seen();
    assert!(
        seen.iter()
            .all(|s| s.2.as_deref() == Some("Bearer hf_api_token"))
    );
    let heads = seen.iter().filter(|s| s.0 == Method::HEAD).count();
    assert_eq!((heads, seen.len()), (2, 4));
}

#[tokio::test]
async fn every_status() {
    let api = start(model()).await;
    let to = |status: u16, target: &str| (status, vec![("location", target.to_owned())]);
    let cdn = format!("http://{}/blob", api.net.cdn);
    let named = |id: &str, end: &str| {
        let message = format!("Access to model {id} {end}.");
        refused(403, "GatedRepo", &message)
    };
    for (file, want) in [
        ((200, vec![]), "granted"),
        (to(302, &cdn), "granted"),
        (to(307, "/api/resolve-cache/models/x"), "granted"),
        (to(302, "/login?next=x"), "unknown"),
        (restricted(), "none"),
        (
            refused(
                401,
                "GatedRepo",
                "Access to model org/gated is restricted. You must have access to it and be \
                 authenticated to access it. Please log in.",
            ),
            "none",
        ),
        (pending(), "pending"),
        (rejected(), "rejected"),
        // Words of the id are not words of the message.
        (named("org/rejected", "is restricted and so on"), "none"),
        (named("org/restricted", "is something new"), "unknown"),
        (
            named("org/has-been-rejected", "is something new"),
            "unknown",
        ),
        (
            refused(
                403,
                "GatedRepo",
                "Your request to access model org/restricted has been rejected by the repo's \
                 authors.",
            ),
            "rejected",
        ),
        (refused(403, "GatedRepo", "something new"), "unknown"),
        (refused(401, "RepoNotFound", "restricted"), "unknown"),
        ((403, vec![]), "unknown"),
        ((404, vec![]), "unknown"),
        ((429, vec![]), "unknown"),
        ((500, vec![]), "unknown"),
    ] {
        let label = format!("{file:?}");
        api.net.set_gated(ID, GatedModel { file, ..model() });
        assert_eq!(access(&api).await["status"], want, "{label}");
    }
    // The CDN was never asked.
    assert!(api.net.all_cdn_seen().is_empty());

    for (gated, mode) in [
        ("\"auto\"", json!("auto")),
        ("\"manual\"", json!("manual")),
        ("true", json!("manual")),
        ("false", Value::Null),
        ("null", Value::Null),
    ] {
        let info = info(gated, "null");
        api.net.set_gated(ID, GatedModel { info, ..model() });
        let body = access(&api).await;
        assert_eq!(body["gated"], mode, "{gated}");
        let want = if mode.is_null() { "open" } else { "none" };
        assert_eq!(body["status"], want, "{gated}");
        assert_eq!(body["fields"], json!([]));
        assert_eq!(body["heading"], Value::Null);
    }
    // Only files that the Hub shows to everyone.
    let info = format!(r#"{{"id":"{ID}","gated":"auto","siblings":[{{"rfilename":"LICENSE"}}]}}"#);
    api.net.set_gated(
        ID,
        GatedModel {
            info,
            file: (200, vec![]),
            ..model()
        },
    );
    assert_eq!(access(&api).await["status"], "unknown");
}

#[tokio::test]
async fn without_a_token() {
    let api = Api::start_with(Options {
        no_token: true,
        ..Options::default()
    })
    .await;
    api.net.set_gated(ID, model());
    let body = access(&api).await;
    assert_eq!(body["status"], "no_token");
    assert_eq!(body["fields"].as_array().unwrap().len(), 5);
    expect_error(ask(&api, answers()).await, 403, "hf_forbidden").await;
    assert!(api.net.asked().is_empty());
    let seen = api.net.gated_seen();
    assert!(seen.iter().all(|s| s.0 == Method::GET && s.2.is_none()));
}

#[tokio::test]
async fn models_that_do_not_exist() {
    let api = start(model()).await;
    for (path, status, code) in [
        ("/api/access?id=org/missing", 404, "hf_not_found"),
        ("/api/access?id=../x", 400, "invalid_request"),
        ("/api/access", 400, "invalid_request"),
    ] {
        expect_error(api.get(path).await, status, code).await;
    }
    for (id, status, code) in [
        ("org/missing", 404, "hf_not_found"),
        ("../x", 400, "invalid_request"),
    ] {
        let resp = api
            .post(
                "/api/access",
                json!({"id": id, "form_id": "", "answers": {}}),
            )
            .await;
        expect_error(resp, status, code).await;
    }
}

#[tokio::test]
async fn a_form_that_cannot_be_read_is_a_clear_state() {
    let api = start(model()).await;
    for bad in [
        "7",
        "[\"x\"]",
        r#"{"a":{"type":"select"}}"#,
        r#"{"a":null}"#,
    ] {
        api.net.set_gated(ID, with_fields(bad));
        let body = access(&api).await;
        assert_eq!(body["status"], "unknown", "{bad}");
        assert_eq!(body["fields"], json!([]), "{bad}");
        expect_error(ask(&api, json!({})).await, 400, "invalid_request").await;
        // Access that is there already is still shown.
        let file = (200, vec![]);
        api.net.set_gated(
            ID,
            GatedModel {
                file,
                ..with_fields(bad)
            },
        );
        assert_eq!(access(&api).await["status"], "granted", "{bad}");
    }
    assert!(api.net.asked().is_empty());
    for info in ["not json", "{}", "[]", r#"{"id":"../x"}"#] {
        let info = info.to_owned();
        api.net.set_gated(ID, GatedModel { info, ..model() });
        let resp = api.get(&format!("/api/access?id={ID}")).await;
        expect_error(resp, 502, "hf_unavailable").await;
    }
}

#[tokio::test]
async fn a_gated_dataset() {
    let api = start(model()).await;
    let dataset = format!("datasets/{ID}");
    // Other answers than the model with the same id.
    let words = |status, text: &str| refused(status, "GatedRepo", text);
    let gated = GatedModel {
        file: words(403, "Access to dataset org/gated is restricted and so on."),
        ask: (303, Some(format!("/{dataset}"))),
        file_after: Some(words(
            403,
            "Your request to access dataset org/gated is awaiting a review from the repo authors.",
        )),
        ..with_fields(r#"{"Name":"text"}"#)
    };
    api.net.set_gated(&dataset, gated);
    let path = format!("/api/access?kind=dataset&id={ID}");
    let (status, body) = status_json(api.get(&path).await).await;
    assert_eq!(status, 200, "{body}");
    let page = format!("http://{}/datasets/{ID}", api.net.hub);
    let form_id = body["form_id"].clone();
    assert_eq!(
        without_form_id(body),
        json!({
            "kind": "dataset", "id": ID, "gated": "auto", "status": "none", "heading": null,
            "prompt": null, "description": null, "button": null, "page_url": page,
            "fields": [{"name": "Name", "type": "text", "options": [], "value": ""}]
        })
    );
    let ask = |kind: Value| {
        let body = json!({"kind": kind, "id": ID, "form_id": form_id, "answers": {"Name": "Ada"}});
        api.post("/api/access", body)
    };
    expect_error(ask(json!("space")).await, 400, "invalid_request").await;
    let (status, body) = status_json(ask(json!("dataset")).await).await;
    assert_eq!((status, &body["status"]), (200, &json!("pending")));
    assert_eq!(body["kind"], "dataset");
    let asked = api.net.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, dataset);
    assert_eq!(asked[0].1.as_deref(), Some("Bearer hf_api_token"));
    let seen = api.net.gated_seen();
    assert!(seen.iter().all(|s| s.1 == dataset), "{seen:?}");
    // The form of the model is another one, and `kind` is optional.
    expect_error(ask(Value::Null).await, 409, "form_changed").await;
    assert_eq!(access(&api).await["status"], "none");
    for id in ["datasets/x", "DataSets/x"] {
        let resp = api
            .post(
                "/api/access",
                json!({"id": id, "form_id": "", "answers": {}}),
            )
            .await;
        expect_error(resp, 400, "invalid_request").await;
    }
    assert_eq!(api.net.asked().len(), 1);
}

// ---- request ----

#[tokio::test]
async fn send_a_form() {
    let api = start(model()).await;
    let (status, body) = status_json(ask(&api, answers()).await).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "pending");
    assert_eq!(body["fields"].as_array().unwrap().len(), 5);
    assert_eq!(body, access(&api).await);
    let asked = api.net.asked();
    assert_eq!(asked.len(), 1);
    let (id, authorization, sent) = &asked[0];
    assert_eq!(id, ID);
    assert_eq!(authorization.as_deref(), Some("Bearer hf_api_token"));
    assert_eq!(serde_json::from_str::<Value>(sent).unwrap(), answers());

    // Once more, for example after a lost answer: the Hub gets it only once.
    let (status, body) = status_json(ask(&api, answers()).await).await;
    assert_eq!((status, &body["status"]), (200, &json!("pending")));
    assert_eq!(api.net.asked().len(), 1);
}

#[tokio::test]
async fn a_model_without_fields() {
    for none in ["null", "{}"] {
        let api = start(with_fields(none)).await;
        assert_eq!(access(&api).await["fields"], json!([]));
        let (status, body) = status_json(ask(&api, json!({})).await).await;
        assert_eq!((status, &body["status"]), (200, &json!("pending")));
        assert_eq!(api.net.asked()[0].2, "{}");
    }
}

#[tokio::test]
async fn wrong_answers_are_not_sent() {
    let api = start(model()).await;
    let mut wrong = vec![json!({}), json!([]), json!({"geo": "x"})];
    for (name, value) in [
        ("Name", json!("")),
        ("Name", json!(1)),
        ("Name", json!(["x"])),
        ("Job title", json!("Other")),
        (TERMS, json!(false)),
        (TERMS, json!("true")),
        ("geo", json!("x")),
    ] {
        let mut a = answers();
        a[name] = value;
        wrong.push(a);
    }
    let mut missing = answers();
    missing.as_object_mut().unwrap().remove(TERMS);
    wrong.push(missing);
    for a in wrong {
        let label = a.to_string();
        let resp = ask(&api, a).await;
        assert_eq!(resp.status(), 400, "{label}");
        expect_error(resp, 400, "invalid_request").await;
    }
    assert!(api.net.asked().is_empty());
}

#[tokio::test]
async fn a_form_that_changed_is_not_sent() {
    let api = start(model()).await;
    let seen = access(&api).await["form_id"].clone();
    let before = model();
    let change = |from: &str, to: &str| {
        assert!(before.info.contains(from), "{from}");
        GatedModel {
            info: before.info.replacen(from, to, 1),
            ..before.clone()
        }
    };
    for new in [
        change("**Read**", "**Read** and pay"),
        change("\"Heading\"", "\"Other\""),
        change("\"About\"", "null"),
        change("\"Send\"", "\"Pay\""),
        change("\"manual\"", "\"auto\""),
        change("\"manual\"", "false"),
        // The answers fit this form as well.
        change("\"Name\":\"text\"", "\"Name\":\"country\""),
        change("\"label\":\"Other\"", "\"label\":\"My employer\""),
        change("\"Student\",", ""),
    ] {
        let label = new.info.clone();
        api.net.set_gated(ID, new);
        let resp = ask_for(&api, &seen, answers()).await;
        assert_eq!(resp.status(), 409, "{label}");
        expect_error(resp, 409, "form_changed").await;
    }
    api.net.set_gated(ID, model());
    for bad in [json!(""), json!("0".repeat(64))] {
        let resp = ask_for(&api, &bad, answers()).await;
        expect_error(resp, 409, "form_changed").await;
    }
    let body = json!({"id": ID, "answers": answers()});
    expect_error(api.post("/api/access", body).await, 400, "invalid_request").await;
    assert!(api.net.asked().is_empty());
    // Other files and other facts of the card are not part of the form.
    api.net
        .set_gated(ID, change("\"license\":\"other\"", "\"license\":\"mit\""));
    let (status, _) = status_json(ask_for(&api, &seen, answers()).await).await;
    assert_eq!((status, api.net.asked().len()), (200, 1));
}

#[tokio::test]
async fn an_error_never_quotes_the_request() {
    const SECRET: &str = "a-very-secret-text";
    let api = start(model()).await;
    let form_id = access(&api).await["form_id"].clone();
    let with = |mut body: Value, key: &str, value: Value| {
        body[key] = value;
        body
    };
    let request = json!({"id": ID, "form_id": form_id, "answers": answers()});
    let token = json!({"token": "hf_x"});
    let mut sent = vec![
        (
            "/api/access",
            with(request.clone(), "id", json!(format!("{SECRET}/../x"))),
        ),
        (
            "/api/access",
            with(
                request.clone(),
                "answers",
                with(answers(), SECRET, json!("x")),
            ),
        ),
        (
            "/api/access",
            with(
                request.clone(),
                "answers",
                with(answers(), "Job title", json!(SECRET)),
            ),
        ),
        ("/api/access", with(request.clone(), "kind", json!(SECRET))),
        (
            "/api/access",
            with(request.clone(), "answers", json!(SECRET)),
        ),
        (
            "/api/access-profile",
            with(profile(), "accept_terms", json!(SECRET)),
        ),
        (
            "/api/access-profile",
            with(profile(), "custom", json!(SECRET)),
        ),
        (
            "/api/access-profile",
            with(profile(), "country", json!(SECRET)),
        ),
        (
            "/api/access-profile",
            with(profile(), "date_of_birth", json!(SECRET)),
        ),
        (
            "/api/token",
            json!({ "token": format!("{SECRET} {SECRET}") }),
        ),
    ];
    for (path, body) in [
        ("/api/token", token),
        ("/api/access-profile", profile()),
        ("/api/access", request),
    ] {
        sent.push((path, json!(SECRET)));
        sent.push((path, with(body, SECRET, json!(1))));
    }
    for (path, body) in sent {
        let method = match path {
            "/api/access" => Method::POST,
            _ => Method::PUT,
        };
        let text = body.to_string();
        let resp = api.send(method, path, Some(body), Some(&api.cookie)).await;
        assert_eq!(resp.status(), 400, "{path} {text}");
        let answer = resp.text().await.unwrap();
        assert!(!answer.contains(SECRET), "{path} {text}: {answer}");
    }
    // Broken JSON, and not JSON.
    for (kind, status) in [("application/json", 400), ("text/plain", 415)] {
        for path in ["/api/token", "/api/access-profile"] {
            let resp = api
                .client
                .put(api.url(path))
                .header("cookie", &api.cookie)
                .header("content-type", kind)
                .body(format!("{{\"token\": {SECRET}"))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), status, "{path} {kind}");
            assert!(!resp.text().await.unwrap().contains(SECRET));
        }
    }
    assert!(api.net.asked().is_empty());
}

#[tokio::test]
async fn a_huge_form_is_not_readable() {
    let list = |n: usize, item: fn(usize) -> String| (0..n).map(item).collect::<Vec<_>>().join(",");
    let many = list(101, |i| format!("\"f{i}\":\"text\""));
    let options = list(501, |i| i.to_string());
    let api = start(model()).await;
    for form in [
        format!("{{{many}}}"),
        format!("{{\"a\":{{\"type\":\"select\",\"options\":[{options}]}}}}"),
    ] {
        api.net.set_gated(ID, with_fields(&form));
        let body = access(&api).await;
        assert_eq!(
            (&body["status"], &body["fields"]),
            (&json!("unknown"), &json!([]))
        );
        expect_error(ask(&api, json!({})).await, 400, "invalid_request").await;
    }
    assert!(api.net.asked().is_empty());
}

#[tokio::test]
async fn what_the_hub_answers_to_a_request() {
    let api = start(model()).await;
    let base = format!("http://{}", api.net.hub);
    let here = Some(format!("{base}/{ID}"));
    let elsewhere = |path: &str| Some(path.to_owned());
    for (ask_reply, status, code) in [
        ((200, None), 200, ""),
        ((204, None), 200, ""),
        ((303, here.clone()), 200, ""),
        ((302, Some(format!("/{ID}/"))), 200, ""),
        ((301, Some(format!("../../{ID}?x=1#top"))), 200, ""),
        (
            (303, Some("/login?next=%2Forg".to_owned())),
            403,
            "hf_forbidden",
        ),
        ((302, Some(format!("{base}/join"))), 403, "hf_forbidden"),
        ((303, None), 502, "hf_unavailable"),
        (
            (303, Some("https://elsewhere.example/".to_owned())),
            502,
            "hf_unavailable",
        ),
        // Only the page of this repository means that the Hub took the answers.
        ((302, elsewhere("/")), 502, "hf_unavailable"),
        ((302, elsewhere("/org")), 502, "hf_unavailable"),
        ((302, elsewhere("/org/login")), 502, "hf_unavailable"),
        ((302, elsewhere("/org/gated2")), 502, "hf_unavailable"),
        (
            (302, elsewhere("/org/gated/tree/main")),
            502,
            "hf_unavailable",
        ),
        ((302, elsewhere("/org/gated/../x")), 502, "hf_unavailable"),
        (
            (302, elsewhere("/datasets/org/gated")),
            502,
            "hf_unavailable",
        ),
        ((302, elsewhere("/?next=/org/gated")), 502, "hf_unavailable"),
        (
            (303, Some(format!("http://elsewhere.example/{ID}"))),
            502,
            "hf_unavailable",
        ),
        // These ask for the same request once more, somewhere else.
        ((307, here.clone()), 502, "hf_unavailable"),
        ((308, here.clone()), 502, "hf_unavailable"),
        ((300, here.clone()), 502, "hf_unavailable"),
        ((304, here.clone()), 502, "hf_unavailable"),
        ((400, None), 403, "hf_forbidden"),
        ((401, None), 403, "hf_forbidden"),
        ((403, None), 403, "hf_forbidden"),
        ((422, None), 403, "hf_forbidden"),
        ((404, None), 404, "hf_not_found"),
        ((429, None), 503, "hf_rate_limited"),
        ((500, None), 502, "hf_unavailable"),
    ] {
        let label = format!("{ask_reply:?}");
        let before = api.net.asked().len();
        api.net.set_gated(
            ID,
            GatedModel {
                ask: ask_reply,
                // Only a request that the Hub takes changes anything there.
                file_after: code.is_empty().then(pending),
                ..model()
            },
        );
        let resp = ask(&api, answers()).await;
        assert_eq!(resp.status(), status, "{label}");
        if code.is_empty() {
            assert_eq!(status_json(resp).await.1["status"], "pending", "{label}");
        } else {
            expect_error(resp, status, code).await;
            assert_eq!(access(&api).await["status"], "none", "{label}");
        }
        assert_eq!(api.net.asked().len(), before + 1, "{label}");
    }
}

#[tokio::test]
async fn a_request_that_is_not_needed_is_not_sent() {
    let api = start(model()).await;
    let open = info("false", &format!(r#"{{"extra_gated_fields":{FORM}}}"#));
    for (m, want) in [
        (
            GatedModel {
                file: (200, vec![]),
                ..model()
            },
            "granted",
        ),
        (
            GatedModel {
                info: open,
                ..model()
            },
            "open",
        ),
    ] {
        api.net.set_gated(ID, m);
        let (status, body) = status_json(ask(&api, answers()).await).await;
        assert_eq!((status, &body["status"]), (200, &json!(want)));
    }
    assert!(api.net.asked().is_empty());
    // After a rejection the Hub decides.
    let ask_reply = (403, None);
    let m = GatedModel {
        file: rejected(),
        ask: ask_reply,
        ..model()
    };
    api.net.set_gated(ID, m);
    expect_error(ask(&api, answers()).await, 403, "hf_forbidden").await;
    assert_eq!(api.net.asked().len(), 1);
}
