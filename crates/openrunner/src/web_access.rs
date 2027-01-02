//! What the web interface answers about its own login: the way through a
//! login provider, and the changes of the password, of the token for MCP and
//! of the provider. Each change needs the word of the user again, so that an
//! open session alone takes the server from nobody. Neither an MCP client
//! nor a center reaches any of it.

use std::time::SystemTime;

use hyper::body::Incoming;
use hyper::{Request, StatusCode};
use openrunner_protocol::oidc::{OidcError, Origin};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Answer, BAD_REQUEST, FILE_CHANGED, INVALID_SETTING, Refusal, Site, WRONG_PASSWORD, cookie,
    json_answer, read_as, read_form, set_cookie, set_cookie_for, text_answer,
};
use crate::access::{Access, User, Word};
use crate::config::LogLevel;
use crate::password::{MIN_LENGTH, PasswordHash};
use crate::sso::{self, Change, Done, Person, Place, Purpose, Sso, SsoError, TICKET_LIFE};
use crate::token::{self, TokenHash};

/// Holds a login on its way to the provider and back.
const TICKET_COOKIE: &str = "__Host-openrunner-sso";

const USER_KEY: &str = "web_admin_user";
const PASSWORD_KEY: &str = "web_admin_password_hash";
const MCP_KEY: &str = "mcp_token_hash";

/// The longest name of the admin.
const USER_LIMIT: usize = 128;

const SSO_OFF: Refusal = Refusal::new(StatusCode::CONFLICT, "sso_off");
/// The provider can send a browser back only to the address of `web_url`.
const NO_WEB_URL: Refusal = Refusal::new(StatusCode::CONFLICT, "no_web_url");
const SHORT_PASSWORD: Refusal = Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "short_password");
/// The user is a person of the provider and has not signed in again.
pub(super) const NOT_CONFIRMED: Refusal = Refusal::new(StatusCode::FORBIDDEN, "not_confirmed");

/// A path about the login that needs an open session.
#[derive(Clone, Copy)]
pub(super) enum AccessPath {
    Show,
    Password,
    McpToken,
    RemoveMcpToken,
    Sso,
    RemoveSso,
    /// Starts the new login that confirms a change.
    Confirm,
}

impl AccessPath {
    /// The path behind `/api/access/` with the parts `rest`.
    pub(super) fn of(rest: &[&str]) -> Option<Self> {
        match rest {
            [] => Some(Self::Show),
            ["password"] => Some(Self::Password),
            ["mcp-token"] => Some(Self::McpToken),
            ["mcp-token", "remove"] => Some(Self::RemoveMcpToken),
            ["sso"] => Some(Self::Sso),
            ["sso", "remove"] => Some(Self::RemoveSso),
            ["confirm"] => Some(Self::Confirm),
            _ => None,
        }
    }

    pub(super) const fn methods(self) -> &'static str {
        match self {
            Self::Show => "GET",
            _ => "POST",
        }
    }
}

impl From<SsoError> for Refusal {
    fn from(error: SsoError) -> Self {
        match error {
            SsoError::Off => SSO_OFF,
            SsoError::Value(key) => Self {
                key: Some(key),
                ..INVALID_SETTING
            },
            SsoError::Changed => FILE_CHANGED,
            SsoError::Provider(reason) => Self {
                failure: Some(format!("the login provider cannot be used: {reason}")),
                ..Self::new(StatusCode::BAD_GATEWAY, "sso_provider")
            },
            SsoError::Ticket
            | SsoError::NoIssuer
            | SsoError::Cancelled
            | SsoError::Refusal(_)
            | SsoError::NotAllowed(_)
            | SsoError::File(_)
            | SsoError::Random(_)
            | SsoError::Seal
            | SsoError::Task(_) => Self::internal(&error),
        }
    }
}

/// The password of the admin; none from a person.
#[derive(Deserialize)]
struct Typed {
    password: Option<String>,
}

#[derive(Deserialize)]
struct NewPassword {
    password: Option<String>,
    user: String,
    new: String,
}

#[derive(Deserialize)]
struct NewSso {
    password: Option<String>,
    sso: Change,
}

#[derive(Deserialize)]
struct Confirmed {
    place: Place,
}

/// Fails unless the user of the session of `token` confirms a change, with
/// the `password` or with a new login at the provider.
pub(super) async fn check_word(
    access: &Access,
    token: &str,
    user: &User,
    password: Option<String>,
) -> Result<Word, Refusal> {
    let vouched = access.vouches(token, password).await;
    let word = vouched.map_err(|error| Refusal::internal(&error))?;
    word.ok_or(if user.is_person {
        NOT_CONFIRMED
    } else {
        WRONG_PASSWORD
    })
}

/// The user of an open session who asks for a change of the login.
#[derive(Clone, Copy)]
struct Asker<'a> {
    /// The token of the session.
    token: &'a str,
    user: &'a User,
    site: &'a Site,
}

impl Asker<'_> {
    async fn check(self, password: Option<String>) -> Result<Word, Refusal> {
        check_word(&self.site.access, self.token, self.user, password).await
    }
}

/// Answers a path about the login for `user`, whose session has `token`.
pub(super) async fn answer(
    path: AccessPath,
    request: Request<Incoming>,
    (token, user): (&str, &User),
    site: &Site,
) -> Result<Answer, Refusal> {
    let asker = Asker { token, user, site };
    let answer = match path {
        AccessPath::Show => return Ok(shown(user, site)),
        AccessPath::Confirm => return confirm(request, asker).await,
        AccessPath::Password => set_password(request, asker).await,
        AccessPath::McpToken => make_mcp_token(request, asker).await,
        AccessPath::Sso => set_sso(request, asker).await,
        AccessPath::RemoveMcpToken | AccessPath::RemoveSso => remove(path, request, asker).await,
    }?;
    site.manager.end_open_ways();
    site.log(
        LogLevel::Info,
        &format!("{} changed the login of the web interface", user.name),
    );
    Ok(json_answer(&answer))
}

async fn set_password(request: Request<Incoming>, asker: Asker<'_>) -> Result<Value, Refusal> {
    let NewPassword {
        password,
        user,
        new,
    } = read_as(request).await?;
    let name = admin_name(&user)?;
    if new.chars().count() < MIN_LENGTH {
        return Err(SHORT_PASSWORD);
    }
    asker.check(password).await?;
    change_password(name, new, asker.site).await?;
    Ok(json!({}))
}

/// Puts a new token for MCP in use, which only this answer shows.
async fn make_mcp_token(request: Request<Incoming>, asker: Asker<'_>) -> Result<Value, Refusal> {
    let Typed { password } = read_as(request).await?;
    asker.check(password).await?;
    let made = token::random().map_err(|error| Refusal::internal(&error))?;
    let hash = TokenHash::of(&made).to_string();
    let manager = &asker.site.manager;
    manager.set_access(&[(MCP_KEY, Some(hash))]).await?;
    Ok(json!({ "token": made }))
}

async fn set_sso(request: Request<Incoming>, asker: Asker<'_>) -> Result<Value, Refusal> {
    let NewSso { password, sso } = read_as(request).await?;
    let access = &asker.site.access;
    if access.url().is_none() {
        return Err(NO_WEB_URL);
    }
    let word = asker.check(password).await?;
    let saved = provider(access)?.save(sso).await;
    if saved.is_err() {
        // A wrong address of the provider is corrected without a new login.
        access.give_back(asker.token, word);
    }
    saved?;
    Ok(json!({}))
}

async fn remove(
    path: AccessPath,
    request: Request<Incoming>,
    asker: Asker<'_>,
) -> Result<Value, Refusal> {
    let Typed { password } = read_as(request).await?;
    asker.check(password).await?;
    if matches!(path, AccessPath::RemoveSso) {
        provider(&asker.site.access)?.remove()?;
    } else {
        asker.site.manager.set_access(&[(MCP_KEY, None)]).await?;
    }
    Ok(json!({}))
}

fn provider(access: &Access) -> Result<&Sso, Refusal> {
    access.sso().ok_or(SSO_OFF)
}

fn admin_name(name: &str) -> Result<String, Refusal> {
    let name = name.trim();
    if name.is_empty() || name.len() > USER_LIMIT || name.chars().any(char::is_control) {
        return Err(Refusal {
            key: Some(USER_KEY),
            ..INVALID_SETTING
        });
    }
    Ok(name.to_owned())
}

async fn change_password(name: String, new: String, site: &Site) -> Result<(), Refusal> {
    let hash = tokio::task::spawn_blocking(move || PasswordHash::new(&new)).await;
    let hash = hash
        .map_err(|error| Refusal::internal(&error))?
        .map_err(|error| Refusal::internal(&error))?;
    let values = [
        (USER_KEY, Some(name)),
        (PASSWORD_KEY, Some(hash.to_string())),
    ];
    Ok(site.manager.set_access(&values).await?)
}

/// What the page shows of the login. No secret and no hash is in it.
fn shown(user: &User, site: &Site) -> Answer {
    let access = &site.access;
    let sso = access.sso();
    let settings = sso.and_then(Sso::settings);
    let settings = settings.map(|settings| {
        json!({
            "issuer": settings.issuer,
            "client_id": settings.client_id,
            "has_secret": settings.has_secret(),
            "allowed": settings.allowed,
        })
    });
    let admin = access.admin();
    let locked: Vec<&str> = [USER_KEY, PASSWORD_KEY, MCP_KEY]
        .into_iter()
        .filter(|key| site.manager.is_locked(key))
        .collect();
    json_answer(&json!({
        "user": user.name,
        "is_person": user.is_person,
        "is_confirmed": user.is_confirmed,
        "admin": admin,
        "min_password": MIN_LENGTH,
        "has_mcp_token": access.has_mcp_token(),
        "mcp_url": access.url().map(|url| format!("{url}{}", crate::mcp::PATH)),
        "locked": locked,
        "sso": settings,
        "sso_is_broken": sso.is_some_and(Sso::is_broken),
        "redirect": access.url().map(|url| format!("{url}{}", sso::CALLBACK)),
        "logout_notice": access.url().map(|url| format!("{url}{}", sso::NOTICE)),
    }))
}

/// The address that a provider sends browsers back to, for a page that was
/// opened under it. A browser that uses another name of the server would not
/// have the cookie of the login there. The host does not tell the address,
/// because a proxy may send its own.
fn origin(request: &Request<Incoming>, access: &Access) -> Option<String> {
    let page = super::only_value(request.headers(), &hyper::header::ORIGIN)?;
    access.url().filter(|url| url == page)
}

/// The address under which the login page offers the way through the
/// provider; none without one.
pub(super) fn state(access: &Access) -> Answer {
    let has_settings = access.sso().is_some_and(|sso| sso.settings().is_some());
    json_answer(&json!({ "origin": access.url().filter(|_| has_settings) }))
}

/// Starts a login that opens a session.
pub(super) async fn start(request: Request<Incoming>, access: &Access) -> Result<Answer, Refusal> {
    let origin = origin(&request, access).ok_or(SSO_OFF)?;
    let _: Value = read_as(request).await?;
    begin(access, &origin, Purpose::SignIn).await
}

async fn confirm(request: Request<Incoming>, asker: Asker<'_>) -> Result<Answer, Refusal> {
    let access = &asker.site.access;
    let origin = origin(&request, access).ok_or(SSO_OFF)?;
    let Confirmed { place } = read_as(request).await?;
    if !asker.user.is_person {
        return Err(BAD_REQUEST);
    }
    let session = token::id(asker.token);
    begin(access, &origin, Purpose::Confirm { session, place }).await
}

async fn begin(access: &Access, origin: &str, purpose: Purpose) -> Result<Answer, Refusal> {
    let sso = provider(access)?;
    let begun = sso.begin(origin, purpose, SystemTime::now()).await?;
    let mut answer = json_answer(&json!({ "address": begun.address }));
    // The provider sends the browser back from another site, and a stricter
    // cookie would stay behind then.
    set_cookie_for(
        &mut answer,
        TICKET_COOKIE,
        &begun.cookie,
        TICKET_LIFE,
        "Lax",
    )?;
    Ok(answer)
}

/// Ends the session of the request. For a person of the provider it tells the
/// address that ends the session there too, because anybody at this browser
/// could sign in again without a password otherwise.
pub(super) async fn sign_out(request: &Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    let token = cookie(request.headers(), super::COOKIE);
    let ended = token.and_then(|token| site.access.logout(token));
    let address = match ended {
        Some((person, origin)) => at_provider(&person, &origin, site).await,
        None => None,
    };
    let mut answer = json_answer(&json!({ "address": address }));
    set_cookie(&mut answer, super::COOKIE, "", std::time::Duration::ZERO)?;
    Ok(answer)
}

async fn at_provider(person: &Person, origin: &Origin, site: &Site) -> Option<String> {
    let server = site.access.url()?;
    let left = site.access.sso()?.leave(&server, person, origin).await;
    left.unwrap_or_else(|error| {
        let email = &person.email;
        let line = format!("{email} signed out here but not at the login provider: {error}");
        site.log(LogLevel::Warn, &line);
        None
    })
}

/// Ends a login with what the provider sent the browser back with. Every end
/// leads to a page of the web interface, which tells what went wrong.
pub(super) async fn finish(request: &Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    let (path, session) = match finished(request, site).await {
        Ok((place, session)) => (place.to_owned(), session),
        Err(error) => {
            let line = format!("A login through the provider was refused: {error}");
            // Everybody can send an answer to no login.
            let level = match error {
                SsoError::Ticket | SsoError::Off => LogLevel::Debug,
                _ => LogLevel::Warn,
            };
            site.log(level, &line);
            (format!("/?sso={}", reason(&error)), None)
        }
    };
    let mut answer = text_answer("text/html; charset=utf-8", onward(&path));
    set_cookie_for(
        &mut answer,
        TICKET_COOKIE,
        "",
        std::time::Duration::ZERO,
        "Lax",
    )?;
    if let Some(token) = session {
        set_cookie(
            &mut answer,
            super::COOKIE,
            &token,
            crate::access::PERSON_LIFE,
        )?;
    }
    Ok(answer)
}

/// Takes what the provider tells from server to server about a person who
/// signed out there (`OpenID` Connect Back-Channel Logout 1.0). A right notice
/// is answered as such also when no session is open any more, because the
/// provider repeats it otherwise.
pub(super) async fn hear(request: Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    super::check_server(&request, site)?;
    super::check_method(&request, "POST")?;
    let sso = site.access.sso().filter(|sso| sso.settings().is_some());
    let sso = sso.ok_or(super::NOT_FOUND)?;
    let form = read_form(request).await?;
    let token = only_field(&form, "logout_token").ok_or(BAD_REQUEST)?;
    let ended = match sso.ended(&token, SystemTime::now()).await {
        Ok(ended) => ended,
        Err(SsoError::Provider(reason @ OidcError::Notice(_))) => {
            // Everybody can send one.
            let line = format!("A notice of a sign-out was refused: {reason}");
            site.log(LogLevel::Debug, &line);
            return Err(BAD_REQUEST);
        }
        Err(error) => return Err(error.into()),
    };
    for email in site.access.end_from(&ended) {
        let line = format!("{email} was signed out by the login provider");
        site.log(LogLevel::Info, &line);
    }
    Ok(json_answer(&json!({})))
}

/// The value of the field `name`, when `form` has it once.
fn only_field(form: &[u8], name: &str) -> Option<String> {
    let mut values = url::form_urlencoded::parse(form).filter(|(known, _)| known == name);
    match (values.next(), values.next()) {
        (Some((_, value)), None) => Some(value.into_owned()),
        _ => None,
    }
}

/// The page to go on with, and the token of the session that the login
/// opened.
async fn finished(
    request: &Request<Incoming>,
    site: &Site,
) -> Result<(&'static str, Option<String>), SsoError> {
    let query = request.uri().query().unwrap_or_default();
    if sso::is_after_logout(query) {
        return Ok(("/", None));
    }
    let access = &site.access;
    let sso = access.sso().ok_or(SsoError::Off)?;
    let origin = access.url().ok_or(SsoError::Ticket)?;
    let ticket = cookie(request.headers(), TICKET_COOKIE).ok_or(SsoError::Ticket)?;
    let done = sso
        .finish(&origin, query, ticket, SystemTime::now())
        .await?;
    let Done {
        person,
        origin,
        purpose,
    } = done;
    match purpose {
        Purpose::SignIn => {
            let line = format!("{} signed in through the login provider", person.email);
            let token = access.sign_in(person, origin)?;
            site.log(LogLevel::Info, &line);
            Ok(("/", Some(token)))
        }
        Purpose::Confirm { session, place } => {
            if !access.confirm(&session, &person, origin) {
                return Err(SsoError::Ticket);
            }
            let page = match place {
                Place::Settings => "/#/settings?group=access",
                Place::Servers => "/#/servers",
            };
            Ok((page, None))
        }
    }
}

/// The name of `error` for the page.
const fn reason(error: &SsoError) -> &'static str {
    match error {
        SsoError::NotAllowed(_) => "not_allowed",
        SsoError::Provider(OidcError::NoEmail | OidcError::Unverified) => "no_email",
        SsoError::Cancelled => "cancelled",
        SsoError::Ticket | SsoError::Changed | SsoError::Off => "expired",
        _ => "failed",
    }
}

/// A page that leads on to `path` of this server. A browser sends the strict
/// cookies of the server only when a page of the server itself leads there,
/// which the answer of a provider is not.
fn onward(path: &str) -> String {
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"refresh\" content=\"0;url={path}\">\
         <title>OpenRunner</title></head>\
         <body><a href=\"{path}\">OpenRunner</a></body></html>\n"
    )
}
