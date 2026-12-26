use std::cell::RefCell;
use std::fs;

use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use tokio::sync::watch;
use wiremock::ResponseTemplate;

use super::*;
use crate::gitea_registration;
use crate::gitea_registration::tests::gitea_registration;
use crate::listener::tests::{TEST_LIMIT, json_answer, mount, requests};
use crate::serve::turned;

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

struct Machine {
    tls: TlsMock,
    root: tempfile::TempDir,
    lines: Lines,
    live: Rc<Live>,
    shutdown: watch::Sender<bool>,
    drain: watch::Sender<bool>,
    retire: watch::Sender<bool>,
}

impl Machine {
    async fn new() -> Self {
        let machine = Self {
            tls: TlsMock::start().await,
            root: tempfile::tempdir().unwrap(),
            lines: Lines::default(),
            live: Rc::default(),
            shutdown: watch::Sender::new(false),
            drain: watch::Sender::new(false),
            retire: watch::Sender::new(false),
        };
        fs::create_dir(machine.dir()).unwrap();
        machine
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
        self.live.registrations().first().map(|seen| seen.link)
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
        gitea_registration::save(&self.dir(), &registration).unwrap();
        let runner = GiteaRunner::new(
            self.tls.trusting_client(),
            registration,
            (NAME.to_owned(), self.dir()),
            Rc::clone(&self.live),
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
