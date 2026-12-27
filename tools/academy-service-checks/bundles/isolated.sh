# Sourced by the cuenv check before installation, tests or bundling.
for key in CUENV_ENVIRONMENT CLOUDFLARE_API_TOKEN CLOUDFLARE_API_KEY CF_API_TOKEN CF_API_KEY OP_SERVICE_ACCOUNT_TOKEN INFISICAL_AUTH_JWT INFISICAL_TOKEN BASIN_CATALOG_TOKEN BASIN_SQL_TOKEN AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN GITHUB_TOKEN GH_TOKEN NODE_AUTH_TOKEN NPM_TOKEN; do
	if [[ -n ${!key:-} ]]; then
		echo 'Worker checks require an unprivileged environment' >&2
		exit 1
	fi
done

shopt -s nullglob
for project in . "$@"; do
	root=${project%:*}
	for file in "$root"/{.env,.env.*,.dev.vars,.dev.vars.*}; do
		if [[ -e $file || -L $file ]]; then
			echo 'Worker checks refuse local configuration files' >&2
			exit 1
		fi
	done
done

work=$(mktemp -d)
cleanup_bundle_home() {
	# On a cold runner CUE extracts modules into read-only directories.
	# Unlinking needs writable parents. Never follow links to shared caches
	# or change the mode of a file that may be hard-linked elsewhere.
	find -P "$work" -xdev -type d ! -perm -u+w -exec chmod u+w -- {} +
	rm -rf -- "$work"
}
trap cleanup_bundle_home EXIT
mkdir -m 700 "$work/home" "$work/config"
# Codegen and the frozen install may use the runner's public dependency
# caches. Keep user config, OAuth files and CLI state out of the new home.
if [[ -n ${HOME:-} ]]; then
	cue_cache=${XDG_CACHE_HOME:-$HOME/.cache}/cue
	if [[ -z ${CUE_CACHE_DIR:-} && -d $cue_cache/mod ]]; then
		export CUE_CACHE_DIR="$cue_cache"
	fi
	if [[ -z ${BUN_INSTALL_CACHE_DIR:-} && -d $HOME/.bun/install/cache ]]; then
		export BUN_INSTALL_CACHE_DIR="$HOME/.bun/install/cache"
	fi
fi
export HOME="$work/home" XDG_CONFIG_HOME="$work/config"
export WRANGLER_LOG_PATH="$work/wrangler.log" WRANGLER_SEND_METRICS=false
export WRANGLER_LOAD_DOT_ENV=false CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV=false
export CLOUDFLARE_CF_FETCH_ENABLED=false
