//! A task becomes a job body whose parts the templates of the steps can
//! evaluate.

use openrunner_expr::JobStatus;
use openrunner_protocol::job_message::ContextData;
use openrunner_template::{Contexts, Functions, Templates};
use openrunner_worker::process::split_arguments;

use super::*;

fn job(lines: &str) -> Result<GiteaJob, JobError> {
    let mut yaml = "jobs:\n  build:\n".to_owned();
    for line in lines.lines() {
        yaml.extend(["    ", line, "\n"]);
    }
    translate(&yaml)
}

/// Gives `read` the templates with a `matrix` of `n: "7"`, `on: true` and
/// `env: {FROM: matrix}`.
fn evaluated<T>(functions: Functions, read: impl FnOnce(&Templates<'_>) -> T) -> T {
    let text = |text: &str| Some(ContextData::String(text.to_owned()));
    let env = ContextData::Dictionary(vec![("FROM".to_owned(), text("matrix"))]);
    let matrix = ContextData::Dictionary(vec![
        ("n".to_owned(), text("7")),
        ("on".to_owned(), Some(ContextData::Boolean(true))),
        ("env".to_owned(), Some(env)),
    ]);
    let contexts = Contexts::new([("matrix", Some(&matrix))]);
    read(&Templates::new(&[], &contexts, functions))
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |(key, value): &(&str, &str)| ((*key).to_owned(), (*value).to_owned());
    pairs.iter().map(own).collect()
}

/// The payload of a server, as it was recorded.
#[test]
fn a_recorded_task_becomes_a_job() {
    let task: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/gitea/post-fetchtask-200.json"
    ))
    .unwrap();
    let payload = task["response"]["body"]["task"]["workflowPayload"]
        .as_str()
        .unwrap();
    let yaml = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, payload).unwrap();
    let job = translate(std::str::from_utf8(&yaml).unwrap()).unwrap();
    assert_eq!(job.id, "many");
    assert!(job.strategy.is_some());
    assert_eq!(job.condition, "always()");
    assert_eq!(job.body.steps.len(), 1);
}

#[test]
fn the_parts_of_a_script_step_are_evaluated() {
    let job = job(concat!(
        "steps:\n",
        "- id: one\n",
        "  name: Step ${{ matrix.n }}\n",
        "  if: matrix.on\n",
        "  run: echo '${{ matrix.n }}' {x}\n",
        "  shell: bash\n",
        "  working-directory: dir\n",
        "  env: {A: 1.10, B: 'v${{ matrix.n }}'}\n",
        "  timeout-minutes: ${{ fromJSON(matrix.n) }}\n",
        "  continue-on-error: ${{ matrix.on }}\n",
    ))
    .unwrap();
    let step = &job.body.steps[0];
    assert_eq!(step.reference, StepReference::Script);
    assert_eq!(step.context_name.as_deref(), Some("one"));
    let condition = Token::new(TokenValue::Expression(step.condition.clone()));
    evaluated(Functions::Step, |templates| {
        assert_eq!(
            templates.step_inputs(step.inputs.as_ref()).unwrap(),
            owned(&[
                ("script", "echo '7' {x}"),
                ("shell", "bash"),
                ("workingDirectory", "dir"),
            ])
        );
        let env = templates.step_env(step.environment.as_ref()).unwrap();
        assert_eq!(env, owned(&[("A", "1.10"), ("B", "v7")]));
        let name = templates.step_display_name(step.display_name_token.as_ref());
        assert_eq!(name.unwrap().as_deref(), Some("Step 7"));
        let timeout = templates.step_timeout(step.timeout_in_minutes.as_ref());
        assert_eq!(timeout.unwrap(), 7);
        let go_on = templates.step_continue_on_error(step.continue_on_error.as_ref());
        assert!(go_on.unwrap());
        for (status, runs) in [(JobStatus::Success, true), (JobStatus::Failure, false)] {
            assert_eq!(templates.step_if(Some(&condition), status), Ok(runs));
        }
    });
}

#[test]
fn the_settings_of_the_job_are_evaluated() {
    let job = job(concat!(
        "env: ${{ matrix.env }}\n",
        "defaults: {run: {shell: 'sh${{ matrix.n }}'}}\n",
        "outputs: {out: 'o${{ matrix.n }}'}\n",
        "container:\n",
        "  image: node:${{ matrix.n }}\n",
        "  env: {A: 1}\n",
        "  ports: [80]\n",
        "  options:\n",
        "  cmd: [unused]\n",
        "  unknown: x\n",
        "steps: []\n",
    ))
    .unwrap();
    let body = &job.body;
    evaluated(Functions::Job, |templates| {
        let env = templates.step_env(body.environment_variables.first());
        assert_eq!(env.unwrap(), owned(&[("FROM", "matrix")]));
        let outputs = templates.job_outputs(body.job_outputs.as_ref());
        assert_eq!(outputs.unwrap(), owned(&[("out", "o7")]));
        let container = templates.job_container(body.job_container.as_ref());
        let container = container.unwrap().unwrap();
        assert_eq!(container.image, "node:7");
        assert_eq!(container.env, owned(&[("A", "1")]));
        assert_eq!(container.ports, ["80"]);
    });
    let TokenValue::Mapping(defaults) = &body.defaults[0].value else {
        panic!("{:?}", body.defaults);
    };
    let [(key, run)] = defaults.as_slice() else {
        panic!("{defaults:?}");
    };
    assert_eq!(text(key), "run");
    let run = evaluated(Functions::Job, |templates| {
        templates.job_defaults_run(Some(run))
    });
    assert_eq!(run.unwrap(), Some(owned(&[("shell", "sh7")])));
}

#[test]
fn the_arguments_of_a_service_stay_apart() {
    let job = job(concat!(
        "services:\n",
        "  db:\n",
        "    image: postgres\n",
        "    command: not used\n",
        "    cmd: [-c, 'a b', 'say \"hi\"', 'end\\', '']\n",
        "  cache: {image: redis, command: --save 1, entrypoint: run, cmd: []}\n",
        "steps: []\n",
    ))
    .unwrap();
    let services = evaluated(Functions::Job, |templates| {
        templates.job_service_containers(job.body.service_containers.as_ref(), true)
    });
    let services = services.unwrap();
    let service = |at: usize| services[at].1.as_ref().unwrap();
    let command = service(0).command.as_deref().unwrap();
    let arguments = ["-c", "a b", "say \"hi\"", "end\\", ""];
    assert_eq!(split_arguments(command), arguments);
    let command = service(1).command.as_deref().unwrap();
    assert_eq!(split_arguments(command), ["--save", "1"]);
    assert_eq!(service(1).entrypoint.as_deref(), Some("run"));
}

/// The quoting rules of a POSIX shell (section 2.2), without expansions.
#[test]
fn the_command_of_a_service_is_split_like_a_shell_command() {
    for (command, expected) in [
        ("  a\tb \n c ", vec!["a", "b", "c"]),
        ("--save '' x", vec!["--save", "", "x"]),
        ("'a b'c\"d e\"", vec!["a bcd e"]),
        (r"'a\b' a\ b \'", vec![r"a\b", "a b", "'"]),
        (r#""\"q\" \$x \n""#, vec![r#""q" $x \n"#]),
        ("a\\\nb \"c\\\nd\"", vec!["ab", "cd"]),
        ("$HOME *", vec!["$HOME", "*"]),
    ] {
        assert_eq!(words(command).unwrap(), expected, "{command:?}");
    }
    for command in ["'a", "\"a", "a\\", "\"a\\"] {
        assert_eq!(words(command), None, "{command:?}");
    }
    let result = job("services: {db: {image: x, command: \"it's\"}}\nsteps: []");
    assert!(matches!(result, Err(JobError::Command(id)) if id == "db"));
}

#[test]
fn each_form_of_uses_becomes_its_reference() {
    let repository = |name: Option<&str>, git_ref: Option<&str>, kind: &str, path: Option<&str>| {
        StepReference::Repository {
            name: name.map(str::to_owned),
            git_ref: git_ref.map(str::to_owned),
            repository_type: Some(kind.to_owned()),
            path: path.map(str::to_owned),
        }
    };
    let image = |image: &str| StepReference::ContainerRegistry {
        image: Some(image.to_owned()),
    };
    for (uses, expected) in [
        (
            "a/b@v1",
            repository(Some("a/b"), Some("v1"), "GitHub", None),
        ),
        (
            "a/b/c/d@feature/x@2",
            repository(Some("a/b"), Some("feature/x@2"), "GitHub", Some("c/d")),
        ),
        ("./x/y", repository(None, None, "self", Some("./x/y"))),
        ("$/x", repository(None, None, "selfRepository", Some("x"))),
        ("docker://alpine:3", image("alpine:3")),
    ] {
        let job = job(&format!("steps: [{{uses: '{uses}', with: {{k: v}}}}]")).unwrap();
        assert_eq!(job.body.steps[0].reference, expected, "{uses}");
        let inputs = evaluated(Functions::Step, |templates| {
            templates.step_inputs(job.body.steps[0].inputs.as_ref())
        });
        assert_eq!(inputs.unwrap(), owned(&[("k", "v")]), "{uses}");
    }
}

#[test]
fn a_uses_that_names_no_action_is_refused() {
    for uses in [
        "checkout",
        "a/b",
        "a/b@",
        "a@v1",
        "/b@v1",
        "a//c@v1",
        "../b@v1",
        "a/..@v1",
        "a/b/../../c@v1",
        "a/b/..\\..\\c@v1",
        "$/x@v1",
        "$/../x",
    ] {
        let result = job(&format!("steps: [{{uses: '{uses}'}}]"));
        assert!(
            matches!(result, Err(JobError::Uses(text)) if text == uses),
            "{uses}"
        );
    }
    for uses in ["https://git.example.com/a/b@v1", "self:a/b@v1"] {
        let result = job(&format!("steps: [{{uses: '{uses}'}}]"));
        assert!(
            matches!(result, Err(JobError::Address(text)) if text == uses),
            "{uses}"
        );
    }
}

#[test]
fn a_cmd_that_cannot_be_kept_apart_is_refused() {
    for cmd in ["one text", "['${{ matrix.n }}']", "[[a]]"] {
        let result = job(&format!(
            "services: {{db: {{image: x, cmd: {cmd}}}}}\nsteps: []"
        ));
        assert!(
            matches!(result, Err(JobError::List(id)) if id == "db"),
            "{cmd}"
        );
    }
}
