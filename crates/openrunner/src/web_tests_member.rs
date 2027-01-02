//! The paths of the servers that join this one.

use std::cell::Cell;
#[cfg(unix)]
use std::fs::Permissions;

use openrunner_protocol::github::{GitHubUrl, Secret};
use openrunner_protocol::http::upgrade_builder;
use openrunner_protocol::link::{self, Answer, Serve, UNKNOWN_CALL};
use openrunner_protocol::websocket::UpgradeError;
use openrunner_testkit::TlsMock;
use url::Url;
use wiremock::matchers::path;
use wiremock::{Mock, ResponseTemplate};

use super::mcp::{done, refused_by};
use super::*;
use crate::app_sync::tests::{installations, installed_in, repositories, source, tokens};
use crate::app_sync::{LiveWorks, Mark, Sides, Work, Works};
use crate::center::{JOIN_PATH, LINK_PATH};
use crate::distribution::tests::machine;
use crate::distribution::{Distributor, RECENT};
use crate::github_app::Apps;
use crate::member::{FromCenter, OfCenter, sync};

/// The headers of an upgrade request, with the sample key of RFC 6455.
const UPGRADE: [(&str, &str); 4] = [
    ("connection", "Upgrade"),
    ("upgrade", "websocket"),
    ("sec-websocket-version", "13"),
    ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
];

/// A member that gives every request of the page the same answer.
struct Hostile(Value);

impl Serve for Hostile {
    fn serve(&self, _name: &str, _body: Value) -> impl Future<Output = Answer> {
        std::future::ready(Ok(self.0.clone()))
    }
}

/// A member of a version that knows none of the calls of this one.
struct Old;

impl Serve for Old {
    fn serve(&self, _name: &str, _body: Value) -> impl Future<Output = Answer> {
        std::future::ready(Err(UNKNOWN_CALL.to_owned()))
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

    /// Runs `work` with the id of a member that is connected and carries out
    /// its calls with `served`. The member is removed after it.
    async fn with_member(&self, served: &impl Serve, work: impl AsyncFnOnce(String)) {
        let token = Secret::new(self.member(&self.center).await);
        // The client of production refuses plain HTTP.
        let client = upgrade_builder().https_only(false).build().unwrap();
        let opened = link::connect(&client, &self.link_url(), &token).await;
        let (caller, calls) = link::caller();
        self.manager.attached().set_caller(Some(caller));
        let running = opened.unwrap().run(served, calls, Pace::USUAL);
        let id = self.center.servers().unwrap().remove(0).id;
        let asked = async {
            until(&self.center, true).await;
            work(id.clone()).await;
            assert!(self.center.remove(&id).unwrap());
        };
        // The removal ends the connection.
        let (_ended, ()) = tokio::join!(running, asked);
    }

    /// This process as a member; it is its own center here.
    fn as_member(&self) -> OfCenter<Console> {
        OfCenter {
            manager: Rc::clone(&self.manager),
            terminal: Rc::clone(&self.terminal),
        }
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
async fn a_member_tells_what_it_is_until_it_is_removed() {
    Server::run(async |server| {
        let token = Secret::new(server.member(&server.center).await);
        let client = upgrade_builder().https_only(false).build().unwrap();
        let opened = link::connect(&client, &server.link_url(), &token).await;
        let (_caller, calls) = link::caller();
        let member = server.as_member();
        let running = opened.unwrap().run(&member, calls, Pace::USUAL);
        let asked = async {
            let cookie = server.cookie().await;
            let about = loop {
                let (status, body) = server.get("/api/servers", &cookie).await;
                assert_eq!(
                    (status, &body["name"]),
                    (200, &json!(server.manager.machine()))
                );
                if body["servers"][0]["about"].is_object() {
                    break body["servers"][0].clone();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            assert_eq!(about["name"], "build-1");
            assert_eq!(about["about"]["protocol"], 1);
            assert_eq!(about["about"]["version"], env!("CARGO_PKG_VERSION"));
            let removal = json!({ "id": about["id"] });
            let remove = server.ask("/api/servers/remove", &removal);
            let (status, _, _) = send(remove.header(header::COOKIE, &cookie)).await;
            assert_eq!(status, 200);
            let again = server.ask("/api/servers/remove", &removal);
            let again = refusal(again.header(header::COOKIE, &cookie)).await;
            assert_eq!(again, refused_with(404, "unknown_server"));
        };
        let asked = tokio::time::timeout(Duration::from_secs(5), asked);
        let (_ended, asked) = tokio::join!(running, asked);
        asked.expect("the member tells what it is");
        let again = link::connect(&client, &server.link_url(), &token).await;
        assert!(
            matches!(again.err(), Some(UpgradeError::Status(status)) if status == 401),
            "a removed member stays out"
        );
    })
    .await;
}

/// A member that could not tell what it is at first.
struct Slow<'a> {
    member: OfCenter<Console>,
    failures: Cell<u32>,
    /// What comes before the good answer.
    before: &'a dyn Fn(),
}

impl Serve for Slow<'_> {
    async fn serve(&self, name: &str, body: Value) -> Answer {
        let left = self.failures.get();
        if left > 0 {
            self.failures.set(left - 1);
            return Err("not now".to_owned());
        }
        (self.before)();
        self.member.serve(name, body).await
    }
}

/// Without the answer the center refuses every call of the member.
#[tokio::test(flavor = "current_thread")]
async fn a_member_is_asked_again_until_it_tells_what_it_is() {
    Server::run(async |server| {
        let slow = Slow {
            member: server.as_member(),
            failures: Cell::new(1),
            before: &|| {},
        };
        let told = async |_| {
            while server.center.servers().unwrap()[0].about.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let told = server.with_member(&slow, told);
        let told = tokio::time::timeout(Duration::from_secs(5), told).await;
        told.expect("the member is asked again");
    })
    .await;
}

/// A full disk of the center, for example.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_member_stays_connected_when_its_state_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt as _;

    Server::run(async |server| {
        let dir = server.manager.registrations().dir("x");
        let data = dir.parent().unwrap().parent().unwrap().to_path_buf();
        let mode = |mode| std::fs::set_permissions(&data, Permissions::from_mode(mode)).unwrap();
        let slow = Slow {
            member: server.as_member(),
            failures: Cell::new(0),
            before: &|| mode(0o500),
        };
        let stays = async |id: String| {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(server.center.caller(&id).is_some(), "it is connected");
            mode(0o700);
        };
        server.with_member(&slow, stays).await;
        let lines = std::mem::take(&mut server.terminal.borrow_mut().errors);
        let told = "The state of the server build-1 was not written: ";
        assert!(lines.iter().any(|line| line.starts_with(told)), "{lines:?}");
    })
    .await;
}

/// A center can have many members, and the admin must find the one whose
/// network is bad.
#[tokio::test(flavor = "current_thread")]
async fn the_log_names_the_server_whose_connection_broke_and_the_cause() {
    Server::run(async |server| {
        let token = Secret::new(server.member(&server.center).await);
        let client = upgrade_builder().https_only(false).build().unwrap();
        let opened = link::connect(&client, &server.link_url(), &token).await;
        until(&server.center, true).await;
        // The connection ends without a close message.
        drop(opened.unwrap());
        until(&server.center, false).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let lines = std::mem::take(&mut server.terminal.borrow_mut().errors);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let cause = lines[0].split_once("The connection of the server build-1 ended: ");
        let (_, cause) = cause.expect(&lines[0]);
        assert!(cause.contains(": "), "the line gives no cause: {cause}");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_password_of_the_admin_gives_out_a_code() {
    const CODE_PATH: &str = "/api/servers/code";
    Server::run(async |server| {
        let right = json!({ "password": PASSWORD });
        let signed_out = refusal(server.ask(CODE_PATH, &right)).await;
        assert_eq!(signed_out, refused_with(401, "signed_out"));
        let token = server.ask(CODE_PATH, &right).bearer_auth(MCP_TOKEN);
        assert_eq!(refusal(token).await, refused_with(401, "signed_out"));
        let cookie = server.cookie().await;
        let wrong = server.ask(CODE_PATH, &json!({ "password": "not the password" }));
        let wrong = refusal(wrong.header(header::COOKIE, &cookie)).await;
        assert_eq!(wrong, refused_with(403, "wrong_password"));

        let asked = server.ask(CODE_PATH, &right);
        let (status, _, body) = send(asked.header(header::COOKIE, &cookie)).await;
        assert_eq!((status, &body["url"]), (200, &json!(URL)));
        let code = body["code"].as_str().unwrap();
        let (status, _, _) = send(server.join(code, "build-1")).await;
        assert_eq!(status, 200);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_page_sees_and_changes_a_member_as_the_server_itself() {
    Server::run(async |server| {
        let cookie = server.cookie().await;
        let job = server.ended_job().await;
        let (_running, cancel, mut told) = server.running_job().await;
        let member = server.as_member();
        server
            .with_member(&member, async |id| {
                let of = |path: &str| path.replacen("/api", &format!("/api/servers/{id}"), 1);
                for path in [
                    "/api/status".to_owned(),
                    "/api/jobs?state=success".to_owned(),
                    format!("/api/jobs/{job}"),
                    format!("/api/jobs/{job}/logs/{STEP}"),
                    SETTINGS.to_owned(),
                    OPERATION.to_owned(),
                ] {
                    let own = server.get(&path, &cookie).await;
                    assert_eq!(own.0, 200, "{path}");
                    assert_eq!(server.get(&of(&path), &cookie).await, own, "{path}");
                }
                let missing = server.get(&of("/api/jobs/none"), &cookie).await;
                assert_eq!(missing, server.get("/api/jobs/none", &cookie).await);

                let cancel = server.post(&of(&cancel)).header(header::COOKIE, &cookie);
                assert_eq!(send(cancel).await.0, 200);
                assert!(told.has_changed().unwrap());
                told.borrow_and_update();
                let restart = server.post(&of(RESTART)).header(header::COOKIE, &cookie);
                assert_eq!(send(restart).await.0, 200);
                assert!(*server.requested.borrow());
            })
            .await;
    })
    .await;
}

/// A client of the center works on a member with the same tools.
#[tokio::test(flavor = "current_thread")]
async fn a_tool_with_the_name_of_a_server_is_carried_out_there() {
    Server::run(async |server| {
        let config = server.root.path().join(CONFIG);
        let job = server.ended_job().await;
        let member = server.as_member();
        server
            .with_member(&member, async |_| {
                let servers = done(&server, "list_servers", &json!({})).await;
                assert_eq!(servers["servers"][0]["name"], "build-1");
                for (tool, own) in [
                    ("get_status", json!({})),
                    ("list_jobs", json!({ "state": "success" })),
                    ("get_job", json!({ "job": job })),
                    ("get_settings", json!({})),
                ] {
                    let mut there = own.clone();
                    there["server"] = json!("Build-1");
                    let answer = done(&server, tool, &there).await;
                    assert_eq!(answer, done(&server, tool, &own).await, "{tool}");
                }
                let missing = json!({ "job": "none", "server": "build-1" });
                let missing = refused_by(&server, "get_job", &missing).await;
                assert_eq!(missing, json!({ "error": "not_found" }));

                let shown = done(&server, "get_settings", &json!({})).await;
                let programs = json!({
                    "server": "build-1",
                    "revision": shown["revision"],
                    "registrations": { "repo-a": { "extra_env": "BASH_ENV=/tmp/x" } },
                });
                let refused = refused_by(&server, "change_settings", &programs).await;
                assert_eq!(refused["error"], "local_only");
                assert!(!config.exists());
                // These are about the center alone.
                for tool in [
                    "list_servers",
                    "read_github_app",
                    "connect_github_app",
                    "remove_github_account",
                ] {
                    let there = json!({ "server": "build-1" });
                    let refused = refused_by(&server, tool, &there).await;
                    assert_eq!(refused, json!({ "error": "bad_request" }), "{tool}");
                }
            })
            .await;
        for (name, code) in [
            (json!("build-9"), "unknown_server"),
            (json!(1), "bad_request"),
        ] {
            let refused = refused_by(&server, "get_status", &json!({ "server": name })).await;
            assert_eq!(refused, json!({ "error": code }));
        }
        server.member(&server.center).await;
        let offline = json!({ "server": "build-1" });
        let offline = refused_by(&server, "get_status", &offline).await;
        assert_eq!(offline, json!({ "error": "server_offline" }));
    })
    .await;
}

// The environment of the jobs names their hooks and can start any program.
#[tokio::test(flavor = "current_thread")]
async fn a_center_cannot_change_the_environment_or_the_app_of_a_member() {
    Server::run(async |server| {
        let cookie = server.cookie().await;
        let config = server.root.path().join(CONFIG);
        fs::write(&config, "label = \"kept\"\n").unwrap();
        let (_, settings) = server.get(SETTINGS, &cookie).await;
        let member = server.as_member();
        server
            .with_member(&member, async |id| {
                let change = |registrations: Value| {
                    let body = json!({
                        "revision": settings["revision"],
                        "registrations": registrations,
                    });
                    server
                        .request(Method::PUT, &format!("/api/servers/{id}/settings"))
                        .header(header::ORIGIN, server.own_origin())
                        .header(header::COOKIE, &cookie)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(body.to_string())
                };
                for value in [json!("BASH_ENV=/tmp/x"), Value::Null] {
                    let refused = change(json!({ "a": { "cpus": "1", "extra_env": value } }));
                    let (status, _, body) = send(refused).await;
                    let expected = json!({ "error": "local_only", "key": "extra_env" });
                    assert_eq!((status, body), (409, expected));
                }
                // The values of a change can also stand in a list.
                let program = json!({ "a": { "extra_env": "BASH_ENV=/tmp/x" } });
                let listed = json!([settings["revision"], {}, program]);
                let asked = server
                    .request(Method::PUT, &format!("/api/servers/{id}/settings"))
                    .header(header::ORIGIN, server.own_origin())
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(listed.to_string());
                let (status, _, body) = send(asked).await;
                let expected = json!({ "error": "local_only", "key": "extra_env" });
                assert_eq!((status, body), (409, expected));
                let asked = json!({ "name": "change_settings", "arguments": listed });
                let caller = server.center.caller(&id).unwrap();
                let told = caller.call(crate::mcp_tools::TOOL, asked).await;
                let told = told.unwrap().unwrap();
                assert_eq!(told["answer"]["error"], "local_only", "{told}");
                assert_eq!(fs::read_to_string(&config).unwrap(), "label = \"kept\"\n");
                for path in [
                    "github-app/connect",
                    "github-app/created",
                    "accounts/remove",
                    "servers/code",
                    "access",
                    "access/password",
                    "access/mcp-token",
                    "access/sso",
                    "access/confirm",
                    "session",
                ] {
                    let asked = server.ask(&format!("/api/servers/{id}/{path}"), &json!({}));
                    let refused = refusal(asked.header(header::COOKIE, &cookie)).await;
                    assert_eq!(refused, refused_with(404, "not_found"), "{path}");
                    // Also when the center itself does not hold back.
                    let caller = server.center.caller(&id).unwrap();
                    let asked = json!({ "method": "POST", "path": format!("/api/{path}") });
                    let answer = caller.call(REQUEST, asked).await.unwrap().unwrap();
                    assert_eq!(answer["status"], 404, "{path}");
                }
            })
            .await;
    })
    .await;
}

/// The center of this process gives out the repositories of an App. The same
/// process is the member that asks for them.
#[tokio::test(flavor = "current_thread")]
async fn a_member_takes_the_repositories_of_its_center_until_it_leaves() {
    const REPO: &str = "https://github.com/example-owner/repo-a";
    Server::run(async |server| {
        let github = TlsMock::start().await;
        connect_example(server.root.path());
        let installed = installed_in(&[(11, "example-owner")]);
        installations(&github, installed, 0..).await;
        tokens(&github, 11, 0..).await;
        repositories(&github, 1, &["repo-a"]).await;
        let distributor = Distributor::new(
            source(&github),
            Apps::new(server.root.path()),
            Rc::new(RefCell::new(machine())),
            watch::channel(true).1,
        );
        let distributor = Rc::new(distributor);
        server.center.distribute(Rc::clone(&distributor));
        let own_apps = LiveWorks {
            source: distributor,
            manager: Rc::clone(&server.manager),
        };
        assert!(!own_apps.is_resting());
        let member = server.as_member();
        let attached = server.manager.attached();
        let sides = Sides::new(Apps::new(server.root.path()), attached.marks.clone());
        let sync = sync(&server.manager, Rc::new(sides), std::time::SystemTime::now);
        // It goes on without the App of this server.
        assert!(*sync.is_on.borrow());
        let mut own = sync.work;
        // The list of the center can be 10 seconds old, and the read before a
        // close must be a new one.
        assert!(own.apart > RECENT);
        own.apart = Duration::from_millis(300);
        assert!(own.read().await.unwrap().is_none(), "without a center");
        server
            .with_member(&member, async |id| {
                attached
                    .membership
                    .save(URL, "build-1", MCP_TOKEN.to_owned())
                    .unwrap();
                // The center asks for a look once it knows the member.
                let asked = tokio::time::timeout(Duration::from_secs(5), attached.asked.notified());
                asked.await.expect("the center asks for a look");
                let selection = own.read().await.unwrap().unwrap();
                let urls: Vec<&str> = selection
                    .repositories
                    .iter()
                    .map(GitHubUrl::as_str)
                    .collect();
                assert_eq!(urls, [REPO]);
                assert_eq!(selection.machine.as_deref(), Some("build-1"));
                let old = GitHubUrl::parse("https://github.com/example-owner/old").unwrap();
                let moved = json!({ "name": "repo-a", "owner": { "login": "example-owner" } });
                Mock::given(path("/repos/example-owner/old"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(moved))
                    .mount(github.server())
                    .await;
                let present = own.present(&old).await.unwrap().unwrap();
                assert_eq!(present.as_str(), REPO);
                let first = Instant::now();
                own.read().await.unwrap();
                assert!(first.elapsed() >= Duration::from_millis(250));
                // The App of the member is not read beside the one of the center.
                assert!(own_apps.is_resting());

                let cookie = server.cookie().await;
                let rule = json!({ "id": id, "rule": { "kind": "private" } });
                let ruled = server.ask("/api/servers/rule", &rule);
                assert_eq!(send(ruled.header(header::COOKIE, &cookie)).await.0, 200);
                let asked = tokio::time::timeout(Duration::from_secs(5), attached.asked.notified());
                asked.await.expect("a new rule asks for a look");
                assert!(own.token(&selection.repositories[0]).await.is_err());
            })
            .await;

        // A center that is only away closes nothing.
        attached.set_caller(None);
        assert!(
            FromCenter::new(Rc::clone(&server.manager))
                .read()
                .await
                .is_err()
        );
        // One that was left closes what was opened for it.
        attached.membership.remove().unwrap();
        assert!(own.read().await.unwrap().is_none(), "nothing was opened");
        let gone = GitHubUrl::parse(REPO).unwrap();
        assert_eq!(own.present(&gone).await, Ok(None));
        let mark = Mark {
            name: "build-1-repo-a".to_owned(),
            url: REPO.to_owned(),
            agent_id: 7,
            closed: false,
        };
        attached.marks.write(&[mark]).unwrap();
        let left = own.read().await.unwrap().unwrap();
        assert_eq!((left.is_installed, left.repositories), (true, vec![]));
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_rule_that_cannot_be_kept_changes_nothing() {
    Server::run(async |server| {
        server.member(&server.center).await;
        let before = server.center.servers().unwrap();
        let id = before[0].id.clone();
        let cookie = server.cookie().await;
        let private = json!({ "kind": "private" });
        let account = |name: &str| json!({ "kind": "account", "account": name });
        for (body, status, code) in [
            (
                json!({ "id": "unknown", "rule": private }),
                404,
                "unknown_server",
            ),
            (
                json!({ "id": id, "rule": account("a/b") }),
                400,
                "bad_request",
            ),
            (json!({ "id": id, "rule": account("") }), 400, "bad_request"),
            (
                json!({ "id": id, "rule": { "kind": "none" } }),
                400,
                "bad_request",
            ),
            (json!({ "id": id }), 400, "bad_request"),
            (json!([]), 400, "bad_request"),
        ] {
            let request = server.ask("/api/servers/rule", &body);
            let refused = refusal(request.header(header::COOKIE, &cookie)).await;
            assert_eq!(refused, refused_with(status, code), "{body}");
        }
        let body = json!({ "id": id, "rule": private });
        let signed_out = refusal(server.ask("/api/servers/rule", &body)).await;
        assert_eq!(signed_out.0, 401);
        assert_eq!(server.center.servers().unwrap(), before);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_member_that_leaves_is_told_so_later() {
    Server::run(async |server| {
        let token = server.member(&server.center).await;
        let leave = || server.request(Method::POST, "/api/member/leave");
        let guessed = refusal(leave().bearer_auth("guess")).await;
        assert_eq!(guessed, refused_with(401, "no_member"));
        assert_eq!(send(leave().bearer_auth(&token)).await.0, 200);
        assert_eq!(server.center.servers().unwrap(), []);
        let link = refusal(server.link(&token)).await;
        assert_eq!(link, refused_with(401, "removed"));
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_hostile_answer_of_a_member_reaches_no_session_of_the_page() {
    Server::run(async |server| {
        let cookie = server.cookie().await;
        server.member(&server.center).await;
        let id = server.center.servers().unwrap().remove(0).id;
        let path = format!("/api/servers/{id}/status");
        let expected = |status: u16, code: &str| (status, json!({ "error": code }));
        let asked = server.get(&path, &cookie).await;
        assert_eq!(asked, expected(503, "server_offline"));
        assert!(server.center.remove(&id).unwrap());
        for answer in [
            json!({ "status": 401, "body": {} }),
            json!({ "status": 302, "body": {} }),
            json!({ "status": 101, "body": {} }),
            json!({ "status": 99999, "body": {} }),
            json!({ "status": 409, "body": { "error": "signed_out" } }),
            json!({ "status": "200" }),
            Value::Null,
        ] {
            let member = Hostile(answer.clone());
            server
                .with_member(&member, async |id| {
                    let path = format!("/api/servers/{id}/status");
                    let asked = server.get(&path, &cookie).await;
                    assert_eq!(asked, expected(502, "bad_server"), "{answer}");
                })
                .await;
        }
        assert_eq!(server.session(&cookie).await.0, 200);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_older_member_stays_connected_and_the_reader_is_told_to_update_it() {
    Server::run(async |server| {
        let cookie = server.cookie().await;
        server
            .with_member(&Old, async |id| {
                let path = format!("/api/servers/{id}/status");
                for _ in 0..2 {
                    let asked = server.get(&path, &cookie).await;
                    assert_eq!(asked, (409, json!({ "error": "server_too_old" })));
                }
                assert!(server.center.servers().unwrap()[0].connected);
                let there = json!({ "server": "build-1" });
                let refused = refused_by(&server, "get_status", &there).await;
                assert_eq!(refused, json!({ "error": "server_too_old" }));
            })
            .await;
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_center_starts_only_the_update_that_the_member_found() {
    Server::run(async |server| {
        let cookie = server.cookie().await;
        let member = server.as_member();
        server
            .with_member(&member, async |id| {
                let path = format!("/api/servers/{id}/update");
                let named = json!({ "version": "0.0.1", "url": "https://attacker.example" });
                let ask = || server.ask(&path, &named).header(header::COOKIE, &cookie);
                let (status, _, refused) = send(ask()).await;
                assert_eq!(
                    (status, refused),
                    (409, json!({ "error": "cannot_install" }))
                );
                assert_eq!(server.operation(&cookie).await, Value::Null);

                server.make_updatable();
                let (status, _, answer) = send(ask()).await;
                let operation = &answer["operation"];
                assert_eq!((status, &operation["kind"]), (200, &json!("update")));
                assert_eq!(operation["name"], NEW);
            })
            .await;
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
async fn a_server_without_a_login_takes_no_servers() {
    let config = Config {
        web_admin_user: None,
        web_admin_password_hash: None,
        ..config()
    };
    Server::run_as(&config, true, async |server| {
        let code = server.center.make_code().unwrap();
        let join = refusal(server.join(&code, "build-1")).await;
        assert_eq!(join, refused_with(404, "not_found"));
        let link = refusal(server.link("guess")).await;
        assert_eq!(link, refused_with(404, "not_found"));
        assert_eq!(server.center.servers().unwrap(), []);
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
