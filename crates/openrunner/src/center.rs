//! The other servers of the owner that this one shows and manages. Such a
//! member joins with a code that the web interface gave out, gets a token of
//! its own and then keeps a connection open. The file of the members holds
//! only the hashes of their tokens.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use openrunner_protocol::link::{Answer, Caller, Link, LinkError, Pace, Serve, UNKNOWN_CALL};
use openrunner_protocol::timestamp::millisecond_utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::distribution::{self, Distributor, LOOK, PRESENT, REPOSITORIES, Rule, TOKEN};
use crate::files::{self, Access, FileError};
use crate::member::{HELLO, Membership};
use crate::password::PasswordError;
use crate::serve::one_line;
use crate::token::{self, TokenHash};

const FILE: &str = "servers.json";

/// Where a server sends its [`Join`].
pub const JOIN_PATH: &str = "/api/member/join";

/// Where a member opens its connection.
pub const LINK_PATH: &str = "/api/member/link";

/// Where a member tells that it leaves.
pub const LEAVE_PATH: &str = "/api/member/leave";

/// The most members of a center.
pub const MEMBER_LIMIT: usize = 100;

/// The most removed members that are told so.
const REMOVED_LIMIT: usize = 200;

/// How long a code can be used.
pub const CODE_LIFE: Duration = Duration::from_mins(10);

/// The longest name of a member.
const NAME_LIMIT: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum CenterError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{0}: not the file of the servers")]
    Broken(PathBuf),
    #[error("the code is wrong, was used or is older than 10 minutes")]
    Code,
    #[error("the name of the server is not one")]
    Name,
    #[error("another server has this name")]
    Taken,
    #[error("this server belongs to a center itself")]
    IsMember,
    #[error("the rule for the repositories cannot be used")]
    Rule,
    #[error("the server was removed")]
    Gone,
    #[error("the center has {MEMBER_LIMIT} servers already")]
    Full,
    #[error(transparent)]
    Random(#[from] PasswordError),
}

/// Why the connection of a member ended.
#[derive(Debug, thiserror::Error)]
pub enum KeepError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Center(#[from] CenterError),
}

/// The wait before a member that did not tell what it is is asked again.
const HELLO_AGAIN: Duration = Duration::from_secs(1);

/// A member in the file.
#[derive(Clone, Serialize, Deserialize)]
struct Member {
    /// Names the member in the addresses of the web interface.
    id: String,
    name: String,
    token_hash: String,
    #[serde(default)]
    rule: Rule,
    /// What it told of itself last.
    #[serde(default)]
    about: Option<About>,
    /// When it was connected last.
    #[serde(default)]
    seen_at: Option<String>,
}

/// The file.
#[derive(Default, Serialize, Deserialize)]
struct Stored {
    members: Vec<Member>,
    /// The hashes of the tokens of removed members, the oldest first. Such
    /// a member closes what it opened for the center, and one that is only
    /// unknown, say to a center that lost its files, does not.
    #[serde(default)]
    removed: Vec<String>,
}

/// Whose token it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    /// The member with this id.
    Member(String),
    Removed,
    Nobody,
}

/// What a server sends to become a member. It has no `Debug`, so that the
/// code reaches no log.
#[derive(Serialize, Deserialize)]
pub struct Join {
    pub code: String,
    pub name: String,
}

/// What a new member gets. It has no `Debug`, so that the token reaches no
/// log.
#[derive(Serialize, Deserialize)]
pub struct Joined {
    pub token: String,
}

/// A member as the web interface shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// What it told of itself last; none before it did.
    pub about: Option<About>,
    /// When it was connected last; none while it is and before it ever was.
    pub seen_at: Option<String>,
    pub rule: Rule,
}

/// What a member tells of itself when it connects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// The number of the calls that it knows.
    pub protocol: u32,
    pub version: String,
    pub os: String,
    pub architecture: String,
}

impl About {
    /// The answer of a member, if it is one that can be shown.
    fn of(answer: Value) -> Option<Self> {
        let about: Self = serde_json::from_value(answer).ok()?;
        let is_short = |text: &String| {
            text.len() <= NAME_LIMIT && text.bytes().all(|byte| byte.is_ascii_graphic())
        };
        let is_shown = [&about.version, &about.os, &about.architecture]
            .into_iter()
            .all(is_short);
        is_shown.then_some(about)
    }
}

struct Code {
    hash: TokenHash,
    made: Instant,
}

/// The open connection of a member.
struct Online {
    /// Tells it from a later connection of the same member.
    number: u64,
    caller: Caller,
    about: Option<About>,
    /// The connection ends when this is dropped.
    _open: oneshot::Sender<()>,
}

/// The members and their connections.
pub struct Center {
    path: PathBuf,
    /// The name of this server, which no member may have.
    machine: String,
    /// The center of this server, which cannot be one then.
    own: Membership,
    code: RefCell<Option<Code>>,
    online: RefCell<HashMap<String, Online>>,
    last: Cell<u64>,
    /// The repositories for the members; none in a process that serves no
    /// web interface.
    distributor: OnceCell<Rc<Distributor>>,
}

/// Whether the server of `data_dir` is a center with members.
///
/// # Errors
///
/// Fails when the file of the members cannot be read. One that is broken
/// counts as a center.
pub fn has_members(data_dir: &Path) -> Result<bool, FileError> {
    let text = files::read_text_if_present(&data_dir.join(FILE), Access::Private)?;
    let has_members = |text: String| {
        let stored = serde_json::from_str::<Stored>(&text);
        stored.map_or(true, |stored| !stored.members.is_empty())
    };
    Ok(text.is_some_and(has_members))
}

/// Whether `name` is the name of a machine that can stand at the start of
/// the name of a registration.
fn is_name(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    !name.is_empty()
        && name.len() <= NAME_LIMIT
        && !name.starts_with('.')
        && name.bytes().all(allowed)
}

impl Center {
    /// The center `machine` with its file in `data_dir`.
    #[must_use]
    pub fn new(data_dir: &Path, machine: &str) -> Self {
        Self {
            path: data_dir.join(FILE),
            own: Membership::new(data_dir),
            machine: machine.to_owned(),
            code: RefCell::default(),
            online: RefCell::default(),
            last: Cell::default(),
            distributor: OnceCell::new(),
        }
    }

    /// Gives the members the repositories of `distributor`.
    pub fn distribute(&self, distributor: Rc<Distributor>) {
        // The process has one.
        self.distributor.set(distributor).ok();
    }

    /// Lets the members read their repositories again.
    pub fn tell_members(&self) {
        if let Some(distributor) = self.distributor.get() {
            distributor.tell();
        }
    }

    /// The members; none without the file. Each call reads the file.
    fn stored(&self) -> Result<Stored, CenterError> {
        let Some(text) = files::read_text_if_present(&self.path, Access::Private)? else {
            return Ok(Stored::default());
        };
        serde_json::from_str(&text).map_err(|_| CenterError::Broken(self.path.clone()))
    }

    fn write(&self, stored: &Stored) -> Result<(), CenterError> {
        let text =
            serde_json::to_string(stored).map_err(|_| CenterError::Broken(self.path.clone()))?;
        Ok(files::write_private_for_owner(&self.path, text.as_bytes())?)
    }

    /// A new code, which ends the one before.
    ///
    /// # Errors
    ///
    /// Fails when this server is a member itself and when the system gives
    /// no random bytes.
    pub fn make_code(&self) -> Result<String, CenterError> {
        if self.own.is_taken() {
            return Err(CenterError::IsMember);
        }
        let code = token::random()?;
        self.code.replace(Some(Code {
            hash: TokenHash::of(&code),
            made: Instant::now(),
        }));
        Ok(code)
    }

    /// Ends the code that is out.
    pub fn end_code(&self) {
        self.code.take();
    }

    fn is_code(&self, given: &str) -> bool {
        let known = self.code.borrow();
        known
            .as_ref()
            .is_some_and(|code| code.made.elapsed() < CODE_LIFE && code.hash.verifies(given))
    }

    /// Takes the server that sends `join` as a member. The code ends with
    /// it; a refused name leaves the code good for another try.
    ///
    /// # Errors
    ///
    /// Fails when the code is not good, the name cannot be used, the center
    /// is full or the file cannot be used. Nothing is changed then.
    pub fn join(&self, join: &Join) -> Result<Joined, CenterError> {
        if !self.is_code(&join.code) {
            return Err(CenterError::Code);
        }
        if !is_name(&join.name) {
            return Err(CenterError::Name);
        }
        let mut stored = self.stored()?;
        let members = &mut stored.members;
        let has_name = |name: &str| name.eq_ignore_ascii_case(&join.name);
        if has_name(&self.machine) || members.iter().any(|member| has_name(&member.name)) {
            return Err(CenterError::Taken);
        }
        if members.len() >= MEMBER_LIMIT {
            return Err(CenterError::Full);
        }
        let token = token::random()?;
        members.push(Member {
            id: token::random()?,
            name: join.name.clone(),
            token_hash: TokenHash::of(&token).to_string(),
            rule: Rule::default(),
            about: None,
            seen_at: None,
        });
        self.write(&stored)?;
        self.code.take();
        Ok(Joined { token })
    }

    /// Whose `token` it is.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be used.
    pub fn known(&self, token: &str) -> Result<Known, CenterError> {
        let is_its = |hash: &String| {
            let hash = hash.parse::<TokenHash>();
            hash.is_ok_and(|hash| hash.verifies(token))
        };
        let stored = self.stored()?;
        let mut members = stored.members.into_iter();
        Ok(match members.find(|member| is_its(&member.token_hash)) {
            Some(member) => Known::Member(member.id),
            None if stored.removed.iter().any(is_its) => Known::Removed,
            None => Known::Nobody,
        })
    }

    /// Gives the member `id` another rule for its repositories; returns
    /// false when there is none.
    ///
    /// # Errors
    ///
    /// Fails when the rule cannot be kept or the file cannot be used.
    pub fn set_rule(&self, id: &str, rule: Rule) -> Result<bool, CenterError> {
        if !rule.is_valid() {
            return Err(CenterError::Rule);
        }
        let mut stored = self.stored()?;
        let mut members = stored.members.iter_mut();
        let Some(member) = members.find(|member| member.id == id) else {
            return Ok(false);
        };
        member.rule = rule;
        self.write(&stored)?;
        self.tell_members();
        Ok(true)
    }

    fn rule_of(&self, id: &str) -> Result<Rule, CenterError> {
        let mut members = self.stored()?.members.into_iter();
        let member = members.find(|member| member.id == id);
        member.map(|member| member.rule).ok_or(CenterError::Gone)
    }

    /// Removes the member `id`, whose token and connection end at once;
    /// returns false when there is none.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be used; the member stays then.
    pub fn remove(&self, id: &str) -> Result<bool, CenterError> {
        let mut stored = self.stored()?;
        let mut members = stored.members.iter();
        let Some(at) = members.position(|member| member.id == id) else {
            return Ok(false);
        };
        let member = stored.members.remove(at);
        if stored.removed.len() >= REMOVED_LIMIT {
            stored.removed.remove(0);
        }
        stored.removed.push(member.token_hash);
        self.write(&stored)?;
        self.online.borrow_mut().remove(id);
        Ok(true)
    }

    /// Every member, in the order they joined.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be used.
    pub fn servers(&self) -> Result<Vec<ServerView>, CenterError> {
        let online = self.online.borrow();
        let view = |member: Member| ServerView {
            connected: online.contains_key(&member.id),
            about: online
                .get(&member.id)
                .and_then(|it| it.about.clone())
                .or(member.about),
            seen_at: member.seen_at.filter(|_| !online.contains_key(&member.id)),
            id: member.id,
            name: member.name,
            rule: member.rule,
        };
        Ok(self.stored()?.members.into_iter().map(view).collect())
    }

    /// The id of the member called `name`; none when there is none.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be used.
    pub fn named(&self, name: &str) -> Result<Option<String>, CenterError> {
        let mut members = self.stored()?.members.into_iter();
        let member = members.find(|member| member.name.eq_ignore_ascii_case(name));
        Ok(member.map(|member| member.id))
    }

    /// The name of the member `id` for the log; its id when the file cannot
    /// be used or the member is gone.
    pub fn name_of(&self, id: &str) -> String {
        let members = self.stored().map(|stored| stored.members);
        let mut members = members.unwrap_or_default().into_iter();
        let member = members.find(|member| member.id == id);
        member.map_or_else(|| id.to_owned(), |member| one_line(&member.name))
    }

    /// Notes that the member `id` is connected now, with what it told of
    /// itself. One that was removed leaves no note.
    fn note(&self, id: &str, about: Option<&About>) -> Result<(), CenterError> {
        let mut stored = self.stored()?;
        let mut members = stored.members.iter_mut();
        let Some(member) = members.find(|member| member.id == id) else {
            return Ok(());
        };
        member.seen_at = Some(millisecond_utc(SystemTime::now()));
        if about.is_some() {
            member.about = about.cloned();
        }
        self.write(&stored)
    }

    /// Calls the member `id`; none when it is not connected.
    #[must_use]
    pub fn caller(&self, id: &str) -> Option<Caller> {
        let online = self.online.borrow();
        online.get(id).map(|online| online.caller.clone())
    }

    /// Keeps the connection of the member `id` on the upgraded `stream`
    /// until it ends. A new connection of a member ends its old one.
    ///
    /// # Errors
    ///
    /// Fails when the connection breaks, the member does not keep to the
    /// protocol or the file cannot be used.
    pub async fn keep<S>(&self, id: &str, stream: S, pace: Pace) -> Result<(), KeepError>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let (caller, calls) = openrunner_protocol::link::caller();
        let (open, closed) = oneshot::channel();
        let number = self.last.get() + 1;
        self.last.set(number);
        let online = Online {
            number,
            caller: caller.clone(),
            about: None,
            _open: open,
        };
        self.online.borrow_mut().insert(id.to_owned(), online);
        let _entry = Entry {
            center: self,
            id,
            number,
        };
        let served = OfMember { center: self, id };
        let link = Link::accepted(stream).await;
        let ended = tokio::select! {
            ended = link.run(&served, calls, pace) => ended.map_err(KeepError::from),
            greeted = self.greet(id, number, &caller) => greeted.map_err(KeepError::from),
            // The member was removed or has a newer connection.
            _ = closed => Ok(()),
        };
        self.note(id, None)?;
        ended
    }
}

impl Center {
    /// Asks the member `id` what it is until it tells, and keeps the answer
    /// beside the connection `number`. Only a failure ends it, since its end is the one
    /// of the connection.
    async fn greet(&self, id: &str, number: u64, caller: &Caller) -> Result<(), CenterError> {
        let answer = loop {
            if let Ok(Ok(answer)) = caller.call(HELLO, Value::Null).await {
                break answer;
            }
            tokio::time::sleep(HELLO_AGAIN).await;
        };
        let about = About::of(answer);
        self.note(id, about.as_ref())?;
        self.set_about(id, number, about);
        if let Some(distributor) = self.distributor.get() {
            let mut changes = distributor.changes();
            loop {
                // A member that misses it reads again by itself.
                caller.call(LOOK, Value::Null).await.ok();
                if changes.changed().await.is_err() {
                    break;
                }
            }
        }
        std::future::pending().await
    }

    /// Keeps what the member `id` told beside its connection `number`.
    fn set_about(&self, id: &str, number: u64, about: Option<About>) {
        let mut online = self.online.borrow_mut();
        let entry = online.get_mut(id).filter(|it| it.number == number);
        if let Some(entry) = entry {
            entry.about = about;
        }
    }
}

/// Takes a connection from the table when it ends, also when its task is
/// cut.
struct Entry<'a> {
    center: &'a Center,
    id: &'a str,
    number: u64,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        let mut online = self.center.online.borrow_mut();
        if online
            .get(self.id)
            .is_some_and(|it| it.number == self.number)
        {
            online.remove(self.id);
        }
    }
}

/// What a member may ask of the center.
struct OfMember<'a> {
    center: &'a Center,
    id: &'a str,
}

/// The repository that a member asks about.
#[derive(Deserialize)]
struct Wanted {
    url: String,
}

impl Serve for OfMember<'_> {
    async fn serve(&self, name: &str, body: Value) -> Answer {
        let distributor = self.center.distributor.get();
        let distributor = distributor.ok_or("the center has no repositories")?;
        let rule = self.center.rule_of(self.id);
        let rule = rule.map_err(|error| error.to_string())?;
        match name {
            REPOSITORIES => {
                let about = self
                    .about()
                    .ok_or("the center does not know this server yet")?;
                let limit = body["limit"]
                    .as_u64()
                    .and_then(|it| usize::try_from(it).ok());
                let limit = limit.unwrap_or(distribution::MEMBER_LIMIT);
                let share = distributor.share(&rule, &about.os, &about.architecture, limit);
                serde_json::to_value(share.await?).map_err(|error| error.to_string())
            }
            TOKEN => {
                let wanted: Wanted =
                    serde_json::from_value(body).map_err(|_| "no repository was named")?;
                let token = distributor.token_for(&rule, &wanted.url).await?;
                Ok(json!({ "token": token.expose() }))
            }
            PRESENT => {
                let wanted: Wanted =
                    serde_json::from_value(body).map_err(|_| "no repository was named")?;
                let present = distributor.present_for(&rule, &wanted.url).await?;
                Ok(json!({ "url": present.map(|url| url.as_str().to_owned()) }))
            }
            _ => Err(UNKNOWN_CALL.to_owned()),
        }
    }
}

impl OfMember<'_> {
    fn about(&self) -> Option<About> {
        let online = self.center.online.borrow();
        online.get(self.id)?.about.clone()
    }
}

#[cfg(test)]
#[path = "center_tests.rs"]
mod tests;
