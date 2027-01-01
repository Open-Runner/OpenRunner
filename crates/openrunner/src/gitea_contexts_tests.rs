//! What the expressions, the steps and the masks of a job get from a task.

use base64::Engine;
use base64::prelude::BASE64_STANDARD as BASE64;
use openrunner_protocol::job_message::JobBody;
use openrunner_template::{Functions, Templates};
use openrunner_worker::mask::SecretMasker;
use serde_json::json;

use super::*;
use crate::contexts::JobContexts;
use crate::script::id_token;

const SERVER: &str = "https://gitea.example.com/base";
const FETCHED: &str =
    include_str!("../../../tests/fixtures/protocol/gitea/post-fetchtask-200.json");

fn task(workflow: &str, context: Value) -> Task {
    let Value::Object(context) = context else {
        panic!("not an object: {context}");
    };
    let secret = |name: &str| (name.to_owned(), Secret::new(format!("fake-{name}")));
    let need = |result, outputs: &[(&str, &str)]| Need {
        outputs: outputs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        result,
    };
    Task {
        id: 4,
        workflow: workflow.to_owned(),
        context,
        secrets: BTreeMap::from([secret("GITEA_TOKEN"), secret("PROBE")]),
        needs: BTreeMap::from([
            (
                "plain".to_owned(),
                need(TaskResult::Success, &[("word", "hello")]),
            ),
            ("gone".to_owned(), need(TaskResult::Skipped, &[])),
        ]),
        vars: BTreeMap::from([("PLACE".to_owned(), "here".to_owned())]),
    }
}

/// A task whose workflow has `strategy` for its job.
fn with_strategy(strategy: &str) -> Task {
    let workflow = format!("jobs: {{a: {{strategy: {strategy}, steps: []}}}}");
    task(&workflow, json!({"event_name": "push"}))
}

fn body(task: &Task) -> JobBody {
    job_of(task, ServerType::Gitea, SERVER).unwrap().body
}

/// The job that a Forgejo server sends as `task`.
fn forgejo(task: &Task) -> JobBody {
    let job = job_of(task, ServerType::Forgejo, SERVER);
    job.unwrap().body
}

/// Whether a step can read `expression`.
fn is_known(body: &JobBody, expression: &str) -> bool {
    let contexts = JobContexts::from_message(body).unwrap();
    let values = contexts.contexts();
    let token = Token::new(TokenValue::Expression(expression.to_owned()));
    let templates = Templates::new(&[], &values, Functions::Step);
    templates.default_input(Some(&token)).is_ok()
}

/// The text of `expression` in a step of the job.
fn read(body: &JobBody, expression: &str) -> String {
    let contexts = JobContexts::from_message(body).unwrap();
    let values = contexts.contexts();
    let token = Token::new(TokenValue::Expression(format!(
        "format('{{0}}', {expression})"
    )));
    let templates = Templates::new(&[], &values, Functions::Step);
    templates.default_input(Some(&token)).unwrap()
}

#[test]
fn the_expressions_of_a_job_read_its_task() {
    let context = json!({
        "event_name": "push",
        "repository": "example-user/example-repo",
        "ref_protected": false,
        "server_url": "https://other.example.com/",
        "event": {"repository": {"id": 7}},
    });
    let workflow = "name: Build\njobs: {a: {steps: []}}";
    let body = body(&task(workflow, context));
    for (expression, expected) in [
        ("github.repository", "example-user/example-repo"),
        ("gitea.repository", "example-user/example-repo"),
        ("gitea.event.repository.id", "7"),
        ("github.ref_protected", "false"),
        ("github.workflow", "Build"),
        ("github.server_url", SERVER),
        ("github.api_url", "https://gitea.example.com/base/api/v1"),
        ("github.token", "fake-GITEA_TOKEN"),
        ("secrets.PROBE", "fake-PROBE"),
        ("vars.PLACE", "here"),
        ("needs.plain.result", "success"),
        ("needs.plain.outputs.word", "hello"),
        ("needs.gone.result", "skipped"),
    ] {
        assert_eq!(read(&body, expression), expected, "{expression}");
    }
}

/// The recorded task is one job of a matrix of two.
#[test]
fn a_recorded_task_gives_the_values_of_its_job() {
    let recorded: Value = serde_json::from_str(FETCHED).unwrap();
    let sent = &recorded["response"]["body"]["task"];
    let workflow = BASE64.decode(sent["workflowPayload"].as_str().unwrap());
    let workflow = String::from_utf8(workflow.unwrap()).unwrap();
    let mut task = task(&workflow, sent["context"].clone());
    let secrets = sent["secrets"].as_object().unwrap().iter();
    let secret = |value: &Value| Secret::new(value.as_str().unwrap().to_owned());
    task.secrets = secrets
        .map(|(name, value)| (name.clone(), secret(value)))
        .collect();
    let job = job_of(&task, ServerType::Gitea, SERVER).unwrap();
    assert_eq!(job.id, "many");
    let secrets: Value = serde_json::from_str(&read(&job.body, "toJSON(secrets)")).unwrap();
    assert_eq!(secrets, sent["secrets"]);
    for (expression, expected) in [
        ("secrets.GITHUB_TOKEN", "fake-job-token"),
        ("secrets.PROBE", "fake-secret"),
        ("github.token", "fake-job-token"),
        ("matrix.n", "1"),
        ("strategy.job-index", "0"),
        ("strategy.job-total", "2"),
        ("gitea.repository", "example-user/example-repo"),
        ("gitea.run_id", "1"),
        ("github.server_url", SERVER),
    ] {
        assert_eq!(read(&job.body, expression), expected, "{expression}");
    }
}

#[test]
fn a_step_gets_each_github_variable_as_a_gitea_one() {
    let context = json!({"event_name": "push", "sha": "0123", "run_id": "8"});
    let mut body = body(&task("jobs: {a: {steps: []}}", context));
    let has = |body: &JobBody, name: &str| {
        let variables = JobContexts::from_message(body).unwrap().step_variables();
        let found = variables.into_iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value)
    };
    for name in ["GITHUB_SHA", "GITEA_SHA"] {
        assert_eq!(has(&body, name).as_deref(), Some("0123"), "{name}");
    }
    let mut contexts = JobContexts::from_message(&body).unwrap();
    let marks = crate::setup::evaluate_job_env(&body, &mut contexts, None).unwrap();
    for (name, value) in [
        ("ACT", "true"),
        ("GITEA_ACTIONS", "true"),
        ("GITEA_RUN_ID", "8"),
    ] {
        assert!(
            marks.contains(&(name.to_owned(), value.to_owned())),
            "{name}"
        );
    }
    body.server = None;
    assert_eq!(has(&body, "GITHUB_SHA").as_deref(), Some("0123"));
    assert_eq!(has(&body, "GITEA_SHA"), None);
    let contexts = JobContexts::from_message(&body).unwrap();
    let token = Token::new(TokenValue::Expression("gitea.sha".to_owned()));
    let values = contexts.contexts();
    let templates = Templates::new(&[], &values, Functions::Step);
    assert!(templates.default_input(Some(&token)).is_err());
}

#[test]
fn a_workflow_cannot_replace_the_marks_of_the_server() {
    let workflow = "env: {ACT: 'no'}\njobs: {a: {env: {GITEA_ACTIONS: 'no'}, steps: []}}";
    let body = body(&task(workflow, json!({})));
    let mut contexts = JobContexts::from_message(&body).unwrap();
    let env = crate::setup::evaluate_job_env(&body, &mut contexts, None).unwrap();
    for name in ["ACT", "GITEA_ACTIONS"] {
        assert!(
            env.contains(&(name.to_owned(), "true".to_owned())),
            "{name}"
        );
    }
}

#[test]
fn the_tokens_of_a_task_are_masked_and_stay_out_of_the_contexts() {
    let context = json!({
        "event_name": "push",
        "token": "fake-context-token",
        "gitea_runtime_token": "fake-runtime-token",
        "actions_id_token_request_token": "fake-id-token",
        "actions_id_token_request_url": "https://gitea.example.com/id?x=1",
    });
    let body = body(&task("jobs: {a: {steps: []}}", context));
    let github = read(&body, "toJSON(github)");
    let masker = SecretMasker::for_job(&body, &[]).unwrap();
    for token in ["fake-runtime-token", "fake-id-token"] {
        assert!(!github.contains(token), "{token}");
        assert_eq!(masker.mask(token), "***", "{token}");
    }
    assert_eq!(masker.mask("fake-GITEA_TOKEN"), "***");
    let mut env = Vec::new();
    assert!(id_token(&body, &mut env).is_ok());
    let expected = [
        (
            "ACTIONS_ID_TOKEN_REQUEST_URL",
            "https://gitea.example.com/id?x=1",
        ),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "fake-id-token"),
    ];
    assert_eq!(
        env,
        expected.map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
    let [connection] = body.endpoints.as_slice() else {
        panic!("{:?}", body.endpoints);
    };
    assert_eq!(connection.parameters[0].1.expose(), "fake-runtime-token");
    let services = [
        "https://gitea.example.com/base/api/actions_pipeline/",
        "https://gitea.example.com/base",
    ];
    let urls: Vec<_> = connection
        .data
        .iter()
        .map(|(_, url)| url.as_str())
        .collect();
    assert_eq!(urls[..2], services);
}

#[test]
fn a_task_without_secrets_uses_the_token_of_its_context() {
    let mut task = task(
        "jobs: {a: {steps: []}}",
        json!({"token": "fake-context-token"}),
    );
    task.secrets.clear();
    let body = body(&task);
    assert_eq!(read(&body, "github.token"), "fake-context-token");
    assert_eq!(
        body.endpoints[0].parameters[0].1.expose(),
        "fake-context-token"
    );
    let masker = SecretMasker::for_job(&body, &[]).unwrap();
    assert_eq!(masker.mask("fake-context-token"), "***");
}

#[test]
fn the_matrix_and_the_strategy_are_those_of_this_job() {
    let whole = "toJSON(strategy)";
    let numbers = |body: &JobBody| {
        let text = read(body, whole);
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let matrix = "{fail-fast: false, matrix: {n: [1.5], on: [true], o: [{a: b}]}, job-index: 1, job-total: 3}";
    let body_of = |strategy: &str| body(&with_strategy(strategy));
    let body = body_of(matrix);
    for (expression, expected) in [
        ("matrix.n", "1.5"),
        ("matrix.on == true", "true"),
        ("matrix.o.a", "b"),
    ] {
        assert_eq!(read(&body, expression), expected, "{expression}");
    }
    let all = json!({"fail-fast": false, "job-index": 1, "job-total": 3, "max-parallel": 3});
    assert_eq!(numbers(&body), all);
    for (strategy, expected) in [
        (
            "{matrix: {n: [1]}, max-parallel: 2, job-index: 0, job-total: 3}",
            json!({"fail-fast": true, "job-index": 0, "job-total": 3, "max-parallel": 2}),
        ),
        // A server that writes no place leaves it unknown.
        ("{matrix: {n: [1]}}", json!({"fail-fast": true})),
        (
            "{max-parallel: 3}",
            json!({"fail-fast": true, "job-index": 0, "job-total": 1, "max-parallel": 1}),
        ),
    ] {
        assert_eq!(numbers(&body_of(strategy)), expected, "{strategy}");
    }
}

#[test]
fn a_matrix_that_is_not_one_combination_is_refused() {
    for matrix in [
        "{n: [1, 2]}",
        "{n: []}",
        "{n: 1}",
        "{include: [{n: 1}]}",
        "{n: ['${{ vars.N }}']}",
        "'${{ fromJSON(vars.N) }}'",
        "[1]",
    ] {
        let result = job_of(
            &with_strategy(&format!("{{matrix: {matrix}}}")),
            ServerType::Gitea,
            SERVER,
        );
        assert!(
            matches!(result, Err(JobError::Matrix)),
            "{matrix}: {result:?}"
        );
    }
}

#[test]
fn the_inputs_of_a_started_workflow_have_their_types_and_defaults() {
    let workflow = concat!(
        "on:\n",
        "  workflow_dispatch:\n",
        "    inputs:\n",
        "      given: {type: boolean}\n",
        "      off: {type: boolean, default: true}\n",
        "      missing: {type: boolean, default: true}\n",
        "      plain: {type: boolean}\n",
        "      count: {type: number, default: 1.10}\n",
        "      empty:\n",
        "jobs: {a: {steps: []}}\n",
    );
    let context = json!({
        "event_name": "workflow_dispatch",
        "event": {"inputs": {"given": "true", "off": "false", "unknown": "x"}},
    });
    let body = body(&task(workflow, context));
    let inputs: Value = serde_json::from_str(&read(&body, "toJSON(inputs)")).unwrap();
    let expected = json!({
        "given": true, "off": false, "missing": true, "plain": false, "count": "1.10", "empty": "",
    });
    assert_eq!(inputs, expected);
}

#[test]
fn a_called_workflow_has_its_inputs_and_the_event_around_it() {
    let context = json!({
        "event_name": "workflow_call",
        "event": {"inputs": {"from": "call"}},
        "gitea_workflow_call": {
            "original_event_name": "workflow_dispatch",
            "original_event_inputs": {"from": "person"},
            "inputs": {"size": 3, "deep": true},
        },
    });
    let mut task = task("jobs: {a: {steps: []}}", context);
    let body_of = |task: &Task| body(task);
    let body = body_of(&task);
    for (expression, expected) in [
        ("inputs.size", "3"),
        ("inputs.deep == true", "true"),
        ("github.event_name", "workflow_dispatch"),
        ("github.event.inputs.from", "person"),
        ("github.gitea_workflow_call", ""),
    ] {
        assert_eq!(read(&body, expression), expected, "{expression}");
    }
    task.context[WORKFLOW_CALL]
        .as_object_mut()
        .unwrap()
        .remove("original_event_inputs");
    assert_eq!(read(&body_of(&task), "github.event.inputs"), "");
}

/// Its members are those that a server of this kind sends.
#[test]
fn a_job_of_a_forgejo_server_has_the_names_of_that_server() {
    let context = json!({
        "actor": "example-user",
        "event_name": "push",
        "forgejo_default_actions_url": "https://actions.example.com",
        "forgejo_runtime_token": "fake-runtime-token",
        "forgejo_server_version": "17.0.5",
        "run_id": "8",
        "server_url": "https://forgejo.example.com/",
        "sha": "0123",
    });
    let task = task("jobs: {a: {steps: []}}", context);
    let of_forgejo = forgejo(&task);
    let of_gitea = body(&task);
    for (name, here, there) in [
        ("github", true, true),
        ("forgejo", true, false),
        ("forge", true, false),
        ("gitea", false, true),
    ] {
        let sha = format!("{name}.sha");
        assert_eq!(is_known(&of_forgejo, &sha), here, "{name}");
        assert_eq!(is_known(&of_gitea, &sha), there, "{name}");
        if here {
            assert_eq!(read(&of_forgejo, &sha), "0123", "{name}");
        }
    }

    let mut contexts = JobContexts::from_message(&of_forgejo).unwrap();
    let mut variables = crate::setup::evaluate_job_env(&of_forgejo, &mut contexts, None).unwrap();
    variables.extend(contexts.step_variables());
    for (name, value) in [
        ("ACT", "true"),
        ("FORGEJO_ACTIONS", "true"),
        ("FORGEJO_ACTOR", "example-user"),
        ("FORGEJO_RUN_ID", "8"),
        ("FORGEJO_SHA", "0123"),
        ("GITHUB_SHA", "0123"),
    ] {
        assert!(
            variables.contains(&(name.to_owned(), value.to_owned())),
            "{name}"
        );
    }
    let of_others = variables
        .iter()
        .find(|(name, _)| name.starts_with("GITEA_"));
    assert_eq!(of_others, None);

    let places = of_forgejo.variables.iter();
    for (name, address) in [
        (DEFAULT_SERVER, "https://actions.example.com"),
        (REPORTED_SERVER, "https://forgejo.example.com/"),
    ] {
        let place = places.clone().find(|(variable, _)| variable == name);
        let expected = VariableValue::Plain(address.to_owned());
        assert_eq!(place.map(|(_, value)| value), Some(&expected), "{name}");
    }
    let runtime = &of_forgejo.endpoints[0].parameters[0].1;
    assert_eq!(runtime.expose(), "fake-runtime-token");
    assert!(!read(&of_forgejo, "toJSON(github)").contains("fake-runtime-token"));
}

/// A workflow for Forgejo finds the token of the job in its variables, unless
/// it gives them a value of its own.
#[test]
fn only_the_steps_of_a_forgejo_job_get_its_token() {
    let env_of = |body: &JobBody| {
        let mut contexts = JobContexts::from_message(body).unwrap();
        crate::setup::evaluate_job_env(body, &mut contexts, None).unwrap()
    };
    let tokens = |env: &[(String, String)]| {
        ["FORGEJO_TOKEN", "GITHUB_TOKEN"].map(|name| {
            let found = env.iter().find(|(key, _)| key == name);
            found.map(|(_, value)| value.clone())
        })
    };
    let given = Some("fake-GITEA_TOKEN".to_owned());
    let plain = task("jobs: {a: {steps: []}}", json!({"event_name": "push"}));
    let body_of = forgejo(&plain);
    assert_eq!(tokens(&env_of(&body_of)), [given.clone(), given.clone()]);
    // The body is not a place where the token can be read.
    assert!(!format!("{:?}", body_of.environment_variables).contains("fake-GITEA_TOKEN"));
    assert_eq!(tokens(&env_of(&body(&plain))), [None, None]);
    let own = "env: {GITHUB_TOKEN: flow}\njobs: {a: {env: {FORGEJO_TOKEN: mine}, steps: []}}";
    let own = task(own, json!({"event_name": "push"}));
    let expected = ["mine", "flow"].map(|text| Some(text.to_owned()));
    assert_eq!(tokens(&env_of(&forgejo(&own))), expected);
}

/// The server writes what the caller gives as the default of the input.
#[test]
fn a_workflow_that_a_forgejo_server_calls_has_typed_inputs() {
    let workflow = concat!(
        "on:\n",
        "  workflow_call:\n",
        "    inputs:\n",
        "      word: {default: from-caller, type: string}\n",
        "      digits: {default: '1.10', type: string}\n",
        "      empty: {default: '', type: string}\n",
        "      flag: {default: true, type: boolean}\n",
        "      number: {default: 7, type: number}\n",
        "      nothing: {default: null, type: string}\n",
        "      noflag: {default: null, type: boolean}\n",
        "      nonumber: {default: null, type: number}\n",
        "jobs: {a: {steps: []}}\n",
    );
    let context = json!({"event_name": "workflow_call", "event": {}});
    let task = task(workflow, context);
    let body = forgejo(&task);
    let inputs: Value = serde_json::from_str(&read(&body, "toJSON(inputs)")).unwrap();
    let expected = json!({
        "word": "from-caller", "digits": "1.10", "empty": "", "flag": true, "number": 7,
        "nothing": null, "noflag": false, "nonumber": null,
    });
    assert_eq!(inputs, expected);
    assert_eq!(read(&body, "github.event_name"), "workflow_call");
}
