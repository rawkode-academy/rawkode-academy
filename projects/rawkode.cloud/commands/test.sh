#!/usr/bin/env bash
# Connects to the SSH server inside the image, as OpenClaw does. The Dockerfile's `test` stage runs it.
set -euo pipefail

fail() { echo "FAILED: $*" >&2; exit 1; }

# The real server reads its keys from volumes, which a build can't write to.
dir="$(mktemp -d)"
for key in host client stranger; do ssh-keygen -q -t ed25519 -N "" -f "$dir/$key"; done
sed "s|/keys/host/key|$dir/host|; s|/keys/client/authorized_keys|$dir/client.pub|" /etc/ssh/sshd_config >"$dir/config"
serve -f "$dir/config" 2>"$dir/log" &
server=$!
trap 'kill "$server"' EXIT
echo "[127.0.0.1]:2222 $(cat "$dir/host.pub")" >"$dir/known"

as() {
	local key="$1"
	shift
	ssh -n -F none -p 2222 -i "$dir/$key" -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=10 \
		-o UserKnownHostsFile="$dir/known" -o StrictHostKeyChecking=yes "$@"
}
for _ in $(seq 50); do
	! as client commands@127.0.0.1 true 2>/dev/null || break
	sleep 0.2
done

[[ "$(as client commands@127.0.0.1 'id -u; pwd')" == $'10002\n/home/commands' ]] || { cat "$dir/log" >&2; fail "can't connect"; }
! as stranger commands@127.0.0.1 true 2>/dev/null || fail "another key was let in"
! as client -o ExitOnForwardFailure=yes -R 7000:127.0.0.1:22 commands@127.0.0.1 true 2>/dev/null || fail "it forwards ports"
[[ "$(as client commands@127.0.0.1 "ulimit -u")" == 2000 ]] || fail "no limit for processes"
as client commands@127.0.0.1 'set -e
	for tool in bash cc curl dig fd file git jq make node npm npx patch pip3 python3 rg rsync sqlite3 tree unzip xz zip; do
		command -v "$tool" >/dev/null || { echo "no $tool"; exit 1; }
	done
	# What OpenClaw needs for its file tools.
	stat -c %a / >/dev/null; readlink -f -n / >/dev/null
	python3 -m venv /tmp/venv
	# Installing must work without root. These two need no network.
	mkdir -p /tmp/py /tmp/js && cd /tmp/py
	printf "[project]\\nname = \"hi\"\\nversion = \"1\"\\n[project.scripts]\\nhi-py = \"hi:main\"\\n" >pyproject.toml
	echo "def main(): print(\"py\")" >hi.py
	pip3 install --quiet --no-build-isolation --no-index .
	[ "$(hi-py)" = py ]
	cd /tmp/js
	echo "{\"name\":\"hi\",\"version\":\"1.0.0\",\"bin\":{\"hi-js\":\"hi.js\"}}" >package.json
	printf "#!/usr/bin/env node\\nconsole.log(\"js\")\\n" >hi.js && chmod +x hi.js
	npm install --global --silent --offline "$(npm pack --silent | tail -n 1)"
	[ "$(hi-js)" = js ]' || fail "tools"
echo "all passed"
