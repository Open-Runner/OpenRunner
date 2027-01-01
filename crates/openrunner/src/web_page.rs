//! The page of the web interface: its files, which are part of the program,
//! and the theme and the language that the server puts in it.

use std::sync::LazyLock;

use aws_lc_rs::digest::{Context, SHA256};
use hyper::header::{self, HeaderMap};
use serde::Deserialize;

use crate::update::hex_lower;
use crate::web::cookie;

/// A file of the page.
pub struct Asset {
    path: &'static str,
    pub kind: &'static str,
    pub content: &'static [u8],
}

const PAGE: &str = include_str!("../web/index.html");

const SCRIPT: &str = "text/javascript; charset=utf-8";

const ASSETS: [Asset; 28] = [
    Asset {
        path: "/access.js",
        kind: SCRIPT,
        content: include_bytes!("../web/access.js"),
    },
    Asset {
        path: "/accounts.js",
        kind: SCRIPT,
        content: include_bytes!("../web/accounts.js"),
    },
    Asset {
        path: "/servers.js",
        kind: SCRIPT,
        content: include_bytes!("../web/servers.js"),
    },
    Asset {
        path: "/fleet.js",
        kind: SCRIPT,
        content: include_bytes!("../web/fleet.js"),
    },
    Asset {
        path: "/now.js",
        kind: SCRIPT,
        content: include_bytes!("../web/now.js"),
    },
    Asset {
        path: "/registration.js",
        kind: SCRIPT,
        content: include_bytes!("../web/registration.js"),
    },
    Asset {
        path: "/search.js",
        kind: SCRIPT,
        content: include_bytes!("../web/search.js"),
    },
    Asset {
        path: "/steps.js",
        kind: SCRIPT,
        content: include_bytes!("../web/steps.js"),
    },
    Asset {
        path: "/tail.js",
        kind: SCRIPT,
        content: include_bytes!("../web/tail.js"),
    },
    Asset {
        path: "/geist.woff2",
        kind: "font/woff2",
        content: include_bytes!("../web/geist.woff2"),
    },
    Asset {
        path: "/github_app.js",
        kind: SCRIPT,
        content: include_bytes!("../web/github_app.js"),
    },
    Asset {
        path: "/operation.js",
        kind: SCRIPT,
        content: include_bytes!("../web/operation.js"),
    },
    Asset {
        path: "/registrations.js",
        kind: SCRIPT,
        content: include_bytes!("../web/registrations.js"),
    },
    Asset {
        path: "/settings.js",
        kind: SCRIPT,
        content: include_bytes!("../web/settings.js"),
    },
    Asset {
        path: "/system.js",
        kind: SCRIPT,
        content: include_bytes!("../web/system.js"),
    },
    Asset {
        path: "/ask.js",
        kind: SCRIPT,
        content: include_bytes!("../web/ask.js"),
    },
    Asset {
        path: "/style.css",
        kind: "text/css; charset=utf-8",
        content: include_bytes!("../web/style.css"),
    },
    Asset {
        path: "/favicon.svg",
        kind: "image/svg+xml",
        content: include_bytes!("../web/favicon.svg"),
    },
    Asset {
        path: "/app.js",
        kind: SCRIPT,
        content: include_bytes!("../web/app.js"),
    },
    Asset {
        path: "/api.js",
        kind: SCRIPT,
        content: include_bytes!("../web/api.js"),
    },
    Asset {
        path: "/dom.js",
        kind: SCRIPT,
        content: include_bytes!("../web/dom.js"),
    },
    Asset {
        path: "/texts.js",
        kind: SCRIPT,
        content: include_bytes!("../web/texts.js"),
    },
    Asset {
        path: "/jobs.js",
        kind: SCRIPT,
        content: include_bytes!("../web/jobs.js"),
    },
    Asset {
        path: "/job.js",
        kind: SCRIPT,
        content: include_bytes!("../web/job.js"),
    },
    Asset {
        path: "/log.js",
        kind: SCRIPT,
        content: include_bytes!("../web/log.js"),
    },
    Asset {
        path: "/log_lines.js",
        kind: SCRIPT,
        content: include_bytes!("../web/log_lines.js"),
    },
    Asset {
        path: "/html.js",
        kind: SCRIPT,
        content: include_bytes!("../web/html.js"),
    },
    Asset {
        path: "/markdown.js",
        kind: SCRIPT,
        content: include_bytes!("../web/markdown.js"),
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
