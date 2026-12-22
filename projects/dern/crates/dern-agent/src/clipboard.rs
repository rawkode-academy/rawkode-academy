//! Concealed clipboard helper with timed auto-clear and immediate wipe on lock.
//!
//! Never holds plaintext secrets in memory after writing to the OS clipboard:
//! only the SHA-256 digest and a monotonic generation counter are kept so
//! scheduled auto-clear or lock-triggered wipes avoid overwriting unrelated
//! data the user copied afterwards.

#[cfg(all(unix, not(target_os = "macos")))]
use std::ffi::OsString;
use std::io::{Read as _, Write as _};
#[cfg(all(unix, not(target_os = "macos")))]
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dern_core::encoding::sha256;
use dern_core::env_policy::is_dern_var;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::error::{AgentError, Result};

/// Default concealed clipboard auto-clear duration (30 seconds).
pub const DEFAULT_CLIPBOARD_TTL: Duration = Duration::from_secs(30);

/// Platform or mock clipboard backend.
pub trait ClipboardBackend: Send + Sync {
    /// Writes `data` to the system clipboard, marking it concealed/transient
    /// where supported by the OS.
    fn write(&self, data: &[u8], concealed: bool) -> Result<()>;

    /// Clears the system clipboard.
    fn clear(&self) -> Result<()>;

    /// Optionally reads the current clipboard contents to avoid clobbering a
    /// newer user copy on auto-clear. Returns `Ok(None)` when reading is not
    /// supported.
    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(None)
    }
}

/// System clipboard backend using native OS utilities (`wl-copy`/`xclip`/`xsel`
/// on Linux, `pbcopy`/`AppKit` concealed pasteboard helper on macOS,
/// `clip`/`PowerShell` on Windows) with `DERN_*` variables scrubbed.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClipboardBackend;

/// How long a clipboard tool may take before Dern gives up on it.
const CLIP_CMD_TIMEOUT: Duration = Duration::from_secs(3);

/// Runs a clipboard tool. Its output is captured only for a read: on Linux
/// `wl-copy` and `xclip` leave a process behind that serves the clip and
/// keeps the output streams it was given, so waiting for those to close would
/// wait until something else is copied, and the timed wipe would never start.
fn run_clip_cmd(
    program: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    capture: bool,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut cmd = std::process::Command::new(program);
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(display) = wayland_display() {
        cmd.env("WAYLAND_DISPLAY", display);
    }
    cmd.args(args)
        .stdin(if stdin_data.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(if capture {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stderr(std::process::Stdio::null());
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| AgentError::Clipboard(format!("spawning {program}: {e}")))?;
    if let Some(input) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(input).map_err(|e| {
            AgentError::Clipboard(format!("writing clipboard stdin to {program}: {e}"))
        })?;
    }
    // Read on a thread, so a clip larger than the pipe cannot block the tool.
    let reader = child.stdout.take().map(|mut stdout| {
        std::thread::spawn(move || {
            let mut out = Zeroizing::new(Vec::new());
            stdout.read_to_end(&mut out).map(|_| out)
        })
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < CLIP_CMD_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AgentError::Clipboard(format!("{program} did not finish")));
            }
            Err(e) => {
                return Err(AgentError::Clipboard(format!("waiting for {program}: {e}")));
            }
        }
    };
    if !status.success() {
        return Err(AgentError::Clipboard(format!(
            "{program} exited with {}",
            status.code().unwrap_or(-1)
        )));
    }
    match reader {
        Some(reader) => reader
            .join()
            .map_err(|_| AgentError::Clipboard(format!("reading from {program} failed")))?
            .map_err(|e| AgentError::Clipboard(format!("reading from {program}: {e}"))),
        None => Ok(Zeroizing::new(Vec::new())),
    }
}

/// The Wayland display to copy to: `WAYLAND_DISPLAY`, or else the first
/// `wayland-N` socket in `XDG_RUNTIME_DIR`. An agent that systemd starts at
/// login runs before the desktop session has set the variable.
#[cfg(all(unix, not(target_os = "macos")))]
fn wayland_display() -> Option<OsString> {
    if let Some(display) = std::env::var_os("WAYLAND_DISPLAY").filter(|v| !v.is_empty()) {
        return Some(display);
    }
    wayland_socket_in(Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn wayland_socket_in(runtime_dir: &Path) -> Option<OsString> {
    use std::os::unix::fs::FileTypeExt as _;
    std::fs::read_dir(runtime_dir)
        .ok()?
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_socket()))
        .map(|entry| entry.file_name())
        .filter(|name| {
            name.to_string_lossy()
                .strip_prefix("wayland-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .min()
}

/// Copies `data` with `wl-copy`. A concealed copy carries the hint that keeps
/// it out of clipboard histories such as Klipper's; a `wl-copy` older than 2.3
/// does not know the option, and then copies without it.
#[cfg(all(unix, not(target_os = "macos")))]
fn wl_copy(data: &[u8], concealed: bool) -> Result<()> {
    let plain = ["--type", "text/plain"];
    if concealed
        && run_clip_cmd(
            "wl-copy",
            &["--sensitive", plain[0], plain[1]],
            Some(data),
            false,
        )
        .is_ok()
    {
        return Ok(());
    }
    run_clip_cmd("wl-copy", &plain, Some(data), false).map(drop)
}

impl ClipboardBackend for SystemClipboardBackend {
    fn write(&self, data: &[u8], concealed: bool) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            if concealed {
                let jxa = r#"
ObjC.import('AppKit');
var raw = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
var pb = $.NSPasteboard.generalPasteboard;
pb.clearContents;
var str = $.NSString.alloc.initWithDataEncoding(raw, $.NSUTF8StringEncoding);
pb.setStringForType(str, $.NSPasteboardTypeString);
pb.setDataForType($.NSData.data, $('org.nspasteboard.ConcealedType'));
pb.setDataForType($.NSData.data, $('org.nspasteboard.TransientType'));
pb.setDataForType($.NSData.data, $('org.nspasteboard.AutoGeneratedType'));
"#;
                if run_clip_cmd(
                    "osascript",
                    &["-l", "JavaScript", "-e", jxa],
                    Some(data),
                    false,
                )
                .is_ok()
                {
                    return Ok(());
                }
            }
            run_clip_cmd("pbcopy", &[], Some(data), false)?;
            return Ok(());
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let wayland = wayland_display().is_some();
            if wayland && wl_copy(data, concealed).is_ok() {
                return Ok(());
            }
            if run_clip_cmd(
                "xclip",
                &["-selection", "clipboard", "-in"],
                Some(data),
                false,
            )
            .is_ok()
            {
                return Ok(());
            }
            if run_clip_cmd("xsel", &["--clipboard", "--input"], Some(data), false).is_ok() {
                return Ok(());
            }
            if !wayland && wl_copy(data, concealed).is_ok() {
                return Ok(());
            }
            Err(AgentError::Clipboard(
                "no working Linux clipboard helper found (tried wl-copy, xclip, xsel)".into(),
            ))
        }

        #[cfg(windows)]
        {
            let _ = concealed;
            let script = "$txt = [Console]::In.ReadToEnd(); Set-Clipboard -Value $txt";
            if run_clip_cmd(
                "powershell.exe",
                &["-NoProfile", "-NonInteractive", "-Command", script],
                Some(data),
                false,
            )
            .is_ok()
            {
                return Ok(());
            }
            run_clip_cmd("clip", &[], Some(data), false)?;
            Ok(())
        }
    }

    fn clear(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            run_clip_cmd("pbcopy", &[], Some(b""), false)?;
            return Ok(());
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if wayland_display().is_some()
                && run_clip_cmd("wl-copy", &["--clear"], None, false).is_ok()
            {
                return Ok(());
            }
            if run_clip_cmd(
                "xclip",
                &["-selection", "clipboard", "-in"],
                Some(b""),
                false,
            )
            .is_ok()
            {
                return Ok(());
            }
            if run_clip_cmd("xsel", &["--clipboard", "--clear"], None, false).is_ok() {
                return Ok(());
            }
            if run_clip_cmd("wl-copy", &["--clear"], None, false).is_ok() {
                return Ok(());
            }
            Err(AgentError::Clipboard(
                "no working Linux clipboard helper found to clear clipboard".into(),
            ))
        }

        #[cfg(windows)]
        {
            if run_clip_cmd(
                "powershell.exe",
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Set-Clipboard -Value $null",
                ],
                None,
                false,
            )
            .is_ok()
            {
                return Ok(());
            }
            run_clip_cmd("clip", &[], Some(b""), false)?;
            Ok(())
        }
    }

    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>> {
        #[cfg(target_os = "macos")]
        {
            return Ok(run_clip_cmd("pbpaste", &[], None, true).ok());
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if wayland_display().is_some()
                && let Ok(out) = run_clip_cmd("wl-paste", &["--no-newline"], None, true)
            {
                return Ok(Some(out));
            }
            if let Ok(out) = run_clip_cmd("xclip", &["-selection", "clipboard", "-out"], None, true)
            {
                return Ok(Some(out));
            }
            if let Ok(out) = run_clip_cmd("xsel", &["--clipboard", "--output"], None, true) {
                return Ok(Some(out));
            }
            Ok(None)
        }

        #[cfg(windows)]
        {
            Ok(run_clip_cmd(
                "powershell.exe",
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "[Console]::Out.Write((Get-Clipboard -Raw))",
                ],
                None,
                true,
            )
            .ok())
        }
    }
}

/// In-memory clipboard backend for tests.
#[derive(Debug, Default)]
pub struct MockClipboardBackend {
    inner: Mutex<MockClipboardState>,
}

#[derive(Debug, Default)]
struct MockClipboardState {
    current: Option<Vec<u8>>,
    writes: Vec<(Vec<u8>, bool)>,
    clears: usize,
    disable_read: bool,
}

impl MockClipboardBackend {
    /// Creates an empty readable mock clipboard.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures whether [`ClipboardBackend::read`] returns the current buffer
    /// or `None` (simulating write-only clipboard environments).
    pub fn set_read_supported(&self, supported: bool) {
        self.inner.lock().expect("lock").disable_read = !supported;
    }

    /// Simulates the user copying an unrelated non-secret string externally.
    pub fn simulate_external_copy(&self, text: &[u8]) {
        self.inner.lock().expect("lock").current = Some(text.to_vec());
    }

    /// Returns the current clipboard bytes, if any.
    #[must_use]
    pub fn current(&self) -> Option<Vec<u8>> {
        self.inner.lock().expect("lock").current.clone()
    }

    /// Returns recorded `(bytes, concealed)` writes.
    #[must_use]
    pub fn writes(&self) -> Vec<(Vec<u8>, bool)> {
        self.inner.lock().expect("lock").writes.clone()
    }

    /// Returns how many times [`ClipboardBackend::clear`] was invoked.
    #[must_use]
    pub fn clear_count(&self) -> usize {
        self.inner.lock().expect("lock").clears
    }
}

impl ClipboardBackend for MockClipboardBackend {
    fn write(&self, data: &[u8], concealed: bool) -> Result<()> {
        let mut guard = self.inner.lock().expect("lock");
        guard.current = Some(data.to_vec());
        guard.writes.push((data.to_vec(), concealed));
        Ok(())
    }

    fn clear(&self) -> Result<()> {
        let mut guard = self.inner.lock().expect("lock");
        guard.current = None;
        guard.clears += 1;
        Ok(())
    }

    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let guard = self.inner.lock().expect("lock");
        if guard.disable_read {
            Ok(None)
        } else {
            Ok(guard.current.clone().map(Zeroizing::new))
        }
    }
}

#[derive(Default)]
struct ClipboardState {
    generation: u64,
    last_digest: Option<[u8; 32]>,
    clear_task: Option<JoinHandle<()>>,
}

/// Manages concealed clipboard writes with scheduled auto-clear and
/// lock-triggered immediate wipe.
pub struct ConcealedClipboard {
    backend: Arc<dyn ClipboardBackend>,
    default_ttl: Duration,
    state: Arc<Mutex<ClipboardState>>,
}

impl ConcealedClipboard {
    /// Creates a [`ConcealedClipboard`] backed by `backend`.
    #[must_use]
    pub fn new(backend: Arc<dyn ClipboardBackend>, default_ttl: Duration) -> Self {
        Self {
            backend,
            default_ttl,
            state: Arc::new(Mutex::new(ClipboardState::default())),
        }
    }

    /// Creates a [`ConcealedClipboard`] wired to [`SystemClipboardBackend`].
    #[must_use]
    pub fn system(default_ttl: Duration) -> Self {
        Self::new(Arc::new(SystemClipboardBackend), default_ttl)
    }

    /// Copies `secret` to the clipboard marked concealed and schedules auto-clear
    /// after `ttl` (or `default_ttl` if `None`). Returns the write generation.
    pub fn copy_secret(&self, secret: &[u8], ttl: Option<Duration>) -> Result<u64> {
        let digest = sha256(secret);
        let clear_after = ttl.unwrap_or(self.default_ttl);
        self.backend.write(secret, true)?;

        let mut guard = self.state.lock().expect("lock");
        if let Some(prev) = guard.clear_task.take() {
            prev.abort();
        }
        guard.generation = guard.generation.saturating_add(1);
        let generation = guard.generation;
        guard.last_digest = Some(digest);

        if !clear_after.is_zero() {
            let backend = Arc::clone(&self.backend);
            let state = Arc::clone(&self.state);
            let handle = tokio::spawn(async move {
                tokio::time::sleep(clear_after).await;
                let _ = clear_if_matching(&backend, &state, Some(generation));
            });
            guard.clear_task = Some(handle);
        }
        Ok(generation)
    }

    /// Copies non-secret `text` without concealed marking or auto-clear.
    pub fn copy_text(&self, text: &[u8]) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if let Some(prev) = guard.clear_task.take() {
            prev.abort();
        }
        guard.generation = guard.generation.saturating_add(1);
        guard.last_digest = None;
        self.backend.write(text, false)
    }

    /// Immediately clears any copied secret from the clipboard (typically
    /// invoked on `Lock` or shutdown).
    pub fn wipe_now(&self) -> Result<()> {
        clear_if_matching(&self.backend, &self.state, None)
    }

    /// Current clipboard write generation counter.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.state.lock().expect("lock").generation
    }

    /// Whether a concealed secret digest is currently tracked for auto-clear.
    #[must_use]
    pub fn has_active_secret(&self) -> bool {
        self.state.lock().expect("lock").last_digest.is_some()
    }
}

impl Drop for ConcealedClipboard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.state.lock()
            && let Some(task) = guard.clear_task.take()
        {
            task.abort();
        }
    }
}

fn clear_if_matching(
    backend: &Arc<dyn ClipboardBackend>,
    state: &Arc<Mutex<ClipboardState>>,
    expected_gen: Option<u64>,
) -> Result<()> {
    let expected_digest = {
        let mut guard = state.lock().expect("lock");
        if let Some(generation) = expected_gen
            && guard.generation != generation
        {
            return Ok(());
        }
        let Some(digest) = guard.last_digest.take() else {
            return Ok(());
        };
        if expected_gen.is_none()
            && let Some(task) = guard.clear_task.take()
        {
            task.abort();
        } else if expected_gen.is_some() {
            guard.clear_task = None;
        }
        digest
    };

    if let Ok(Some(current)) = backend.read()
        && sha256(&current) != expected_digest
    {
        // User replaced clipboard contents with something else; do not clobber it.
        return Ok(());
    }
    backend.clear()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// `wl-copy` and `xclip` leave a process behind that serves the clip and
    /// holds the output streams it was started with.
    #[test]
    fn a_copy_does_not_wait_for_the_process_that_serves_the_clip() {
        let started = Instant::now();
        run_clip_cmd(
            "sh",
            &["-c", "cat >/dev/null; sleep 20 & exit 0"],
            Some(b"secret"),
            false,
        )
        .unwrap();
        assert!(started.elapsed() < CLIP_CMD_TIMEOUT);
    }

    #[test]
    fn a_read_returns_a_clip_larger_than_a_pipe() {
        let out = run_clip_cmd("sh", &["-c", "head -c 300000 /dev/zero"], None, true).unwrap();
        assert_eq!(out.len(), 300_000);
    }

    #[test]
    fn a_tool_that_hangs_or_fails_is_an_error() {
        assert!(run_clip_cmd("sh", &["-c", "exec sleep 20"], None, false).is_err());
        assert!(run_clip_cmd("sh", &["-c", "exit 1"], None, false).is_err());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_wayland_socket_is_found_without_the_variable() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(wayland_socket_in(dir.path()), None);
        std::fs::write(dir.path().join("wayland-1.lock"), b"").unwrap();
        std::fs::write(dir.path().join("wayland-0"), b"not a socket").unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(dir.path().join("wayland-1")).unwrap();
        assert_eq!(wayland_socket_in(dir.path()), Some("wayland-1".into()));
    }
}
