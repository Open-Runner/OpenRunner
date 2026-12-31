//! The opening of a websocket (RFC 6455 section 4) on both sides.
//!
//! On the client side reqwest sends the upgrade request, so a websocket goes
//! through the proxy and TLS rules of every other call.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{
    AUTHORIZATION, CONNECTION, HeaderMap, HeaderValue, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY,
    SEC_WEBSOCKET_VERSION, UPGRADE,
};
use reqwest::{Client, Response, StatusCode, Upgraded};
use url::Url;

use crate::github::Secret;

/// The GUID RFC 6455 section 1.3 appends to the key.
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const VERSION: &str = "13";

/// The bytes of the key of a client.
const KEY_BYTES: usize = 16;

/// No error holds the URL or the token.
#[derive(Debug, thiserror::Error)]
pub enum UpgradeError {
    #[error("the token holds characters a header cannot carry")]
    Token,
    #[error("the upgrade request failed")]
    Request(#[source] reqwest::Error),
    #[error("the server answered {0} instead of 101")]
    Status(StatusCode),
    #[error("the answer does not upgrade the connection to a websocket")]
    NotUpgraded,
    #[error("the answer does not accept the websocket key")]
    Accept,
    #[error("the connection could not be upgraded")]
    Upgrade(#[source] reqwest::Error),
    #[error("the system gave no random bytes")]
    Random,
}

/// The upgraded connection after the request of RFC 6455 section 4.1 with
/// the bearer token. `client` must speak HTTP/1.1 only.
///
/// # Errors
///
/// Fails on a transport error and on an answer a client must refuse
/// (RFC 6455 section 4.1): a status other than `101`, no `Upgrade:
/// websocket`, no `Connection: Upgrade`, or a `Sec-WebSocket-Accept` that
/// does not match the key.
pub(crate) async fn upgrade(
    client: &Client,
    url: &Url,
    token: &Secret,
) -> Result<Upgraded, UpgradeError> {
    let key = STANDARD.encode(random::<KEY_BYTES>()?);
    let response = client
        .get(url.clone())
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket")
        .header(SEC_WEBSOCKET_VERSION, VERSION)
        .header(SEC_WEBSOCKET_KEY, &key)
        .header(AUTHORIZATION, bearer(token)?)
        .send()
        .await
        .map_err(|error| UpgradeError::Request(error.without_url()))?;
    check_answer(&response, &key)?;
    // An upgrade error carries no URL.
    response.upgrade().await.map_err(UpgradeError::Upgrade)
}

/// The `Sec-WebSocket-Accept` for the upgrade request with `headers`; none
/// when it is not the request of RFC 6455 section 4.2.1.
#[must_use]
pub fn accept(headers: &HeaderMap) -> Option<String> {
    let only = |name| {
        let mut values = headers.get_all(name).iter();
        let value = values.next().filter(|_| values.next().is_none())?;
        value.to_str().ok()
    };
    let key = only(SEC_WEBSOCKET_KEY)?;
    let is_key = STANDARD
        .decode(key)
        .is_ok_and(|bytes| bytes.len() == KEY_BYTES);
    let is_version = only(SEC_WEBSOCKET_VERSION) == Some(VERSION);
    (upgrades(headers) && is_version && is_key).then(|| accept_of(key))
}

fn check_answer(response: &Response, key: &str) -> Result<(), UpgradeError> {
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        return Err(UpgradeError::Status(response.status()));
    }
    let headers = response.headers();
    if !upgrades(headers) {
        return Err(UpgradeError::NotUpgraded);
    }
    let accept = headers
        .get(SEC_WEBSOCKET_ACCEPT)
        .and_then(|value| value.to_str().ok());
    if accept != Some(accept_of(key).as_str()) {
        return Err(UpgradeError::Accept);
    }
    Ok(())
}

/// `Upgrade: websocket` and an `upgrade` token in `Connection`, both
/// without regard to case.
fn upgrades(headers: &HeaderMap) -> bool {
    let websocket = headers
        .get(UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    let connection = headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("upgrade"));
    websocket && connection
}

/// `base64(SHA-1(key + GUID))`, RFC 6455 section 4.2.2.
fn accept_of(key: &str) -> String {
    let digest = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}{ACCEPT_GUID}").as_bytes(),
    );
    STANDARD.encode(digest.as_ref())
}

/// `Bearer {token}`, marked sensitive so reqwest never prints it.
fn bearer(token: &Secret) -> Result<HeaderValue, UpgradeError> {
    let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
        .map_err(|_| UpgradeError::Token)?;
    value.set_sensitive(true);
    Ok(value)
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], UpgradeError> {
    let mut bytes = [0; N];
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| UpgradeError::Random)?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "websocket_tests.rs"]
mod tests;
