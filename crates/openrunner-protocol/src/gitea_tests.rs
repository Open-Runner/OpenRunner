use std::time::UNIX_EPOCH;

use openrunner_testkit::TlsMock;
use serde_json::json;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;

const PING_200: &str = include_str!("../../../tests/fixtures/protocol/gitea/post-ping-200.json");
const REGISTER_200: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-register-200.json");
const DECLARE_200: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-declare-200.json");
const DECLARE_UNREGISTERED: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-declare-500-unregistered.json");
const FETCH_200: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-fetchtask-200.json");
const FETCH_EMPTY: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-fetchtask-200-empty.json");
const LOG_200: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-updatelog-200.json");
const TASK_200: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-updatetask-200.json");

/// 2026-12-26T15:00:00Z.
const START: Duration = Duration::from_hours(499_527);

/// A value planted in an answer; no error or `Debug` text may hold it.
const PLANTED: &str = "planted-secret-value";

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn identity() -> Identity {
    Identity {
        uuid: "00000000-0000-4000-8000-000000000007".to_owned(),
        token: Secret::new("fake-runner-token".to_owned()),
    }
}

fn labels() -> Vec<String> {
    vec!["ubuntu-latest".to_owned()]
}

fn at(seconds: u64) -> Utc {
    Utc(UNIX_EPOCH + START + Duration::from_secs(seconds))
}

fn service(tls: &TlsMock) -> Gitea {
    Gitea::new(&tls.url("/")).unwrap()
}

/// A server that answers a call with the recorded path and body as recorded,
/// and nothing else.
async fn recorded(text: &str) -> TlsMock {
    let recorded = fixture(text);
    let url = Url::parse(recorded["request"]["url"].as_str().unwrap()).unwrap();
    let answer = &recorded["response"];
    let status = u16::try_from(answer["status"].as_u64().unwrap()).unwrap();
    let mut template =
        ResponseTemplate::new(status).set_body_raw(answer["body"].to_string(), "application/json");
    for (name, value) in answer["headers"].as_object().unwrap() {
        template = template.insert_header(name.as_str(), value.as_str().unwrap());
    }
    let mut mock = Mock::given(method("POST"))
        .and(path(url.path()))
        .and(header("Content-Type", "application/json"))
        .and(header("Connect-Protocol-Version", "1"))
        .and(body_json(&recorded["request"]["body"]));
    if recorded["request"]["headers"]["X-Runner-Uuid"].is_string() {
        mock = mock
            .and(header("X-Runner-Uuid", identity().uuid.as_str()))
            .and(header("X-Runner-Token", "fake-runner-token"));
    }
    let tls = TlsMock::start().await;
    mock.respond_with(template)
        .expect(1)
        .mount(tls.server())
        .await;
    tls
}

/// A server that answers every call with `status` and `body`.
async fn answering(status: u16, body: &str) -> TlsMock {
    let tls = TlsMock::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(status).set_body_raw(body, "application/json"))
        .expect(1)
        .mount(tls.server())
        .await;
    tls
}

async fn fetch(tls: &TlsMock) -> Result<Fetched, GiteaError> {
    service(tls)
        .fetch_task(&tls.trusting_client(), &identity(), 0, None)
        .await
}

async fn fetch_answering(body: &Value) -> Result<Fetched, GiteaError> {
    fetch(&answering(200, &body.to_string()).await).await
}

async fn register_answering(body: &Value) -> Result<Registered, GiteaError> {
    let tls = answering(200, &body.to_string()).await;
    register(&tls).await
}

async fn register(tls: &TlsMock) -> Result<Registered, GiteaError> {
    let new = NewRegistration {
        name: "example-runner",
        token: &Secret::new("fake-registration-token".to_owned()),
        version: "1.2.3",
        labels: &labels(),
        ephemeral: false,
    };
    service(tls).register(&tls.trusting_client(), &new).await
}

fn refused_because<T: fmt::Debug>(result: Result<T, GiteaError>) -> &'static str {
    match result {
        Err(GiteaError::Invalid { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_service_is_under_the_address_of_the_server() {
    let call = Call::new(RUNNER, "Declare");
    for (address, url) in [
        (
            "https://gitea.example.com",
            "https://gitea.example.com/api/actions/runner.v1.RunnerService/Declare",
        ),
        (
            "https://example.com:8443/git/",
            "https://example.com:8443/git/api/actions/runner.v1.RunnerService/Declare",
        ),
    ] {
        assert_eq!(Gitea::new(address).unwrap().url(&call), url);
    }
}

#[test]
fn an_address_that_is_not_a_plain_https_url_is_refused_without_quoting_it() {
    for address in [
        "gitea.example.com",
        "http://name:planted-secret-value@gitea.example.com",
        "https://name:planted-secret-value@gitea.example.com",
        "https://planted-secret-value@gitea.example.com",
        "https://gitea.example.com/?token=planted-secret-value",
        "https://gitea.example.com/#planted-secret-value",
    ] {
        let error = Gitea::new(address).unwrap_err();
        assert!(matches!(error, GiteaError::Address(_)), "{address}");
        assert!(!format!("{error} {error:?}").contains(PLANTED), "{address}");
    }
}

#[test]
fn an_address_without_encryption_needs_a_permission() {
    let http = "http://gitea.example.com";
    let error = Gitea::new(http).unwrap_err().to_string();
    assert!(error.contains("--allow-http"), "{error}");
    let ping = Call::new(PING, "Ping");
    let url = Gitea::reached(http, true).unwrap().url(&ping);
    assert_eq!(
        url,
        "http://gitea.example.com/api/actions/ping.v1.PingService/Ping"
    );
    for address in ["ftp://gitea.example.com", "http://name@gitea.example.com"] {
        assert!(Gitea::reached(address, true).is_err(), "{address}");
    }
}

/// The token of the request must not reach the other address, and what the
/// error shows of it comes from outside.
#[tokio::test(flavor = "current_thread")]
async fn a_redirect_is_refused_with_the_address_of_the_other_server() {
    let long = format!("https://b.example.com/{}", "x".repeat(1000));
    for (location, expected) in [
        (
            "https://b.example.com/git/api/actions/ping.v1.PingService/Ping",
            "https://b.example.com/git",
        ),
        (
            "https://name:planted-secret-value@b.example.com:8443/?t=planted-secret-value#x",
            "https://b.example.com:8443",
        ),
        (long.as_str(), &long[..200]),
        ("https://[", "an address that is no URL"),
    ] {
        let tls = TlsMock::start().await;
        let answer = ResponseTemplate::new(308).insert_header("location", location);
        Mock::given(wiremock::matchers::any())
            .respond_with(answer)
            .mount(tls.server())
            .await;
        let error = service(&tls)
            .ping(&tls.trusting(http::client_builder()).build().unwrap(), "x")
            .await
            .unwrap_err();
        let GiteaError::Moved { to, .. } = &error else {
            panic!("{error:?}");
        };
        assert_eq!(to, expected);
        assert!(!error.is_transient());
        assert_eq!(tls.server().received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_ping_is_answered() {
    let tls = recorded(PING_200).await;
    service(&tls)
        .ping(&tls.trusting_client(), "x")
        .await
        .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn a_registration_gets_its_identity() {
    let tls = recorded(REGISTER_200).await;
    assert_eq!(
        register(&tls).await.unwrap(),
        Registered {
            id: 1,
            name: "example-runner".to_owned(),
            identity: identity(),
            ephemeral: false,
        }
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_registration_without_a_uuid_or_a_token_is_refused() {
    let reason = "it has no registration with a UUID and a token";
    for body in [
        json!({}),
        json!({ "runner": null }),
        json!({ "runner": { "id": "1", "token": PLANTED } }),
        json!({ "runner": { "id": "1", "uuid": "u", "token": null } }),
    ] {
        assert_eq!(refused_because(register_answering(&body).await), reason);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_declaration_returns_what_the_server_can_do() {
    let tls = recorded(DECLARE_200).await;
    let can = service(&tls)
        .declare(&tls.trusting_client(), &identity(), "1.2.3", &labels())
        .await
        .unwrap();
    let expected = Declared {
        capabilities: Some("job-summary".to_owned()),
        id: 1,
        name: "example-runner".to_owned(),
        ephemeral: false,
    };
    assert_eq!(can, expected);
}

async fn kind_answering(status: u16, body: &str) -> Result<ServerType, GiteaError> {
    let tls = answering(status, body).await;
    service(&tls).server_type(&tls.trusting_client()).await
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_without_an_identity_tells_the_kind_of_the_server() {
    let refusal = r#"{"code":"unauthenticated","message":"unregistered runner"}"#;
    let kind = kind_answering(401, refusal).await.unwrap();
    assert_eq!(kind, ServerType::Forgejo);
    let kind = kind_answering(404, "404 page not found\n").await.unwrap();
    assert_eq!(kind, ServerType::Gitea);
    // A proxy in front of the server, a broken server and a server that has
    // the call but refuses it in another way.
    for (status, body) in [
        (401, "login needed"),
        (403, refusal),
        (502, "bad gateway"),
        (500, r#"{"code":"unknown","message":"unregistered runner"}"#),
        (200, "{}"),
    ] {
        let kind = kind_answering(status, body).await;
        assert!(matches!(kind, Err(GiteaError::Invalid { .. })), "{kind:?}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_registration_that_the_server_does_not_know_is_told_apart() {
    let tls = recorded(DECLARE_UNREGISTERED).await;
    let error = service(&tls)
        .declare(&tls.trusting_client(), &identity(), "1.2.3", &labels())
        .await
        .unwrap_err();
    assert!(
        matches!(error, GiteaError::Unregistered { .. }),
        "{error:?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn another_refusal_does_not_say_that_the_registration_is_unknown() {
    let internal = json!({ "code": "unknown", "message": "rpc error: code = Internal desc = x" });
    let error = fetch(&answering(500, &internal.to_string()).await).await;
    assert!(
        matches!(&error, Err(GiteaError::Refused { status, code, .. })
            if *status == StatusCode::INTERNAL_SERVER_ERROR && code == "unknown"),
        "{error:?}"
    );
    // The answers of a proxy in front of the server.
    for (status, body) in [
        (401, "unregistered runner"),
        (404, "404 page not found\n"),
        (502, "<html></html>"),
    ] {
        let error = fetch(&answering(status, body).await).await;
        assert!(
            matches!(&error, Err(GiteaError::Http(HttpError::Status { status: got, .. }))
                if got.as_u16() == status),
            "{error:?}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_fetched_task_holds_the_job() {
    let tls = recorded(FETCH_200).await;
    let fetched = fetch(&tls).await.unwrap();
    assert_eq!(fetched.tasks_version, 10);
    let task = fetched.task.unwrap();
    assert_eq!(task.id, 4);
    assert!(
        task.workflow.contains("name: many (1)"),
        "{}",
        task.workflow
    );
    assert_eq!(task.context["repository"], "example-user/example-repo");
    assert_eq!(task.context["event"]["ref"], "refs/heads/example");
    assert_eq!(task.secrets["PROBE"].expose(), "fake-secret");
    assert_eq!(task.vars["PLACE"], "here");
    assert_eq!(task.needs["plain"].result, TaskResult::Success);
    assert_eq!(task.needs["plain"].outputs["word"], "hello");
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_without_a_task_keeps_the_version() {
    let tls = recorded(FETCH_EMPTY).await;
    assert_eq!(
        fetch(&tls).await.unwrap(),
        Fetched {
            task: None,
            tasks_version: 1,
        }
    );
}

#[tokio::test(flavor = "current_thread")]
async fn numbers_come_as_text_or_as_numbers_and_zero_is_left_out() {
    for (body, version) in [
        (json!({}), 0),
        (json!({ "tasksVersion": null }), 0),
        (json!({ "tasksVersion": 7, "unknown": [1] }), 7),
        (json!({ "tasksVersion": "9223372036854775807" }), i64::MAX),
    ] {
        assert_eq!(fetch_answering(&body).await.unwrap().tasks_version, version);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_task_that_cannot_be_run_is_refused() {
    let task =
        |id: Value, payload: &str| json!({ "task": { "id": id, "workflowPayload": payload } });
    for (body, reason) in [
        (task(json!("0"), "b246"), "its task has no number"),
        (task(Value::Null, "b246"), "its task has no number"),
        (task(json!("1"), ""), "its task has no workflow"),
        (
            task(json!("1"), "not Base64!"),
            "the workflow of its task is not Base64",
        ),
        (
            task(json!("1"), "//79"),
            "the workflow of its task is not UTF-8 text",
        ),
    ] {
        assert_eq!(refused_because(fetch_answering(&body).await), reason);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_of_another_form_is_refused_without_quoting_it() {
    for body in [
        format!("\"{PLANTED}\""),
        format!("{{\"task\": \"{PLANTED}\"}}"),
        format!("{{\"tasksVersion\": \"{PLANTED}\"}}"),
        format!("{{\"task\": {{\"id\": \"1\", \"secrets\": \"{PLANTED}\"}}}}"),
        format!("{{\"task\": {{\"needs\": {{\"a\": {{\"result\": \"{PLANTED}\"}}}}}}}}"),
        format!("{{\"task\": {{\"secrets\": {{\"A\": \"{PLANTED}\""),
        String::new(),
    ] {
        let error = fetch(&answering(200, &body).await).await.unwrap_err();
        assert!(matches!(error, GiteaError::Body { .. }), "{body}");
        assert!(!format!("{error} {error:?}").contains(PLANTED), "{body}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_over_the_limit_is_refused() {
    let long = format!(
        "{{\"ackIndex\": \"1\", \"x\": \"{}\"}}",
        "a".repeat(MAX_BODY_BYTES)
    );
    let tls = answering(200, &long).await;
    let part = LogPart {
        task_id: 4,
        index: 0,
        rows: &[],
        no_more: false,
    };
    let result = service(&tls)
        .update_log(&tls.trusting_client(), &identity(), &part)
        .await;
    assert!(
        matches!(&result, Err(GiteaError::Http(HttpError::TooLarge { limit, .. }))
            if *limit == MAX_BODY_BYTES),
        "{result:?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn log_lines_are_acknowledged() {
    let tls = recorded(LOG_200).await;
    let rows = [LogRow {
        time: at(0),
        content: "a line".to_owned(),
    }];
    let part = LogPart {
        task_id: 4,
        index: 0,
        rows: &rows,
        no_more: true,
    };
    let next = service(&tls)
        .update_log(&tls.trusting_client(), &identity(), &part)
        .await
        .unwrap();
    assert_eq!(next, 1);
}

fn ended_task() -> TaskState {
    TaskState {
        id: 4,
        result: TaskResult::Success,
        started_at: Some(at(0)),
        stopped_at: Some(at(1)),
        steps: vec![StepState {
            id: 0,
            result: TaskResult::Success,
            started_at: Some(at(0)),
            stopped_at: Some(at(1)),
            log_index: 0,
            log_length: 1,
        }],
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_state_of_a_task_is_taken_with_its_outputs() {
    let tls = recorded(TASK_200).await;
    let outputs = BTreeMap::from([("word".to_owned(), "hello".to_owned())]);
    let answer = service(&tls)
        .update_task(&tls.trusting_client(), &identity(), &ended_task(), &outputs)
        .await
        .unwrap();
    assert_eq!(
        answer,
        TaskAnswer {
            result: TaskResult::Success,
            sent_outputs: vec!["word".to_owned()],
        }
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_without_a_result_lets_the_task_go_on() {
    for body in ["{}", r#"{"state": {"id": "4"}}"#, r#"{"state": null}"#] {
        let tls = answering(200, body).await;
        let answer = service(&tls)
            .update_task(
                &tls.trusting_client(),
                &identity(),
                &ended_task(),
                &BTreeMap::new(),
            )
            .await
            .unwrap();
        assert_eq!(answer.result, TaskResult::Unspecified, "{body}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn debug_text_holds_no_secret() {
    let body = json!({ "task": {
        "id": "1",
        "workflowPayload": "b246",
        "context": { "token": PLANTED },
        "secrets": { "A": PLANTED },
        "needs": { "a": { "outputs": { "b": PLANTED } } },
    } });
    let fetched = fetch_answering(&body).await.unwrap();
    assert!(!format!("{fetched:?}").contains(PLANTED));
    let runner = json!({ "runner": { "uuid": "u", "token": PLANTED } });
    let registered = register_answering(&runner).await.unwrap();
    assert!(!format!("{registered:?}").contains(PLANTED));
}

#[tokio::test(flavor = "current_thread")]
async fn an_identity_that_a_header_cannot_carry_is_not_sent() {
    let tls = TlsMock::start().await;
    for (uuid, token) in [("a\nb", "token"), ("uuid", "planted-secret-value\r\nx: y")] {
        let identity = Identity {
            uuid: uuid.to_owned(),
            token: Secret::new(token.to_owned()),
        };
        let error = service(&tls)
            .fetch_task(&tls.trusting_client(), &identity, 0, None)
            .await
            .unwrap_err();
        assert!(matches!(error, GiteaError::Header(_)), "{error:?}");
        assert!(!format!("{error} {error:?}").contains(PLANTED));
    }
    assert!(tls.server().received_requests().await.unwrap().is_empty());
}

#[test]
fn only_a_fault_that_can_pass_is_transient() {
    let refused = |code: &str| GiteaError::Refused {
        url: String::new(),
        status: StatusCode::INTERNAL_SERVER_ERROR,
        code: code.to_owned(),
        message: String::new(),
    };
    let status = |status| {
        GiteaError::from(HttpError::Status {
            url: String::new(),
            status,
            body: String::new(),
        })
    };
    for error in [
        refused("unavailable"),
        refused("internal"),
        status(StatusCode::BAD_GATEWAY),
        status(StatusCode::TOO_MANY_REQUESTS),
    ] {
        assert!(error.is_transient(), "{error}");
    }
    for error in [
        refused("unauthenticated"),
        refused("unimplemented"),
        refused("permission_denied"),
        refused("invalid_argument"),
        status(StatusCode::NOT_FOUND),
        status(StatusCode::UNAUTHORIZED),
        GiteaError::Unregistered { url: String::new() },
    ] {
        assert!(!error.is_transient(), "{error}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_refused_certificate_does_not_pass_but_a_server_that_is_down_does() {
    let (tls, other) = (TlsMock::start().await, TlsMock::start().await);
    let server = Gitea::new(&tls.url("")).unwrap();
    // This client trusts the certificate of the other server alone.
    let error = server
        .ping(&other.trusting_client(), "x")
        .await
        .unwrap_err();
    assert!(!error.is_transient(), "{error}");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let server = Gitea::new(&format!("https://localhost:{port}")).unwrap();
    let error = server.ping(&tls.trusting_client(), "x").await.unwrap_err();
    assert!(error.is_transient(), "{error}");
}

fn service_token(claims: &str) -> Secret {
    let claims = BASE64_URL.encode(claims);
    Secret::new(format!("fake.{claims}.fake"))
}

#[test]
fn a_summary_needs_a_server_that_takes_it_and_the_number_of_the_job() {
    let token = service_token(r#"{"JobID": 9, "RunID": 7}"#);
    for list in ["job-summary", "a,job-summary", "a, job-summary b"] {
        assert!(
            SummaryPlace::of(Some(list), "7", &token).is_some(),
            "{list}"
        );
    }
    for list in [
        None,
        Some(""),
        Some("job-summary-v2"),
        Some("no-job-summary"),
    ] {
        assert_eq!(SummaryPlace::of(list, "7", &token), None, "{list:?}");
    }
    let list = Some("job-summary");
    assert_eq!(SummaryPlace::of(list, "", &token), None);
    let claims = [
        r#"{"JobID": 0}"#,
        r#"{"JobID": -9}"#,
        r#"{"JobID": "9"}"#,
        "{}",
        "9",
    ];
    let not_tokens = ["", "opaque", "a.b", "a.%.c", "a.e30.c.d"];
    let tokens = claims.map(service_token).into_iter();
    let not_tokens = not_tokens.map(|text| Secret::new(text.to_owned()));
    for token in tokens.chain(not_tokens) {
        let place = SummaryPlace::of(list, "7", &token);
        assert_eq!(place, None, "{}", token.expose());
    }
}

#[tokio::test]
async fn a_summary_goes_to_its_step_below_the_address_of_the_server() {
    let token = service_token(r#"{"JobID": 9}"#);
    // A run cannot lead to another place.
    for (run, segment) in [("7", "7"), ("../7", "..%2F7")] {
        let tls = TlsMock::start().await;
        let route = format!(
            "/base/api/actions_pipeline/_apis/pipelines/workflows/{segment}/jobs/9/steps/2/summary"
        );
        Mock::given(method("PUT"))
            .and(path(route))
            .and(header(
                "Authorization",
                format!("Bearer {}", token.expose()),
            ))
            .and(header("Content-Type", "text/markdown; charset=utf-8"))
            .respond_with(ResponseTemplate::new(200))
            .mount(tls.server())
            .await;
        let server = Gitea::new(&tls.url("/base")).unwrap();
        let place = SummaryPlace::of(Some("job-summary"), run, &token).unwrap();
        let client = tls.trusting_client();
        let put = server.put_summary(&client, &place, 2, "text".to_owned());
        put.await.unwrap();
        let other = server.put_summary(&client, &place, 3, "text".to_owned());
        let error = other.await.unwrap_err();
        assert!(!error.is_transient(), "{error}");
    }
}
