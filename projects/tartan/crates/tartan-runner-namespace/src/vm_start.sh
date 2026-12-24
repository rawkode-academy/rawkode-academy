# Starts a Tartan CI attempt directly on a Namespace VM (`ci.backend.namespace.runner: "vm"`),
# with no container. The forge runs it through `CommandService/RunCommandSync` on the VM itself:
#
#   sh -c "$(cat vm_start.sh)" tartan-vm-start <runner image> <standby secs> <bootstrap args...>
#
# The runner image is a package here, never a container: its payload (tartan-attempt-bootstrap,
# cuenv, BuildKit, the Nix store, read-only caches) is copied onto the VM once, and the attempt
# then runs on the VM through the same tartan-attempt-bootstrap as in a container.
set -eu
# Files written here are read by the unprivileged runner (/etc/subuid by rootlesskit).
umask 022

image="$1"
standby_secs="$2"
shift 2

say() { printf 'tartan-vm: %s\n' "$*" >&2; }

# What the VM offers, printed when preparing it fails so the run's error says why.
probe() {
	{
		uname -srm
		sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null || true
		id
		for tool in docker ctr git bash getent useradd adduser systemd-run setsid newuidmap; do
			printf '%s=%s ' "$tool" "$(command -v "$tool" || echo -)"
		done
		echo
		ldd --version 2>&1 | head -n 1 || true
	} 2>&1 | sed 's/^/tartan-vm: /' >&2
}

fail() {
	say "$*"
	probe
	exit 3
}

bootstrap=/usr/local/bin/tartan-attempt-bootstrap
prepared=/var/lib/tartan-runner/prepared

[ -e "$prepared" ] || [ "$(id -u)" = 0 ] || fail "preparing the VM needs root, not uid $(id -u)"

# The forge starts again when Namespace drops the connection, and the first start may still be
# preparing the VM: wait for it. The lock goes when its holder ends, however that happens.
mkdir -p "$(dirname "$prepared")"
exec 9>"$prepared.lock"
if command -v flock >/dev/null 2>&1; then
	flock 9
fi

if [ ! -e "$prepared" ]; then
	command -v docker >/dev/null 2>&1 || fail "no docker on the VM to unpack $image"
	docker pull -q "$image" >/dev/null || fail "could not pull $image"
	unpack=$(docker create "$image") || fail "could not unpack $image"
	for dir in /usr/local/bin /nix /opt/tartan-cache /opt/tartan-uidmap /etc/nix; do
		mkdir -p "$dir"
		docker cp "$unpack:$dir/." "$dir/" || fail "could not copy $dir out of $image"
	done
	docker rm "$unpack" >/dev/null 2>&1 || true

	# The build runs as UID 1000, as in the container. It needs a name (`id -un`), and
	# rootless BuildKit needs subordinate IDs for it.
	# Read /etc/passwd directly: a minimal VM (BusyBox) has no getent.
	uid_name() { awk -F: '$3 == 1000 { print $1; exit }' /etc/passwd; }
	if [ -z "$(uid_name)" ]; then
		if command -v useradd >/dev/null 2>&1; then
			useradd --uid 1000 --user-group --home-dir /workspace/runtime/home --no-create-home \
				--shell /bin/sh runner || fail "could not add the runner user"
		else
			echo 'runner:x:1000:1000:Tartan CI:/workspace/runtime/home:/bin/sh' >>/etc/passwd
			echo 'runner:x:1000:' >>/etc/group
		fi
	fi
	runner=$(uid_name)
	[ -n "$runner" ] || fail "UID 1000 has no name in /etc/passwd after adding the runner"
	for file in /etc/subuid /etc/subgid; do
		touch "$file"
		if ! grep -q "^$runner:" "$file"; then
			# Start on a line of its own even when the file lacks a final newline.
			[ ! -s "$file" ] || [ -z "$(tail -c 1 "$file")" ] || echo >>"$file"
			echo "$runner:100000:65536" >>"$file"
		fi
		chmod 0644 "$file"
	done

	# Rootless BuildKit maps the runner's range with setuid newuidmap/newgidmap. The image ships
	# copies with their own glibc for VMs without them; keep them root-owned and setuid.
	chown -R root:root /opt/tartan-uidmap
	chmod 4755 /opt/tartan-uidmap/bin/newuidmap /opt/tartan-uidmap/bin/newgidmap
	for tool in newuidmap newgidmap; do
		command -v "$tool" >/dev/null 2>&1 || ln -sf "/opt/tartan-uidmap/bin/$tool" "/usr/local/bin/$tool"
	done

	# The checkout needs git; take the one in the pre-baked Nix store when the VM has none.
	if ! command -v git >/dev/null 2>&1; then
		git_bin=$(ls -d /nix/store/*-git-[0-9]*/bin/git 2>/dev/null | head -n 1)
		[ -n "$git_bin" ] || fail "no git on the VM or in the runner's Nix store"
		ln -sf "$git_bin" /usr/local/bin/git
	fi

	chown -R 1000:1000 /nix
	mkdir -p /workspace /run/tartan-control
	chmod 0755 /workspace /run/tartan-control
	touch "$prepared"
fi
# Nothing that outlives this script may keep the lock.
exec 9>&-

[ -x "$bootstrap" ] || fail "$bootstrap is missing after preparing the VM"

# The environment the runner image declares (its ENV), which the bootstrap hands on to cuenv:
# the pre-baked Nix profile first on PATH, and the system CA bundle for Nix and TLS clients.
export PATH="/nix/var/nix/profiles/default/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
export NIX_SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
for bundle in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt; do
	if [ -f "$bundle" ]; then
		export NIX_SSL_CERT_FILE="$bundle" SSL_CERT_FILE="$bundle"
		break
	fi
done

# The command service may end what a command started once it returns, so the attempt is handed
# to a standby bootstrap that outlives it, as the container's PID 1 does.
if command -v systemd-run >/dev/null 2>&1; then
	systemd-run --unit=tartan-attempt-standby --collect --quiet \
		--setenv=PATH --setenv=NIX_SSL_CERT_FILE --setenv=SSL_CERT_FILE \
		"$bootstrap" --standby --standby-max-secs "$standby_secs" 2>/dev/null || true
elif command -v setsid >/dev/null 2>&1; then
	setsid "$bootstrap" --standby --standby-max-secs "$standby_secs" \
		</dev/null >/dev/null 2>&1 &
else
	fail "neither systemd-run nor setsid to keep the attempt running"
fi

exec "$bootstrap" "$@"
