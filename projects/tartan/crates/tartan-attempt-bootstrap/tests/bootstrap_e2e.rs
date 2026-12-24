//! Offline end-to-end tests for the `tartan-attempt-bootstrap` binary.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tartan_attempt_bootstrap::{
    BaseCompareMode, BootstrapEnvelope, BootstrapLaunchSpec, IDENTITY_SECRET_ENV_VAR,
    INPUTS_ENV_VAR, MAX_REPORT_BYTES, REGISTRY_GRANT_ENV_VAR, RegistryLogin,
    UnresolvableBasePolicy,
};
use tempfile::TempDir;

const BOOTSTRAP_BIN: &str = env!("CARGO_BIN_EXE_tartan-attempt-bootstrap");

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Tartan Test")
        .env("GIT_AUTHOR_EMAIL", "test@tartan.local")
        .env("GIT_COMMITTER_NAME", "Tartan Test")
        .env("GIT_COMMITTER_EMAIL", "test@tartan.local")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Creates a local bare Git repository with two commits (base -> head) and `.gitignore` ignoring
/// `cue.mod/gen/`. Returns `(bare_dir, base_sha, head_sha)`.
fn create_test_bare_repo(root: &Path) -> (PathBuf, String, String) {
    let work = root.join("seed-work");
    let bare = root.join("origin.git");
    fs::create_dir_all(&work).expect("work");
    fs::create_dir_all(&bare).expect("bare");

    run_git(&bare, &["init", "--bare", "-q"]);
    run_git(&work, &["init", "-q", "-b", "main"]);
    // Match rawkode-academy monorepo's per-provider `.gitignore` rule (not a blanket `cue.mod/gen/`).
    fs::write(
        work.join(".gitignore"),
        "/cue.mod/gen/registry.terraform.io/hashicorp/random/\n",
    )
    .expect("gitignore");
    fs::create_dir_all(work.join("cue.mod")).expect("cue.mod");
    fs::write(
        work.join("cue.mod/module.cue"),
        "module: \"example.test\"\n",
    )
    .expect("module");
    fs::write(work.join("README.md"), "base\n").expect("readme");
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "-q", "-m", "base"]);
    let base_sha = run_git(&work, &["rev-parse", "HEAD"]);

    fs::create_dir_all(work.join("projects/tartan/docs")).expect("docs dir");
    fs::write(work.join("projects/tartan/docs/index.mdx"), "# Hello\n").expect("mdx");
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "-q", "-m", "head"]);
    let head_sha = run_git(&work, &["rev-parse", "HEAD"]);

    run_git(
        &work,
        &["remote", "add", "origin", bare.to_str().expect("utf8")],
    );
    run_git(&work, &["push", "-q", "origin", "main"]);

    (bare, base_sha, head_sha)
}

fn write_executable_script(path: &Path, script: &str) {
    fs::write(path, script).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
}

#[test]
fn pristine_checkout_sanitized_env_prebaked_gen_and_report_fd_pass() {
    let tmp = TempDir::new().expect("tempdir");
    let (bare, base_sha, head_sha) = create_test_bare_repo(tmp.path());

    // Pre-baked cue.mod/gen directory containing BOTH a gitignored provider (must be restored)
    // and an unignored provider (must be skipped so git status stays clean).
    let prebaked_gen = tmp.path().join("prebaked-cue-gen");
    fs::create_dir_all(prebaked_gen.join("registry.terraform.io/hashicorp/random"))
        .expect("prebaked dir");
    fs::write(
        prebaked_gen.join("registry.terraform.io/hashicorp/random/schema.cue"),
        "package random\n",
    )
    .expect("schema file");
    fs::create_dir_all(prebaked_gen.join("registry.terraform.io/unignored/other"))
        .expect("unignored dir");
    fs::write(
        prebaked_gen.join("registry.terraform.io/unignored/other/schema.cue"),
        "package other\n",
    )
    .expect("unignored schema file");
    let npm_cache = tmp.path().join("npm-cache");
    fs::create_dir_all(&npm_cache).expect("npm cache");

    let env_dump_path = tmp.path().join("child-env.txt");
    let ctx_copy_path = tmp.path().join("seen-context.json");
    let fd_record_path = tmp.path().join("seen-fd.txt");

    // Stub `cuenv` that verifies checkout cleanliness, pre-baked cue.mod/gen, read-only context
    // file, sanitized env, and writes a valid schema v1 report directly to `--report-fd`.
    let fake_cuenv = tmp.path().join("fake-cuenv.sh");
    let script = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
CTX=""
RFD=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --context-file) CTX="$2"; shift 2 ;;
    --report-fd) RFD="$2"; shift 2 ;;
    *) shift ;;
  esac
done

# Verify HEAD and clean working tree (per-provider ignored cue.mod/gen restored, unignored skipped).
test "$(git rev-parse HEAD)" = "{head_sha}"
test -z "$(git status --porcelain)"
test -f "cue.mod/gen/registry.terraform.io/hashicorp/random/schema.cue"
test ! -e "cue.mod/gen/registry.terraform.io/unignored/other/schema.cue"

# Verify context.json is readable and mode 0444.
cp "$CTX" "{ctx_copy}"
MODE="$(stat -c '%a' "$CTX")"
test "$MODE" = "444"

# cuenv refuses a state directory that is not private to its user.
test "$(stat -c '%a' "$CUENV_STATE_DIR")" = "700"
test "$(stat -c '%u' "$CUENV_STATE_DIR")" = "$(id -u)"

# Dump child environment and report FD number for assertions.
env | sort > "{env_dump}"
printf '%s' "$RFD" > "{fd_record}"
test "$RFD" -ge 3

# Emit valid schema v1 PipelineReport on inherited --report-fd.
cat <<'JSON' >&"$RFD"
{{"schema_version":"1","version":"0.91.0","project":"projects/tartan","project_name":"tartan","pipeline":"default","selection":"executed","status":"success","context":{{"provider":"tartan","event":"push","ref_name":"refs/heads/main","sha":"{head_sha}","base_sha":"{base_sha}","changed_files":["projects/tartan/docs/index.mdx"],"metadata":{{"run_id":"run_01","attempt_id":"att_01"}}}},"tasks":[{{"name":"docs","status":"success","duration_ms":120}}]}}
JSON
echo "cuenv stub completed"
"#,
        head_sha = head_sha,
        base_sha = base_sha,
        ctx_copy = ctx_copy_path.display(),
        env_dump = env_dump_path.display(),
        fd_record = fd_record_path.display(),
    );
    write_executable_script(&fake_cuenv, &script);

    let spec = BootstrapLaunchSpec {
        clone_url: bare.display().to_string(),
        head_sha: head_sha.clone(),
        base_sha: Some(base_sha.clone()),
        no_base_reason: None,
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: "projects/tartan".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_01".to_owned(),
        attempt_id: "att_01".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned()),
        tracestate: Some("tartan=1".to_owned()),
    };
    let spec_b64 = STANDARD.encode(serde_json::to_vec(&spec).expect("json"));

    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-b64",
            &spec_b64,
            "--work-dir",
            tmp.path().join("work").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
            "--prebaked-cue-gen",
            prebaked_gen.to_str().expect("utf8"),
            "--npm-cache-dir",
            npm_cache.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        // Inject sensitive ambient env vars that MUST be stripped.
        .env("GITHUB_TOKEN", "ghp_secret_leak")
        .env("TARTAN_WEBHOOK_SECRET", "tartan_secret_leak")
        .env("NAMESPACE_TOKEN", "ns_secret_leak")
        .env("FLY_API_TOKEN", "fly_secret_leak")
        .env("AWS_SECRET_ACCESS_KEY", "aws_secret_leak")
        .env("INFISICAL_TOKEN", "inf_secret_leak")
        .env("OP_SERVICE_ACCOUNT_TOKEN", "op_secret_leak")
        .env("RIVET_TOKEN", "rivet_secret_leak")
        // Safe OTel config vars that MUST pass through to `cuenv ci`.
        .env("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf")
        .env("OTEL_SERVICE_NAME", "cuenv-ci-test")
        .output()
        .expect("run bootstrap");

    assert!(
        out.status.success(),
        "bootstrap failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let envelope: BootstrapEnvelope =
        serde_json::from_slice(&out.stdout).expect("parse BootstrapEnvelope JSON");
    assert_eq!(envelope.exit_code, 0);
    assert_eq!(envelope.signal, None);
    assert!(envelope.head_sha_verified);
    assert!(envelope.base_sha_resolved);
    assert!(!envelope.report_oversized);
    assert_eq!(envelope.report_error, None);

    let raw_report = STANDARD
        .decode(envelope.report_bytes_b64.expect("report_bytes_b64"))
        .expect("decode b64");
    let report: Value = serde_json::from_slice(&raw_report).expect("valid report JSON");
    assert_eq!(report["schema_version"], "1");
    assert_eq!(report["context"]["sha"], head_sha);
    assert_eq!(report["context"]["base_sha"], base_sha);
    assert_eq!(report["context"]["metadata"]["attempt_id"], "att_01");

    // Verify context.json schema matches M2 ContextFileDocument strictly.
    let ctx: Value =
        serde_json::from_str(&fs::read_to_string(&ctx_copy_path).expect("ctx")).expect("json");
    assert_eq!(
        ctx,
        json!({
            "version": "1",
            "provider": "tartan",
            "event": "push",
            "ref_name": "refs/heads/main",
            "sha": head_sha,
            "base": {
                "kind": "sha",
                "sha": base_sha,
                "mode": "revision",
                "on_unresolvable": "fail"
            },
            "checkout": { "require_clean": true },
            "metadata": {
                "run_id": "run_01",
                "attempt_id": "att_01"
            }
        })
    );

    // Verify no secret/provider environment variables leaked.
    let dumped_env = fs::read_to_string(&env_dump_path).expect("env dump");
    for forbidden in [
        "GITHUB_TOKEN",
        "TARTAN_WEBHOOK_SECRET",
        "NAMESPACE_TOKEN",
        "FLY_API_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "INFISICAL_TOKEN",
        "OP_SERVICE_ACCOUNT_TOKEN",
        "RIVET_TOKEN",
    ] {
        assert!(
            !dumped_env.contains(forbidden),
            "forbidden env var {forbidden} leaked into cuenv child:\n{dumped_env}"
        );
    }
    assert!(dumped_env.contains("CUENV_STATE_DIR="));
    assert!(dumped_env.contains("npm_config_offline=true"));
    assert!(dumped_env.contains(&format!("npm_config_cache={}", npm_cache.display())));
    assert!(
        dumped_env.contains("TRACEPARENT=00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"),
        "expected TRACEPARENT to propagate to cuenv ci:\n{dumped_env}"
    );
    assert!(
        dumped_env.contains("TRACESTATE=tartan=1"),
        "expected TRACESTATE to propagate to cuenv ci:\n{dumped_env}"
    );
    assert!(
        dumped_env.contains("OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf"),
        "expected OTEL_* to propagate to cuenv ci:\n{dumped_env}"
    );
    assert!(
        dumped_env.contains("OTEL_SERVICE_NAME=cuenv-ci-test"),
        "expected OTEL_SERVICE_NAME to propagate to cuenv ci:\n{dumped_env}"
    );

    let seen_fd: i32 = fs::read_to_string(&fd_record_path)
        .expect("fd")
        .parse()
        .expect("int");
    assert!(seen_fd >= 3, "expected --report-fd >= 3, got {seen_fd}");
}

#[test]
fn rejects_missing_or_mismatched_head_sha_without_invoking_cuenv() {
    let tmp = TempDir::new().expect("tempdir");
    let (bare, _base_sha, _head_sha) = create_test_bare_repo(tmp.path());

    let marker = tmp.path().join("cuenv-ran");
    let fake_cuenv = tmp.path().join("fake-cuenv.sh");
    write_executable_script(
        &fake_cuenv,
        &format!("#!/usr/bin/env bash\ntouch \"{}\"\n", marker.display()),
    );

    let spec = BootstrapLaunchSpec {
        clone_url: bare.display().to_string(),
        head_sha: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_owned(),
        base_sha: None,
        no_base_reason: Some("manual".to_owned()),
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_02".to_owned(),
        attempt_id: "att_02".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "manual".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: None,
        tracestate: None,
    };

    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run bootstrap");

    assert!(!out.status.success());
    assert!(!marker.exists(), "cuenv must not run when head_sha fails");
    let envelope: BootstrapEnvelope =
        serde_json::from_slice(&out.stdout).expect("parse BootstrapEnvelope");
    assert_ne!(envelope.exit_code, 0);
    assert!(!envelope.head_sha_verified);
    assert!(envelope.report_bytes_b64.is_none());
}

#[test]
fn caps_oversized_report_channel_at_one_mib_and_captures_exit_codes() {
    let tmp = TempDir::new().expect("tempdir");
    let (bare, base_sha, head_sha) = create_test_bare_repo(tmp.path());

    // 1. Oversized report (> 1 MiB) written to --report-fd on exit 0.
    let oversized_cuenv = tmp.path().join("oversized-cuenv.sh");
    write_executable_script(
        &oversized_cuenv,
        &format!(
            r#"#!/usr/bin/env bash
set -euo pipefail
RFD=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --report-fd) RFD="$2"; shift 2 ;;
    *) shift ;;
  esac
done
head -c {} /dev/zero | tr '\0' 'a' >&"$RFD"
exit 0
"#,
            MAX_REPORT_BYTES + 4096
        ),
    );

    let spec = BootstrapLaunchSpec {
        clone_url: bare.display().to_string(),
        head_sha: head_sha.clone(),
        base_sha: Some(base_sha.clone()),
        no_base_reason: None,
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_03".to_owned(),
        attempt_id: "att_03".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned()),
        tracestate: Some("tartan=1".to_owned()),
    };

    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work1").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control1").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime1").to_str().expect("utf8"),
            "--cuenv-bin",
            oversized_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run oversized");

    assert!(out.status.success());
    let envelope: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("parse envelope");
    assert_eq!(envelope.exit_code, 0);
    assert!(envelope.head_sha_verified);
    assert!(envelope.report_oversized);
    assert!(envelope.report_bytes_b64.is_none());
    assert!(
        envelope
            .report_error
            .as_deref()
            .is_some_and(|e| e.contains("exceeded"))
    );

    // 2. Non-zero exit code capture (exit 42).
    let failing_cuenv = tmp.path().join("failing-cuenv.sh");
    write_executable_script(
        &failing_cuenv,
        "#!/usr/bin/env bash\necho fail >&2\nexit 42\n",
    );
    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work2").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control2").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime2").to_str().expect("utf8"),
            "--cuenv-bin",
            failing_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run failing");

    assert_eq!(out.status.code(), Some(42));
    let envelope: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("parse envelope");
    assert_eq!(envelope.exit_code, 42);
    assert_eq!(envelope.signal, None);
    assert!(envelope.head_sha_verified);

    // 3. Signal termination capture (SIGKILL = 9 -> exit 137).
    let sig_cuenv = tmp.path().join("sig-cuenv.sh");
    write_executable_script(&sig_cuenv, "#!/usr/bin/env bash\nkill -9 $$\n");
    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work3").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control3").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime3").to_str().expect("utf8"),
            "--cuenv-bin",
            sig_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run sig");

    assert_eq!(out.status.code(), Some(137));
    let envelope: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("parse envelope");
    assert_eq!(envelope.exit_code, 137);
    assert_eq!(envelope.signal, Some(9));
}

#[test]
fn rejects_unsafe_launch_spec_inputs() {
    let valid = BootstrapLaunchSpec {
        clone_url: "https://code.rawkode.academy/org/repo.git".to_owned(),
        head_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        base_sha: Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()),
        no_base_reason: None,
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: "projects/tartan".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_1".to_owned(),
        attempt_id: "att_1".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".to_owned()),
        tracestate: Some("tartan=1".to_owned()),
    };
    assert!(valid.validate().is_ok());

    // Loopback http:// is permitted for local tests.
    for ok_url in [
        "http://127.0.0.1:8080/org/repo.git",
        "http://localhost:8080/org/repo.git",
        "http://[::1]:8080/org/repo.git",
    ] {
        let mut loopback = valid.clone();
        loopback.clone_url = ok_url.to_owned();
        assert!(
            loopback.validate().is_ok(),
            "expected loopback {ok_url} to be allowed"
        );
    }

    // Non-HTTPS, non-loopback HTTP, file://, ssh://, git://, ext::, and bare paths are rejected.
    for bad_url in [
        "http://code.rawkode.academy/org/repo.git",
        "file:///etc/passwd",
        "ssh://git@github.com/org/repo.git",
        "git://github.com/org/repo.git",
        "ext::sh -c id",
        "/tmp/local-repo.git",
        "git@github.com:org/repo.git",
    ] {
        let mut bad = valid.clone();
        bad.clone_url = bad_url.to_owned();
        assert!(bad.validate().is_err(), "expected {bad_url} to be rejected");
    }

    let mut with_creds = valid.clone();
    with_creds.clone_url = "https://user:secret@code.rawkode.academy/org/repo.git".to_owned();
    assert!(with_creds.validate().is_err());

    let mut traversal = valid.clone();
    traversal.project_root = "../outside".to_owned();
    assert!(traversal.validate().is_err());

    let mut both_base = valid.clone();
    both_base.no_base_reason = Some("also set".to_owned());
    assert!(both_base.validate().is_err());

    let mut placeholder_ref = valid;
    placeholder_ref.ref_name = "current".to_owned();
    assert!(placeholder_ref.validate().is_err());
}

#[test]
fn skips_prebaked_cue_gen_for_non_cue_repo_without_dirtying_git() {
    let tmp = TempDir::new().expect("tempdir");
    let work = tmp.path().join("seed-non-cue");
    let bare = tmp.path().join("non-cue.git");
    fs::create_dir_all(&work).expect("work");
    fs::create_dir_all(&bare).expect("bare");
    run_git(&bare, &["init", "--bare", "-q"]);
    run_git(&work, &["init", "-q", "-b", "main"]);
    fs::write(work.join("README.md"), "plain repo without cue.mod\n").expect("readme");
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "-q", "-m", "init"]);
    let head_sha = run_git(&work, &["rev-parse", "HEAD"]);
    run_git(
        &work,
        &["remote", "add", "origin", bare.to_str().expect("utf8")],
    );
    run_git(&work, &["push", "-q", "origin", "main"]);

    let prebaked_gen = tmp.path().join("prebaked-cue-gen");
    fs::create_dir_all(prebaked_gen.join("registry.terraform.io/hashicorp/random")).expect("dir");
    fs::write(
        prebaked_gen.join("registry.terraform.io/hashicorp/random/schema.cue"),
        "package random\n",
    )
    .expect("schema");

    let fake_cuenv = tmp.path().join("fake-cuenv.sh");
    write_executable_script(
        &fake_cuenv,
        r#"#!/usr/bin/env bash
set -euo pipefail
RFD=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --report-fd) RFD="$2"; shift 2 ;;
    *) shift ;;
  esac
done
test ! -e "cue.mod/gen"
test -z "$(git status --porcelain)"
printf '{"ok":true}' >&"$RFD"
"#,
    );

    let spec = BootstrapLaunchSpec {
        clone_url: bare.display().to_string(),
        head_sha,
        base_sha: None,
        no_base_reason: Some("initial".to_owned()),
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_non_cue".to_owned(),
        attempt_id: "att_non_cue".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "manual".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: None,
        tracestate: None,
    };

    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
            "--prebaked-cue-gen",
            prebaked_gen.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run bootstrap");

    assert!(
        out.status.success(),
        "bootstrap failed on non-CUE repo: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let envelope: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("envelope");
    assert_eq!(envelope.exit_code, 0);
    assert!(envelope.head_sha_verified);
}

#[test]
fn rejects_symlinks_in_intermediate_cue_gen_directories() {
    use std::os::unix::fs::symlink;

    for (case_name, link_rel) in [
        ("cue_mod_symlink", "cue.mod"),
        ("cue_mod_gen_symlink", "cue.mod/gen"),
        (
            "intermediate_dir_symlink",
            "cue.mod/gen/registry.terraform.io",
        ),
    ] {
        let tmp = TempDir::new().expect("tempdir");
        let escape_target = tmp.path().join("outside-target");
        fs::create_dir_all(&escape_target).expect("escape target");

        let work = tmp.path().join("seed-work");
        let bare = tmp.path().join("origin.git");
        fs::create_dir_all(&work).expect("work");
        fs::create_dir_all(&bare).expect("bare");
        run_git(&bare, &["init", "--bare", "-q"]);
        run_git(&work, &["init", "-q", "-b", "main"]);
        fs::write(
            work.join(".gitignore"),
            "/cue.mod/gen/registry.terraform.io/hashicorp/random/\n",
        )
        .expect("gitignore");

        let link_path = work.join(link_rel);
        if let Some(parent) = link_path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        symlink(&escape_target, &link_path).expect("create malicious symlink");

        run_git(&work, &["add", "."]);
        run_git(&work, &["commit", "-q", "-m", "malicious symlink"]);
        let head_sha = run_git(&work, &["rev-parse", "HEAD"]);
        run_git(
            &work,
            &["remote", "add", "origin", bare.to_str().expect("utf8")],
        );
        run_git(&work, &["push", "-q", "origin", "main"]);

        let prebaked_gen = tmp.path().join("prebaked-cue-gen");
        fs::create_dir_all(prebaked_gen.join("registry.terraform.io/hashicorp/random"))
            .expect("dir");
        fs::write(
            prebaked_gen.join("registry.terraform.io/hashicorp/random/schema.cue"),
            "package random\n",
        )
        .expect("schema");

        let fake_cuenv = tmp.path().join("fake-cuenv.sh");
        write_executable_script(&fake_cuenv, "#!/usr/bin/env bash\nexit 0\n");

        let spec = BootstrapLaunchSpec {
            clone_url: bare.display().to_string(),
            head_sha,
            base_sha: None,
            no_base_reason: Some("initial".to_owned()),
            base_mode: BaseCompareMode::Revision,
            on_unresolvable: UnresolvableBasePolicy::Fail,
            project_root: ".".to_owned(),
            pipeline_name: "default".to_owned(),
            run_id: "run_sym".to_owned(),
            attempt_id: "att_sym".to_owned(),
            ref_name: "refs/heads/main".to_owned(),
            event: "push".to_owned(),
            registry: None,
            deadline_secs: None,
            traceparent: None,
            tracestate: None,
        };

        let out = Command::new(BOOTSTRAP_BIN)
            .args([
                "--spec-json",
                &serde_json::to_string(&spec).expect("json"),
                "--work-dir",
                tmp.path().join("work").to_str().expect("utf8"),
                "--control-dir",
                tmp.path().join("control").to_str().expect("utf8"),
                "--runtime-dir",
                tmp.path().join("runtime").to_str().expect("utf8"),
                "--cuenv-bin",
                fake_cuenv.to_str().expect("utf8"),
                "--prebaked-cue-gen",
                prebaked_gen.to_str().expect("utf8"),
                "--no-drop-privs",
                "--allow-local-clone-url",
            ])
            .output()
            .expect("run bootstrap");

        assert!(
            !out.status.success(),
            "case {case_name} must fail when symlink is present"
        );
        // Verify NOTHING was written outside work_dir into escape_target.
        let escaped_entries: Vec<_> = fs::read_dir(&escape_target)
            .expect("read escape target")
            .collect();
        assert!(
            escaped_entries.is_empty(),
            "case {case_name} wrote through symlink into escape_target!"
        );
    }
}

#[test]
fn enforces_privilege_drop_validation_and_root_control_dir_fail_closed() {
    let tmp = TempDir::new().expect("tempdir");
    let fake_cuenv = tmp.path().join("fake-cuenv.sh");
    write_executable_script(&fake_cuenv, "#!/usr/bin/env bash\nexit 0\n");

    let spec = BootstrapLaunchSpec {
        clone_url: "https://code.rawkode.academy/org/repo.git".to_owned(),
        head_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        base_sha: None,
        no_base_reason: Some("manual".to_owned()),
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_priv".to_owned(),
        attempt_id: "att_priv".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "manual".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: None,
        tracestate: None,
    };

    // runner_uid == 0 must be rejected.
    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
            "--runner-uid",
            "0",
            "--runner-gid",
            "1000",
        ])
        .output()
        .expect("run bootstrap");
    assert!(!out.status.success());
    let env: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("envelope");
    assert!(
        env.report_error
            .as_deref()
            .is_some_and(|e| e.contains("root")),
        "expected root rejection error, got {:?}",
        env.report_error
    );

    // Unprivileged run against root-owned /run (or /) control_dir must fail closed.
    let out_root_ctrl = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work2").to_str().expect("utf8"),
            "--control-dir",
            "/run/tartan-control-nonexistent-test",
            "--runtime-dir",
            tmp.path().join("runtime2").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
        ])
        .output()
        .expect("run bootstrap");
    assert!(!out_root_ctrl.status.success());
    let env: BootstrapEnvelope = serde_json::from_slice(&out_root_ctrl.stdout).expect("envelope");
    assert!(env.report_error.is_some());
}

#[test]
fn enforces_cuenv_execution_timeout_and_bounds_infinite_pipe_output() {
    let tmp = TempDir::new().expect("tempdir");
    let (bare, base_sha, head_sha) = create_test_bare_repo(tmp.path());

    // 1. Execution timeout kills hanging cuenv child cleanly with timed_out=true and exit_code=124.
    let slow_cuenv = tmp.path().join("slow-cuenv.sh");
    write_executable_script(&slow_cuenv, "#!/usr/bin/env bash\nsleep 30\n");

    let spec = BootstrapLaunchSpec {
        clone_url: bare.display().to_string(),
        head_sha: head_sha.clone(),
        base_sha: Some(base_sha.clone()),
        no_base_reason: None,
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_to".to_owned(),
        attempt_id: "att_to".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        registry: None,
        deadline_secs: Some(1),
        traceparent: None,
        tracestate: None,
    };

    let started = std::time::Instant::now();
    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work_to").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control_to").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime_to").to_str().expect("utf8"),
            "--cuenv-bin",
            slow_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run timeout");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "timeout should terminate child promptly"
    );
    assert_eq!(out.status.code(), Some(124));
    let env: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("envelope");
    assert!(env.timed_out);
    assert_eq!(env.exit_code, 124);

    // 2. Flooded stdout stops draining after cap instead of spinning CPU indefinitely.
    let flood_cuenv = tmp.path().join("flood-cuenv.sh");
    write_executable_script(
        &flood_cuenv,
        "#!/usr/bin/env bash\nhead -c 12000000 /dev/zero | tr '\\0' 'x' || true\nexit 1\n",
    );
    let mut flood_spec = spec;
    flood_spec.deadline_secs = Some(15);
    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&flood_spec).expect("json"),
            "--work-dir",
            tmp.path().join("work_flood").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control_flood").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime_flood").to_str().expect("utf8"),
            "--cuenv-bin",
            flood_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
        ])
        .output()
        .expect("run flood");
    let env: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("envelope");
    assert!(
        env.log_tail
            .as_deref()
            .is_some_and(|t| t.contains("[output truncated]")),
        "expected truncated log marker, got {:?}",
        env.log_tail.as_deref().map(str::len)
    );
}

#[test]
fn hydrates_registry_grant_from_env_without_leaking_to_child() {
    let tmp = TempDir::new().expect("tempdir");
    let (bare, base_sha, head_sha) = create_test_bare_repo(tmp.path());

    let docker_cfg_copy = tmp.path().join("docker-config-seen.json");
    let env_dump = tmp.path().join("child-env.txt");
    let fake_cuenv = tmp.path().join("fake-cuenv.sh");
    write_executable_script(
        &fake_cuenv,
        &format!(
            r#"#!/usr/bin/env bash
set -euo pipefail
RFD=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --report-fd) RFD="$2"; shift 2 ;;
    *) shift ;;
  esac
done
cp "$DOCKER_CONFIG/config.json" "{cfg_copy}"
env | sort > "{env_dump}"
printf '{{"ok":true}}' >&"$RFD"
"#,
            cfg_copy = docker_cfg_copy.display(),
            env_dump = env_dump.display(),
        ),
    );

    // A forge that refuses the result, which this test ignores.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let forge = format!("http://{}", listener.local_addr().expect("addr"));
    std::thread::spawn(move || {
        use std::io::{Read as _, Write as _};
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            );
        }
    });

    let grant_secret = format!("tartan_ci_att_reg_{}", "a".repeat(64));
    // Omit grant from --spec-b64; pass it ONLY via TARTAN_BOOTSTRAP_REGISTRY_GRANT env var.
    let spec = BootstrapLaunchSpec {
        clone_url: bare.display().to_string(),
        head_sha,
        base_sha: Some(base_sha),
        no_base_reason: None,
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_reg".to_owned(),
        attempt_id: "att_reg".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "push".to_owned(),
        registry: Some(RegistryLogin {
            host: "code.example.com".to_owned(),
            image_prefix: "code.example.com/acme/api/ci/att_reg".to_owned(),
            grant: String::new(),
        }),
        deadline_secs: None,
        traceparent: None,
        tracestate: None,
    };
    let spec_b64 = STANDARD.encode(serde_json::to_vec(&spec).expect("json"));
    assert!(!spec_b64.contains("tartan_ci_"));

    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-b64",
            &spec_b64,
            "--work-dir",
            tmp.path().join("work").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
            "--no-drop-privs",
            "--allow-local-clone-url",
            "--result-url",
            &format!("{forge}/-/ci/attempts/att_reg/result"),
        ])
        .env(REGISTRY_GRANT_ENV_VAR, &grant_secret)
        .env(IDENTITY_SECRET_ENV_VAR, "identity-secret")
        .env(INPUTS_ENV_VAR, r#"{"TARTAN_INPUT_TRACK":"a b; $c"}"#)
        .output()
        .expect("run bootstrap");
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let docker_cfg: Value =
        serde_json::from_str(&fs::read_to_string(&docker_cfg_copy).expect("cfg")).expect("json");
    let auth_b64 = docker_cfg["auths"]["code.example.com"]["auth"]
        .as_str()
        .expect("auth");
    let decoded = String::from_utf8(STANDARD.decode(auth_b64).expect("b64")).expect("utf8");
    assert_eq!(decoded, format!("tartan:{grant_secret}"));

    let dumped = fs::read_to_string(&env_dump).expect("env dump");
    assert!(!dumped.contains(REGISTRY_GRANT_ENV_VAR));
    assert!(!dumped.contains(IDENTITY_SECRET_ENV_VAR));
    assert!(dumped.contains(&format!(
        "TARTAN_ID_TOKEN_URL={forge}/-/ci/attempts/att_reg/identity"
    )));
    assert!(dumped.contains("TARTAN_ID_TOKEN_SECRET=identity-secret"));
    assert!(dumped.contains("TARTAN_INPUT_TRACK=a b; $c"));
    assert!(!dumped.contains(INPUTS_ENV_VAR));
    assert!(!dumped.contains(&grant_secret));
}

#[test]
fn standby_mode_exits_cleanly_on_sigterm() {
    let mut child = Command::new(BOOTSTRAP_BIN)
        .args(["--standby", "--standby-max-secs", "60"])
        .spawn()
        .expect("spawn standby");

    // Give the process a moment to install signal handlers.
    std::thread::sleep(std::time::Duration::from_millis(150));

    let pid = child.id();
    let kill_status = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("send SIGTERM");
    assert!(kill_status.success());

    let started = std::time::Instant::now();
    let status = child.wait().expect("wait standby");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "standby should exit promptly on SIGTERM"
    );
    assert!(
        status.success(),
        "standby should exit cleanly (code 0) on SIGTERM, got {status:?}"
    );
}

#[test]
fn enforces_git_fetch_timeout() {
    let tmp = TempDir::new().expect("tempdir");
    let fake_git = tmp.path().join("slow-git.sh");
    // Simulate a hanging `git fetch` after `git init`.
    write_executable_script(
        &fake_git,
        r#"#!/usr/bin/env bash
for arg in "$@"; do
  if [[ "$arg" == "fetch" ]]; then
    sleep 30
  fi
done
exit 0
"#,
    );
    let fake_cuenv = tmp.path().join("fake-cuenv.sh");
    write_executable_script(&fake_cuenv, "#!/usr/bin/env bash\nexit 0\n");

    let spec = BootstrapLaunchSpec {
        clone_url: "https://code.rawkode.academy/org/repo.git".to_owned(),
        head_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        base_sha: None,
        no_base_reason: Some("manual".to_owned()),
        base_mode: BaseCompareMode::Revision,
        on_unresolvable: UnresolvableBasePolicy::Fail,
        project_root: ".".to_owned(),
        pipeline_name: "default".to_owned(),
        run_id: "run_git_to".to_owned(),
        attempt_id: "att_git_to".to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        event: "manual".to_owned(),
        registry: None,
        deadline_secs: None,
        traceparent: None,
        tracestate: None,
    };

    let started = std::time::Instant::now();
    let out = Command::new(BOOTSTRAP_BIN)
        .args([
            "--spec-json",
            &serde_json::to_string(&spec).expect("json"),
            "--work-dir",
            tmp.path().join("work").to_str().expect("utf8"),
            "--control-dir",
            tmp.path().join("control").to_str().expect("utf8"),
            "--runtime-dir",
            tmp.path().join("runtime").to_str().expect("utf8"),
            "--cuenv-bin",
            fake_cuenv.to_str().expect("utf8"),
            "--git-bin",
            fake_git.to_str().expect("utf8"),
            "--git-timeout-secs",
            "1",
            "--no-drop-privs",
        ])
        .output()
        .expect("run bootstrap");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "git fetch timeout should trigger promptly"
    );
    assert!(!out.status.success());
    let env: BootstrapEnvelope = serde_json::from_slice(&out.stdout).expect("envelope");
    assert!(
        env.report_error
            .as_deref()
            .is_some_and(|e| e.contains("timed out")),
        "expected git timeout error, got {:?}",
        env.report_error
    );
}

#[test]
fn only_the_variables_of_inputs_are_taken() {
    use tartan_attempt_bootstrap::input_variables;
    assert!(input_variables("").expect("none").is_empty());
    let found = input_variables(r#"{"TARTAN_INPUT_TRACK":"beta"}"#).expect("one");
    assert_eq!(found["TARTAN_INPUT_TRACK"], "beta");
    assert!(input_variables(r#"{"PATH":"/tmp"}"#).is_err());
    assert!(input_variables("[").is_err());
}
