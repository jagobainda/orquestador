use std::net::Ipv4Addr;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::{
    App, CLOSE, FIRST_RESULT, FIRST_TURN, INITIALIZE, PERMISSION, SECOND_END, SECOND_RESULT,
    SECOND_TURN, UNKNOWN_ID, WAIT, assert_contiguous, sequences,
};

const TEXT_FRAME: u8 = 1;
const CLOSE_FRAME: u8 = 8;

struct Socket {
    status: u16,
    stream: BufReader<TcpStream>,
}

impl Socket {
    async fn open(app: &App, target: &str, origin: &str, cookie: &str) -> Self {
        let port = app.port;
        let mut stream = BufReader::new(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap(),
        );
        let head = format!(
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nCookie: {cookie}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut status = 0;
        loop {
            let mut line = String::new();
            let read = timeout(WAIT, stream.read_line(&mut line)).await.unwrap();
            assert!(
                read.unwrap() > 0,
                "connection closed before the response head"
            );
            if let Some(code) = line.strip_prefix("HTTP/1.1 ") {
                status = code[..3].parse().unwrap();
            }
            if line == "\r\n" {
                return Self { status, stream };
            }
        }
    }

    async fn connect(app: &App, run_id: &str, after: u64) -> Self {
        let target = format!("/api/v1/runs/{run_id}/ws?after={after}");
        let socket = Self::open(app, &target, &app.origin(), &app.cookie).await;
        assert_eq!(socket.status, 101);
        socket
    }

    async fn frame(&mut self) -> Option<Value> {
        loop {
            let mut head = [0; 2];
            if timeout(WAIT, self.stream.read_exact(&mut head))
                .await
                .unwrap()
                .is_err()
            {
                return None;
            }
            let length = match head[1] & 0x7f {
                126 => u64::from(self.stream.read_u16().await.unwrap()),
                127 => self.stream.read_u64().await.unwrap(),
                short => u64::from(short),
            };
            let mut payload = vec![0; usize::try_from(length).unwrap()];
            self.stream.read_exact(&mut payload).await.unwrap();
            match head[0] & 0x0f {
                TEXT_FRAME => return Some(serde_json::from_slice(&payload).unwrap()),
                CLOSE_FRAME => return None,
                _ => {}
            }
        }
    }

    async fn through(&mut self, mut done: impl FnMut(&Value) -> bool) -> Vec<Value> {
        let mut frames = Vec::new();
        loop {
            let frame = self.frame().await.expect("frame before the socket closes");
            let finished = done(&frame);
            frames.push(frame);
            if finished {
                return frames;
            }
        }
    }

    async fn until_closed(&mut self) -> Vec<Value> {
        let mut frames = Vec::new();
        while let Some(frame) = self.frame().await {
            frames.push(frame);
        }
        frames
    }
}

fn is_state(state: &'static str) -> impl Fn(&Value) -> bool {
    move |frame| frame["type"] == "run.updated" && frame["data"]["state"] == state
}

fn turn_end(result_id: &'static str) -> impl FnMut(&Value) -> bool {
    let (mut idle, mut reported) = (false, false);
    move |frame| {
        idle |= is_state("idle")(frame);
        reported |= frame["data"]["id"] == result_id;
        idle && reported
    }
}

fn stored_form(frames: &[Value]) -> Vec<Value> {
    frames
        .iter()
        .cloned()
        .map(|mut frame| {
            if frame["type"] == "interaction.opened" {
                frame["data"] = json!({"id": frame["data"]["id"], "kind": frame["data"]["kind"]});
            }
            frame
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn socket_replays_from_the_cursor_and_continues_live_without_gaps() {
    let mut app = App::new().await;
    let serving = app.serve();
    let script = [
        INITIALIZE,
        FIRST_TURN,
        SECOND_TURN,
        PERMISSION,
        SECOND_END,
        CLOSE,
    ];
    let (project_id, _) = app.project("proyecto", &script).await;
    let run_id = app.start(&project_id).await;
    let run_uri = format!("/api/v1/runs/{run_id}");
    let stored = app.settled(&run_id, FIRST_RESULT).await;
    let cursor = stored.len() as u64;
    assert_eq!(app.get(&run_uri).await.json()["cursor"], cursor);

    let mut full = Socket::connect(&app, &run_id, 0).await;
    let replayed = full.through(|frame| frame["seq"] == cursor).await;
    assert_eq!(replayed, stored);
    let mut resumed = Socket::connect(&app, &run_id, cursor - 2).await;
    let tail = resumed.through(|frame| frame["seq"] == cursor).await;
    assert_eq!(sequences(&tail), [cursor - 1, cursor]);
    let mut current = Socket::connect(&app, &run_id, cursor).await;

    let accepted = app
        .post(
            &format!("{run_uri}/messages"),
            json!({"messageId": "22222222-2222-4222-8222-222222222222", "text": "Sigue."}),
        )
        .await;
    assert_eq!(accepted.status, 202);
    let mut live = current
        .through(|frame| frame["type"] == "interaction.opened")
        .await;
    let opened = live.last().unwrap()["data"].clone();
    assert_eq!(opened["kind"], "permission");
    assert_eq!(opened["tool"], "Bash");
    assert!(opened["inputSummary"].as_str().unwrap().contains("echo ok"));
    assert_eq!(
        app.get(&run_uri).await.json()["interactions"],
        json!([opened])
    );
    let answered = app
        .post(
            &format!(
                "{run_uri}/interactions/{}/answer",
                opened["id"].as_str().unwrap()
            ),
            json!({"kind": "permission", "decision": "deny", "remember": false}),
        )
        .await;
    assert_eq!(answered.status, 204);
    live.extend(current.through(turn_end(SECOND_RESULT)).await);
    assert_contiguous(&live, cursor + 1);
    assert!(live.iter().any(|frame| {
        frame["type"] == "transcript.upserted" && frame["data"]["content"]["text"] == "Sigue."
    }));
    let last = live.last().unwrap()["seq"].as_u64().unwrap();
    assert_eq!(full.through(|frame| frame["seq"] == last).await, live);
    assert_eq!(resumed.through(|frame| frame["seq"] == last).await, live);
    let stored_live = stored_form(&live);
    assert_ne!(stored_live, live);
    assert_eq!(
        app.events(&run_id).await[cursor as usize..],
        stored_live[..]
    );
    let mut late = Socket::connect(&app, &run_id, cursor).await;
    assert_eq!(
        late.through(|frame| frame["seq"] == last).await,
        stored_live
    );

    app.stop(&run_id).await;
    let ending = current.until_closed().await;
    assert_contiguous(&ending, last + 1);
    assert!(ending.iter().any(is_state("stopping")));
    assert!(ending.iter().any(is_state("canceled")));
    let all = app.events(&run_id).await;
    assert_eq!(all[last as usize..], ending[..]);
    for socket in [&mut full, &mut resumed, &mut late] {
        assert_eq!(socket.until_closed().await, ending);
    }

    let mut historical = Socket::connect(&app, &run_id, 0).await;
    assert_eq!(historical.until_closed().await, all);
    serving.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn socket_upgrade_is_refused_before_accepting_an_invalid_request() {
    let mut app = App::new().await;
    let serving = app.serve();
    let script = [INITIALIZE, FIRST_TURN, CLOSE];
    let (project_id, _) = app.project("proyecto", &script).await;
    let run_id = app.start(&project_id).await;
    let cursor = app.settled(&run_id, FIRST_RESULT).await.len() as u64;
    let run_ws = format!("/api/v1/runs/{run_id}/ws");
    let origin = app.origin();
    for (target, origin, cookie, status) in [
        (
            format!("{run_ws}?after={}", cursor + 1),
            &origin,
            &app.cookie,
            400,
        ),
        (format!("{run_ws}?after=-1"), &origin, &app.cookie, 400),
        (format!("{run_ws}?after=x"), &origin, &app.cookie, 400),
        (
            format!("/api/v1/runs/{UNKNOWN_ID}/ws?after=0"),
            &origin,
            &app.cookie,
            404,
        ),
        (
            "/api/v1/runs/no-es-uuid/ws?after=0".to_owned(),
            &origin,
            &app.cookie,
            404,
        ),
        (
            format!("{run_ws}?after=0"),
            &"http://evil.example".to_owned(),
            &app.cookie,
            403,
        ),
        (
            format!("{run_ws}?after=0"),
            &format!("http://localhost:{}", app.port),
            &app.cookie,
            403,
        ),
        (
            format!("{run_ws}?after=0"),
            &origin,
            &"orq_0=nada".to_owned(),
            401,
        ),
    ] {
        let refused = Socket::open(&app, &target, origin, cookie).await;
        assert_eq!(refused.status, status, "{target} from {origin}");
    }
    let plain = app.get(&format!("{run_ws}?after=0")).await;
    plain.assert_error(axum::http::StatusCode::BAD_REQUEST, "invalid_request");

    let mut accepted = Socket::connect(&app, &run_id, cursor).await;
    app.stop(&run_id).await;
    let ending = accepted.until_closed().await;
    assert_contiguous(&ending, cursor + 1);
    serving.stop().await;
}
