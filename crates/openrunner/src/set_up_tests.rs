use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use openrunner_protocol::job_message;
use openrunner_protocol::proxy::Proxies;
use openrunner_protocol::vss;
use openrunner_worker::prepare::PrepareError;
use reqwest::Client;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::listener::UNREADABLE_RUNNER;
use crate::listener::tests::fixture_body;
use crate::test_files::{PermissionsExt, docker_in, symlink};

const ACQUIRE: &str =
    include_str!("../../../tests/fixtures/protocol/official/post-acquirejob-200-basic.json");
const PULL_REQUEST: &str =
    include_str!("../../../tests/fixtures/protocol/official/post-acquirejob-200-pull-request.json");

/// The line written when no docker is found.
const NO_DOCKER: &str = "docker: command not found";

/// Settings whose work and externals directories are under `root` and
/// whose `PATH` is `<root>/bin`.
fn settings(root: &Path) -> JobSettings {
    JobSettings {
        pages: root.join("pages"),
        feed_client: Client::new(),
        host_secrets: Vec::new(),
        policy: vss::CONNECTION,
        pause: |_| Duration::ZERO,
        renew_interval: crate::job::RENEW_INTERVAL,
        clock: SystemTime::now,
        machine_name: "machine".to_owned(),
        image: "ubuntu:24.04".to_owned(),
        env: vec![("PATH".to_owned(), root.join("bin").display().to_string())],
        cwd: "/".to_owned(),
        work: root.join("work"),
        externals: root.join("externals"),
        proxies: Proxies::default(),
        docker_waits: openrunner_worker::process::Waits::default(),
        cgroup: root.join("cgroup"),
        selinux_enforce: root.join("enforce"),
        backoff: || 0,
        cancel_timeout: openrunner_protocol::job_cancel::kill_after,
        step_timeout_unit: Duration::from_secs(60),
        fork_pull_requests: crate::config::Switch::default(),
        keep_workspace: crate::config::KeepWorkspace::default(),
        cache: openrunner_worker::cache::CacheManager::new(
            root.join("cache/actions"),
            root.join("cache/tools"),
            openrunner_worker::cache::DEFAULT_CACHE_MAX_BYTES,
        ),
        node_locks: openrunner_worker::node::NodeLocks::default(),
        registration_limits: std::collections::BTreeMap::new(),
        execution_mode: crate::config::ExecutionPolicy::Container,
        registration_execution_modes: std::collections::BTreeMap::new(),
        registration_extra_env: std::collections::BTreeMap::new(),
        metrics: std::rc::Rc::new(crate::metrics::Metrics::new()),
        live: std::rc::Rc::default(),
        gate: crate::gate::tests::open(),
        history: crate::history::History::new(
            root.join("history"),
            crate::history::Limits::default(),
            false,
        ),
        cache_server: crate::cache_server::CacheServing::default(),
        images: crate::job_images::JobImages::new(root.join("job-images.json")),
        own_server: None,
    }
}

/// Puts an executable `docker` file in `<root>/bin`.
fn add_docker(root: &Path) {
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let docker = docker_in(&bin);
    fs::write(&docker, "").unwrap();
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The recorded job message after `change`.
fn body(change: impl FnOnce(&mut Value)) -> JobBody {
    let mut message = fixture_body(ACQUIRE);
    change(&mut message);
    job_message::parse(&message.to_string()).unwrap()
}

/// The recorded job message whose github context holds `pairs`.
fn with_github(pairs: &Value) -> JobBody {
    body(|message| message["contextData"]["github"] = json!({ "t": 2, "d": pairs }))
}

fn registered<'a>(work_name: &'a str, label: &'a Result<String, String>) -> Registered<'a> {
    Registered { work_name, label }
}

/// Prepares `body` for the registration `runner` with a readable label.
fn prepared(root: &Path, body: &JobBody) -> Result<Prepared, String> {
    let label = Ok("abc123".to_owned());
    prepare(&settings(root), &registered("runner", &label), body)
}

#[test]
fn a_job_is_prepared_in_the_workspace_of_its_repository() {
    // The text after the last '/' names the directory, and the workspace is
    // {work}/{name}/{name}. The docker path is the PATH part and the program.
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello-world" }]));
    let prepared = prepared(root.path(), &body).unwrap();
    let bin = root.path().join("bin");
    assert_eq!(Path::new(&prepared.docker), docker_in(&bin));
    let work = root.path().join("work").join("runner");
    assert!(work.join("hello-world").join("hello-world").is_dir());
    assert_eq!(prepared.directories.work, work);
    assert_eq!(prepared.mode, ExecutionMode::Container);
    let Some(container) = prepared.container.as_ref() else {
        panic!("expected container in Container mode");
    };
    assert_eq!(container.label, "abc123");
    assert_eq!(container.image, "ubuntu:24.04");
}

#[test]
fn the_last_repository_of_the_github_context_wins_without_regard_to_case() {
    // Each pair goes into a map whose keys compare without case, so a later
    // key replaces an earlier one.
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    let body = with_github(&json!([
        { "k": "repository", "v": "octo-org/first" },
        { "k": "REPOSITORY", "v": "octo-org/second" },
    ]));
    prepared(root.path(), &body).unwrap();
    let work = root.path().join("work").join("runner");
    assert!(work.join("second").join("second").is_dir());
    assert!(!work.join("first").exists());
}

#[test]
fn a_work_name_that_is_not_one_plain_directory_name_is_refused_before_any_directory() {
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello" }]));
    let label = Ok("abc123".to_owned());
    for name in ["", ".", "..", "a/b", "../a", "a b", "a\nb", "\u{fc}"] {
        let refused = prepare(&settings(root.path()), &registered(name, &label), &body);
        assert_eq!(refused.err().as_deref(), Some(WORK_NAME), "{name:?}");
    }
    assert!(!root.path().join("work").exists());
}

#[test]
fn a_repository_that_is_missing_or_not_one_plain_name_is_refused() {
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    let refused = PrepareError::Workspace.to_string();
    let values = [
        json!("octo-org/.."),
        json!("octo-org/"),
        json!("octo-org/a\nb"),
        json!(".."),
        json!(7),
        json!({ "t": 2, "d": [] }),
    ];
    for value in values {
        let body = with_github(&json!([{ "k": "repository", "v": value }]));
        let answer = prepared(root.path(), &body).err();
        assert_eq!(answer.as_deref(), Some(refused.as_str()), "{value}");
    }
    let without = [
        body(|message| {
            message["contextData"]
                .as_object_mut()
                .unwrap()
                .remove("github");
        }),
        with_github(&json!([{ "k": "repository_owner", "v": "octo-org" }])),
        body(|message| message["contextData"]["github"] = json!("octo-org/hello")),
    ];
    for body in without {
        let answer = prepared(root.path(), &body).err();
        assert_eq!(answer.as_deref(), Some(refused.as_str()));
    }
    let work = root.path().join("work").join("runner");
    assert_eq!(fs::read_dir(work).map_or(0, Iterator::count), 0);
}

#[test]
fn a_job_with_a_container_or_services_sets_up_and_applies_registration_limits() {
    for member in ["jobContainer", "jobServiceContainers"] {
        let Ok(root) = TempDir::new() else {
            panic!("temp dir");
        };
        add_docker(root.path());
        let body = body(|message| {
            message[member] = json!("ubuntu:24.04");
            let pairs = json!([{ "k": "repository", "v": "octo-org/hello" }]);
            message["contextData"]["github"] = json!({ "t": 2, "d": pairs });
        });
        let mut s = settings(root.path());
        s.registration_limits.insert(
            "runner".to_owned(),
            crate::config::ResourceLimits {
                cpus: Some("2".to_owned()),
                memory: Some("2g".to_owned()),
            },
        );
        let ok = prepare(&s, &registered("runner", &Ok("label".to_owned())), &body);
        let Ok(ok) = ok else {
            panic!("container/services job should prepare: {member}");
        };
        let Some(container) = ok.container.as_ref() else {
            panic!("expected container for linux job");
        };
        assert_eq!(container.cpus.as_deref(), Some("2"));
        assert_eq!(container.memory.as_deref(), Some("2g"));
        let work = root.path().join("work").join("runner");
        assert!(work.join("hello").join("hello").is_dir(), "{member}");
    }
}

#[test]
fn docker_is_looked_up_before_the_label() {
    let Ok(root) = TempDir::new() else {
        panic!("temp dir");
    };
    let repository = json!([{ "k": "repository", "v": "octo-org/hello" }]);
    let unreadable = Err(UNREADABLE_RUNNER.to_owned());
    let plain = with_github(&repository);
    let refused = prepare(
        &settings(root.path()),
        &registered("runner", &unreadable),
        &plain,
    );
    assert_eq!(refused.err().as_deref(), Some(NO_DOCKER));
    add_docker(root.path());
    let refused = prepare(
        &settings(root.path()),
        &registered("runner", &unreadable),
        &plain,
    );
    assert_eq!(refused.err().as_deref(), Some(UNREADABLE_RUNNER));
}

#[test]
fn action_steps_prepare_cleanly_and_pipeline_dir_tracks_work_repo() {
    let root = TempDir::new().ok();
    let Some(root) = root else {
        panic!("create temp dir");
    };
    add_docker(root.path());
    let plain = with_github(&json!([{ "k": "repository", "v": "octo-org/hello" }]));
    let Ok(ok) = prepared(root.path(), &plain) else {
        panic!("script job should prepare");
    };
    assert_eq!(ok.pipeline_dir, root.path().join("work/runner/hello"));

    for step in [
        json!({
            "id": "00000000-0000-0000-0000-000000000010",
            "type": "action",
            "condition": "success()",
            "reference": {
                "type": "repository",
                "name": "actions/checkout",
                "ref": "v4",
                "repositoryType": "GitHub"
            }
        }),
        json!({
            "id": "00000000-0000-0000-0000-000000000011",
            "type": "action",
            "condition": "success()",
            "reference": {
                "type": "containerRegistry",
                "image": "alpine:3.20"
            }
        }),
    ] {
        let with_action = body(|message| {
            message["contextData"]["github"] =
                json!({ "t": 2, "d": [{ "k": "repository", "v": "octo-org/hello" }] });
            message["steps"] = json!([step]);
        });
        assert!(prepared(root.path(), &with_action).is_ok());
    }
}

/// `value` in the form of a job message, where an object is a list of pairs.
fn encoded(value: &Value) -> Value {
    let Some(object) = value.as_object() else {
        return value.clone();
    };
    let pairs = object
        .iter()
        .map(|(key, value)| json!({ "k": key, "v": encoded(value) }));
    json!({ "t": 2, "d": pairs.collect::<Vec<_>>() })
}

/// A job whose event holds `event`.
fn with_event(event: &Value) -> JobBody {
    with_github(&json!([
        { "k": "repository", "v": "octo-org/hello" },
        { "k": "event", "v": encoded(event) },
    ]))
}

/// A job for a pull request from `head` into the repository 1.
fn pull_request(head: &Value) -> JobBody {
    let base = json!({ "ref": "main", "repo": { "id": 1, "fork": false } });
    with_event(&json!({ "pull_request": { "head": head, "base": base } }))
}

/// The head of a pull request from a branch of the repository 1 itself.
fn own_branch() -> Value {
    json!({ "label": "topic", "ref": "topic", "repo": { "id": 1, "fork": false } })
}

/// The head of a pull request from a fork of the repository 1.
fn fork() -> Value {
    json!({ "label": "topic", "ref": "topic", "repo": { "id": 2, "fork": true } })
}

#[test]
fn only_a_job_on_the_host_keeps_its_workspace() {
    let root = TempDir::new().unwrap();
    let mut settings = settings(root.path());
    add_docker(root.path());
    settings.keep_workspace.jobs.is_on = true;
    let label = Ok("label".to_owned());
    for (mode, keeps) in [
        (ExecutionPolicy::Host, true),
        (ExecutionPolicy::Container, false),
    ] {
        settings.execution_mode = mode;
        let body = pull_request(&own_branch());
        let prepared = prepare(&settings, &registered("runner", &label), &body).unwrap();
        assert_eq!(prepared.keeps_workspace(), keeps, "{mode:?}");
    }
}

/// Checks that `body` is refused before anything is made for it, and that it
/// runs where such jobs are allowed.
fn assert_refused(body: &JobBody, case: &str) {
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    let error = prepared(root.path(), body).err();
    assert_eq!(error.as_deref(), Some(FORK_PULL_REQUEST), "{case}");
    assert!(!root.path().join("work").exists(), "{case}");

    let mut settings = settings(root.path());
    let allowed = &mut settings.fork_pull_requests.registrations;
    allowed.insert("other".to_owned(), true);
    let label = Ok("abc123".to_owned());
    let refused = prepare(&settings, &registered("runner", &label), body);
    assert_eq!(refused.err().as_deref(), Some(FORK_PULL_REQUEST), "{case}");
    assert!(
        prepare(&settings, &registered("other", &label), body).is_ok(),
        "{case}"
    );
}

fn assert_runs(body: &JobBody, case: &str) {
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    assert_eq!(prepared(root.path(), body).err(), None, "{case}");
}

#[test]
fn a_pull_request_from_outside_the_repository_is_refused_unless_allowed() {
    // Who may only read the repository can push to refs/for/. Such a pull
    // request names the repository itself as its head, and only its ref
    // tells it apart. Not every server leaves its label empty.
    let pushed = |label: &str| json!({ "label": label, "ref": "refs/pull/3/head", "repo": { "id": 1, "fork": false } });
    for (case, head) in [
        ("fork", fork()),
        ("pushed without a fork", pushed("")),
        (
            "pushed without a fork, with a label",
            pushed("reader/topic"),
        ),
        (
            "from the original of a fork",
            json!({ "label": "topic", "ref": "topic", "repo": { "id": 2, "fork": false } }),
        ),
        (
            "deleted repository",
            json!({ "label": "topic", "ref": "topic", "repo": null }),
        ),
    ] {
        assert_refused(&pull_request(&head), case);
    }
}

#[test]
fn a_pull_request_that_does_not_prove_its_origin_is_refused() {
    let head = own_branch();
    let without = |key: &str| {
        let mut head = own_branch();
        head.as_object_mut().unwrap().remove(key);
        head
    };
    for (case, head) in [
        ("no repository", without("repo")),
        ("no ref", without("ref")),
        (
            "no id",
            json!({ "ref": "topic", "repo": { "fork": false } }),
        ),
        ("text id", json!({ "ref": "topic", "repo": { "id": "1" } })),
        ("null id", json!({ "ref": "topic", "repo": { "id": null } })),
        ("text", json!("topic")),
    ] {
        assert_refused(&pull_request(&head), case);
    }
    for (case, event) in [
        ("no base", json!({ "pull_request": { "head": head } })),
        // Two ids that are missing or no numbers do not count as the same.
        (
            "no ids",
            json!({ "pull_request": {
                "head": { "ref": "topic", "repo": {} },
                "base": { "ref": "main", "repo": {} },
            } }),
        ),
        (
            "text ids",
            json!({ "pull_request": {
                "head": { "ref": "topic", "repo": { "id": "" } },
                "base": { "ref": "main", "repo": { "id": "" } },
            } }),
        ),
        ("no object", json!({ "pull_request": "topic" })),
    ] {
        assert_refused(&with_event(&event), case);
    }
}

#[test]
fn a_job_of_the_repository_itself_runs() {
    assert_runs(&pull_request(&own_branch()), "own branch");
    // A repository that is a fork itself has pull requests of its own too.
    let repo = json!({ "id": 1, "fork": true });
    let event = json!({ "pull_request": {
        "head": { "ref": "topic", "repo": repo },
        "base": { "ref": "main", "repo": repo },
    } });
    assert_runs(&with_event(&event), "own branch of a fork");
    assert_runs(&with_event(&json!({ "ref": "refs/heads/example" })), "push");
    assert_runs(&with_event(&json!({ "pull_request": null })), "null");

    let recorded = job_message::parse(&fixture_body(PULL_REQUEST).to_string()).unwrap();
    assert!(!is_fork_pull_request(&recorded));
}

#[test]
fn containers_of_a_null_token_are_none() {
    let root = TempDir::new().unwrap();
    add_docker(root.path());
    let null_container = body(|message| {
        message["jobContainer"] = json!({ "type": 7 });
        message["jobServiceContainers"] = json!({ "type": 7 });
        message["contextData"]["github"] =
            json!({ "t": 2, "d": [{ "k": "repository", "v": "octo-org/hello" }] });
    });
    assert!(prepared(root.path(), &null_container).is_ok());
}

#[test]
fn prepare_for_macos_uses_host_mode_without_docker() {
    let Ok(root) = TempDir::new() else {
        panic!("create temp dir");
    };
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello-mac" }]));
    let label = Ok("abc123".to_owned());
    let mut auto_settings = settings(root.path());
    auto_settings.execution_mode = crate::config::ExecutionPolicy::Auto;
    let Ok(prepared) = prepare_for_os(
        &auto_settings,
        &registered("runner", &label),
        &body,
        "macOS",
    ) else {
        panic!("expected macOS host setup to succeed without docker");
    };
    assert_eq!(prepared.mode, ExecutionMode::Host);
    assert_eq!(prepared.docker, "");
    assert!(prepared.container.is_none());
    assert_eq!(prepared.services.len(), 0);
    assert!(root.path().join("work/runner/hello-mac/hello-mac").is_dir());
    assert!(
        root.path()
            .join("work/runner/_temp/_github_workflow")
            .is_dir()
    );
}

#[test]
fn a_path_of_a_drive_loses_the_prefix_that_programs_refuse() {
    let cases = [
        (r"\\?\C:\work\_temp", Some(r"C:\work\_temp")),
        (r"\\?\c:\", Some(r"c:\")),
        (r"\\?\UNC\server\share", None),
        (r"\\?\Volume{1}\work", None),
        (r"\\?\C:", None),
        (r"\\?\é:\work", None),
        (r"\\?\", None),
        (r"C:\work", None),
    ];
    for (path, expected) in cases {
        assert_eq!(drive_path(path), expected, "{path}");
    }
}

#[cfg(windows)]
#[test]
fn the_directories_of_a_job_start_with_a_drive() {
    let root = TempDir::new().unwrap();
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello" }]));
    let label = Ok("abc123".to_owned());
    let mut settings = settings(root.path());
    settings.execution_mode = crate::config::ExecutionPolicy::Host;
    let registered = registered("runner", &label);
    let prepared = prepare_for_os(&settings, &registered, &body, "Windows").unwrap();
    for path in [
        &prepared.directories.work,
        &prepared.pipeline_dir,
        &prepared.workspace,
    ] {
        assert_eq!(path.to_str().unwrap().get(1..3), Some(r":\"), "{path:?}");
    }
}

#[test]
fn prepare_for_macos_canonicalizes_symlinked_work_paths() {
    let Ok(dir) = TempDir::new() else {
        panic!("create temp dir");
    };
    let real = dir.path().join("real");
    let link = dir.path().join("link");
    assert!(fs::create_dir_all(&real).is_ok());
    assert!(symlink(&real, &link).is_ok());
    let Some(canon_real) = real_path(&real) else {
        panic!("canonicalize real root");
    };

    let mut s = settings(dir.path());
    s.execution_mode = crate::config::ExecutionPolicy::Auto;
    s.work = link.join("work");
    s.externals = link.join("externals");
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello-mac" }]));
    let label = Ok("abc123".to_owned());
    let Ok(prepared) = prepare_for_os(&s, &registered("runner", &label), &body, "macOS") else {
        panic!("expected macOS host setup to succeed");
    };
    assert_eq!(prepared.directories.work, canon_real.join("work/runner"));
    assert_eq!(
        prepared.pipeline_dir,
        canon_real.join("work/runner/hello-mac")
    );
    assert_eq!(
        prepared.workspace,
        canon_real.join("work/runner/hello-mac/hello-mac")
    );
}

#[test]
fn prepare_for_macos_respects_execution_policy() {
    let Ok(root) = TempDir::new() else {
        panic!("create temp dir");
    };
    add_docker(root.path());
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello-mac" }]));
    let label = Ok("abc123".to_owned());

    let mut host_only = settings(root.path());
    host_only.execution_mode = crate::config::ExecutionPolicy::Host;
    let Ok(host_prep) = prepare_for_os(&host_only, &registered("runner", &label), &body, "macOS")
    else {
        panic!("host policy");
    };
    assert_eq!(host_prep.mode, ExecutionMode::Host);
    assert!(!host_prep.allow_docker_actions);
    assert!(host_prep.container.is_none());

    let mut ctr_only = settings(root.path());
    ctr_only.execution_mode = crate::config::ExecutionPolicy::Container;
    let Ok(ctr_prep) = prepare_for_os(&ctr_only, &registered("runner", &label), &body, "macOS")
    else {
        panic!("container policy");
    };
    assert_eq!(ctr_prep.mode, ExecutionMode::Container);
    assert!(ctr_prep.allow_docker_actions);
    assert!(ctr_prep.container.is_some());
    let docker = docker_in(&root.path().join("bin"));
    assert_eq!(Path::new(&ctr_prep.docker), docker);
}

#[test]
fn prepare_for_linux_supports_auto_host_and_container_policies() {
    let Ok(root) = TempDir::new() else {
        panic!("create temp dir");
    };
    add_docker(root.path());
    let body = with_github(&json!([{ "k": "repository", "v": "octo-org/hello-linux" }]));
    let label = Ok("abc123".to_owned());

    let mut auto_cfg = settings(root.path());
    auto_cfg.execution_mode = crate::config::ExecutionPolicy::Auto;
    let Ok(auto_prep) = prepare_for_os(&auto_cfg, &registered("runner", &label), &body, "Linux")
    else {
        panic!("linux auto policy");
    };
    assert_eq!(auto_prep.mode, ExecutionMode::Host);
    assert!(auto_prep.allow_docker_actions);
    assert_eq!(auto_prep.docker, "");
    assert!(auto_prep.container.is_none());

    let mut host_cfg = settings(root.path());
    host_cfg.execution_mode = crate::config::ExecutionPolicy::Host;
    let Ok(host_prep) = prepare_for_os(&host_cfg, &registered("runner", &label), &body, "Linux")
    else {
        panic!("linux host policy");
    };
    assert_eq!(host_prep.mode, ExecutionMode::Host);
    assert!(!host_prep.allow_docker_actions);
    assert_eq!(host_prep.docker, "");
    assert!(host_prep.container.is_none());

    let mut ctr_cfg = settings(root.path());
    ctr_cfg.execution_mode = crate::config::ExecutionPolicy::Container;
    let Ok(ctr_prep) = prepare_for_os(&ctr_cfg, &registered("runner", &label), &body, "Linux")
    else {
        panic!("linux container policy");
    };
    assert_eq!(ctr_prep.mode, ExecutionMode::Container);
    assert!(ctr_prep.allow_docker_actions);
    assert!(ctr_prep.container.is_some());
    let docker = docker_in(&root.path().join("bin"));
    assert_eq!(Path::new(&ctr_prep.docker), docker);
}
