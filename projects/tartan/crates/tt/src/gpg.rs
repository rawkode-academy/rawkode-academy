//! Git and Jujutsu `gpgsm` signing-program interface (design D7).
//!
//! Git runs `gpg.x509.program` without a shell, as `<program> --status-fd=<n> -bsau <key>` to
//! sign and `<program> --status-fd=<n> --verify <file> -` to verify. Jujutsu (`jj` with
//! `signing.backend = "gpgsm"`) invokes the same `gpgsm` interface with flags in arbitrary order,
//! two-argument `--status-fd <n>`, attached `-u<key>`, benign flags (`--batch`, `--no-tty`,
//! `--pinentry-mode=...`), and `--` before filenames. `tt` recognises these argument lists before
//! clap and parses them by hand. `--keyid-format=long` is Git's OpenPGP verify argv, which reaches
//! `tt` only when it was misconfigured as `gpg.program`; it is parsed here so `tt` can explain the
//! mistake.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::sync::Mutex;

/// What Git or another `gpgsm` caller asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpgCall {
    /// Sign standard input as `key`.
    Sign {
        /// The status descriptor.
        status_fd: i32,
        /// The `-u` key: a DID, or the committer identity when `user.signingKey` is unset.
        key: String,
    },
    /// Verify the signature in `file` over standard input.
    Verify {
        /// The status descriptor.
        status_fd: i32,
        /// The signature file.
        file: String,
    },
    /// Git verifying with `tt` as its OpenPGP program (`gpg.program=tt`).
    OpenPgpVerify {
        /// The status descriptor, when given.
        status_fd: Option<i32>,
    },
}

/// Whether `args` (without the program name) look like a `gpgsm` / Git signing-program call
/// rather than a `tt` CLI subcommand.
pub fn is_gpg_argv(args: &[String]) -> bool {
    let Some(first) = args.first().map(String::as_str) else {
        return false;
    };
    if !first.starts_with('-') || matches!(first, "-h" | "--help" | "-V" | "--version") {
        return false;
    }
    for arg in args {
        let s = arg.as_str();
        if s == "--" {
            break;
        }
        if s == "--status-fd"
            || s.starts_with("--status-fd=")
            || s == "--keyid-format=long"
            || s == "--verify"
            || s == "--detach-sign"
            || s == "--batch"
            || s == "--no-tty"
            || s == "--local-user"
            || s.starts_with("--local-user=")
            || s == "--pinentry-mode"
            || s.starts_with("--pinentry-mode=")
        {
            return true;
        }
        if s.starts_with('-') && !s.starts_with("--") && s.len() > 1 {
            let letters = &s[1..];
            if letters.starts_with('b') || letters.starts_with('u') || letters.contains('b') {
                return true;
            }
        }
    }
    false
}

fn parse_fd(value: &str) -> Result<i32, String> {
    value
        .parse::<i32>()
        .ok()
        .filter(|fd| *fd >= 0)
        .ok_or_else(|| format!("--status-fd needs a descriptor number, got {value:?}"))
}

/// Parses Git's or Jujutsu's `gpgsm` argument list.
pub fn parse(args: &[String]) -> Result<GpgCall, String> {
    if args.is_empty() {
        return Err("no arguments".to_owned());
    }
    let mut status_fd: Option<i32> = None;
    let mut openpgp = false;
    let mut verify = false;
    let mut detach = false;
    let mut key: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut after_double_dash = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        index += 1;
        if after_double_dash {
            positionals.push(arg.to_owned());
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            continue;
        }
        match arg {
            "--keyid-format=long" => openpgp = true,
            "--status-fd" => {
                let value = args
                    .get(index)
                    .ok_or_else(|| "--status-fd needs a descriptor number".to_owned())?;
                index += 1;
                status_fd = Some(parse_fd(value)?);
            }
            _ if arg.starts_with("--status-fd=") => {
                status_fd = Some(parse_fd(&arg["--status-fd=".len()..])?);
            }
            "--verify" => verify = true,
            "--detach-sign" => detach = true,
            "--armor" | "--sign" | "--batch" | "--no-tty" | "--yes" => {}
            "--pinentry-mode" => {
                let value = args
                    .get(index)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| "--pinentry-mode needs a value".to_owned())?;
                index += 1;
                let _ = value;
            }
            _ if arg.starts_with("--pinentry-mode=") => {}
            "--local-user" => {
                let value = args
                    .get(index)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| "-u needs a key".to_owned())?;
                index += 1;
                key = Some(value.clone());
            }
            _ if arg.starts_with("--local-user=") => {
                let value = &arg["--local-user=".len()..];
                if value.is_empty() {
                    return Err("--local-user needs a key".to_owned());
                }
                key = Some(value.to_owned());
            }
            "-" => positionals.push("-".to_owned()),
            _ if arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 => {
                let letters = &arg[1..];
                for (position, letter) in letters.char_indices() {
                    match letter {
                        'b' => detach = true,
                        's' | 'a' => {}
                        'u' => {
                            let attached = &letters[position + 1..];
                            if !attached.is_empty() {
                                key = Some(attached.to_owned());
                            } else {
                                let value = args
                                    .get(index)
                                    .filter(|v| !v.is_empty())
                                    .ok_or_else(|| "-u needs a key".to_owned())?;
                                index += 1;
                                key = Some(value.clone());
                            }
                            break;
                        }
                        _ => return Err(format!("unknown option {arg:?}")),
                    }
                }
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg:?}")),
            _ => positionals.push(arg.to_owned()),
        }
    }

    if openpgp {
        return Ok(GpgCall::OpenPgpVerify { status_fd });
    }
    let Some(fd) = status_fd else {
        return Err("missing --status-fd=<n>".to_owned());
    };
    if verify {
        if detach || key.is_some() {
            return Err("--verify cannot be combined with signing options".to_owned());
        }
        return match positionals.as_slice() {
            [file, dash] if dash == "-" && !file.is_empty() => Ok(GpgCall::Verify {
                status_fd: fd,
                file: file.clone(),
            }),
            _ => Err("verification is `--status-fd=<n> --verify [--] <file> -`".to_owned()),
        };
    }
    if !(positionals.is_empty() || positionals.as_slice() == ["-"]) {
        return Err(format!("unexpected positional arguments: {positionals:?}"));
    }
    match (detach, key) {
        (true, Some(key)) => Ok(GpgCall::Sign { status_fd: fd, key }),
        (false, _) => Err("only detached signatures (-b) are supported".to_owned()),
        (true, None) => Err("signing needs a key (-u <key>)".to_owned()),
    }
}

enum StatusSink {
    Stdout,
    Stderr,
    File(Mutex<File>),
    Failed(String),
    #[cfg(test)]
    Custom(Mutex<Box<dyn std::io::Write + Send>>),
}

/// Writes `[GNUPG:]` status lines to the caller's status descriptor.
pub struct StatusWriter {
    sink: StatusSink,
}

impl StatusWriter {
    /// A writer for descriptor `fd`.
    ///
    /// For descriptors `>= 3`, opens `/proc/self/fd/<fd>` (with `/dev/fd/<fd>` fallback) once
    /// without `unsafe` code, preserving any open error so callers can surface it cleanly rather
    /// than silently dropping status lines.
    pub fn new(fd: i32) -> Self {
        let sink = match fd {
            1 => StatusSink::Stdout,
            2 => StatusSink::Stderr,
            fd if fd >= 3 => match open_status_fd(fd) {
                Ok(file) => StatusSink::File(Mutex::new(file)),
                Err(error) => StatusSink::Failed(format!("cannot open status fd {fd}: {error}")),
            },
            fd => StatusSink::Failed(format!("invalid status fd {fd}")),
        };
        StatusWriter { sink }
    }

    #[cfg(test)]
    pub(crate) fn from_writer(writer: Box<dyn std::io::Write + Send>) -> Self {
        StatusWriter {
            sink: StatusSink::Custom(Mutex::new(writer)),
        }
    }

    /// Writes `[GNUPG:] <line>`, returning any I/O error instead of silently dropping it.
    /// Every value in `line` must already be syntax-checked and free of control characters
    /// (design D7, *Status-line hygiene*); anything with a control character is refused.
    pub fn try_line(&self, line: &str) -> std::io::Result<()> {
        if line.chars().any(char::is_control) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "status line contains control characters",
            ));
        }
        let text = format!("[GNUPG:] {line}\n");
        match &self.sink {
            StatusSink::Stdout => {
                let mut out = std::io::stdout().lock();
                out.write_all(text.as_bytes())?;
                out.flush()
            }
            StatusSink::Stderr => {
                let mut out = std::io::stderr().lock();
                out.write_all(text.as_bytes())?;
                out.flush()
            }
            StatusSink::File(file) => {
                let mut guard = file.lock().unwrap_or_else(|e| e.into_inner());
                guard.write_all(text.as_bytes())?;
                guard.flush()
            }
            StatusSink::Failed(message) => Err(std::io::Error::other(message.clone())),
            #[cfg(test)]
            StatusSink::Custom(writer) => {
                let mut guard = writer.lock().unwrap_or_else(|e| e.into_inner());
                guard.write_all(text.as_bytes())?;
                guard.flush()
            }
        }
    }

    /// Writes `[GNUPG:] <line>`, reporting any I/O error to stderr and returning `false` on
    /// failure.
    pub fn line(&self, line: &str) -> bool {
        match self.try_line(line) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("tt: writing status line failed: {error}");
                false
            }
        }
    }
}

fn open_status_fd(fd: i32) -> std::io::Result<File> {
    let proc_path = format!("/proc/self/fd/{fd}");
    match OpenOptions::new().write(true).open(&proc_path) {
        Ok(file) => Ok(file),
        Err(proc_err) => OpenOptions::new()
            .write(true)
            .open(format!("/dev/fd/{fd}"))
            .map_err(|dev_err| {
                std::io::Error::new(
                    dev_err.kind(),
                    format!("{proc_path}: {proc_err}; /dev/fd/{fd}: {dev_err}"),
                )
            }),
    }
}

/// Whether `value` may appear in a status line: non-empty, at most 2048 bytes, printable ASCII
/// without whitespace.
pub fn status_safe(value: &str) -> bool {
    !value.is_empty() && value.len() <= 2048 && value.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn git_sign_argv() {
        assert_eq!(
            parse(&args("--status-fd=2 -bsau did:plc:abc")),
            Ok(GpgCall::Sign {
                status_fd: 2,
                key: "did:plc:abc".into()
            })
        );
        for separated in [
            "--status-fd=2 -b -s -a -u did:plc:abc",
            "--status-fd 2 -b -s -a -u did:plc:abc",
            "--status-fd=2 --detach-sign --armor --local-user did:plc:abc",
            "--status-fd=2 -bsa -u did:plc:abc",
            "--status-fd=2 --detach-sign --local-user=did:plc:abc",
            "-bsaudid:plc:abc --status-fd=2",
            "--batch --no-tty --pinentry-mode=cancel -b -a -udid:plc:abc --status-fd 2",
            "-u did:plc:abc --armor --detach-sign --status-fd=2 --batch --pinentry-mode cancel",
        ] {
            assert!(is_gpg_argv(&args(separated)), "is_gpg_argv({separated})");
            assert_eq!(
                parse(&args(separated)),
                Ok(GpgCall::Sign {
                    status_fd: 2,
                    key: "did:plc:abc".into()
                }),
                "{separated}"
            );
        }
        // Git passes the committer identity when user.signingKey is unset.
        let committer = vec![
            "--status-fd=2".to_owned(),
            "-bsau".to_owned(),
            "Alice <alice@example.com>".to_owned(),
        ];
        assert_eq!(
            parse(&committer),
            Ok(GpgCall::Sign {
                status_fd: 2,
                key: "Alice <alice@example.com>".into()
            })
        );
    }

    #[test]
    fn jj_and_git_verify_argv() {
        for form in [
            "--status-fd=1 --verify /tmp/sig -",
            "--status-fd 1 --verify /tmp/sig -",
            "--batch --no-tty --verify --status-fd=1 -- /tmp/sig -",
            "--status-fd=1 --verify -- -leading-dash-sig -",
        ] {
            assert!(is_gpg_argv(&args(form)), "is_gpg_argv({form})");
            let expected_file = if form.contains("-leading-dash-sig") {
                "-leading-dash-sig"
            } else {
                "/tmp/sig"
            };
            assert_eq!(
                parse(&args(form)),
                Ok(GpgCall::Verify {
                    status_fd: 1,
                    file: expected_file.into(),
                }),
                "{form}"
            );
        }
        assert_eq!(
            parse(&args(
                "--keyid-format=long --status-fd=1 --verify /tmp/sig -"
            )),
            Ok(GpgCall::OpenPgpVerify { status_fd: Some(1) })
        );
        assert_eq!(
            parse(&args(
                "--status-fd 1 --keyid-format=long --verify /tmp/sig -"
            )),
            Ok(GpgCall::OpenPgpVerify { status_fd: Some(1) })
        );
        assert!(parse(&args("--status-fd=1 --verify /tmp/sig")).is_err());
    }

    #[test]
    fn unknown_flags_and_cli_commands_are_handled_correctly() {
        assert!(parse(&args("--status-fd=2 --clearsign")).is_err());
        assert!(parse(&args("--status-fd=2 -bsau")).is_err());
        assert!(parse(&args("--status-fd=2 -bx -u k")).is_err());
        assert!(parse(&args("--status-fd=x -bsau k")).is_err());
        assert!(parse(&args("--status-fd=2 -sau k")).is_err());
        assert!(parse(&args("-bsau k")).is_err());
        assert!(is_gpg_argv(&args("--status-fd=2 -bsau k")));
        assert!(is_gpg_argv(&args("--keyid-format=long --verify f -")));
        assert!(!is_gpg_argv(&args("--help")));
        assert!(!is_gpg_argv(&args("-h")));
        assert!(!is_gpg_argv(&args("--version")));
        assert!(!is_gpg_argv(&args("-V")));
        assert!(!is_gpg_argv(&args("login --signing")));
        assert!(!is_gpg_argv(&args("git setup")));
        assert!(!is_gpg_argv(&args("sign --status-fd=2 -bsau k")));
    }

    #[test]
    fn status_writer_reports_errors_and_rejects_control_chars() {
        let writer = StatusWriter::new(999_999);
        assert!(writer.try_line("NEWSIG").is_err());

        let buf = std::sync::Arc::new(Mutex::new(Vec::<u8>::new()));
        struct Shared(std::sync::Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Shared {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0.lock().expect("lock").extend_from_slice(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let writer = StatusWriter::from_writer(Box::new(Shared(buf.clone())));
        writer.try_line("BEGIN_SIGNING").expect("write");
        assert!(writer.try_line("BAD\nINJECTED").is_err());
        assert_eq!(
            String::from_utf8(buf.lock().expect("lock").clone()).expect("utf8"),
            "[GNUPG:] BEGIN_SIGNING\n"
        );
    }

    #[test]
    fn status_values_never_carry_whitespace() {
        assert!(status_safe("did:plc:abcdefghijklmnopqrstuvwx"));
        assert!(!status_safe("did:plc:abc\n[GNUPG:] GOODSIG x"));
        assert!(!status_safe("@alice example"));
        assert!(!status_safe(""));
    }
}
