//! The github.com API calls of a GitHub App: the exchange that ends its
//! creation from a manifest, its installations, an installation token, the
//! repositories that token may see, and a registration or remove token for
//! one of them.

use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderValue, LOCATION};
use reqwest::{Client, Method, Response, Url};
use serde::Deserialize;

use crate::github::{
    self, ATTEMPTS, Api, GitHubUrl, RequestError, Scope, Secret, TokenAnswer, TokenKind,
};
use crate::http;
use crate::retry::{self, Retryable};

/// The most repositories that one installation is read for.
pub const REPOSITORY_LIMIT: usize = 1000;

/// The repositories and the installations of one answer.
const PAGE_SIZE: usize = 100;

/// The longest code of a manifest that is sent.
const CODE_LIMIT: usize = 128;

const GITHUB_JSON: &str = "application/vnd.github+json";
const API_VERSION: (&str, &str) = ("X-GitHub-Api-Version", "2022-11-28");

/// A GitHub App as its creation answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRegistration {
    pub id: u64,
    pub client_id: String,
    /// The name in the addresses of the App.
    pub slug: String,
    /// The account that owns the App.
    pub owner: String,
    /// The private key as PEM text.
    pub pem: Secret,
}

/// An account that installed the App.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    pub id: u64,
    pub account: String,
}

/// A repository that an installation may see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub url: GitHubUrl,
    /// False also when GitHub did not tell.
    pub is_private: bool,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
struct RegistrationAnswer {
    id: u64,
    client_id: String,
    slug: String,
    owner: Account,
    pem: String,
}

#[derive(Deserialize)]
struct InstallationAnswer {
    id: u64,
    account: Account,
}

#[derive(Deserialize)]
struct RepositoriesAnswer {
    total_count: usize,
    repositories: Vec<RepositoryAnswer>,
}

#[derive(Deserialize)]
struct RepositoryAnswer {
    name: String,
    owner: Account,
    #[serde(default)]
    private: bool,
}

/// What the address of a repository leads to.
enum Looked {
    Here(RepositoryAnswer),
    Moved(Url),
}

impl Api {
    /// Exchanges the `code` that ends the creation of an App from a manifest
    /// for the App and its private key. The call needs no authorization.
    ///
    /// # Errors
    ///
    /// Refuses a code that is no single path part before any request, and
    /// fails when every attempt fails, at once on 404, and when the answer
    /// has no key.
    pub async fn convert_manifest(
        &self,
        client: &Client,
        code: &str,
    ) -> Result<AppRegistration, RequestError> {
        if !is_code(code) {
            let endpoint = self.endpoint("app-manifests")?;
            return Err(github::invalid(&endpoint, "the code is not one of GitHub"));
        }
        let endpoint = self.endpoint(&format!("app-manifests/{code}/conversions"))?;
        let answer: RegistrationAnswer = self.call(client, Method::POST, &endpoint, None).await?;
        let pem = github::non_empty(&endpoint, Some(answer.pem), "the answer has no key")?;
        Ok(AppRegistration {
            id: answer.id,
            client_id: answer.client_id,
            slug: answer.slug,
            owner: answer.owner.login,
            pem,
        })
    }

    /// The first installations of the App that signed `assertion`.
    ///
    /// # Errors
    ///
    /// Fails when every attempt fails and at once on 404.
    pub async fn app_installations(
        &self,
        client: &Client,
        assertion: &Secret,
    ) -> Result<Vec<Installation>, RequestError> {
        let endpoint = self.endpoint(&format!("app/installations?per_page={PAGE_SIZE}"))?;
        let answer: Vec<InstallationAnswer> = self
            .call(client, Method::GET, &endpoint, Some(assertion))
            .await?;
        Ok(answer
            .into_iter()
            .map(|installation| Installation {
                id: installation.id,
                account: installation.account.login,
            })
            .collect())
    }

    /// A token that acts as the installation `installation` for one hour.
    ///
    /// # Errors
    ///
    /// Fails when every attempt fails, at once on 404, and when the answer
    /// has no token.
    pub async fn installation_token(
        &self,
        client: &Client,
        assertion: &Secret,
        installation: u64,
    ) -> Result<Secret, RequestError> {
        let endpoint = self.endpoint(&format!("app/installations/{installation}/access_tokens"))?;
        let answer: TokenAnswer = self
            .call(client, Method::POST, &endpoint, Some(assertion))
            .await?;
        github::non_empty(&endpoint, answer.token, "the answer has no token")
    }

    /// The repositories that the installation of `token` may see.
    ///
    /// # Errors
    ///
    /// Fails when a call fails, when a name is not the name of a repository,
    /// and when there are more than [`REPOSITORY_LIMIT`] repositories.
    pub async fn installation_repositories(
        &self,
        client: &Client,
        token: &Secret,
    ) -> Result<Vec<Repository>, RequestError> {
        let mut found = Vec::new();
        for page in 1..=REPOSITORY_LIMIT / PAGE_SIZE {
            let endpoint = self.endpoint(&format!(
                "installation/repositories?per_page={PAGE_SIZE}&page={page}"
            ))?;
            let answer: RepositoriesAnswer = self
                .call(client, Method::GET, &endpoint, Some(token))
                .await?;
            if answer.total_count > REPOSITORY_LIMIT {
                return Err(github::invalid(
                    &endpoint,
                    "there are too many repositories",
                ));
            }
            let is_last = answer.repositories.len() < PAGE_SIZE;
            for repository in answer.repositories {
                found.push(Repository {
                    url: repository_url(&endpoint, &repository)?,
                    is_private: repository.private,
                });
            }
            if is_last || found.len() >= answer.total_count {
                return Ok(found);
            }
        }
        Ok(found)
    }

    /// The address that the repository `url` has now, which is another one
    /// after a rename; none when `token` may see no repository there.
    ///
    /// # Errors
    ///
    /// Fails when every attempt fails, and when GitHub leads to another
    /// server or on and on, which gets no token.
    pub async fn current_repository(
        &self,
        client: &Client,
        url: &GitHubUrl,
        token: &Secret,
    ) -> Result<Option<GitHubUrl>, RequestError> {
        let mut endpoint = self.endpoint(&url.api_path())?;
        // GitHub leads from any old address straight to the present one.
        for _ in 0..2 {
            match self.looked(client, &endpoint, token).await {
                Ok(Looked::Here(found)) => return repository_url(&endpoint, &found).map(Some),
                Ok(Looked::Moved(next)) => endpoint = next,
                Err(error) if error.is_not_found() => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        Err(github::invalid(&endpoint, "it leads on once more"))
    }

    async fn looked(
        &self,
        client: &Client,
        endpoint: &Url,
        token: &Secret,
    ) -> Result<Looked, RequestError> {
        let authorization = Some(bearer_auth(endpoint, token)?);
        retry::with_retries(ATTEMPTS, self.wait, async |attempt| {
            let sent = send(
                client,
                &Method::GET,
                endpoint,
                authorization.as_ref(),
                attempt,
            );
            let response = sent.await?;
            if response.status().is_redirection() {
                return self.target(endpoint, &response).map(Looked::Moved);
            }
            github::json(endpoint, response).await.map(Looked::Here)
        })
        .await
    }

    /// Where `response` leads to, which must be an address of this API.
    fn target(&self, endpoint: &Url, response: &Response) -> Result<Url, RequestError> {
        let location = response.headers().get(LOCATION);
        let location = location.and_then(|value| value.to_str().ok());
        let target = location.and_then(|text| endpoint.join(text).ok());
        let base = self.endpoint("")?;
        target
            .filter(|target| target.as_str().starts_with(base.as_str()))
            .ok_or_else(|| github::invalid(endpoint, "it leads to no address of the API"))
    }

    /// A registration or remove token for `url`, asked as an installation.
    ///
    /// # Errors
    ///
    /// Fails when every attempt fails, at once on 404, and when the answer
    /// has no token.
    pub async fn app_runner_token(
        &self,
        client: &Client,
        url: &GitHubUrl,
        token: &Secret,
        kind: TokenKind,
    ) -> Result<Secret, RequestError> {
        let endpoint = self.endpoint(&format!(
            "{}/actions/runners/{}",
            url.api_path(),
            kind.path()
        ))?;
        let answer: TokenAnswer = self
            .call(client, Method::POST, &endpoint, Some(token))
            .await?;
        github::non_empty(&endpoint, answer.token, "the answer has no token")
    }

    async fn call<T: for<'de> Deserialize<'de>>(
        &self,
        client: &Client,
        method: Method,
        endpoint: &Url,
        bearer: Option<&Secret>,
    ) -> Result<T, RequestError> {
        let authorization = bearer
            .map(|token| bearer_auth(endpoint, token))
            .transpose()?;
        retry::with_retries(ATTEMPTS, self.wait, async |attempt| {
            let sent = send(client, &method, endpoint, authorization.as_ref(), attempt);
            github::json(endpoint, sent.await?).await
        })
        .await
    }
}

async fn send(
    client: &Client,
    method: &Method,
    endpoint: &Url,
    authorization: Option<&HeaderValue>,
    attempt: u32,
) -> Result<Response, RequestError> {
    let request = client.request(method.clone(), endpoint.clone());
    let mut request = retry::marked(request, attempt)
        .header(ACCEPT, GITHUB_JSON)
        .header(API_VERSION.0, API_VERSION.1)
        .timeout(http::REQUEST_TIMEOUT);
    if let Some(authorization) = authorization {
        request = request.header(AUTHORIZATION, authorization.clone());
    }
    let sent = request.send().await;
    sent.map_err(|source| github::transport(endpoint, source))
}

/// Whether `code` is one path part of letters, digits, `-` and `_`.
fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= CODE_LIMIT
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// The address of `repository`, refused when its names do not form one.
fn repository_url(
    endpoint: &Url,
    repository: &RepositoryAnswer,
) -> Result<GitHubUrl, RequestError> {
    let text = format!(
        "https://github.com/{}/{}",
        repository.owner.login, repository.name
    );
    GitHubUrl::parse(&text)
        .ok()
        .filter(|url| matches!(url.scope(), Scope::Repository { .. }))
        .ok_or_else(|| github::invalid(endpoint, "a name is not the name of a repository"))
}

/// `Bearer {token}`, marked sensitive so reqwest never prints it.
fn bearer_auth(endpoint: &Url, token: &Secret) -> Result<HeaderValue, RequestError> {
    let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|_| {
        github::invalid(endpoint, "the token holds characters a header cannot carry")
    })?;
    value.set_sensitive(true);
    Ok(value)
}

#[cfg(test)]
#[path = "github_app_tests.rs"]
mod tests;
