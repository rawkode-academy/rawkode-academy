//! Real-time `ATProto` Jetstream / repo event WebSocket subscription with
//! SSRF guards, RFC 6455 framing, jittered exponential backoff, and pull
//! sync fallback notifications.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dern_core::{Error, Result, nsid};
use rand::RngCore as _;
use rand::rngs::OsRng;
use rustls::pki_types::ServerName;
use serde_json::Value;
use sha1::{Digest as _, Sha1};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use url::Url;

use crate::endpoint::{SsrfDnsResolver, checked_ws_url};

const MAX_HTTP_HEAD_BYTES: usize = 16 * 1024;
const MAX_WS_FRAME_BYTES: usize = 1024 * 1024;
const MAX_WS_MESSAGE_BYTES: usize = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(60);
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Default Dern collections subscribed on Jetstream.
#[must_use]
pub fn default_wanted_collections() -> Vec<String> {
    vec![
        nsid::ROOT.to_owned(),
        nsid::ROOT_ROTATION.to_owned(),
        nsid::DEVICE.to_owned(),
        nsid::REVOCATION.to_owned(),
        nsid::PASSKEY_RECOVERY.to_owned(),
        nsid::RECOVERY.to_owned(),
    ]
}

/// Configuration for [`EventStream::subscribe`].
#[derive(Debug, Clone)]
pub struct StreamConfig {
    /// WebSocket endpoint (`wss://...`, or `ws://localhost:...` in local devnet mode).
    pub endpoint: String,
    /// Optional collection NSID filters (`wantedCollections`).
    pub wanted_collections: Vec<String>,
    /// Optional DID filters (`wantedDids`).
    pub wanted_dids: Vec<String>,
    /// Optional Jetstream cursor (`time_us` in microseconds).
    pub cursor: Option<u64>,
    /// Initial reconnect backoff delay.
    pub base_backoff: Duration,
    /// Maximum reconnect backoff delay.
    pub max_backoff: Duration,
    /// Interval after which a disconnected stream emits [`RepoEvent::SyncFallback`].
    pub pull_fallback_interval: Duration,
    /// Allow `ws://` on explicit loopback hosts for local test networks.
    pub allow_insecure_local: bool,
}

impl StreamConfig {
    /// Creates a stream configuration targeting `endpoint` with safe defaults.
    #[must_use]
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            wanted_collections: default_wanted_collections(),
            wanted_dids: Vec::new(),
            cursor: None,
            base_backoff: Duration::from_millis(250),
            max_backoff: Duration::from_secs(30),
            pull_fallback_interval: Duration::from_secs(30),
            allow_insecure_local: false,
        }
    }
}

/// An event emitted by [`EventStream`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoEvent {
    /// A repo or space commit notification.
    Commit {
        /// Account DID.
        did: String,
        /// New repo revision, if present.
        rev: Option<String>,
        /// Collection NSID, if present.
        collection: Option<String>,
        /// Record key, if present.
        rkey: Option<String>,
        /// Space URI, if reported by a space-aware gateway.
        space: Option<String>,
        /// Operation (`create`, `update`, `delete`), if present.
        operation: Option<String>,
        /// Microsecond timestamp / cursor.
        time_us: Option<u64>,
    },
    /// An account identity update notification.
    Identity {
        /// Account DID.
        did: String,
        /// Updated handle, if present.
        handle: Option<String>,
        /// Microsecond timestamp / cursor.
        time_us: Option<u64>,
    },
    /// An account status update notification.
    Account {
        /// Account DID.
        did: String,
        /// Whether the account is active.
        active: bool,
        /// Microsecond timestamp / cursor.
        time_us: Option<u64>,
    },
    /// Signals that the real-time stream is unavailable or fell behind, so the
    /// caller should perform an HTTP pull sync.
    SyncFallback {
        /// Human-readable reason for falling back to pull sync.
        reason: String,
    },
}

/// Active WebSocket subscription handle. Dropping it closes the background stream.
pub struct EventStream {
    rx: mpsc::Receiver<RepoEvent>,
    shutdown: watch::Sender<bool>,
}

impl EventStream {
    /// Starts an authenticated/validated Jetstream or repo event subscription.
    ///
    /// Validates the WebSocket URL upfront against SSRF rules before spawning
    /// the background reconnect loop.
    pub fn subscribe(config: StreamConfig) -> Result<Self> {
        let _ = build_subscribe_url(&config, config.cursor)?;
        let (tx, rx) = mpsc::channel(256);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        tokio::spawn(run_loop(config, tx, shutdown_rx));
        Ok(Self {
            rx,
            shutdown: shutdown_tx,
        })
    }

    /// Receives the next event, or `None` once closed.
    pub async fn next(&mut self) -> Option<RepoEvent> {
        self.rx.recv().await
    }

    /// Requests graceful shutdown of the background WebSocket task.
    pub fn close(&self) {
        let _ = self.shutdown.send(true);
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        self.close();
    }
}

fn build_subscribe_url(config: &StreamConfig, cursor: Option<u64>) -> Result<Url> {
    let mut url = checked_ws_url(
        "websocket endpoint",
        &config.endpoint,
        config.allow_insecure_local,
    )?;
    if !config.wanted_collections.is_empty() || !config.wanted_dids.is_empty() || cursor.is_some() {
        let existing: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(k, _)| k != "cursor")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let mut qp = url.query_pairs_mut();
        qp.clear();
        for (k, v) in existing {
            qp.append_pair(&k, &v);
        }
        for c in &config.wanted_collections {
            qp.append_pair("wantedCollections", c);
        }
        for d in &config.wanted_dids {
            qp.append_pair("wantedDids", d);
        }
        if let Some(cur) = cursor {
            qp.append_pair("cursor", &cur.to_string());
        }
    }
    Ok(url)
}

#[must_use]
pub(crate) fn compute_backoff(attempt: u32, base: Duration, max: Duration) -> Duration {
    let base_ms = u64::try_from(base.as_millis()).unwrap_or(u64::MAX).max(1);
    let max_ms = u64::try_from(max.as_millis())
        .unwrap_or(u64::MAX)
        .max(base_ms);
    let shift = attempt.min(16);
    let exp_ms = base_ms.saturating_mul(1u64 << shift).min(max_ms);
    let jitter_cap = (exp_ms / 4).max(1);
    let jitter_ms = u64::from(OsRng.next_u32()) % jitter_cap;
    Duration::from_millis(exp_ms.saturating_add(jitter_ms).min(max_ms))
}

/// Parses a Jetstream or repo/space event JSON payload into a [`RepoEvent`].
#[must_use]
pub fn parse_event_json(raw: &str) -> Option<RepoEvent> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let did = v["did"].as_str().or_else(|| v["repo"].as_str())?.to_owned();
    let time_us = v["time_us"].as_u64();
    match v["kind"].as_str() {
        Some("commit") => {
            let c = &v["commit"];
            Some(RepoEvent::Commit {
                did,
                rev: c["rev"].as_str().map(str::to_owned),
                collection: c["collection"].as_str().map(str::to_owned),
                rkey: c["rkey"].as_str().map(str::to_owned),
                space: c["space"]
                    .as_str()
                    .or_else(|| v["space"].as_str())
                    .map(str::to_owned),
                operation: c["operation"].as_str().map(str::to_owned),
                time_us,
            })
        }
        Some("identity") => Some(RepoEvent::Identity {
            did,
            handle: v["identity"]["handle"].as_str().map(str::to_owned),
            time_us,
        }),
        Some("account") => Some(RepoEvent::Account {
            did,
            active: v["account"]["active"].as_bool().unwrap_or(true),
            time_us,
        }),
        _ if v.get("rev").is_some() || v.get("space").is_some() => Some(RepoEvent::Commit {
            did,
            rev: v["rev"].as_str().map(str::to_owned),
            collection: v["collection"].as_str().map(str::to_owned),
            rkey: v["rkey"].as_str().map(str::to_owned),
            space: v["space"].as_str().map(str::to_owned),
            operation: v["operation"].as_str().map(str::to_owned),
            time_us,
        }),
        _ => None,
    }
}

enum WsStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl AsyncRead for WsStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for WsStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

fn build_tls_config() -> Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for cert in native.certs {
        let _ = roots.add(cert);
    }
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::port("tls", e))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

fn websocket_accept(key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(WS_GUID.as_bytes());
    STANDARD.encode(hasher.finalize())
}

fn ct_eq_str(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[allow(clippy::too_many_lines)]
async fn connect_ws(url: &Url, allow_insecure_local: bool) -> Result<(WsStream, Vec<u8>)> {
    let host = url
        .host_str()
        .ok_or_else(|| Error::malformed("websocket url", "missing host"))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| Error::malformed("websocket url", "missing port"))?;
    let resolver = SsrfDnsResolver {
        allow_insecure_local,
    };
    let addrs = resolver
        .resolve_checked_port(host, port)
        .await
        .map_err(Error::Protocol)?;
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addrs.as_slice()))
        .await
        .map_err(|_| Error::port("websocket", "connect timed out"))?
        .map_err(|e| Error::port("websocket", e))?;

    let mut stream = if url.scheme() == "wss" {
        let cfg = build_tls_config()?;
        let server_name = ServerName::try_from(host.to_owned())
            .map_err(|e| Error::malformed("websocket tls host", e))?;
        let connector = TlsConnector::from(cfg);
        let tls = tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(server_name, tcp))
            .await
            .map_err(|_| Error::port("websocket", "tls handshake timed out"))?
            .map_err(|e| Error::port("websocket", e))?;
        WsStream::Tls(Box::new(tls))
    } else {
        WsStream::Plain(tcp)
    };

    let mut key_raw = [0u8; 16];
    OsRng.fill_bytes(&mut key_raw);
    let ws_key = STANDARD.encode(key_raw);
    let path = match url.query() {
        Some(q) if !q.is_empty() => format!("{}?{q}", url.path()),
        _ => url.path().to_owned(),
    };
    let req_path = if path.is_empty() { "/" } else { &path };
    let host_hdr = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_owned(),
    };
    let upgrade = format!(
        "GET {req_path} HTTP/1.1\r\n\
         Host: {host_hdr}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {ws_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         User-Agent: dern/{}\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    tokio::time::timeout(CONNECT_TIMEOUT, stream.write_all(upgrade.as_bytes()))
        .await
        .map_err(|_| Error::port("websocket", "handshake write timed out"))?
        .map_err(|e| Error::port("websocket", e))?;
    stream
        .flush()
        .await
        .map_err(|e| Error::port("websocket", e))?;

    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() >= MAX_HTTP_HEAD_BYTES {
            return Err(Error::port("websocket", "handshake response too large"));
        }
        let n = tokio::time::timeout(CONNECT_TIMEOUT, stream.read(&mut chunk))
            .await
            .map_err(|_| Error::port("websocket", "handshake read timed out"))?
            .map_err(|e| Error::port("websocket", e))?;
        if n == 0 {
            return Err(Error::port("websocket", "eof during handshake"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let head = std::str::from_utf8(&buf[..head_end])
        .map_err(|e| Error::malformed("websocket handshake", e))?;
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| Error::malformed("websocket handshake", "missing status line"))?;
    if !status_line.starts_with("HTTP/1.1 101") {
        return Err(Error::port(
            "websocket",
            format!("unexpected upgrade status: {status_line}"),
        ));
    }

    let expected_accept = websocket_accept(&ws_key);
    let mut saw_upgrade = false;
    let mut saw_connection = false;
    let mut saw_accept = false;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            let k = name.trim();
            let v = val.trim();
            if k.eq_ignore_ascii_case("upgrade") && v.eq_ignore_ascii_case("websocket") {
                saw_upgrade = true;
            } else if k.eq_ignore_ascii_case("connection")
                && v.to_ascii_lowercase().contains("upgrade")
            {
                saw_connection = true;
            } else if k.eq_ignore_ascii_case("sec-websocket-accept") {
                if !ct_eq_str(v, &expected_accept) {
                    return Err(Error::Protocol("Sec-WebSocket-Accept mismatch".into()));
                }
                saw_accept = true;
            }
        }
    }
    if !(saw_upgrade && saw_connection && saw_accept) {
        return Err(Error::Protocol(
            "incomplete WebSocket upgrade response headers".into(),
        ));
    }

    let leftover = buf[head_end..].to_vec();
    Ok((stream, leftover))
}

async fn read_buffered_exact(
    stream: &mut WsStream,
    leftover: &mut Vec<u8>,
    out: &mut [u8],
) -> Result<()> {
    let take = leftover.len().min(out.len());
    if take > 0 {
        out[..take].copy_from_slice(&leftover[..take]);
        leftover.drain(..take);
    }
    if take < out.len() {
        tokio::time::timeout(IO_TIMEOUT, stream.read_exact(&mut out[take..]))
            .await
            .map_err(|_| Error::port("websocket", "frame read timed out"))?
            .map_err(|e| Error::port("websocket", e))?;
    }
    Ok(())
}

async fn write_masked_frame(stream: &mut WsStream, opcode: u8, payload: &[u8]) -> Result<()> {
    if payload.len() > 125 {
        return Err(Error::Protocol(
            "control frame payload exceeds 125 bytes".into(),
        ));
    }
    let mut mask = [0u8; 4];
    OsRng.fill_bytes(&mut mask);
    let mut frame = Vec::with_capacity(6 + payload.len());
    frame.push(0x80 | (opcode & 0x0F));
    frame.push(0x80 | u8::try_from(payload.len()).expect("<= 125"));
    frame.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    stream
        .write_all(&frame)
        .await
        .map_err(|e| Error::port("websocket", e))?;
    stream
        .flush()
        .await
        .map_err(|e| Error::port("websocket", e))?;
    Ok(())
}

struct WsFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

async fn read_frame(stream: &mut WsStream, leftover: &mut Vec<u8>) -> Result<WsFrame> {
    let mut hdr = [0u8; 2];
    read_buffered_exact(stream, leftover, &mut hdr).await?;
    let fin = (hdr[0] & 0x80) != 0;
    let rsv = hdr[0] & 0x70;
    if rsv != 0 {
        return Err(Error::Protocol("unexpected WebSocket RSV bits".into()));
    }
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    if masked {
        return Err(Error::Protocol(
            "server-to-client WebSocket frame must not be masked".into(),
        ));
    }
    let len7 = hdr[1] & 0x7F;
    let len = match len7 {
        0..=125 => usize::from(len7),
        126 => {
            let mut ext = [0u8; 2];
            read_buffered_exact(stream, leftover, &mut ext).await?;
            usize::from(u16::from_be_bytes(ext))
        }
        _ => {
            let mut ext = [0u8; 8];
            read_buffered_exact(stream, leftover, &mut ext).await?;
            let n = u64::from_be_bytes(ext);
            usize::try_from(n).map_err(|_| Error::Protocol("oversized WebSocket frame".into()))?
        }
    };
    if opcode >= 0x8 && (!fin || len > 125) {
        return Err(Error::Protocol("invalid WebSocket control frame".into()));
    }
    if len > MAX_WS_FRAME_BYTES {
        return Err(Error::Protocol(format!(
            "WebSocket frame {len} bytes exceeds {MAX_WS_FRAME_BYTES} byte limit"
        )));
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_buffered_exact(stream, leftover, &mut payload).await?;
    }
    Ok(WsFrame {
        fin,
        opcode,
        payload,
    })
}

async fn stream_session(
    url: &Url,
    allow_insecure_local: bool,
    tx: &mpsc::Sender<RepoEvent>,
    cursor: &mut Option<u64>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<()> {
    let (mut ws, mut leftover) = connect_ws(url, allow_insecure_local).await?;
    let mut frag_buf = Vec::new();
    let mut frag_is_text = false;
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    let _ = write_masked_frame(&mut ws, 0x8, &[]).await;
                    return Ok(());
                }
            }
            frame_res = read_frame(&mut ws, &mut leftover) => {
                let frame = frame_res?;
                match frame.opcode {
                    0x8 => {
                        let code = frame.payload.get(..2).unwrap_or(&[]);
                        let _ = write_masked_frame(&mut ws, 0x8, code).await;
                        return Err(Error::port("websocket", "server closed stream"));
                    }
                    0x9 => {
                        write_masked_frame(&mut ws, 0xA, &frame.payload).await?;
                    }
                    0xA => {}
                    0x1 | 0x2 => {
                        if !frag_buf.is_empty() {
                            return Err(Error::Protocol("interleaved WebSocket fragmented frame".into()));
                        }
                        frag_is_text = frame.opcode == 0x1;
                        if frame.payload.len() > MAX_WS_MESSAGE_BYTES {
                            return Err(Error::Protocol("WebSocket message exceeds size cap".into()));
                        }
                        if frame.fin {
                            if frag_is_text
                                && let Ok(text) = std::str::from_utf8(&frame.payload)
                                && let Some(ev) = parse_event_json(text)
                            {
                                update_cursor(cursor, &ev);
                                if tx.send(ev).await.is_err() {
                                    return Ok(());
                                }
                            }
                        } else {
                            frag_buf.extend_from_slice(&frame.payload);
                        }
                    }
                    0x0 => {
                        if frag_buf.is_empty() {
                            return Err(Error::Protocol("unexpected WebSocket continuation frame".into()));
                        }
                        if frag_buf.len().saturating_add(frame.payload.len()) > MAX_WS_MESSAGE_BYTES {
                            return Err(Error::Protocol("WebSocket message exceeds size cap".into()));
                        }
                        frag_buf.extend_from_slice(&frame.payload);
                        if frame.fin {
                            let completed = std::mem::take(&mut frag_buf);
                            if frag_is_text
                                && let Ok(text) = std::str::from_utf8(&completed)
                                && let Some(ev) = parse_event_json(text)
                            {
                                update_cursor(cursor, &ev);
                                if tx.send(ev).await.is_err() {
                                    return Ok(());
                                }
                            }
                        }
                    }
                    other => {
                        return Err(Error::Protocol(format!("unsupported WebSocket opcode {other}")));
                    }
                }
            }
        }
    }
}

fn update_cursor(cursor: &mut Option<u64>, ev: &RepoEvent) {
    let time_us = match ev {
        RepoEvent::Commit { time_us, .. }
        | RepoEvent::Identity { time_us, .. }
        | RepoEvent::Account { time_us, .. } => *time_us,
        RepoEvent::SyncFallback { .. } => None,
    };
    if let Some(ts) = time_us {
        *cursor = Some((*cursor).map_or(ts, |prev| prev.max(ts)));
    }
}

async fn run_loop(
    config: StreamConfig,
    tx: mpsc::Sender<RepoEvent>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut cursor = config.cursor;
    let mut attempt = 0u32;
    let mut last_fallback: Option<Instant> = None;

    loop {
        if *shutdown.borrow() {
            break;
        }
        let Ok(url) = build_subscribe_url(&config, cursor) else {
            break;
        };
        let started = Instant::now();
        match stream_session(
            &url,
            config.allow_insecure_local,
            &tx,
            &mut cursor,
            &mut shutdown,
        )
        .await
        {
            Ok(()) => break,
            Err(e) => {
                if *shutdown.borrow() {
                    break;
                }
                if started.elapsed() >= Duration::from_secs(5) {
                    attempt = 0;
                }
                let should_emit_fallback =
                    last_fallback.is_none_or(|t| t.elapsed() >= config.pull_fallback_interval);
                if should_emit_fallback {
                    last_fallback = Some(Instant::now());
                    if tx
                        .send(RepoEvent::SyncFallback {
                            reason: e.to_string(),
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                let delay = compute_backoff(attempt, config.base_backoff, config.max_backoff);
                attempt = attempt.saturating_add(1);
                tokio::select! {
                    () = tokio::time::sleep(delay) => {}
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn ssrf_guards_reject_non_wss_and_private_endpoints() {
        assert!(
            build_subscribe_url(&StreamConfig::new("ws://jetstream.example/subscribe"), None)
                .is_err()
        );
        assert!(
            build_subscribe_url(&StreamConfig::new("wss://169.254.169.254/subscribe"), None)
                .is_err()
        );
        assert!(
            build_subscribe_url(
                &StreamConfig::new("wss://metadata.google.internal/ws"),
                None
            )
            .is_err()
        );
        let mut cfg = StreamConfig::new("wss://jetstream2.us-east.bsky.network/subscribe");
        cfg.wanted_collections = vec![nsid::ROOT.into()];
        cfg.wanted_dids = vec!["did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into()];
        let u = build_subscribe_url(&cfg, Some(123_456)).unwrap();
        assert!(
            u.as_str()
                .contains("wantedCollections=academy.rawkode.dern.root")
        );
        assert!(u.as_str().contains("cursor=123456"));
    }

    #[test]
    fn parses_jetstream_and_space_commit_events() {
        let jet = serde_json::json!({
            "did": "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
            "time_us": 1_700_000_000_123u64,
            "kind": "commit",
            "commit": {
                "rev": "3lzy",
                "operation": "create",
                "collection": nsid::DEVICE,
                "rkey": "dev1",
                "space": "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/team"
            }
        })
        .to_string();
        assert_eq!(
            parse_event_json(&jet),
            Some(RepoEvent::Commit {
                did: "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into(),
                rev: Some("3lzy".into()),
                collection: Some(nsid::DEVICE.into()),
                rkey: Some("dev1".into()),
                space: Some(
                    "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/team"
                        .into()
                ),
                operation: Some("create".into()),
                time_us: Some(1_700_000_000_123),
            })
        );
    }

    #[test]
    fn backoff_is_bounded_by_max() {
        for attempt in 0..20 {
            let d = compute_backoff(
                attempt,
                Duration::from_millis(50),
                Duration::from_millis(400),
            );
            assert!(d >= Duration::from_millis(50));
            assert!(d <= Duration::from_millis(400));
        }
    }

    async fn send_server_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) {
        let mut out = Vec::new();
        out.push(0x80 | opcode);
        if payload.len() < 126 {
            out.push(u8::try_from(payload.len()).unwrap());
        } else {
            out.push(126);
            out.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
        }
        out.extend_from_slice(payload);
        stream.write_all(&out).await.unwrap();
    }

    #[tokio::test]
    async fn streams_events_reconnects_with_cursor_and_emits_pull_fallback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let conns = Arc::new(AtomicUsize::new(0));
        let conns_srv = Arc::clone(&conns);
        let second_query = Arc::new(tokio::sync::Mutex::new(String::new()));
        let second_query_srv = Arc::clone(&second_query);

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let conn_idx = conns_srv.fetch_add(1, Ordering::SeqCst);
                let sq = Arc::clone(&second_query_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let read_len = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..read_len]).into_owned();
                    let first_line = req.lines().next().unwrap_or_default().to_owned();
                    let key = req
                        .lines()
                        .find_map(|line| {
                            let (hdr_name, hdr_val) = line.split_once(':')?;
                            hdr_name
                                .trim()
                                .eq_ignore_ascii_case("sec-websocket-key")
                                .then(|| hdr_val.trim().to_owned())
                        })
                        .unwrap();
                    let accept = websocket_accept(&key);
                    let resp = format!(
                        "HTTP/1.1 101 Switching Protocols\r\n\
                         Upgrade: websocket\r\n\
                         Connection: Upgrade\r\n\
                         Sec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();

                    if conn_idx == 0 {
                        // Send ping first, then commit event with cursor=500, then drop connection.
                        send_server_ws_frame(&mut stream, 0x9, b"hi").await;
                        let mut pong = [0u8; 8];
                        let _ = stream.read_exact(&mut pong).await;
                        let ev = serde_json::json!({
                            "did": "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
                            "time_us": 500u64,
                            "kind": "commit",
                            "commit": { "rev": "r1", "collection": nsid::DEVICE, "rkey": "d1", "operation": "create" }
                        })
                        .to_string();
                        send_server_ws_frame(&mut stream, 0x1, ev.as_bytes()).await;
                    } else if conn_idx == 1 {
                        *sq.lock().await = first_line;
                        let ev = serde_json::json!({
                            "did": "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
                            "time_us": 900u64,
                            "kind": "account",
                            "account": { "active": true }
                        })
                        .to_string();
                        send_server_ws_frame(&mut stream, 0x1, ev.as_bytes()).await;
                    }
                    let _ = stream.shutdown().await;
                });
            }
        });

        let mut cfg = StreamConfig::new(format!("ws://localhost:{port}/subscribe"));
        cfg.allow_insecure_local = true;
        cfg.base_backoff = Duration::from_millis(10);
        cfg.max_backoff = Duration::from_millis(30);
        cfg.pull_fallback_interval = Duration::from_millis(1);
        let mut stream = EventStream::subscribe(cfg).unwrap();

        let first = stream.next().await.unwrap();
        assert!(matches!(
            first,
            RepoEvent::Commit {
                time_us: Some(500),
                ..
            }
        ));
        let fallback = stream.next().await.unwrap();
        assert!(matches!(fallback, RepoEvent::SyncFallback { .. }));
        let second = stream.next().await.unwrap();
        assert!(matches!(
            second,
            RepoEvent::Account {
                time_us: Some(900),
                active: true,
                ..
            }
        ));
        assert!(second_query.lock().await.contains("cursor=500"));
        stream.close();
    }
}
