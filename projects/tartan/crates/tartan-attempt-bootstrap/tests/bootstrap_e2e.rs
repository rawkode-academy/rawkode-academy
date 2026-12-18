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
    BaseCompareMode, BootstrapEnvelope, BootstrapLaunchSpec, MAX_REPORT_BYTES,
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
    };
    assert!(valid.validate().is_ok());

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
