//! What a registration on a Gitea server permits for the way to that server,
//! and the client that uses it. No other address is reached with it.

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD as BASE64;
use reqwest::Client;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;

use crate::http::{self, HttpError, Settings};
use crate::proxy::Proxies;

/// The characters in one line of a PEM file.
const PEM_LINE: usize = 64;

/// The certificates of authorities that a server is trusted with beside those
/// of the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots(Vec<CertificateDer<'static>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RootsError {
    #[error("it holds a part that is not valid PEM")]
    Pem,
    #[error("it holds no certificate")]
    Empty,
}

impl Roots {
    /// The certificates in `pem`. Anything else in it, such as a private key,
    /// is left out.
    ///
    /// # Errors
    ///
    /// Fails when `pem` cannot be read or holds no certificate.
    pub fn parse(pem: &[u8]) -> Result<Self, RootsError> {
        let found = CertificateDer::pem_slice_iter(pem);
        let found: Vec<_> = found
            .collect::<Result<_, _>>()
            .map_err(|_| RootsError::Pem)?;
        if found.is_empty() {
            return Err(RootsError::Empty);
        }
        Ok(Self(found))
    }

    /// The certificates as a PEM file.
    #[must_use]
    pub fn to_pem(&self) -> String {
        let mut pem = String::new();
        for certificate in &self.0 {
            pem.push_str("-----BEGIN CERTIFICATE-----\n");
            let mut text = BASE64.encode(certificate);
            while text.len() > PEM_LINE {
                let rest = text.split_off(PEM_LINE);
                pem.extend([text.as_str(), "\n"]);
                text = rest;
            }
            pem.extend([text.as_str(), "\n-----END CERTIFICATE-----\n"]);
        }
        pem
    }
}

/// What the registration permits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    /// The server is asked without encryption.
    pub allow_http: bool,
    pub roots: Option<Roots>,
}

/// Makes the client for a server.
#[derive(Clone, Default)]
pub struct Connector {
    pub proxies: Proxies,
    pub settings: Settings,
}

impl Connector {
    /// The client for a server with `access`: `common`, the one for every
    /// other address, when it permits nothing more.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be built, for example with a certificate
    /// that is none.
    pub fn client(&self, common: &Client, access: &Access) -> Result<Client, HttpError> {
        if *access == Access::default() {
            return Ok(common.clone());
        }
        let roots = access
            .roots
            .iter()
            .flat_map(|roots| roots.0.iter().cloned());
        let builder = http::client_builder().https_only(!access.allow_http);
        self.proxies
            .apply(builder)
            .tls_backend_preconfigured(http::trusting_tls(roots)?)
            .timeout(self.settings.timeout)
            .build()
            .map_err(HttpError::Build)
    }
}

#[cfg(test)]
#[path = "gitea_access_tests.rs"]
mod tests;
