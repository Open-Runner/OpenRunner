//! What a provider sends from server to server when a person signs out there
//! (`OpenID` Connect Back-Channel Logout 1.0). Unlike an ID token it comes from
//! whoever knows the address, so only its signature tells that the provider
//! wrote it.

use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Client;
use reqwest::header::ACCEPT;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{ANSWER_TIME, Audience, JSON, OidcError, Provider, answer, seconds, skew};
use crate::key::PublicKey;

/// The event that makes a token a logout token.
const EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// The one signature that every provider can make, and the one it uses when
/// the client asked for no other (`OpenID` Connect Registration 1.0, 2).
const ALGORITHM: &str = "RS256";

const BROKEN: OidcError = OidcError::Notice("it cannot be read");

/// A session of a person at the provider, as far as the provider names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderSession {
    /// The session itself (`sid`).
    pub id: Option<String>,
    /// The account of the person (`sub`).
    pub account: Option<String>,
}

impl ProviderSession {
    /// Whether the end of `self` ends `other` too. Without the name of the
    /// session on both sides, every session of the account ends.
    #[must_use]
    pub fn covers(&self, other: &Self) -> bool {
        match (&self.id, &other.id) {
            (Some(ended), Some(open)) => ended == open,
            _ => self.account.is_some() && self.account == other.account,
        }
    }
}

struct Key {
    id: Option<String>,
    public: PublicKey,
}

/// The keys with which a provider signs.
pub struct Keys(Vec<Key>);

#[derive(Deserialize)]
struct KeySet {
    keys: Vec<Value>,
}

/// An RSA key (RFC 7517, 4 and RFC 7518, 6.3.1).
#[derive(Deserialize)]
struct Jwk {
    kty: String,
    #[serde(rename = "use")]
    usage: Option<String>,
    alg: Option<String>,
    kid: Option<String>,
    n: String,
    e: String,
}

impl Jwk {
    /// The key, when it can stand for [`ALGORITHM`].
    fn key(self) -> Option<Key> {
        let is_fit = self.kty == "RSA"
            && self.usage.is_none_or(|usage| usage == "sig")
            && self.alg.is_none_or(|name| name == ALGORITHM);
        let public = PublicKey {
            modulus: URL_SAFE_NO_PAD.decode(self.n).ok()?,
            exponent: URL_SAFE_NO_PAD.decode(self.e).ok()?,
        };
        is_fit.then_some(Key {
            id: self.kid,
            public,
        })
    }
}

impl Provider {
    /// Reads the keys with which the provider signs. A key of another kind
    /// is left out.
    ///
    /// # Errors
    ///
    /// Fails when the provider names no address for them or does not answer
    /// there.
    pub async fn keys(&self, http: &Client) -> Result<Keys, OidcError> {
        let address = self.keys.clone();
        let address = address.ok_or(OidcError::Configuration("it has no address of its keys"))?;
        let request = http.get(address).header(ACCEPT, JSON).timeout(ANSWER_TIME);
        let set: KeySet = serde_json::from_slice(&answer(request).await?)
            .map_err(|_| OidcError::Configuration("its keys are not the expected JSON"))?;
        let known = set.keys.into_iter().filter_map(|key| {
            let key: Jwk = serde_json::from_value(key).ok()?;
            key.key()
        });
        Ok(Keys(known.collect()))
    }
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: Option<String>,
}

impl Header {
    fn read(text: &str) -> Result<Self, OidcError> {
        let header = members(text).ok_or(BROKEN)?;
        // What must be understood is named there, and nothing of it is
        // (RFC 7515, 4.1.11).
        if header.contains_key("crit") {
            return Err(BROKEN);
        }
        let header: Self = serde_json::from_value(header.into()).map_err(|_| BROKEN)?;
        if header.alg != ALGORITHM {
            return Err(OidcError::Notice("its signature is not RS256"));
        }
        Ok(header)
    }
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: Audience,
    exp: f64,
    iat: f64,
    events: Map<String, Value>,
    sid: Option<String>,
    sub: Option<String>,
}

/// A logout token that is right but for its signature.
#[derive(Debug)]
pub struct Notice {
    signed: String,
    signature: Vec<u8>,
    key: Option<String>,
    session: ProviderSession,
}

impl Notice {
    /// Reads the logout token `text` of the provider `issuer` for `client`.
    /// Nothing is known to be true of it before [`Self::proven_by`].
    ///
    /// # Errors
    ///
    /// Fails when the token is none, is for another client or from another
    /// provider, or its time is over.
    pub fn read(
        text: &str,
        issuer: &str,
        client: &str,
        now: SystemTime,
    ) -> Result<Self, OidcError> {
        let (signed, signature) = text.rsplit_once('.').ok_or(BROKEN)?;
        let (header, payload) = signed.split_once('.').ok_or(BROKEN)?;
        let header = Header::read(header)?;
        let payload = members(payload).ok_or(BROKEN)?;
        // Only an ID token has one, and that must end no session.
        if payload.contains_key("nonce") {
            return Err(OidcError::Notice("it is an ID token"));
        }
        let claims: Claims = serde_json::from_value(payload.into()).map_err(|_| BROKEN)?;
        check(&claims, issuer, client, now)?;
        Ok(Self {
            signed: signed.to_owned(),
            signature: URL_SAFE_NO_PAD.decode(signature).map_err(|_| BROKEN)?,
            key: header.kid,
            session: ProviderSession {
                id: claims.sid,
                account: claims.sub,
            },
        })
    }

    /// The session that ended, when one of `keys` made the signature.
    #[must_use]
    pub fn proven_by(&self, Keys(keys): &Keys) -> Option<&ProviderSession> {
        let is_named = |key: &&Key| self.key.is_none() || key.id.is_none() || key.id == self.key;
        keys.iter()
            .filter(is_named)
            .any(|key| key.public.verifies(self.signed.as_bytes(), &self.signature))
            .then_some(&self.session)
    }
}

/// Back-Channel Logout 1.0, 2.6.
fn check(claims: &Claims, issuer: &str, client: &str, now: SystemTime) -> Result<(), OidcError> {
    if claims.iss != issuer {
        return Err(OidcError::Notice("it is from another issuer"));
    }
    if !claims.aud.is_for(client, None) {
        return Err(OidcError::Notice("it is for another client"));
    }
    let now = seconds(now);
    if claims.exp <= now - skew() || claims.iat > now + skew() {
        return Err(OidcError::Notice("its time is over or has not come"));
    }
    if !claims.events.get(EVENT).is_some_and(Value::is_object) {
        return Err(OidcError::Notice("it tells of no logout"));
    }
    if claims.sid.is_none() && claims.sub.is_none() {
        return Err(OidcError::Notice("it names no session and no account"));
    }
    Ok(())
}

/// The JSON object in the part `text` of a token.
fn members(text: &str) -> Option<Map<String, Value>> {
    let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
#[path = "oidc_logout_tests.rs"]
mod tests;
