//! Streams the events `cuenv ci --events-fd` writes to the forge while the attempt runs, so
//! the build shows its task graph, each task's progress, cache result and output as they
//! happen rather than once the attempt is over.
//!
//! cuenv writes one JSON object per line. A reader thread takes them off the pipe as fast as
//! cuenv writes, so a slow forge never stalls the build; a sender thread posts them in numbered
//! batches of at most [`MAX_BATCH_BYTES`] every [`FLUSH_EVERY`], retrying a batch the forge
//! could not take. Once the forge refuses a batch for good (the attempt ended, or the secret is
//! wrong) the rest are read and dropped.

use std::io::{BufRead as _, BufReader, Read};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

/// The most bytes of events in one batch, matching what the forge accepts.
pub const MAX_BATCH_BYTES: usize = 32 * 1024;

/// How often a batch is sent while events keep coming.
pub const FLUSH_EVERY: Duration = Duration::from_secs(2);

/// How long one batch is retried before the stream gives it up and moves on.
const BATCH_RETRY_WINDOW: Duration = Duration::from_secs(60);

/// How long the attempt waits, after cuenv exits, for the last batches to reach the forge.
pub const DRAIN_WINDOW: Duration = Duration::from_secs(90);

/// Where a runner streams its attempt's events, and the secret it presents.
#[derive(Clone)]
pub struct EventsSink {
    /// `POST` target: the forge's `/-/ci/attempts/<id>/events`.
    pub url: String,
    /// The attempt's result secret.
    pub token: String,
}

impl std::fmt::Debug for EventsSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventsSink")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl EventsSink {
    /// The events endpoint of the attempt whose result goes to `result_url`
    /// (`…/-/ci/attempts/<id>/result`).
    #[must_use]
    pub fn beside_result(result_url: &str, token: String) -> Option<Self> {
        let base = result_url.strip_suffix("/result")?;
        Some(Self {
            url: format!("{base}/events"),
            token,
        })
    }
}

/// A running stream: finish it once the attempt is over.
pub struct EventStream {
    sender: JoinHandle<()>,
    events: mpsc::Sender<Value>,
}

impl EventStream {
    /// Stream to `sink` what [`Self::read_from`] sources and [`Emitter`]s send.
    #[must_use]
    pub fn open(sink: EventsSink) -> Self {
        let (events, events_rx) = mpsc::channel::<Value>();
        let sender = std::thread::spawn(move || send_batches(&events_rx, &sink));
        Self { sender, events }
    }

    /// Read events from `source` and stream them to `sink` until `source` ends.
    pub fn start<R: Read + Send + 'static>(source: R, sink: EventsSink) -> Self {
        let stream = Self::open(sink);
        stream.read_from(source);
        stream
    }

    /// Stream the JSON-object lines of `source` (cuenv's `--events-fd`) until it ends.
    pub fn read_from<R: Read + Send + 'static>(&self, source: R) {
        let emitter = self.emitter();
        std::thread::spawn(move || emitter.forward(source));
    }

    /// Reports the runner's own steps in the shape cuenv reports a task's.
    #[must_use]
    pub fn emitter(&self) -> Emitter {
        Emitter(self.events.clone())
    }

    /// Wait, at most [`DRAIN_WINDOW`], for the stream to send what it was given. Every
    /// [`Emitter`] and source must be done by then.
    pub fn finish(self) {
        drop(self.events);
        let deadline = Instant::now() + DRAIN_WINDOW;
        while !self.sender.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The longest line of a step's output that is sent; longer ones are cut.
pub const MAX_LINE_BYTES: usize = 4 * 1024;

/// Sends the runner's own steps (checkout, setup, cuenv's own output) as cuenv task events,
/// so a build shows them like any task, from the moment the attempt starts.
#[derive(Clone)]
pub struct Emitter(mpsc::Sender<Value>);

impl Emitter {
    /// Sends each JSON-object line of `source` (cuenv's `--events-fd`) until it ends.
    pub fn forward<R: Read>(&self, source: R) {
        for line in BufReader::new(source).lines() {
            let Ok(line) = line else { break };
            if line.len() > MAX_BATCH_BYTES {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                // Reserve this category for observations made by the runner.
                Ok(event) if event.is_object() && event["category"]["type"] != "TartanRunner" => {
                    if self.0.send(event).is_err() {
                        break;
                    }
                }
                _ => {}
            }
        }
    }

    /// `task` started running `command`.
    pub fn started(&self, task: &str, command: &str) {
        self.task(
            "Started",
            serde_json::json!({ "name": task, "command": command, "hermetic": false }),
        );
    }

    /// One line `task` wrote to `stream` (`stdout` or `stderr`).
    pub fn output(&self, task: &str, stream: &str, line: &str) {
        let mut end = line.len().min(MAX_LINE_BYTES);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        self.task(
            "Output",
            serde_json::json!({ "name": task, "stream": stream, "content": &line[..end] }),
        );
    }

    /// `task` ended.
    pub fn completed(&self, task: &str, success: bool, exit_code: Option<i32>, took: Duration) {
        self.task(
            "Completed",
            serde_json::json!({
                "name": task,
                "success": success,
                "exit_code": exit_code,
                "duration_ms": u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
            }),
        );
    }

    pub(crate) fn memory(&self, memory: &crate::memory::Memory) {
        let _ = self.0.send(serde_json::json!({
            "timestamp": rfc3339_now(),
            "source": {"target":"tartan::bootstrap"},
            "category":{"type":"TartanRunner","data":{"event":"Memory","data":memory}},
        }));
    }

    fn task(&self, event: &str, data: Value) {
        let _ = self.0.send(serde_json::json!({
            "timestamp": rfc3339_now(),
            "source": { "target": "tartan::bootstrap" },
            "category": { "type": "Task", "data": { "event": event, "data": data } },
        }));
    }
}

/// Now, as an RFC 3339 UTC timestamp with milliseconds.
fn rfc3339_now() -> String {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    rfc3339(since)
}

fn rfc3339(since_epoch: Duration) -> String {
    let secs = since_epoch.as_secs();
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        since_epoch.subsec_millis()
    )
}

/// A reader that hands each complete line it passes through to `line`, so output can be
/// streamed and still kept.
pub struct LineTee<R, F> {
    inner: R,
    line: F,
    pending: Vec<u8>,
}

impl<R, F: FnMut(&str)> LineTee<R, F> {
    /// Passes `inner` through, handing each line to `line`.
    pub fn new(inner: R, line: F) -> Self {
        Self {
            inner,
            line,
            pending: Vec::new(),
        }
    }

    fn flush_line(&mut self) {
        let text = String::from_utf8_lossy(&self.pending);
        (self.line)(text.trim_end_matches(['\r', '\n']));
        self.pending.clear();
    }
}

impl<R: Read, F: FnMut(&str)> Read for LineTee<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n == 0 {
            if !self.pending.is_empty() {
                self.flush_line();
            }
            return Ok(0);
        }
        for &byte in &buf[..n] {
            if byte == b'\n' {
                self.flush_line();
            } else if self.pending.len() < MAX_LINE_BYTES {
                self.pending.push(byte);
            }
        }
        Ok(n)
    }
}

/// Batches of events, cut at [`MAX_BATCH_BYTES`].
#[derive(Default)]
struct Batch {
    events: Vec<Value>,
    bytes: usize,
}

impl Batch {
    /// Adds `event`, unless it would take the batch past the limit; returns it back then.
    fn push(&mut self, event: Value) -> Option<Value> {
        let size = event.to_string().len() + 1;
        if !self.events.is_empty() && self.bytes + size > MAX_BATCH_BYTES {
            return Some(event);
        }
        self.bytes += size;
        self.events.push(event);
        None
    }

    fn take(&mut self) -> Vec<Value> {
        self.bytes = 0;
        std::mem::take(&mut self.events)
    }
}

fn send_batches(events: &mpsc::Receiver<Value>, sink: &EventsSink) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return drain(events);
    };
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
    else {
        return drain(events);
    };
    let mut seq = 0_i64;
    let mut batch = Batch::default();
    let mut due = Instant::now() + FLUSH_EVERY;
    let mut open = true;
    while open {
        let wait = due.saturating_duration_since(Instant::now());
        let full = match events.recv_timeout(wait) {
            Ok(event) => match batch.push(event) {
                None => false,
                Some(overflow) => {
                    seq += 1;
                    let sent = batch.take();
                    let _ = batch.push(overflow);
                    if !runtime.block_on(post(&client, sink, seq, sent)) {
                        return drain(events);
                    }
                    continue;
                }
            },
            Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => {
                open = false;
                true
            }
        };
        if full {
            due = Instant::now() + FLUSH_EVERY;
            if !batch.events.is_empty() {
                seq += 1;
                if !runtime.block_on(post(&client, sink, seq, batch.take())) {
                    return drain(events);
                }
            }
        }
    }
}

/// Reads and drops the rest, so cuenv is never stalled by a full pipe.
fn drain(events: &mpsc::Receiver<Value>) {
    while events.recv().is_ok() {}
}

/// Sends batch `seq`, retrying a failure the forge may recover from. `false` when the forge
/// refused it for good, so the stream stops sending.
async fn post(client: &reqwest::Client, sink: &EventsSink, seq: i64, events: Vec<Value>) -> bool {
    let body = serde_json::json!({ "seq": seq, "events": events }).to_string();
    let give_up_at = tokio::time::Instant::now() + BATCH_RETRY_WINDOW;
    let mut backoff = Duration::from_millis(500);
    loop {
        match client
            .post(&sink.url)
            .bearer_auth(&sink.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.clone())
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => return true,
            Ok(response)
                if response.status().is_client_error()
                    && response.status() != reqwest::StatusCode::TOO_MANY_REQUESTS =>
            {
                // A batch the forge cannot take (too large, malformed) is dropped; a refused
                // secret means the attempt is over.
                return response.status() != reqwest::StatusCode::UNAUTHORIZED;
            }
            _ => {}
        }
        if tokio::time::Instant::now() + backoff >= give_up_at {
            return true;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn the_events_endpoint_sits_beside_the_result() {
        let sink = EventsSink::beside_result(
            "https://forge.example/-/ci/attempts/att_1/result",
            "t".to_owned(),
        )
        .expect("sink");
        assert_eq!(sink.url, "https://forge.example/-/ci/attempts/att_1/events");
        assert!(EventsSink::beside_result("https://forge.example/x", String::new()).is_none());
        assert!(!format!("{sink:?}").contains("\"t\""));
    }

    #[test]
    fn timestamps_are_rfc3339_utc() {
        assert_eq!(rfc3339(Duration::ZERO), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            rfc3339(Duration::from_millis(1_797_728_103_296)),
            "2026-12-20T00:55:03.296Z"
        );
        assert_eq!(
            rfc3339(Duration::from_secs(951_782_400)),
            "2000-02-29T00:00:00.000Z"
        );
    }

    #[test]
    fn a_tee_hands_on_each_line_and_passes_every_byte_through() {
        let mut lines = Vec::new();
        let mut kept = Vec::new();
        LineTee::new(
            std::io::Cursor::new(b"one\r\ntwo\nthree".to_vec()),
            |line: &str| {
                lines.push(line.to_owned());
            },
        )
        .read_to_end(&mut kept)
        .expect("read");
        assert_eq!(lines, ["one", "two", "three"]);
        assert_eq!(kept, b"one\r\ntwo\nthree");
    }

    #[test]
    fn steps_are_sent_as_cuenv_task_events() {
        let (url, bodies) = forge();
        let stream = EventStream::open(EventsSink {
            url,
            token: "t".to_owned(),
        });
        let emitter = stream.emitter();
        emitter.started("tartan:checkout", "git fetch");
        emitter.output("tartan:checkout", "stderr", "fatal: unreachable");
        emitter.completed(
            "tartan:checkout",
            false,
            Some(128),
            Duration::from_millis(5),
        );
        drop(emitter);
        stream.finish();
        let bodies = bodies.lock().expect("lock");
        let events: Vec<Value> = bodies
            .iter()
            .flat_map(|body| {
                serde_json::from_str::<Value>(body).expect("json")["events"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        let kinds: Vec<&str> = events
            .iter()
            .map(|e| e["category"]["data"]["event"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(kinds, ["Started", "Output", "Completed"]);
        assert!(events.iter().all(|e| e["category"]["type"] == "Task"));
        assert_eq!(
            events[1]["category"]["data"]["data"]["content"],
            "fatal: unreachable"
        );
        assert_eq!(events[2]["category"]["data"]["data"]["exit_code"], 128);
    }

    #[test]
    fn only_the_bootstrap_sends_runner_memory() {
        let (sender, receiver) = mpsc::channel();
        let emitter = Emitter(sender);
        emitter.forward(
            br#"{"category":{"type":"TartanRunner","data":{"event":"Memory"}}}"#.as_slice(),
        );
        emitter.memory(&crate::memory::Memory {
            minimum_available_kib: Some(2048),
            oom_kills: Some(2),
        });
        drop(emitter);
        let events: Vec<_> = receiver.into_iter().collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["source"]["target"], "tartan::bootstrap");
        assert_eq!(events[0]["category"]["data"]["data"]["oom_kills"], 2);
    }

    #[test]
    fn batches_stay_within_the_limit() {
        let mut batch = Batch::default();
        let big = Value::String("x".repeat(MAX_BATCH_BYTES / 2));
        assert!(
            batch
                .push(serde_json::json!({ "a": big.clone() }))
                .is_none()
        );
        assert!(batch.push(serde_json::json!({ "b": big })).is_some());
        assert_eq!(batch.take().len(), 1);
        assert_eq!(batch.bytes, 0);
    }

    /// A forge that answers every request 204 and keeps each body.
    fn forge() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!(
            "http://{}/-/ci/attempts/att_1/events",
            listener.local_addr().expect("addr")
        );
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&bodies);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = vec![0_u8; 256 * 1024];
                let mut read = 0;
                let body = loop {
                    let n = stream.read(&mut buf[read..]).unwrap_or(0);
                    if n == 0 {
                        break None;
                    }
                    read += n;
                    let text = String::from_utf8_lossy(&buf[..read]).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .map(|n| n.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break Some(body.to_owned());
                        }
                    }
                };
                if let Some(body) = body {
                    seen.lock().expect("lock").push(body);
                }
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\n\r\n");
            }
        });
        (url, bodies)
    }

    #[test]
    fn streams_every_event_in_numbered_batches_and_skips_what_is_not_an_event() {
        let (url, bodies) = forge();
        let lines = "{\"n\":1}\nnot json\n{\"n\":2}\n[3]\n";
        let stream = EventStream::start(
            std::io::Cursor::new(lines.as_bytes().to_vec()),
            EventsSink {
                url,
                token: "t".to_owned(),
            },
        );
        stream.finish();
        let bodies = bodies.lock().expect("lock");
        let batches: Vec<Value> = bodies
            .iter()
            .map(|body| serde_json::from_str(body).expect("json"))
            .collect();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0]["seq"], 1);
        assert_eq!(
            batches[0]["events"],
            serde_json::json!([{ "n": 1 }, { "n": 2 }])
        );
    }
}
