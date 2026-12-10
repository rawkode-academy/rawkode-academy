//! Minimal audited Rust FFI boundary over the in-repo Go CUE evaluator.
//!
//! All evaluation happens in memory via Go `cue/load`'s `Config.Overlay` so
//! plaintext vault secrets never touch disk, `/tmp`, `/dev/shm`, or caches.

#![allow(unsafe_code)] // Audited C-ABI FFI boundary (`unsafe_code = "deny"` in Cargo.toml)

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char};
use std::marker::PhantomData;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Default evaluation timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default maximum JSON output size from Go (16 MiB).
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// Maximum JSON output size permitted from Go (64 MiB).
pub const MAX_ALLOWED_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

/// Errors returned by the CUE FFI bridge.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// Invalid request passed to the bridge.
    #[error("invalid CUE request: {0}")]
    InvalidInput(String),
    /// External registry access was blocked or unpinned.
    #[error("CUE registry error: {0}")]
    Registry(String),
    /// CUE failed to load, parse, or validate the module/items.
    #[error("CUE evaluation failed: {0}")]
    Evaluation(String),
    /// Evaluation exceeded the time or output size limit.
    #[error("CUE resource limit exceeded: {0}")]
    Limit(String),
    /// Low-level FFI or response envelope failure.
    #[error("CUE FFI error: {0}")]
    Ffi(String),
}

/// Result alias for bridge operations.
pub type Result<T, E = BridgeError> = std::result::Result<T, E>;

/// Options controlling in-memory overlay evaluation.
#[derive(Debug, Clone)]
pub struct OverlayOptions {
    /// CUE package name to evaluate (for example, `"vault"`).
    pub package_name: String,
    /// Allow external CUE registry fetches (off by default; requires `cue.mod/sum.cue`).
    pub allow_registry: bool,
    /// Maximum wall-clock time allowed for evaluation.
    pub timeout: Duration,
    /// Maximum serialized JSON output size accepted from the Go bridge.
    pub max_output_bytes: usize,
}

impl Default for OverlayOptions {
    fn default() -> Self {
        Self {
            package_name: String::new(),
            allow_registry: false,
            timeout: DEFAULT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

/// Result of evaluating a CUE module overlay.
#[derive(Debug, Deserialize)]
pub struct OverlayResult {
    /// Map of instance path (typically `"."`) to evaluated JSON value.
    pub instances: BTreeMap<String, serde_json::Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayRequest<'a> {
    files: &'a BTreeMap<String, String>,
    package_name: &'a str,
    allow_registry: bool,
    timeout_ms: u64,
    max_output_bytes: usize,
}

#[derive(Deserialize)]
struct WireError {
    code: String,
    message: String,
}

#[derive(Deserialize)]
struct WireEnvelope {
    ok: Option<OverlayResult>,
    error: Option<WireError>,
}

/// Zeroizes the underlying C buffer on drop before deallocation.
struct ZeroizingCString(Option<CString>);

impl ZeroizingCString {
    fn from_bytes(bytes: &Zeroizing<Vec<u8>>) -> Result<Self> {
        let cs = CString::new(bytes.as_slice())
            .map_err(|e| BridgeError::InvalidInput(format!("request contains NUL byte: {e}")))?;
        Ok(Self(Some(cs)))
    }

    fn as_ptr(&self) -> *const c_char {
        self.0.as_ref().map_or(std::ptr::null(), |cs| cs.as_ptr())
    }
}

impl Drop for ZeroizingCString {
    fn drop(&mut self) {
        if let Some(cs) = self.0.take() {
            let _wipe = Zeroizing::new(cs.into_bytes_with_nul());
        }
    }
}

/// RAII wrapper for C strings allocated by the Go bridge; `cue_free_string`
/// wipes the buffer before calling `free`.
struct CStringPtr {
    ptr: *mut c_char,
    _not_send_sync: PhantomData<*const ()>,
}

impl CStringPtr {
    /// Wraps a C string pointer returned by `cue_eval_overlay` or `cue_bridge_version`.
    ///
    /// # Safety
    ///
    /// `ptr` must either be null or a valid NUL-terminated heap string returned by
    /// the Go bridge that has not yet been freed.
    const unsafe fn new(ptr: *mut c_char) -> Self {
        Self {
            ptr,
            _not_send_sync: PhantomData,
        }
    }

    fn as_str(&self, max_bytes: usize) -> Result<&str> {
        if self.ptr.is_null() {
            return Err(BridgeError::Ffi("Go bridge returned null pointer".into()));
        }
        // SAFETY: Checked non-null above; Go returns a NUL-terminated C string
        // whose lifetime spans until `cue_free_string` runs in `Drop`.
        let cstr = unsafe { CStr::from_ptr(self.ptr) };
        let bytes = cstr.to_bytes();
        if bytes.len() > max_bytes {
            return Err(BridgeError::Limit(format!(
                "CUE bridge output ({} bytes) exceeds limit ({max_bytes} bytes)",
                bytes.len()
            )));
        }
        std::str::from_utf8(bytes)
            .map_err(|e| BridgeError::Ffi(format!("Go bridge returned invalid UTF-8: {e}")))
    }
}

impl Drop for CStringPtr {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was returned by the Go bridge and has not been freed yet.
            unsafe {
                cue_free_string(self.ptr);
            }
        }
    }
}

#[cfg(not(docsrs))]
#[link(name = "cue_bridge")]
unsafe extern "C" {
    fn cue_eval_overlay(request_json: *const c_char) -> *mut c_char;
    fn cue_free_string(s: *mut c_char);
    fn cue_bridge_version() -> *mut c_char;
}

#[cfg(docsrs)]
unsafe fn cue_eval_overlay(_: *const c_char) -> *mut c_char {
    panic!("FFI not available in docsrs builds")
}

#[cfg(docsrs)]
unsafe fn cue_free_string(_: *mut c_char) {}

#[cfg(docsrs)]
unsafe fn cue_bridge_version() -> *mut c_char {
    panic!("FFI not available in docsrs builds")
}

/// Evaluates an in-memory CUE module (`files` mapping relative path -> contents)
/// using Go `cue/load`'s `Config.Overlay`. Zero files are written to disk.
pub fn evaluate_overlay(
    files: &BTreeMap<String, String>,
    options: &OverlayOptions,
) -> Result<OverlayResult> {
    let max_output_bytes = options.max_output_bytes.clamp(1, MAX_ALLOWED_OUTPUT_BYTES);
    let timeout_ms = u64::try_from(options.timeout.as_millis())
        .unwrap_or(u64::MAX)
        .clamp(1, 60_000);

    let req = OverlayRequest {
        files,
        package_name: &options.package_name,
        allow_registry: options.allow_registry,
        timeout_ms,
        max_output_bytes,
    };
    let req_json = Zeroizing::new(
        serde_json::to_vec(&req)
            .map_err(|e| BridgeError::InvalidInput(format!("serializing overlay request: {e}")))?,
    );
    let c_req = ZeroizingCString::from_bytes(&req_json)?;
    drop(req_json);

    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<OverlayResult>>(1);
    let wait_timeout = Duration::from_millis(timeout_ms).saturating_add(Duration::from_millis(500));

    std::thread::spawn(move || {
        let res = (|| {
            // SAFETY: `c_req.as_ptr()` is a valid NUL-terminated C string alive for the call,
            // and `cue_eval_overlay` returns a heap string owned by us until `cue_free_string`.
            let raw_ptr = unsafe { cue_eval_overlay(c_req.as_ptr()) };
            drop(c_req);
            // SAFETY: `raw_ptr` came directly from `cue_eval_overlay` and is freed on drop.
            let guard = unsafe { CStringPtr::new(raw_ptr) };
            let envelope_str = guard.as_str(max_output_bytes.saturating_add(4096))?;
            parse_envelope(envelope_str)
        })();
        let _ = tx.send(res);
    });

    match rx.recv_timeout(wait_timeout) {
        Ok(res) => res,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(BridgeError::Limit(format!(
            "CUE evaluation timed out after {timeout_ms}ms"
        ))),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(BridgeError::Ffi(
            "CUE evaluation worker disconnected".into(),
        )),
    }
}

/// Returns the version string of the linked Go CUE bridge.
pub fn bridge_version() -> Result<String> {
    // SAFETY: `cue_bridge_version` returns a newly allocated C string owned until freed.
    let ptr = unsafe { cue_bridge_version() };
    // SAFETY: `ptr` came directly from `cue_bridge_version`.
    let guard = unsafe { CStringPtr::new(ptr) };
    guard.as_str(1024).map(str::to_owned)
}

fn parse_envelope(raw: &str) -> Result<OverlayResult> {
    let env: WireEnvelope = serde_json::from_str(raw)
        .map_err(|e| BridgeError::Ffi(format!("invalid JSON envelope from Go bridge: {e}")))?;
    if let Some(err) = env.error {
        return Err(match err.code.as_str() {
            "INVALID_INPUT" => BridgeError::InvalidInput(err.message),
            "REGISTRY_INIT" | "REGISTRY_DISABLED" => BridgeError::Registry(err.message),
            "TIMEOUT" | "OUTPUT_LIMIT" => BridgeError::Limit(err.message),
            "LOAD_INSTANCE" | "BUILD_VALUE" => BridgeError::Evaluation(err.message),
            _ => BridgeError::Ffi(err.message),
        });
    }
    env.ok
        .ok_or_else(|| BridgeError::Ffi("missing both ok and error in Go bridge response".into()))
}
