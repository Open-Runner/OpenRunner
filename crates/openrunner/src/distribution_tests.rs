use std::path::Path;

use openrunner_testkit::TlsMock;
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::app_sync::tests::{installations, installed_in, source, tokens};
use crate::github_app::tests::{account as connected, connect_account, connect_example};

const PUBLIC: &str = "https://github.com/example-owner/public";
const PRIVATE: &str = "https://github.com/example-owner/private";
const OTHER: &str = "https://github.com/example-org/private";

/// The host of the center.
pub(crate) fn machine() -> Host {
    Host {
        default_name: "center-host".to_owned(),
        version: "3.0.0".to_owned(),
        os: "Linux".to_owned(),
        os_description: "Linux".to_owned(),
        architecture: "X64".to_owned(),
        label: "openrunner".to_owned(),
    }
}

/// GitHub lists `repositories`, each an owner, a name and whether it is
/// private.
async fn lists(tls: &TlsMock, repositories: &[(&str, &str, bool)]) {
    let one = |(owner, name, private): &(&str, &str, bool)| json!({ "name": name, "private": private, "owner": { "login": owner } });
    let list: Vec<Value> = repositories.iter().map(one).collect();
    let answer = json!({ "total_count": list.len(), "repositories": list });
    Mock::given(method("GET"))
        .and(path("/installation/repositories"))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .up_to_n_times(1)
        .mount(tls.server())
        .await;
}

/// GitHub gives a registration token for each repository, `calls` times.
async fn registration_tokens(tls: &TlsMock, calls: u64) {
    Mock::given(method("POST"))
        .and(path_regex("^/repos/.*/registration-token$"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "token": "for-tests" })))
        .expect(calls)
        .mount(tls.server())
        .await;
}

/// The center whose GitHub is `tls`.
async fn center(tls: &TlsMock, data: &Path, is_on: bool) -> Distributor {
    connect_example(data);
    installations(tls, installed_in(&[(11, "example-owner")]), 0..).await;
    tokens(tls, 11, 0..).await;
    Distributor::new(
        source(tls),
        Apps::new(data),
        Rc::new(RefCell::new(machine())),
        watch::channel(is_on).1,
    )
}

async fn three(tls: &TlsMock) {
    let repositories = [
        ("example-owner", "public", false),
        ("example-owner", "private", true),
        ("example-org", "private", true),
    ];
    lists(tls, &repositories).await;
}

fn account(account: &str) -> Rule {
    Rule::Account {
        account: account.to_owned(),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_member_gets_the_repositories_and_tokens_that_its_rule_allows() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    three(&tls).await;
    registration_tokens(&tls, 3).await;
    for (rule, allowed) in [
        (Rule::All, vec![PUBLIC, PRIVATE, OTHER]),
        (Rule::Private {}, vec![PRIVATE, OTHER]),
        (account("Example-Org"), vec![OTHER]),
        (account("nobody"), vec![]),
    ] {
        // One read of the list answers every question of a short time.
        let share = center.share(&rule, "Linux", "X64", 3).await.unwrap();
        assert_eq!(share.repositories, allowed, "{rule:?}");
        assert!(share.has_app && share.is_installed);
        for url in [
            PUBLIC,
            PRIVATE,
            OTHER,
            "https://github.com/example-owner/unknown",
        ] {
            let token = center.token_for(&rule, url).await;
            assert_eq!(token.is_ok(), allowed.contains(&url), "{rule:?} {url}");
        }
    }
}

// The owner chose it: the label leads the jobs that name no system.
#[tokio::test(flavor = "current_thread")]
async fn only_a_member_of_the_kind_of_the_center_gets_its_label() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    three(&tls).await;
    for (os, architecture, label) in [
        ("Linux", "X64", Some("openrunner".to_owned())),
        ("Linux", "ARM64", None),
        ("Windows", "X64", None),
        ("macOS", "ARM64", None),
    ] {
        let share = center.share(&Rule::All, os, architecture, 3).await.unwrap();
        assert_eq!(share.label, label, "{os} {architecture}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_changed_list_is_told_to_the_members_and_an_unchanged_one_is_not() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    let mut changes = center.changes();
    let one = ("example-owner", "public", false);
    for (list, is_news) in [
        (vec![one], true),
        (vec![one], false),
        // It became private, which can change what a rule allows.
        (vec![("example-owner", "public", true)], true),
        (vec![], true),
    ] {
        lists(&tls, &list).await;
        center.read_now(&connected(data.path(), 7)).await.unwrap();
        assert_eq!(changes.has_changed().unwrap(), is_news, "{list:?}");
        changes.borrow_and_update();
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_center_that_does_not_sync_or_cannot_read_gives_no_list() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let off = center(&tls, data.path(), false).await;
    three(&tls).await;
    registration_tokens(&tls, 0).await;
    assert!(off.share(&Rule::All, "Linux", "X64", 3).await.is_err());
    assert!(off.token_for(&Rule::All, PUBLIC).await.is_err());

    // GitHub lists nothing here, so the read fails.
    let broken = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&broken, data.path(), true).await;
    assert!(center.share(&Rule::All, "Linux", "X64", 3).await.is_err());
}

/// A read for each addition would send hundreds of requests for a new App.
#[tokio::test(flavor = "current_thread")]
async fn the_tokens_of_many_additions_need_one_read_of_the_list() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    // GitHub answers one read.
    three(&tls).await;
    registration_tokens(&tls, 2).await;
    center.read_now(&connected(data.path(), 7)).await.unwrap();
    center.recent.lock().await.get_mut("7").unwrap().at -= RECENT * 2;
    for url in [PUBLIC, PRIVATE, PRIVATE] {
        center.token_for(&Rule::All, url).await.unwrap();
    }
    // A member that asks for its repositories gets no list of that age.
    assert!(center.share(&Rule::All, "Linux", "X64", 3).await.is_err());
}

#[test]
fn a_rule_is_read_only_as_one_of_the_three() {
    let read = |value: Value| serde_json::from_value::<Rule>(value).ok();
    assert_eq!(read(json!({ "kind": "all" })), Some(Rule::All));
    assert_eq!(read(json!({ "kind": "private" })), Some(Rule::Private {}));
    let one = read(json!({ "kind": "account", "account": "example-org" })).unwrap();
    assert!(one.is_valid());
    for wrong in [
        json!({}),
        json!({ "kind": "none" }),
        json!({ "kind": "account" }),
    ] {
        assert_eq!(read(wrong.clone()), None, "{wrong}");
    }
    let long = "x".repeat(101);
    for wrong in ["", "a/b", "a b", "ş", long.as_str()] {
        assert!(!account(wrong).is_valid(), "{wrong:?}");
    }
}

/// The center of two accounts; each of them has its own App.
async fn of_two(tls: &TlsMock, data: &Path) -> Distributor {
    let center = center(tls, data, true).await;
    connect_account(data, 8, "example-org");
    tls.server().reset().await;
    let both = installed_in(&[(11, "example-owner"), (12, "example-org")]);
    installations(tls, both, 0..).await;
    tokens(tls, 11, 0..).await;
    tokens(tls, 12, 0..).await;
    center
}

#[tokio::test(flavor = "current_thread")]
async fn a_member_gets_the_repositories_of_every_account() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = of_two(&tls, data.path()).await;
    lists(&tls, &[("example-owner", "public", false)]).await;
    lists(&tls, &[("example-org", "private", true)]).await;
    registration_tokens(&tls, 2).await;
    let share = center.share(&Rule::All, "Linux", "X64", 2).await.unwrap();
    let mut urls = share.repositories;
    urls.sort_unstable();
    assert_eq!(urls, [OTHER, PUBLIC]);
    for url in [OTHER, PUBLIC] {
        center.token_for(&Rule::All, url).await.unwrap();
    }
}

/// A list without the repositories of one account closes its registrations
/// on every member.
#[tokio::test(flavor = "current_thread")]
async fn one_account_that_cannot_be_read_gives_the_members_no_list() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = of_two(&tls, data.path()).await;
    // GitHub answers for one of the two.
    lists(&tls, &[("example-owner", "public", false)]).await;
    assert!(center.share(&Rule::All, "Linux", "X64", 9).await.is_err());

    // A file that holds no App is an account that cannot be read too.
    lists(&tls, &[("example-org", "private", true)]).await;
    center.share(&Rule::All, "Linux", "X64", 9).await.unwrap();
    crate::files::write_private(&data.path().join("github-apps/8.json"), b"{").unwrap();
    for recent in center.recent.lock().await.values_mut() {
        recent.at -= RECENT * 2;
    }
    lists(&tls, &[("example-owner", "public", false)]).await;
    assert!(center.share(&Rule::All, "Linux", "X64", 9).await.is_err());
}

/// A member closes nothing for a center without an App, so the center must
/// tell of an account that was removed.
#[tokio::test(flavor = "current_thread")]
async fn a_center_without_its_last_account_gives_an_empty_list() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    let apps = Apps::new(data.path());
    let share = async || {
        let share = center.share(&Rule::All, "Linux", "X64", 9).await.unwrap();
        (share.has_app, share.repositories)
    };
    // The file was taken away by hand: nothing tells that this is meant.
    let file = data.path().join("github-app.json");
    std::fs::rename(&file, data.path().join("away")).unwrap();
    assert_eq!(share().await, (false, vec![]));
    std::fs::rename(data.path().join("away"), &file).unwrap();

    apps.remove("7").unwrap();
    assert_eq!(share().await, (true, vec![]));
    apps.settle().unwrap();
    assert_eq!(share().await, (true, vec![]));
}

/// A member whose file of marks is too long reads it no more.
#[tokio::test(flavor = "current_thread")]
async fn a_member_gets_no_more_repositories_than_it_can_keep() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    three(&tls).await;
    let asked = center.share(&Rule::All, "Linux", "X64", 2).await;
    assert!(asked.unwrap_err().contains("can keep 2 repositories"));
    // Its rule gives it fewer.
    let rule = Rule::Private {};
    assert!(center.share(&rule, "Linux", "X64", 2).await.is_ok());
}

/// GitHub leads from the repository `old` of `example-owner` to the private
/// one, `calls` times.
async fn renamed(tls: &TlsMock, old: &str, calls: u64) {
    let found =
        json!({ "name": "private", "private": true, "owner": { "login": "example-owner" } });
    Mock::given(method("GET"))
        .and(path(format!("/repos/example-owner/{old}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(found))
        .expect(calls)
        .mount(tls.server())
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_member_learns_only_the_new_names_that_its_rule_allows() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    three(&tls).await;
    // The answer is kept, because every look of a member asks for it.
    renamed(&tls, "old", 1).await;
    let old = "https://github.com/example-owner/old";
    for (rule, expected) in [
        (Rule::All, Some(PRIVATE)),
        (Rule::Private {}, Some(PRIVATE)),
        (account("example-org"), None),
    ] {
        let present = center.present_for(&rule, old).await.unwrap();
        let present = present.as_ref().map(GitHubUrl::as_str);
        assert_eq!(present, expected, "{rule:?}");
    }
    for text in [
        "",
        "https://example.com/a/b",
        "https://github.com/example-org",
    ] {
        assert!(center.present_for(&Rule::All, text).await.is_err());
    }
}

/// A repository can get one more name within the hour.
#[tokio::test(flavor = "current_thread")]
async fn a_new_name_that_is_listed_no_more_is_asked_for_again() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    let owner = connected(data.path(), 7);
    let old = GitHubUrl::parse("https://github.com/example-owner/old").unwrap();
    renamed(&tls, "old", 2).await;
    lists(&tls, &[("example-owner", "private", true)]).await;
    for _ in 0..2 {
        let present = center.present(&owner, &old).await.unwrap().unwrap();
        assert_eq!(present.as_str(), PRIVATE);
    }
    lists(&tls, &[("example-owner", "newest", true)]).await;
    center.read_now(&owner).await.unwrap();
    center.present(&owner, &old).await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn a_center_that_gets_no_name_from_github_says_so() {
    let tls = TlsMock::start().await;
    let data = TempDir::new().unwrap();
    let center = center(&tls, data.path(), true).await;
    three(&tls).await;
    Mock::given(path("/repos/example-owner/old"))
        .respond_with(ResponseTemplate::new(503))
        .mount(tls.server())
        .await;
    let old = "https://github.com/example-owner/old";
    assert!(center.present_for(&Rule::All, old).await.is_err());
}
