use std::path::Path;
use std::sync::OnceLock;

use super::*;
use crate::sso::tests::{Idp, PERSON, person};

pub(crate) const USER: &str = "admin";
pub(crate) const PASSWORD: &str = "correct horse battery staple";

/// The settings of a web interface with [`USER`], [`PASSWORD`] and `url`.
pub(crate) fn settings(url: Option<&str>) -> Config {
    static HASH: OnceLock<PasswordHash> = OnceLock::new();
    let hash = HASH.get_or_init(|| PasswordHash::new(PASSWORD).unwrap());
    let mut config = Config::load(Path::new("/nonexistent/config.toml"), false, &|_| None).unwrap();
    config.web_url = url.map(str::to_owned);
    config.web_admin_user = Some(USER.to_owned());
    config.web_admin_password_hash = Some(hash.clone());
    config
}

async fn session(access: &Access) -> String {
    let token = access.login(USER, PASSWORD.to_owned()).await.unwrap();
    token.expect("a right login opens a session")
}

fn name_of(access: &Access, token: &str) -> Option<String> {
    access.user(token).map(|user| user.name)
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_session_ends_seven_days_after_its_last_use() {
    let access = Access::new(&settings(None));
    let token = session(&access).await;
    let day = Duration::from_hours(24);
    for _ in 0..3 {
        tokio::time::sleep(day * 6).await;
        assert_eq!(name_of(&access, &token).as_deref(), Some(USER));
    }
    tokio::time::sleep(day * 7).await;
    assert_eq!(access.user(&token), None);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_logout_ends_only_its_own_session() {
    let access = Access::new(&settings(None));
    let (left, kept) = (session(&access).await, session(&access).await);
    assert_eq!(access.logout(&left), None);
    assert_eq!(access.user(&left), None);
    assert_eq!(name_of(&access, &kept).as_deref(), Some(USER));
    assert_eq!(access.user(""), None);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn one_session_too_many_ends_the_one_unused_for_the_longest_time() {
    let access = Access::new(&settings(None));
    let mut tokens = Vec::new();
    for _ in 0..16 {
        tokens.push(session(&access).await);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    // The first is now the last used one, so the second goes.
    assert!(access.user(&tokens[0]).is_some());
    tokens.push(session(&access).await);
    let open: Vec<bool> = tokens
        .iter()
        .map(|token| access.user(token).is_some())
        .collect();
    let expected: Vec<bool> = (0..17).map(|index| index != 1).collect();
    assert_eq!(open, expected);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_wrong_login_opens_nothing_after_a_wait() {
    let access = Access::new(&settings(None));
    for (user, password) in [
        (USER, "correct horse battery stable"),
        ("Admin", PASSWORD),
        ("", PASSWORD),
        (USER, ""),
    ] {
        let started = Instant::now();
        let token = access.login(user, password.to_owned()).await.unwrap();
        assert_eq!(token, None, "{user} {password}");
        assert!(started.elapsed() >= Duration::from_secs(1), "{user}");
    }
    assert!(access.open.borrow().is_empty());
}

/// Wrong logins must not keep the admin out.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn the_wait_of_wrong_logins_holds_no_right_one_back() {
    let access = Access::new(&settings(None));
    let started = Instant::now();
    let wrong = || access.login(USER, "wrong".to_owned());
    let right = async {
        // After the wrong ones in the order of the checks.
        let token = session(&access).await;
        (token, started.elapsed())
    };
    let (_, _, _, (token, waited)) = tokio::join!(wrong(), wrong(), wrong(), right);
    assert!(access.user(&token).is_some());
    assert!(waited < Duration::from_secs(1), "{waited:?}");
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn another_login_ends_every_session_and_another_address_none() {
    let access = Access::new(&settings(None));
    let token = session(&access).await;
    let mut next = settings(Some("https://runner.example.com"));
    access.update(&next);
    assert_eq!(access.url().as_deref(), Some("https://runner.example.com"));
    assert_eq!(name_of(&access, &token).as_deref(), Some(USER));

    next.web_admin_user = Some("other".to_owned());
    access.update(&next);
    assert_eq!(access.user(&token), None);
    let old = access.login(USER, PASSWORD.to_owned()).await.unwrap();
    assert_eq!(old, None);
}

/// A login that is removed from the settings lets nobody in.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn without_a_login_in_the_settings_nobody_gets_in() {
    let access = Access::new(&settings(None));
    let token = session(&access).await;
    let mut next = settings(None);
    next.web_admin_password_hash = None;
    access.update(&next);
    assert_eq!(access.user(&token), None);
    let again = access.login(USER, PASSWORD.to_owned()).await.unwrap();
    assert_eq!(again, None);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_login_that_is_replaced_while_it_is_checked_opens_nothing() {
    let access = Access::new(&settings(None));
    let mut next = settings(None);
    next.web_admin_user = Some("other".to_owned());
    let replace = async {
        // The check of the login has started and waits for its thread.
        tokio::task::yield_now().await;
        access.update(&next);
    };
    let (token, ()) = tokio::join!(access.login(USER, PASSWORD.to_owned()), replace);
    assert_eq!(token.unwrap(), None);
    assert!(access.open.borrow().is_empty());
}

/// An interface that lets the people of `example.com` in, and its directory.
async fn with_people() -> (Access, Idp, tempfile::TempDir) {
    let (idp, dir) = (Idp::start().await, tempfile::TempDir::new().unwrap());
    let access = Access::new(&settings(None));
    access.use_sso(idp.sso(dir.path(), &["example.com"]).await);
    (access, idp, dir)
}

fn signed_in(access: &Access, email: &str) -> String {
    access
        .sign_in(person(access.sso().unwrap(), email), Origin::default())
        .unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn a_session_of_a_person_ends_twelve_hours_after_the_login_however_used() {
    let (access, _idp, _dir) = with_people().await;
    tokio::time::pause();
    let token = signed_in(&access, PERSON);
    for hour in 1..12 {
        tokio::time::advance(Duration::from_hours(1)).await;
        let user = access.user(&token).unwrap();
        assert_eq!(user.left, Duration::from_hours(12 - hour));
        assert_eq!((user.name.as_str(), user.is_person), (PERSON, true));
    }
    tokio::time::advance(Duration::from_hours(1)).await;
    assert_eq!(access.user(&token), None);
}

#[tokio::test(flavor = "current_thread")]
async fn another_password_ends_no_session_of_a_person() {
    let (access, _idp, _dir) = with_people().await;
    let (admin, token) = (session(&access).await, signed_in(&access, PERSON));
    let mut next = settings(None);
    next.web_admin_user = Some("other".to_owned());
    access.update(&next);
    assert_eq!(access.user(&admin), None);
    assert!(access.user(&token).is_some());
    access.sso().unwrap().remove().unwrap();
    assert_eq!(access.user(&token), None);
}

#[tokio::test(flavor = "current_thread")]
async fn many_people_end_no_session_of_the_admin() {
    let (access, _idp, _dir) = with_people().await;
    let admin = session(&access).await;
    let first = signed_in(&access, PERSON);
    for _ in 0..MAX_PEOPLE {
        signed_in(&access, PERSON);
    }
    assert!(access.user(&admin).is_some());
    assert_eq!(access.user(&first), None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_new_login_confirms_one_change_of_the_same_person_for_five_minutes() {
    let (access, _idp, _dir) = with_people().await;
    let (admin, token) = (session(&access).await, signed_in(&access, PERSON));
    let other = signed_in(&access, PERSON);
    let sso = access.sso().unwrap();
    let (same, stranger) = (person(sso, PERSON), person(sso, "other@example.com"));
    let confirm = |id: &[u8], who: &Person| access.confirm(id, who, Origin::default());
    assert!(!confirm(&id(&token), &stranger));
    assert!(!confirm(&id(&admin), &same));
    assert!(!confirm(b"guess", &same));
    assert!(access.vouches(&token, None).await.unwrap().is_none());

    tokio::time::pause();
    assert!(confirm(&id(&token), &same));
    assert!(access.vouches(&other, None).await.unwrap().is_none());
    let word = access.vouches(&token, None).await.unwrap();
    assert!(access.vouches(&token, None).await.unwrap().is_none());

    // What did not happen can be tried again, but not for longer.
    access.give_back(&token, word.unwrap());
    tokio::time::advance(Duration::from_mins(4)).await;
    let word = access.vouches(&token, None).await.unwrap();
    access.give_back(&token, word.unwrap());
    tokio::time::advance(Duration::from_mins(1)).await;
    assert!(access.vouches(&token, None).await.unwrap().is_none());
}

/// A new login can open a new session at the provider, and the end of the old
/// one says nothing about the person then.
#[tokio::test(flavor = "current_thread")]
async fn a_confirmation_moves_the_session_to_the_new_one_at_the_provider() {
    let (access, _idp, _dir) = with_people().await;
    let at = |id: &str| ProviderSession {
        id: Some(id.to_owned()),
        account: Some("account-1".to_owned()),
    };
    let from = |id: &str| Origin {
        session: at(id),
        token: None,
    };
    let who = person(access.sso().unwrap(), PERSON);
    let token = access.sign_in(who.clone(), from("old")).unwrap();
    assert!(access.confirm(&id(&token), &who, from("new")));
    assert_eq!(access.end_from(&at("old")), Vec::<String>::new());
    assert!(access.user(&token).is_some());
    assert_eq!(access.end_from(&at("new")), [PERSON]);
    assert_eq!(access.user(&token), None);
}
