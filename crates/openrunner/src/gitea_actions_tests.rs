//! The archives of the actions of a Gitea job reach the cache under the name
//! of their server, and the token of the job reaches its own server only.

use std::path::PathBuf;

use flate2::Compression;
use flate2::write::GzEncoder;
use openrunner_protocol::gitea::ServerType;
use openrunner_protocol::http;
use openrunner_protocol::job_message::{Endpoint, VariableValue};
use openrunner_testkit::TlsMock;
use reqwest::Client;
use tar::{Builder, EntryType, Header};
use tempfile::TempDir;
use wiremock::matchers::{header, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::action_downloads::ArchiveAccess;
use crate::gitea_registration::GiteaRegistration;
use crate::gitea_registration::tests::gitea_registration;
use crate::own_server;
use crate::setup::JobSettings;
use crate::setup::tests::with_docker;

const ACCESS: ArchiveAccess = ArchiveAccess {
    token: None,
    use_bearer: false,
};
const ONE: &str = "1111111111111111111111111111111111111111";
const TWO: &str = "2222222222222222222222222222222222222222";

/// `text` as the only file of an action at `commit`.
fn action(commit: Option<&str>, text: &str) -> Vec<u8> {
    archive(commit, &[("top/action.yml", text)])
}

/// An archive of `files` at `commit`, as git writes it.
pub(crate) fn archive(commit: Option<&str>, files: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let mut append = |kind, name: &str, data: &[u8]| {
        let mut header = Header::new_ustar();
        header.set_entry_type(kind);
        header.set_path(name).unwrap();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, data).unwrap();
    };
    if let Some(commit) = commit {
        // The length of the record is a part of it.
        let record = format!(
            "{} comment={commit}\n",
            commit.len() + " comment=\n".len() + 2
        );
        let kind = EntryType::XGlobalHeader;
        append(kind, "pax_global_header", record.as_bytes());
    }
    for (name, text) in files {
        append(EntryType::Regular, name, text.as_bytes());
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// The job of the server at `own`, which names `default` for its actions and
/// `reported` as its own address.
fn body(own: &str, default: &str, reported: &str) -> JobBody {
    let plain = |value: &str| VariableValue::Plain(value.to_owned());
    JobBody {
        server: Some(ServerType::Gitea),
        variables: vec![
            (DEFAULT_SERVER.to_owned(), plain(default)),
            (REPORTED_SERVER.to_owned(), plain(reported)),
            (contexts::GITHUB_TOKEN.to_owned(), plain("t0k")),
        ],
        endpoints: vec![Endpoint {
            name: Some("SystemVssConnection".to_owned()),
            url: Some(own.to_owned()),
            scheme: None,
            parameters: Vec::new(),
            data: Vec::new(),
        }],
        ..JobBody::default()
    }
}

struct Fixture {
    root: TempDir,
    settings: JobSettings,
    client: Client,
    actions: GiteaActions,
    lease: CacheLease,
}

impl Fixture {
    /// A job of the server `own` on a machine without git.
    fn new(own: &TlsMock, client: Client) -> Self {
        let root = TempDir::new().unwrap();
        let settings = with_docker(root.path());
        let own = own.url("");
        Self {
            client,
            lease: settings.cache.begin_job(),
            actions: GiteaActions::of(&body(&own, &own, &own)).unwrap(),
            settings,
            root,
        }
    }

    async fn resolve(
        &mut self,
        server: Option<String>,
        git_ref: &str,
    ) -> Result<ActionDownloadInfo, String> {
        let source = ActionSource {
            client: &self.client,
            settings: &self.settings,
            access: &ACCESS,
        };
        let reference = ActionReference {
            server,
            name_with_owner: "a/b".to_owned(),
            git_ref: git_ref.to_owned(),
            path: None,
        };
        let wanted = self.actions.wanted(source, reference, &mut self.lease)?;
        let dir = self.root.path().join("actions");
        let fetched = self.actions.fetch(source, wanted, &dir).await;
        fetched.map(|(_, info)| info)
    }

    fn cached(&self, name: &str, sha: &str) -> Option<PathBuf> {
        let key = ActionCacheKey::new(name, sha).unwrap();
        self.settings.cache.cached_action_dir(&key)
    }
}

async fn one() -> (TlsMock, Fixture) {
    let own = TlsMock::start().await;
    let client = own.trusting(http::client_builder()).build().unwrap();
    let fixture = Fixture::new(&own, client);
    (own, fixture)
}

async fn serve(tls: &TlsMock, git_ref: &str, bytes: Vec<u8>, etag: &str) {
    let found = ResponseTemplate::new(200).set_body_bytes(bytes);
    let get = Mock::given(path(format!("/a/b/archive/{git_ref}.tar.gz")));
    get.respond_with(found.insert_header("etag", etag))
        .mount(tls.server())
        .await;
}

async fn requests(tls: &TlsMock) -> usize {
    tls.server().received_requests().await.unwrap().len()
}

#[tokio::test(flavor = "current_thread")]
async fn an_action_is_cached_under_the_name_of_its_server() {
    let (own, mut fixture) = one().await;
    serve(&own, "v1", action(Some(ONE), "mine"), "\"e\"").await;

    let info = fixture.resolve(None, "v1").await.unwrap();

    assert_eq!(info.resolved_sha, ONE);
    let dir = fixture.cached(&info.resolved_name_with_owner, ONE).unwrap();
    let text = std::fs::read_to_string(dir.join("action.yml")).unwrap();
    assert_eq!(text, "mine");
    // A job of another kind of server looks for the action there.
    assert_eq!(fixture.cached("a/b", ONE), None);
}

/// The manifest of an action in a directory can name a script outside it.
#[tokio::test(flavor = "current_thread")]
async fn the_artifact_client_of_an_action_works_with_the_server() {
    let gate = "x.endsWith('.GHE.COM')||x.endsWith('.LOCALHOST')||throw GHESNotSupportedError";
    let files = [
        (
            "top/merge/action.yml",
            "runs: {using: node24, main: ../dist/index.js}",
        ),
        ("top/dist/index.js", gate),
    ];
    let (own, mut fixture) = one().await;
    serve(&own, "v1", archive(Some(ONE), &files), "\"e\"").await;
    let info = fixture.resolve(None, "v1").await.unwrap();
    let dir = fixture.cached(&info.resolved_name_with_owner, ONE).unwrap();
    let script = std::fs::read_to_string(dir.join("dist/index.js")).unwrap();
    assert_eq!(script, gate.replace(".LOCALHOST", ""));
}

#[tokio::test(flavor = "current_thread")]
async fn an_unchanged_archive_is_not_sent_again() {
    let (own, mut fixture) = one().await;
    let unchanged = Mock::given(header("if-none-match", "\"e\""));
    let unchanged = unchanged.respond_with(ResponseTemplate::new(304));
    unchanged.expect(1).mount(own.server()).await;
    serve(&own, "v1", action(Some(ONE), "x"), "\"e\"").await;
    for _ in 0..2 {
        let info = fixture.resolve(None, "v1").await.unwrap();
        assert_eq!(info.resolved_sha, ONE);
    }
    assert_eq!(requests(&own).await, 2);
}

#[tokio::test(flavor = "current_thread")]
async fn a_cached_action_that_the_job_may_not_read_is_refused() {
    let (own, mut fixture) = one().await;
    let ok = ResponseTemplate::new(200).set_body_bytes(action(Some(ONE), "x"));
    let first = Mock::given(path(format!("/a/b/archive/{ONE}.tar.gz")));
    let first = first.respond_with(ok).up_to_n_times(1);
    first.mount(own.server()).await;
    let info = fixture.resolve(None, ONE).await.unwrap();
    let name = info.resolved_name_with_owner;
    assert!(fixture.cached(&name, ONE).is_some());

    // The server knows no archive for this job any more.
    let error = fixture.resolve(None, ONE).await.unwrap_err();
    assert!(error.contains("HTTP 404"), "{error}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_commit_of_an_open_server_is_asked_for_once() {
    let (_own, mut fixture) = one().await;
    let other = TlsMock::start().await;
    fixture.client = other.trusting(http::client_builder()).build().unwrap();
    serve(&other, ONE, action(Some(ONE), "x"), "\"e\"").await;
    for _ in 0..2 {
        fixture.resolve(Some(other.url("")), ONE).await.unwrap();
    }
    let requests = other.server().received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    // The job names this server, but its token is for another one.
    assert_eq!(requests[0].headers.get("authorization"), None);
}

/// The registrations on all servers share the cache, and the commit of a
/// private action is no secret.
#[tokio::test(flavor = "current_thread")]
async fn a_private_action_of_another_server_is_not_taken_from_the_cache() {
    let (own, mut fixture) = one().await;
    let ok = ResponseTemplate::new(200).set_body_bytes(action(Some(ONE), "private"));
    let with_token = Mock::given(path(format!("/a/b/archive/{ONE}.tar.gz")));
    let with_token = with_token.and(wiremock::matchers::header_exists("authorization"));
    with_token.respond_with(ok).mount(own.server()).await;
    fixture.resolve(None, ONE).await.unwrap();

    let other = TlsMock::start().await;
    let server = other.url("");
    fixture.actions = GiteaActions::of(&body(&server, &server, &server)).unwrap();
    let refused = fixture.resolve(Some(own.url("")), ONE).await;
    let error = refused.unwrap_err();
    assert!(error.contains("HTTP 404"), "{error}");
}

/// A mark must not outlive its entry: the next one can be a private one.
#[tokio::test(flavor = "current_thread")]
async fn an_entry_that_comes_again_is_not_open_any_more() {
    let (own, mut fixture) = one().await;
    serve(&own, ONE, action(Some(ONE), "x"), "\"e\"").await;
    let info = fixture.resolve(None, ONE).await.unwrap();
    let key = ActionCacheKey::new(&info.resolved_name_with_owner, ONE).unwrap();
    let cache = fixture.settings.cache.clone();
    assert!(!cache.is_open(&key));
    cache.mark_open(&key).unwrap();
    assert!(cache.is_open(&key));
    std::fs::remove_dir_all(cache.cached_action_dir(&key).unwrap()).unwrap();
    fixture.resolve(None, ONE).await.unwrap();
    assert!(!cache.is_open(&key));
}

/// The environment of one registration can hold a key for git.
#[test]
fn only_what_git_gets_without_a_login_is_open() {
    let root = TempDir::new().unwrap();
    let mut settings = with_docker(root.path());
    let own = "https://git.example.com";
    let actions = GiteaActions::of(&body(own, own, own)).unwrap();
    let url = |text: &str| Url::parse(text).unwrap();
    let (other, ssh) = (
        url("https://other.example.com"),
        url("ssh://git@other.example.com"),
    );
    assert!(actions.asks_as_anybody(&settings, &other, true));
    assert!(!actions.asks_as_anybody(&settings, &ssh, true));
    assert!(!actions.asks_as_anybody(&settings, &url(own), false));
    settings
        .env
        .push(("GIT_SSH_COMMAND".to_owned(), "ssh -i key".to_owned()));
    assert!(!actions.asks_as_anybody(&settings, &other, true));
    assert!(actions.asks_as_anybody(&settings, &other, false));
}

/// The archive of an action is its whole repository.
#[tokio::test(flavor = "current_thread")]
async fn an_action_may_be_as_large_as_the_cache() {
    const MIB: u64 = 1024 * 1024;
    let (_own, fixture) = one().await;
    for (cache, action) in [(2048 * MIB, 2048 * MIB), (MIB, 512 * MIB), (0, 512 * MIB)] {
        fixture.settings.cache.set_max_bytes(cache);
        assert_eq!(action_limit(&fixture.settings), action);
    }
}

/// The default address of an unchanged Forgejo is a public server of somebody
/// else. A server that gives itself as the default names its public address,
/// which is not always the one of the registration.
#[test]
fn the_token_goes_to_the_server_of_the_job_only() {
    const OWN: &str = "https://git.example.com";
    const INSIDE: &str = "http://gitea:3000";
    let url = |text: &str| Url::parse(text).unwrap();
    for (own, default, reported, server, is_sent) in [
        (OWN, "https://github.com", OWN, OWN, true),
        (OWN, "https://github.com", OWN, "https://github.com", false),
        (OWN, "github.com", OWN, "https://github.com", false),
        (OWN, OWN, OWN, OWN, true),
        (INSIDE, OWN, "https://git.example.com/", OWN, true),
        (INSIDE, OWN, OWN, INSIDE, true),
        // The server of somebody else.
        (
            OWN,
            "https://data.forgejo.org",
            OWN,
            "https://data.forgejo.org",
            false,
        ),
        (
            INSIDE,
            "https://mirror.example.com",
            OWN,
            "https://mirror.example.com",
            false,
        ),
        // The server does not tell its address.
        (INSIDE, OWN, "", OWN, false),
        (INSIDE, OWN, "git.example.com", OWN, false),
        // Almost the address of the server.
        (
            INSIDE,
            "http://git.example.com",
            OWN,
            "http://git.example.com",
            false,
        ),
        (
            INSIDE,
            "https://git.example.com:8443",
            OWN,
            "https://git.example.com:8443",
            false,
        ),
        (
            OWN,
            "https://git.example.com.evil.example",
            OWN,
            "https://git.example.com.evil.example",
            false,
        ),
        (
            OWN,
            "https://github.com",
            OWN,
            "http://git.example.com",
            false,
        ),
        (
            OWN,
            "https://github.com",
            OWN,
            "ssh://git@git.example.com",
            false,
        ),
    ] {
        let actions = GiteaActions::of(&body(own, default, reported)).unwrap();
        let token = actions.token_for(&url(server));
        assert_eq!(
            token.is_some(),
            is_sent,
            "{own} {default} {reported} {server}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_default_server_of_somebody_else_gets_no_token() {
    let (own, mut fixture) = one().await;
    let other = TlsMock::start().await;
    fixture.client = other.trusting(http::client_builder()).build().unwrap();
    let own = own.url("");
    fixture.actions = GiteaActions::of(&body(&own, &other.url(""), &own)).unwrap();
    serve(&other, "v1", action(Some(ONE), "x"), "\"e\"").await;

    fixture.resolve(None, "v1").await.unwrap();

    let requests = other.server().received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers.get("authorization"), None);
}

#[tokio::test(flavor = "current_thread")]
async fn an_archive_of_another_commit_is_refused() {
    let (own, mut fixture) = one().await;
    serve(&own, ONE, action(Some(TWO), "x"), "\"e\"").await;
    serve(&own, "v1", action(None, "x"), "\"e\"").await;
    let error = fixture.resolve(None, ONE).await.unwrap_err();
    let pinned = format!("action pinned to {ONE}, got commit {TWO}");
    assert_eq!(error, pinned);
    let error = fixture.resolve(None, "v1").await.unwrap_err();
    assert_eq!(error, "The archive of 'a/b@v1' names no commit");
    // Nothing of a refused archive stays.
    let cache = fixture.settings.cache.actions_dir();
    assert!(!cache.exists() || cache.read_dir().unwrap().next().is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn what_has_no_archive_needs_git() {
    let (own, mut fixture) = one().await;
    let ssh = Some("ssh://git@git.example.com".to_owned());
    for (server, git_ref, requested) in [(None, "gone", 1), (None, "abcdef1", 0), (ssh, "v1", 0)] {
        let before = requests(&own).await;
        let error = fixture.resolve(server, git_ref).await.unwrap_err();
        let end = "git is needed for it, but it is not in the PATH of this machine";
        assert!(error.ends_with(end), "{error}");
        assert_eq!(requests(&own).await - before, requested, "{git_ref}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_without_encryption_is_not_asked() {
    let (_own, mut fixture) = one().await;
    let plain = wiremock::MockServer::start().await;
    let error = fixture.resolve(Some(plain.uri()), "v1").await.unwrap_err();
    assert!(error.contains("is not an https URL"), "{error}");
    assert!(plain.received_requests().await.unwrap().is_empty());
}

/// Each client here trusts one of the servers, so a wrong one fails.
#[tokio::test(flavor = "current_thread")]
async fn only_the_server_of_the_job_is_asked_with_the_client_of_the_registration() {
    let (own, other) = (TlsMock::start().await, TlsMock::start().await);
    let trusting = |tls: &TlsMock| tls.trusting(http::client_builder()).build().unwrap();
    let mut fixture = Fixture::new(&own, trusting(&other));
    let externals = fixture.settings.externals.clone();
    let registration = GiteaRegistration {
        server_url: own.url("").trim_end_matches('/').to_owned(),
        ..gitea_registration()
    };
    let server = own_server::OwnServer::new(trusting(&own), &registration, "web", &externals);
    fixture.settings.own_server = Some(server.unwrap());
    serve(&own, "v1", action(Some(ONE), "mine"), "\"e\"").await;
    serve(&other, "v1", action(Some(TWO), "other"), "\"e\"").await;
    let mine = fixture.resolve(None, "v1").await.unwrap();
    assert_eq!(mine.resolved_sha, ONE);
    let theirs = fixture.resolve(Some(other.url("")), "v1").await.unwrap();
    assert_eq!(theirs.resolved_sha, TWO);
}
