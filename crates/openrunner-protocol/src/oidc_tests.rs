//! Expected requests and refusals come from `OpenID` Connect Core 1.0 (3.1.2.1,
//! 3.1.3.1, 3.1.3.7), `OpenID` Connect Discovery 1.0 (3, 4), RFC 6749 (2.3.1)
//! and RFC 7636 (4, appendix B).

use std::collections::HashMap;

use openrunner_testkit::TlsMock;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;

const CLIENT: &str = "openrunner-panel";
const SECRET: &str = "client secret/for:tests";
const REDIRECT: &str = "https://runner.example.com/sso/callback";
const CODE: &str = "code+of/the login";
const NONCE: &str = "nonce-of-this-login";
/// The verifier of RFC 7636, appendix B, and its challenge.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const NOW: u64 = 1_800_000_000;

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

fn attempt(fresh_since: Option<u64>) -> Attempt {
    Attempt {
        state: "state-of-this-login".to_owned(),
        nonce: NONCE.to_owned(),
        verifier: Secret::new(VERIFIER.to_owned()),
        fresh_since: fresh_since.map(at),
    }
}

fn provider(issuer: &str) -> Provider {
    Provider {
        issuer: issuer.to_owned(),
        authorization: Url::parse("https://sso.example.com/authorize?tenant=one").unwrap(),
        token: Url::parse("https://sso.example.com/token").unwrap(),
        userinfo: None,
        keys: None,
        end_session: None,
        proof: Proof::Basic,
        tells_login_time: false,
        names_itself: false,
    }
}

const ISSUER: &str = "https://sso.example.com/realms/example";

/// The claims of a right token, with the changes of `changed`; null removes.
fn with(changed: &Value) -> Value {
    let mut claims = json!({
        "iss": ISSUER, "aud": CLIENT, "exp": NOW + 300, "iat": NOW, "nonce": NONCE,
        "email": "Person@Example.com", "email_verified": true,
    });
    for (name, value) in changed.as_object().unwrap() {
        if value.is_null() {
            claims.as_object_mut().unwrap().remove(name);
        } else {
            claims[name] = value.clone();
        }
    }
    claims
}

fn token(claims: &Value) -> String {
    let part = |text: &str| URL_SAFE_NO_PAD.encode(text);
    format!(
        "{}.{}.sig",
        part(r#"{"alg":"RS256"}"#),
        part(&claims.to_string())
    )
}

fn read(provider: &Provider, changed: &Value, fresh: Option<u64>) -> Result<String, OidcError> {
    let claims = claims(&token(&with(changed)))?;
    provider.check(&claims, CLIENT, &attempt(fresh), at(NOW))?;
    provider.email(&claims.person)
}

#[test]
fn a_right_token_names_the_person_in_lower_case() {
    for changed in [
        json!({}),
        json!({ "aud": [CLIENT] }),
        json!({ "aud": [CLIENT, "another"], "azp": CLIENT }),
        json!({ "email_verified": "true" }),
        // The clocks differ by less than a minute.
        json!({ "exp": NOW - 30 }),
        json!({ "iat": NOW + 30 }),
    ] {
        let email = read(&provider(ISSUER), &changed, None);
        assert_eq!(email.unwrap(), "person@example.com", "{changed}");
    }
}

#[test]
fn a_token_for_another_issuer_client_login_or_time_is_refused() {
    for changed in [
        json!({ "iss": "https://sso.example.com/realms/other" }),
        json!({ "iss": format!("{ISSUER}/") }),
        json!({ "aud": "another" }),
        json!({ "aud": [] }),
        json!({ "aud": [CLIENT, "another"] }),
        json!({ "azp": "another" }),
        json!({ "nonce": "nonce-of-another-login" }),
        json!({ "nonce": null }),
        json!({ "exp": NOW - 61 }),
        json!({ "iat": NOW + 61 }),
    ] {
        let refused = read(&provider(ISSUER), &changed, None);
        assert!(
            matches!(refused, Err(OidcError::Token(_))),
            "{changed}: {refused:?}"
        );
    }
}

#[test]
fn a_text_that_is_no_token_is_refused() {
    let right = token(&with(&json!({})));
    let long = format!("{right}.more");
    for text in ["", "a.b", "a.!.c", "a.e30.c", long.as_str()] {
        assert!(matches!(claims(text), Err(OidcError::Token(_))), "{text}");
    }
}

#[test]
fn a_person_without_a_verified_address_is_refused() {
    let none = read(&provider(ISSUER), &json!({ "email": null }), None);
    assert!(matches!(none, Err(OidcError::NoEmail)), "{none:?}");
    let long = format!("{}@example.com", "a".repeat(243));
    for email in [
        " ",
        "person",
        "a b@example.com",
        "a\nb@example.com",
        "a\u{1b}@example.com",
        &long,
    ] {
        let refused = read(&provider(ISSUER), &json!({ "email": email }), None);
        assert!(
            matches!(refused, Err(OidcError::NoEmail)),
            "{email}: {refused:?}"
        );
    }
    for verified in [json!(false), json!("false"), json!(1), Value::Null] {
        let refused = read(
            &provider(ISSUER),
            &json!({ "email_verified": verified }),
            None,
        );
        assert!(
            matches!(refused, Err(OidcError::Unverified)),
            "{verified}: {refused:?}"
        );
    }
}

/// Microsoft never tells whether an address is verified. In the tenant of an
/// organization its admin sets the addresses; in the one of personal accounts
/// anybody does.
#[test]
fn only_an_organization_at_microsoft_may_leave_out_whether_the_address_is_verified() {
    let tenant = |id: &str| format!("https://login.microsoftonline.com/{id}/v2.0");
    let read_at = |issuer: &str, verified: Value| {
        let changed = json!({ "iss": issuer, "email_verified": verified });
        read(&provider(issuer), &changed, None)
    };
    let organization = tenant("11111111-2222-3333-4444-555555555555");
    assert!(read_at(&organization, Value::Null).is_ok());
    for (issuer, verified) in [
        (organization.clone(), json!(false)),
        (tenant(MICROSOFT_PERSONAL), Value::Null),
        (
            "https://login.microsoftonline.com.example.com/one/v2.0".to_owned(),
            Value::Null,
        ),
    ] {
        let refused = read_at(&issuer, verified);
        assert!(
            matches!(refused, Err(OidcError::Unverified)),
            "{issuer}: {refused:?}"
        );
    }
}

/// Google stands for an address of its own and for one of an organization whose
/// name it gives (Google Identity, "Verify the Google ID token").
#[test]
fn a_private_account_at_google_with_the_address_of_a_company_is_refused() {
    const GOOGLE: &str = "https://accounts.google.com";
    let read_as = |changed: Value| {
        let mut changed = changed;
        changed["iss"] = json!(GOOGLE);
        read(&provider(GOOGLE), &changed, None)
    };
    let private = read_as(json!({ "email": "person@example.com" }));
    assert!(matches!(private, Err(OidcError::Unverified)), "{private:?}");
    let looks_alike = read_as(json!({ "email": "person@gmail.com.example.com" }));
    assert!(looks_alike.is_err(), "{looks_alike:?}");
    for right in [
        json!({ "email": "person@example.com", "hd": "example.com" }),
        json!({ "email": "Person@Gmail.com" }),
    ] {
        assert!(read_as(right.clone()).is_ok(), "{right}");
    }
}

#[test]
fn a_login_that_must_be_new_is_refused_when_the_provider_tells_of_an_old_one() {
    let old = read(
        &provider(ISSUER),
        &json!({ "auth_time": NOW - 3600 }),
        Some(NOW - 20),
    );
    assert!(matches!(old, Err(OidcError::Stale)), "{old:?}");
    for (changed, fresh) in [
        (json!({ "auth_time": NOW - 10 }), Some(NOW - 20)),
        // The provider does not tell.
        (json!({}), Some(NOW - 20)),
        // An old login is good when no new one was asked for.
        (json!({ "auth_time": NOW - 3600 }), None),
    ] {
        assert!(
            read(&provider(ISSUER), &changed, fresh).is_ok(),
            "{changed}"
        );
    }
}

fn registered(secret: Option<&Secret>) -> Registered<'_> {
    Registered {
        id: CLIENT,
        secret,
        redirect: REDIRECT,
    }
}

fn query_of(address: &str) -> HashMap<String, String> {
    Url::parse(address)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

#[test]
fn the_address_of_a_login_carries_its_secrets_but_not_the_ones_of_the_client() {
    let secret = Secret::new(SECRET.to_owned());
    let address = provider(ISSUER).login(&registered(Some(&secret)), &attempt(None));
    assert!(
        address.starts_with("https://sso.example.com/authorize?"),
        "{address}"
    );
    let expected = [
        ("tenant", "one"),
        ("response_type", "code"),
        ("client_id", CLIENT),
        ("redirect_uri", REDIRECT),
        ("scope", "openid email"),
        ("state", "state-of-this-login"),
        ("nonce", NONCE),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
    ];
    let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(query_of(&address), HashMap::from(expected));
}

/// Google documents only `none`, `consent` and `select_account`.
#[test]
fn a_login_that_must_be_new_asks_the_provider_for_it() {
    for (issuer, prompt) in [
        (ISSUER, "login"),
        ("https://accounts.google.com", "select_account"),
    ] {
        let query = query_of(&provider(issuer).login(&registered(None), &attempt(Some(NOW))));
        assert_eq!(query["prompt"], prompt, "{issuer}");
        assert_eq!(query["max_age"], "0", "{issuer}");
    }
}

fn client(tls: &TlsMock) -> Client {
    tls.trusting(http::client_builder()).build().unwrap()
}

async fn mount(tls: &TlsMock, verb: &str, at: &str, answer: ResponseTemplate) {
    let mock = Mock::given(method(verb)).and(path(at.to_owned()));
    mock.respond_with(answer).mount(tls.server()).await;
}

fn told(tls: &TlsMock, changed: &Value) -> Value {
    let mut told = json!({
        "issuer": tls.url("/realm"),
        "authorization_endpoint": tls.url("/authorize"),
        "token_endpoint": tls.url("/token"),
    });
    for (name, value) in changed.as_object().unwrap() {
        told[name] = value.clone();
    }
    told
}

async fn discovered(tls: &TlsMock, answer: ResponseTemplate) -> Result<Provider, OidcError> {
    tls.server().reset().await;
    mount(
        tls,
        "GET",
        "/realm/.well-known/openid-configuration",
        answer,
    )
    .await;
    discover(&client(tls), &tls.url("/realm")).await
}

#[tokio::test(flavor = "current_thread")]
async fn a_provider_is_known_by_its_own_name_with_or_without_the_last_slash() {
    let tls = TlsMock::start().await;
    let name = tls.url("/realm/");
    let body = told(&tls, &json!({ "issuer": name }));
    let found = discovered(&tls, ResponseTemplate::new(200).set_body_json(body)).await;
    assert_eq!(found.unwrap().issuer, name);
}

#[tokio::test(flavor = "current_thread")]
async fn a_configuration_that_is_not_the_one_of_the_provider_is_refused() {
    let tls = TlsMock::start().await;
    for changed in [
        json!({ "issuer": "https://another.example.com" }),
        json!({ "issuer": tls.url("/{tenantid}") }),
        json!({ "token_endpoint": "http://sso.example.com/token" }),
        json!({ "authorization_endpoint": "javascript:alert(1)" }),
        json!({ "token_endpoint": "https://user:pass@sso.example.com/token" }),
        json!({ "token_endpoint_auth_methods_supported": ["private_key_jwt"] }),
        json!({ "token_endpoint": 7 }),
    ] {
        let answer = ResponseTemplate::new(200).set_body_json(told(&tls, &changed));
        let refused = discovered(&tls, answer).await;
        assert!(
            matches!(refused, Err(OidcError::Configuration(_))),
            "{changed}: {refused:?}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_provider_that_leads_elsewhere_or_sends_too_much_is_refused() {
    let tls = TlsMock::start().await;
    let long = ResponseTemplate::new(200).set_body_bytes(vec![b' '; ANSWER_LIMIT + 1]);
    let moved = ResponseTemplate::new(302).insert_header("location", tls.url("/other"));
    for answer in [long, moved, ResponseTemplate::new(404)] {
        let refused = discovered(&tls, answer).await;
        assert!(matches!(refused, Err(OidcError::Http(_))), "{refused:?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_address_that_is_not_plain_https_is_not_asked() {
    let client = http::client_builder().build().unwrap();
    for issuer in [
        "",
        "sso.example.com",
        "http://sso.example.com",
        "https://user@sso.example.com",
        "https://sso.example.com/?a=b",
        "https://sso.example.com/#a",
    ] {
        let refused = discover(&client, issuer).await;
        assert!(
            matches!(refused, Err(OidcError::Issuer)),
            "{issuer}: {refused:?}"
        );
    }
}

/// The fields and the `Authorization` header of the one request for a token.
async fn exchanged(
    methods: &[&str],
    secret: Option<&str>,
) -> (
    Result<Login, OidcError>,
    HashMap<String, String>,
    Option<String>,
) {
    let tls = TlsMock::start().await;
    let body = told(
        &tls,
        &json!({ "token_endpoint_auth_methods_supported": methods }),
    );
    let found = discovered(&tls, ResponseTemplate::new(200).set_body_json(body)).await;
    let found = found.unwrap();
    let claims = with(&json!({ "iss": tls.url("/realm") }));
    let answer = json!({ "access_token": "a", "token_type": "Bearer", "id_token": token(&claims) });
    mount(
        &tls,
        "POST",
        "/token",
        ResponseTemplate::new(200).set_body_json(answer),
    )
    .await;
    let secret = secret.map(|secret| Secret::new(secret.to_owned()));
    let client = client(&tls);
    let email = found
        .exchange(
            &client,
            &registered(secret.as_ref()),
            &attempt(None),
            CODE,
            at(NOW),
        )
        .await;
    let requests = tls.server().received_requests().await.unwrap();
    let request = requests.last().unwrap();
    let fields = form_urlencoded::parse(&request.body).into_owned().collect();
    let proof = request.headers.get("authorization");
    (
        email,
        fields,
        proof.map(|value| value.to_str().unwrap().to_owned()),
    )
}

#[tokio::test(flavor = "current_thread")]
async fn a_code_is_exchanged_with_the_proof_that_the_provider_takes() {
    let common = [
        ("grant_type", "authorization_code"),
        ("code", CODE),
        ("redirect_uri", REDIRECT),
        ("code_verifier", VERIFIER),
    ];
    let fields = |more: &[(&str, &str)]| -> HashMap<String, String> {
        let all = common.iter().chain(more);
        all.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    };

    let (email, sent, proof) =
        exchanged(&["client_secret_post", "client_secret_basic"], Some(SECRET)).await;
    assert_eq!(email.unwrap().email, "person@example.com");
    assert_eq!(sent, fields(&[]));
    let pair = STANDARD.encode("openrunner-panel:client+secret%2Ffor%3Atests");
    assert_eq!(proof, Some(format!("Basic {pair}")));

    let (email, sent, proof) = exchanged(&["client_secret_post"], Some(SECRET)).await;
    assert!(email.is_ok());
    assert_eq!(
        sent,
        fields(&[("client_id", CLIENT), ("client_secret", SECRET)])
    );
    assert_eq!(proof, None);

    let (email, sent, proof) = exchanged(&["client_secret_basic"], None).await;
    assert!(email.is_ok());
    assert_eq!(sent, fields(&[("client_id", CLIENT)]));
    assert_eq!(proof, None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_refused_code_and_an_answer_without_a_token_name_nobody() {
    let tls = TlsMock::start().await;
    let body = told(&tls, &json!({}));
    let found = discovered(&tls, ResponseTemplate::new(200).set_body_json(body)).await;
    let found = found.unwrap();
    for (answer, is_token) in [
        (
            ResponseTemplate::new(400).set_body_json(json!({ "error": "invalid_grant" })),
            false,
        ),
        (
            ResponseTemplate::new(200).set_body_json(json!({ "access_token": "a" })),
            true,
        ),
        (ResponseTemplate::new(200).set_body_string("<html>"), true),
    ] {
        tls.server().reset().await;
        mount(&tls, "POST", "/token", answer).await;
        let named = found
            .exchange(
                &client(&tls),
                &registered(None),
                &attempt(None),
                CODE,
                at(NOW),
            )
            .await;
        let error = named.unwrap_err();
        assert_eq!(matches!(error, OidcError::Token(_)), is_token, "{error:?}");
        assert!(is_token || matches!(error, OidcError::Http(_)), "{error:?}");
    }
}

/// The address of a person for an ID token with the changes of `changed`, at a
/// provider that tells `more` at its userinfo endpoint.
async fn with_userinfo(changed: &Value, more: ResponseTemplate) -> Result<Login, OidcError> {
    let tls = TlsMock::start().await;
    let body = told(&tls, &json!({ "userinfo_endpoint": tls.url("/userinfo") }));
    let found = discovered(&tls, ResponseTemplate::new(200).set_body_json(body)).await?;
    let mut claims = with(changed);
    claims["iss"] = json!(tls.url("/realm"));
    claims["sub"] = json!("account-1");
    let answer = json!({ "access_token": "access-for-tests", "id_token": token(&claims) });
    let answer = ResponseTemplate::new(200).set_body_json(answer);
    mount(&tls, "POST", "/token", answer).await;
    let asked = Mock::given(method("GET")).and(path("/userinfo"));
    let asked = asked.and(header("authorization", "Bearer access-for-tests"));
    asked.respond_with(more).mount(tls.server()).await;
    let (client, attempt) = (client(&tls), attempt(None));
    found
        .exchange(&client, &registered(None), &attempt, CODE, at(NOW))
        .await
}

/// `OpenID` Connect Core 1.0, 5.3.2 and 5.4.
#[tokio::test(flavor = "current_thread")]
async fn an_address_that_the_id_token_leaves_out_comes_from_the_userinfo() {
    let told = |more: Value| ResponseTemplate::new(200).set_body_json(more);
    let right = json!({ "sub": "account-1", "email": "Other@Example.com", "email_verified": true });
    let missing = json!({ "email": null, "email_verified": null });
    for changed in [missing.clone(), json!({ "email_verified": null })] {
        let email = with_userinfo(&changed, told(right.clone())).await;
        assert_eq!(email.unwrap().email, "other@example.com", "{changed}");
    }
    // A complete ID token needs no second answer.
    let email = with_userinfo(&json!({}), ResponseTemplate::new(500)).await;
    assert_eq!(email.unwrap().email, "person@example.com");

    for (key, value) in [
        ("sub", json!("account-2")),
        ("sub", Value::Null),
        ("email", Value::Null),
        ("email_verified", json!(false)),
        ("email_verified", Value::Null),
    ] {
        let mut wrong = right.clone();
        wrong[key] = value;
        let refused = with_userinfo(&missing, told(wrong.clone())).await;
        assert!(refused.is_err(), "{wrong}: {refused:?}");
    }
    let refused = with_userinfo(&missing, ResponseTemplate::new(401)).await;
    assert!(matches!(refused, Err(OidcError::Http(_))), "{refused:?}");
}

/// Whoever sits at the browser can take `prompt` and `max_age` out of the
/// address. A provider that can tell the time of the login shows it, and an
/// ID token without that time is no proof (`OpenID` Connect Core 1.0, 2).
#[tokio::test(flavor = "current_thread")]
async fn a_confirmation_needs_the_time_of_the_login_when_the_provider_can_tell_it() {
    let tls = TlsMock::start().await;
    for (claims, can_tell) in [
        (json!(["sub", "auth_time"]), true),
        (json!(["sub", "email"]), false),
        (Value::Null, false),
    ] {
        let told = told(&tls, &json!({ "claims_supported": claims }));
        let answer = ResponseTemplate::new(200).set_body_json(told);
        let mut provider = discovered(&tls, answer).await.unwrap();
        provider.issuer = ISSUER.to_owned();
        let fresh = read(&provider, &json!({}), Some(NOW - 20));
        if can_tell {
            assert!(matches!(fresh, Err(OidcError::NoLoginTime)), "{fresh:?}");
        } else {
            assert!(fresh.is_ok(), "{fresh:?}");
        }
        assert!(read(&provider, &json!({}), None).is_ok());
        let timed = json!({ "auth_time": NOW - 10 });
        assert!(read(&provider, &timed, Some(NOW - 20)).is_ok());
    }
}

/// The session comes from the ID token, also when the address does not
/// (`OpenID` Connect Back-Channel Logout 1.0, 2.1). A login needs none.
#[tokio::test(flavor = "current_thread")]
async fn a_login_tells_the_session_at_the_provider() {
    let more = json!({ "sub": "account-1", "sid": "other", "email": "a@example.com",
        "email_verified": true });
    for (sid, expected) in [
        (json!("session-1"), Some("session-1")),
        (Value::Null, None),
        (json!(7), None),
    ] {
        let changed = json!({ "sid": sid, "email": null });
        let more = ResponseTemplate::new(200).set_body_json(more.clone());
        let login = with_userinfo(&changed, more).await.unwrap();
        assert_eq!(login.email, "a@example.com");
        assert_eq!(login.origin.session.id.as_deref(), expected, "{changed}");
        assert_eq!(login.origin.session.account.as_deref(), Some("account-1"));
    }
}

/// A login needs none of these, so a provider that writes one wrongly still
/// signs people in.
#[tokio::test(flavor = "current_thread")]
async fn a_wrong_type_of_what_a_login_does_not_need_refuses_no_provider() {
    let tls = TlsMock::start().await;
    for name in [
        "jwks_uri",
        "end_session_endpoint",
        "authorization_response_iss_parameter_supported",
    ] {
        let told = told(&tls, &json!({ name: ["wrong"] }));
        let answer = ResponseTemplate::new(200).set_body_json(told);
        let provider = discovered(&tls, answer).await.unwrap();
        assert!(!provider.names_itself, "{name}");
        assert!(provider.logout(&registered(None), None).is_none(), "{name}");
    }
}

/// `OpenID` Connect RP-Initiated Logout 1.0, 2.
#[tokio::test(flavor = "current_thread")]
async fn the_address_of_a_logout_names_the_client_the_session_and_the_way_back() {
    let tls = TlsMock::start().await;
    for (address, is_there) in [
        (json!(tls.url("/logout?tenant=one")), true),
        (Value::Null, false),
        (json!("http://sso.example.com/logout"), false),
        (json!("javascript:alert(1)"), false),
    ] {
        let told = told(&tls, &json!({ "end_session_endpoint": address }));
        let answer = ResponseTemplate::new(200).set_body_json(told);
        let provider = discovered(&tls, answer).await.unwrap();
        let token = Secret::new("a.b.c".to_owned());
        let logout = provider.logout(&registered(None), Some(&token));
        assert_eq!(logout.is_some(), is_there, "{address}");
        let Some(logout) = logout else { continue };
        assert!(logout.starts_with(&tls.url("/logout?")), "{logout}");
        let expected = [
            ("tenant", "one"),
            ("client_id", CLIENT),
            ("post_logout_redirect_uri", REDIRECT),
            ("id_token_hint", "a.b.c"),
        ];
        let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(query_of(&logout), HashMap::from(expected));
        let unnamed = provider.logout(&registered(None), None).unwrap();
        assert!(!query_of(&unnamed).contains_key("id_token_hint"));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_id_token_that_is_too_long_for_an_address_is_not_kept() {
    for (length, is_kept) in [(10, true), (HINT_LIMIT, false)] {
        let changed = json!({ "picture": "a".repeat(length) });
        let login = with_userinfo(&changed, ResponseTemplate::new(500)).await;
        let origin = login.unwrap().origin;
        assert_eq!(origin.token.is_some(), is_kept, "{length}");
        assert!(!format!("{origin:?}").contains("eyJ"), "{origin:?}");
    }
}
