//! What a configure and a removal ask a Gitea server beside its runner
//! service: where the server is, and the calls of its REST interface that
//! need the access token of an account.

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::gitea::{
    CALL_TIMEOUT, Gitea, GiteaError, NO_IDENTITY, Registered, RunnerAnswer, refuse_redirect,
};
use crate::github::Secret;
use crate::http::{self, HttpError, MAX_BODY_BYTES};

/// A server and the part of it that a registration belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub server: Gitea,
    /// The address of the server, without a `/` at its end.
    pub server_url: String,
    /// The owner (`owner`) or the repository (`owner/repo`); none for the
    /// whole server.
    pub scope: Option<String>,
}

#[derive(Deserialize)]
struct TokenAnswer {
    token: String,
}

#[derive(Deserialize)]
struct AccountAnswer {
    login: String,
}

/// Whether `text` is `owner` or `owner/repo` in the characters that a Gitea
/// server allows in them, so that it stays one part of a path each.
#[must_use]
pub fn is_scope(text: &str) -> bool {
    let is_name = |name: &str| {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        !matches!(name, "" | "." | "..") && name.chars().all(allowed)
    };
    text.split('/').count() <= 2 && text.split('/').all(is_name)
}

/// The places that `address` can mean, the longest scope first: the server
/// itself can be in a directory, so the path alone does not tell.
fn places(address: &str, allow_http: bool) -> Result<Vec<Site>, GiteaError> {
    // Refuses an address that is not permitted.
    Gitea::reached(address, allow_http)?;
    let url = Url::parse(address).map_err(|_| GiteaError::Address("it is not a URL"))?;
    let path = url.path().trim_matches('/').to_owned();
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let mut places = Vec::new();
    for length in (0..=parts.len().min(2)).rev() {
        let (directory, scope) = parts.split_at(parts.len() - length);
        let scope = scope.join("/");
        if length > 0 && !is_scope(&scope) {
            continue;
        }
        let mut root = url.clone();
        root.set_path(&directory.join("/"));
        let server_url = root.as_str().trim_end_matches('/').to_owned();
        places.push(Site {
            server: Gitea::reached(&server_url, allow_http)?,
            server_url,
            scope: (length > 0).then_some(scope),
        });
    }
    Ok(places)
}

/// Finds the server that `address` leads to, by asking each place that it
/// can mean for its runner service. An `http` address needs `allow_http`.
///
/// # Errors
///
/// Fails when the address is refused, the server cannot be reached, or no
/// place answers.
pub async fn find_site(
    client: &Client,
    address: &str,
    allow_http: bool,
    name: &str,
) -> Result<Site, GiteaError> {
    let mut moved = None;
    for site in places(address, allow_http)? {
        match site.server.ping(client, name).await {
            Ok(()) => return Ok(site),
            Err(error @ GiteaError::Http(HttpError::Transport { .. })) => return Err(error),
            Err(error @ GiteaError::Moved { .. }) => moved = Some(error),
            Err(_) => {}
        }
    }
    Err(moved.unwrap_or(GiteaError::Address("no Gitea server answers there")))
}

impl Site {
    /// A token that registers a runner in the scope.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses `pat` or does not know the scope.
    pub async fn registration_token(
        &self,
        client: &Client,
        pat: &Secret,
    ) -> Result<Secret, GiteaError> {
        let url = self.runners(client, pat).await? + "/registration-token";
        let body = send(client, Method::POST, &url, pat, None).await?;
        let answer: TokenAnswer = read(&url, &body)?;
        if answer.token.is_empty() {
            let reason = "it has no token";
            return Err(GiteaError::Invalid { url, reason });
        }
        Ok(Secret::new(answer.token))
    }

    /// Makes a registration with the name `name` in the scope. Only a
    /// Forgejo server has this call.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses `pat` or does not know the scope, and
    /// when the answer lacks the number, the UUID or the token.
    pub async fn create_runner(
        &self,
        client: &Client,
        pat: &Secret,
        name: &str,
        ephemeral: bool,
    ) -> Result<Registered, GiteaError> {
        let url = self.runners(client, pat).await?;
        let new = json!({ "name": name, "ephemeral": ephemeral });
        let body = send(client, Method::POST, &url, pat, Some(&new)).await?;
        let answer: RunnerAnswer = read(&url, &body)?;
        let registered = answer.registered().filter(|registered| registered.id > 0);
        let reason = NO_IDENTITY;
        let registered = registered.ok_or(GiteaError::Invalid { url, reason })?;
        // The answer does not repeat what was asked for.
        Ok(Registered {
            name: name.to_owned(),
            ephemeral,
            ..registered
        })
    }

    /// The address that the scope has on the server.
    #[must_use]
    pub fn url(&self) -> String {
        match &self.scope {
            Some(scope) => format!("{}/{scope}", self.server_url),
            None => self.server_url.clone(),
        }
    }

    /// Deletes the registration with the number `id`.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses `pat` or has no such registration in
    /// the scope.
    pub async fn delete_runner(
        &self,
        client: &Client,
        pat: &Secret,
        id: i64,
    ) -> Result<(), GiteaError> {
        let url = format!("{}/{id}", self.runners(client, pat).await?);
        send(client, Method::DELETE, &url, pat, None)
            .await
            .map(drop)
    }

    /// The address of the registrations of the scope. An owner is an
    /// organization or the account of `pat`; no token opens the
    /// registrations of another account.
    async fn runners(&self, client: &Client, pat: &Secret) -> Result<String, GiteaError> {
        let rest = format!("{}/api/v1", self.server_url);
        let place = match self.scope.as_deref() {
            None => "admin".to_owned(),
            Some(scope) if scope.contains('/') => format!("repos/{scope}"),
            Some(owner) if is_account(client, &rest, pat, owner).await? => "user".to_owned(),
            Some(owner) => format!("orgs/{owner}"),
        };
        Ok(format!("{rest}/{place}/actions/runners"))
    }
}

/// Whether `owner` is the account that `pat` belongs to. A token that may
/// not read its account belongs to no owner here.
async fn is_account(
    client: &Client,
    rest: &str,
    pat: &Secret,
    owner: &str,
) -> Result<bool, GiteaError> {
    let url = format!("{rest}/user");
    match send(client, Method::GET, &url, pat, None).await {
        Ok(body) => {
            let account: AccountAnswer = read(&url, &body)?;
            Ok(account.login.eq_ignore_ascii_case(owner))
        }
        Err(GiteaError::Http(HttpError::Status { status, .. }))
            if status == StatusCode::FORBIDDEN =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Sends one request with the access token `pat` and the JSON `content`;
/// returns the body of an answer that is a success.
async fn send(
    client: &Client,
    method: Method,
    url: &str,
    pat: &Secret,
    content: Option<&Value>,
) -> Result<Vec<u8>, GiteaError> {
    let mut token = HeaderValue::from_str(&format!("token {}", pat.expose()))
        .map_err(|_| GiteaError::Header("access token"))?;
    token.set_sensitive(true);
    let mut request = client
        .request(method, url)
        .timeout(CALL_TIMEOUT)
        .header(AUTHORIZATION, token);
    if let Some(content) = content {
        request = request
            .header(CONTENT_TYPE, "application/json")
            .body(content.to_string());
    }
    let response = request
        .send()
        .await
        .map_err(|source| HttpError::Transport {
            url: url.to_owned(),
            source,
        })?;
    let status = response.status();
    refuse_redirect(url, status, response.headers())?;
    let body = http::body_within(response, url, MAX_BODY_BYTES).await?;
    if !status.is_success() {
        return Err(HttpError::Status {
            url: url.to_owned(),
            status,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
        .into());
    }
    Ok(body)
}

fn read<A: serde::de::DeserializeOwned>(url: &str, body: &[u8]) -> Result<A, GiteaError> {
    serde_json::from_slice(body).map_err(|error| GiteaError::Body {
        url: url.to_owned(),
        line: error.line(),
        column: error.column(),
    })
}

#[cfg(test)]
#[path = "gitea_admin_tests.rs"]
mod tests;
