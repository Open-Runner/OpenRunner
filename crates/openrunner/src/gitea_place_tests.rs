//! A label picks the place of a job, and the execution mode limits it.

use super::*;
use crate::gitea_job::translate;
use ExecutionPolicy::{Auto, Container, Host};

const LABELS: [&str; 4] = [
    "metal:host",
    "ubuntu:docker://example/job:1",
    "Metal:docker://example/other:1",
    "pool:e57e18d4",
];

fn job(lines: &str) -> GiteaJob {
    let workflow = format!("jobs: {{a: {{{lines}, steps: []}}}}");
    translate(&workflow, "https://git.example.com").unwrap()
}

/// The place of `job` on a machine with or without docker.
async fn placed(
    policy: ExecutionPolicy,
    labels: &[&str],
    job: &GiteaJob,
    docker: bool,
) -> Result<(ExecutionPolicy, Option<String>), PlaceError> {
    let labels: Vec<String> = labels.iter().map(|&label| label.to_owned()).collect();
    place(policy, &labels, job, async || docker).await
}

#[tokio::test]
async fn the_label_of_a_job_picks_its_place() {
    let image = |name: &str| (Container, Some(name.to_owned()));
    for (runs_on, expected) in [
        ("metal", (Auto, None)),
        ("ubuntu", image("example/job:1")),
        ("[unknown, ubuntu]", image("example/job:1")),
        ("{labels: [ubuntu], group: x}", image("example/job:1")),
        ("{group: ubuntu}", image("example/job:1")),
        ("'pool:e57e18d4'", (Auto, None)),
        // The same case wins over the place in the list.
        ("[UBUNTU, metal]", (Auto, None)),
        ("UBUNTU", image("example/job:1")),
        ("METAL", image("example/other:1")),
    ] {
        let job = job(&format!("runs-on: {runs_on}"));
        let place = placed(Auto, &LABELS, &job, true).await;
        assert_eq!(place, Ok(expected), "{runs_on}");
    }
    let twice = ["a:host", "a:docker://example/last:1"];
    let place = placed(Auto, &twice, &job("runs-on: a"), true).await;
    assert_eq!(place, Ok(image("example/last:1")));
}

#[tokio::test]
async fn a_job_without_a_label_runs_in_a_container_where_there_is_docker() {
    for lines in [
        "runs-on: unknown",
        "name: x",
        "runs-on: '${{ matrix.os }}'",
        "runs-on: [metal, [ubuntu]]",
        "runs-on: {labels: {a: metal}}",
        "runs-on: {group: [metal]}",
    ] {
        let job = job(lines);
        for (labels, docker, expected) in [
            (LABELS.as_slice(), false, Container),
            (&["metal:host"], true, Container),
            (&["metal:host"], false, Auto),
        ] {
            let place = placed(Auto, labels, &job, docker).await;
            assert_eq!(place, Ok((expected, None)), "{lines} {labels:?}");
        }
        for policy in [Host, Container] {
            let place = placed(policy, &LABELS, &job, true).await;
            assert_eq!(place, Ok((policy, None)), "{lines}");
        }
    }
}

#[tokio::test]
async fn no_label_passes_the_limit_of_the_execution_mode() {
    let place = async |policy, lines: &str| placed(policy, &LABELS, &job(lines), true).await;
    let refused = place(Host, "runs-on: ubuntu").await;
    assert_eq!(refused, Err(PlaceError::Container("ubuntu".to_owned())));
    let refused = place(Host, "runs-on: ubuntu, container: alpine").await;
    assert_eq!(refused, Err(PlaceError::Container("ubuntu".to_owned())));
    let refused = place(Container, "runs-on: metal").await;
    assert_eq!(refused, Err(PlaceError::Host("metal".to_owned())));
    assert_eq!(place(Host, "runs-on: metal").await, Ok((Host, None)));
    let own = place(Container, "runs-on: metal, container: alpine").await;
    assert_eq!(own, Ok((Container, None)));
}

#[tokio::test]
async fn the_place_changes_only_the_settings_of_the_job() {
    let root = tempfile::tempdir().unwrap();
    let settings = Rc::new(crate::setup::tests::settings(root.path()));
    let labels = ["ubuntu:docker://example/job:1".to_owned()];
    let job = job("runs-on: ubuntu");
    let own = settle(Rc::clone(&settings), ("one", &labels), &job).await;
    let own = own.unwrap();
    assert_eq!(own.image, "example/job:1");
    assert_eq!(own.execution_policy("one"), Container);
    assert_eq!(
        own.execution_policy("two"),
        settings.execution_policy("two")
    );
    assert_ne!(settings.image, "example/job:1");
}
