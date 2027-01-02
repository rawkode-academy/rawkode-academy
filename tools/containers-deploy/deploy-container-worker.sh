#!/usr/bin/env bash
# Builds and pushes a single-arch linux/amd64 Cloudflare Container image with
# rootless BuildKit, rewrites a temporary JSON Wrangler config in the config
# directory to pin containers[].image to registry@sha256:digest (removing
# image_build_context and keeping exact container app names), and deploys via
# Wrangler without requiring a Docker daemon.
set -euo pipefail
umask 077

usage() {
	cat >&2 <<'EOF'
Usage: deploy-container-worker.sh --project-dir DIR --repo NAME [options]

Options:
  --project-dir DIR      Project directory containing Wrangler config (required)
  --repo NAME            Repository name under registry/<account_id>/ (required)
  --config RELPATH       Wrangler config path relative to --project-dir (default: wrangler.jsonc)
  --context RELPATH      BuildKit context path relative to --project-dir (default: .)
  --dockerfile RELPATH   BuildKit Dockerfile dir relative to --project-dir (default: .)
  --secrets-file RELPATH Optional --secrets-file argument passed to wrangler deploy
  --tag TAG              Image tag (default: git short-12 HEAD)
  --registry HOST        Registry hostname (default: registry.cloudflare.com)
EOF
}

project_dir=""
config_rel="wrangler.jsonc"
context_rel="."
dockerfile_rel="."
repo=""
secrets_file=""
tag=""
registry="registry.cloudflare.com"

while [ "$#" -gt 0 ]; do
	case "$1" in
		--project-dir)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			project_dir="$2"
			shift 2
			;;
		--config)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			config_rel="$2"
			shift 2
			;;
		--context)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			context_rel="$2"
			shift 2
			;;
		--dockerfile)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			dockerfile_rel="$2"
			shift 2
			;;
		--repo)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			repo="$2"
			shift 2
			;;
		--secrets-file)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			secrets_file="$2"
			shift 2
			;;
		--tag)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			tag="$2"
			shift 2
			;;
		--registry)
			[ "$#" -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }
			registry="$2"
			shift 2
			;;
		-h|--help)
			usage
			exit 0
			;;
		*)
			echo "unknown argument: $1" >&2
			usage
			exit 2
			;;
	esac
done

[ -n "$project_dir" ] || { echo "--project-dir is required" >&2; usage; exit 2; }
[ -n "$repo" ] || { echo "--repo is required" >&2; usage; exit 2; }
[[ "$repo" =~ ^[a-z0-9][a-z0-9._/-]*$ ]] || { echo "invalid --repo name" >&2; exit 2; }
[[ "$registry" =~ ^[a-z0-9][a-z0-9.-]*(:[0-9]+)?$ ]] || { echo "invalid --registry host" >&2; exit 2; }

: "${CLOUDFLARE_ACCOUNT_ID:?CLOUDFLARE_ACCOUNT_ID is required}"
: "${CLOUDFLARE_API_TOKEN:?CLOUDFLARE_API_TOKEN is required}"
[[ "$CLOUDFLARE_ACCOUNT_ID" =~ ^[a-f0-9]{32}$ ]] || { echo "invalid CLOUDFLARE_ACCOUNT_ID" >&2; exit 2; }

project_dir="$(cd "$project_dir" && pwd)"
config_abs="${project_dir}/${config_rel}"
context_abs="$(cd "${project_dir}/${context_rel}" && pwd)"
dockerfile_abs="$(cd "${project_dir}/${dockerfile_rel}" && pwd)"

[ -f "$config_abs" ] || { echo "wrangler config not found: $config_abs" >&2; exit 1; }
[ -f "${dockerfile_abs}/Dockerfile" ] || { echo "Dockerfile not found in: $dockerfile_abs" >&2; exit 1; }
if [ -n "$secrets_file" ] && [ ! -f "${project_dir}/${secrets_file}" ]; then
	echo "secrets file not found: ${project_dir}/${secrets_file}" >&2
	exit 1
fi

if [ -z "$tag" ]; then
	tag="$(git -C "$project_dir" rev-parse --short=12 HEAD)"
fi
[[ "$tag" =~ ^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$ ]] || { echo "invalid --tag value" >&2; exit 2; }

bun_bin="${BUN_BIN:-bun}"
buildctl_bin="${BUILDCTL_BIN:-buildctl-daemonless.sh}"

run_wrangler() {
	if [ -n "${WRANGLER_BIN:-}" ]; then
		exec "$WRANGLER_BIN" "$@"
	else
		exec npx --no-install wrangler "$@"
	fi
}

work="$(mktemp -d)"
chmod 700 "$work"
tmp_cfg=""
child_pid=""
cleanup() {
	if [ -n "${tmp_cfg:-}" ]; then
		rm -f -- "$tmp_cfg"
		tmp_cfg=""
	fi
	if [ -n "${work:-}" ]; then
		rm -rf -- "$work"
		work=""
	fi
}
on_signal() {
	local sig="$1"
	if [ -n "${child_pid:-}" ]; then
		kill -s TERM "$child_pid" 2>/dev/null || true
		wait "$child_pid" 2>/dev/null || true
		child_pid=""
	fi
	cleanup
	trap - EXIT "$sig"
	kill -s "$sig" "$$"
	case "$sig" in
		INT) exit 130 ;;
		TERM) exit 143 ;;
		*) exit 1 ;;
	esac
}
trap cleanup EXIT
trap 'on_signal INT' INT
trap 'on_signal TERM' TERM

run_interruptible() {
	"$@" &
	child_pid=$!
	local status=0
	wait "$child_pid" || status=$?
	child_pid=""
	return "$status"
}

creds_file="$work/creds.json"
docker_dir="$work/docker"
mkdir -m 700 "$docker_dir"

# Mint short-lived registry credentials without invoking Docker or printing output.
cd "$project_dir"
if ! run_interruptible run_wrangler containers registries credentials "$registry" \
	--push --pull --expiration-minutes 15 --json >"$creds_file" 2>"$work/creds.err"; then
	echo "failed to obtain Cloudflare container registry credentials for ${registry}" >&2
	exit 1
fi
rm -f -- "$work/creds.err"

CREDS_FILE="$creds_file" DOCKER_CONFIG_FILE="$docker_dir/config.json" REGISTRY_HOST="$registry" \
	"$bun_bin" -e '
		import { readFileSync, writeFileSync } from "node:fs";
		const credsFile = process.env.CREDS_FILE!;
		const outFile = process.env.DOCKER_CONFIG_FILE!;
		const registry = process.env.REGISTRY_HOST!;
		let parsed: unknown;
		try {
			parsed = JSON.parse(readFileSync(credsFile, "utf8"));
		} catch {
			console.error("registry credentials response is not valid JSON");
			process.exit(1);
		}
		if (!parsed || typeof parsed !== "object") {
			console.error("registry credentials response must be an object");
			process.exit(1);
		}
		const record = parsed as Record<string, unknown>;
		const password = record.password;
		if (typeof password !== "string" || password.length === 0) {
			console.error("registry credentials response missing non-empty password");
			process.exit(1);
		}
		const username = typeof record.username === "string" && record.username.length > 0 ? record.username : "v1";
		const auth = Buffer.from(`${username}:${password}`, "utf8").toString("base64");
		writeFileSync(outFile, JSON.stringify({ auths: { [registry]: { auth } } }) + "\n", { mode: 0o600 });
	'
chmod 600 "$docker_dir/config.json"
rm -f -- "$creds_file"

image_repo="${registry}/${CLOUDFLARE_ACCOUNT_ID}/${repo}"
meta_file="$work/meta.json"

# Run rootless BuildKit and push a single-arch manifest without attestations.
export DOCKER_CONFIG="$docker_dir"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$work/run}"
mkdir -p -m 700 "$XDG_RUNTIME_DIR"
export BUILDKITD_FLAGS="${BUILDKITD_FLAGS:---oci-worker-no-process-sandbox}"
export USER="${USER:-$(id -un)}"

run_interruptible "$buildctl_bin" build --progress plain --frontend dockerfile.v0 \
	--local "context=${context_abs}" \
	--local "dockerfile=${dockerfile_abs}" \
	--opt platform=linux/amd64 \
	--metadata-file "$meta_file" \
	--output "type=image,name=${image_repo}:${tag},push=true,oci-mediatypes=false"

rm -f -- "$docker_dir/config.json"
unset DOCKER_CONFIG

# Fail closed unless BuildKit emitted a valid immutable image digest.
digest="$(META_FILE="$meta_file" "$bun_bin" -e '
	import { existsSync, readFileSync } from "node:fs";
	const metaFile = process.env.META_FILE!;
	if (!existsSync(metaFile)) {
		console.error("BuildKit metadata file missing");
		process.exit(1);
	}
	let meta: unknown;
	try {
		meta = JSON.parse(readFileSync(metaFile, "utf8"));
	} catch {
		console.error("BuildKit metadata file is not valid JSON");
		process.exit(1);
	}
	const digest = meta && typeof meta === "object" ? (meta as Record<string, unknown>)["containerimage.digest"] : undefined;
	if (typeof digest !== "string" || !/^sha256:[0-9a-f]{64}$/.test(digest)) {
		console.error("BuildKit metadata missing valid containerimage.digest");
		process.exit(1);
	}
	console.log(digest);
')"

# Place the rewritten config beside wrangler.jsonc so relative `main` resolves identically.
config_dir="$(dirname "$config_abs")"
tmp_cfg="$(mktemp "${config_dir}/.wrangler-tartan-deploy.XXXXXX.json")"

CONFIG_ABS="$config_abs" TMP_CFG="$tmp_cfg" IMAGE_REF="${image_repo}@${digest}" \
	"$bun_bin" -e '
		import { readFileSync, writeFileSync } from "node:fs";
		const configAbs = process.env.CONFIG_ABS!;
		const tmpCfg = process.env.TMP_CFG!;
		const imageRef = process.env.IMAGE_REF!;
		const parsed = Bun.JSONC.parse(readFileSync(configAbs, "utf8"));
		if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
			console.error("wrangler config must parse to an object");
			process.exit(1);
		}
		const cfg = parsed as Record<string, unknown>;
		if (typeof cfg.name !== "string" || cfg.name.length === 0) {
			console.error("wrangler config missing top-level name");
			process.exit(1);
		}
		if (!Array.isArray(cfg.containers) || cfg.containers.length === 0) {
			console.error("wrangler config missing non-empty containers array");
			process.exit(1);
		}
		for (const item of cfg.containers) {
			if (!item || typeof item !== "object" || Array.isArray(item)) {
				console.error("container entry must be an object");
				process.exit(1);
			}
			const container = item as Record<string, unknown>;
			if (typeof container.name !== "string" || container.name.length === 0) {
				if (typeof container.class_name !== "string" || container.class_name.length === 0) {
					console.error("container entry missing name and class_name");
					process.exit(1);
				}
				container.name = `${cfg.name}-${container.class_name}`.toLowerCase().replace(/ /g, "-");
			}
			container.image = imageRef;
			delete container.image_build_context;
			if (container.configuration && typeof container.configuration === "object" && !Array.isArray(container.configuration)) {
				const nested = container.configuration as Record<string, unknown>;
				if ("image" in nested) {
					nested.image = imageRef;
				}
			}
		}
		writeFileSync(tmpCfg, JSON.stringify(cfg, null, 2) + "\n", { mode: 0o600 });
	'

deploy_args=(deploy -c "$tmp_cfg")
if [ -n "$secrets_file" ]; then
	deploy_args+=(--secrets-file "$secrets_file")
fi

run_interruptible run_wrangler "${deploy_args[@]}"
