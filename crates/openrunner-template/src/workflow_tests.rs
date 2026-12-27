//! What is read from a workflow with one job, and what is refused.

use super::*;

fn text(value: &str) -> TokenValue {
    TokenValue::String(value.to_owned())
}

fn expression(value: &str) -> TokenValue {
    TokenValue::Expression(value.to_owned())
}

/// The job whose lines are `lines`, each below the key of the job.
fn job(lines: &str) -> Result<WorkflowJob, ManifestError> {
    let mut yaml = "'on': push\njobs:\n  build:\n".to_owned();
    for line in lines.lines() {
        yaml.extend(["    ", line, "\n"]);
    }
    parse_workflow_job(&yaml)
}

/// The names and values of a mapping.
fn members(token: Option<&Token>) -> Vec<(TokenValue, TokenValue)> {
    let Some(TokenValue::Mapping(pairs)) = token.map(|token| &token.value) else {
        panic!("not a mapping: {token:?}");
    };
    let values = |(key, value): &(Token, Token)| (key.value.clone(), value.value.clone());
    pairs.iter().map(values).collect()
}

fn refusal(result: Result<WorkflowJob, ManifestError>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn the_cache_mode_of_the_job_wins_over_the_one_of_the_workflow() {
    let read = |workflow: &str, job: &str| {
        let yaml = format!("{workflow}\njobs:\n  build:\n    runs-on: probe\n    {job}\n");
        parse_workflow_job(&yaml)
    };
    let mode = |workflow, job| read(workflow, job).unwrap().cache_mode;
    assert_eq!(mode("cache-mode: read", "").as_deref(), Some("read"));
    let own = mode("cache-mode: read", "cache-mode: write-only");
    assert_eq!(own.as_deref(), Some("write-only"));
    assert_eq!(mode("name: x", ""), None);
    for (workflow, job) in [
        ("cache-mode: all", "cache-mode: read"),
        ("name: x", "cache-mode: ${{ vars.MODE }}"),
        ("name: x", "cache-mode: [read]"),
    ] {
        let error = refusal(read(workflow, job));
        assert!(error.contains("cache-mode"), "{error}");
    }
}

#[test]
fn a_job_and_its_steps_are_read() {
    let job = job(concat!(
        "name: many (1)\n",
        "runs-on: probe\n",
        "timeout-minutes: 5\n",
        "continue-on-error: true\n",
        "steps:\n",
        "- id: first\n",
        "  name: Say ${{ matrix.n }}\n",
        "  run: echo hi\n",
        "  shell: bash\n",
        "  working-directory: src\n",
        "- uses: actions/checkout@v7\n",
        "  with: {fetch-depth: 0}\n",
        "  timeout-minutes: ${{ inputs.limit }}\n",
    ))
    .unwrap();
    assert_eq!(
        (job.id.as_str(), &job.name.value),
        ("build", &text("many (1)"))
    );
    assert_eq!(job.timeout_minutes.unwrap().value, TokenValue::Number(5.0));
    assert_eq!(
        job.continue_on_error.unwrap().value,
        TokenValue::Boolean(true)
    );
    let [first, second] = job.steps.as_slice() else {
        panic!("{:?}", job.steps);
    };
    assert_eq!(first.id, "first");
    assert_eq!(
        first.name.as_ref().unwrap().value,
        expression("format('Say {0}', matrix.n)")
    );
    let WorkflowStepKind::Run {
        script,
        shell: Some(shell),
        working_directory: Some(directory),
    } = &first.kind
    else {
        panic!("{:?}", first.kind);
    };
    let values = [&script.value, &shell.value, &directory.value];
    assert_eq!(values, [&text("echo hi"), &text("bash"), &text("src")]);
    let WorkflowStepKind::Uses { uses, with } = &second.kind else {
        panic!("{:?}", second.kind);
    };
    assert_eq!(uses, "actions/checkout@v7");
    assert_eq!(members(with.as_ref()), [(text("fetch-depth"), text("0"))]);
    let timeout = second.timeout_minutes.as_ref().unwrap();
    assert_eq!(timeout.value, expression("inputs.limit"));
}

#[test]
fn a_job_without_a_name_is_named_by_its_id() {
    let job = job("steps: [{run: a}]").unwrap();
    assert_eq!(job.name.value, text("build"));
}

/// Read as numbers and booleans, `1.10` and `True` would reach the job as
/// `1.1` and `true`.
#[test]
fn a_value_of_env_and_with_is_the_text_that_is_written() {
    let job = job(concat!(
        "env: {A: 1.10, B: True, C: 0x10, D: 2026-03-15, E: }\n",
        "steps: [{uses: a/b@c, with: {version: 1.20}}]\n",
        "strategy: {matrix: {n: [1.10, true]}}\n",
    ))
    .unwrap();
    assert_eq!(
        members(job.env.first()),
        [
            (text("A"), text("1.10")),
            (text("B"), text("True")),
            (text("C"), text("0x10")),
            (text("D"), text("2026-03-15")),
            (text("E"), text("")),
        ]
    );
    let WorkflowStepKind::Uses { with, .. } = &job.steps[0].kind else {
        panic!("{:?}", job.steps[0].kind);
    };
    assert_eq!(members(with.as_ref()), [(text("version"), text("1.20"))]);
    // The matrix keeps the types, because expressions compare them.
    let (_, matrix) = members(job.strategy.as_ref()).remove(0);
    let (_, values) = members(Some(&Token::new(matrix))).remove(0);
    let TokenValue::Sequence(values) = values else {
        panic!("{values:?}");
    };
    let values: Vec<_> = values.into_iter().map(|value| value.value).collect();
    assert_eq!(values, [TokenValue::Number(1.1), TokenValue::Boolean(true)]);
}

#[test]
fn a_condition_without_a_status_function_needs_success() {
    for (written, read) in [
        ("", "success()"),
        ("if: github.ref == 'x'", "success() && (github.ref == 'x')"),
        ("if: ${{ matrix.n }}", "success() && (matrix.n)"),
        ("if: always()", "always()"),
        ("if: ${{ failure() || matrix.n }}", "failure() || matrix.n"),
        ("if: Cancelled()", "Cancelled()"),
        // The name of a function in a text calls nothing.
        (
            "if: github.ref == 'always()'",
            "success() && (github.ref == 'always()')",
        ),
        ("if: false", "success() && (false)"),
    ] {
        let job = job(&format!("steps: []\n{written}")).unwrap();
        assert_eq!(job.condition, read, "{written}");
    }
}

#[test]
fn the_defaults_of_the_job_win_member_by_member() {
    let yaml = concat!(
        "env: {A: one}\n",
        "defaults: {run: {shell: sh, working-directory: top}}\n",
        "jobs:\n",
        "  build:\n",
        "    env: {A: two}\n",
        "    defaults: {run: {shell: bash}}\n",
        "    steps: [{run: a}]\n",
    );
    let job = parse_workflow_job(yaml).unwrap();
    assert_eq!(
        members(job.defaults_run.as_ref()),
        [
            (text("working-directory"), text("top")),
            (text("shell"), text("bash")),
        ]
    );
    let env: Vec<_> = job.env.iter().map(|env| members(Some(env))).collect();
    let of = |value| vec![(text("A"), text(value))];
    assert_eq!(env, [of("one"), of("two")]);
}

#[test]
fn a_whole_mapping_can_be_an_expression() {
    let job = job("env: ${{ fromJSON(vars.env) }}\nsteps: []").unwrap();
    assert_eq!(job.env[0].value, expression("fromJSON(vars.env)"));
}

#[test]
fn a_step_without_an_id_gets_one_that_no_other_step_has() {
    let job = job(concat!(
        "steps:\n",
        "- run: a\n",
        "- run: b\n",
        "- {id: __run_3, run: c}\n",
        "- run: d\n",
        "- uses: actions/checkout@v7\n",
        "- uses: ./local\n",
        "- uses: docker://alpine:3\n",
    ))
    .unwrap();
    let ids: Vec<_> = job.steps.iter().map(|step| step.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "__run",
            "__run_2",
            "__run_3",
            "__run_4",
            "__actions_checkout",
            "__self",
            "__alpine_3",
        ]
    );
}

#[test]
fn aliases_and_merge_keys_are_expanded() {
    let job = parse_workflow_job(concat!(
        "x: &shared {A: one, B: one}\n",
        "y: &more {B: two, C: two}\n",
        "jobs:\n",
        "  build:\n",
        "    env: {<<: [*shared, *more], A: own}\n",
        "    steps:\n",
        "    - &step {run: a}\n",
        "    - *step\n",
    ))
    .unwrap();
    assert_eq!(
        members(job.env.first()),
        [
            (text("B"), text("one")),
            (text("C"), text("two")),
            (text("A"), text("own")),
        ]
    );
    assert_eq!(job.steps.len(), 2);
    assert_eq!(job.steps[0].kind, job.steps[1].kind);
}

#[test]
fn aliases_that_grow_past_a_limit_are_refused() {
    let mut yaml = "a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n".to_owned();
    for level in 1..10 {
        let below = vec![format!("*a{}", level - 1); 10].join(", ");
        let line = format!("a{level}: &a{level} [{below}]\n");
        yaml.push_str(&line);
    }
    yaml.push_str("jobs: {build: {steps: []}}\n");
    let refusal = refusal(parse_workflow_job(&yaml));
    assert!(refusal.contains("maximum"), "{refusal}");
}

#[test]
fn a_workflow_over_a_limit_is_refused() {
    let deep = format!("jobs: {}{}", "[".repeat(200), "]".repeat(200));
    let large = format!("jobs: {{build: {{name: {}}}}}", "x".repeat(11 << 20));
    for (yaml, part) in [(deep, "nesting depth"), (large, "size limit")] {
        let refusal = refusal(parse_workflow_job(&yaml));
        assert!(refusal.contains(part), "{refusal}");
    }
}

#[test]
fn a_workflow_that_is_no_task_is_refused() {
    for (yaml, part) in [
        ("", "expected mapping"),
        ("name: x", "holds no job"),
        ("jobs: {}", "holds no job"),
        ("jobs: {a: {steps: []}, b: {steps: []}}", "holds 2 jobs"),
        ("jobs: {a: }", "expected mapping"),
        ("jobs: {a: {uses: ./x.yml}}", "calls another workflow"),
        ("jobs: {a: {steps: {}}}", "expected sequence"),
        ("jobs: {a: {steps: [null]}}", "expected mapping"),
        ("jobs: {a: {steps: [{name: x}]}}", "needs 'run' or 'uses'"),
        (
            "jobs: {a: {steps: [{run: x, uses: a/b@c}]}}",
            "both 'run' and 'uses'",
        ),
        ("jobs: {a: {steps: [], steps: []}}", "already defined"),
        ("jobs: {a: {if: github., steps: []}}", "invalid 'if'"),
        (
            "jobs: {a: {name: '${{ unknown.x }}', steps: []}}",
            "invalid expression",
        ),
        (
            "jobs: {a: {timeout-minutes: soon, steps: []}}",
            "expected a number",
        ),
        (
            "jobs: {a: {continue-on-error: maybe, steps: []}}",
            "expected a boolean",
        ),
        ("jobs: {a: {steps: *missing}}", "YAML"),
        ("jobs: &a {a: *a}", "complete anchor"),
    ] {
        let refusal = refusal(parse_workflow_job(yaml));
        assert!(refusal.contains(part), "{yaml}: {refusal}");
    }
}
