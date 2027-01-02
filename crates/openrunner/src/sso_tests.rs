//! Expected requests and refusals come from `OpenID` Connect Core 1.0
//! (3.1.2), RFC 6749 (4.1.2) and RFC 9207 (2.4).

use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use tempfile::TempDir;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::test_files::mode;

pub(crate) const ORIGIN: &str = "https://runner.example.com";
pub(crate) const PERSON: &str = "person@example.com";
const CLIENT: &str = "openrunner-panel";
pub(crate) const SECRET: &str = "client-secret-for-tests";

/// A login provider on this machine.
pub(crate) struct Idp {
    tls: TlsMock,
}

impl Idp {
    pub(crate) async fn start() -> Self {
        Self::telling(&json!({})).await
    }

    /// One that tells `more` about itself.
    pub(crate) async fn telling(more: &Value) -> Self {
        let idp = Self {
            tls: TlsMock::start().await,
        };
        for realm in ["/realm", "/other"] {
            let mut told = json!({
                "issuer": idp.tls.url(realm),
                "authorization_endpoint": idp.tls.url("/authorize"),
                "token_endpoint": idp.tls.url("/token"),
            });
            for (name, value) in more.as_object().unwrap() {
                told[name] = value.clone();
            }
            let at = format!("{realm}/.well-known/openid-configuration");
            let answer = ResponseTemplate::new(200).set_body_json(told);
            let mock = Mock::given(method("GET")).and(path(at));
            mock.respond_with(answer).mount(idp.tls.server()).await;
        }
        idp
    }

    pub(crate) fn issuer(&self) -> String {
        self.tls.url("/realm")
    }

    pub(crate) fn client(&self) -> Client {
        self.tls.trusting_client()
    }

    /// What the admin writes to let `allowed` in.
    pub(crate) fn change(&self, allowed: &[&str]) -> Value {
        json!({
            "issuer": self.issuer(),
            "client_id": CLIENT,
            "client_secret": SECRET,
            "allowed": allowed,
        })
    }

    /// The login settings in `dir`, which let `allowed` in.
    pub(crate) async fn sso(&self, dir: &Path, allowed: &[&str]) -> Sso {
        let (sso, failure) = Sso::open(dir, self.client()).unwrap();
        assert!(failure.is_none(), "{failure:?}");
        sso.save(change(self.change(allowed))).await.unwrap();
        sso
    }

    /// Signs `email` in at the provider for the login that led to `address`,
    /// with the changes of `changed` in the token, and returns the query that
    /// the browser comes back with.
    pub(crate) async fn sign_in(&self, address: &str, email: &str, changed: &Value) -> String {
        let asked = Url::parse(address).unwrap();
        let value = |name: &str| {
            let mut pairs = asked.query_pairs();
            pairs
                .find(|(known, _)| known == name)
                .unwrap()
                .1
                .into_owned()
        };
        let now = seconds(SystemTime::now());
        let mut claims = json!({
            "iss": self.issuer(), "aud": CLIENT, "exp": now + 300, "iat": now,
            "nonce": value("nonce"), "email": email, "email_verified": true,
        });
        for (name, value) in changed.as_object().unwrap() {
            claims[name] = value.clone();
        }
        let part = |text: &str| URL_SAFE_NO_PAD.encode(text);
        let token = format!("{}.{}.sig", part("{}"), part(&claims.to_string()));
        let answer = ResponseTemplate::new(200).set_body_json(json!({ "id_token": token }));
        let mock = Mock::given(method("POST")).and(path("/token"));
        // The newest answer counts, and a code is good once.
        let mock = mock.respond_with(answer).up_to_n_times(1);
        mock.mount(self.tls.server()).await;
        format!("code=code-for-tests&state={}", value("state"))
    }
}

fn change(value: Value) -> Change {
    serde_json::from_value(value).unwrap()
}

fn listed(allowed: &[&str]) -> Result<Vec<String>, SsoError> {
    let entries: Vec<String> = allowed.iter().map(|entry| (*entry).to_owned()).collect();
    super::allowed(&entries)
}

fn settings(allowed: &[&str]) -> Settings {
    Settings {
        issuer: "https://sso.example.com".to_owned(),
        client_id: CLIENT.to_owned(),
        client_secret: None,
        allowed: listed(allowed).unwrap(),
    }
}

pub(crate) fn person(sso: &Sso, email: &str) -> Person {
    let settings = sso.settings().unwrap();
    Person {
        email: email.to_owned(),
        issuer: settings.issuer.clone(),
        client_id: settings.client_id.clone(),
    }
}

#[test]
fn only_the_addresses_and_the_exact_domains_of_the_list_are_let_in() {
    let settings = settings(&[" Example.com ", "@example.org", "One@Example.net", ""]);
    assert_eq!(
        settings.allowed,
        ["example.com", "example.org", "one@example.net"]
    );
    for email in ["a@example.com", "a@example.org", "one@example.net"] {
        assert!(settings.allows(email), "{email}");
    }
    for email in [
        "a@sub.example.com",
        "a@notexample.com",
        "a@example.com.evil.test",
        "a@example.com@evil.test",
        "two@example.net",
        "example.com",
        "@",
        "",
    ] {
        assert!(!settings.allows(email), "{email}");
    }
}

#[test]
fn an_empty_list_lets_nobody_in() {
    assert!(!settings(&[]).allows(PERSON));
    assert!(!settings(&["", " "]).allows(PERSON));
}

#[test]
fn an_entry_that_is_no_address_and_no_domain_is_refused() {
    for entry in [
        "example",
        "*",
        "*.example.com",
        ".com",
        "example.com.",
        "a@b@example.com",
        "a b@example.com",
        "https://example.com",
        "a@",
    ] {
        let refused = listed(&["example.com", entry]);
        assert!(
            matches!(refused, Err(SsoError::Value("allowed"))),
            "{entry}: {refused:?}"
        );
    }
    let many: Vec<String> = (0..=ALLOWED_LIMIT).map(|n| format!("a{n}.test")).collect();
    assert!(super::allowed(&many).is_err());
}

#[tokio::test(flavor = "current_thread")]
async fn the_settings_outlive_the_process_and_show_no_secret() {
    let (idp, dir) = (Idp::start().await, TempDir::new().unwrap());
    let saved = idp
        .sso(dir.path(), &["example.com"])
        .await
        .settings()
        .unwrap();
    assert!(!format!("{saved:?}").contains(SECRET));

    let (again, failure) = Sso::open(dir.path(), idp.client()).unwrap();
    assert!(failure.is_none());
    assert_eq!(again.settings(), Some(saved));
    assert_eq!(mode(&dir.path().join(FILE)), 0o600);

    again.remove().unwrap();
    assert!(again.settings().is_none());
    assert!(!dir.path().join(FILE).exists());
    again.remove().unwrap();
}

/// Else who may change the settings could send the secret to a server of
/// their own.
#[tokio::test(flavor = "current_thread")]
async fn a_kept_secret_goes_to_no_other_provider_or_client() {
    let (idp, dir) = (Idp::start().await, TempDir::new().unwrap());
    let sso = idp.sso(dir.path(), &["example.com"]).await;
    let stored = || files::read_sealed(&dir.path().join(FILE)).unwrap();
    let before = stored();
    for (key, value) in [
        ("issuer", json!(idp.tls.url("/other"))),
        ("client_id", json!("another")),
    ] {
        let mut next = idp.change(&["example.org"]);
        next["client_secret"] = Value::Null;
        next[key] = value;
        let refused = sso.save(change(next)).await;
        assert!(
            matches!(refused, Err(SsoError::Value("client_secret"))),
            "{key}: {refused:?}"
        );
        assert_eq!(stored(), before, "{key}");
    }

    let mut next = idp.change(&["example.org"]);
    next["client_secret"] = Value::Null;
    sso.save(change(next.clone())).await.unwrap();
    assert!(stored().contains(SECRET));
    next["client_secret"] = json!("");
    sso.save(change(next)).await.unwrap();
    assert!(!sso.settings().unwrap().has_secret());
}

#[tokio::test(flavor = "current_thread")]
async fn a_provider_that_does_not_answer_and_an_unusable_value_change_nothing() {
    let (idp, dir) = (Idp::start().await, TempDir::new().unwrap());
    let (sso, _) = Sso::open(dir.path(), idp.client()).unwrap();
    for (key, value) in [
        ("issuer", json!(idp.tls.url("/missing"))),
        ("issuer", json!("http://sso.example.com")),
        ("issuer", json!(" ")),
        ("client_id", json!("")),
        ("client_id", json!("a\nb")),
        ("client_secret", json!("a".repeat(TEXT_LIMIT + 1))),
        ("allowed", json!(["example"])),
    ] {
        let mut next = idp.change(&["example.com"]);
        next[key] = value.clone();
        assert!(sso.save(change(next)).await.is_err(), "{key}: {value}");
        assert!(sso.settings().is_none(), "{key}: {value}");
        assert!(!dir.path().join(FILE).exists(), "{key}: {value}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_file_that_cannot_be_used_lets_nobody_in_and_can_be_replaced() {
    let (idp, dir) = (Idp::start().await, TempDir::new().unwrap());
    let file = dir.path().join(FILE);
    files::write_sealed(&file, b"{\"issuer\": \"secret-part\"}").unwrap();
    let (sso, failure) = Sso::open(dir.path(), idp.client()).unwrap();
    let failure = failure.unwrap().to_string();
    assert!(!failure.contains("secret-part"), "{failure}");
    assert!(sso.is_broken() && sso.settings().is_none());
    let begun = sso.begin(ORIGIN, Purpose::SignIn, SystemTime::now()).await;
    assert!(matches!(begun, Err(SsoError::Off)), "{begun:?}");

    sso.save(change(idp.change(&["example.com"])))
        .await
        .unwrap();
    assert!(!sso.is_broken() && sso.settings().is_some());
}

/// A login that [`PERSON`] finished at the provider.
struct Login {
    idp: Idp,
    sso: Sso,
    cookie: String,
    query: String,
    _dir: TempDir,
}

impl Login {
    async fn of(purpose: Purpose, email: &str, changed: &Value) -> Self {
        Self::at(Idp::start().await, purpose, email, changed).await
    }

    async fn at(idp: Idp, purpose: Purpose, email: &str, changed: &Value) -> Self {
        let dir = TempDir::new().unwrap();
        let sso = idp.sso(dir.path(), &["example.com"]).await;
        let begun = sso.begin(ORIGIN, purpose, SystemTime::now()).await.unwrap();
        let query = idp.sign_in(&begun.address, email, changed).await;
        Self {
            idp,
            sso,
            cookie: begun.cookie,
            query,
            _dir: dir,
        }
    }

    async fn finish(&self, query: &str, cookie: &str, after: Duration) -> Result<Done, SsoError> {
        let now = SystemTime::now() + after;
        self.sso.finish(ORIGIN, query, cookie, now).await
    }

    async fn asked(&self) -> usize {
        let requests = self.idp.tls.server().received_requests().await.unwrap();
        let to_token = requests.iter().filter(|one| one.url.path() == "/token");
        to_token.count()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_person_of_the_list_comes_back_with_the_purpose_of_the_login() {
    for purpose in [
        Purpose::SignIn,
        Purpose::Confirm {
            session: vec![1, 2, 3],
            place: Place::Servers,
        },
    ] {
        let login = Login::of(purpose.clone(), "Person@Example.com", &json!({})).await;
        assert!(!login.cookie.contains(SECRET));
        let done = login.finish(&login.query, &login.cookie, Duration::ZERO);
        let expected = Done {
            person: person(&login.sso, PERSON),
            purpose,
        };
        assert_eq!(done.await.unwrap(), expected);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_that_does_not_belong_to_the_login_is_refused_before_the_code_is_used() {
    let login = Login::of(Purpose::SignIn, PERSON, &json!({})).await;
    let other = login.sso.begin(ORIGIN, Purpose::SignIn, SystemTime::now());
    let other = other.await.unwrap().cookie;
    let foreign = TempDir::new().unwrap();
    let foreign = login.idp.sso(foreign.path(), &["example.com"]).await;
    let foreign = foreign.begin(ORIGIN, Purpose::SignIn, SystemTime::now());
    let foreign = foreign.await.unwrap().cookie;
    let (query, cookie) = (login.query.as_str(), login.cookie.as_str());
    let cases = [
        // The cookie of another login, of another process, and none.
        (query.to_owned(), other.as_str(), Duration::ZERO),
        (query.to_owned(), foreign.as_str(), Duration::ZERO),
        (query.to_owned(), "", Duration::ZERO),
        (query.to_owned(), "AAAA", Duration::ZERO),
        // Another state, none, and a code that is there twice or not at all.
        ("code=a&state=guess".to_owned(), cookie, Duration::ZERO),
        ("code=a".to_owned(), cookie, Duration::ZERO),
        (format!("{query}&code=b"), cookie, Duration::ZERO),
        (query.replace("code=", "x="), cookie, Duration::ZERO),
        // Another provider, and too late.
        (
            format!("{query}&iss=https%3A%2F%2Fevil.test"),
            cookie,
            Duration::ZERO,
        ),
        (query.to_owned(), cookie, TICKET_LIFE),
    ];
    for (query, cookie, after) in cases {
        let refused = login.finish(&query, cookie, after).await;
        assert!(
            matches!(refused, Err(SsoError::Ticket)),
            "{query} {cookie}: {refused:?}"
        );
    }
    assert_eq!(login.asked().await, 0);
    let named = format!("{query}&iss={}", login.idp.issuer());
    assert!(login.finish(&named, cookie, Duration::ZERO).await.is_ok());
}

/// RFC 9207, 2.4 and 3: the configuration tells whether the name must be there.
#[tokio::test(flavor = "current_thread")]
async fn a_provider_that_says_it_names_itself_must_do_so_before_the_code_is_used() {
    const TOLD: &str = "authorization_response_iss_parameter_supported";
    let idp = Idp::telling(&json!({ TOLD: true })).await;
    let login = Login::at(idp, Purpose::SignIn, PERSON, &json!({})).await;
    let refused = login.finish(&login.query, &login.cookie, Duration::ZERO);
    let refused = refused.await;
    assert!(matches!(refused, Err(SsoError::NoIssuer)), "{refused:?}");
    assert_eq!(login.asked().await, 0);
    let named = format!("{}&iss={}", login.query, login.idp.issuer());
    let done = login.finish(&named, &login.cookie, Duration::ZERO).await;
    assert!(done.is_ok(), "{done:?}");

    let idp = Idp::telling(&json!({ TOLD: false })).await;
    let login = Login::at(idp, Purpose::SignIn, PERSON, &json!({})).await;
    let done = login.finish(&login.query, &login.cookie, Duration::ZERO);
    assert!(done.await.is_ok());
}

#[tokio::test(flavor = "current_thread")]
async fn what_the_provider_refuses_is_told_without_text_that_breaks_the_log() {
    let login = Login::of(Purpose::SignIn, PERSON, &json!({})).await;
    let state = login.query.split_once('&').unwrap().1;
    let cancelled = format!("error=access_denied&{state}");
    let cancelled = login
        .finish(&cancelled, &login.cookie, Duration::ZERO)
        .await;
    assert!(
        matches!(cancelled, Err(SsoError::Cancelled)),
        "{cancelled:?}"
    );
    let other = format!("error=bad%0A%1B%5Bthing{}&{state}", "a".repeat(100));
    let other = login.finish(&other, &login.cookie, Duration::ZERO).await;
    let Err(SsoError::Refusal(told)) = other else {
        panic!("{other:?}");
    };
    assert!(told.starts_with("bad[thing") && told.len() == 64, "{told}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_person_who_is_not_on_the_list_is_refused() {
    let login = Login::of(Purpose::SignIn, "person@evil.test", &json!({})).await;
    let refused = login
        .finish(&login.query, &login.cookie, Duration::ZERO)
        .await;
    assert!(
        matches!(&refused, Err(SsoError::NotAllowed(email)) if email == "person@evil.test"),
        "{refused:?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_login_ends_with_the_settings_it_started_with() {
    let login = Login::of(Purpose::SignIn, PERSON, &json!({})).await;
    login.sso.remove().unwrap();
    let refused = login
        .finish(&login.query, &login.cookie, Duration::ZERO)
        .await;
    assert!(matches!(refused, Err(SsoError::Off)), "{refused:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn only_a_confirmation_needs_a_new_login_at_the_provider() {
    let old = json!({ "auth_time": seconds(SystemTime::now()) - 3600 });
    let confirm = Purpose::Confirm {
        session: vec![1],
        place: Place::Settings,
    };
    let login = Login::of(confirm, PERSON, &old).await;
    let refused = login
        .finish(&login.query, &login.cookie, Duration::ZERO)
        .await;
    assert!(
        matches!(refused, Err(SsoError::Provider(OidcError::Stale))),
        "{refused:?}"
    );
    let login = Login::of(Purpose::SignIn, PERSON, &old).await;
    let done = login
        .finish(&login.query, &login.cookie, Duration::ZERO)
        .await;
    assert!(done.is_ok(), "{done:?}");
}
