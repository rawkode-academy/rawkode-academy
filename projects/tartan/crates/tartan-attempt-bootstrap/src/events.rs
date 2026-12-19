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

/// A running stream: join it once cuenv has exited.
pub struct EventStream {
    sender: JoinHandle<()>,
}

impl EventStream {
    /// Read events from `source` and stream them to `sink` until `source` ends.
    pub fn start<R: Read + Send + 'static>(source: R, sink: EventsSink) -> Self {
        let (events_tx, events_rx) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            for line in BufReader::new(source).lines() {
                let Ok(line) = line else { break };
                if line.len() > MAX_BATCH_BYTES {
                    continue;
                }
                match serde_json::from_str::<Value>(&line) {
                    Ok(event) if event.is_object() => {
                        if events_tx.send(event).is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        });
        let sender = std::thread::spawn(move || send_batches(&events_rx, &sink));
        Self { sender }
    }

    /// Wait, at most [`DRAIN_WINDOW`], for the stream to send what cuenv wrote.
    pub fn finish(self) {
        let deadline = Instant::now() + DRAIN_WINDOW;
        while !self.sender.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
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
