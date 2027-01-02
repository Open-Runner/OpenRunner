//! The client of an `OpenID` Connect provider that signs people in to the web
//! interface: the authorization code flow with PKCE, a state and a nonce.
//!
//! The ID token comes from the token endpoint itself over TLS, so the
//! certificate of that server stands for the signature of the token (`OpenID`
//! Connect Core 1.0, 3.1.3.7, number 6). Only [`logout`] reads the keys of
//! the provider.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::digest::{SHA256, digest};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use reqwest::Client;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde::Deserialize;
use serde_json::Value;
use url::{Url, form_urlencoded};

use crate::github::Secret;
use crate::http::{self, HttpError};
use crate::oauth::{FORM, form};

#[path = "oidc_logout.rs"]
pub mod logout;

use logout::ProviderSession;

/// How much the clocks of the two servers may differ.
const SKEW: u64 = 60;

/// The longest e-mail address (RFC 5321, 4.5.3.1.3, without the brackets).
const ADDRESS_LIMIT: usize = 254;

/// The longest answer of a provider. Its documents have a few kilobytes.
const ANSWER_LIMIT: usize = 256 * 1024;

/// How long a provider may take for one answer, since a person waits for it.
/// The end of a login can need three.
const ANSWER_TIME: Duration = Duration::from_secs(8);

/// The longest ID token that goes back to the provider at the end of a
/// session. It is part of an address, and servers take about 8 KB of one.
const HINT_LIMIT: usize = 4096;

const DISCOVERY: &str = ".well-known/openid-configuration";

const JSON: &str = "application/json";

/// The servers on which Microsoft signs the accounts of an organization in.
/// They never tell whether an address is verified.
const MICROSOFT: [&str; 3] = [
    "login.microsoftonline.com",
    "login.microsoftonline.us",
    "login.partner.microsoftonline.cn",
];

/// The tenant of Microsoft that holds the accounts of everybody.
const MICROSOFT_PERSONAL: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";

/// The server of Google, which takes no `prompt=login`.
const GOOGLE: &str = "accounts.google.com";

#[derive(Debug, thiserror::Error)]
pub enum OidcError {
    #[error("the address of the provider is not an https address without a query")]
    Issuer,
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("the provider gave no usable configuration: {0}")]
    Configuration(&'static str),
    #[error("the provider gave no usable ID token: {0}")]
    Token(&'static str),
    #[error("the logout token cannot be used: {0}")]
    Notice(&'static str),
    #[error("the provider did not ask for the login again")]
    Stale,
    #[error("the ID token does not tell when the person signed in (auth_time)")]
    NoLoginTime,
    #[error("the provider names no e-mail address")]
    NoEmail,
    #[error("the e-mail address is not verified by the provider")]
    Unverified,
}

/// How the client proves itself at the token endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Proof {
    Basic,
    Post,
}

/// What a provider told about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    /// The name that each of its ID tokens carries.
    pub issuer: String,
    authorization: Url,
    token: Url,
    /// Where the provider tells more about a person.
    userinfo: Option<Url>,
    /// Where the provider publishes the keys with which it signs.
    keys: Option<Url>,
    /// Where a browser goes to sign the person out of the provider.
    end_session: Option<Url>,
    proof: Proof,
    /// Whether its ID tokens can tell when the person signed in. Google and
    /// GitLab never do; at Microsoft the admin turns it on.
    tells_login_time: bool,
    /// Whether each answer that it sends a browser back with names it
    /// (RFC 9207, 3).
    pub names_itself: bool,
}

/// The client that the admin registered at the provider. One without a secret
/// is a public client, which PKCE alone protects.
#[derive(Clone, Debug)]
pub struct Registered<'a> {
    pub id: &'a str,
    pub secret: Option<&'a Secret>,
    /// Where the provider sends the browser back to.
    pub redirect: &'a str,
}

/// The secrets of one login.
#[derive(Clone, Debug)]
pub struct Attempt {
    pub state: String,
    pub nonce: String,
    pub verifier: Secret,
    /// When the person must sign in anew, the time from which that counts.
    pub fresh_since: Option<SystemTime>,
}

#[derive(Deserialize)]
struct Configuration {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: Option<String>,
    // A login does not need the three below, so a wrong one refuses none.
    jwks_uri: Option<Value>,
    end_session_endpoint: Option<Value>,
    authorization_response_iss_parameter_supported: Option<Value>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    claims_supported: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TokenAnswer {
    id_token: Option<String>,
    access_token: Option<String>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: Audience,
    azp: Option<String>,
    exp: f64,
    iat: f64,
    nonce: Option<String>,
    auth_time: Option<f64>,
    /// The session at the provider. A login does not need it, so a wrong
    /// type refuses none.
    sid: Option<Value>,
    #[serde(flatten)]
    person: Person,
}

/// A login that the provider confirmed.
#[derive(Debug)]
pub struct Login {
    /// The e-mail address of the person, in lower case.
    pub email: String,
    pub origin: Origin,
}

/// Where a login came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub session: ProviderSession,
    /// The ID token, which tells the provider later whose session ends. None
    /// when it is too long for an address.
    pub token: Option<Secret>,
}

/// What the ID token or the userinfo endpoint tells about a person.
#[derive(Deserialize)]
struct Person {
    /// The name of the account at the provider.
    sub: Option<String>,
    email: Option<String>,
    email_verified: Option<Value>,
    /// The organization at Google that owns the account.
    hd: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

impl Audience {
    /// Whether the token is for `client`, and for others only when the
    /// provider names `client` as the one that asked (`azp`).
    fn is_for(&self, client: &str, asked_by: Option<&str>) -> bool {
        let is_named = match self {
            Self::One(one) => one == client,
            Self::Many(many) => {
                many.iter().any(|one| one == client) && (many.len() == 1 || asked_by.is_some())
            }
        };
        is_named && asked_by.is_none_or(|by| by == client)
    }
}

/// Reads what the provider at `issuer` tells about itself.
///
/// # Errors
///
/// Fails when `issuer` is no https address, the provider does not answer with
/// its configuration, or the configuration is for another issuer. The address
/// of Microsoft for every organization is such a one.
pub async fn discover(client: &Client, issuer: &str) -> Result<Provider, OidcError> {
    let base = https(issuer).ok_or(OidcError::Issuer)?;
    let base = base.as_str().trim_end_matches('/');
    let request = client.get(format!("{base}/{DISCOVERY}"));
    let request = request.header(ACCEPT, JSON).timeout(ANSWER_TIME);
    let told: Configuration = serde_json::from_slice(&answer(request).await?)
        .map_err(|_| OidcError::Configuration("it is not the expected JSON"))?;
    if told.issuer.trim_end_matches('/') != issuer.trim_end_matches('/') {
        return Err(OidcError::Configuration("it is for another issuer"));
    }
    let plain = |address: &str| Url::parse(address).ok().filter(is_plain_https);
    let optional = |address: &Value| address.as_str().and_then(plain);
    let endpoint = |address: &str| {
        plain(address).ok_or(OidcError::Configuration("an endpoint has no https address"))
    };
    Ok(Provider {
        authorization: endpoint(&told.authorization_endpoint)?,
        token: endpoint(&told.token_endpoint)?,
        userinfo: told
            .userinfo_endpoint
            .as_deref()
            .map(endpoint)
            .transpose()?,
        keys: told.jwks_uri.as_ref().and_then(optional),
        end_session: told.end_session_endpoint.as_ref().and_then(optional),
        proof: proof(told.token_endpoint_auth_methods_supported.as_deref())?,
        tells_login_time: told
            .claims_supported
            .is_some_and(|claims| claims.iter().any(|claim| claim == "auth_time")),
        names_itself: told.authorization_response_iss_parameter_supported
            == Some(Value::Bool(true)),
        issuer: told.issuer,
    })
}

/// `address` as an https address that a path can follow.
fn https(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    (is_plain_https(&url) && url.query().is_none()).then_some(url)
}

fn is_plain_https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

/// The first of the two ways with a secret that the provider takes. One that
/// names none takes `client_secret_basic` (`OpenID` Connect Discovery 1.0, 3).
fn proof(methods: Option<&[String]>) -> Result<Proof, OidcError> {
    let Some(methods) = methods else {
        return Ok(Proof::Basic);
    };
    let takes = |name: &str| methods.iter().any(|method| method == name);
    if takes("client_secret_basic") {
        Ok(Proof::Basic)
    } else if takes("client_secret_post") || takes("none") {
        Ok(Proof::Post)
    } else {
        Err(OidcError::Configuration(
            "it takes no client with a client secret",
        ))
    }
}

async fn answer(request: reqwest::RequestBuilder) -> Result<Vec<u8>, OidcError> {
    let response = request.send().await.map_err(|source| {
        let url = source.url().map_or_default(Url::to_string);
        HttpError::Transport {
            url,
            source: source.without_url(),
        }
    })?;
    Ok(http::success_body_within(response, ANSWER_LIMIT).await?)
}

impl Provider {
    /// The address at the provider where the login `attempt` starts.
    #[must_use]
    pub fn login(&self, client: &Registered<'_>, attempt: &Attempt) -> String {
        let challenge = digest(&SHA256, attempt.verifier.expose().as_bytes());
        let mut url = self.authorization.clone();
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", client.id)
            .append_pair("redirect_uri", client.redirect)
            .append_pair("scope", "openid email")
            .append_pair("state", &attempt.state)
            .append_pair("nonce", &attempt.nonce)
            .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(challenge))
            .append_pair("code_challenge_method", "S256");
        if attempt.fresh_since.is_some() {
            let prompt = if self.is_at(&[GOOGLE]) {
                "select_account"
            } else {
                "login"
            };
            query
                .append_pair("prompt", prompt)
                .append_pair("max_age", "0");
        }
        drop(query);
        url.into()
    }

    /// The address at the provider that ends the session of a person there,
    /// whose ID token was `token`, and then leads back to the redirect
    /// address of `client` (`OpenID` Connect RP-Initiated Logout 1.0, 2). None
    /// at a provider that has no such address.
    #[must_use]
    pub fn logout(&self, client: &Registered<'_>, token: Option<&Secret>) -> Option<String> {
        let mut url = self.end_session.clone()?;
        let mut query = url.query_pairs_mut();
        query
            .append_pair("client_id", client.id)
            .append_pair("post_logout_redirect_uri", client.redirect);
        if let Some(token) = token {
            query.append_pair("id_token_hint", token.expose());
        }
        drop(query);
        Some(url.into())
    }

    /// Exchanges the `code` that ended the login `attempt` for what the
    /// provider tells about the person.
    ///
    /// # Errors
    ///
    /// Fails when the provider refuses the code, or its ID token is for
    /// another client or login, is too old, or has no verified address.
    pub async fn exchange(
        &self,
        http: &Client,
        client: &Registered<'_>,
        attempt: &Attempt,
        code: &str,
        now: SystemTime,
    ) -> Result<Login, OidcError> {
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", client.redirect),
            ("code_verifier", attempt.verifier.expose()),
        ];
        let mut request = http
            .post(self.token.clone())
            .header(ACCEPT, JSON)
            .header(CONTENT_TYPE, FORM)
            .timeout(ANSWER_TIME);
        match (client.secret, self.proof) {
            (Some(secret), Proof::Basic) => {
                request = request.header(AUTHORIZATION, basic(client.id, secret)?);
            }
            (Some(secret), Proof::Post) => {
                fields.extend([("client_id", client.id), ("client_secret", secret.expose())]);
            }
            (None, _) => fields.push(("client_id", client.id)),
        }
        let told: TokenAnswer = serde_json::from_slice(&answer(request.body(form(&fields))).await?)
            .map_err(|_| OidcError::Token("the answer is not the expected JSON"))?;
        let token = told.id_token.ok_or(OidcError::Token("there is none"))?;
        let claims = claims(&token)?;
        self.check(&claims, client.id, attempt, now)?;
        let session = ProviderSession {
            id: claims
                .sid
                .as_ref()
                .and_then(Value::as_str)
                .map(str::to_owned),
            account: claims.person.sub.clone(),
        };
        let person = self.known(http, claims.person, told.access_token).await?;
        let token = Some(token).filter(|token| token.len() <= HINT_LIMIT);
        let token = token.map(Secret::new);
        Ok(Login {
            email: self.email(&person)?,
            origin: Origin { session, token },
        })
    }

    /// `person` of an ID token, or what the userinfo endpoint tells when the
    /// token leaves something out.
    async fn known(
        &self,
        http: &Client,
        person: Person,
        access: Option<String>,
    ) -> Result<Person, OidcError> {
        let (Some(userinfo), Some(access)) = (&self.userinfo, access) else {
            return Ok(person);
        };
        if self.is_complete(&person) {
            return Ok(person);
        }
        let more = told_about(http, userinfo, &access).await?;
        // The answer may be about somebody else (5.3.2).
        if more.sub.is_none() || more.sub != person.sub {
            return Err(OidcError::Token("the userinfo is about another person"));
        }
        Ok(more)
    }

    /// Whether the ID token tells all about the address. A provider may leave
    /// that to its userinfo endpoint (`OpenID` Connect Core 1.0, 5.4).
    fn is_complete(&self, person: &Person) -> bool {
        person.email.is_some() && (person.email_verified.is_some() || self.vouches(None))
    }

    fn email(&self, person: &Person) -> Result<String, OidcError> {
        let email = person.email.as_deref().map_or_default(str::trim);
        if !is_address(email) {
            return Err(OidcError::NoEmail);
        }
        let is_owned = !self.is_at(&[GOOGLE]) || is_of_google(email, person.hd.as_deref());
        if !is_owned || !self.vouches(person.email_verified.as_ref()) {
            return Err(OidcError::Unverified);
        }
        Ok(email.to_lowercase())
    }

    fn check(
        &self,
        claims: &Claims,
        client: &str,
        attempt: &Attempt,
        now: SystemTime,
    ) -> Result<(), OidcError> {
        if claims.iss != self.issuer {
            return Err(OidcError::Token("it is from another issuer"));
        }
        if !claims.aud.is_for(client, claims.azp.as_deref()) {
            return Err(OidcError::Token("it is for another client"));
        }
        let nonce = claims.nonce.as_deref().unwrap_or_default();
        if verify_slices_are_equal(nonce.as_bytes(), attempt.nonce.as_bytes()).is_err() {
            return Err(OidcError::Token("it is for another login"));
        }
        let now = seconds(now);
        if claims.exp <= now - skew() || claims.iat > now + skew() {
            return Err(OidcError::Token("its time is over or has not come"));
        }
        match (attempt.fresh_since, claims.auth_time) {
            (Some(since), Some(at)) if at < seconds(since) - skew() => Err(OidcError::Stale),
            // The browser can leave the demand for a new login out of the
            // address, and only this claim would show it.
            (Some(_), None) if self.tells_login_time => Err(OidcError::NoLoginTime),
            _ => Ok(()),
        }
    }

    /// Whether the provider stands for the address. Only an organization at
    /// Microsoft may leave that out: its own admin sets the addresses there.
    fn vouches(&self, verified: Option<&Value>) -> bool {
        match verified {
            Some(Value::Bool(is_verified)) => *is_verified,
            // Some providers write it as a text.
            Some(Value::String(text)) => text == "true",
            Some(_) => false,
            None => self.is_at(&MICROSOFT) && !self.issuer.contains(MICROSOFT_PERSONAL),
        }
    }

    fn is_at(&self, hosts: &[&str]) -> bool {
        let issuer = Url::parse(&self.issuer).ok();
        let host = issuer.as_ref().and_then(Url::host_str);
        host.is_some_and(|host| hosts.contains(&host))
    }
}

/// Whether Google itself stands for the address. Everybody can make a private
/// account there with the address of a company, and keeps it after leaving the
/// company; only an account of the company names it in `hd`.
fn is_of_google(email: &str, organization: Option<&str>) -> bool {
    organization.is_some() || email.to_lowercase().ends_with("@gmail.com")
}

/// What the provider tells at `userinfo` about the person of `access`.
async fn told_about(http: &Client, userinfo: &Url, access: &str) -> Result<Person, OidcError> {
    let mut bearer = HeaderValue::from_str(&format!("Bearer {access}"))
        .map_err(|_| OidcError::Token("the access token cannot be sent"))?;
    bearer.set_sensitive(true);
    let request = http.get(userinfo.clone()).header(AUTHORIZATION, bearer);
    let request = request.header(ACCEPT, JSON).timeout(ANSWER_TIME);
    serde_json::from_slice(&answer(request).await?)
        .map_err(|_| OidcError::Token("the userinfo is not the expected JSON"))
}

/// Whether `text` can be an address. It gets into the service log, so it has
/// no character that breaks a line there.
fn is_address(text: &str) -> bool {
    let is_shown = |letter: char| !letter.is_control() && !letter.is_whitespace();
    text.len() <= ADDRESS_LIMIT && text.contains('@') && text.chars().all(is_shown)
}

fn skew() -> f64 {
    Duration::from_secs(SKEW).as_secs_f64()
}

fn seconds(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// The header of a client with a secret (RFC 6749, 2.3.1).
fn basic(id: &str, secret: &Secret) -> Result<HeaderValue, OidcError> {
    let escaped = |text: &str| form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>();
    let pair = format!("{}:{}", escaped(id), escaped(secret.expose()));
    let mut value = HeaderValue::from_str(&format!("Basic {}", STANDARD.encode(pair)))
        .map_err(|_| OidcError::Token("the client cannot be named"))?;
    value.set_sensitive(true);
    Ok(value)
}

/// The claims of the ID token `token`.
fn claims(token: &str) -> Result<Claims, OidcError> {
    const BROKEN: OidcError = OidcError::Token("it cannot be read");
    let parts: Vec<&str> = token.split('.').collect();
    let [_, payload, _] = parts[..] else {
        return Err(BROKEN);
    };
    let payload = URL_SAFE_NO_PAD.decode(payload).map_err(|_| BROKEN)?;
    serde_json::from_slice(&payload).map_err(|_| BROKEN)
}

#[cfg(test)]
#[path = "oidc_tests.rs"]
mod tests;
