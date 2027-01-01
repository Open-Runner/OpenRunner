//! Real runs of git against a repository on this disk, to which the settings
//! of git lead the address of a server.

use std::fs;
use std::process::Command as Program;

use openrunner_protocol::gitea_access::Access;
use openrunner_testkit::TlsMock;
use openrunner_worker::archive::extract_tar_gz;
use tempfile::TempDir;
use wiremock::matchers::any;
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::gitea_registration::GiteaRegistration;
use crate::gitea_registration::tests::{gitea_registration, roots};
use crate::own_server::OwnServer;
use crate::setup::tests::with_docker;

const SERVER: &str = "https://git.example.com";

struct Fixture {
    root: TempDir,
    settings: JobSettings,
    /// The commit with the tag `v1`; the branch `feature/x` is one later.
    first: String,
}

/// Runs git in `dir` and gives its output.
fn git(dir: &Path, arguments: &[&str]) -> String {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    let mut program = Program::new("git");
    program.current_dir(dir).args(who).args(arguments);
    let output = program.output().unwrap();
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn fixture() -> Fixture {
    let root = TempDir::new().unwrap();
    let source = root.path().join("server/a/b");
    fs::create_dir_all(&source).unwrap();
    git(&source, &["init", "--quiet", "--initial-branch=main"]);
    let commit = |text: &str| {
        fs::write(source.join("action.yml"), text).unwrap();
        git(&source, &["add", "action.yml"]);
        git(&source, &["commit", "--quiet", "--message", text]);
        git(&source, &["rev-parse", "HEAD"])
    };
    let first = commit("one\n");
    git(&source, &["tag", "v1"]);
    git(&source, &["checkout", "--quiet", "-b", "feature/x"]);
    commit("two\n");

    let config = root.path().join("gitconfig");
    let place = root.path().join("server").display().to_string();
    let place = place.replace('\\', "/");
    let place = format!("file:///{}/", place.trim_start_matches('/'));
    fs::write(
        &config,
        format!("[url \"{place}\"]\n\tinsteadOf = {SERVER}/\n"),
    )
    .unwrap();
    let mut settings = with_docker(root.path());
    settings.env = std::env::vars().collect();
    let config = config.display().to_string();
    settings.env.push(("GIT_CONFIG_GLOBAL".to_owned(), config));
    // It would lead git to a repository that is not there.
    settings.env.push(("GIT_DIR".to_owned(), "gone".to_owned()));
    Fixture {
        root,
        settings,
        first,
    }
}

/// Exports `git_ref` and gives the text of its file and the commit.
async fn text_of(fixture: &Fixture, git_ref: &str) -> Result<(String, String), GitError> {
    let work = TempDir::new_in(fixture.root.path()).unwrap();
    let archive = work.path().join("a.tar.gz");
    let server = Url::parse(SERVER).unwrap();
    let remote = Remote {
        server: &server,
        name: "a/b",
        token: None,
    };
    let repository = work.path().join("repository");
    export(&fixture.settings, remote, git_ref, &repository, &archive).await?;
    let files = work.path().join("files");
    let commit = extract_tar_gz(&archive, &files, false, 1024 * 1024).unwrap();
    let text = fs::read_to_string(files.join("action.yml")).unwrap();
    Ok((text, commit.unwrap()))
}

#[tokio::test(flavor = "current_thread")]
async fn each_kind_of_ref_gives_its_files_and_its_commit() {
    let fixture = fixture();
    for (git_ref, text) in [
        ("v1", "one\n"),
        ("main", "one\n"),
        ("feature/x", "two\n"),
        (fixture.first.as_str(), "one\n"),
    ] {
        let (found, commit) = text_of(&fixture, git_ref).await.unwrap();
        assert_eq!(found, text, "{git_ref}");
        assert_eq!(commit == fixture.first, text == "one\n", "{git_ref}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_short_commit_is_refused_with_its_whole_name() {
    let fixture = fixture();
    let short = &fixture.first[..10];
    let error = text_of(&fixture, short).await.unwrap_err();
    assert_eq!(error, GitError::Short(fixture.first.clone()));
    for git_ref in ["gone", "0000000000", "--upload-pack=x"] {
        let error = text_of(&fixture, git_ref).await.unwrap_err();
        assert!(
            matches!(&error, GitError::Failed(text) if text.starts_with("git fetch failed: ")),
            "{git_ref}: {error}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_machine_without_git_says_so() {
    let mut fixture = fixture();
    let empty = fixture.root.path().join("empty").display().to_string();
    EnvNames::HOST.set(&mut fixture.settings.env, "PATH".to_owned(), empty);
    let error = text_of(&fixture, "v1").await.unwrap_err();
    assert_eq!(error, GitError::Missing);
}

#[test]
fn the_token_is_in_the_environment_for_its_server_only() {
    let server = Url::parse("https://git.example.com:3000/sub").unwrap();
    let token = Secret::new("t0k".to_owned());
    let remote = |token| Remote {
        server: &server,
        name: "a/b",
        token,
    };
    let root = TempDir::new().unwrap();
    let mut old = with_docker(root.path());
    old.env = vec![
        ("KEPT".to_owned(), "x".to_owned()),
        ("GIT_CONFIG_PARAMETERS".to_owned(), "x".to_owned()),
    ];
    let env = environment(&old, remote(Some(&token)));
    let value = |name: &str| EnvNames::HOST.get(&env, name);
    assert_eq!(value("KEPT").as_deref(), Some("x"));
    assert_eq!(value("GIT_CONFIG_PARAMETERS"), None);
    assert_eq!(value("GIT_CONFIG_COUNT").as_deref(), Some("4"));
    let key = "http.https://git.example.com:3000/.extraHeader";
    assert_eq!(value("GIT_CONFIG_KEY_2").as_deref(), Some(key));
    // "token:t0k" in Base64.
    let header = "Authorization: Basic dG9rZW46dDBr";
    assert_eq!(value("GIT_CONFIG_VALUE_2").as_deref(), Some(header));

    let env = environment(&old, remote(None));
    assert!(env.iter().all(|(_, value)| !value.contains("Basic")));
}

/// Git asks the server of a redirect again, this time with the header.
#[tokio::test(flavor = "current_thread")]
async fn a_redirect_leads_the_token_to_no_other_server() {
    let fixture = fixture();
    let (own, other) = (TlsMock::start().await, TlsMock::start().await);
    let place = other.url("/a/b/info/refs?service=git-upload-pack");
    let moved = ResponseTemplate::new(302).insert_header("location", place);
    Mock::given(any())
        .respond_with(moved)
        .mount(own.server())
        .await;
    let mut settings = fixture.settings.clone();
    let unchecked = ("GIT_SSL_NO_VERIFY".to_owned(), "1".to_owned());
    settings.env.push(unchecked);
    let server = Url::parse(&own.url("")).unwrap();
    let token = Secret::new("t0k".to_owned());
    let remote = Remote {
        server: &server,
        name: "a/b",
        token: Some(&token),
    };
    let (repository, archive) = (fixture.root.path().join("r"), fixture.root.path().join("a"));
    let exported = export(&settings, remote, "v1", &repository, &archive).await;
    assert!(matches!(exported, Err(GitError::Failed(_))), "{exported:?}");
    assert_eq!(own.server().received_requests().await.unwrap().len(), 1);
    assert_eq!(other.server().received_requests().await.unwrap().len(), 0);
}

/// Git itself tells which file it takes for an address.
#[test]
fn git_trusts_the_authorities_of_the_registration_for_its_server_only() {
    let mut fixture = fixture();
    let registration = GiteaRegistration {
        server_url: SERVER.to_owned(),
        access: Access {
            allow_http: false,
            roots: Some(roots()),
        },
        ..gitea_registration()
    };
    let externals = fixture.settings.externals.clone();
    let own = OwnServer::new(reqwest::Client::new(), &registration, "web", &externals);
    fixture.settings.own_server = Some(own.unwrap());
    let server = Url::parse(SERVER).unwrap();
    let remote = Remote {
        server: &server,
        name: "a/b",
        token: None,
    };
    let env = environment(&fixture.settings, remote);
    let file_for = |address: &str| {
        let mut program = Program::new("git");
        let arguments = ["config", "--get-urlmatch", "http.sslCAInfo", address];
        program
            .current_dir(fixture.root.path())
            .env_clear()
            .envs(env.clone());
        let output = program.args(arguments).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let file = file_for("https://git.example.com/a/b");
    assert_eq!(fs::read_to_string(file).unwrap(), roots().to_pem());
    for other in [
        "https://git.example.com:8443/a/b",
        "https://git.example.com.evil.example/a/b",
        "https://github.com/a/b",
    ] {
        assert_eq!(file_for(other), "", "{other}");
    }
}
