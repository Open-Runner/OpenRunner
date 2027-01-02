//! Expected refusals come from `OpenID` Connect Back-Channel Logout 1.0 (2.4,
//! 2.6), RFC 7515 (4.1.11) and RFC 7517 (4). The key is the one of RFC 7515,
//! appendix A.2.

use openrunner_testkit::TlsMock;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::key::{RunnerKey, SigningAlgorithm};
use crate::{http, test_key};

const ISSUER: &str = "https://sso.example.com/realms/example";
const CLIENT: &str = "openrunner-panel";
const NOW: u64 = 1_800_000_000;
const KID: &str = "key-of-2027";

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(NOW)
}

/// `base` with the members of `changed`; null removes one.
fn with(mut base: Value, changed: &Value) -> Value {
    for (name, value) in changed.as_object().unwrap() {
        if value.is_null() {
            base.as_object_mut().unwrap().remove(name);
        } else {
            base[name] = value.clone();
        }
    }
    base
}

fn claims(changed: &Value) -> Value {
    let right = json!({
        "iss": ISSUER, "aud": CLIENT, "iat": NOW, "exp": NOW + 120, "jti": "one",
        "sub": "account-1", "sid": "session-1", "events": { EVENT: {} },
    });
    with(right, changed)
}

fn header(changed: &Value) -> Value {
    with(
        json!({ "alg": "RS256", "typ": "logout+jwt", "kid": KID }),
        changed,
    )
}

fn token(header: &Value, claims: &Value) -> String {
    let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let signed = format!("{}.{}", part(header), part(claims));
    let key = RunnerKey::from_parameters(test_key::parameters()).unwrap();
    let signature = key.sign(SigningAlgorithm::Rs256, signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.unwrap()))
}

fn read(text: &str) -> Result<Notice, OidcError> {
    Notice::read(text, ISSUER, CLIENT, now())
}

fn jwk(changed: &Value) -> Value {
    let right = json!({
        "kty": "RSA", "use": "sig", "alg": "RS256", "kid": KID,
        "n": test_key::N, "e": test_key::E,
    });
    with(right, changed)
}

/// The keys of a provider that publishes `set`.
async fn published(set: &Value) -> Result<Keys, OidcError> {
    let tls = TlsMock::start().await;
    let told = json!({
        "issuer": tls.url("/realm"),
        "authorization_endpoint": tls.url("/authorize"),
        "token_endpoint": tls.url("/token"),
        "jwks_uri": tls.url("/keys"),
    });
    for (at, body) in [
        ("/realm/.well-known/openid-configuration", &told),
        ("/keys", set),
    ] {
        let mock = Mock::given(method("GET")).and(path(at));
        let answer = ResponseTemplate::new(200).set_body_json(body);
        mock.respond_with(answer).mount(tls.server()).await;
    }
    let client = tls.trusting(http::client_builder()).build().unwrap();
    let provider = super::super::discover(&client, &tls.url("/realm")).await;
    provider.unwrap().keys(&client).await
}

#[tokio::test(flavor = "current_thread")]
async fn a_signed_logout_token_names_the_session_that_ended() {
    let keys = published(&json!({ "keys": [jwk(&json!({}))] }))
        .await
        .unwrap();
    let session = |id: Option<&str>, account: Option<&str>| ProviderSession {
        id: id.map(str::to_owned),
        account: account.map(str::to_owned),
    };
    for (head, changed, expected) in [
        (
            json!({}),
            json!({}),
            session(Some("session-1"), Some("account-1")),
        ),
        (
            json!({}),
            json!({ "sub": null }),
            session(Some("session-1"), None),
        ),
        (
            json!({}),
            json!({ "sid": null }),
            session(None, Some("account-1")),
        ),
        // The type is only recommended, and so is the name of the key.
        (
            json!({ "typ": null, "kid": null }),
            json!({ "aud": [CLIENT] }),
            session(Some("session-1"), Some("account-1")),
        ),
        // The clocks differ by less than a minute.
        (
            json!({}),
            json!({ "exp": NOW - 30, "iat": NOW + 30 }),
            session(Some("session-1"), Some("account-1")),
        ),
    ] {
        let notice = read(&token(&header(&head), &claims(&changed))).unwrap();
        assert_eq!(notice.proven_by(&keys), Some(&expected), "{changed}");
    }
}

#[test]
fn a_token_that_is_no_logout_token_for_this_client_is_refused() {
    for changed in [
        json!({ "iss": "https://sso.example.com/realms/other" }),
        json!({ "iss": null }),
        json!({ "aud": "another" }),
        json!({ "aud": [CLIENT, "another"] }),
        json!({ "aud": null }),
        json!({ "exp": NOW - 61 }),
        json!({ "exp": null }),
        json!({ "iat": NOW + 61 }),
        json!({ "iat": null }),
        json!({ "events": null }),
        json!({ "events": {} }),
        json!({ "events": { "http://schemas.openid.net/event/other": {} } }),
        json!({ "events": { EVENT: true } }),
        json!({ "events": EVENT }),
        json!({ "nonce": "nonce-of-a-login" }),
        json!({ "sid": null, "sub": null }),
        json!({ "sid": 7 }),
    ] {
        let refused = read(&token(&header(&json!({})), &claims(&changed)));
        assert!(
            matches!(refused, Err(OidcError::Notice(_))),
            "{changed}: {refused:?}"
        );
    }
    let mut empty_nonce = claims(&json!({}));
    empty_nonce["nonce"] = Value::Null;
    assert!(read(&token(&header(&json!({})), &empty_nonce)).is_err());
}

#[test]
fn a_token_with_another_kind_of_signature_or_none_is_refused() {
    for changed in [
        json!({ "alg": "none" }),
        json!({ "alg": "HS256" }),
        json!({ "alg": "rs256" }),
        json!({ "alg": null }),
        json!({ "crit": ["exp"] }),
    ] {
        let refused = read(&token(&header(&changed), &claims(&json!({}))));
        assert!(
            matches!(refused, Err(OidcError::Notice(_))),
            "{changed}: {refused:?}"
        );
    }
    let right = token(&header(&json!({})), &claims(&json!({})));
    let (signed, _) = right.rsplit_once('.').unwrap();
    for text in ["", ".", "..", "a.b.c", signed, &format!("{right}.more")] {
        assert!(matches!(read(text), Err(OidcError::Notice(_))), "{text}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_signature_of_the_provider_proves_a_token() {
    let keys = published(&json!({ "keys": [jwk(&json!({}))] }))
        .await
        .unwrap();
    let right = token(&header(&json!({})), &claims(&json!({})));
    let (signed, signature) = right.rsplit_once('.').unwrap();
    let (head, _) = signed.split_once('.').unwrap();
    let other = claims(&json!({ "sid": "session-2" })).to_string();
    let other = URL_SAFE_NO_PAD.encode(other);
    for text in [
        format!("{signed}."),
        format!("{signed}.AAAA"),
        // The signature belongs to another session.
        format!("{head}.{other}.{signature}"),
        token(&header(&json!({ "kid": "another" })), &claims(&json!({}))),
    ] {
        assert_eq!(read(&text).unwrap().proven_by(&keys), None, "{text}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn only_an_rsa_key_for_signatures_counts_and_the_others_do_no_harm() {
    let notice = read(&token(&header(&json!({})), &claims(&json!({})))).unwrap();
    let foreign = [
        json!({ "kty": "EC", "crv": "P-256", "kid": KID, "x": "AA", "y": "AA" }),
        jwk(&json!({ "use": "enc" })),
        jwk(&json!({ "alg": "PS256" })),
        jwk(&json!({ "n": "!" })),
        jwk(&json!({ "n": "AQAB" })),
        json!("text"),
    ];
    let keys = published(&json!({ "keys": foreign })).await.unwrap();
    assert_eq!(notice.proven_by(&keys), None);
    let mut all = foreign.to_vec();
    all.push(jwk(&json!({ "use": null, "alg": null, "kid": null })));
    let keys = published(&json!({ "keys": all })).await.unwrap();
    assert!(notice.proven_by(&keys).is_some());

    let broken = published(&json!({ "keys": "none" })).await;
    assert!(matches!(broken, Err(OidcError::Configuration(_))));
}

#[test]
fn the_end_of_an_account_covers_each_session_whose_name_is_not_known() {
    let session = |id: Option<&str>, account: Option<&str>| ProviderSession {
        id: id.map(str::to_owned),
        account: account.map(str::to_owned),
    };
    let open = session(Some("s1"), Some("a1"));
    for (ended, is_covered) in [
        (session(Some("s1"), None), true),
        (session(Some("s2"), Some("a1")), false),
        (session(None, Some("a1")), true),
        (session(None, Some("a2")), false),
    ] {
        assert_eq!(ended.covers(&open), is_covered, "{ended:?}");
    }
    let unnamed = session(None, Some("a1"));
    assert!(session(Some("s2"), Some("a1")).covers(&unnamed));
    assert!(!session(Some("s2"), None).covers(&session(None, None)));
}
