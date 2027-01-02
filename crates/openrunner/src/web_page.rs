//! The page of the web interface: its files, which are part of the program,
//! and the theme and the language that the server puts in it.

use std::io::{self, Write};
use std::sync::{LazyLock, OnceLock};

use aws_lc_rs::digest::{Context, SHA256};
use flate2::Compression;
use flate2::write::GzEncoder;
use hyper::header::{self, HeaderMap};
use serde::Deserialize;

use crate::update::hex_lower;
use crate::web::cookie;

/// A file of the page.
pub struct Asset {
    path: &'static str,
    pub kind: &'static str,
    pub content: &'static [u8],
    /// The content in gzip, once a browser asked for it.
    gzip: OnceLock<Vec<u8>>,
}

impl Asset {
    /// The content in gzip for a browser whose request had `headers`; none
    /// when it does not take gzip, and for a font, which is packed already.
    ///
    /// # Errors
    ///
    /// When the content cannot be packed.
    pub fn gzip(&'static self, headers: &HeaderMap) -> io::Result<Option<&'static [u8]>> {
        if self.kind == FONT || !takes_gzip(headers) {
            return Ok(None);
        }
        if let Some(known) = self.gzip.get() {
            return Ok(Some(known));
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(self.content)?;
        let packed = encoder.finish()?;
        Ok(Some(self.gzip.get_or_init(|| packed)))
    }
}

/// Whether the `Accept-Encoding` of `headers` takes gzip (RFC 9110, 12.5.3).
/// A weight that cannot be read takes nothing.
fn takes_gzip(headers: &HeaderMap) -> bool {
    let weight_of = |name: &str| {
        headers
            .get_all(header::ACCEPT_ENCODING)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .find_map(|coding| weight_in(coding, name))
    };
    weight_of("gzip")
        .or_else(|| weight_of("*"))
        .is_some_and(|weight| weight > 0.0)
}

/// The weight of `coding`, such as `gzip;q=0.5`, when it is about `name`.
fn weight_in(coding: &str, name: &str) -> Option<f32> {
    let (known, parameter) = coding.split_once(';').unwrap_or((coding, "q=1"));
    known.trim().eq_ignore_ascii_case(name).then(|| {
        let (key, weight) = parameter.split_once('=').unwrap_or_default();
        let is_weight = key.trim().eq_ignore_ascii_case("q");
        let weight = weight.trim().parse().unwrap_or(0.0);
        if is_weight { weight } else { 0.0 }
    })
}

const PAGE: &str = include_str!("../web/index.html");

const SCRIPT: &str = "text/javascript; charset=utf-8";
const FONT: &str = "font/woff2";

static ASSETS: [Asset; 29] = [
    Asset {
        path: "/access.js",
        kind: SCRIPT,
        content: include_bytes!("../web/access.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/accounts.js",
        kind: SCRIPT,
        content: include_bytes!("../web/accounts.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/servers.js",
        kind: SCRIPT,
        content: include_bytes!("../web/servers.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/fleet.js",
        kind: SCRIPT,
        content: include_bytes!("../web/fleet.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/now.js",
        kind: SCRIPT,
        content: include_bytes!("../web/now.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/registration.js",
        kind: SCRIPT,
        content: include_bytes!("../web/registration.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/search.js",
        kind: SCRIPT,
        content: include_bytes!("../web/search.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/steps.js",
        kind: SCRIPT,
        content: include_bytes!("../web/steps.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/tail.js",
        kind: SCRIPT,
        content: include_bytes!("../web/tail.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/geist.woff2",
        kind: FONT,
        content: include_bytes!("../web/geist.woff2"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/github_app.js",
        kind: SCRIPT,
        content: include_bytes!("../web/github_app.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/operation.js",
        kind: SCRIPT,
        content: include_bytes!("../web/operation.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/registrations.js",
        kind: SCRIPT,
        content: include_bytes!("../web/registrations.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/settings.js",
        kind: SCRIPT,
        content: include_bytes!("../web/settings.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/system.js",
        kind: SCRIPT,
        content: include_bytes!("../web/system.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/ask.js",
        kind: SCRIPT,
        content: include_bytes!("../web/ask.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/fields.js",
        kind: SCRIPT,
        content: include_bytes!("../web/fields.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/style.css",
        kind: "text/css; charset=utf-8",
        content: include_bytes!("../web/style.css"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/favicon.svg",
        kind: "image/svg+xml",
        content: include_bytes!("../web/favicon.svg"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/app.js",
        kind: SCRIPT,
        content: include_bytes!("../web/app.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/api.js",
        kind: SCRIPT,
        content: include_bytes!("../web/api.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/dom.js",
        kind: SCRIPT,
        content: include_bytes!("../web/dom.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/texts.js",
        kind: SCRIPT,
        content: include_bytes!("../web/texts.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/jobs.js",
        kind: SCRIPT,
        content: include_bytes!("../web/jobs.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/job.js",
        kind: SCRIPT,
        content: include_bytes!("../web/job.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/log.js",
        kind: SCRIPT,
        content: include_bytes!("../web/log.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/log_lines.js",
        kind: SCRIPT,
        content: include_bytes!("../web/log_lines.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/html.js",
        kind: SCRIPT,
        content: include_bytes!("../web/html.js"),
        gzip: OnceLock::new(),
    },
    Asset {
        path: "/markdown.js",
        kind: SCRIPT,
        content: include_bytes!("../web/markdown.js"),
        gzip: OnceLock::new(),
    },
];

/// The entity tag of every file of the page, made from the content of all of
/// them: they belong together and change only with the program. It is a weak
/// one, because a proxy in front of the server may compress a file.
static TAG: LazyLock<String> = LazyLock::new(|| {
    let mut content = Context::new(&SHA256);
    for asset in &ASSETS {
        content.update(asset.content);
    }
    format!("W/\"{}\"", hex_lower(content.finish().as_ref()))
});

#[must_use]
pub fn tag() -> &'static str {
    &TAG
}

/// Whether a browser that sent `headers` has stored the files with [`tag`].
/// A star stands for any stored file, and only alone.
#[must_use]
pub fn is_stored(headers: &HeaderMap) -> bool {
    let current = tag().trim_start_matches("W/");
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value.trim() == "*"
                || value
                    .split(',')
                    .map(str::trim)
                    .any(|known| known.strip_prefix("W/").unwrap_or(known) == current)
        })
}

#[must_use]
pub fn asset(path: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|asset| asset.path == path)
}

pub const THEME_COOKIE: &str = "__Host-openrunner-theme";
pub const LANGUAGE_COOKIE: &str = "__Host-openrunner-language";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// The one of the system of the reader.
    System,
    Light,
    Dark,
}

impl Theme {
    const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Tr,
}

impl Language {
    const ALL: [Self; 2] = [Self::En, Self::Tr];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Tr => "tr",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|known| known.name() == name)
    }

    /// The language of a request with `headers`: the known one of its
    /// cookie, else the one the browser asks for, else English.
    #[must_use]
    pub fn of(headers: &HeaderMap) -> Self {
        let asked = || {
            let accepted = headers.get(header::ACCEPT_LANGUAGE)?.to_str().ok()?;
            Self::accepted(accepted)
        };
        cookie(headers, LANGUAGE_COOKIE)
            .and_then(Self::named)
            .or_else(asked)
            .unwrap_or(Self::En)
    }

    /// The known language that `accepted`, an `Accept-Language` value, likes
    /// most; the first of several with the same weight.
    fn accepted(accepted: &str) -> Option<Self> {
        let mut best = None;
        let mut best_weight = 0.0;
        for range in accepted.split(',') {
            let mut parts = range.split(';').map(str::trim);
            let tag = parts.next().unwrap_or_default().to_ascii_lowercase();
            let weight = parts
                .find_map(|part| part.strip_prefix("q="))
                .map_or(1.0, |weight| weight.parse().unwrap_or(0.0));
            let known = tag.split('-').next().and_then(Self::named);
            if known.is_some() && weight > best_weight {
                best = known;
                best_weight = weight;
            }
        }
        best
    }
}

/// What the reader chose; a choice that is left out stays as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub theme: Option<Theme>,
    pub language: Option<Language>,
}

/// The page with the theme and the language of the cookies. Only a known
/// value of a cookie is used; without one the theme is the one of the system
/// and the language the one the browser asks for.
#[must_use]
pub fn page(headers: &HeaderMap) -> String {
    let theme = cookie(headers, THEME_COOKIE)
        .and_then(|name| Theme::ALL.into_iter().find(|theme| theme.name() == name))
        .unwrap_or(Theme::System);
    PAGE.replace("{{theme}}", theme.name())
        .replace("{{language}}", Language::of(headers).name())
}
