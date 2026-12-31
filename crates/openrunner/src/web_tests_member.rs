//! The paths of the servers that join this one.

use openrunner_protocol::github::Secret;
use openrunner_protocol::http::upgrade_builder;
use openrunner_protocol::link::{self, Answer, CallError, Serve};
use openrunner_protocol::websocket::UpgradeError;
use url::Url;

use super::*;
use crate::center::{JOIN_PATH, LINK_PATH};

/// The headers of an upgrade request, with the sample key of RFC 6455.
const UPGRADE: [(&str, &str); 4] = [
    ("connection", "Upgrade"),
    ("upgrade", "websocket"),
    ("sec-websocket-version", "13"),
    ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
];

/// A member that answers every call with its name.
struct Member;

impl Serve for Member {
    fn serve(&self, name: &str, _body: Value) -> impl Future<Output = Answer> {
        std::future::ready(Ok(json!(name)))
    }
}

impl Server {
    /// Asks to join as a server does, which names no origin.
    fn join(&self, code: &str, name: &str) -> RequestBuilder {
        self.request(Method::POST, JOIN_PATH)
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({ "code": code, "name": name }).to_string())
    }

    /// The token of a new member.
    async fn member(&self, center: &Center) -> String {
        let code = center.make_code().unwrap();
        let (status, _, body) = send(self.join(&code, "build-1")).await;
        assert_eq!(status, 200);
        body["token"].as_str().unwrap().to_owned()
    }

    fn link(&self, token: &str) -> RequestBuilder {
        let mut request = self.request(Method::GET, LINK_PATH);
        for (name, value) in UPGRADE {
            request = request.header(name, value);
        }
        request.bearer_auth(token)
    }

    fn link_url(&self) -> Url {
        format!("{}{LINK_PATH}", self.own_origin()).parse().unwrap()
    }
}

/// Waits until the center tells of a member that is `connected` or not.
async fn until(center: &Center, connected: bool) {
    let looks = async {
        while center.servers().unwrap()[0].connected != connected {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), looks)
        .await
        .expect("the connection changes");
}

#[tokio::test(flavor = "current_thread")]
async fn a_member_joins_with_a_code_and_is_reached_over_its_connection() {
    Server::run(async |server| {
        let center = Rc::clone(&server.center);
        let token = Secret::new(server.member(&center).await);
        // The client of production refuses plain HTTP.
        let client = upgrade_builder().https_only(false).build().unwrap();
        let opened = link::connect(&client, &server.link_url(), &token).await;
        let (_caller, calls) = link::caller();
        let running = opened.unwrap().run(&Member, calls, Pace::USUAL);
        let asked = async {
            until(&center, true).await;
            let id = center.servers().unwrap().remove(0).id;
            let caller = center.caller(&id).unwrap();
            assert_eq!(
                caller.call("hello", Value::Null).await,
                Ok(Ok(json!("hello")))
            );
            assert!(center.remove(&id).unwrap());
            let later = caller.call("hello", Value::Null).await;
            assert_eq!(later, Err(CallError::Offline));
        };
        tokio::join!(
            async {
                running.await.ok();
            },
            asked
        );
        let again = link::connect(&client, &server.link_url(), &token).await;
        assert!(
            matches!(again.err(), Some(UpgradeError::Status(status)) if status == 401),
            "a removed member stays out"
        );
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn only_a_good_code_from_a_server_joins() {
    Server::run(async |server| {
        let center = Rc::clone(&server.center);
        let without = refusal(server.join("", "build-1")).await;
        assert_eq!(without, refused_with(401, "wrong_code"));
        let code = center.make_code().unwrap();
        let guessed = refusal(server.join("guess", "build-1")).await;
        assert_eq!(guessed, refused_with(401, "wrong_code"));
        let page = server
            .join(&code, "build-1")
            .header(header::ORIGIN, server.own_origin());
        assert_eq!(refusal(page).await, refused_with(403, "wrong_origin"));
        let other = server
            .join(&code, "build-1")
            .header(header::HOST, "other.example.com");
        assert_eq!(refusal(other).await, refused_with(403, "unknown_host"));
        let name = refusal(server.join(&code, "../build")).await;
        assert_eq!(name, refused_with(422, "invalid_name"));
        assert_eq!(center.servers().unwrap(), []);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_token_of_a_member_opens_a_connection() {
    Server::run(async |server| {
        let center = Rc::clone(&server.center);
        let token = server.member(&center).await;
        for wrong in ["", "guess", MCP_TOKEN] {
            let refused = refusal(server.link(wrong)).await;
            assert_eq!(refused, refused_with(401, "no_member"), "{wrong:?}");
        }
        let session = server
            .request(Method::GET, LINK_PATH)
            .header(header::COOKIE, server.cookie().await);
        assert_eq!(refusal(session).await, refused_with(401, "no_member"));
        let page = server
            .link(&token)
            .header(header::ORIGIN, server.own_origin());
        assert_eq!(refusal(page).await, refused_with(403, "wrong_origin"));
        let plain = server.request(Method::GET, LINK_PATH).bearer_auth(&token);
        assert_eq!(refusal(plain).await, refused_with(400, "bad_request"));
        assert!(!center.servers().unwrap()[0].connected);
        // The token of a member opens nothing else.
        let status = server.request(Method::GET, "/api/status");
        let refused = refusal(status.bearer_auth(&token)).await;
        assert_eq!(refused, refused_with(401, "signed_out"));
    })
    .await;
}
