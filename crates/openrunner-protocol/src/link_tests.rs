use serde_json::json;
use tokio::io::DuplexStream;

use super::*;

/// Answers `echo` with its body, `slow` with its body after a second and
/// `never` not at all.
struct Echo;

impl Serve for Echo {
    async fn serve(&self, name: &str, body: Value) -> Answer {
        match name {
            "echo" => Ok(body),
            "slow" => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok(body)
            }
            "never" => std::future::pending().await,
            _ => Err(UNKNOWN_CALL.to_owned()),
        }
    }
}

/// A stream between two sides that holds more than the largest message.
fn streams() -> (DuplexStream, DuplexStream) {
    tokio::io::duplex(2 * MESSAGE_BYTES)
}

/// A side of the connection that sends what it likes.
async fn hostile(stream: DuplexStream) -> WebSocketStream<DuplexStream> {
    let config = WebSocketConfig::default().max_write_buffer_size(usize::MAX);
    WebSocketStream::from_raw_socket(stream, Role::Client, Some(config)).await
}

async fn member(stream: DuplexStream) -> Link<DuplexStream> {
    Link(WebSocketStream::from_raw_socket(stream, Role::Client, Some(config())).await)
}

/// Runs `work` with the caller of each side of an open connection.
async fn connected<T>(work: impl AsyncFnOnce(Caller, Caller) -> T) -> T {
    let (one, other) = streams();
    let (center, center_calls) = caller();
    let (of_member, member_calls) = caller();
    let accepted = Link::accepted(one).await;
    let opened = member(other).await;
    tokio::select! {
        ended = accepted.run(&Echo, center_calls, Pace::USUAL) => panic!("center: {ended:?}"),
        ended = opened.run(&Echo, member_calls, Pace::USUAL) => panic!("member: {ended:?}"),
        done = work(center, of_member) => done,
    }
}

/// How the center ends when the other side sends `messages`.
async fn end_after(messages: impl IntoIterator<Item = Message>) -> Result<(), LinkError> {
    let (one, other) = streams();
    let mut peer = hostile(other).await;
    for message in messages {
        peer.send(message).await.unwrap();
    }
    let (_caller, calls) = caller();
    let accepted = Link::accepted(one).await;
    tokio::time::timeout(
        Duration::from_secs(1),
        accepted.run(&Echo, calls, Pace::USUAL),
    )
    .await
    .expect("the center ends the connection")
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn both_sides_call_each_other_and_each_answer_reaches_its_caller() {
    connected(async |center, member| {
        let (slow, fast, back) = tokio::join!(
            center.call("slow", json!({ "of": "slow" })),
            center.call("echo", json!({ "of": "fast" })),
            member.call("echo", json!([1, null, "ş"])),
        );
        assert_eq!(slow, Ok(Ok(json!({ "of": "slow" }))));
        assert_eq!(fast, Ok(Ok(json!({ "of": "fast" }))));
        assert_eq!(back, Ok(Ok(json!([1, null, "ş"]))));
    })
    .await;
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_call_of_a_newer_version_is_refused_and_the_connection_stays() {
    connected(async |center, _member| {
        let refused = center.call("of_a_newer_version", Value::Null).await;
        assert_eq!(refused, Ok(Err("unknown_call".to_owned())));
        assert_eq!(center.call("echo", json!(1)).await, Ok(Ok(json!(1))));
    })
    .await;
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_call_without_an_answer_ends_in_time_and_the_connection_stays() {
    connected(async |center, _member| {
        let started = Instant::now();
        let ended = center.call("never", Value::Null).await;
        assert!(
            matches!(ended, Err(CallError::Timeout) | Ok(Err(_))),
            "{ended:?}"
        );
        assert_eq!(started.elapsed().as_secs(), 20);
        assert_eq!(center.call("echo", json!(1)).await, Ok(Ok(json!(1))));
    })
    .await;
}

// A call that never ends gives its place back, else a few of them would
// use up what one side may run.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn calls_that_never_end_give_their_places_back() {
    let (one, other) = streams();
    let mut peer = hostile(other).await;
    let (_caller, calls) = caller();
    let accepted = Link::accepted(one).await;
    let asks = async {
        for id in 0..2 * RUNNING_LIMIT {
            if id == RUNNING_LIMIT {
                tokio::time::sleep(ANSWER_LIMIT + Duration::from_secs(1)).await;
            }
            let call = format!(r#"{{"kind":"call","id":{id},"name":"never"}}"#);
            peer.send(Message::text(call)).await.unwrap();
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    tokio::select! {
        ended = accepted.run(&Echo, calls, Pace::USUAL) => panic!("it ended: {ended:?}"),
        () = asks => {}
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_idle_connection_stays_open() {
    connected(async |center, _member| {
        tokio::time::sleep(Duration::from_hours(1)).await;
        assert_eq!(center.call("echo", json!(1)).await, Ok(Ok(json!(1))));
    })
    .await;
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_call_fails_when_the_connection_ends_and_after_it() {
    let (one, other) = streams();
    let (center, calls) = caller();
    let mut peer = hostile(other).await;
    let accepted = Link::accepted(one).await;
    let (ended, waiting, ()) = tokio::join!(
        accepted.run(&Echo, calls, Pace::USUAL),
        center.call("echo", Value::Null),
        async {
            // The call has arrived.
            peer.next().await.unwrap().unwrap();
            peer.close(None).await.unwrap();
        },
    );
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(waiting, Err(CallError::Offline));
    assert!(center.is_closed());
    let later = center.call("echo", Value::Null).await;
    assert_eq!(later, Err(CallError::Offline));
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn what_is_no_message_of_the_protocol_ends_the_connection() {
    let wrong = [
        Message::text("not json"),
        Message::text("[]"),
        Message::text("{}"),
        Message::text(r#"{"kind":"call","name":"echo"}"#),
        Message::text(r#"{"kind":"call","id":-1,"name":"echo"}"#),
        Message::text(r#"{"kind":"refusal","id":1}"#),
        Message::binary(br#"{"kind":"call","id":1,"name":"echo"}"#.to_vec()),
    ];
    for message in wrong {
        let ended = end_after([message.clone()]).await;
        assert!(
            matches!(ended, Err(LinkError::Message)),
            "{message:?}: {ended:?}"
        );
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_message_over_the_limit_ends_the_connection() {
    let long = "x".repeat(MESSAGE_BYTES + 1);
    let ended = end_after([Message::text(long)]).await;
    assert!(matches!(ended, Err(LinkError::Socket(_))), "{ended:?}");
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn more_calls_at_once_than_allowed_end_the_connection() {
    let call = |id| Message::text(format!(r#"{{"kind":"call","id":{id},"name":"never"}}"#));
    let ended = end_after((0..=RUNNING_LIMIT).map(call)).await;
    assert!(matches!(ended, Err(LinkError::TooManyCalls)), "{ended:?}");
}

// The answers would fill the memory of this side.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_side_that_does_not_read_its_answers_ends_the_connection() {
    let (one, other) = tokio::io::duplex(4096);
    let mut peer = hostile(other).await;
    let (_caller, calls) = caller();
    let accepted = Link::accepted(one).await;
    let body = "x".repeat(1000);
    let asks = async {
        for id in 0..10 * RUNNING_LIMIT {
            let call = format!(r#"{{"kind":"call","id":{id},"name":"echo","body":"{body}"}}"#);
            peer.send(Message::text(call)).await.unwrap();
        }
    };
    tokio::select! {
        ended = accepted.run(&Echo, calls, Pace::USUAL) => {
            assert!(matches!(ended, Err(LinkError::TooManyCalls)), "{ended:?}");
        }
        () = asks => panic!("every call was taken"),
    }
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn an_answer_that_was_sent_gives_its_place_back() {
    connected(async |center, _member| {
        for number in 0..3 * RUNNING_LIMIT {
            let answer = center.call("echo", json!(number)).await;
            assert_eq!(answer, Ok(Ok(json!(number))));
        }
    })
    .await;
}

// A newer version may send what this one does not know, and an answer can
// come after its caller gave up.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn unknown_kinds_fields_and_late_answers_are_passed_over() {
    let ended = end_after([
        Message::text(r#"{"kind":"of_a_newer_version","id":"text"}"#),
        Message::text(r#"{"kind":"answer","id":7,"body":1}"#),
        Message::text(r#"{"kind":"refusal","id":8,"code":"late","more":true}"#),
        Message::Close(None),
    ])
    .await;
    assert!(ended.is_ok(), "{ended:?}");
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_side_that_falls_silent_is_gone() {
    let (one, other) = streams();
    let _peer = hostile(other).await;
    let (_caller, calls) = caller();
    let started = Instant::now();
    let accepted = Link::accepted(one).await;
    let ended = accepted.run(&Echo, calls, Pace::USUAL).await;
    assert!(matches!(ended, Err(LinkError::Silent(_))), "{ended:?}");
    // The first ping after the silence of 50 seconds.
    assert_eq!(started.elapsed().as_secs(), 60);
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn the_connection_ends_when_no_caller_is_left() {
    let (one, other) = streams();
    let _peer = hostile(other).await;
    let (caller, calls) = caller();
    drop(caller);
    let accepted = Link::accepted(one).await;
    let ended = accepted.run(&Echo, calls, Pace::USUAL).await;
    assert!(ended.is_ok(), "{ended:?}");
}
