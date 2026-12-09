//! Streaming secret masking for child process `stdout`/`stderr` and
//! policy-enforced process spawning.

use std::collections::BTreeMap;
use std::io::Write;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use dern_core::env_policy::{is_dern_var, validate_env};
use tokio::io::AsyncReadExt as _;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Replacement marker written in place of masked secret values.
pub const MASK_REPLACEMENT: &[u8] = b"<concealed by dern>";

/// Holds deduplicated secret byte sequences sorted longest-first for streaming
/// redaction. All buffers are zeroized on drop.
#[derive(Clone)]
pub struct SecretMasker {
    secrets: Vec<Zeroizing<Vec<u8>>>,
    max_len: usize,
}

impl SecretMasker {
    /// Builds a [`SecretMasker`] from non-empty secret strings.
    #[must_use]
    pub fn new<I>(secrets: I) -> Self
    where
        I: IntoIterator<Item = Zeroizing<String>>,
    {
        let mut raw: Vec<Zeroizing<Vec<u8>>> = secrets
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(|mut s| {
                let bytes = Zeroizing::new(s.as_bytes().to_vec());
                s.zeroize();
                bytes
            })
            .collect();

        // Sort longest-first, then lexicographically, and deduplicate.
        raw.sort_by(|a, b| {
            b.len()
                .cmp(&a.len())
                .then_with(|| a.as_slice().cmp(b.as_slice()))
        });
        raw.dedup_by(|a, b| a.as_slice() == b.as_slice());

        let max_len = raw.first().map_or(0, |v| v.len());
        Self {
            secrets: raw,
            max_len,
        }
    }

    /// Returns `true` when there are no non-empty secrets to mask.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// Creates a per-stream [`StreamFilter`] borrowing this masker.
    #[must_use]
    pub fn filter(&self) -> StreamFilter<'_> {
        StreamFilter {
            masker: self,
            buf: Zeroizing::new(Vec::new()),
        }
    }

    /// Masks all secret occurrences in a complete in-memory byte slice.
    #[cfg(test)]
    #[must_use]
    pub fn mask_bytes(&self, input: &[u8]) -> Vec<u8> {
        if self.is_empty() {
            return input.to_vec();
        }
        let mut out = Vec::with_capacity(input.len());
        let mut filter = self.filter();
        let _ = filter.feed(input, &mut out);
        let _ = filter.finish(&mut out);
        out
    }

    /// Finds the earliest complete match `(start_offset, match_len)` in `buf`.
    /// When multiple secrets match at the earliest offset, the longest wins.
    fn find_earliest_match(&self, buf: &[u8]) -> Option<(usize, usize)> {
        for pos in 0..buf.len() {
            let tail = &buf[pos..];
            // `self.secrets` is sorted longest-first, so first match at `pos` is longest.
            for secret in &self.secrets {
                let slen = secret.len();
                if slen <= tail.len() && tail[..slen] == *secret.as_slice() {
                    return Some((pos, slen));
                }
            }
        }
        None
    }

    /// Returns `true` if some earlier offset `p <= match_pos` begins a partial
    /// prefix of a longer secret that could complete once more bytes arrive.
    fn could_extend_at_or_before(&self, buf: &[u8], match_pos: usize, match_len: usize) -> bool {
        for p in 0..=match_pos {
            let tail = &buf[p..];
            for secret in &self.secrets {
                let slen = secret.len();
                if slen > tail.len()
                    && (p < match_pos || slen > match_len)
                    && secret.as_slice().starts_with(tail)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Length of the longest suffix of `buf` that is a strict prefix of any secret.
    fn holdback_len(&self, buf: &[u8]) -> usize {
        if self.max_len <= 1 || buf.is_empty() {
            return 0;
        }
        let max_check = buf.len().min(self.max_len - 1);
        for k in (1..=max_check).rev() {
            let suffix = &buf[buf.len() - k..];
            if self
                .secrets
                .iter()
                .any(|s| s.len() > k && s.as_slice().starts_with(suffix))
            {
                return k;
            }
        }
        0
    }
}

impl Zeroize for SecretMasker {
    fn zeroize(&mut self) {
        while let Some(mut s) = self.secrets.pop() {
            s.zeroize();
        }
        self.max_len = 0;
    }
}

impl Drop for SecretMasker {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SecretMasker {}

/// Incremental rolling byte filter that masks secrets across arbitrary chunk boundaries.
pub struct StreamFilter<'a> {
    masker: &'a SecretMasker,
    buf: Zeroizing<Vec<u8>>,
}

impl StreamFilter<'_> {
    /// Feeds a chunk of stream bytes, writing safe non-matching prefixes and
    /// `<concealed by dern>` replacements to `out`.
    pub fn feed(&mut self, chunk: &[u8], out: &mut impl Write) -> std::io::Result<()> {
        if self.masker.is_empty() {
            out.write_all(chunk)?;
            return out.flush();
        }
        self.buf.extend_from_slice(chunk);
        self.drain_matches(true, out)?;
        let holdback = self.masker.holdback_len(&self.buf);
        let safe_end = self.buf.len().saturating_sub(holdback);
        if safe_end > 0 {
            out.write_all(&self.buf[..safe_end])?;
            self.buf.drain(..safe_end);
        }
        out.flush()
    }

    /// Flushes all remaining buffered bytes at EOF, applying any remaining matches
    /// and zeroizing the internal rolling buffer.
    pub fn finish(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            self.drain_matches(false, out)?;
            if !self.buf.is_empty() {
                out.write_all(&self.buf)?;
                self.buf.zeroize();
                self.buf.clear();
            }
        }
        out.flush()
    }

    fn drain_matches(&mut self, allow_defer: bool, out: &mut impl Write) -> std::io::Result<()> {
        while let Some((pos, len)) = self.masker.find_earliest_match(&self.buf) {
            if allow_defer && self.masker.could_extend_at_or_before(&self.buf, pos, len) {
                break;
            }
            if pos > 0 {
                out.write_all(&self.buf[..pos])?;
            }
            out.write_all(MASK_REPLACEMENT)?;
            self.buf.drain(..pos + len);
        }
        Ok(())
    }
}

impl Drop for StreamFilter<'_> {
    fn drop(&mut self) {
        self.buf.zeroize();
    }
}

/// Validates `env` against [`dern_core::env_policy`], scrubs `DERN_*` variables,
/// builds a synchronous [`std::process::Command`], and zeroizes `env`.
pub(crate) fn prepare_command(
    env: &BTreeMap<String, String>,
    clean: bool,
    command: &[String],
) -> Result<(String, std::process::Command)> {
    let Some((program, args)) = command.split_first() else {
        bail!("no command given");
    };
    validate_env(env)?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    apply_env_to_std_command(&mut cmd, env, clean);
    Ok((program.clone(), cmd))
}

fn apply_env_to_std_command(
    cmd: &mut std::process::Command,
    env: &BTreeMap<String, String>,
    clean: bool,
) {
    if clean {
        cmd.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
    } else {
        for (k, _) in std::env::vars_os() {
            if is_dern_var(&k.to_string_lossy()) {
                cmd.env_remove(&k);
            }
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
}

fn apply_env_to_tokio_command(
    cmd: &mut tokio::process::Command,
    env: &BTreeMap<String, String>,
    clean: bool,
) {
    if clean {
        cmd.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
    } else {
        for (k, _) in std::env::vars_os() {
            if is_dern_var(&k.to_string_lossy()) {
                cmd.env_remove(&k);
            }
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
}

/// Zeroizes all values in an environment map and clears it.
pub fn zeroize_env_map(env: &mut BTreeMap<String, String>) {
    while let Some((mut k, mut v)) = env.pop_first() {
        k.zeroize();
        v.zeroize();
    }
}

/// Executes `command` with `env` added (or only `env` + `PATH` when `clean`),
/// enforcing [`dern_core::env_policy`], scrubbing `DERN_*`, zeroizing `env`,
/// and replacing the process image on Unix.
pub fn spawn_env(
    mut env: BTreeMap<String, String>,
    clean: bool,
    command: &[String],
) -> Result<i32> {
    let res = prepare_command(&env, clean, command);
    zeroize_env_map(&mut env);
    let (program, mut cmd) = res?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = cmd.exec();
        Err(anyhow::Error::new(err).context(format!("running {program}")))
    }
    #[cfg(not(unix))]
    {
        let status = cmd.status().with_context(|| format!("running {program}"))?;
        Ok(status.code().unwrap_or(1))
    }
}

/// Executes `command` with `env`, stream-masking all secrets in `secrets_to_mask`
/// on child `stdout` and `stderr` with `<concealed by dern>` when `mask` is `true`
/// and `secrets_to_mask` is non-empty.
pub async fn spawn_env_masked(
    mut env: BTreeMap<String, String>,
    mut secrets_to_mask: Vec<Zeroizing<String>>,
    clean: bool,
    mask: bool,
    command: &[String],
) -> Result<i32> {
    if !mask || secrets_to_mask.is_empty() {
        while let Some(mut s) = secrets_to_mask.pop() {
            s.zeroize();
        }
        return spawn_env(env, clean, command);
    }

    let Some((program, args)) = command.split_first() else {
        zeroize_env_map(&mut env);
        return Err(anyhow::anyhow!("no command given"));
    };
    if let Err(e) = validate_env(&env) {
        zeroize_env_map(&mut env);
        return Err(e.into());
    }

    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_env_to_tokio_command(&mut cmd, &env, clean);
    zeroize_env_map(&mut env);

    let program_name = program.clone();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("running {program_name}"))?;

    let masker = Arc::new(SecretMasker::new(std::mem::take(&mut secrets_to_mask)));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_task = tokio::spawn({
        let masker = Arc::clone(&masker);
        async move {
            if let Some(mut reader) = stdout {
                let mut filter = masker.filter();
                let mut buf = Zeroizing::new([0u8; 8192]);
                loop {
                    let n = reader.read(&mut *buf).await?;
                    if n == 0 {
                        break;
                    }
                    let mut handle = std::io::stdout().lock();
                    filter.feed(&buf[..n], &mut handle)?;
                }
                let mut handle = std::io::stdout().lock();
                filter.finish(&mut handle)?;
            }
            Ok::<(), std::io::Error>(())
        }
    });

    let err_task = tokio::spawn({
        let masker = Arc::clone(&masker);
        async move {
            if let Some(mut reader) = stderr {
                let mut filter = masker.filter();
                let mut buf = Zeroizing::new([0u8; 8192]);
                loop {
                    let n = reader.read(&mut *buf).await?;
                    if n == 0 {
                        break;
                    }
                    let mut handle = std::io::stderr().lock();
                    filter.feed(&buf[..n], &mut handle)?;
                }
                let mut handle = std::io::stderr().lock();
                filter.finish(&mut handle)?;
            }
            Ok::<(), std::io::Error>(())
        }
    });

    let status = child
        .wait()
        .await
        .with_context(|| format!("waiting for {program_name}"))?;
    let _ = out_task.await;
    let _ = err_task.await;
    drop(masker);

    Ok(exit_status_code(status))
}

fn exit_status_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        status.signal().map_or(1, |s| 128 + s)
    }
    #[cfg(not(unix))]
    {
        1
    }
}

/// Captures masked `stdout` and `stderr` bytes for testing child masking end-to-end.
#[cfg(test)]
pub(crate) async fn run_masked_capture(
    mut env: BTreeMap<String, String>,
    mut secrets_to_mask: Vec<Zeroizing<String>>,
    clean: bool,
    mask: bool,
    command: &[String],
) -> Result<(i32, Vec<u8>, Vec<u8>)> {
    let Some((program, args)) = command.split_first() else {
        zeroize_env_map(&mut env);
        return Err(anyhow::anyhow!("no command given"));
    };
    validate_env(&env)?;
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_env_to_tokio_command(&mut cmd, &env, clean);
    zeroize_env_map(&mut env);

    let mut child = cmd.spawn()?;
    let masker = Arc::new(if mask {
        SecretMasker::new(std::mem::take(&mut secrets_to_mask))
    } else {
        SecretMasker::new(Vec::new())
    });
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_task = tokio::spawn({
        let masker = Arc::clone(&masker);
        async move {
            let mut out = Vec::new();
            if let Some(mut reader) = stdout {
                let mut filter = masker.filter();
                let mut buf = Zeroizing::new([0u8; 64]);
                loop {
                    let n = reader.read(&mut *buf).await?;
                    if n == 0 {
                        break;
                    }
                    filter.feed(&buf[..n], &mut out)?;
                }
                filter.finish(&mut out)?;
            }
            Ok::<Vec<u8>, std::io::Error>(out)
        }
    });

    let err_task = tokio::spawn({
        let masker = Arc::clone(&masker);
        async move {
            let mut err = Vec::new();
            if let Some(mut reader) = stderr {
                let mut filter = masker.filter();
                let mut buf = Zeroizing::new([0u8; 64]);
                loop {
                    let n = reader.read(&mut *buf).await?;
                    if n == 0 {
                        break;
                    }
                    filter.feed(&buf[..n], &mut err)?;
                }
                filter.finish(&mut err)?;
            }
            Ok::<Vec<u8>, std::io::Error>(err)
        }
    });

    let status = child.wait().await?;
    let out = out_task.await??;
    let err = err_task.await??;
    Ok((exit_status_code(status), out, err))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use proptest::prelude::*;
    use zeroize::Zeroizing;

    use super::{SecretMasker, run_masked_capture};

    #[test]
    fn masks_secrets_across_arbitrary_byte_splits_and_overlapping_prefixes() {
        let masker = SecretMasker::new([
            Zeroizing::new("super-secret-value-long".to_owned()),
            Zeroizing::new("super-secret".to_owned()),
            Zeroizing::new("cde".to_owned()),
            Zeroizing::new("abcdef".to_owned()),
            Zeroizing::new("line1\nline2".to_owned()),
        ]);

        let input = b"hdr super-secret-value-long mid super-secret xabcdefy line1\nline2 end";
        let expected = b"hdr <concealed by dern> mid <concealed by dern> x<concealed by dern>y <concealed by dern> end";
        assert_eq!(masker.mask_bytes(input), expected);

        // Feed 1 byte at a time to stress chunk-boundary prefix holdback.
        let mut out_1b = Vec::new();
        let mut filter = masker.filter();
        for b in input {
            filter.feed(&[*b], &mut out_1b).unwrap();
        }
        filter.finish(&mut out_1b).unwrap();
        assert_eq!(out_1b, expected);

        // Partial prefix at EOF must still flush cleanly.
        let mut out_eof = Vec::new();
        let mut filter_eof = masker.filter();
        filter_eof.feed(b"tail super-sec", &mut out_eof).unwrap();
        filter_eof.finish(&mut out_eof).unwrap();
        assert_eq!(out_eof, b"tail super-sec");
    }

    proptest! {
        #[test]
        fn streaming_mask_never_leaks_secret_in_any_chunking(
            secret in "[a-zA-Z0-9_-]{4,16}",
            prefix in "[a-z ]{0,16}",
            suffix in "[a-z ]{0,16}",
            chunk_size in 1usize..8,
        ) {
            let masker = SecretMasker::new([Zeroizing::new(secret.clone())]);
            let payload = format!("{prefix}{secret}{suffix}{secret}");
            let mut out = Vec::new();
            let mut filter = masker.filter();
            for chunk in payload.as_bytes().chunks(chunk_size) {
                filter.feed(chunk, &mut out).unwrap();
            }
            filter.finish(&mut out).unwrap();
            let rendered = String::from_utf8(out).unwrap();
            prop_assert!(!rendered.contains(&secret));
            prop_assert!(rendered.contains("<concealed by dern>"));
        }
    }

    #[tokio::test]
    async fn child_stdout_and_stderr_are_masked_unless_opted_out() {
        let env = BTreeMap::from([("API_TOKEN".into(), "tok-9988776655".into())]);
        let secrets = vec![Zeroizing::new("tok-9988776655".to_owned())];
        let cmd = vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "printf 'out=%s\\n' \"$API_TOKEN\"; printf 'err=%s\\n' \"$API_TOKEN\" >&2".to_owned(),
        ];

        let (code, out, err) = run_masked_capture(env.clone(), secrets.clone(), false, true, &cmd)
            .await
            .unwrap();
        assert_eq!(code, 0);
        assert_eq!(String::from_utf8(out).unwrap(), "out=<concealed by dern>\n");
        assert_eq!(String::from_utf8(err).unwrap(), "err=<concealed by dern>\n");

        let (code2, out2, err2) = run_masked_capture(env, secrets, false, false, &cmd)
            .await
            .unwrap();
        assert_eq!(code2, 0);
        assert_eq!(String::from_utf8(out2).unwrap(), "out=tok-9988776655\n");
        assert_eq!(String::from_utf8(err2).unwrap(), "err=tok-9988776655\n");
    }
}
