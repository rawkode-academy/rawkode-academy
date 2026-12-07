#!/usr/bin/env bash
# Prints the path of the Rivet engine binary matching the rivetkit crate, downloading and
# checksum-verifying it into .dev/bin on first use. It is the npm build the container image
# ships, so tests run on the same engine as the forge.
set -euo pipefail

version="3.0.6"
case "$(uname -s)-$(uname -m)" in
	Linux-x86_64)
		arch=x64
		sri="falMFCWA1YWzOKmywR+rdL5J+PxxfjrJ8um6ggiuUeBIZnyClzX0Zq/CD2GZFy6ZIG+VAcWaCzRoxnncXaRq/g=="
		;;
	Linux-aarch64 | Linux-arm64)
		arch=arm64
		sri="m5jjE+5Ielvy+EQ5FE+Ry42Yyc0XLR4sn9Yig9M+mRIfPG7GTZVL3206mKugS94OhYafPfiCc+d+P8XYAL9E+Q=="
		;;
	*)
		echo "no Rivet engine build for $(uname -s) $(uname -m)" >&2
		exit 1
		;;
esac
root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/.dev/bin/rivet-engine-$version-npm"

if [[ ! -x "$dest" ]]; then
	mkdir -p "$(dirname "$dest")"
	work="$(mktemp -d)"
	trap 'rm -rf "$work"' EXIT
	package="engine-cli-linux-$arch-musl"
	curl -fsSL -o "$work/engine.tgz" \
		"https://registry.npmjs.org/@rivetkit/$package/-/$package-$version.tgz"
	expected="$(base64 -d <<<"$sri" | od -An -v -tx1 | tr -d ' \n')"
	echo "$expected  $work/engine.tgz" | sha512sum -c --quiet
	tar xzf "$work/engine.tgz" -C "$work" package/rivet-engine
	install -m 0755 "$work/package/rivet-engine" "$dest.part"
	mv "$dest.part" "$dest"
fi
echo "$dest"
