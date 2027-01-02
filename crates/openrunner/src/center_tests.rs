use std::fs;

use tempfile::TempDir;

use super::*;

const MACHINE: &str = "center-host";

fn center(root: &TempDir) -> Center {
    Center::new(root.path(), MACHINE)
}

fn join(center: &Center, code: &str, name: &str) -> Result<String, CenterError> {
    let join = Join {
        code: code.to_owned(),
        name: name.to_owned(),
    };
    center.join(&join).map(|joined| joined.token)
}

fn names(center: &Center) -> Vec<String> {
    let servers = center.servers().unwrap();
    servers.into_iter().map(|server| server.name).collect()
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_code_takes_one_server_whose_token_only_the_member_has() {
    let root = TempDir::new().unwrap();
    let center = center(&root);
    let code = center.make_code().unwrap();
    let token = join(&center, &code, "build-1").unwrap();
    let id = center.servers().unwrap().remove(0).id;
    assert_eq!(center.known(&token).unwrap(), Known::Member(id));

    let again = join(&center, &code, "build-2");
    assert!(matches!(again, Err(CenterError::Code)));
    assert_eq!(names(&center), ["build-1"]);

    let file = fs::read_to_string(root.path().join(FILE)).unwrap();
    assert!(!file.contains(&token) && !file.contains(&code));
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_code_that_is_old_guessed_or_replaced_is_refused() {
    let root = TempDir::new().unwrap();
    let center = center(&root);
    let refused = |code: &str| matches!(join(&center, code, "build-1"), Err(CenterError::Code));
    assert!(refused(""), "without a code that is out");

    let replaced = center.make_code().unwrap();
    let code = center.make_code().unwrap();
    assert!(refused("") && refused("guess") && refused(&replaced));

    // Ten minutes.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(refused(&code));
    assert!(!root.path().join(FILE).exists());
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_name_that_cannot_be_used_leaves_the_code_good() {
    let root = TempDir::new().unwrap();
    let center = center(&root);
    let first = center.make_code().unwrap();
    join(&center, &first, "build-1").unwrap();
    let code = center.make_code().unwrap();
    let long = "x".repeat(65);
    for name in ["", ".hidden", "a b", "a/b", "ş", "a\n", long.as_str()] {
        let refused = join(&center, &code, name);
        assert!(matches!(refused, Err(CenterError::Name)), "{name:?}");
    }
    for name in ["BUILD-1", "Center-Host"] {
        let refused = join(&center, &code, name);
        assert!(matches!(refused, Err(CenterError::Taken)), "{name:?}");
    }
    assert_eq!(names(&center), ["build-1"]);
    join(&center, &code, "build-2").unwrap();
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_removed_member_loses_its_token_and_its_connection() {
    let root = TempDir::new().unwrap();
    let center = center(&root);
    let code = center.make_code().unwrap();
    let token = join(&center, &code, "build-1").unwrap();
    let id = center.servers().unwrap().remove(0).id;
    let (stream, _peer) = tokio::io::duplex(1024);
    let (ended, ()) = tokio::join!(center.keep(&id, stream, Pace::USUAL, &drop), async {
        assert!(center.servers().unwrap()[0].connected);
        assert!(!center.remove("unknown").unwrap());
        assert!(center.remove(&id).unwrap());
    });
    assert!(ended.is_ok(), "{ended:?}");
    // It closes what it opened only when it is told so.
    assert_eq!(center.known(&token).unwrap(), Known::Removed);
    assert_eq!(center.known("guess").unwrap(), Known::Nobody);
    assert!(!has_members(root.path()).unwrap());
    assert!(center.caller(&id).is_none());
    assert_eq!(names(&center), Vec::<String>::new());
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_new_connection_of_a_member_ends_its_old_one() {
    let root = TempDir::new().unwrap();
    let center = center(&root);
    let (old, _old_peer) = tokio::io::duplex(1024);
    let (new, new_peer) = tokio::io::duplex(1024);
    tokio::join!(
        async {
            center.keep("id", old, Pace::USUAL, &drop).await.unwrap();
            assert!(center.caller("id").is_some(), "the new one stays");
            drop(new_peer);
        },
        async {
            // The member went away without a close.
            center.keep("id", new, Pace::USUAL, &drop).await.ok();
            assert!(center.caller("id").is_none());
        },
    );
}

// The page tells of a server that is off with what is known, and since when.
#[tokio::test(flavor = "current_thread")]
async fn a_member_that_went_away_keeps_its_last_state_also_after_a_restart() {
    const ABOUT: &str = r#"{"protocol":1,"version":"1.0.0","os":"Linux","architecture":"X64"}"#;
    let root = TempDir::new().unwrap();
    let first = center(&root);
    let code = first.make_code().unwrap();
    join(&first, &code, "build-1").unwrap();
    let before = first.servers().unwrap().remove(0);
    assert_eq!((before.about, before.seen_at), (None, None));
    assert_eq!(first.named("BUILD-1").unwrap(), Some(before.id.clone()));
    assert_eq!(first.named("build-2").unwrap(), None);

    let about: About = serde_json::from_str(ABOUT).unwrap();
    first.note(&before.id, Some(&about)).unwrap();
    let (stream, peer) = tokio::io::duplex(1024);
    tokio::join!(
        async {
            // The member went away without a close.
            first
                .keep(&before.id, stream, Pace::USUAL, &drop)
                .await
                .ok();
        },
        async {
            let now = first.servers().unwrap().remove(0);
            assert!(now.connected && now.seen_at.is_none());
            drop(peer);
        }
    );
    let later = center(&root).servers().unwrap().remove(0);
    assert!(!later.connected && later.seen_at.is_some());
    assert_eq!(later.about, Some(about));
    // One that is not there leaves nothing.
    first.note("unknown", None).unwrap();
    assert_eq!(first.servers().unwrap().len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_rule_is_kept_only_for_a_member_and_when_it_is_one() {
    let root = TempDir::new().unwrap();
    let center = center(&root);
    let code = center.make_code().unwrap();
    join(&center, &code, "build-1").unwrap();
    let id = center.servers().unwrap().remove(0).id;
    let rule = || center.servers().unwrap().remove(0).rule;
    assert_eq!(rule(), Rule::All);
    assert!(center.set_rule(&id, Rule::Private {}).unwrap());
    let account = "a/b".to_owned();
    let refused = center.set_rule(&id, Rule::Account { account });
    assert!(matches!(refused, Err(CenterError::Rule)));
    assert!(!center.set_rule("unknown", Rule::All).unwrap());
    assert_eq!(rule(), Rule::Private {});
}

#[test]
fn only_a_short_plain_answer_tells_of_a_member() {
    let about = |version: &str| {
        About::of(serde_json::json!({
            "protocol": 1, "version": version, "os": "Linux", "architecture": "ARM64",
        }))
    };
    assert_eq!(
        about("1.9.1").map(|about| about.version),
        Some("1.9.1".to_owned())
    );
    let long = "1".repeat(65);
    for wrong in [long.as_str(), "1\n2", "\u{1b}[31m", "ş"] {
        assert_eq!(about(wrong), None, "{wrong:?}");
    }
    assert_eq!(About::of(Value::Null), None);
}

#[test]
fn a_member_gives_out_no_code() {
    let root = TempDir::new().unwrap();
    files::write_private(&root.path().join("center.json"), b"{}").unwrap();
    let refused = center(&root).make_code();
    assert!(matches!(refused, Err(CenterError::IsMember)));
}

#[test]
fn a_file_that_is_not_the_one_of_the_servers_is_told_and_kept() {
    let root = TempDir::new().unwrap();
    let path = root.path().join(FILE);
    files::write_private(&path, b"[]").unwrap();
    let center = center(&root);
    assert!(matches!(center.servers(), Err(CenterError::Broken(_))));
    assert!(matches!(center.known("x"), Err(CenterError::Broken(_))));
    assert_eq!(fs::read(&path).unwrap(), b"[]");
    assert!(has_members(root.path()).unwrap());
}
