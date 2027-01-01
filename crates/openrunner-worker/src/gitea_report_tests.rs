//! The log and the state arrive at a server that keeps the rules of the real
//! one: it takes the lines after those it has, and none after the end.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openrunner_protocol::github::Secret;
use openrunner_protocol::http;
use openrunner_protocol::job_message::JobBody;
use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::any;
use wiremock::{Mock, Request, Respond, ResponseTemplate};

use super::*;
use crate::mask::SecretMasker;
use crate::queue::Queues;
use crate::timeline::Timeline;

const JOB: &str = "0f6a2c1e-3b4d-4e5f-8a9b-0c1d2e3f4a5b";
const SETUP: &str = "7c8d9e0f-1a2b-4c3d-9e4f-5a6b7c8d9e0f";
const FIRST: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
const SKIPPED: &str = "2b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
const SECOND: &str = "3b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
const NEVER: &str = "4b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
const TIME: &str = "2026-12-07T18:16:53.6147636Z";

fn clock() -> SystemTime {
    UNIX_EPOCH + Duration::new(1_796_667_413, 614_763_600)
}

#[derive(Default)]
struct Server {
    log: Vec<Value>,
    sealed: bool,
    states: Vec<Value>,
    longest: usize,
    /// How many of the next calls get no answer of the service; the server
    /// has read those of `is_lost` before.
    outages: usize,
    is_lost: bool,
    /// The most lines that one call leaves there.
    takes: Option<usize>,
    result: Option<&'static str>,
    outputs: BTreeMap<String, Value>,
    /// How many calls leave their outputs away.
    forgets: usize,
    summaries: Vec<(String, String)>,
    /// The status of each of the next summaries; 200 after them.
    refusals: Vec<u16>,
}

impl Server {
    fn put_summary(&mut self, request: &Request) -> ResponseTemplate {
        let text = String::from_utf8(request.body.clone()).unwrap();
        self.summaries.push((request.url.path().to_owned(), text));
        let is_refused = !self.refusals.is_empty();
        let status = if is_refused {
            self.refusals.remove(0)
        } else {
            200
        };
        ResponseTemplate::new(status)
    }

    fn update_task(&mut self, body: &Value) -> ResponseTemplate {
        self.states.push(body["state"].clone());
        if self.forgets == 0 {
            let outputs = body["outputs"].as_object().unwrap().clone();
            self.outputs.extend(outputs);
        }
        self.forgets = self.forgets.saturating_sub(1);
        let result = self.result.unwrap_or("RESULT_UNSPECIFIED");
        let sent: Vec<&String> = self.outputs.keys().collect();
        ResponseTemplate::new(200)
            .set_body_json(json!({"state": {"result": result}, "sentOutputs": sent}))
    }

    fn update_log(&mut self, body: &Value) -> ResponseTemplate {
        let index: usize = body["index"].as_str().unwrap().parse().unwrap();
        let rows = body["rows"].as_array().unwrap();
        let has = self.log.len();
        let new = if index <= has && index + rows.len() > has {
            &rows[has - index..]
        } else {
            &[]
        };
        if self.sealed && !new.is_empty() {
            return ResponseTemplate::new(409)
                .set_body_json(json!({"code": "already_exists", "message": "archived"}));
        }
        let takes = self.takes.unwrap_or(new.len()).min(new.len());
        self.log.extend_from_slice(&new[..takes]);
        self.sealed |= body["noMore"] == true && index <= has;
        ResponseTemplate::new(200).set_body_json(json!({"ackIndex": self.log.len().to_string()}))
    }

    fn answer(&mut self, request: &Request) -> ResponseTemplate {
        let is_out = self.outages > 0;
        self.outages = self.outages.saturating_sub(1);
        let unavailable = ResponseTemplate::new(503);
        if is_out && !self.is_lost {
            return unavailable;
        }
        if request.method == "PUT" {
            return self.put_summary(request);
        }
        self.longest = self.longest.max(request.body.len());
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let answer = if request.url.path().ends_with("/UpdateLog") {
            self.update_log(&body)
        } else {
            self.update_task(&body)
        };
        if is_out { unavailable } else { answer }
    }
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Server>>);

impl Shared {
    fn with<T>(&self, change: impl FnOnce(&mut Server) -> T) -> T {
        change(&mut self.0.lock().unwrap())
    }

    fn contents(&self) -> Vec<String> {
        let content = |row: &Value| row["content"].as_str().unwrap().to_owned();
        self.with(|server| server.log.iter().map(content).collect())
    }

    fn last_state(&self) -> Value {
        self.with(|server| server.states.last().unwrap().clone())
    }
}

impl Respond for Shared {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.with(|server| server.answer(request))
    }
}

/// The place of the summaries of the job 9 in the run 7.
fn summary_place() -> Option<SummaryPlace> {
    let claims = URL_SAFE_NO_PAD.encode(r#"{"JobID":9}"#);
    let token = Secret::new(format!("fake.{claims}.fake"));
    SummaryPlace::of(Some("job-summary"), "7", &token)
}

struct Bench {
    _tls: TlsMock,
    dir: TempDir,
    server: Shared,
    queues: Queues<GiteaSender>,
    failures: Rc<RefCell<Vec<String>>>,
    ended: Rc<RefCell<Vec<TaskResult>>>,
}

impl Bench {
    async fn new() -> Self {
        let tls = TlsMock::start().await;
        let server = Shared::default();
        let answers = Mock::given(any()).respond_with(server.clone());
        answers.mount(tls.server()).await;
        let dir = TempDir::new().unwrap();
        let failures = Rc::new(RefCell::new(Vec::new()));
        let ended = Rc::new(RefCell::new(Vec::new()));
        let (failed, told) = (Rc::clone(&failures), Rc::clone(&ended));
        let sender = GiteaSender::new(GiteaTask {
            client: tls.trusting(http::client_builder()).build().unwrap(),
            gitea: Gitea::new(&tls.url("")).unwrap(),
            identity: Identity {
                uuid: "uuid".to_owned(),
                token: Secret::new("token".to_owned()),
            },
            id: 4,
            dir: dir.path().to_path_buf(),
            job_id: JOB.to_owned(),
            steps: [FIRST, SKIPPED, SECOND, NEVER].map(str::to_owned).to_vec(),
            summaries: summary_place(),
            keep_step_logs: false,
            pause: |_| Duration::ZERO,
            report: Box::new(move |error: &QueueError| {
                failed.borrow_mut().push(error.to_string());
            }),
            ended: Box::new(move |result| told.borrow_mut().push(result)),
        });
        Self {
            _tls: tls,
            dir,
            server,
            queues: Queues::new(sender),
            failures,
            ended,
        }
    }

    fn timeline(&self) -> Timeline<'_, GiteaSender> {
        let masker = SecretMasker::for_job(&JobBody::default(), &["hunter2-value"]);
        Timeline::new(&self.queues, masker.unwrap(), self.dir.path(), JOB, clock).unwrap()
    }

    fn sender(&self) -> &GiteaSender {
        self.queues.sender()
    }

    /// The end of the job: the queues are empty, then the last report.
    async fn finish(&self, result: TaskResult) -> Result<(), QueueError> {
        self.queues.drain().await;
        self.sender()
            .finish(result, &BTreeMap::new(), clock())
            .await
    }

    fn files(&self) -> usize {
        fs::read_dir(self.dir.path()).unwrap().count()
    }
}

/// One line for each number.
fn numbers(range: Range<usize>) -> Vec<String> {
    range.map(|number| format!("line {number}")).collect()
}

#[tokio::test(flavor = "current_thread")]
async fn no_line_is_lost_or_doubled_over_outages() {
    let bench = Bench::new().await;
    let mut timeline = bench.timeline();
    let mut step = timeline.step(FIRST, "First").unwrap();
    timeline.start(&mut step);
    let mut write = |range: Range<usize>| {
        for line in numbers(range) {
            timeline.output(&mut step, &line).unwrap();
        }
    };
    write(0..10);
    bench.sender().send_news().await.unwrap();
    assert_eq!(bench.server.contents(), numbers(0..10));

    // The call does not arrive.
    write(10..20);
    bench.server.with(|server| server.outages = 1);
    bench.sender().send_news().await.unwrap_err();
    // The call arrives, but its answer does not.
    bench.server.with(|server| {
        (server.outages, server.is_lost) = (1, true);
    });
    bench.sender().send_news().await.unwrap_err();
    write(20..30);
    bench.sender().send_news().await.unwrap();
    assert_eq!(bench.server.contents(), numbers(0..30));

    // The server keeps a part of the lines only.
    write(30..40);
    bench.server.with(|server| server.takes = Some(3));
    bench.sender().send_news().await.unwrap();
    assert_eq!(bench.server.contents(), numbers(0..33));
    timeline
        .complete(step, crate::queue::TaskResult::Succeeded)
        .unwrap();
    timeline.end().unwrap();
    bench.server.with(|server| server.takes = None);
    bench.server.with(|server| server.outages = 3);
    bench.finish(TaskResult::Success).await.unwrap();

    assert_eq!(bench.server.contents(), numbers(0..40));
    assert!(bench.server.with(|server| server.sealed));
    assert_eq!(bench.server.last_state()["result"], "RESULT_SUCCESS");
    assert_eq!(bench.files(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_long_log_goes_in_parts_that_the_server_takes() {
    let bench = Bench::new().await;
    let mut timeline = bench.timeline();
    let mut step = timeline.step(FIRST, "First").unwrap();
    timeline.start(&mut step);
    // More than one block file. Each quote takes two bytes in a request.
    let quotes = "\"".repeat(900);
    for number in 0..3_000 {
        let line = format!("{number} {quotes}");
        timeline.output(&mut step, &line).unwrap();
    }
    let long = format!("{}é tail", "x".repeat(MAX_ROW_BYTES - 1));
    timeline.output(&mut step, &long).unwrap();
    assert!(bench.dir.path().join(format!("{JOB}.2")).exists());

    bench.sender().send_news().await.unwrap();

    let lines = bench.server.contents();
    assert_eq!(lines.len(), 3_001);
    for (number, line) in lines[..3_000].iter().enumerate() {
        assert!(line.starts_with(&format!("{number} \"")), "{number}");
    }
    // The cut leaves no half of a letter.
    assert_eq!(lines[3_000], "x".repeat(MAX_ROW_BYTES - 1));
    let longest = bench.server.with(|server| server.longest);
    assert!(longest <= MAX_PART_BYTES, "{longest}");
    assert!(longest > MAX_PART_BYTES / 2, "{longest}");
    // The state after each part tells where its lines belong.
    assert!(bench.server.with(|server| server.states.len()) > 10);
    assert!(!bench.dir.path().join(format!("{JOB}.1")).exists());
}

/// The server finds "Complete job" after the lines before the first step and
/// the sum of the lengths of the steps.
#[tokio::test(flavor = "current_thread")]
async fn the_state_places_each_step_in_the_log() {
    use crate::queue::TaskResult as Done;

    let bench = Bench::new().await;
    let mut timeline = bench.timeline();
    timeline.set_debug(true);
    let mut setup = timeline.step(SETUP, "Set up job").unwrap();
    timeline.start(&mut setup);
    timeline.output(&mut setup, "one").unwrap();
    timeline.output(&mut setup, "two hunter2-value").unwrap();
    timeline.complete(setup, Done::Succeeded).unwrap();

    let mut first = timeline.step(FIRST, "First").unwrap();
    timeline.start(&mut first);
    timeline.output(&mut first, "three").unwrap();
    timeline.job_debug("four").unwrap();
    timeline.output(&mut first, "five\r\nsix").unwrap();
    timeline.complete(first, Done::Failed).unwrap();
    timeline.job_debug("seven").unwrap();

    let skipped = timeline.step(SKIPPED, "Skipped").unwrap();
    timeline.complete(skipped, Done::Skipped).unwrap();
    let mut second = timeline.step(SECOND, "Second").unwrap();
    timeline.start(&mut second);
    timeline.output(&mut second, "eight").unwrap();
    timeline.complete(second, Done::Succeeded).unwrap();
    timeline.end().unwrap();
    bench.finish(TaskResult::Failure).await.unwrap();

    let lines = [
        "one",
        "two ***",
        "three",
        "##[debug]four",
        "five",
        "six",
        "##[debug]seven",
        "eight",
    ];
    assert_eq!(bench.server.contents(), lines);
    let times = bench.server.with(|server| server.log.clone());
    assert!(times.iter().all(|row| row["time"] == TIME), "{times:?}");
    let state = bench.server.last_state();
    assert_eq!(state["id"], "4");
    assert_eq!(state["result"], "RESULT_FAILURE");
    assert_eq!(state["startedAt"], TIME);
    let steps = state["steps"].as_array().unwrap();
    let field = |name: &str| -> Vec<&str> {
        steps
            .iter()
            .map(|step| step[name].as_str().unwrap())
            .collect()
    };
    assert_eq!(field("id"), ["0", "1", "2", "3"]);
    assert_eq!(field("logLength"), ["5", "0", "1", "0"]);
    assert_eq!(field("logIndex"), ["2", "7", "7", "0"]);
    let results = ["FAILURE", "SKIPPED", "SUCCESS", "CANCELLED"];
    assert_eq!(
        field("result"),
        results.map(|name| format!("RESULT_{name}"))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_running_task_tells_no_result_and_hears_its_end_once() {
    let bench = Bench::new().await;
    let mut timeline = bench.timeline();
    let mut step = timeline.step(FIRST, "First").unwrap();
    timeline.start(&mut step);
    bench.sender().send_news().await.unwrap();
    let state = bench.server.last_state();
    assert_eq!(state["result"], "RESULT_UNSPECIFIED");
    assert_eq!(state["steps"][0]["startedAt"], TIME);
    assert!(bench.ended.borrow().is_empty());

    bench
        .server
        .with(|server| server.result = Some("RESULT_CANCELLED"));
    for line in ["one", "two"] {
        timeline.output(&mut step, line).unwrap();
        bench.sender().send_news().await.unwrap();
    }
    assert_eq!(*bench.ended.borrow(), [TaskResult::Cancelled]);
    timeline
        .complete(step, crate::queue::TaskResult::Canceled)
        .unwrap();
    timeline.end().unwrap();
    // The job itself failed after the server had ended it.
    bench.finish(TaskResult::Failure).await.unwrap();
    assert_eq!(bench.server.last_state()["result"], "RESULT_CANCELLED");
}

/// A server that ends a task for its time archives the log, so every later
/// line is refused. Only the answer to a state tells the end.
#[tokio::test(flavor = "current_thread")]
async fn a_task_whose_log_is_refused_still_tells_its_state_and_hears_its_end() {
    let bench = Bench::new().await;
    let mut timeline = bench.timeline();
    let mut step = timeline.step(FIRST, "First").unwrap();
    timeline.start(&mut step);
    bench.sender().send_news().await.unwrap();
    bench.server.with(|server| server.sealed = true);

    // The server takes no line, but it has to know that the task is alive.
    timeline.output(&mut step, "one").unwrap();
    let states = bench.server.with(|server| server.states.len());
    let error = bench.sender().send_news().await.unwrap_err();
    assert!(error.to_string().contains("archived"), "{error}");
    assert_eq!(bench.server.with(|server| server.states.len()), states + 1);
    assert!(bench.ended.borrow().is_empty());

    bench
        .server
        .with(|server| server.result = Some("RESULT_FAILURE"));
    timeline.output(&mut step, "two").unwrap();
    bench.sender().send_news().await.unwrap_err();
    assert_eq!(*bench.ended.borrow(), [TaskResult::Failure]);
    assert_eq!(bench.server.contents(), [] as [String; 0]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_that_lost_the_log_gets_no_gap() {
    let bench = Bench::new().await;
    let mut timeline = bench.timeline();
    let mut step = timeline.step(FIRST, "First").unwrap();
    timeline.start(&mut step);
    timeline.output(&mut step, "one").unwrap();
    bench.sender().send_news().await.unwrap();
    bench.server.with(|server| server.log.clear());
    timeline.output(&mut step, "two").unwrap();

    let error = bench.finish(TaskResult::Success).await.unwrap_err();

    assert!(matches!(error, QueueError::LogRefused), "{error}");
    assert_eq!(bench.server.contents(), [] as [String; 0]);
    assert!(!bench.server.with(|server| server.sealed));
    // The result still arrives.
    assert_eq!(bench.server.last_state()["result"], "RESULT_SUCCESS");
}

#[tokio::test(flavor = "current_thread")]
async fn an_outage_is_reported_once() {
    let bench = Bench::new().await;
    let sender = bench.sender();
    for (outages, reports) in [(1, 1), (1, 1), (0, 1), (1, 2)] {
        bench.server.with(|server| server.outages = outages);
        sender.progress.borrow_mut().changed = true;
        let sent = sender.send_news().await;
        sender.note(sent);
        assert_eq!(bench.failures.borrow().len(), reports);
    }
    let failures = bench.failures.borrow();
    assert!(failures[0].contains("503"), "{failures:?}");
    assert!(failures[0].ends_with("it is tried again"), "{failures:?}");
}

/// How long [`GiteaSender::wait`] waits.
async fn waited(sender: &GiteaSender) -> Duration {
    let start = Instant::now();
    sender.wait().await;
    let time = start.elapsed();
    sender.progress.borrow_mut().waiting_since = None;
    sender.progress.borrow_mut().reported_at = Instant::now();
    time
}

#[tokio::test(flavor = "current_thread")]
async fn each_kind_of_news_has_its_own_wait() {
    let bench = Bench::new().await;
    let sender = bench.sender();
    let mut timeline = bench.timeline();
    let mut step = timeline.step(FIRST, "First").unwrap();
    tokio::time::pause();
    sender.progress.borrow_mut().reported_at = Instant::now();
    let near = |time: Duration, expected: Duration| {
        assert!(time >= expected, "{time:?}");
        assert!(time < expected + Duration::from_millis(50), "{time:?}");
    };

    // Nothing happens.
    near(waited(sender).await, Duration::from_secs(5));
    timeline.output(&mut step, "one").unwrap();
    near(waited(sender).await, Duration::from_secs(3));
    // A step starts.
    timeline.start(&mut step);
    near(waited(sender).await, Duration::ZERO);
    for line in numbers(0..99) {
        timeline.output(&mut step, &line).unwrap();
    }
    near(waited(sender).await, Duration::ZERO);
    // The server does not answer.
    sender.failing.set(true);
    timeline.output(&mut step, "more").unwrap();
    near(waited(sender).await, Duration::from_secs(5));
}

#[tokio::test(flavor = "current_thread")]
async fn the_outputs_are_sent_until_the_server_has_them() {
    let bench = Bench::new().await;
    bench.timeline().end().unwrap();
    bench.server.with(|server| server.forgets = 2);
    let outputs = BTreeMap::from([("word".to_owned(), "hello".to_owned())]);
    let now = clock();
    let ended = bench.sender().finish(TaskResult::Success, &outputs, now);
    ended.await.unwrap();
    assert_eq!(bench.server.with(|server| server.states.len()), 3);
    let taken = bench.server.with(|server| server.outputs.clone());
    assert_eq!(taken, BTreeMap::from([("word".to_owned(), json!("hello"))]));

    let bench = Bench::new().await;
    bench.server.with(|server| server.forgets = usize::MAX);
    let ended = bench.sender().finish(TaskResult::Success, &outputs, now);
    let error = ended.await.unwrap_err();
    assert!(error.to_string().contains("word"), "{error}");
}

impl Bench {
    /// Uploads `text` as a summary of a part of `step`.
    async fn summarize(&self, step: &str, text: &str) -> Result<(), QueueError> {
        let path = self.dir.path().join("summary");
        fs::write(&path, text).unwrap();
        let upload = Upload {
            record_id: SETUP.to_owned(),
            shown_in: SETUP.to_owned(),
            step: step.to_owned(),
            kind: UploadKind::Summary,
            block: crate::log::Block {
                path: path.clone(),
                first: true,
                last: true,
                total_lines: 0,
            },
        };
        let sent = self.sender().upload(&upload).await;
        assert!(!path.exists());
        sent
    }

    fn summaries(&self) -> Vec<(String, String)> {
        self.server
            .with(|server| std::mem::take(&mut server.summaries))
    }
}

fn summary(step: usize, text: &str) -> (String, String) {
    let place = "/api/actions_pipeline/_apis/pipelines/workflows/7/jobs/9/steps";
    (format!("{place}/{step}/summary"), text.to_owned())
}

/// The server replaces the text of a step by the next one.
#[tokio::test(flavor = "current_thread")]
async fn a_step_has_one_summary_of_all_its_parts() {
    let bench = Bench::new().await;
    for (step, text) in [(FIRST, "a\n"), (SECOND, "b\n"), (FIRST, "c\n")] {
        bench.summarize(step, text).await.unwrap();
    }
    // No step of the workflow.
    bench.summarize(SETUP, "d\n").await.unwrap();
    let expected = [summary(0, "a\n"), summary(2, "b\n"), summary(0, "a\n\nc\n")];
    assert_eq!(bench.summaries(), expected);
    bench.finish(TaskResult::Success).await.unwrap();
    assert_eq!(bench.files(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_summary_is_sent_once_more_only_when_that_can_help() {
    let bench = Bench::new().await;
    for (refusals, calls, is_sent) in [
        (vec![503], 2, true),
        (vec![503, 429, 200], 2, false),
        (vec![400], 1, false),
    ] {
        bench.server.with(|server| server.refusals = refusals);
        let sent = bench.summarize(FIRST, "a").await;
        assert_eq!(sent.is_ok(), is_sent, "{sent:?}");
        assert_eq!(bench.summaries().len(), calls);
        bench.server.with(|server| server.refusals.clear());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_long_summary_is_cut_with_a_note() {
    let bench = Bench::new().await;
    let limit = usize::try_from(SUMMARY_SIZE_LIMIT).unwrap();
    bench.summarize(FIRST, &"x".repeat(limit)).await.unwrap();
    assert_eq!(bench.summaries(), [summary(0, &"x".repeat(limit))]);
    // Two bytes for each letter, so the cut is inside one.
    let long = format!("x{}", "\u{e9}".repeat(limit / 2));
    bench.summarize(SECOND, &long).await.unwrap();
    let (_, text) = bench.summaries().remove(0);
    assert!(text.len() <= limit, "{}", text.len());
    assert!(text.len() > limit - 200, "{}", text.len());
    assert!(text.ends_with(CUT_NOTE));
    assert!(!text.contains('\u{fffd}'));
}
