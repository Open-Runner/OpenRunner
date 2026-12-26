//! Every form of `uses` names one server, repository and ref, or is refused.

use super::*;

const OWN: &str = "https://git.example.com";

fn action(server: Option<&str>, name: &str, git_ref: &str, path: Option<&str>) -> ActionReference {
    ActionReference {
        server: server.map(str::to_owned),
        name_with_owner: name.to_owned(),
        git_ref: git_ref.to_owned(),
        path: path.map(str::to_owned),
    }
}

#[test]
fn an_action_is_found_on_the_server_that_its_uses_names() {
    let other = "https://other.example.com:8443";
    for (uses, expected) in [
        ("a/b@v1", action(None, "a/b", "v1", None)),
        ("self:a/b/c@v1", action(Some(OWN), "a/b", "v1", Some("c"))),
        (
            "https://other.example.com:8443/a/.b/c/d@feature/x",
            action(Some(other), "a/.b", "feature/x", Some("c/d")),
        ),
        (
            "http://plain.example.com/a/b@v1",
            action(Some("http://plain.example.com"), "a/b", "v1", None),
        ),
        (
            "ssh://git@other.example.com/a/b@v1",
            action(Some("ssh://git@other.example.com"), "a/b", "v1", None),
        ),
    ] {
        assert_eq!(remote(uses, OWN), Ok(expected), "{uses}");
    }
}

#[test]
fn a_uses_that_could_leave_its_directory_or_its_server_is_refused() {
    for uses in [
        "https://other.example.com",
        "https:///a/b@v1",
        "https://other.example.com/a@v1",
        "https://other.example.com/a/b",
        "https://other.example.com?x/a/b@v1",
        "file:///a/b@v1",
        "ext://sh/a/b@v1",
        "ssh://-oProxyCommand=x/a/b@v1",
        "ssh://git@-oProxyCommand/a/b@v1",
        "self:../b@v1",
        "self:a/b/../c@v1",
        "a/b@../../x",
        "a/b@v1/../../x",
        "a/b@/v1",
        "a/b@v1/",
        "a/b@.git",
        "a/b@v 1",
        "a/b@v\n1",
        "a/b@v:1",
        "a/b@v\\1",
        "a/b@v?x",
        "a%2f../b@v1",
        "+a/b@v1",
    ] {
        let refused = Err(UsesError::Malformed(uses.to_owned()));
        assert_eq!(remote(uses, OWN), refused, "{uses}");
    }
}

#[test]
fn a_password_in_a_uses_is_refused_without_repeating_it() {
    for uses in [
        "https://user:hunter2@other.example.com/a/b@v1",
        "https://hunter2@other.example.com/a/b@v1",
        "ssh://git:hunter2@other.example.com/a/b@v1",
        "https://user:hunter2@other.example.com",
    ] {
        let error = remote(uses, OWN).unwrap_err();
        assert_eq!(error, UsesError::Credentials, "{uses}");
        assert!(!error.to_string().contains("hunter2"));
    }
}

#[test]
fn each_server_has_a_directory_that_no_owner_can_have() {
    let own = server_directory(OWN);
    assert_eq!(own, server_directory("https://GIT.example.com"));
    assert_ne!(own, server_directory("http://git.example.com"));
    assert_ne!(own, server_directory("https://other.example.com"));
    assert!(remote(&format!("{own}/b@v1"), OWN).is_err());
}
