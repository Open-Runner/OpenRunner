use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::gitea::Identity;

const PAT: &str = "fake-access-token";

fn pat() -> Secret {
    Secret::new(PAT.to_owned())
}

async fn answers(tls: &TlsMock, verb: &str, at: &str, status: u16, body: Value) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(tls.server())
        .await;
}

/// The same with the access token as a condition.
async fn answers_pat(tls: &TlsMock, verb: &str, at: &str, status: u16, body: Value) {
    Mock::given(method(verb))
        .and(path(at))
        .and(header("Authorization", format!("token {PAT}")))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(tls.server())
        .await;
}

async fn pings(tls: &TlsMock, directory: &str) {
    let at = format!("{directory}/api/actions/ping.v1.PingService/Ping");
    answers(tls, "POST", &at, 200, json!({ "data": "Hello, x!" })).await;
}

async fn calls(tls: &TlsMock) -> Vec<String> {
    let requests = tls.server().received_requests().await.unwrap();
    let call = |request: &wiremock::Request| format!("{} {}", request.method, request.url.path());
    requests.iter().map(call).collect()
}

fn site(tls: &TlsMock, scope: Option<&str>) -> Site {
    let server_url = tls.url("").trim_end_matches('/').to_owned();
    Site {
        server: Gitea::new(&server_url).unwrap(),
        server_url,
        scope: scope.map(str::to_owned),
    }
}

#[test]
fn a_scope_is_an_owner_or_a_repository() {
    for text in ["owner", "owner/repo", "a-b_c.d/e.f"] {
        assert!(is_scope(text), "{text}");
    }
    for text in [
        "", "/", "a/", "/a", "a/b/c", "..", "a/..", "a b", "a%2Fb", "a?b",
    ] {
        assert!(!is_scope(text), "{text}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_scope_is_what_follows_the_server_that_answers() {
    for (directory, address, scope) in [
        ("", "", None),
        ("", "/", None),
        ("", "/owner", Some("owner")),
        ("", "/owner/repo/", Some("owner/repo")),
        ("/git", "/git", None),
        ("/git", "/git/owner", Some("owner")),
        ("/a/git", "/a/git/owner/repo", Some("owner/repo")),
    ] {
        let tls = TlsMock::start().await;
        pings(&tls, directory).await;
        let base = tls.url("").trim_end_matches('/').to_owned();
        let address = format!("{base}{address}");
        let site = find_site(&tls.trusting_client(), &address, false, "x")
            .await
            .unwrap();
        assert_eq!(site.server_url, format!("{base}{directory}"), "{address}");
        assert_eq!(site.scope.as_deref(), scope, "{address}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_that_is_no_gitea_is_refused() {
    let tls = TlsMock::start().await;
    // It answers every call with an object.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ok": true })))
        .mount(tls.server())
        .await;
    let found = find_site(&tls.trusting_client(), &tls.url("/owner/repo"), false, "x").await;
    assert!(matches!(found, Err(GiteaError::Address(_))), "{found:?}");
}

/// The reader has to learn the new address, also when other places of the old
/// one answer with a page.
#[tokio::test(flavor = "current_thread")]
async fn a_server_that_moved_is_named() {
    let tls = TlsMock::start().await;
    let ping = "/api/actions/ping.v1.PingService/Ping";
    let moved = ResponseTemplate::new(301)
        .insert_header("location", format!("https://new.example.com{ping}"));
    Mock::given(path(ping))
        .respond_with(moved)
        .mount(tls.server())
        .await;
    let client = tls.trusting(crate::http::client_builder()).build().unwrap();
    let error = find_site(&client, &tls.url("/owner/repo"), false, "x").await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("https://new.example.com;"), "{error}");

    let moved = ResponseTemplate::new(302).insert_header("location", "https://new.example.com/");
    let tls = TlsMock::start().await;
    Mock::given(method("DELETE"))
        .respond_with(moved)
        .mount(tls.server())
        .await;
    let client = tls.trusting(crate::http::client_builder()).build().unwrap();
    let pat = Secret::new(PAT.to_owned());
    let deleted = site(&tls, Some("a/b"))
        .delete_runner(&client, &pat, 7)
        .await;
    assert!(
        matches!(deleted, Err(GiteaError::Moved { .. })),
        "{deleted:?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn each_scope_has_its_own_address() {
    let account = json!({ "login": "Example-User" });
    for (scope, place) in [
        (None, "admin"),
        (Some("owner/repo"), "repos/owner/repo"),
        (Some("example-org"), "orgs/example-org"),
        (Some("example-user"), "user"),
    ] {
        let tls = TlsMock::start().await;
        answers_pat(&tls, "GET", "/api/v1/user", 200, account.clone()).await;
        let runners = format!("/api/v1/{place}/actions/runners");
        let token = json!({ "token": "fake-registration-token" });
        let at = format!("{runners}/registration-token");
        answers_pat(&tls, "POST", &at, 200, token).await;
        Mock::given(method("DELETE"))
            .and(path(format!("{runners}/7")))
            .and(header("Authorization", format!("token {PAT}")))
            .respond_with(ResponseTemplate::new(204))
            .mount(tls.server())
            .await;
        let (site, client) = (site(&tls, scope), tls.trusting_client());
        let token = site.registration_token(&client, &pat()).await.unwrap();
        assert_eq!(token.expose(), "fake-registration-token", "{place}");
        site.delete_runner(&client, &pat(), 7).await.unwrap();
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_owner_that_is_not_the_account_never_leads_to_the_account() {
    let tls = TlsMock::start().await;
    answers(&tls, "GET", "/api/v1/user", 200, json!({ "login": "me" })).await;
    let gone = json!({ "message": "not found" });
    let at = "/api/v1/orgs/mistyped/actions/runners/registration-token";
    answers(&tls, "POST", at, 404, gone).await;
    let result = site(&tls, Some("mistyped"))
        .registration_token(&tls.trusting_client(), &pat())
        .await;
    assert!(
        matches!(&result, Err(GiteaError::Http(HttpError::Status { status, .. }))
            if *status == StatusCode::NOT_FOUND),
        "{result:?}"
    );
    assert_eq!(
        calls(&tls).await,
        ["GET /api/v1/user".to_owned(), format!("POST {at}")]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_token_that_may_not_read_its_account_still_opens_an_organization() {
    let tls = TlsMock::start().await;
    answers(&tls, "GET", "/api/v1/user", 403, json!({})).await;
    let at = "/api/v1/orgs/example-org/actions/runners/registration-token";
    answers(&tls, "POST", at, 200, json!({ "token": "t" })).await;
    site(&tls, Some("example-org"))
        .registration_token(&tls.trusting_client(), &pat())
        .await
        .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn a_refusal_and_a_broken_answer_do_not_quote_the_token() {
    for (status, body) in [
        (401, json!({ "message": "invalid" })),
        (200, json!({ "token": "" })),
        (200, json!({ "token": 5, "x": PAT })),
    ] {
        let tls = TlsMock::start().await;
        let at = "/api/v1/admin/actions/runners/registration-token";
        answers(&tls, "POST", at, status, body).await;
        let error = site(&tls, None)
            .registration_token(&tls.trusting_client(), &pat())
            .await
            .unwrap_err();
        assert!(!format!("{error} {error:?}").contains(PAT), "{status}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_access_token_makes_a_registration() {
    let tls = TlsMock::start().await;
    let at = "/api/v1/repos/owner/repo/actions/runners";
    let made = json!({ "id": 7, "uuid": "example-uuid", "token": "fake-runner-token" });
    answers_pat(&tls, "POST", at, 201, made).await;
    let registered = site(&tls, Some("owner/repo"))
        .create_runner(&tls.trusting_client(), &pat(), "example-runner", true)
        .await
        .unwrap();
    let identity = Identity {
        uuid: "example-uuid".to_owned(),
        token: Secret::new("fake-runner-token".to_owned()),
    };
    let expected = Registered {
        id: 7,
        name: "example-runner".to_owned(),
        identity,
        ephemeral: true,
    };
    assert_eq!(registered, expected);
    let requests = tls.server().received_requests().await.unwrap();
    let sent: Value = requests[0].body_json().unwrap();
    assert_eq!(sent, json!({ "name": "example-runner", "ephemeral": true }));
}

/// Without its number nobody could delete it later.
#[tokio::test(flavor = "current_thread")]
async fn a_made_registration_that_lacks_a_value_is_refused() {
    for body in [
        json!({ "uuid": "u", "token": PAT }),
        json!({ "id": -1, "uuid": "u", "token": PAT }),
        json!({ "id": 7, "token": PAT }),
        json!({ "id": 7, "uuid": "u" }),
        json!({ "id": 7, "uuid": [PAT], "token": "t" }),
    ] {
        let tls = TlsMock::start().await;
        let at = "/api/v1/admin/actions/runners";
        answers(&tls, "POST", at, 201, body.clone()).await;
        let error = site(&tls, None)
            .create_runner(&tls.trusting_client(), &pat(), "x", false)
            .await
            .unwrap_err();
        assert!(!format!("{error} {error:?}").contains(PAT), "{body}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_access_token_that_a_header_cannot_carry_is_not_sent() {
    let tls = TlsMock::start().await;
    let error = site(&tls, None)
        .delete_runner(&tls.trusting_client(), &Secret::new("a\r\nb".to_owned()), 7)
        .await
        .unwrap_err();
    assert!(matches!(error, GiteaError::Header(_)), "{error:?}");
    assert_eq!(calls(&tls).await, Vec::<String>::new());
}
