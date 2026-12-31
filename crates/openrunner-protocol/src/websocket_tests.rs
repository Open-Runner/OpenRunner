use reqwest::header::HeaderName;

use super::*;

/// The sample key of RFC 6455 section 1.3.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

const REQUEST: [(HeaderName, &str); 4] = [
    (UPGRADE, "websocket"),
    (CONNECTION, "keep-alive, Upgrade"),
    (SEC_WEBSOCKET_VERSION, "13"),
    (SEC_WEBSOCKET_KEY, KEY),
];

fn headers(request: &[(HeaderName, &'static str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in request {
        headers.append(name, HeaderValue::from_static(value));
    }
    headers
}

#[test]
fn the_authorization_header_is_marked_sensitive() {
    let value = bearer(&Secret::new("synthetic-token".to_owned())).unwrap();
    assert!(value.is_sensitive());
    assert_eq!(value, "Bearer synthetic-token");
}

// The sample key and accept value of RFC 6455 section 1.3; the test server
// computes its answer with its own code, so only a known answer catches a
// wrong GUID in both.
#[test]
fn an_upgrade_request_gets_the_accept_value_of_rfc_6455() {
    assert_eq!(
        accept(&headers(&REQUEST)).as_deref(),
        Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
    );
}

// RFC 6455 section 4.2.1: what a server must find in the request.
#[test]
fn a_request_without_a_part_of_the_upgrade_is_none() {
    for left_out in 0..REQUEST.len() {
        let mut request = REQUEST.to_vec();
        let (name, _) = request.remove(left_out);
        assert_eq!(accept(&headers(&request)), None, "without {name}");
    }
    let wrong = [
        (UPGRADE, "h2c"),
        (CONNECTION, "close"),
        (SEC_WEBSOCKET_VERSION, "12"),
        (SEC_WEBSOCKET_KEY, "c2hvcnQ="),
        (SEC_WEBSOCKET_KEY, "not base64"),
    ];
    for (name, value) in wrong {
        let mut request = REQUEST.to_vec();
        request.retain(|(known, _)| *known != name);
        request.push((name.clone(), value));
        assert_eq!(accept(&headers(&request)), None, "{name}: {value}");
    }
    // A token of the list counts only as a whole, in any case.
    let mut listed = headers(&REQUEST);
    listed.insert(UPGRADE, HeaderValue::from_static("WebSocket"));
    listed.insert(CONNECTION, HeaderValue::from_static("keep-alive, UPGRADE"));
    assert!(accept(&listed).is_some());
    listed.insert(CONNECTION, HeaderValue::from_static("keep-alive, upgraded"));
    assert_eq!(accept(&listed), None);
    let mut twice = REQUEST.to_vec();
    twice.push((SEC_WEBSOCKET_KEY, KEY));
    assert_eq!(accept(&headers(&twice)), None, "two keys");
}
