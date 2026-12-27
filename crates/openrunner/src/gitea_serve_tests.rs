use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use openrunner_protocol::gitea::ServerType;
use openrunner_protocol::gitea_access::{Access, Connector, Roots};
use openrunner_protocol::http;
use openrunner_protocol::proxy::Proxies;
use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use tokio::sync::watch;
use wiremock::matchers::path_regex;
use wiremock::{Mock, Request, Respond, ResponseTemplate};

use super::*;
use crate::config::ExecutionPolicy;
use crate::gate;
use crate::gitea_registration;
use crate::gitea_registration::tests::gitea_registration;
use crate::listener::tests::{TEST_LIMIT, hosting, json_answer, mount, requests};
use crate::setup::tests::settings;
use crate::test_files::host_env;

const DECLARE: &str = "/api/actions/runner.v1.RunnerService/Declare";
const NAME: &str = "web";

/// The lines, errors and warnings with `error: ` in front.
#[derive(Clone, Default)]
struct Lines(Rc<RefCell<Vec<String>>>);

impl Output for Lines {
    fn line(&mut self, text: &str) -> io::Result<()> {
        self.0.borrow_mut().push(text.to_owned());
        Ok(())
    }

    fn error(&mut self, text: &str) -> io::Result<()> {
        self.line(&format!("error: {text}"))
    }
}

#[derive(Default)]
struct Asked {
    /// The answers to the next questions for a task; no task after them.
    answers: VecDeque<ResponseTemplate>,
    /// The version in each question.
    versions: Vec<String>,
    /// The key of each question.
    keys: Vec<Option<String>>,
    /// The result of each task that ended.
    results: Vec<String>,
    /// Whether a task was asked for while one ran.
    overlapped: bool,
    is_running: bool,
}

/// The part of the server that gives tasks and takes their reports.
#[derive(Clone, Default)]
struct Tasks(Arc<Mutex<Asked>>);

impl Tasks {
    fn with<T>(&self, read: impl FnOnce(&mut Asked) -> T) -> T {
        read(&mut self.0.lock().unwrap())
    }

    fn answer(&self, answer: ResponseTemplate) {
        self.with(|asked| asked.answers.push_back(answer));
    }

    fn asked(&self) -> usize {
        self.with(|asked| asked.versions.len())
    }

    async fn until(&self, is_so: impl Fn(&mut Asked) -> bool) {
        while !self.with(&is_so) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

impl Respond for Tasks {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = request.body_json().unwrap();
        self.with(|asked| match request.url.path().rsplit('/').next() {
            Some("FetchTask") => {
                asked.overlapped |= asked.is_running;
                let version = body["tasksVersion"].as_str().unwrap_or("0");
                asked.versions.push(version.to_owned());
                let key = request.headers.get("x-runner-request-key");
                let key = key.map(|key| key.to_str().unwrap().to_owned());
                asked.keys.push(key);
                asked.answers.pop_front().unwrap_or_else(|| no_task(1))
            }
            Some("UpdateLog") => {
                let index: usize = body["index"].as_str().unwrap_or("0").parse().unwrap();
                let rows = body["rows"].as_array().map_or(0, Vec::len);
                json_answer(200, &json!({ "ackIndex": (index + rows).to_string() }))
            }
            _ => {
                let result = body["state"]["result"].as_str().unwrap_or_default();
                asked.is_running = matches!(result, "" | "RESULT_UNSPECIFIED");
                if !asked.is_running {
                    asked.results.push(result.to_owned());
                }
                json_answer(200, &json!({}))
            }
        })
    }
}

fn no_task(version: u32) -> ResponseTemplate {
    json_answer(200, &json!({ "tasksVersion": version.to_string() }))
}

/// A task of the version `version` whose one step runs `script`.
fn task(version: u32, script: &str) -> ResponseTemplate {
    let workflow = format!(
        "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: {script}\n"
    );
    let task = json!({
        "id": "4",
        "workflowPayload": BASE64_STANDARD.encode(workflow),
        "context": { "job": "build", "repository": "example-user/example-repo" },
    });
    let answer = json!({ "task": task, "tasksVersion": version.to_string() });
    json_answer(200, &answer)
}

struct Machine {
    tls: TlsMock,
    root: tempfile::TempDir,
    lines: Lines,
    tasks: Tasks,
    host: Host,
    shutdown: watch::Sender<bool>,
    drain: watch::Sender<bool>,
    retire: watch::Sender<bool>,
}

impl Machine {
    async fn new() -> Self {
        Self::limited_to(0).await
    }

    /// A machine that runs at most `max_jobs` jobs; zero is no limit.
    async fn limited_to(max_jobs: u32) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut settings = settings(root.path());
        settings.env = host_env();
        settings.execution_mode = ExecutionPolicy::Host;
        settings.gate = gate::tests::limited_to(max_jobs);
        let machine = Self {
            tls: TlsMock::start().await,
            root,
            lines: Lines::default(),
            tasks: Tasks::default(),
            host: hosting(settings),
            shutdown: watch::Sender::new(false),
            drain: watch::Sender::new(false),
            retire: watch::Sender::new(false),
        };
        fs::create_dir(machine.dir()).unwrap();
        let tasks = path_regex("/runner.v1.RunnerService/(FetchTask|UpdateLog|UpdateTask)$");
        let tasks = Mock::given(tasks).respond_with(machine.tasks.clone());
        tasks.mount(machine.tls.server()).await;
        machine
    }

    async fn connected(max_jobs: u32) -> Self {
        let machine = Self::limited_to(max_jobs).await;
        machine.answers(json_answer(200, &json!({})), 1).await;
        machine
    }

    fn has_line(&self, part: &str) -> bool {
        self.lines.0.borrow().iter().any(|line| line.contains(part))
    }

    fn is_busy(&self) -> bool {
        let seen = self.host.jobs.get().live.registrations();
        seen.first().is_some_and(|seen| seen.busy)
    }

    fn dir(&self) -> PathBuf {
        self.root.path().join(NAME)
    }

    async fn answers(&self, answer: ResponseTemplate, times: u64) {
        mount(&self.tls, "POST", DECLARE, answer, times).await;
    }

    async fn calls(&self) -> usize {
        requests(&self.tls, "POST", DECLARE).await.len()
    }

    fn link(&self) -> Option<Link> {
        let seen = self.host.jobs.get().live.registrations();
        seen.first().map(|seen| seen.link)
    }

    async fn until(&self, link: Link) {
        while self.link() != Some(link) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Serves a registration that is `ephemeral` or not, with `wait` between
    /// two tries, while `work` runs.
    async fn serve(&self, ephemeral: bool, wait: Duration, work: impl AsyncFnOnce()) -> Exit {
        let registration = GiteaRegistration {
            server_url: self.tls.url("").trim_end_matches('/').to_owned(),
            ephemeral,
            ..gitea_registration()
        };
        let clients = Clients {
            own: self.tls.trusting_client(),
            common: self.tls.trusting_client(),
        };
        self.serve_as(registration, clients, wait, work).await
    }

    async fn serve_as(
        &self,
        registration: GiteaRegistration,
        clients: Clients,
        wait: Duration,
        work: impl AsyncFnOnce(),
    ) -> Exit {
        let registration = GiteaRegistration {
            labels: vec!["ubuntu-latest:host".to_owned()],
            ..registration
        };
        gitea_registration::save(&self.dir(), &registration).unwrap();
        let runner = GiteaRunner::new(
            clients,
            registration,
            (NAME.to_owned(), self.dir()),
            self.host.clone(),
            self.lines.clone(),
            move |_| wait,
        );
        let signals = Signals::new(self.shutdown.subscribe(), self.drain.subscribe())
            .retired_by(self.retire.subscribe());
        let both = async { tokio::join!(runner.serve(signals), work()).0 };
        let exit = tokio::time::timeout(TEST_LIMIT, both).await;
        exit.unwrap_or_else(|_| panic!("it did not end; shown {:?}", self.lines.0.borrow()))
    }
}

fn unknown() -> ResponseTemplate {
    let body = json!({ "code": "unknown", "message": "rpc error: unregistered runner" });
    json_answer(500, &body)
}

fn exit(code: u8, drained: bool, removed: bool) -> Exit {
    Exit {
        drained,
        removed,
        ..Exit::with(code)
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_registration_declares_itself_and_stays_until_a_signal() {
    for (signal, expected) in [
        ("shutdown", exit(SUCCESS, false, false)),
        ("drain", exit(SUCCESS, true, false)),
        ("retire", exit(SUCCESS, false, false)),
    ] {
        let machine = Machine::new().await;
        machine.answers(json_answer(200, &json!({})), 1).await;
        let ended = machine
            .serve(false, Duration::ZERO, async || {
                machine.until(Link::Connected).await;
                let sender = match signal {
                    "shutdown" => &machine.shutdown,
                    "drain" => &machine.drain,
                    _ => &machine.retire,
                };
                sender.send_replace(true);
            })
            .await;
        assert_eq!(ended, expected, "{signal}");
        let sent = requests(&machine.tls, "POST", DECLARE).await;
        let body: Value = sent[0].body_json().unwrap();
        assert_eq!(body["labels"], json!(["ubuntu-latest"]));
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        let lines = machine.lines.0.borrow().join("\n");
        assert!(!lines.contains("fake-runner-token"), "{lines}");
        assert!(machine.dir().join(".gitea").exists());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_that_is_down_is_asked_again_until_it_answers() {
    let machine = Machine::new().await;
    machine.answers(ResponseTemplate::new(502), 2).await;
    machine.answers(json_answer(200, &json!({})), 1).await;
    let ended = machine
        .serve(false, Duration::from_millis(20), async || {
            machine.until(Link::Reconnecting).await;
            machine.until(Link::Connected).await;
            machine.shutdown.send_replace(true);
        })
        .await;
    assert_eq!(ended, Exit::with(SUCCESS));
    assert_eq!(machine.calls().await, 3);
}

/// Without this the end of the service waits for the server.
#[tokio::test(flavor = "current_thread")]
async fn a_signal_ends_the_wait_and_a_call_that_hangs() {
    let hour = Duration::from_secs(3600);
    let machine = Machine::new().await;
    machine.answers(ResponseTemplate::new(502), 1).await;
    let ended = machine
        .serve(false, hour, async || {
            machine.until(Link::Reconnecting).await;
            machine.drain.send_replace(true);
        })
        .await;
    assert_eq!(ended, exit(SUCCESS, true, false));

    let machine = Machine::new().await;
    machine
        .answers(json_answer(200, &json!({})).set_delay(hour), 1)
        .await;
    let ended = machine
        .serve(false, hour, async || {
            while machine.calls().await == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            machine.shutdown.send_replace(true);
        })
        .await;
    assert_eq!(ended, exit(SUCCESS, false, false));
}

#[tokio::test(flavor = "current_thread")]
async fn a_registration_that_the_server_does_not_know_fails_and_keeps_its_file() {
    let machine = Machine::new().await;
    machine.answers(unknown(), 100).await;
    let ended = machine.serve(false, Duration::ZERO, async || {}).await;
    assert_eq!(ended, exit(TERMINATED_ERROR, false, false));
    assert_eq!(machine.calls().await, 1);
    assert!(machine.dir().join(".gitea").exists());
    let lines = machine.lines.0.borrow().join("\n");
    let hint = "'openrunner remove --local --registration web'";
    assert!(
        lines.starts_with("error: ") && lines.contains(hint),
        "{lines}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_one_time_registration_that_the_server_dropped_goes_with_its_file() {
    let machine = Machine::new().await;
    machine.answers(unknown(), 100).await;
    let ended = machine.serve(true, Duration::ZERO, async || {}).await;
    // No job ran, so it is removed and not spent.
    assert_eq!(ended, exit(SUCCESS, false, true));
    assert!(!machine.dir().exists());
}

/// A replacement deletes the old registration on the server, so the old task
/// hears that it is unknown while the new file is at its path.
#[tokio::test(flavor = "current_thread")]
async fn the_file_of_the_registration_that_replaced_it_stays() {
    let machine = Machine::new().await;
    machine.answers(ResponseTemplate::new(502), 1).await;
    machine.answers(unknown(), 100).await;
    let ended = machine
        .serve(true, Duration::from_millis(100), async || {
            machine.until(Link::Reconnecting).await;
            fs::rename(machine.dir(), machine.root.path().join("old")).unwrap();
            fs::create_dir(machine.dir()).unwrap();
            gitea_registration::save(&machine.dir(), &gitea_registration()).unwrap();
        })
        .await;
    assert_eq!(ended, exit(SUCCESS, false, true));
    assert!(machine.dir().join(".gitea").exists());
}

#[tokio::test(flavor = "current_thread")]
async fn a_signal_that_never_comes_ends_nothing() {
    let machine = Machine::new().await;
    let mut signals = Signals::new(machine.shutdown.subscribe(), machine.drain.subscribe());
    assert_eq!(unless_ended(&mut signals, async { 1 }).await, Ok(1));
    machine.shutdown.send_replace(true);
    turned(&mut signals.shutdown).await;
    assert_eq!(
        unless_ended(&mut signals, async { 1 }).await,
        Err(Listened::Stopped)
    );
}

const SHORT: Duration = Duration::from_millis(5);

#[tokio::test(flavor = "current_thread")]
async fn one_task_after_the_other_is_taken_and_reported() {
    let machine = Machine::connected(0).await;
    machine.tasks.answer(no_task(3));
    machine.tasks.answer(task(4, "exit 0"));
    machine.tasks.answer(task(4, "exit 3"));
    machine.tasks.answer(no_task(5));
    let ended = machine
        .serve(false, SHORT, async || {
            machine.tasks.until(|asked| asked.versions.len() == 5).await;
            assert!(!machine.is_busy());
            machine.drain.send_replace(true);
        })
        .await;
    assert_eq!(ended, exit(SUCCESS, true, false));
    machine.tasks.with(|asked| {
        // After a task no version is named, so the server looks again.
        assert_eq!(asked.versions[..5], ["0", "3", "0", "0", "5"]);
        assert_eq!(asked.results, ["RESULT_SUCCESS", "RESULT_FAILURE"]);
        assert!(!asked.overlapped);
    });
    assert!(machine.dir().join(".gitea").exists());
    assert_eq!(machine.host.jobs.get().gate.hold(), None);
}

/// The client for every other address reaches neither server here, so each
/// call of the job must use the one that the registration permits.
#[tokio::test(flavor = "current_thread")]
async fn a_job_reaches_its_server_only_with_the_client_of_the_registration() {
    let common = http::client(&Proxies::default(), &http::Settings::default()).unwrap();
    for allow_http in [true, false] {
        let machine = Machine::connected(0).await;
        machine.tasks.answer(task(4, "exit 0"));
        let pem = (!allow_http).then(|| machine.tls.root_pem().to_owned());
        let server_url = if allow_http {
            machine.tls.server().uri()
        } else {
            machine.tls.url("").trim_end_matches('/').to_owned()
        };
        let access = Access {
            allow_http,
            roots: pem.map(|pem| Roots::parse(pem.as_bytes()).unwrap()),
        };
        let clients = Clients {
            own: Connector::default().client(&common, &access).unwrap(),
            common: common.clone(),
        };
        let registration = GiteaRegistration {
            server_url,
            access: access.clone(),
            ..gitea_registration()
        };
        let work = async || {
            machine.tasks.until(|asked| asked.results.len() == 1).await;
            machine.shutdown.send_replace(true);
        };
        let ended = machine.serve_as(registration, clients, SHORT, work).await;
        assert_eq!(ended, exit(SUCCESS, false, false));
        let results = machine.tasks.with(|asked| asked.results.clone());
        assert_eq!(results, ["RESULT_SUCCESS"]);
        assert_eq!(machine.has_line("not encrypted"), allow_http);
        let externals = machine.host.jobs.get().externals.clone();
        let file = externals.join("authorities").join(format!("{NAME}.pem"));
        let written = fs::read(file).ok().map(|pem| Roots::parse(&pem).unwrap());
        assert_eq!(written, access.roots);
    }
}

/// A task that came can no longer be given back.
#[tokio::test(flavor = "current_thread")]
async fn no_task_is_asked_for_when_the_file_of_the_authorities_fails() {
    let machine = Machine::connected(0).await;
    machine.tasks.answer(task(4, "exit 0"));
    let externals = machine.host.jobs.get().externals.clone();
    fs::write(&externals, "a file").unwrap();
    let registration = GiteaRegistration {
        server_url: machine.tls.url("").trim_end_matches('/').to_owned(),
        access: Access {
            allow_http: false,
            roots: Some(Roots::parse(machine.tls.root_pem().as_bytes()).unwrap()),
        },
        ..gitea_registration()
    };
    let clients = Clients {
        own: machine.tls.trusting_client(),
        common: machine.tls.trusting_client(),
    };
    let ended = machine
        .serve_as(registration, clients, SHORT, async || {})
        .await;
    assert_eq!(ended, exit(TERMINATED_ERROR, false, false));
    assert_eq!(machine.tasks.asked(), 0);
}

/// The server gave the task away with the answer, so it must get a result.
#[tokio::test(flavor = "current_thread")]
async fn a_task_that_comes_after_a_signal_still_ends_at_the_server() {
    for (signal, result, drained) in [
        ("drain", "RESULT_SUCCESS", true),
        ("shutdown", "RESULT_CANCELLED", false),
    ] {
        let machine = Machine::connected(0).await;
        let late = task(4, "exit 0").set_delay(Duration::from_millis(300));
        machine.tasks.answer(late);
        let ended = machine
            .serve(false, SHORT, async || {
                machine.tasks.until(|asked| asked.versions.len() == 1).await;
                let sender = match signal {
                    "drain" => &machine.drain,
                    _ => &machine.shutdown,
                };
                sender.send_replace(true);
            })
            .await;
        assert_eq!(ended, exit(SUCCESS, drained, false), "{signal}");
        machine
            .tasks
            .with(|asked| assert_eq!(asked.results, [result]));
        assert_eq!(machine.tasks.asked(), 1);
    }
}

#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_shutdown_stops_the_job_and_a_retirement_waits_for_it() {
    let machine = Machine::connected(0).await;
    let started = machine.root.path().join("started");
    let script = format!("touch '{}' && exec sleep 60", started.display());
    machine.tasks.answer(task(4, &script));
    let ended = machine
        .serve(false, SHORT, async || {
            while !started.exists() {
                tokio::time::sleep(SHORT).await;
            }
            assert!(machine.is_busy());
            machine.retire.send_replace(true);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(machine.is_busy());
            machine.shutdown.send_replace(true);
        })
        .await;
    assert_eq!(ended, exit(SUCCESS, false, false));
    let results = machine.tasks.with(|asked| asked.results.clone());
    assert_eq!(results, ["RESULT_CANCELLED"]);
}

#[tokio::test(flavor = "current_thread")]
async fn no_task_is_asked_for_while_no_job_may_run() {
    let machine = Machine::connected(1).await;
    let gate = Rc::clone(&machine.host.jobs.get().gate);
    let other = gate.take().unwrap();
    machine.tasks.answer(task(4, "exit 0"));
    machine
        .serve(false, SHORT, async || {
            machine.until(Link::Waiting).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(machine.tasks.asked(), 0);
            drop(other);
            machine.tasks.until(|asked| asked.results.len() == 1).await;
            machine.until(Link::Connected).await;
            machine.shutdown.send_replace(true);
        })
        .await;
    assert!(gate.take().is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_question_is_asked_again_and_told_once() {
    let machine = Machine::connected(0).await;
    let refused = json!({ "code": "invalid_argument", "message": "no" });
    machine.tasks.answer(ResponseTemplate::new(502));
    machine.tasks.answer(json_answer(400, &refused));
    // A task without a number cannot be reported.
    machine
        .tasks
        .answer(json_answer(200, &json!({ "task": {} })));
    machine.tasks.answer(task(4, "exit 0"));
    machine
        .serve(false, SHORT, async || {
            machine.tasks.until(|asked| asked.results.len() == 1).await;
            machine.shutdown.send_replace(true);
        })
        .await;
    let lines = machine.lines.0.borrow().join("\n");
    assert_eq!(
        lines.matches("The server was not asked").count(),
        1,
        "{lines}"
    );
    assert!(machine.has_line("Runner reconnected."));
}

/// The keys of the first questions to a server of the kind `server_type`,
/// which answers them with `answers`.
async fn keys_of(server_type: ServerType, answers: Vec<ResponseTemplate>) -> Vec<Option<String>> {
    let count = answers.len() + 1;
    let machine = Machine::connected(0).await;
    machine.tasks.with(|asked| asked.answers.extend(answers));
    let registration = GiteaRegistration {
        server_url: machine.tls.url("").trim_end_matches('/').to_owned(),
        server_type,
        ephemeral: false,
        ..gitea_registration()
    };
    let clients = Clients {
        own: machine.tls.trusting_client(),
        common: machine.tls.trusting_client(),
    };
    let work = async || {
        machine.tasks.until(|asked| asked.keys.len() >= count).await;
        machine.shutdown.send_replace(true);
    };
    machine
        .serve_as(registration, clients, Duration::ZERO, work)
        .await;
    machine.tasks.with(|asked| asked.keys[..count].to_vec())
}

/// A Forgejo server gives the task of a lost answer again when the question
/// has the same key.
#[tokio::test(flavor = "current_thread")]
async fn only_a_question_without_an_answer_is_asked_again_with_its_key() {
    let broken = json_answer(200, &json!({ "task": { "id": "4" }, "tasksVersion": "2" }));
    let answers = vec![ResponseTemplate::new(502), no_task(2), broken];
    let keys = keys_of(ServerType::Forgejo, answers.clone()).await;
    let keys: Vec<String> = keys.into_iter().map(Option::unwrap).collect();
    assert_eq!(keys[0].len(), 36, "{keys:?}");
    assert_eq!(keys[0], keys[1]);
    assert_ne!(keys[1], keys[2]);
    // The same key would bring the task that cannot be read again.
    assert_ne!(keys[2], keys[3]);
    let none = keys_of(ServerType::Gitea, answers).await;
    assert_eq!(none, [None, None, None, None]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_registration_that_the_server_forgot_ends_with_its_question() {
    let unauthenticated = json!({ "code": "unauthenticated", "message": "no" });
    for answer in [unknown(), json_answer(401, &unauthenticated)] {
        let machine = Machine::connected(0).await;
        machine.tasks.answer(answer);
        let ended = machine.serve(false, SHORT, async || {}).await;
        assert_eq!(ended, exit(TERMINATED_ERROR, false, false));
        assert_eq!(machine.tasks.asked(), 1);
        assert!(machine.dir().join(".gitea").exists());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_one_time_registration_takes_one_task_and_goes() {
    let machine = Machine::connected(0).await;
    machine.tasks.answer(no_task(1));
    machine.tasks.answer(task(4, "exit 3"));
    let ended = machine.serve(true, SHORT, async || {}).await;
    let spent = Exit {
        spent: true,
        ..Exit::with(SUCCESS)
    };
    assert_eq!(ended, spent);
    assert_eq!(machine.tasks.asked(), 2);
    assert!(!machine.dir().exists());
}

/// 2, 4, then 5 seconds, each up to a fifth longer or shorter.
#[test]
fn the_questions_come_less_often_while_no_task_comes() {
    let mut questions = Questions::default();
    let assert_near = |questions: &Questions, seconds: f64| {
        for _ in 0..50 {
            let wait = questions.wait().as_secs_f64();
            assert!((seconds * 0.8..seconds * 1.2).contains(&wait), "{wait}");
        }
    };
    for seconds in [2.0, 4.0, 5.0, 5.0] {
        questions.answered(1);
        assert_near(&questions, seconds);
    }
    questions.empty = u32::MAX;
    questions.answered(1);
    assert_near(&questions, 5.0);
    let mut questions = Questions {
        failed: 2,
        ..Questions::default()
    };
    assert_near(&questions, 4.0);
    questions.answered(7);
    questions.answered(6);
    assert_eq!((questions.failed, questions.version), (0, 7));
}
