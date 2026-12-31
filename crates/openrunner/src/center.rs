//! The other servers of the owner that this one shows and manages. Such a
//! member joins with a code that the web interface gave out, gets a token of
//! its own and then keeps a connection open. The file of the members holds
//! only the hashes of their tokens.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use openrunner_protocol::link::{Answer, Caller, Link, LinkError, Pace, Serve, UNKNOWN_CALL};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::files::{self, Access, FileError};
use crate::member::{HELLO, Membership};
use crate::password::PasswordError;
use crate::token::{self, TokenHash};

const FILE: &str = "servers.json";

/// Where a server sends its [`Join`].
pub const JOIN_PATH: &str = "/api/member/join";

/// Where a member opens its connection.
pub const LINK_PATH: &str = "/api/member/link";

/// The most members of a center.
pub const MEMBER_LIMIT: usize = 100;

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
    #[error("the center has {MEMBER_LIMIT} servers already")]
    Full,
    #[error(transparent)]
    Random(#[from] PasswordError),
}

/// A member in the file.
#[derive(Clone, Serialize, Deserialize)]
struct Member {
    /// Names the member in the addresses of the web interface.
    id: String,
    name: String,
    token_hash: String,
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
    /// What it told of itself; none before it did.
    pub about: Option<About>,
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
}

/// Whether the server of `data_dir` is a center with members.
///
/// # Errors
///
/// Fails when the file of the members cannot be read. One that is broken
/// counts as a center.
pub fn has_members(data_dir: &Path) -> Result<bool, FileError> {
    let text = files::read_text_if_present(&data_dir.join(FILE), Access::Private)?;
    Ok(text.is_some_and(|text| text.trim() != "[]"))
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
        }
    }

    /// The members; none without the file. Each call reads the file.
    fn members(&self) -> Result<Vec<Member>, CenterError> {
        let Some(text) = files::read_text_if_present(&self.path, Access::Private)? else {
            return Ok(Vec::new());
        };
        serde_json::from_str(&text).map_err(|_| CenterError::Broken(self.path.clone()))
    }

    fn write(&self, members: &[Member]) -> Result<(), CenterError> {
        let text =
            serde_json::to_string(members).map_err(|_| CenterError::Broken(self.path.clone()))?;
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
        let mut members = self.members()?;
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
        });
        self.write(&members)?;
        self.code.take();
        Ok(Joined { token })
    }

    /// The id of the member with `token`.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be used.
    pub fn member(&self, token: &str) -> Result<Option<String>, CenterError> {
        let is_its = |member: &Member| {
            let hash = member.token_hash.parse::<TokenHash>();
            hash.is_ok_and(|hash| hash.verifies(token))
        };
        let members = self.members()?;
        Ok(members.into_iter().find(is_its).map(|member| member.id))
    }

    /// Removes the member `id`, whose token and connection end at once;
    /// returns false when there is none.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be used; the member stays then.
    pub fn remove(&self, id: &str) -> Result<bool, CenterError> {
        let mut members = self.members()?;
        let before = members.len();
        members.retain(|member| member.id != id);
        if members.len() == before {
            return Ok(false);
        }
        self.write(&members)?;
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
            about: online.get(&member.id).and_then(|it| it.about.clone()),
            id: member.id,
            name: member.name,
        };
        Ok(self.members()?.into_iter().map(view).collect())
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
    /// Fails when the connection breaks or the member does not keep to the
    /// protocol.
    pub async fn keep<S>(&self, id: &str, stream: S, pace: Pace) -> Result<(), LinkError>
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
        let link = Link::accepted(stream).await;
        tokio::select! {
            ended = link.run(&OfMember, calls, pace) => ended,
            () = self.greet(id, number, &caller) => Ok(()),
            // The member was removed or has a newer connection.
            _ = closed => Ok(()),
        }
    }
}

impl Center {
    /// Asks the member `id` what it is and keeps the answer beside the
    /// connection `number`. It does not end, so that it ends no connection.
    async fn greet(&self, id: &str, number: u64, caller: &Caller) {
        if let Ok(Ok(answer)) = caller.call(HELLO, Value::Null).await {
            let mut online = self.online.borrow_mut();
            let entry = online.get_mut(id).filter(|it| it.number == number);
            if let Some(entry) = entry {
                entry.about = About::of(answer);
            }
        }
        std::future::pending::<()>().await;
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
struct OfMember;

impl Serve for OfMember {
    fn serve(&self, _name: &str, _body: Value) -> impl Future<Output = Answer> {
        std::future::ready(Err(UNKNOWN_CALL.to_owned()))
    }
}

#[cfg(test)]
#[path = "center_tests.rs"]
mod tests;
