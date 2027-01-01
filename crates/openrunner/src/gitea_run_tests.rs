//! Whole jobs against a server that keeps what they report. The steps run on
//! this machine with its own shell.

use std::fs;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use openrunner_protocol::job_message::ContextData;
use openrunner_testkit::TlsMock;
use serde_json::{Map, Value, json};
use tempfile::TempDir;
use wiremock::matchers::any;
use wiremock::{Mock, Request, Respond, ResponseTemplate};

use super::*;
use crate::config::ExecutionPolicy;
use crate::history::{History, Limits};
use crate::listener::tests::{Lines, TEST_LIMIT, bearer};
use crate::setup::JobSettings;
use crate::setup::tests::{entries, settings};
use crate::test_files::host_env;
#[cfg(unix)]
use crate::test_files::install_node;

const NAME: &str = "web";
const SECRET: &str = "fake-secret-value";
const ID_TOKEN: &str = "fake-id-token";
/// A label that the execution mode of the tests does not allow.
const IN_CONTAINER: &str = "ubuntu:docker://image";
#[cfg(unix)]
const SUMMARIES: &str = "/api/actions_pipeline/_apis/pipelines/workflows/7/jobs/9/steps";

#[derive(Default)]
struct Reported {
    log: Vec<String>,
    is_sealed: bool,
    states: Vec<Value>,
    outputs: Map<String, Value>,
    /// The path, the token and the text of each summary.
    summaries: Vec<(String, String, String)>,
    /// The calls that bring summaries, and the status that they get.
    summary_calls: Vec<Value>,
    summary_status: Option<u16>,
    /// The result that the server gives the task by itself.
    result: Option<&'static str>,
}

impl Reported {
    fn update_log(&mut self, body: &Value) -> Value {
        assert!(!self.is_sealed);
        let index: usize = body["index"].as_str().unwrap().parse().unwrap();
        assert_eq!(index, self.log.len());
        let rows = body["rows"].as_array().unwrap().iter();
        self.log
            .extend(rows.map(|row| row["content"].as_str().unwrap().to_owned()));
        self.is_sealed = body["noMore"] == true;
        json!({ "ackIndex": self.log.len().to_string() })
    }

    fn update_task(&mut self, body: &Value) -> Value {
        self.states.push(body["state"].clone());
        self.outputs
            .extend(body["outputs"].as_object().unwrap().clone());
        let result = self.result.unwrap_or("RESULT_UNSPECIFIED");
        let sent: Vec<&String> = self.outputs.keys().collect();
        json!({ "state": { "result": result }, "sentOutputs": sent })
    }
}

#[derive(Clone, Default)]
struct Server(Arc<Mutex<Reported>>);

impl Server {
    fn with<T>(&self, read: impl FnOnce(&mut Reported) -> T) -> T {
        read(&mut self.0.lock().unwrap())
    }

    fn has(&self, line: &str) -> bool {
        self.with(|reported| reported.log.iter().any(|text| text.contains(line)))
    }

    /// The results of the task and of its steps in the last state.
    fn results(&self) -> (String, Vec<String>) {
        let name = |state: &Value| {
            let result = state["result"].as_str().unwrap();
            result.trim_start_matches("RESULT_").to_owned()
        };
        self.with(|reported| {
            let state = reported.states.last().unwrap();
            let steps = state["steps"].as_array().unwrap();
            (name(state), steps.iter().map(name).collect())
        })
    }
}

impl Respond for Server {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request.url.path().to_owned();
        self.with(|reported| {
            if request.method == "PUT" {
                let text = String::from_utf8(request.body.clone()).unwrap();
                reported.summaries.push((path, bearer(request), text));
                return ResponseTemplate::new(200);
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            if path.ends_with("/UpdateStepSummary") {
                reported.summary_calls.push(body);
                let status = reported.summary_status.unwrap_or(200);
                return ResponseTemplate::new(status).set_body_json(json!({}));
            }
            let answer = if path.ends_with("/UpdateLog") {
                reported.update_log(&body)
            } else {
                reported.update_task(&body)
            };
            ResponseTemplate::new(200).set_body_json(answer)
        })
    }
}

/// The token for the services of the job with the number 9.
fn service_token() -> String {
    let claims = BASE64_URL_SAFE_NO_PAD.encode(r#"{"JobID":9}"#);
    format!("fake.{claims}.fake")
}

struct Bench {
    tls: TlsMock,
    root: TempDir,
    server: Server,
    lines: Lines,
    settings: JobSettings,
    label: &'static str,
    server_type: ServerType,
    canceller: Canceller,
}

impl Bench {
    async fn new() -> Self {
        let tls = TlsMock::start().await;
        let server = Server::default();
        let answers = Mock::given(any()).respond_with(server.clone());
        answers.mount(tls.server()).await;
        let root = TempDir::new().unwrap();
        let mut settings = settings(root.path());
        settings.env = host_env();
        settings.execution_mode = ExecutionPolicy::Host;
        Self {
            tls,
            root,
            server,
            lines: Lines::default(),
            canceller: Canceller::new(settings.cancel_timeout),
            settings,
            label: "ubuntu:host",
            server_type: ServerType::Gitea,
        }
    }

    /// Runs the workflow with the one job of `lines`.
    async fn run(&self, lines: &str) {
        let lines = lines.replace('\n', "\n    ");
        let workflow =
            format!("name: Build\non: push\njobs:\n  build:\n    runs-on: ubuntu\n    {lines}\n");
        self.run_workflow(workflow).await;
    }

    async fn run_workflow(&self, workflow: String) {
        let context = json!({
            "event_name": "push",
            "job": "build",
            "repository": "example-user/example-repo",
            "run_id": "7",
            "server_url": "https://elsewhere.example.com",
            "token": "fake-context-token",
            "gitea_runtime_token": service_token(),
            "actions_id_token_request_url": self.tls.url("/id-token"),
            "actions_id_token_request_token": ID_TOKEN,
        });
        let address = self.tls.url("").trim_end_matches('/').to_owned();
        let given = GivenTask {
            gitea: Gitea::new(&address).unwrap(),
            server_type: self.server_type,
            server_url: address,
            identity: Identity {
                uuid: "uuid".to_owned(),
                token: Secret::new("fake-token".to_owned()),
            },
            labels: vec![self.label.to_owned()],
            capabilities: Some("other, job-summary".to_owned()),
            task: Task {
                id: 4,
                workflow,
                context: context.as_object().unwrap().clone(),
                secrets: BTreeMap::from([("KEY".to_owned(), Secret::new(SECRET.to_owned()))]),
                needs: BTreeMap::new(),
                vars: BTreeMap::new(),
            },
        };
        let inputs = JobInputs {
            output: self.lines.clone(),
            client: self.tls.trusting_client(),
            settings: Rc::new(self.settings.clone()),
            version: "1.0.0".to_owned(),
            agent_name: "machine".to_owned(),
            os: "Linux".to_owned(),
            architecture: "ARM64".to_owned(),
            work_name: NAME.to_owned(),
            label: Ok("label".to_owned()),
            canceller: self.canceller.clone(),
        };
        let job = run(inputs, &given, self.canceller.subscribe());
        let ended = tokio::time::timeout(TEST_LIMIT, job).await;
        ended.expect("the job did not end").unwrap();
    }

    /// Waits until a step wrote the file `name` beside the workspaces.
    #[cfg(unix)]
    async fn until_there(&self, name: &str) {
        while !self.root.path().join(name).exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn assert_ended(&self, result: &str, steps: &[&str]) {
        let (task, of_steps) = self.server.results();
        let log = self.server.with(|reported| reported.log.clone());
        assert_eq!(task, result, "{log:?}");
        assert_eq!(of_steps, steps, "{log:?}");
        assert!(self.server.with(|reported| reported.is_sealed));
        let left = entries(&self.settings.pages).unwrap_or_default();
        assert_eq!(left, [] as [std::path::PathBuf; 0]);
    }
}

#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_job_reports_its_log_its_steps_and_its_outputs() {
    let bench = Bench::new().await;
    let long = "n".repeat(256);
    let job = format!(
        "outputs:
  word: ${{{{ steps.set.outputs.word }}}}
  hidden: ${{{{ steps.set.outputs.hidden }}}}
  large: ${{{{ steps.set.outputs.large }}}}
  {long}: name
steps:
  - id: set
    env: {{KEY: '${{{{ secrets.KEY }}}}'}}
    run: |
      echo \"word=hello\" >> $GITHUB_OUTPUT
      echo \"hidden=$KEY\" >> $GITHUB_OUTPUT
      printf 'large=' >> $GITHUB_OUTPUT
      head -c 1048577 /dev/zero | tr '\\0' x >> $GITHUB_OUTPUT
      echo \"the key is $KEY and $GITEA_ACTIONS_CAPABILITIES\"
  - if: false
    run: echo never"
    );
    bench.run(&job).await;

    bench.assert_ended("SUCCESS", &["SUCCESS", "SKIPPED"]);
    assert!(bench.server.has("the key is *** and other, job-summary"));
    assert!(!bench.server.has(SECRET));
    let outputs = bench.server.with(|reported| reported.outputs.clone());
    assert_eq!(Value::Object(outputs), json!({"word": "hello"}));
    assert!(bench.server.has("its value is longer than 1048576 bytes"));
    assert!(bench.server.has("its name is longer than 255 bytes"));
    assert_eq!(bench.lines.count("error: "), 0);
    let ends = bench.lines.results("build");
    assert_eq!(ends, [None, Some("Succeeded".to_owned())]);
}

/// A Forgejo server shows a step that may fail as failed, and its shell sees a
/// failure at the start of a pipe.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_forgejo_server_hears_the_failure_of_a_step_that_may_fail() {
    let of_pipe = "steps:\n  - continue-on-error: true\n    run: false | true\n  - run: echo after";
    let refused = "steps:\n  - continue-on-error: true\n    run: exit 3\n  - run: echo after";
    for (server_type, pipe, exit) in [
        (ServerType::Gitea, "SUCCESS", "SUCCESS"),
        (ServerType::Forgejo, "FAILURE", "FAILURE"),
    ] {
        for (lines, first) in [(of_pipe, pipe), (refused, exit)] {
            let mut bench = Bench::new().await;
            bench.server_type = server_type;
            bench.run(lines).await;
            bench.assert_ended("SUCCESS", &[first, "SUCCESS"]);
            assert!(bench.server.has("after"), "{server_type}");
        }
    }
}

/// The server decides what `continue-on-error` of a job means for the run.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_job_that_may_fail_still_reports_its_failure() {
    let bench = Bench::new().await;
    bench
        .run("continue-on-error: true\nsteps:\n  - run: exit 3\n  - run: echo no\n  - if: always()\n    run: echo last")
        .await;
    bench.assert_ended("FAILURE", &["FAILURE", "SKIPPED", "SUCCESS"]);
    assert!(bench.server.has("last"));
}

#[tokio::test(flavor = "current_thread")]
async fn the_condition_of_a_job_reads_the_jobs_that_it_needs() {
    use TaskResult::{Cancelled, Failure, Skipped, Success};
    let run = "steps:\n  - run: echo ran";
    for (condition, needs, is_wanted) in [
        ("", vec![Success, Success], true),
        ("", vec![Success, Failure], false),
        ("", vec![Skipped], false),
        ("", vec![Cancelled], false),
        ("if: failure()\n", vec![Failure, Skipped], true),
        ("if: failure()\n", vec![Skipped], false),
        ("if: cancelled()\n", vec![Cancelled], false),
        ("if: always()\n", vec![Failure], true),
        ("if: github.event_name == 'pull_request'\n", vec![], false),
    ] {
        let need = |(number, result)| {
            let outputs = BTreeMap::new();
            (format!("job{number}"), Need { outputs, result })
        };
        let needs = needs.into_iter().enumerate().map(need).collect();
        let lines = format!("{condition}{run}").replace('\n', "\n    ");
        let yaml = format!("on: push\njobs:\n  a:\n    {lines}\n");
        let job = crate::gitea_job::translate(&yaml, "https://gitea.example.com").unwrap();
        let event = Some(ContextData::String("push".to_owned()));
        let github = [("event_name".to_owned(), event)].into_iter().collect();
        let github = ContextData::Dictionary(github);
        let contexts = Contexts::new([("github", Some(&github))].into_iter());
        let checked = check(&job, &needs, &contexts, Duration::from_secs(60)).await;
        let conclusion = checked.err().map(|refusal| refusal.conclusion);
        let expected = (!is_wanted).then_some(Conclusion::Skipped);
        assert_eq!(conclusion, expected, "{condition:?} {needs:?}");
    }
}

/// Each job ends at the server although none of its steps ran.
#[tokio::test(flavor = "current_thread")]
async fn a_job_that_cannot_start_reports_why() {
    let steps = "steps:\n  - run: echo ran";
    let on_host = "ubuntu:host";
    for (label, lines, result, reason) in [
        (on_host, "if: false\n", "SKIPPED", "Skipping job 'build'"),
        (
            on_host,
            "if: fromJSON('{')\n",
            "SKIPPED",
            "evaluating 'if' for job 'build'",
        ),
        (
            on_host,
            "timeout-minutes: ${{ github.event_name }}\n",
            "FAILURE",
            "evaluating 'timeout-minutes' for job 'build'",
        ),
        (
            IN_CONTAINER,
            "",
            "FAILURE",
            "execution_mode of this registration is 'host'",
        ),
        (
            on_host,
            "strategy: {matrix: {n: [1, 2]}}\n",
            "FAILURE",
            "the matrix of the job is not one combination",
        ),
    ] {
        // A matrix that cannot be read leaves no steps to report.
        let of_steps: &[&str] = match result {
            "SKIPPED" => &["SKIPPED"],
            _ if lines.starts_with("strategy") => &[],
            _ => &["CANCELLED"],
        };
        let mut bench = Bench::new().await;
        bench.label = label;
        bench.run(&format!("{lines}{steps}")).await;
        bench.assert_ended(result, of_steps);
        let log = bench.server.with(|reported| reported.log.clone());
        // The page of a job without a line in its log cannot be opened.
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log.iter().all(|line| line.contains(reason)), "{log:?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_workflow_that_cannot_be_read_fails_the_task_without_its_secrets() {
    let bench = Bench::new().await;
    let workflow = format!("jobs: {{build: {{steps: [], {SECRET}: 1, {SECRET}: 2}}}}");
    bench.run_workflow(workflow).await;
    bench.assert_ended("FAILURE", &[]);
    assert!(bench.server.has("the workflow cannot be read"));
    assert!(!bench.server.has(SECRET));
}

#[tokio::test(flavor = "current_thread")]
async fn a_job_without_a_place_for_its_log_still_reports_a_result() {
    let mut bench = Bench::new().await;
    bench.settings.pages = bench.root.path().join("file");
    fs::write(&bench.settings.pages, "").unwrap();
    bench.run("steps:\n  - run: echo ran").await;
    assert_eq!(bench.server.results().0, "FAILURE");
    assert!(bench.lines.has("the log directory could not be created"));
}

/// A step that runs until something stops it, then one that runs always.
#[cfg(unix)]
const STOPPED: &str = "steps:
  - run: |
      touch \"$PLACE/started\"
      exec sleep 60
  - run: echo skipped
  - if: always()
    run: echo afterwards";

#[cfg(unix)]
impl Bench {
    async fn stoppable() -> Self {
        let mut bench = Self::new().await;
        let place = bench.root.path().display().to_string();
        bench.settings.env.push(("PLACE".to_owned(), place));
        bench
    }

    fn assert_cancelled(&self) {
        self.assert_ended("CANCELLED", &["CANCELLED", "SKIPPED", "SUCCESS"]);
        assert!(self.server.has("afterwards"));
        let ends = self.lines.results("build");
        assert_eq!(ends, [None, Some("Canceled".to_owned())]);
    }
}

#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_job_whose_time_is_over_is_cancelled() {
    let mut bench = Bench::stoppable().await;
    bench.settings.step_timeout_unit = Duration::from_millis(400);
    bench.run(&format!("timeout-minutes: 2\n{STOPPED}")).await;
    bench.assert_cancelled();
    let line = "##[error]The job has exceeded the maximum execution time of 2 minutes.";
    assert!(bench.server.has(line));
}

#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_task_that_the_server_ends_is_cancelled_here() {
    let bench = Bench::stoppable().await;
    let end = async {
        bench.until_there("started").await;
        let result = Some("RESULT_CANCELLED");
        bench.server.with(|reported| reported.result = result);
    };
    tokio::join!(bench.run(STOPPED), end);
    bench.assert_cancelled();
}

/// The time limit of the server fails a task.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn the_result_that_the_server_gave_a_task_stays() {
    let bench = Bench::stoppable().await;
    bench
        .server
        .with(|reported| reported.result = Some("RESULT_FAILURE"));
    bench.run(STOPPED).await;
    assert_eq!(bench.server.results().0, "FAILURE");
    let ends = bench.lines.results("build");
    assert_eq!(ends, [None, Some("Failed".to_owned())]);
}

#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn the_end_of_the_process_cancels_the_job_and_reports_it() {
    let bench = Bench::stoppable().await;
    let end = async {
        bench.until_there("started").await;
        bench.canceller.tell(Stop::Shutdown);
    };
    tokio::join!(bench.run(STOPPED), end);
    bench.assert_cancelled();
    assert!(bench.server.has(SHUTDOWN_SIGNAL));
}

/// The steps after a shutdown have less time than those after a cancellation.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_shutdown_cuts_off_the_steps_that_take_too_long() {
    let mut bench = Bench::stoppable().await;
    bench.settings.cancel_timeout = |limit| {
        if limit == SHUTDOWN_LIMIT {
            Duration::from_millis(300)
        } else {
            limit
        }
    };
    let end = async {
        bench.until_there("started").await;
        bench.canceller.tell(Stop::Shutdown);
    };
    let job = STOPPED.replace("echo afterwards", "exec sleep 60");
    tokio::join!(bench.run(&job), end);
    assert_eq!(bench.server.results().0, "CANCELLED");
}

/// The job keeps the cancellation as its stop, but not the time of it.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_shutdown_shortens_the_time_of_a_cancelled_job() {
    let mut bench = Bench::stoppable().await;
    bench.settings.cancel_timeout = |limit| {
        if limit == SHUTDOWN_LIMIT {
            Duration::from_millis(300)
        } else {
            limit
        }
    };
    bench.canceller = Canceller::new(bench.settings.cancel_timeout);
    let end = async {
        bench.until_there("started").await;
        bench.canceller.cancel(CANCEL_LIMIT);
        bench.canceller.shorten(SHUTDOWN_LIMIT).await;
    };
    let job = STOPPED.replace("echo afterwards", "exec sleep 60");
    tokio::join!(bench.run(&job), end);
    assert_eq!(bench.server.results().0, "CANCELLED");
}

/// The server of the job keeps no caches, so only a setting turns the local
/// ones off.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_job_uses_the_local_cache_server_until_it_ends() {
    use crate::cache_server::CacheServer;
    use crate::cache_server::tests::users;

    let run = async {
        for (is_on, is_used) in [(None, true), (Some(true), true), (Some(false), false)] {
            let mut bench = Bench::new().await;
            // No docker on this path, so the server listens on loopback.
            let programs = bench.root.path().join("programs");
            fs::create_dir(&programs).unwrap();
            for name in ["bash", "sleep"] {
                std::os::unix::fs::symlink(format!("/bin/{name}"), programs.join(name)).unwrap();
            }
            bench.settings.env = vec![("PATH".to_owned(), programs.display().to_string())];
            let server = CacheServer::new(bench.root.path().join("caches"), 1000);
            bench.settings.cache_server.server = Some(server.clone());
            bench.settings.cache_server.is_on = is_on;
            let started = bench.root.path().join("started");
            let job = format!(
                "cache-mode: read\nsteps:\n  - run: echo > '{}' && sleep 1",
                started.display()
            );
            let during = async {
                bench.until_there("started").await;
                assert_eq!(users(&server), usize::from(is_used), "{is_on:?}");
            };
            tokio::join!(bench.run(&job), during);
            bench.assert_ended("SUCCESS", &["SUCCESS"]);
            assert_eq!(bench.server.has("Cache mode: read"), is_used);
            assert_eq!(users(&server), 0);
        }
    };
    tokio::task::LocalSet::new().run_until(run).await;
}

/// Each of them opens a service of the server for whoever reads it.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn no_token_of_a_service_is_shown_in_the_log() {
    let bench = Bench::new().await;
    let job = format!(
        "steps:\n  - run: echo 'runtime {} id {ID_TOKEN} job fake-context-token'",
        service_token()
    );
    bench.run(&job).await;
    bench.assert_ended("SUCCESS", &["SUCCESS"]);
    assert!(bench.server.has("runtime *** id *** job ***"));
    for token in [&service_token(), ID_TOKEN, "fake-context-token"] {
        assert!(!bench.server.has(token), "{token}");
    }
}

/// The name and the errors of a job are shown outside its log too.
#[tokio::test(flavor = "current_thread")]
async fn no_secret_leaves_with_the_name_or_the_errors_of_a_job() {
    let mut bench = Bench::new().await;
    let dir = bench.root.path().join("history");
    bench.settings.history = History::new(dir.clone(), Limits::default(), true);
    let hostile = format!(
        "name: x-${{{{ secrets.KEY }}}}-${{{{ github.token }}}}
timeout-minutes: ${{{{ format('{{0}}', '{SECRET}') }}}}
steps:
  - run: echo ran"
    );
    bench.run(&hostile).await;
    assert_eq!(bench.server.results().0, "FAILURE");
    let job = entries(&dir).unwrap().remove(0).join("job.json");
    let kept = fs::read_to_string(job).unwrap();
    let log = bench.server.with(|reported| reported.log.join("\n"));
    assert!(kept.contains("***"), "{kept}");
    for secret in [SECRET, "fake-context-token"] {
        assert!(!kept.contains(secret), "{kept}");
        assert!(!log.contains(secret), "{log}");
        assert!(!bench.lines.has(secret));
    }
}

/// The stage after the job belongs to the step of the action, and the server
/// keeps one text for each step.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn the_summaries_of_a_step_arrive_together_and_masked() {
    let bench = Bench::new().await;
    let node = install_node(&bench.settings.externals);
    fs::write(&node, "#!/bin/sh\nexec sh \"$1\"\n").unwrap();
    bench
        .run(
            "steps:
  - run: |
      mkdir act && cd act
      printf 'name: A\\nruns:\\n  using: node24\\n  main: main.js\\n  post: post.js\\n' > action.yml
      echo 'echo main >> \"$GITHUB_STEP_SUMMARY\"' > main.js
      echo 'echo post >> \"$GITHUB_STEP_SUMMARY\"' > post.js
  - uses: ./act
  - env: {KEY: '${{ secrets.KEY }}'}
    run: echo \"key $KEY\" >> \"$GITHUB_STEP_SUMMARY\"",
        )
        .await;
    bench.assert_ended("SUCCESS", &["SUCCESS", "SUCCESS", "SUCCESS"]);
    let summaries = bench.server.with(|reported| reported.summaries.clone());
    let expected = [("1", "main\n"), ("2", "key ***\n"), ("1", "main\n\npost\n")];
    let token = format!("Bearer {}", service_token());
    let expected = expected.map(|(step, text)| {
        let path = format!("{SUMMARIES}/{step}/summary");
        (path, token.clone(), text.to_owned())
    });
    assert_eq!(summaries, expected);
}

/// An older Forgejo server does not know the call; its jobs do not suffer.
#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_forgejo_server_gets_the_summaries_with_a_call_of_the_service() {
    for status in [200, 404] {
        let mut bench = Bench::new().await;
        bench.server_type = ServerType::Forgejo;
        bench
            .server
            .with(|reported| reported.summary_status = Some(status));
        bench
            .run(
                "steps:
  - run: echo first >> \"$GITHUB_STEP_SUMMARY\"
  - env: {KEY: '${{ secrets.KEY }}'}
    run: echo \"key $KEY\" >> \"$FORGEJO_STEP_SUMMARY\"",
            )
            .await;
        bench.assert_ended("SUCCESS", &["SUCCESS", "SUCCESS"]);
        let calls = bench.server.with(|reported| reported.summary_calls.clone());
        let expected = [("0", "first\n"), ("1", "key ***\n")].map(|(step, text)| {
            json!({"taskId": "4", "summaries": [{"stepNumber": step, "content": text}]})
        });
        assert_eq!(calls, expected, "{status}");
        assert_eq!(bench.lines.count("error: "), 0, "{status}");
        assert_eq!(bench.server.with(|reported| reported.summaries.len()), 0);
    }
}

#[tokio::test(flavor = "current_thread")]
#[cfg(unix)]
async fn a_job_is_in_the_history_with_its_result_and_its_errors() {
    let mut bench = Bench::new().await;
    let dir = bench.root.path().join("history");
    bench.settings.history = History::new(dir.clone(), Limits::default(), true);
    bench.server_type = ServerType::Forgejo;
    bench.run("steps:\n  - run: echo ran").await;
    bench
        .server
        .with(|reported| *reported = Reported::default());
    bench.label = IN_CONTAINER;
    bench.run("steps:\n  - run: echo ran").await;
    let read = |job: std::path::PathBuf| -> Value {
        serde_json::from_slice(&fs::read(job.join("job.json")).unwrap()).unwrap()
    };
    let mut jobs: Vec<Value> = entries(&dir).unwrap().into_iter().map(read).collect();
    jobs.sort_by_key(|job| job["started_at"].as_str().unwrap().to_owned());
    assert_eq!(jobs[0]["conclusion"], "success");
    assert_eq!(jobs[0]["repository"], "example-user/example-repo");
    assert_eq!(jobs[0]["workflow"], "Build");
    // The address of the registration, not the one that the task names.
    assert_eq!(
        jobs[0]["server_url"],
        bench.tls.url("").trim_end_matches('/')
    );
    assert_eq!(jobs[0]["server_type"], "forgejo");
    assert_eq!(jobs[1]["conclusion"], "failure");
    let errors = jobs[1]["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{errors:?}");
    // No file of the log that was sent stays beside the logs of the steps.
    let names = entries(&dir)
        .unwrap()
        .into_iter()
        .filter_map(|job| entries(&job));
    let left = names.flatten().filter(|path| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        name.ends_with(".summaries")
    });
    assert_eq!(left.count(), 0);
}
