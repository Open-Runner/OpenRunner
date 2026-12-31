use std::fs;

use openrunner_protocol::http::upgrade_builder;
use openrunner_testkit::{TlsMock, WsAnswer, WsServer};
use tempfile::TempDir;
use wiremock::matchers::{body_json, method, path};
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

/// Follows the center `server` until it has seen `count` connections, and
/// gives what was written.
async fn follow_for(server: &WsServer, count: usize) -> Vec<String> {
    let root = TempDir::new().unwrap();
    let membership = Membership::new(root.path());
    let url = format!("https://localhost:{}", server.port());
    membership.save(&url, "build-1", TOKEN.to_owned()).unwrap();
    let terminal = Rc::new(RefCell::new(Console::default()));
    let following = Following {
        membership,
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
