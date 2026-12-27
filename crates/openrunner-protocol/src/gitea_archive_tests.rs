//! An archive is asked for at its own address, and the token stays there.

use std::fs;

use openrunner_testkit::TlsMock;
use tempfile::TempDir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;

const MAX: u64 = 1024;

fn no_pause(_wait: Duration) -> Duration {
    Duration::ZERO
}

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

async fn answer(tls: &TlsMock, at: &str, response: ResponseTemplate) {
    let get = Mock::given(method("GET")).and(path(at));
    get.respond_with(response).mount(tls.server()).await;
}

fn found() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string("files")
}

/// Asks `at` of `tls` with the token `t0k` and gives the answer and what was
/// written.
async fn ask(tls: &TlsMock, at: &Url, etag: Option<&str>) -> (Result<Archive, LaunchError>, bool) {
    let root = TempDir::new().unwrap();
    let dest = root.path().join("archive");
    let token = Secret::new("t0k".to_owned());
    let client = tls.trusting(crate::http::client_builder()).build().unwrap();
    let request = ArchiveRequest {
        url: at,
        token: Some(&token),
        etag,
        own: OwnServer {
            url: at,
            client: &client,
        },
    };
    let result = download(&client, request, &dest, MAX, no_pause).await;
    (
        result,
        fs::read_to_string(&dest).is_ok_and(|text| text == "files"),
    )
}

/// The `Authorization` of each request to `tls`, in order.
async fn authorizations(tls: &TlsMock) -> Vec<Option<String>> {
    let requests = tls.server().received_requests().await.unwrap();
    let value = |request: &wiremock::Request| {
        let value = request.headers.get("authorization")?;
        Some(value.to_str().unwrap().to_owned())
    };
    requests.iter().map(value).collect()
}

#[test]
fn a_ref_cannot_change_the_address_around_it() {
    for (server, git_ref, expected) in [
        (
            "https://git.example.com",
            "feature/x",
            "https://git.example.com/a/b/archive/feature/x.tar.gz",
        ),
        (
            "https://git.example.com/sub/",
            "v1",
            "https://git.example.com/sub/a/b/archive/v1.tar.gz",
        ),
        (
            "https://git.example.com",
            "v1#x&y%2e",
            "https://git.example.com/a/b/archive/v1%23x&y%252e.tar.gz",
        ),
        (
            "https://github.com",
            "v1",
            "https://codeload.github.com/a/b/tar.gz/v1",
        ),
    ] {
        let found = archive_url(&url(server), "a/b", git_ref).unwrap();
        assert_eq!(found.as_str(), expected);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_archive_tells_whether_it_changed_and_how_it_is_packed() {
    let tls = TlsMock::start().await;
    let known = Mock::given(path("/a")).and(header("if-none-match", "\"one\""));
    let known = known.respond_with(ResponseTemplate::new(304));
    known.mount(tls.server()).await;
    let tagged = found().insert_header("etag", "\"two-false\"");
    answer(&tls, "/a", tagged).await;
    answer(&tls, "/b", found()).await;

    let stored = |etag: Option<&str>, has_top| Archive::Stored {
        etag: etag.map(str::to_owned),
        has_top,
    };
    let at = url(&tls.url("/a"));
    let (archive, is_written) = ask(&tls, &at, Some("\"one\"")).await;
    assert_eq!((archive.unwrap(), is_written), (Archive::Unchanged, false));
    let (archive, is_written) = ask(&tls, &at, Some("\"old\"")).await;
    let expected = stored(Some("\"two-false\""), false);
    assert_eq!((archive.unwrap(), is_written), (expected, true));
    let (archive, _) = ask(&tls, &url(&tls.url("/b")), None).await;
    assert_eq!(archive.unwrap(), stored(None, true));
}

#[tokio::test(flavor = "current_thread")]
async fn the_token_goes_to_its_own_server_only() {
    let (own, other) = (TlsMock::start().await, TlsMock::start().await);
    let to = |place: String| ResponseTemplate::new(302).insert_header("location", place);
    answer(&own, "/near", to("/archive".to_owned())).await;
    answer(&own, "/far", to(other.url("/archive"))).await;
    answer(&own, "/archive", found()).await;
    answer(&other, "/archive", found()).await;
    // Each client trusts one of the servers, so a wrong one fails.
    let trusting = |tls: &TlsMock| tls.trusting(crate::http::client_builder()).build().unwrap();
    let (client, own_client) = (trusting(&other), trusting(&own));
    let token = Secret::new("t0k".to_owned());
    let root = TempDir::new().unwrap();
    for at in ["/near", "/far"] {
        let at = url(&own.url(at));
        let request = ArchiveRequest {
            url: &at,
            token: Some(&token),
            etag: None,
            own: OwnServer {
                url: &at,
                client: &own_client,
            },
        };
        let dest = root.path().join("archive");
        let result = download(&client, request, &dest, MAX, no_pause).await;
        assert!(result.is_ok(), "{result:?}");
    }
    // "token:t0k" in Base64.
    let sent = Some("Basic dG9rZW46dDBr".to_owned());
    assert_eq!(authorizations(&own).await, vec![sent; 3]);
    assert_eq!(authorizations(&other).await, vec![None]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_redirect_without_encryption_is_not_followed() {
    let tls = TlsMock::start().await;
    let plain = wiremock::MockServer::start().await;
    let place = format!("{}/archive", plain.uri());
    let moved = ResponseTemplate::new(302).insert_header("location", place);
    answer(&tls, "/a", moved).await;
    let around = ResponseTemplate::new(302).insert_header("location", "/loop");
    answer(&tls, "/loop", around).await;

    let (result, is_written) = ask(&tls, &url(&tls.url("/a")), None).await;
    assert!(matches!(result, Err(LaunchError::DownloadNotHttps(_))));
    assert!(!is_written);
    assert!(plain.received_requests().await.unwrap().is_empty());
    let (result, _) = ask(&tls, &url(&tls.url("/loop")), None).await;
    assert!(matches!(result, Err(LaunchError::TooManyRedirects { .. })));
}

#[tokio::test(flavor = "current_thread")]
async fn only_a_passing_failure_is_tried_again() {
    let tls = TlsMock::start().await;
    for (at, status) in [("/gone", 404), ("/closed", 403), ("/busy", 503)] {
        answer(&tls, at, ResponseTemplate::new(status)).await;
    }
    let large = "x".repeat(usize::try_from(MAX).unwrap() + 1);
    let large = ResponseTemplate::new(200).set_body_string(large);
    answer(&tls, "/large", large).await;
    for (at, requests) in [("/gone", 1), ("/closed", 1), ("/busy", 3), ("/large", 1)] {
        let before = authorizations(&tls).await.len();
        let (result, is_written) = ask(&tls, &url(&tls.url(at)), None).await;
        assert!(result.is_err() && !is_written, "{at}");
        assert_eq!(authorizations(&tls).await.len() - before, requests, "{at}");
    }
}
