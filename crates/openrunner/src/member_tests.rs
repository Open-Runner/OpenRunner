use std::fs;

use openrunner_protocol::http::upgrade_builder;
use openrunner_testkit::{TlsMock, WsAnswer, WsServer};
use tempfile::TempDir;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;
use crate::password::tests::Console;

const CODE: &str = "synthetic-code";
const TOKEN: &str = "synthetic-member-token";

/// Waits that let a test see several connections.
const SHORT: Waits = Waits {
    look: Duration::from_millis(5),
    first: Duration::from_millis(5),
    longest: Duration::from_millis(20),
};

type Is = fn(&MemberError) -> bool;

struct Nothing;

impl Serve for Nothing {
    fn serve(&self, _name: &str, _body: Value) -> impl Future<Output = Answer> {
        std::future::ready(Err(UNKNOWN_CALL.to_owned()))
    }
}

/// A center that gives `answer` to a join with [`CODE`] as `build-1`.
async fn center(answer: ResponseTemplate) -> TlsMock {
    let tls = TlsMock::start().await;
    Mock::given(method("POST"))
        .and(path("/api/member/join"))
        .and(body_json(json!({ "code": CODE, "name": "build-1" })))
        .respond_with(answer)
        .mount(tls.server())
        .await;
    tls
}

async fn try_join(tls: &TlsMock, root: &TempDir) -> (Result<(), MemberError>, String) {
    let mut terminal = Console::with(&[CODE]);
    let client = tls.trusting_client();
    let address = tls.url("/");
    let joined = join(&client, root.path(), &address, "build-1", &mut terminal).await;
    (joined, terminal.output().to_owned())
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_keeps_the_center_and_shows_no_secret() {
    let tls = center(ResponseTemplate::new(200).set_body_json(json!({ "token": TOKEN }))).await;
    let root = TempDir::new().unwrap();
    let (joined, output) = try_join(&tls, &root).await;
    joined.unwrap();
    assert!(
        !output.contains(CODE) && !output.contains(TOKEN),
        "{output}"
    );
    let center = Membership::new(root.path()).read().unwrap().unwrap();
    assert_eq!(format!("{}/", center.url), tls.url("/"));
    assert_eq!(center.token.expose(), TOKEN);
    assert_eq!(center.name, "build-1");

    let (again, _) = try_join(&tls, &root).await;
    assert!(matches!(again, Err(MemberError::Joined)), "{again:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_refused_join_tells_why_and_writes_nothing() {
    let refused = |status: u16, code: &str| {
        ResponseTemplate::new(status).set_body_json(json!({ "error": code }))
    };
    let cases: [(ResponseTemplate, Is); 7] = [
        // What a version without these paths answers.
        (refused(403, "wrong_origin"), |e| {
            matches!(e, MemberError::Answer)
        }),
        (refused(401, "wrong_code"), |e| {
            matches!(e, MemberError::Code)
        }),
        (refused(422, "invalid_name"), |e| {
            matches!(e, MemberError::Name(_))
        }),
        (refused(409, "name_taken"), |e| {
            matches!(e, MemberError::Taken(_))
        }),
        (refused(500, "internal"), |e| {
            matches!(e, MemberError::Refused(_))
        }),
        (ResponseTemplate::new(200).set_body_string("<html>"), |e| {
            matches!(e, MemberError::Answer)
        }),
        (
            ResponseTemplate::new(200)
                .set_body_json(json!({ "token": TOKEN, "more": "x".repeat(ANSWER_BYTES) })),
            |e| matches!(e, MemberError::Answer),
        ),
    ];
    for (index, (answer, is_expected)) in cases.into_iter().enumerate() {
        let tls = center(answer).await;
        let root = TempDir::new().unwrap();
        let error = try_join(&tls, &root).await.0.unwrap_err();
        assert!(is_expected(&error), "case {index}: {error:?}");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_address_without_https_gets_no_code() {
    let root = TempDir::new().unwrap();
    for address in [
        "http://center.example.com",
        "center.example.com",
        "https://center.example.com/x",
    ] {
        let mut terminal = Console::with(&[CODE]);
        let client = upgrade_builder().build().unwrap();
        let joined = join(&client, root.path(), address, "build-1", &mut terminal).await;
        assert!(matches!(joined, Err(MemberError::Address(_))), "{address}");
        assert_eq!(terminal.output(), "", "{address}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_with_members_cannot_join_a_center() {
    let tls = center(ResponseTemplate::new(200).set_body_json(json!({ "token": TOKEN }))).await;
    let root = TempDir::new().unwrap();
    let own = center::Center::new(root.path(), "center-host");
    let code = own.make_code().unwrap();
    let name = "build-9".to_owned();
    own.join(&Join { code, name }).unwrap();
    let (joined, _) = try_join(&tls, &root).await;
    assert!(matches!(joined, Err(MemberError::IsCenter)), "{joined:?}");
    assert!(!Membership::new(root.path()).is_taken());
}

/// The server of a new directory that belongs to the center `tls`.
fn member(tls: &TlsMock) -> TempDir {
    let root = TempDir::new().unwrap();
    let url = tls.url("/");
    let url = url.trim_end_matches('/');
    let membership = Membership::new(root.path());
    membership.save(url, "build-1", TOKEN.to_owned()).unwrap();
    root
}

/// The center answers `verb` on `at` for the token of the member.
async fn answers(tls: &TlsMock, verb: &str, at: &str, answer: ResponseTemplate) {
    let bearer = format!("Bearer {TOKEN}");
    Mock::given(method(verb))
        .and(path(at))
        .and(header("authorization", bearer))
        .respond_with(answer)
        .mount(tls.server())
        .await;
}

// The registrations of the center close when the file is gone. A proxy in
// front of the center and a center that lost its files answer 401 too.
#[tokio::test(flavor = "current_thread")]
async fn only_the_word_of_the_center_ends_the_membership() {
    let refused = |code: &str| ResponseTemplate::new(401).set_body_json(json!({ "error": code }));
    for (answer, stays) in [
        (refused("removed"), false),
        (refused("no_member"), true),
        (ResponseTemplate::new(401).set_body_string("<html>"), true),
        (ResponseTemplate::new(502), true),
    ] {
        let tls = TlsMock::start().await;
        answers(&tls, "GET", "/api/member/link", answer).await;
        let root = member(&tls);
        let terminal = Rc::new(RefCell::new(Console::default()));
        let attached = Rc::new(Attached::new(root.path()));
        let following_asked = Rc::clone(&attached.asked);
        let following = Following {
            attached,
            client: tls.trusting(upgrade_builder()).build().unwrap(),
            served: Nothing,
            waits: SHORT,
        };
        let follow = following.follow(&terminal);
        // Long enough for several tries.
        let followed = tokio::time::timeout(Duration::from_millis(400), follow).await;
        assert!(followed.is_err());
        let errors = terminal.borrow().errors.concat();
        assert!(errors.contains("No connection to the center"), "{errors}");
        assert_eq!(Membership::new(root.path()).is_taken(), stays, "{errors}");
        // The registrations of the center close at once and not at the next look.
        let asked = following_asked.notified();
        let asked = tokio::time::timeout(Duration::from_millis(1), asked).await;
        assert_eq!(asked.is_err(), stays);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_server_leaves_also_when_the_center_does_not_hear_it() {
    for (status, is_told) in [(200, true), (500, false)] {
        let tls = TlsMock::start().await;
        let answer = ResponseTemplate::new(status).set_body_json(json!({}));
        answers(&tls, "POST", "/api/member/leave", answer).await;
        let root = member(&tls);
        let mut terminal = Console::default();
        let client = tls.trusting_client();
        leave(&client, root.path(), &mut terminal).await.unwrap();
        assert!(!Membership::new(root.path()).is_taken());
        assert_eq!(terminal.errors.is_empty(), is_told, "{:?}", terminal.errors);

        let again = leave(&client, root.path(), &mut terminal).await;
        assert!(matches!(again, Err(MemberError::NoCenter)));
    }
}

// A list that leaves one out would close its registration.
#[test]
fn one_wrong_address_refuses_the_whole_list() {
    let share = |more: &str| Share {
        has_app: true,
        is_installed: true,
        repositories: vec![
            "https://github.com/example-owner/a".to_owned(),
            more.to_owned(),
        ],
        label: None,
    };
    assert_eq!(
        repositories(&share("https://github.com/example-owner/b"))
            .unwrap()
            .len(),
        2
    );
    for wrong in [
        "",
        "https://github.com/example-org",
        "https://example.com/a/b",
        "a/b",
    ] {
        assert!(repositories(&share(wrong)).is_err(), "{wrong:?}");
    }
}

/// Follows the center `server` until it has seen `count` connections, and
/// gives what was written.
async fn follow_for(server: &WsServer, count: usize) -> Vec<String> {
    let root = TempDir::new().unwrap();
    let attached = Rc::new(Attached::new(root.path()));
    let membership = &attached.membership;
    let url = format!("https://localhost:{}", server.port());
    membership.save(&url, "build-1", TOKEN.to_owned()).unwrap();
    let terminal = Rc::new(RefCell::new(Console::default()));
    let following = Following {
        attached,
        client: server.trusting(upgrade_builder()).build().unwrap(),
        served: Nothing,
        waits: SHORT,
    };
    let seen = async {
        while server.heads().len() < count {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::select! {
        ended = following.follow(&terminal) => panic!("the following ended: {ended:?}"),
        seen = tokio::time::timeout(Duration::from_secs(5), seen) => seen.expect("it connects"),
    }
    let written = terminal.borrow();
    [written.errors.clone(), vec![written.output().to_owned()]].concat()
}

/// The center may not have heard that this server left.
#[tokio::test(flavor = "current_thread")]
async fn an_open_connection_ends_when_the_membership_does() {
    let server = WsServer::start_sending(WsAnswer::Upgrade, None, &[]).await;
    let root = TempDir::new().unwrap();
    let attached = Rc::new(Attached::new(root.path()));
    let url = format!("https://localhost:{}", server.port());
    let membership = &attached.membership;
    membership.save(&url, "build-1", TOKEN.to_owned()).unwrap();
    let following = Following {
        attached: Rc::clone(&attached),
        client: server.trusting(upgrade_builder()).build().unwrap(),
        served: Nothing,
        waits: SHORT,
    };
    let left = async {
        while attached.caller().is_none() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        attached.membership.remove().unwrap();
        while attached.caller().is_some() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    let terminal = Rc::new(RefCell::new(Console::default()));
    tokio::select! {
        ended = following.follow(&terminal) => panic!("the following ended: {ended:?}"),
        left = tokio::time::timeout(Duration::from_secs(5), left) => left.expect("it ends"),
    }
}

/// Both commands can come between two looks at the file.
#[tokio::test(flavor = "current_thread")]
async fn an_open_connection_ends_when_the_server_joins_another_center() {
    let server = WsServer::start_sending(WsAnswer::Upgrade, None, &[]).await;
    let root = TempDir::new().unwrap();
    let attached = Rc::new(Attached::new(root.path()));
    let url = format!("https://localhost:{}", server.port());
    let membership = &attached.membership;
    membership.save(&url, "build-1", TOKEN.to_owned()).unwrap();
    let following = Following {
        attached: Rc::clone(&attached),
        client: server.trusting(upgrade_builder()).build().unwrap(),
        served: Nothing,
        waits: SHORT,
    };
    let other = "another-member-token".to_owned();
    let changed = async {
        while attached.caller().is_none() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        membership.remove().unwrap();
        membership.save(&url, "build-1", other.clone()).unwrap();
        while server.heads().len() < 2 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    let terminal = Rc::new(RefCell::new(Console::default()));
    tokio::select! {
        ended = following.follow(&terminal) => panic!("the following ended: {ended:?}"),
        changed = tokio::time::timeout(Duration::from_secs(5), changed) => {
            changed.expect("it connects to the other center");
        }
    }
    assert!(server.heads()[1].contains(&other), "{:?}", server.heads());
}

// The owner chose it: no label leads a job of another system here.
#[test]
fn a_center_that_gives_no_label_leads_to_registrations_without_one() {
    let share = |label: Option<&str>| Share {
        has_app: true,
        is_installed: true,
        repositories: Vec::new(),
        label: label.map(str::to_owned),
    };
    assert_eq!(label(&share(None)), Ok(ProductLabel::Without));
    let fleet = ProductLabel::Named("fleet".to_owned());
    assert_eq!(label(&share(Some("fleet"))), Ok(fleet));
    let long = "x".repeat(257);
    for wrong in ["", " fleet", "a,b", long.as_str()] {
        assert!(label(&share(Some(wrong))).is_err(), "{wrong:?}");
    }
}

#[test]
fn an_answer_without_a_token_is_a_failure() {
    let given = given_token(&json!({ "token": "for-tests" })).unwrap();
    assert_eq!(given.expose(), "for-tests");
    for wrong in [
        json!({}),
        json!({ "token": "" }),
        json!({ "token": 1 }),
        json!(null),
    ] {
        assert!(given_token(&wrong).is_err(), "{wrong}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_closed_connection_is_opened_again() {
    // A close frame with the status 1000 (RFC 6455 section 7.4.1).
    let close = [0x88, 2, 0x03, 0xe8];
    let server = WsServer::start_sending(WsAnswer::Upgrade, None, &close).await;
    let written = follow_for(&server, 3).await;
    for head in server.heads() {
        assert!(
            head.starts_with("GET /api/member/link HTTP/1.1\r\n"),
            "{head}"
        );
        let token = openrunner_testkit::ws_header(&head, "authorization");
        assert_eq!(token, Some(format!("Bearer {TOKEN}")));
    }
    assert!(!written.concat().contains(TOKEN), "{written:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_center_that_refuses_is_asked_again_and_told_once() {
    let server = WsServer::start(WsAnswer::NoUpgrade, None).await;
    let written = follow_for(&server, 4).await;
    let told = written.iter().filter(|line| line.contains("No connection"));
    assert_eq!(told.count(), 1, "{written:?}");
}

/// An error that also names its cause itself, as those of the websocket do.
#[derive(Debug, thiserror::Error)]
#[error("protocol error: {0}")]
struct Naming(#[from] std::io::Error);

#[derive(Debug, thiserror::Error)]
#[error("the connection failed")]
struct Failed(#[source] Naming);

#[test]
fn a_cause_that_an_error_names_itself_is_told_once() {
    let failed = Failed(Naming(std::io::Error::other("reset")));
    assert_eq!(
        reason(&failed),
        "the connection failed: protocol error: reset"
    );
}

/// A center of an older version closes as it did before.
#[test]
fn only_a_repository_or_none_is_a_present_name() {
    let name = |answer| present_name(answer).map(|url| url.map(|url| url.as_str().to_owned()));
    assert_eq!(name(Err(UNKNOWN_CALL.to_owned())), Ok(None));
    assert_eq!(name(Ok(json!({ "url": null }))), Ok(None));
    let url = "https://github.com/example-owner/repo-a";
    assert_eq!(name(Ok(json!({ "url": url }))), Ok(Some(url.to_owned())));
    for hostile in [json!(7), json!("https://github.com/only-owner"), json!("x")] {
        assert!(name(Ok(json!({ "url": hostile }))).is_err());
    }
    assert!(name(Ok(json!({}))).is_err());
    assert!(name(Err("github does not answer".to_owned())).is_err());
}
