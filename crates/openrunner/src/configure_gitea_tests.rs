use std::cell::RefCell;
use std::fs;
use std::io;
use std::rc::Rc;

use openrunner_protocol::gitea::Identity;
use openrunner_protocol::gitea_access::Roots;
use openrunner_protocol::http;
use openrunner_protocol::proxy::Proxies;
use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::*;
use crate::configure::tests::{calls, mount, registrations, requests};
use crate::gitea_registration::tests::gitea_registration;

pub(crate) const PING: &str = "/api/actions/ping.v1.PingService/Ping";
pub(crate) const REGISTER: &str = "/api/actions/runner.v1.RunnerService/Register";
pub(crate) const DECLARE: &str = "/api/actions/runner.v1.RunnerService/Declare";
/// The call that tells the kind of the server.
const KIND: &str = "/api/actions/runner.v1.RunnerService/FetchSingleTask";
pub(crate) const RUNNERS: &str = "/api/v1/repos/example/web/actions/runners";
const TOKEN: &str = "fake-registration-token";
const PAT: &str = "fake-access-token";
const RUNNER_TOKEN: &str = "fake-runner-token";
const UUID: &str = "00000000-0000-4000-8000-000000000008";

/// What the command wrote; nobody answers its questions.
#[derive(Clone, Default)]
struct Console(Rc<RefCell<String>>);

impl Terminal for Console {
    fn write(&mut self, text: &str) -> io::Result<()> {
        self.0.borrow_mut().push_str(text);
        Ok(())
    }

    fn write_error(&mut self, line: &str) -> io::Result<()> {
        self.write(&format!("{line}\n"))
    }

    fn read_line(&mut self) -> io::Result<Option<String>> {
        Ok(None)
    }

    fn read_secret(&mut self) -> io::Result<Option<String>> {
        Ok(None)
    }
}

pub(crate) async fn gitea() -> TlsMock {
    let tls = TlsMock::start().await;
    let hello = json!({ "data": "Hello, x!" });
    mount(&tls, "POST", PING, answer(hello)).await;
    let runner = json!({ "runner": {
        "id": "8",
        "uuid": "00000000-0000-4000-8000-000000000008",
        "token": RUNNER_TOKEN,
        "name": "example-runner",
    } });
    mount(&tls, "POST", REGISTER, answer(runner)).await;
    tls
}

fn answer(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// Runs an unattended configure for the repository `example/web`.
async fn configure(
    tls: &TlsMock,
    data: &Path,
    args: &[(&str, &str)],
    flags: &[&str],
) -> (Result<PathBuf, ConfigureGiteaError>, String) {
    configure_where(tls, data, args, flags, true).await
}

/// The same on a system that can run jobs in `containers` or cannot.
async fn configure_where(
    tls: &TlsMock,
    data: &Path,
    args: &[(&str, &str)],
    flags: &[&str],
    containers: bool,
) -> (Result<PathBuf, ConfigureGiteaError>, String) {
    configure_on(gitea_at(tls), data, args, flags, containers).await
}

fn gitea_at(tls: &TlsMock) -> Reach {
    Reach {
        server: ServerType::Gitea,
        url: tls.url("/example/web"),
        client: tls.trusting_client(),
        access: Access::default(),
    }
}

/// How a configure reaches its server.
struct Reach {
    server: ServerType,
    url: String,
    client: Client,
    access: Access,
}

async fn configure_on(
    Reach {
        server,
        url,
        client,
        access,
    }: Reach,
    data: &Path,
    args: &[(&str, &str)],
    flags: &[&str],
    containers: bool,
) -> (Result<PathBuf, ConfigureGiteaError>, String) {
    let console = Console::default();
    let args = [("url", url.as_str()), ("name", "example-runner")]
        .iter()
        .chain(args)
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect::<Vec<_>>();
    let flags = ["unattended"].iter().chain(flags);
    let flags = flags.map(|flag| (*flag).to_owned());
    let configure = ConfigureGitea {
        command: CommandSettings::new(args, flags, Vec::new(), console.clone()),
        server,
        client,
        connector: Connector::default(),
        access,
        store: Registrations::new(data),
        default_name: "example-host".to_owned(),
        image: "example/job:full".to_owned(),
        containers,
    };
    let result = configure.run().await.map(|configured| configured.dir);
    let output = console.0.borrow().clone();
    (result, output)
}

/// Puts `registration` where a configure for `example-runner` finds it.
fn existing(data: &Path, registration: &GiteaRegistration) {
    let staging = Registrations::new(data).prepare("example-runner", false);
    staging.unwrap().commit_gitea(registration).unwrap();
}

fn server_url(tls: &TlsMock) -> String {
    tls.url("").trim_end_matches('/').to_owned()
}

async fn sent(tls: &TlsMock, at: &str) -> Value {
    let requests = requests(tls).await;
    let request = requests.iter().find(|request| request.url.path() == at);
    request.unwrap().body_json().unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn a_configure_registers_and_keeps_what_the_server_gave() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let args = [
        ("token", TOKEN),
        ("labels", "linux:host, ubuntu:docker://example/a:1"),
    ];
    let (result, output) = configure(&tls, data.path(), &args, &["ephemeral"]).await;
    let labels = ["linux:host", "ubuntu:docker://example/a:1"].map(str::to_owned);
    assert_eq!(
        gitea_registration::load(&result.unwrap()).unwrap(),
        GiteaRegistration {
            server_type: ServerType::Gitea,
            server_url: server_url(&tls),
            scope: Some("example/web".to_owned()),
            id: 8,
            name: "example-runner".to_owned(),
            identity: Identity {
                uuid: "00000000-0000-4000-8000-000000000008".to_owned(),
                token: Secret::new(RUNNER_TOKEN.to_owned()),
            },
            labels: labels.to_vec(),
            ephemeral: true,
            access: Access::default(),
        }
    );
    let request = sent(&tls, REGISTER).await;
    assert_eq!(request["token"], TOKEN);
    assert_eq!(request["name"], "example-runner");
    assert_eq!(request["labels"], json!(["linux", "ubuntu"]));
    assert_eq!(request["ephemeral"], true);
    assert!(!output.contains(TOKEN) && !output.contains(RUNNER_TOKEN));
}

/// The common client reaches neither server here. A permission for http that
/// the address does not need is not kept.
#[tokio::test(flavor = "current_thread")]
async fn a_server_is_reached_as_the_user_permits_and_that_is_kept() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let plain = format!("{}/example/web", tls.server().uri());
    let roots = Roots::parse(tls.root_pem().as_bytes()).unwrap();
    for (url, allow_http, roots, kept) in [
        (plain, true, None, true),
        (tls.url("/example/web"), true, Some(roots), false),
    ] {
        let is_plain = roots.is_none();
        let way = Reach {
            server: ServerType::Gitea,
            url,
            client: http::client(&Proxies::default(), &http::Settings::default()).unwrap(),
            access: Access {
                allow_http,
                roots: roots.clone(),
            },
        };
        let args = [("token", TOKEN)];
        let (result, output) = configure_on(way, data.path(), &args, &["replace"], true).await;
        let saved = gitea_registration::load(&result.unwrap()).unwrap();
        let expected = Access {
            allow_http: kept,
            roots,
        };
        assert_eq!(saved.access, expected);
        assert_eq!(output.contains("not encrypted"), is_plain, "{output}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_without_encryption_is_refused_with_the_option_that_permits_it() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let way = Reach {
        url: format!("{}/example/web", tls.server().uri()),
        client: Client::new(),
        ..gitea_at(&tls)
    };
    let args = [("token", TOKEN)];
    let (result, _) = configure_on(way, data.path(), &args, &[], true).await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("--allow-http"), "{error}");
    assert!(requests(&tls).await.is_empty());
    assert_eq!(registrations(data.path()), Vec::<String>::new());
}

#[tokio::test(flavor = "current_thread")]
async fn without_labels_the_jobs_of_the_usual_names_run_in_the_default_image() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let (result, _) = configure(&tls, data.path(), &[("token", TOKEN)], &[]).await;
    let names = [
        "ubuntu-latest",
        "ubuntu-26.04",
        "ubuntu-24.04",
        "ubuntu-22.04",
    ];
    assert_eq!(
        gitea_registration::load(&result.unwrap()).unwrap().labels,
        names.map(|name| format!("{name}:docker://example/job:full"))
    );
    assert_eq!(sent(&tls, REGISTER).await["labels"], json!(names));
}

#[tokio::test(flavor = "current_thread")]
async fn an_access_token_gets_the_registration_token_and_is_not_kept() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let at = format!("{RUNNERS}/registration-token");
    mount(&tls, "POST", &at, answer(json!({ "token": TOKEN }))).await;
    let (result, output) = configure(&tls, data.path(), &[("pat", PAT)], &[]).await;
    let dir = result.unwrap();
    assert_eq!(sent(&tls, REGISTER).await["token"], TOKEN);
    let file = fs::read(dir.join(".gitea")).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains(PAT));
    assert!(!output.contains(PAT));
}

#[tokio::test(flavor = "current_thread")]
async fn a_replaced_registration_is_deleted_on_its_server() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let old = GiteaRegistration {
        server_url: server_url(&tls),
        ..gitea_registration()
    };
    existing(data.path(), &old);
    let at = format!("{RUNNERS}/registration-token");
    mount(&tls, "POST", &at, answer(json!({ "token": TOKEN }))).await;
    let gone = format!("{RUNNERS}/7");
    mount(&tls, "DELETE", &gone, ResponseTemplate::new(204)).await;
    let (result, _) = configure(&tls, data.path(), &[("pat", PAT)], &["replace"]).await;
    assert_eq!(gitea_registration::load(&result.unwrap()).unwrap().id, 8);
    let calls = calls(&tls).await;
    assert_eq!(calls.last(), Some(&format!("DELETE {gone}")), "{calls:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_replaced_registration_that_stays_is_named() {
    let (tls, elsewhere) = (gitea().await, gitea_registration());
    let here = GiteaRegistration {
        server_url: server_url(&tls),
        ..gitea_registration()
    };
    let at = format!("{RUNNERS}/registration-token");
    mount(&tls, "POST", &at, answer(json!({ "token": TOKEN }))).await;
    for (old, args) in [
        (&here, [("token", TOKEN)]),
        // The access token must not go to the other server.
        (&elsewhere, [("pat", PAT)]),
        // The server refuses the deletion.
        (&here, [("pat", PAT)]),
    ] {
        let data = tempfile::tempdir().unwrap();
        existing(data.path(), old);
        let (result, output) = configure(&tls, data.path(), &args, &["replace"]).await;
        assert_eq!(gitea_registration::load(&result.unwrap()).unwrap().id, 8);
        let line = format!("example-runner (id 7) stays on {}", old.url());
        assert!(output.contains(&line), "{output}");
    }
    let deletions = calls(&tls).await;
    let deletions = deletions.iter().filter(|call| call.starts_with("DELETE"));
    assert_eq!(deletions.count(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn an_existing_registration_without_replace_stops_before_the_registration() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    existing(data.path(), &gitea_registration());
    let (result, _) = configure(&tls, data.path(), &[("token", TOKEN)], &[]).await;
    assert!(matches!(
        result,
        Err(ConfigureGiteaError::Store(StoreError::Exists { .. }))
    ));
    assert_eq!(
        calls(&tls).await,
        [format!("POST {PING}"), format!("POST {KIND}")]
    );
    let dir = data.path().join("registrations/example-runner");
    assert_eq!(
        gitea_registration::load(&dir).unwrap(),
        gitea_registration()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_refused_registration_leaves_no_files() {
    let (tls, data) = (TlsMock::start().await, tempfile::tempdir().unwrap());
    mount(&tls, "POST", PING, answer(json!({ "data": "Hello, x!" }))).await;
    let refusal = json!({ "code": "unknown", "message": "runner registration token not found" });
    let refusal = ResponseTemplate::new(500).set_body_json(refusal);
    mount(&tls, "POST", REGISTER, refusal).await;
    let (result, _) = configure(&tls, data.path(), &[("token", TOKEN)], &[]).await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("registration token not found"), "{error}");
    assert!(!error.contains(TOKEN));
    assert_eq!(registrations(data.path()), Vec::<String>::new());
}

#[tokio::test(flavor = "current_thread")]
async fn labels_that_cannot_run_stop_before_the_registration() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let token = ("token", TOKEN);
    for (args, flags) in [
        (vec![token, ("labels", "a:kubernetes://alpine")], vec![]),
        (vec![token, ("labels", "a:docker://")], vec![]),
        (vec![token], vec!["no-default-labels"]),
    ] {
        let (result, _) = configure(&tls, data.path(), &args, &flags).await;
        assert!(result.is_err(), "{args:?}");
    }
    assert!(!calls(&tls).await.contains(&format!("POST {REGISTER}")));
    assert_eq!(registrations(data.path()), Vec::<String>::new());
}

/// A Forgejo server that has the runner 8, `made-there`, and makes it for an
/// access token too.
pub(crate) async fn forgejo() -> TlsMock {
    let tls = TlsMock::start().await;
    mount(&tls, "POST", PING, answer(json!({ "data": "Hello, x!" }))).await;
    let refusal = json!({ "code": "unauthenticated", "message": "unregistered runner" });
    let refusal = ResponseTemplate::new(401).set_body_json(refusal);
    mount(&tls, "POST", KIND, refusal).await;
    let runner = json!({ "id": 8, "uuid": UUID, "token": RUNNER_TOKEN });
    let made = ResponseTemplate::new(201).set_body_json(runner);
    mount(&tls, "POST", RUNNERS, made).await;
    tls
}

/// The answer of [`forgejo`] to a declaration.
pub(crate) async fn declares(tls: &TlsMock) {
    let runner = json!({ "id": "8", "uuid": UUID, "name": "made-there", "version": "1" });
    mount(tls, "POST", DECLARE, answer(json!({ "runner": runner }))).await;
}

async fn configure_forgejo(
    tls: &TlsMock,
    data: &Path,
    args: &[(&str, &str)],
    flags: &[&str],
) -> (Result<PathBuf, ConfigureGiteaError>, String) {
    let reach = Reach {
        server: ServerType::Forgejo,
        ..gitea_at(tls)
    };
    configure_on(reach, data, args, flags, true).await
}

/// The registration of `example/web` on [`forgejo`] that is saved as `name`.
fn on_forgejo(tls: &TlsMock, name: &str) -> GiteaRegistration {
    GiteaRegistration {
        server_type: ServerType::Forgejo,
        server_url: server_url(tls),
        scope: Some("example/web".to_owned()),
        id: 8,
        name: name.to_owned(),
        identity: Identity {
            uuid: UUID.to_owned(),
            token: Secret::new(RUNNER_TOKEN.to_owned()),
        },
        labels: vec!["linux:host".to_owned()],
        ephemeral: false,
        access: Access::default(),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_runner_that_was_made_on_forgejo_is_taken_with_its_own_name() {
    let (tls, data) = (forgejo().await, tempfile::tempdir().unwrap());
    declares(&tls).await;
    let args = [
        ("uuid", UUID),
        ("token", RUNNER_TOKEN),
        ("labels", "linux:host"),
    ];
    let (result, output) = configure_forgejo(&tls, data.path(), &args, &[]).await;
    let dir = result.unwrap();
    assert_eq!(dir, data.path().join("registrations/made-there"));
    assert_eq!(
        gitea_registration::load(&dir).unwrap(),
        on_forgejo(&tls, "made-there")
    );
    assert!(!output.contains(RUNNER_TOKEN));
    let requests = requests(&tls).await;
    let declared = requests.iter().find(|call| call.url.path() == DECLARE);
    let declared = declared.unwrap();
    assert_eq!(declared.headers["x-runner-uuid"], UUID);
    assert_eq!(declared.headers["x-runner-token"], RUNNER_TOKEN);
    let body: Value = declared.body_json().unwrap();
    assert_eq!(body["labels"], json!(["linux"]));

    // It is taken again, and must not be deleted as the one it replaces.
    let args = [&args[..], &[("pat", PAT)]].concat();
    let (result, output) = configure_forgejo(&tls, data.path(), &args, &["replace"]).await;
    assert_eq!(gitea_registration::load(&result.unwrap()).unwrap().id, 8);
    assert!(!output.contains("stays on"), "{output}");
    let calls = calls(&tls).await;
    let others = [format!("POST {REGISTER}"), format!("POST {RUNNERS}")];
    let is_change = |call: &String| call.starts_with("DELETE") || others.contains(call);
    assert!(!calls.iter().any(is_change), "{calls:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn an_access_token_makes_the_runner_on_forgejo() {
    let (tls, data) = (forgejo().await, tempfile::tempdir().unwrap());
    declares(&tls).await;
    let args = [("pat", PAT), ("labels", "linux:host")];
    let (result, output) = configure_forgejo(&tls, data.path(), &args, &["ephemeral"]).await;
    let expected = GiteaRegistration {
        ephemeral: true,
        ..on_forgejo(&tls, "example-runner")
    };
    assert_eq!(
        gitea_registration::load(&result.unwrap()).unwrap(),
        expected
    );
    let made = json!({ "name": "example-runner", "ephemeral": true });
    assert_eq!(sent(&tls, RUNNERS).await, made);
    assert_eq!(sent(&tls, DECLARE).await["labels"], json!(["linux"]));
    assert!(!output.contains(PAT) && !output.contains(RUNNER_TOKEN));
}

/// Nobody knows of the runner then, so it would stay on the server.
#[tokio::test(flavor = "current_thread")]
async fn a_runner_that_was_made_but_cannot_be_used_is_deleted_or_named() {
    for (deleted, is_named) in [(204, false), (500, true)] {
        let (tls, data) = (forgejo().await, tempfile::tempdir().unwrap());
        let fault = json!({ "code": "internal", "message": "database is locked" });
        let fault = ResponseTemplate::new(500).set_body_json(fault);
        mount(&tls, "POST", DECLARE, fault).await;
        let at = format!("{RUNNERS}/8");
        mount(&tls, "DELETE", &at, ResponseTemplate::new(deleted)).await;
        let (result, _) = configure_forgejo(&tls, data.path(), &[("pat", PAT)], &[]).await;
        let error = result.unwrap_err().to_string();
        assert!(error.contains("database is locked"), "{error}");
        assert_eq!(error.contains("example-runner (id 8)"), is_named, "{error}");
        assert!(calls(&tls).await.contains(&format!("DELETE {at}")));
        assert_eq!(registrations(data.path()), Vec::<String>::new());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn forgejo_takes_no_registration_token_and_no_other_kind_of_runner() {
    let (tls, data) = (forgejo().await, tempfile::tempdir().unwrap());
    declares(&tls).await;
    let whole = [("uuid", UUID), ("token", RUNNER_TOKEN)];
    for (args, flags) in [
        (&whole[1..], &[][..]),
        (&whole[..1], &[]),
        (&[][..], &[]),
        // The server says that the runner stays for more than one job.
        (&whole[..], &["ephemeral"]),
    ] {
        let (result, _) = configure_forgejo(&tls, data.path(), args, flags).await;
        assert!(result.is_err(), "{args:?} {flags:?}");
    }
    assert!(!calls(&tls).await.contains(&format!("POST {REGISTER}")));
    assert_eq!(registrations(data.path()), Vec::<String>::new());
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_of_the_other_kind_gets_no_token() {
    let data = tempfile::tempdir().unwrap();
    let (gitea, forgejo) = (gitea().await, forgejo().await);
    let args = [("token", TOKEN), ("pat", PAT)];
    let (on_forgejo, _) = configure(&forgejo, data.path(), &args, &[]).await;
    let (on_gitea, _) = configure_forgejo(&gitea, data.path(), &args, &[]).await;
    for (tls, result, option) in [
        (&forgejo, on_forgejo, "--server-type forgejo"),
        (&gitea, on_gitea, "--server-type gitea"),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(error.contains(option), "{error}");
        let expected = [format!("POST {PING}"), format!("POST {KIND}")];
        assert_eq!(calls(tls).await, expected);
    }
    assert_eq!(registrations(data.path()), Vec::<String>::new());
}

#[tokio::test(flavor = "current_thread")]
async fn a_system_without_containers_takes_only_labels_of_the_host() {
    let (tls, data) = (gitea().await, tempfile::tempdir().unwrap());
    let args = [("token", TOKEN), ("labels", "macos:host")];
    let (result, _) = configure_where(&tls, data.path(), &args[..1], &[], false).await;
    assert!(matches!(result, Err(ConfigureGiteaError::NoContainers(_))));
    assert_eq!(registrations(data.path()), Vec::<String>::new());
    let (result, _) = configure_where(&tls, data.path(), &args, &[], false).await;
    result.unwrap();
}
