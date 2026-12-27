//! What a program of a job finds in its environment about its own server.

use openrunner_protocol::gitea_access::Access;
use tempfile::TempDir;

use super::*;
use crate::gitea_registration::tests::{gitea_registration, roots};

const FILE: &str = "/externals/authorities/web.pem";

fn own(roots: Option<Roots>, externals: &Path) -> OwnServer {
    let registration = GiteaRegistration {
        server_url: "https://gitea.example.com:3000/git".to_owned(),
        access: Access {
            allow_http: false,
            roots,
        },
        ..gitea_registration()
    };
    OwnServer::new(Client::new(), &registration, "web", externals).unwrap()
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    pairs.iter().map(owned).collect()
}

fn value(env: &[(String, String)], name: &str) -> String {
    EnvNames::HOST.get(env, name).unwrap_or_default()
}

#[test]
fn the_file_is_there_for_every_user_and_only_when_there_are_authorities() {
    let root = TempDir::new().unwrap();
    assert_eq!(own(None, root.path()).file(root.path()), None);
    let settings = own(None, root.path()).git_settings(root.path());
    assert_eq!(settings, pairs(&[]));
    assert!(root.path().read_dir().unwrap().next().is_none());

    let file = own(Some(roots()), root.path()).file(root.path()).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), roots().to_pem());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }
}

#[test]
fn an_authority_that_the_job_names_itself_stays() {
    let root = TempDir::new().unwrap();
    let own = own(Some(roots()), root.path());
    let (given, empty) = (
        pairs(&[("NODE_EXTRA_CA_CERTS", "/mine.pem")]),
        pairs(&[("NODE_EXTRA_CA_CERTS", "")]),
    );
    for (outer, env, expected) in [
        (vec![], vec![], FILE),
        (vec![], empty.clone(), FILE),
        (empty, vec![], FILE),
        (vec![], given.clone(), "/mine.pem"),
        (given, vec![], ""),
    ] {
        let mut env = env;
        add_trust(&own, FILE, &outer, &mut env);
        assert_eq!(value(&env, "NODE_EXTRA_CA_CERTS"), expected);
    }
}

#[test]
fn the_git_settings_of_the_job_stay_before_the_ones_for_the_server() {
    let root = TempDir::new().unwrap();
    let own = own(Some(roots()), root.path());
    let given = pairs(&[
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "user.name"),
        ("GIT_CONFIG_VALUE_0", "x"),
    ]);
    let mut env = given.clone();
    add_trust(&own, FILE, &[], &mut env);
    assert_eq!(value(&env, "GIT_CONFIG_COUNT"), "3");
    assert_eq!(value(&env, "GIT_CONFIG_KEY_0"), "user.name");
    let key = "http.https://gitea.example.com:3000/.sslCAInfo";
    assert_eq!(value(&env, "GIT_CONFIG_KEY_1"), key);
    assert_eq!(value(&env, "GIT_CONFIG_VALUE_1"), FILE);

    // They can come from outside the step too.
    let mut env = Vec::new();
    add_trust(&own, FILE, &given, &mut env);
    assert_eq!(value(&env, "GIT_CONFIG_COUNT"), "3");
    assert_eq!(value(&env, "GIT_CONFIG_KEY_1"), key);

    // Git refuses such a number, and its error is the one the job must see.
    let mut env = pairs(&[("GIT_CONFIG_COUNT", "many")]);
    add_trust(&own, FILE, &[], &mut env);
    assert_eq!(value(&env, "GIT_CONFIG_COUNT"), "many");
}

#[test]
fn a_program_in_a_container_has_the_variables_of_the_container() {
    let mut container = JobContainer::for_translations(Vec::new());
    container.env = vec!["A=b=c".to_owned()];
    let host = pairs(&[("HOST", "x")]);
    assert_eq!(outer_env(Some(&container), &host), pairs(&[("A", "b=c")]));
    assert_eq!(outer_env(None, &host), host);
}
