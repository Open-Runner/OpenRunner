use serde_json::json;

use super::*;

const SERVER: &str = "https://gitea.example.com";
const MAIN: &str = "refs/heads/example";
const NEXT: &str = "refs/heads/example-next";
const PULL: &str = "refs/pull/1234/head";

fn context(event_name: &str, git_ref: &str, base: &str, event: &Value) -> Map<String, Value> {
    let context = json!({
        "event_name": event_name,
        "ref": git_ref,
        "base_ref": base,
        "repository": "example-user/example-repo",
        "event": event,
    });
    context.as_object().unwrap().clone()
}

fn caches(context: &Map<String, Value>, wanted: Option<&str>) -> CacheUse {
    CacheUse::of(SERVER, context, wanted).unwrap()
}

/// An event in a repository with a default branch.
fn event(number: Option<u32>) -> Value {
    json!({ "number": number, "repository": { "default_branch": "example" } })
}

#[test]
fn a_job_uses_the_caches_of_its_ref_its_base_and_the_default_branch() {
    let of_pull = [PULL, NEXT, MAIN].as_slice();
    let of_main = [MAIN, MAIN].as_slice();
    let next = "example-next";
    for (name, git_ref, base, readable, writable) in [
        ("push", MAIN, "", of_main, Some(MAIN)),
        ("push", NEXT, "", &[NEXT, MAIN], Some(NEXT)),
        ("schedule", MAIN, "", of_main, Some(MAIN)),
        (
            "pull_request",
            "refs/pull/1234/merge",
            next,
            of_pull,
            Some(PULL),
        ),
        // A review names the default branch as its ref.
        ("pull_request_review", MAIN, next, of_pull, Some(PULL)),
        // These run on the default branch with what a stranger sent.
        ("pull_request_target", MAIN, next, &[MAIN, NEXT, MAIN], None),
        ("issue_comment", MAIN, "", of_main, None),
        ("issue_comment", NEXT, "", &[NEXT, MAIN], Some(NEXT)),
    ] {
        let context = context(name, git_ref, base, &event(Some(1234)));
        let caches = caches(&context, None);
        let mode = if writable.is_some() { "write" } else { "read" };
        assert_eq!(caches.mode, mode, "{name} {git_ref}");
        let repository = caches.access.repository().to_owned();
        let readable = readable.iter().copied().map(str::to_owned).collect();
        let writable = writable.map(str::to_owned);
        let expected = Access::new(repository, readable, writable, "write");
        assert_eq!(caches.access, expected, "{name} {git_ref}");
    }
}

#[test]
fn the_mode_of_the_workflow_wins() {
    let context = context("issue_comment", MAIN, "", &event(None));
    assert_eq!(caches(&context, None).mode, "read");
    for mode in ["read", "write", "write-only", "none"] {
        assert_eq!(caches(&context, Some(mode)).mode, mode);
    }
}

/// The text of the server gives the name of a directory, and a number is the
/// name of a repository on GitHub.
#[test]
fn no_two_repositories_and_no_two_servers_share_their_caches() {
    let mut seen = Vec::new();
    for (server, repository) in [
        (SERVER, "a/b"),
        (SERVER, "a/c"),
        ("https://other.example.com", "a/b"),
        (SERVER, "../../a"),
        (SERVER, "/etc"),
        (SERVER, "42"),
    ] {
        let mut context = context("push", MAIN, "", &event(None));
        context.insert("repository".to_owned(), json!(repository));
        let caches = CacheUse::of(server, &context, None).unwrap();
        let directory = caches.access.repository().to_owned();
        let digits = directory.strip_prefix('+').unwrap();
        assert!(digits.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!seen.contains(&directory), "{repository}");
        seen.push(directory);
    }
    let mut context = context("push", MAIN, "", &event(None));
    context.remove("repository");
    assert!(CacheUse::of(SERVER, &context, None).is_err());
}

#[test]
fn a_job_without_a_ref_writes_nothing() {
    let caches = caches(&context("push", "", "", &event(None)), None);
    let repository = caches.access.repository().to_owned();
    let expected = Access::new(repository, vec![MAIN.to_owned()], None, "write");
    assert_eq!(caches.access, expected);
}
