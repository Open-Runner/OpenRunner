//! The end of a login, here and at the provider. The provider tells of one
//! from server to server, at an address that everybody can send something to.
//! So a stranger must neither end a session nor keep this server or the provider
//! busy.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use openrunner_protocol::oidc::logout::{Keys, Notice, ProviderSession};
use openrunner_protocol::oidc::{self, OidcError, Origin};
use reqwest::Client;
use tokio::time::Instant;

use super::{CALLBACK, Person, Sso, SsoError, registered};

/// The path at which the provider tells that a person signed out there.
pub const NOTICE: &str = "/sso/backchannel-logout";

/// How long the keys of the provider are used before they are read again.
/// One that it withdrew proves nothing for longer.
const KEYS_LIFE: Duration = Duration::from_hours(1);

/// The provider is asked for its keys at most once in this time, whoever
/// sends whatever.
const KEYS_WAIT: Duration = Duration::from_mins(1);

/// The keys of the provider `issuer`.
#[derive(Default)]
pub(super) struct Known {
    issuer: String,
    keys: Option<(Keys, Instant)>,
    /// When the provider was asked for them, also in vain.
    asked: Option<Instant>,
}

impl Known {
    fn of(issuer: &str) -> Self {
        Self {
            issuer: issuer.to_owned(),
            ..Self::default()
        }
    }

    /// The session that `notice` ends, when a key proves it.
    fn proven(&self, notice: &Notice) -> Option<ProviderSession> {
        let (keys, since) = self.keys.as_ref()?;
        let is_new = since.elapsed() < KEYS_LIFE;
        notice.proven_by(keys).filter(|_| is_new).cloned()
    }

    fn may_ask(&self) -> bool {
        self.asked.is_none_or(|at| at.elapsed() >= KEYS_WAIT)
    }

    async fn read(&mut self, http: &Client) -> Result<(), OidcError> {
        self.asked = Some(Instant::now());
        let provider = oidc::discover(http, &self.issuer).await?;
        self.keys = Some((provider.keys(http).await?, Instant::now()));
        Ok(())
    }
}

impl Sso {
    /// The address at the provider that signs `person` out there too, whose
    /// session here came from `origin`. It leads back to the server at
    /// `server`, to the path of a login, which the provider knows already.
    /// None when the provider has no such address or is not the one in use.
    ///
    /// # Errors
    ///
    /// Fails when the provider does not answer.
    pub async fn leave(
        &self,
        server: &str,
        person: &Person,
        origin: &Origin,
    ) -> Result<Option<String>, SsoError> {
        let Some(settings) = self.settings().filter(|settings| person.is_of(settings)) else {
            return Ok(None);
        };
        let provider = self.provider(&settings).await?;
        let redirect = format!("{server}{CALLBACK}");
        let client = registered(&settings, None, &redirect);
        Ok(provider.logout(&client, origin.token.as_ref()))
    }

    /// The session at the provider that ended, as its logout token `token`
    /// tells.
    ///
    /// # Errors
    ///
    /// Fails without settings, for a token that the provider did not write
    /// for this client, and when the provider does not give its keys.
    pub async fn ended(&self, token: &str, now: SystemTime) -> Result<ProviderSession, SsoError> {
        let settings = self.settings().ok_or(SsoError::Off)?;
        let notice = Notice::read(token, &settings.issuer, &settings.client_id, now)?;
        let session = self.proven(notice, &settings.issuer).await?;
        // The admin may have changed the settings in the meantime.
        let current = self.settings().ok_or(SsoError::Off)?;
        if !current.is_same_client(&settings) {
            return Err(SsoError::Changed);
        }
        Ok(session)
    }

    async fn proven(&self, notice: Notice, issuer: &str) -> Result<ProviderSession, SsoError> {
        const UNKNOWN: OidcError = OidcError::Notice("no key of the provider made its signature");
        let mut known = Arc::clone(&self.keys).lock_owned().await;
        if known.issuer != issuer {
            *known = Known::of(issuer);
        }
        if let Some(session) = known.proven(&notice) {
            return Ok(session);
        }
        if !known.may_ask() {
            return Err(UNKNOWN.into());
        }
        let http = self.http.clone();
        // It goes on when the sender hangs up. Else one who always does would
        // use up the turn of the real notice.
        let asked = tokio::spawn(async move {
            known.read(&http).await?;
            known.proven(&notice).ok_or(UNKNOWN)
        });
        Ok(asked.await??)
    }
}
