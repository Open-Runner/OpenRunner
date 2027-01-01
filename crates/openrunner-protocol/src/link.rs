//! The connection between two servers of one owner: the center, whose web
//! interface shows every server, and a member, which opens the connection
//! and keeps it open. Both sides may call the other one.
//!
//! Each message is one JSON text: a call with a number, a name and a body,
//! or the answer with the number of its call. What the other side sends is
//! not trusted: a message has a size limit, the calls that run at once are
//! bounded, and a side that sends nothing for [`Pace::silence`] is gone.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, SplitSink, SplitStream};
use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::{Client, Upgraded};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{self, Message};
use url::Url;

use crate::github::Secret;
use crate::websocket::{self, UpgradeError};

/// The largest message. The largest answer is 256 KiB of a log, of which
/// JSON writes a control character with six.
pub const MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// The own calls that wait for their answer at once.
pub const WAITING_LIMIT: usize = 32;

/// The calls of the other side that are carried out or whose answer is not sent
/// yet, so that a side that reads no answers cannot fill the memory of this
/// one. It is more than [`WAITING_LIMIT`], since a caller that gave up makes
/// room for a new call while the old one still runs.
pub const RUNNING_LIMIT: usize = 2 * WAITING_LIMIT;

/// How long a caller waits for an answer, and how long a call may run.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(20);

/// The code of the answer to a call that this version does not know.
pub const UNKNOWN_CALL: &str = "unknown_call";
/// The code of the answer to a call that ran into [`ANSWER_LIMIT`].
pub const CALL_TIMEOUT: &str = "timeout";

/// No error holds the address or the token.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error(transparent)]
    Open(#[from] UpgradeError),
    #[error("the connection failed")]
    Socket(#[from] tungstenite::Error),
    #[error("the other server sent a message that is not one of this protocol")]
    Message,
    #[error("the other server sent more calls at once than the protocol allows")]
    TooManyCalls,
    #[error("the other server sent nothing for {0:?}")]
    Silent(Duration),
    #[error("a message was not taken within {0:?}")]
    Stalled(Duration),
}

/// Why a call has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    #[error("the server is not connected")]
    Offline,
    #[error("the server did not answer in time")]
    Timeout,
}

/// The answer of the other side: a value, or the code of a refusal.
pub type Answer = Result<Value, String>;

/// How often a side is heard of.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The wait between two pings. A proxy in front of the center may cut a
    /// connection that is idle for a minute.
    pub ping: Duration,
    /// The other side is gone after this long without a message.
    pub silence: Duration,
}

impl Pace {
    pub const USUAL: Self = Self {
        ping: Duration::from_secs(20),
        silence: Duration::from_secs(50),
    };
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Frame {
    Call {
        id: u64,
        name: String,
        #[serde(default)]
        body: Value,
    },
    Answer {
        id: u64,
        #[serde(default)]
        body: Value,
    },
    Refusal {
        id: u64,
        code: String,
    },
    /// A message of a newer version.
    #[serde(other)]
    Unknown,
}

/// A call on its way to the connection.
pub struct Outgoing {
    name: &'static str,
    body: Value,
    reply: oneshot::Sender<Answer>,
}

/// The calls that a [`Caller`] sends to its connection.
pub type Calls = mpsc::Receiver<Outgoing>;

/// Calls the other side.
#[derive(Clone, Debug)]
pub struct Caller(mpsc::Sender<Outgoing>);

/// A caller, and its calls for [`run`].
#[must_use]
pub fn caller() -> (Caller, Calls) {
    let (sender, calls) = mpsc::channel(WAITING_LIMIT);
    (Caller(sender), calls)
}

impl Caller {
    /// Calls `name` with `body`.
    ///
    /// # Errors
    ///
    /// Fails when the connection has ended or ends before the answer, and
    /// when no answer comes within [`ANSWER_LIMIT`].
    pub async fn call(&self, name: &'static str, body: Value) -> Result<Answer, CallError> {
        let (reply, answer) = oneshot::channel();
        let outgoing = Outgoing { name, body, reply };
        let asked = async {
            let sent = self.0.send(outgoing).await;
            sent.map_err(|_| CallError::Offline)?;
            answer.await.map_err(|_| CallError::Offline)
        };
        let asked = tokio::time::timeout(ANSWER_LIMIT, asked).await;
        asked.unwrap_or(Err(CallError::Timeout))
    }

    /// Whether the connection has ended.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }
}

/// Carries out the calls of the other side.
pub trait Serve {
    /// The answer to the call `name`; [`UNKNOWN_CALL`] for one that is not
    /// known.
    fn serve(&self, name: &str, body: Value) -> impl Future<Output = Answer>;
}

/// An open connection.
pub struct Link<S>(WebSocketStream<S>);

fn config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_frame_size(Some(MESSAGE_BYTES))
        .max_message_size(Some(MESSAGE_BYTES))
}

/// Opens the connection of a member to the center at `url`. `client` must
/// speak HTTP/1.1 only, as [`crate::http::upgrade_client`] does.
///
/// # Errors
///
/// Fails when the center does not upgrade the connection.
pub async fn connect(
    client: &Client,
    url: &Url,
    token: &Secret,
) -> Result<Link<Upgraded>, UpgradeError> {
    let upgraded = websocket::upgrade(client, url, token).await?;
    Ok(Link(
        WebSocketStream::from_raw_socket(upgraded, Role::Client, Some(config())).await,
    ))
}

impl<S: AsyncRead + AsyncWrite + Unpin> Link<S> {
    /// The connection of the center on the upgraded `stream` of a member.
    pub async fn accepted(stream: S) -> Self {
        Self(WebSocketStream::from_raw_socket(stream, Role::Server, Some(config())).await)
    }

    /// Carries the `calls` of this side to the other one, and the calls of
    /// the other one to `server`, until the other side closes the connection
    /// or no caller is left.
    ///
    /// # Errors
    ///
    /// Fails when the connection breaks, and when the other side sends what
    /// is no message or falls silent.
    pub async fn run(self, server: &impl Serve, calls: Calls, pace: Pace) -> Result<(), LinkError> {
        let (sink, stream) = self.0.split();
        let (out, messages) = mpsc::unbounded_channel();
        tokio::select! {
            ended = write(sink, messages, pace.silence) => ended,
            ended = read(stream, server, calls, &out, pace) => ended,
        }
    }
}

/// A message on its way out. The answer to a call keeps the place of the call
/// until it is sent.
type Queued = (Message, Option<OwnedSemaphorePermit>);

/// Writes `messages`. It has a place of its own, so that a slow reader on
/// the other side does not keep this side from reading.
async fn write<S: AsyncRead + AsyncWrite + Unpin>(
    mut sink: SplitSink<WebSocketStream<S>, Message>,
    mut messages: mpsc::UnboundedReceiver<Queued>,
    limit: Duration,
) -> Result<(), LinkError> {
    while let Some((message, _permit)) = messages.recv().await {
        let sent = tokio::time::timeout(limit, sink.send(message)).await;
        sent.map_err(|_| LinkError::Stalled(limit))??;
    }
    Ok(())
}

/// What waits for an answer of the other side.
#[derive(Default)]
struct Waiting {
    last: u64,
    replies: HashMap<u64, oneshot::Sender<Answer>>,
}

impl Waiting {
    /// Whether one more call may wait. A caller that gave up leaves its
    /// place.
    fn has_room(&mut self) -> bool {
        if self.replies.len() >= WAITING_LIMIT {
            self.replies.retain(|_, reply| !reply.is_closed());
        }
        self.replies.len() < WAITING_LIMIT
    }

    fn add(&mut self, call: Outgoing) -> Frame {
        self.last += 1;
        self.replies.insert(self.last, call.reply);
        Frame::Call {
            id: self.last,
            name: call.name.to_owned(),
            body: call.body,
        }
    }

    /// Gives `answer` to its caller; one that nobody waits for is dropped.
    fn end(&mut self, id: u64, answer: Answer) {
        if let Some(reply) = self.replies.remove(&id) {
            // The caller may have given up.
            reply.send(answer).ok();
        }
    }
}

/// `frame` as a message. A frame holds only what JSON can write.
fn message(frame: &Frame) -> Result<Message, LinkError> {
    let text = serde_json::to_string(frame).map_err(|_| LinkError::Message)?;
    Ok(Message::text(text))
}

/// The answer to the call `id` as a frame.
fn answered(id: u64, answer: Answer) -> Frame {
    match answer {
        Ok(body) => Frame::Answer { id, body },
        Err(code) => Frame::Refusal { id, code },
    }
}

async fn read<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: SplitStream<WebSocketStream<S>>,
    server: &impl Serve,
    mut calls: Calls,
    out: &mpsc::UnboundedSender<Queued>,
    pace: Pace,
) -> Result<(), LinkError> {
    let mut waiting = Waiting::default();
    let mut running = FuturesUnordered::new();
    let free = Arc::new(Semaphore::new(RUNNING_LIMIT));
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval(pace.ping);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let has_room = waiting.has_room();
        let (frame, permit) = tokio::select! {
            next = stream.next() => {
                heard = Instant::now();
                match incoming(next)? {
                    Incoming::End => return Ok(()),
                    Incoming::Nothing => continue,
                    Incoming::Call { id, name, body } => {
                        let permit = Arc::clone(&free).try_acquire_owned();
                        let permit = permit.map_err(|_| LinkError::TooManyCalls)?;
                        running.push(async move {
                            let call = server.serve(&name, body);
                            let answer = tokio::time::timeout(ANSWER_LIMIT, call).await;
                            let answer = answer.unwrap_or(Err(CALL_TIMEOUT.to_owned()));
                            (answered(id, answer), Some(permit))
                        });
                        continue;
                    }
                    Incoming::Ended { id, answer } => {
                        waiting.end(id, answer);
                        continue;
                    }
                }
            },
            call = calls.recv(), if has_room => match call {
                Some(call) => (waiting.add(call), None),
                None => return Ok(()),
            },
            Some(answer) = running.next() => answer,
            _ = ping.tick() => {
                if heard.elapsed() >= pace.silence {
                    return Err(LinkError::Silent(pace.silence));
                }
                // The writer ends only together with this reader.
                out.send((Message::Ping(tungstenite::Bytes::new()), None)).ok();
                continue;
            }
        };
        out.send((message(&frame)?, permit)).ok();
    }
}

/// What a message of the other side asks for.
enum Incoming {
    /// The other side closed the connection.
    End,
    Nothing,
    Call {
        id: u64,
        name: String,
        body: Value,
    },
    /// The answer to an own call.
    Ended {
        id: u64,
        answer: Answer,
    },
}

fn incoming(next: Option<Result<Message, tungstenite::Error>>) -> Result<Incoming, LinkError> {
    let text = match next.transpose()? {
        None | Some(Message::Close(_)) => return Ok(Incoming::End),
        Some(Message::Text(text)) => text,
        Some(Message::Ping(_) | Message::Pong(_)) => return Ok(Incoming::Nothing),
        Some(_) => return Err(LinkError::Message),
    };
    let frame = serde_json::from_str(&text).map_err(|_| LinkError::Message)?;
    Ok(match frame {
        Frame::Call { id, name, body } => Incoming::Call { id, name, body },
        Frame::Answer { id, body } => Incoming::Ended {
            id,
            answer: Ok(body),
        },
        Frame::Refusal { id, code } => Incoming::Ended {
            id,
            answer: Err(code),
        },
        Frame::Unknown => Incoming::Nothing,
    })
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
