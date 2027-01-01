use std::fs;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use openrunner_protocol::github::Secret;
use openrunner_protocol::key::RsaParameters;
use tempfile::{TempDir, tempdir};

use super::*;
use crate::test_files::{is_shared, mode, set_mode};

/// One DER element (X.690 section 8.1).
fn der(tag: u8, contents: &[u8]) -> Vec<u8> {
    let length = contents.len().to_be_bytes();
    let length: Vec<u8> = length.into_iter().skip_while(|byte| *byte == 0).collect();
    let mut out = vec![tag];
    if contents.len() < 128 {
        out.push(u8::try_from(contents.len()).unwrap());
    } else {
        out.push(0x80 | u8::try_from(length.len()).unwrap());
        out.extend(length);
    }
    out.extend_from_slice(contents);
    out
}

fn integer(unsigned: &[u8]) -> Vec<u8> {
    let mut digits: Vec<u8> = unsigned.iter().copied().skip_while(|b| *b == 0).collect();
    if digits.first().is_none_or(|byte| byte & 0x80 != 0) {
        digits.insert(0, 0);
    }
    der(0x02, &digits)
}

/// `key` as the PEM text of an `RSAPrivateKey` (RFC 8017 appendix A.1.2,
/// RFC 7468 section 2).
fn pem_of(key: &RsaParameters) -> String {
    let parts = [
        &[0][..],
        &key.modulus,
        &key.exponent,
        &key.d,
        &key.p,
        &key.q,
        &key.dp,
        &key.dq,
        &key.inverse_q,
    ];
    let body: Vec<u8> = parts.into_iter().flat_map(integer).collect();
    let label = ["RSA", "PRIVATE", "KEY"].join(" ");
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        STANDARD.encode(der(0x30, &body))
    )
}

/// The key of a new App as GitHub gives it.
pub(crate) fn new_pem() -> String {
    pem_of(RunnerKey::generate().unwrap().parameters())
}

/// The App that the tests connect.
pub(crate) fn example_app() -> ConnectedApp {
    Sample::connected()
}

/// Gives the server with the data directory `data` the [`example_app`].
pub(crate) fn connect_example(data: &Path) {
    let sample = Sample::new();
    let saved = AppStore::new(data).save(&sample.registration());
    assert_eq!(saved.unwrap(), example_app());
}

/// Connects the server with the data directory `data` with the account
/// `owner` too, whose App has the number `id`.
pub(crate) fn connect_account(data: &Path, id: u64, owner: &str) {
    let app = AppRegistration {
        id,
        owner: owner.to_owned(),
        slug: format!("app-{id}"),
        ..Sample::new().registration()
    };
    assert_eq!(Apps::new(data).save(&app).unwrap().owner, owner);
}

/// The connected account with the App `id`.
pub(crate) fn account(data: &Path, id: u64) -> Account {
    let accounts = Apps::new(data).accounts().unwrap();
    let mut accounts = accounts.into_iter();
    accounts.find(|it| it.id == id.to_string()).unwrap()
}

/// What GitHub answers for the registered [`example_app`] with the key `pem`.
pub(crate) fn registered(pem: &str) -> serde_json::Value {
    serde_json::json!({
        "id": 7,
        "client_id": "Iv23liEXAMPLEexample",
        "slug": "example-app",
        "owner": { "login": "example-owner" },
        "pem": pem,
    })
}

struct Sample {
    dir: TempDir,
    store: AppStore,
    key: RunnerKey,
}

impl Sample {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        Self {
            store: AppStore::new(dir.path()),
            dir,
            key: RunnerKey::generate().unwrap(),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("github-app.json")
    }

    fn pem(&self) -> String {
        pem_of(self.key.parameters())
    }

    fn registration(&self) -> AppRegistration {
        AppRegistration {
            id: 7,
            client_id: "Iv23liEXAMPLEexample".to_owned(),
            slug: "example-app".to_owned(),
            owner: "example-owner".to_owned(),
            pem: Secret::new(self.pem()),
        }
    }

    fn connected() -> ConnectedApp {
        ConnectedApp {
            id: 7,
            client_id: "Iv23liEXAMPLEexample".to_owned(),
            slug: "example-app".to_owned(),
            owner: "example-owner".to_owned(),
        }
    }

    /// Writes `text` as the file of the App, readable by its owner alone.
    fn write(&self, text: &str) {
        files::write_private(&self.path(), text.as_bytes()).unwrap();
    }

    fn file(&self, change: impl Fn(&mut serde_json::Value)) -> String {
        let mut file = serde_json::json!({
            "id": 7,
            "client_id": "Iv23liEXAMPLEexample",
            "slug": "example-app",
            "owner": "example-owner",
            "pem": self.pem(),
        });
        change(&mut file);
        file.to_string()
    }
}

#[test]
fn a_server_without_the_file_has_no_app() {
    let sample = Sample::new();
    assert_eq!(sample.store.app().unwrap(), None);
    assert!(sample.store.key().unwrap().is_none());
}

#[test]
fn a_saved_app_is_read_back_with_its_key() {
    let sample = Sample::new();

    let saved = sample.store.save(&sample.registration()).unwrap();

    assert_eq!(saved, Sample::connected());
    assert_eq!(sample.store.app().unwrap(), Some(Sample::connected()));
    let (app, key) = sample.store.key().unwrap().unwrap();
    assert_eq!(app, Sample::connected());
    assert_eq!(key.public_key().modulus, sample.key.public_key().modulus);
}

#[test]
fn the_file_of_a_saved_app_is_for_its_owner_alone() {
    let sample = Sample::new();
    sample.store.save(&sample.registration()).unwrap();
    assert_eq!(mode(&sample.path()), 0o600);
}

#[test]
fn a_file_that_others_can_read_is_refused() {
    let sample = Sample::new();
    sample.store.save(&sample.registration()).unwrap();
    set_mode(&sample.path(), 0o644);

    assert!(matches!(
        sample.store.key(),
        Err(AppStoreError::File(file)) if is_shared(&file)
    ));
}

#[test]
fn a_second_app_is_refused_and_the_first_stays() {
    let sample = Sample::new();
    sample.store.save(&sample.registration()).unwrap();
    let before = fs::read(sample.path()).unwrap();
    let other = AppRegistration {
        id: 8,
        slug: "other-app".to_owned(),
        ..sample.registration()
    };

    assert!(matches!(
        sample.store.save(&other),
        Err(AppStoreError::Connected)
    ));
    assert_eq!(fs::read(sample.path()).unwrap(), before);
}

#[test]
fn a_file_that_holds_no_app_is_not_replaced() {
    let sample = Sample::new();
    sample.write("{}");

    assert!(matches!(
        sample.store.save(&sample.registration()),
        Err(AppStoreError::Connected)
    ));
    assert_eq!(fs::read(sample.path()).unwrap(), b"{}");
}

#[test]
fn an_answer_that_names_no_app_is_refused_and_nothing_is_written() {
    let sample = Sample::new();
    let good = || sample.registration();
    let long = "a".repeat(101);
    let named = |change: fn(&mut AppRegistration, String), name: &str| {
        let mut app = good();
        change(&mut app, name.to_owned());
        app
    };
    for name in [
        "",
        "../x",
        "a/b",
        "a b",
        "a?b",
        "a\nb",
        "..",
        "ad\u{131}",
        &long,
    ] {
        for app in [
            named(|app, name| app.slug = name, name),
            named(|app, name| app.owner = name, name),
            named(|app, name| app.client_id = name, name),
        ] {
            let result = sample.store.save(&app);
            assert!(matches!(result, Err(AppStoreError::Answer)), "{name:?}");
        }
    }
    let no_key = AppRegistration {
        pem: Secret::new("not a key".to_owned()),
        ..good()
    };
    assert!(matches!(
        sample.store.save(&no_key),
        Err(AppStoreError::Key(_))
    ));
    assert!(!sample.path().exists());
}

#[test]
fn a_file_that_is_not_the_one_of_an_app_is_refused() {
    let sample = Sample::new();
    let set = |name: &'static str, value: serde_json::Value| {
        move |file: &mut serde_json::Value| file[name] = value.clone()
    };
    let cases = [
        String::new(),
        "not json".to_owned(),
        "{}".to_owned(),
        "[]".to_owned(),
        sample.file(set("more", 1.into())),
        sample.file(set("id", "7".into())),
        sample.file(set("id", (-1).into())),
        sample.file(set("slug", "../x".into())),
        sample.file(set("owner", "a/b".into())),
        sample.file(set("client_id", "a b".into())),
        sample.file(set("pem", serde_json::Value::Null)),
    ];
    for text in cases {
        sample.write(&text);
        let result = sample.store.key();
        assert!(matches!(result, Err(AppStoreError::Broken(_))), "{text}");
    }
}

#[test]
fn a_file_with_a_broken_key_is_refused_without_showing_the_key() {
    let sample = Sample::new();
    let body = sample.pem().replacen('M', "!", 1);
    sample.write(&sample.file(|file| file["pem"] = body.clone().into()));

    let error = sample.store.key().unwrap_err();

    assert!(matches!(error, AppStoreError::Key(KeyError::NotPem)));
    let line = body.lines().nth(1).unwrap();
    assert!(!format!("{error} {error:?}").contains(line));
}

fn ids(apps: &Apps) -> Vec<String> {
    let accounts = apps.accounts().unwrap();
    accounts.into_iter().map(|account| account.id).collect()
}

/// A version that knows one App reads `github-app.json`, so the first one
/// stays there.
#[test]
fn each_account_has_its_own_app_and_the_first_stays_in_its_old_file() {
    let data = tempdir().unwrap();
    let apps = Apps::new(data.path());
    assert_eq!(ids(&apps), Vec::<String>::new());
    connect_example(data.path());
    let first = fs::read(data.path().join("github-app.json")).unwrap();
    connect_account(data.path(), 8, "example-org");

    assert_eq!(ids(&apps), ["7", "8"]);
    assert_eq!(
        fs::read(data.path().join("github-app.json")).unwrap(),
        first
    );
    assert_eq!(mode(&data.path().join("github-apps/8.json")), 0o600);
    let of = |owner: &str| apps.of_owner(owner).unwrap().map(|app| app.id);
    assert_eq!(
        (of("Example-Org"), of("example-owner"), of("nobody")),
        (Some(8), Some(7), None)
    );
}

#[test]
fn an_account_gets_no_second_app_and_an_app_cannot_take_the_place_of_another() {
    let data = tempdir().unwrap();
    let apps = Apps::new(data.path());
    connect_example(data.path());
    connect_account(data.path(), 8, "example-org");
    let file = data.path().join("github-apps/8.json");
    let before = fs::read(&file).unwrap();
    let sample = Sample::new();
    for (id, owner) in [(9, "EXAMPLE-ORG"), (9, "Example-Owner"), (8, "other")] {
        let app = AppRegistration {
            id,
            owner: owner.to_owned(),
            ..sample.registration()
        };
        let refused = apps.save(&app);
        assert!(
            matches!(refused, Err(AppStoreError::Connected)),
            "{id} {owner}"
        );
    }
    assert_eq!(ids(&apps), ["7", "8"]);
    assert_eq!(fs::read(&file).unwrap(), before);
}

/// The name goes into an address at GitHub.
#[test]
fn only_the_name_of_an_organization_that_is_not_connected_is_taken() {
    let data = tempdir().unwrap();
    let apps = Apps::new(data.path());
    connect_account(data.path(), 8, "example-org");
    for name in [None, Some("other-org"), Some("A1")] {
        apps.check_new(name).unwrap();
    }
    let long = "a".repeat(40);
    for name in [
        "", ".", "..", "a/b", "a?b", "a#b", "a%2fb", "a b", "a\nb", "a\\b", "a@b", "a:b", "a_b",
        "\u{15f}", &long,
    ] {
        let refused = apps.check_new(Some(name));
        assert!(
            matches!(refused, Err(AppStoreError::Organization)),
            "{name:?}"
        );
    }
    let connected = apps.check_new(Some("Example-Org"));
    assert!(matches!(connected, Err(AppStoreError::Connected)));
}

#[test]
fn a_server_keeps_at_most_fifty_accounts() {
    let data = tempdir().unwrap();
    let apps = Apps::new(data.path());
    connect_example(data.path());
    connect_account(data.path(), 100, "example-org");
    let file = fs::read(data.path().join("github-apps/100.json")).unwrap();
    for id in 101..149 {
        let path = data.path().join(format!("github-apps/{id}.json"));
        files::write_private(&path, &file).unwrap();
    }
    assert_eq!(ids(&apps).len(), 50);
    assert!(matches!(apps.check_new(None), Err(AppStoreError::Full)));
    let app = AppRegistration {
        id: 9,
        owner: "other".to_owned(),
        ..Sample::new().registration()
    };
    assert!(matches!(apps.save(&app), Err(AppStoreError::Full)));
    assert_eq!(ids(&apps).len(), 50);
}

/// An account that is left out would look like one without repositories.
#[test]
fn an_account_whose_file_cannot_be_used_is_still_one() {
    let data = tempdir().unwrap();
    let apps = Apps::new(data.path());
    files::write_private(&data.path().join("github-app.json"), b"{}").unwrap();
    connect_account(data.path(), 8, "example-org");
    let file = data.path().join("github-apps/8.json");
    files::write_private(&file, b"{").unwrap();
    for other in [
        "x.json",
        "8-registrations.json",
        ".json",
        "-1.json",
        "8.txt",
    ] {
        fs::write(data.path().join("github-apps").join(other), "[]").unwrap();
    }
    assert_eq!(ids(&apps), ["first", "8"]);
    for account in apps.accounts().unwrap() {
        account.store.app().unwrap_err();
    }
}

#[test]
fn a_removed_account_loses_its_key_and_leaves_its_marks_for_later() {
    for id in ["7", "8"] {
        let data = tempdir().unwrap();
        let apps = Apps::new(data.path());
        connect_example(data.path());
        connect_account(data.path(), 8, "example-org");
        let account = account(data.path(), id.parse().unwrap());
        files::write_private(&account.marks, b"[ ]").unwrap();

        for unknown in ["", "9", "first", "../7", "8-registrations"] {
            let refused = apps.remove(unknown);
            assert!(
                matches!(refused, Err(AppStoreError::Unknown)),
                "{unknown:?}"
            );
        }
        assert_eq!(ids(&apps).len(), 2);
        assert!(!apps.has_removed().unwrap());
        apps.remove(id).unwrap();

        assert!(!account.store.is_taken());
        assert_eq!(ids(&apps).len(), 1);
        assert!(apps.has_removed().unwrap());
        // A look may still write the marks.
        assert!(account.marks.exists());
        assert!(apps.settle().unwrap());
        assert!(!apps.settle().unwrap());
        assert!(!account.marks.exists());
        let removed = apps.removed().unwrap();
        assert_eq!(removed.len(), 1);
        assert_eq!(fs::read(&removed[0]).unwrap(), b"[ ]");
        assert!(apps.has_removed().unwrap());
    }
}

/// The next App must not take the marks of the one before it.
#[test]
fn an_app_that_comes_before_the_end_of_a_removal_gets_another_file() {
    let data = tempdir().unwrap();
    let apps = Apps::new(data.path());
    connect_example(data.path());
    apps.remove("7").unwrap();
    connect_account(data.path(), 8, "example-org");
    assert!(!data.path().join("github-app.json").exists());
    assert!(apps.settle().unwrap());
    assert_eq!(ids(&apps), ["8"]);
    // Without marks the file tells that an account was removed.
    assert_eq!(fs::read(&apps.removed().unwrap()[0]).unwrap(), b"[]");

    connect_example(data.path());
    assert!(data.path().join("github-app.json").exists());
}
