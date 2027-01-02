//! The login of the web interface as the page and a stranger reach it.

use super::*;
use crate::app_connect::Created;
use crate::center::{CenterError, Join};
use crate::operation::OperationError;
use crate::password::PasswordHash;
use crate::sso::tests::{Idp, PERSON, SECRET};

const ACCESS: &str = "/api/access";
const SET_PASSWORD: &str = "/api/access/password";
const SET_MCP: &str = "/api/access/mcp-token";
const REMOVE_MCP: &str = "/api/access/mcp-token/remove";
const SET_SSO: &str = "/api/access/sso";
const REMOVE_SSO: &str = "/api/access/sso/remove";
const CONFIRM: &str = "/api/access/confirm";
const START: &str = "/api/sso/start";
const STATE: &str = "/api/sso";
const NOTICE: &str = "/sso/backchannel-logout";
const HOST: &str = "runner.example.com";
const NEW_PASSWORD: &str = "another long password";

/// The cookies that an answer sets, without an ended one, as `name=value`.
fn cookies(headers: &HeaderMap) -> Vec<String> {
    let set = headers.get_all(header::SET_COOKIE).iter();
    set.map(|cookie| cookie.to_str().unwrap().split(';').next().unwrap())
        .filter(|cookie| !cookie.ends_with('='))
        .map(str::to_owned)
        .collect()
}

/// What the browser has after it came back from the provider: where the page
/// leads on to, and the cookies.
type Back = (String, Vec<String>);

impl Server {
    async fn with_sso(&self, allowed: &[&str]) -> Idp {
        let idp = Idp::start().await;
        let sso = idp.sso(self.root.path(), allowed).await;
        self.access.use_sso(sso);
        idp
    }

    fn outside(&self, path: &str, body: &Value, cookie: &str) -> RequestBuilder {
        let asked = self.request(Method::POST, path);
        asked
            .header(header::HOST, HOST)
            .header(header::ORIGIN, URL)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
    }

    async fn back(&self, query: &str, cookie: &str) -> Back {
        let path = format!("/sso/callback?{query}");
        let asked = self.request(Method::GET, &path).header(header::HOST, HOST);
        let answer = asked.header(header::COOKIE, cookie).send().await.unwrap();
        assert_eq!(answer.status(), 200);
        let set = cookies(answer.headers());
        let page = answer.text().await.unwrap();
        let onward = page.split_once("content=\"0;url=").unwrap().1;
        (onward.split_once('"').unwrap().0.to_owned(), set)
    }

    /// Starts a login with `path`, signs `email` in and comes back.
    async fn through(&self, idp: &Idp, path: &str, email: &str, cookie: &str) -> Back {
        self.named(idp, path, (email, &json!({})), cookie).await
    }

    /// As [`Self::through`], with more claims in the ID token.
    async fn named(
        &self,
        idp: &Idp,
        path: &str,
        (email, claims): (&str, &Value),
        cookie: &str,
    ) -> Back {
        let asked = self.outside(path, &json!({ "place": "settings" }), cookie);
        let (status, headers, body) = send(asked).await;
        assert_eq!(status, 200, "{body}");
        let address = body["address"].as_str().unwrap();
        let query = idp.sign_in(address, email, claims).await;
        let set = cookies(&headers);
        let ticket = set.iter().find(|one| one.contains("-sso="));
        self.back(&query, ticket.unwrap()).await
    }

    /// The cookie of a session of [`PERSON`].
    async fn person(&self, idp: &Idp) -> String {
        let (page, mut set) = self.through(idp, START, PERSON, "").await;
        assert_eq!((page.as_str(), set.len()), ("/", 1));
        set.remove(0)
    }

    /// The cookie of a session of `email` that came from the session `sid` of
    /// `account` at the provider.
    async fn person_of(&self, idp: &Idp, email: &str, sid: &str, account: &str) -> String {
        let claims = json!({ "sid": sid, "sub": account });
        let (_, mut set) = self.named(idp, START, (email, &claims), "").await;
        set.remove(0)
    }

    /// What the provider sends from server to server.
    fn told(&self, form: &str) -> RequestBuilder {
        let told = self
            .request(Method::POST, NOTICE)
            .header(header::HOST, HOST);
        told.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form.to_owned())
    }

    /// Takes the lines that the web server wrote as warnings.
    fn warnings(&self) -> String {
        std::mem::take(&mut self.terminal.borrow_mut().errors).concat()
    }

    /// The files that hold the login.
    fn stored(&self) -> [Option<Vec<u8>>; 2] {
        [CONFIG, "sso.json"].map(|file| fs::read(self.root.path().join(file)).ok())
    }

    /// Takes the config file in use, as the process does after a change.
    fn reload(&self) -> String {
        let text = fs::read_to_string(self.root.path().join(CONFIG)).unwrap();
        let config = Config::parse(&text, Path::new(CONFIG), &|_| None).unwrap();
        self.access.update(&config);
        text
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_person_of_the_list_signs_in_for_twelve_hours() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let state = server
            .request(Method::GET, STATE)
            .header(header::HOST, HOST);
        assert_eq!(send(state).await.2, json!({ "origin": URL }));
        let asked = server.outside(START, &json!({}), "");
        let (_, headers, _) = send(asked).await;
        let ticket = headers[header::SET_COOKIE].to_str().unwrap();
        // A strict cookie would not come back from another site.
        assert!(
            ticket.contains("; HttpOnly; Secure; SameSite=Lax"),
            "{ticket}"
        );
        assert!(ticket.contains("Max-Age=600;"), "{ticket}");

        let cookie = server.person(&idp).await;
        let look = server.request(Method::GET, SESSION);
        let (status, headers, body) = send(look.header(header::COOKIE, &cookie)).await;
        assert_eq!((status, body), (200, json!({ "user": PERSON })));
        let renewed = headers[header::SET_COOKIE].to_str().unwrap();
        let life = renewed.split("Max-Age=").nth(1).unwrap();
        let life: u64 = life.split(';').next().unwrap().parse().unwrap();
        assert!((43_000..=43_200).contains(&life), "{renewed}");
        assert!(renewed.ends_with("SameSite=Strict"), "{renewed}");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_login_that_fails_opens_no_session_and_tells_the_page_why() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let (page, set) = server.through(&idp, START, "person@evil.test", "").await;
        assert_eq!((page.as_str(), set), ("/?sso=not_allowed", Vec::new()));
        assert!(server.warnings().contains("person@evil.test"));
        for query in ["code=a&state=b", "error=access_denied&state=b"] {
            let (page, set) = server.back(query, "__Host-openrunner-sso=guess").await;
            assert_eq!((page.as_str(), set), ("/?sso=expired", Vec::new()));
        }
        server.warnings();
    })
    .await;
}

/// The provider sends the browser to the address of the settings, and never
/// to one that the request names.
#[tokio::test(flavor = "current_thread")]
async fn a_login_starts_only_under_the_address_of_the_server_and_with_settings() {
    Server::run(async |server| {
        let off = refused_with(409, "sso_off");
        assert_eq!(refusal(server.outside(START, &json!({}), "")).await, off);
        let _idp = server.with_sso(&["example.com"]).await;
        assert_eq!(refusal(server.ask(START, &json!({}))).await, off);
        let foreign = server.request(Method::POST, START);
        let foreign = foreign.header(header::HOST, HOST).body("{}");
        let foreign = foreign.header(header::ORIGIN, "https://evil.test");
        assert_eq!(refusal(foreign).await, refused_with(403, "wrong_origin"));
    })
    .await;
}

/// nginx sends the address of `proxy_pass` as the host by default, and only
/// the origin of a page tells where the browser is.
#[tokio::test(flavor = "current_thread")]
async fn a_login_goes_through_a_proxy_that_sends_its_own_host() {
    Server::run(async |server| {
        let state = async || send(server.request(Method::GET, STATE)).await.2;
        assert_eq!(state().await, json!({ "origin": null }));
        let idp = server.with_sso(&["example.com"]).await;
        assert_eq!(state().await, json!({ "origin": URL }));

        let start = server.request(Method::POST, START);
        let start = start.header(header::ORIGIN, URL);
        let start = start.header(header::CONTENT_TYPE, "application/json");
        let (status, headers, begun) = send(start.body("{}")).await;
        assert_eq!(status, 200, "{begun}");
        let address = begun["address"].as_str().unwrap();
        let query = idp.sign_in(address, PERSON, &json!({})).await;
        let back = server.request(Method::GET, &format!("/sso/callback?{query}"));
        let ticket = cookies(&headers).concat();
        let back = back.header(header::COOKIE, ticket).send().await.unwrap();
        assert_eq!(back.status(), 200);
        assert_eq!(cookies(back.headers()).len(), 1);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn no_change_of_the_login_goes_without_the_word_of_the_user() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let (admin, person) = (server.cookie().await, server.person(&idp).await);
        let before = server.stored();
        let bodies = [
            (SET_PASSWORD, json!({ "user": "new", "new": NEW_PASSWORD })),
            (SET_MCP, json!({})),
            (REMOVE_MCP, json!({})),
            (SET_SSO, json!({ "sso": idp.change(&["evil.test"]) })),
            (REMOVE_SSO, json!({})),
            ("/api/servers/code", json!({})),
        ];
        for (path, body) in bodies {
            let mut wrong = body.clone();
            wrong["password"] = json!("not the password");
            for body in [&body, &wrong] {
                let asked = server.ask(path, body).header(header::COOKIE, &admin);
                let refused = refusal(asked).await;
                assert_eq!(refused, refused_with(403, "wrong_password"), "{path}");
            }
            // The password is not the word of a person.
            let mut right = body.clone();
            right["password"] = json!(PASSWORD);
            let asked = server.ask(path, &right).header(header::COOKIE, &person);
            let refused = refusal(asked).await;
            assert_eq!(refused, refused_with(403, "not_confirmed"), "{path}");
            for asked in [
                server.ask(path, &right),
                server.ask(path, &right).bearer_auth(MCP_TOKEN),
            ] {
                assert_eq!(
                    refusal(asked).await,
                    refused_with(401, "signed_out"),
                    "{path}"
                );
            }
        }
        assert_eq!(server.stored(), before);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_admin_changes_the_password_and_the_token_with_the_password() {
    Server::run(async |server| {
        let start = config();
        let text = format!(
            "web_admin_user = \"{USER}\"\nweb_admin_password_hash = \"{}\"\nmcp_token_hash = \"{}\"\n",
            start.web_admin_password_hash.unwrap(),
            start.mcp_token_hash.unwrap(),
        );
        fs::write(server.root.path().join(CONFIG), &text).unwrap();
        let cookie = server.cookie().await;
        let ask = |path: &str, body: &Value| {
            let mut body = body.clone();
            body["password"] = json!(PASSWORD);
            server.ask(path, &body).header(header::COOKIE, &cookie)
        };
        let short = json!({ "user": USER, "new": "a".repeat(14) });
        let short = refusal(ask(SET_PASSWORD, &short)).await;
        assert_eq!(short, refused_with(422, "short_password"));
        for name in ["", "a\nb", &"a".repeat(129)] {
            let (status, _, body) = send(ask(
                SET_PASSWORD,
                &json!({ "user": name, "new": NEW_PASSWORD }),
            ))
            .await;
            let expected = json!({ "error": "invalid_setting", "key": "web_admin_user" });
            assert_eq!((status, body), (422, expected));
        }
        assert_eq!(server.stored()[0], Some(text.into_bytes()));

        let (status, _, body) = send(ask(SET_MCP, &json!({}))).await;
        assert_eq!(status, 200);
        let made = body["token"].as_str().unwrap();
        let text = server.reload();
        assert!(!text.contains(made), "{text}");
        assert!(server.access.is_mcp_token(made));
        assert!(!server.access.is_mcp_token(MCP_TOKEN));
        assert_eq!(send(ask(REMOVE_MCP, &json!({}))).await.0, 200);
        assert!(!server.reload().contains("mcp_token_hash"));
        assert!(!server.access.has_mcp_token());

        let change = json!({ "user": "new-admin", "new": NEW_PASSWORD });
        assert_eq!(send(ask(SET_PASSWORD, &change)).await.0, 200);
        assert!(!server.reload().contains(NEW_PASSWORD));
        // The old session and the old password are over.
        assert_eq!(server.session(&cookie).await.0, 401);
        let old = refusal(server.login(PASSWORD)).await;
        assert_eq!(old, refused_with(401, "wrong_login"));
        let new = server.access.login("new-admin", NEW_PASSWORD.to_owned());
        assert!(new.await.unwrap().is_some());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_person_confirms_one_change_with_a_new_login() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let cookie = server.person(&idp).await;
        let ask = || {
            server
                .ask(SET_MCP, &json!({}))
                .header(header::COOKIE, &cookie)
        };
        // Somebody else at the provider confirms nothing.
        let (page, _) = server
            .through(&idp, CONFIRM, "other@example.com", &cookie)
            .await;
        assert_eq!(page, "/?sso=expired");
        server.warnings();
        assert_eq!(refusal(ask()).await, refused_with(403, "not_confirmed"));

        let (page, set) = server.through(&idp, CONFIRM, PERSON, &cookie).await;
        assert_eq!(
            (page.as_str(), set),
            ("/#/settings?group=access", Vec::new())
        );
        let (_, shown) = server.get(ACCESS, &cookie).await;
        assert_eq!(shown["is_confirmed"], true);
        // A wrong address of the provider costs no new login.
        let mut wrong = idp.change(&["example.com"]);
        wrong["issuer"] = json!("http://sso.example.com");
        let wrong = server.ask(SET_SSO, &json!({ "sso": wrong }));
        let wrong = send(wrong.header(header::COOKIE, &cookie)).await;
        assert_eq!((wrong.0, &wrong.2["error"]), (502, &json!("sso_provider")));
        server.warnings();
        assert_eq!(send(ask()).await.0, 200);
        assert_eq!(refusal(ask()).await, refused_with(403, "not_confirmed"));
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_person_who_leaves_the_list_is_signed_out_at_once() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let (admin, person) = (server.cookie().await, server.person(&idp).await);
        let change = json!({ "password": PASSWORD, "sso": idp.change(&["example.org"]) });
        let asked = server.ask(SET_SSO, &change).header(header::COOKIE, &admin);
        assert_eq!(send(asked).await.0, 200);
        assert_eq!(server.session(&person).await.0, 401);
        assert_eq!(server.session(&admin).await.0, 200);

        let remove = server.ask(REMOVE_SSO, &json!({ "password": PASSWORD }));
        assert_eq!(send(remove.header(header::COOKIE, &admin)).await.0, 200);
        assert_eq!(server.stored()[1], None);
        assert_eq!(server.get(ACCESS, &admin).await.1["sso"], Value::Null);
    })
    .await;
}

/// What a sign-in opened and what needs none after it: the page that connects
/// an account of GitHub, and the code for another server.
struct Ways {
    secret: String,
    state: String,
    code: String,
}

impl Server {
    fn ways(&self) -> Ways {
        let address = self.manager.start_connect_page(URL, None).unwrap();
        let secret = address.rsplit_once('/').unwrap().1.to_owned();
        let form = self.manager.connect_page(&secret).unwrap();
        let state = form.action.rsplit_once("state=").unwrap().1.to_owned();
        let code = self.center.make_code().unwrap();
        Ways {
            secret,
            state,
            code,
        }
    }

    /// Whether `ways` are good, each as the one who has it uses it.
    fn are_open(&self, ways: &Ways) -> [bool; 3] {
        let created = Created {
            code: "x".to_owned(),
            state: ways.state.clone(),
        };
        let join = Join {
            code: ways.code.clone(),
            // A name that no server may have keeps the code good.
            name: String::new(),
        };
        // A good answer of GitHub ends the page.
        let page = self.manager.connect_page(&ways.secret);
        let connected = self.manager.finish_connect(created);
        let joined = self.center.join(&join);
        [
            page.is_some(),
            !matches!(connected, Err(OperationError::State)),
            !matches!(joined, Err(CenterError::Code)),
        ]
    }
}

/// Somebody who had the old password, token or place on the list may have
/// opened them.
#[tokio::test(flavor = "current_thread")]
async fn a_change_of_the_sign_in_ends_what_the_old_one_opened() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let start = config();
        let login = |password: &str| {
            let admin = format!("web_admin_user = \"{USER}\"\n");
            let hash = format!("web_admin_password_hash = \"{password}\"\n");
            [format!("web_url = \"{URL}\"\n"), admin, hash].concat()
        };
        let hash = start.web_admin_password_hash.unwrap().to_string();
        let token = format!("mcp_token_hash = \"{}\"\n", start.mcp_token_hash.unwrap());
        let file = server.root.path().join(CONFIG);
        fs::write(&file, login(&hash) + &token).unwrap();
        let cookie = server.cookie().await;
        let ask = async |path: &str, password: &str, body: Value| {
            let mut body = body;
            body["password"] = json!(password);
            let asked = server.ask(path, &body).header(header::COOKIE, &cookie);
            send(asked).await.0
        };

        let ways = server.ways();
        server.reload();
        assert_eq!(ask(REMOVE_MCP, "wrong", json!({})).await, 403);
        assert_eq!(ask(REMOVE_SSO, "wrong", json!({})).await, 403);
        let list = idp.change(&["example.org"]);
        // Nothing changed. The answer of GitHub starts the operation, so it
        // is not given here.
        assert!(server.manager.connect_page(&ways.secret).is_some());

        assert_eq!(ask(SET_SSO, PASSWORD, json!({ "sso": list })).await, 200);
        assert_eq!(server.are_open(&ways), [false; 3], "another list");
        let ways = server.ways();
        assert_eq!(ask(REMOVE_SSO, PASSWORD, json!({})).await, 200);
        assert_eq!(server.are_open(&ways), [false; 3], "no provider");
        let ways = server.ways();
        assert_eq!(ask(SET_MCP, PASSWORD, json!({})).await, 200);
        server.reload();
        assert_eq!(server.are_open(&ways), [false; 3], "another token");

        // The file is changed by hand.
        let ways = server.ways();
        fs::write(&file, login(&hash)).unwrap();
        server.reload();
        assert_eq!(server.are_open(&ways), [false; 3], "no token");
        let ways = server.ways();
        let other = PasswordHash::new(NEW_PASSWORD).unwrap().to_string();
        fs::write(&file, login(&other)).unwrap();
        server.reload();
        assert_eq!(server.are_open(&ways), [false; 3], "another password");
        let ways = server.ways();
        assert_eq!(server.are_open(&ways), [true; 3]);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_page_sees_the_settings_but_no_secret() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let (status, shown) = server.get(ACCESS, &server.cookie().await).await;
        assert_eq!(status, 200);
        let expected = json!({
            "issuer": idp.issuer(),
            "client_id": "openrunner-panel",
            "has_secret": true,
            "allowed": ["example.com"],
        });
        assert_eq!(shown["sso"], expected);
        assert_eq!(shown["redirect"], "https://runner.example.com/sso/callback");
        let notice = "https://runner.example.com/sso/backchannel-logout";
        assert_eq!(shown["logout_notice"], notice);
        assert_eq!(shown["admin"], USER);
        assert!(!shown.to_string().contains(SECRET), "{shown}");
        assert!(!shown.to_string().contains("pbkdf2"), "{shown}");
    })
    .await;
}

/// Without an outside address there is no place to come back to.
#[tokio::test(flavor = "current_thread")]
async fn without_an_outside_address_no_provider_can_be_set() {
    Server::run_as(&settings(None), true, async |server| {
        let idp = Idp::start().await;
        let (sso, _) = crate::sso::Sso::open(server.root.path(), idp.client()).unwrap();
        server.access.use_sso(sso);
        let change = json!({ "password": PASSWORD, "sso": idp.change(&["example.com"]) });
        let asked = server.ask(SET_SSO, &change);
        let asked = asked.header(header::COOKIE, server.cookie().await);
        assert_eq!(refusal(asked).await, refused_with(409, "no_web_url"));
        assert_eq!(server.stored()[1], None);
    })
    .await;
}

/// `OpenID` Connect Back-Channel Logout 1.0, 2.7 and 2.8.
#[tokio::test(flavor = "current_thread")]
async fn a_sign_out_at_the_provider_ends_the_session_it_names() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let admin = server.cookie().await;
        let first = server.person_of(&idp, PERSON, "s1", "account-1").await;
        let second = server.person_of(&idp, PERSON, "s2", "account-1").await;
        let other = server
            .person_of(&idp, "other@example.com", "s3", "account-2")
            .await;
        let all = [&admin, &first, &second, &other];
        let open = async || {
            let mut open = Vec::new();
            for cookie in all {
                open.push(server.session(cookie).await.0 == 200);
            }
            open
        };
        let tell = async |changed: Value| {
            let form = format!("more=x&logout_token={}", idp.notice(&changed));
            send(server.told(&form)).await.0
        };
        assert_eq!(tell(json!({})).await, 200);
        assert_eq!(open().await, [true, false, true, true]);
        // A repeated notice and one of a session that was never here.
        assert_eq!(tell(json!({})).await, 200);
        assert_eq!(tell(json!({ "sid": "s9" })).await, 200);
        assert_eq!(open().await, [true, false, true, true]);
        assert_eq!(tell(json!({ "sid": null })).await, 200);
        assert_eq!(open().await, [true, false, false, true]);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn what_the_provider_did_not_sign_ends_no_session() {
    Server::run(async |server| {
        let off = refused_with(404, "not_found");
        assert_eq!(refusal(server.told("logout_token=a")).await, off);
        let idp = server.with_sso(&["example.com"]).await;
        let person = server.person_of(&idp, PERSON, "s1", "account-1").await;
        let right = idp.notice(&json!({}));
        let (signed, signature) = right.rsplit_once('.').unwrap();
        let unsigned = format!("{signed}.");
        let changed = idp.notice(&json!({ "aud": "other" }));
        let bad = refused_with(400, "bad_request");
        for form in [
            String::new(),
            "logout_token=".to_owned(),
            format!("token={right}"),
            format!("logout_token={right}&logout_token={right}"),
            format!("logout_token={unsigned}"),
            format!("logout_token={signed}x.{signature}"),
            format!("logout_token={changed}"),
        ] {
            assert_eq!(refusal(server.told(&form)).await, bad, "{form}");
        }
        let long = format!("logout_token={}", "a".repeat(MAX_BODY));
        let long = refusal(server.told(&long)).await;
        assert_eq!(long, refused_with(413, "too_large"));

        let form = format!("logout_token={right}");
        let as_json = server.request(Method::POST, NOTICE);
        let as_json = as_json.header(header::CONTENT_TYPE, "application/json");
        assert_eq!(refusal(as_json.body(form.clone())).await, bad);
        let page = server.told(&form).header(header::ORIGIN, URL);
        assert_eq!(refusal(page).await, refused_with(403, "wrong_origin"));
        let host = server.request(Method::POST, NOTICE);
        let host = host.header(header::HOST, "evil.test").body(form);
        assert_eq!(refusal(host).await, refused_with(403, "unknown_host"));
        let read = server.request(Method::GET, NOTICE);
        assert_eq!(refusal(read).await, refused_with(405, "wrong_method"));
        assert_eq!(server.session(&person).await.0, 200);
        assert_eq!(server.warnings(), "");
    })
    .await;
}

/// `OpenID` Connect RP-Initiated Logout 1.0, 2 and 3.
#[tokio::test(flavor = "current_thread")]
async fn a_person_who_signs_out_goes_on_to_the_provider_and_comes_back() {
    Server::run(async |server| {
        let idp = server.with_sso(&["example.com"]).await;
        let (admin, person) = (server.cookie().await, server.person(&idp).await);
        let leave = async |cookie: &str| {
            let asked = server
                .ask(LOGOUT, &json!({}))
                .header(header::COOKIE, cookie);
            let (status, headers, body) = send(asked).await;
            assert_eq!((status, cookies(&headers)), (200, Vec::new()));
            assert!(headers.contains_key(header::SET_COOKIE));
            body["address"].as_str().map(str::to_owned)
        };
        let address = url::Url::parse(&leave(&person).await.unwrap()).unwrap();
        assert!(address.as_str().starts_with(&idp.logout()), "{address}");
        let asked: BTreeMap<_, _> = address.query_pairs().into_owned().collect();
        let back = "https://runner.example.com/sso/callback";
        assert_eq!(asked["post_logout_redirect_uri"], back);
        assert_eq!(asked["client_id"], "openrunner-panel");
        assert_eq!(asked["id_token_hint"].split('.').count(), 3);
        assert_eq!(server.session(&person).await.0, 401);
        for query in ["", "state=a"] {
            let back = server.back(query, "").await;
            assert_eq!(back, ("/".to_owned(), Vec::new()), "{query}");
        }
        // The admin, a session that is over, and nobody.
        for cookie in [admin.as_str(), &person, ""] {
            assert_eq!(leave(cookie).await, None, "{cookie}");
        }
        assert_eq!(server.session(&admin).await.0, 401);
        assert_eq!(server.warnings(), "");
    })
    .await;
}

/// The session ends here whatever the provider does.
#[tokio::test(flavor = "current_thread")]
async fn a_sign_out_ends_the_session_also_without_an_address_at_the_provider() {
    Server::run(async |server| {
        let idp = Idp::telling(&json!({ "end_session_endpoint": null })).await;
        let sso = idp.sso(server.root.path(), &["example.com"]).await;
        server.access.use_sso(sso);
        let person = server.person(&idp).await;
        let asked = server.ask(LOGOUT, &json!({}));
        let asked = asked.header(header::COOKIE, &person);
        assert_eq!(send(asked).await.2, json!({ "address": null }));
        assert_eq!(server.session(&person).await.0, 401);
    })
    .await;
}
