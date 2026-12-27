use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;

/// A value planted in the file; no error may hold it.
const PLANTED: &str = "planted-secret-value";

/// A registration for the repository `example/web`.
pub(crate) fn gitea_registration() -> GiteaRegistration {
    GiteaRegistration {
        server_type: ServerType::Gitea,
        server_url: "https://gitea.example.com".to_owned(),
        scope: Some("example/web".to_owned()),
        id: 7,
        name: "example-runner".to_owned(),
        identity: Identity {
            uuid: "00000000-0000-4000-8000-000000000007".to_owned(),
            token: Secret::new("fake-runner-token".to_owned()),
        },
        labels: vec!["ubuntu-latest:docker://example/job:1".to_owned()],
        ephemeral: false,
        access: Access::default(),
    }
}

/// Authorities for tests that connect to nothing: valid PEM without a real
/// certificate in it.
pub(crate) fn roots() -> Roots {
    let pem = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    Roots::parse(pem.as_bytes()).unwrap()
}

#[test]
fn what_was_permitted_is_kept_with_the_registration() {
    let dir = TempDir::new().unwrap();
    let registration = GiteaRegistration {
        server_url: "http://gitea.example.com".to_owned(),
        access: Access {
            allow_http: true,
            roots: Some(roots()),
        },
        ..gitea_registration()
    };
    save(dir.path(), &registration).unwrap();
    assert_eq!(load(dir.path()).unwrap(), registration);
}

/// The permission is the owner's to give, not the address's.
#[test]
fn a_file_with_an_address_or_authorities_that_are_not_permitted_is_refused() {
    for (key, value) in [
        ("serverUrl", json!("http://gitea.example.com")),
        ("caCertificates", json!("")),
        ("caCertificates", json!(PLANTED)),
        ("allowHttp", json!("yes")),
    ] {
        let mut file = file();
        file[key] = value;
        let error = loaded(&file.to_string()).unwrap_err().to_string();
        assert!(!error.contains(PLANTED), "{key}: {error}");
    }
}

/// The file of [`gitea_registration`], with its token replaced.
fn file() -> Value {
    json!({
        "serverType": "gitea",
        "serverUrl": "https://gitea.example.com",
        "scope": "example/web",
        "id": 7,
        "name": "example-runner",
        "uuid": "00000000-0000-4000-8000-000000000007",
        "token": PLANTED,
        "labels": ["ubuntu-latest:docker://example/job:1"],
        "ephemeral": false,
    })
}

fn loaded(text: &str) -> Result<GiteaRegistration, RegistrationError> {
    let dir = TempDir::new().unwrap();
    files::write_sealed(&dir.path().join(GITEA_FILE), text.as_bytes()).unwrap();
    load(dir.path())
}

#[test]
fn a_saved_registration_is_read_back() {
    let dir = TempDir::new().unwrap();
    let whole_server = GiteaRegistration {
        scope: None,
        ephemeral: true,
        ..gitea_registration()
    };
    for registration in [gitea_registration(), whole_server] {
        save(dir.path(), &registration).unwrap();
        assert_eq!(load(dir.path()).unwrap(), registration);
    }
}

#[cfg(unix)]
#[test]
fn the_file_is_private_and_a_shared_one_is_refused() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    save(dir.path(), &gitea_registration()).unwrap();
    let path = dir.path().join(GITEA_FILE);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        load(dir.path()),
        Err(RegistrationError::File(files::FileError::Shared { .. }))
    ));
}

#[test]
fn a_member_of_a_later_version_is_passed_over() {
    let mut file = file();
    file["later"] = json!({ "a": 1 });
    assert_eq!(loaded(&file.to_string()).unwrap().id, 7);
}

#[test]
fn a_file_without_a_needed_value_is_refused_without_quoting_the_token() {
    for (key, value) in [
        ("serverType", json!("other")),
        ("serverUrl", json!("http://gitea.example.com")),
        (
            "serverUrl",
            json!("https://a:planted-secret-value@gitea.example.com"),
        ),
        ("serverUrl", json!("https://gitea.example.com/")),
        ("scope", json!("a/b/c")),
        ("scope", json!("../admin")),
        ("id", json!(0)),
        ("id", json!(PLANTED)),
        ("name", json!(" ")),
        ("uuid", json!("")),
        ("token", json!("")),
        ("token", Value::Null),
        ("labels", json!(PLANTED)),
        ("labels", json!([format!("{PLANTED}:docker://")])),
    ] {
        let mut file = file();
        file[key] = value;
        let error = loaded(&file.to_string()).unwrap_err();
        assert!(!format!("{error} {error:?}").contains(PLANTED), "{key}");
    }
    let cut = format!("{{\"token\": \"{PLANTED}");
    let error = loaded(&cut).unwrap_err();
    assert!(!format!("{error} {error:?}").contains(PLANTED));
}

#[test]
fn the_address_holds_the_scope() {
    let mut registration = gitea_registration();
    assert_eq!(registration.url(), "https://gitea.example.com/example/web");
    registration.scope = None;
    assert_eq!(registration.url(), "https://gitea.example.com");
}

#[test]
fn a_directory_with_both_kinds_is_refused() {
    let dir = TempDir::new().unwrap();
    assert!(!is_in(dir.path()).unwrap());
    save(dir.path(), &gitea_registration()).unwrap();
    assert!(is_in(dir.path()).unwrap());
    files::write_private(&dir.path().join(RUNNER_FILE), b"{}").unwrap();
    assert!(matches!(
        is_in(dir.path()),
        Err(RegistrationError::Invalid { .. })
    ));
}
