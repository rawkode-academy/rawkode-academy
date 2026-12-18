#!/usr/bin/env bash
# Optional Linux amd64 lab tools. Nothing is installed system-wide.
set -euo pipefail
umask 077
[[ $(uname -sm) == "Linux x86_64" ]] || { echo 'Requires Linux amd64' >&2; exit 1; }
cd "$(dirname "$0")/.."
mkdir -p .tmp/bin
tmp=$(mktemp -d .tmp/download.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
fetch() {
  echo "Checking $1"
  curl --connect-timeout 10 --max-time 120 --retry-max-time 180 --proto '=https' --proto-redir '=https' -fsSL --retry 2 "$2" -o "$tmp/$1"
  printf '%s  %s\n' "$3" "$tmp/$1" | sha256sum -c -
}
gh=https://github.com
fetch cuenv "$gh/cuenv/cuenv/releases/download/0.92.1/cuenv-linux-x64" \
  042e14c48cc6dbda170da43155c6084b498b63a8514302bf9ec47fc7facb2106
fetch cue.tgz "$gh/cue-lang/cue/releases/download/v0.18.0/cue_v0.18.0_linux_amd64.tar.gz" \
  6f763cc20c42174344fbead70737714d63a50c3fa7ec71179e67974c4f9c5f81
fetch sqld.txz "$gh/tursodatabase/libsql/releases/download/libsql-server-v0.24.32/libsql-server-x86_64-unknown-linux-gnu.tar.xz" \
  71720fc8648c19efef416efebd47145ef59b62e198770533530a858e1336879f
fetch talosctl "$gh/siderolabs/talos/releases/download/v1.13.14/talosctl-linux-amd64" \
  8efdba6ff7b39194dc146fed75fd14f0caa7699a150649b64986082f63ce9972
fetch helm.tgz https://get.helm.sh/helm-v3.19.0-linux-amd64.tar.gz \
  a7f81ce08007091b86d8bd696eb4d86b8d0f2e1b9f6c714be62f82f96a594496
fetch api.tgz "$gh/kubernetes-sigs/controller-tools/releases/download/envtest-v1.36.0/envtest-v1.36.0-linux-amd64.tar.gz" \
  d84f910bcefa3f6ab0205a49a7255672150c73b14bca3c36ac627db65040edf0
tar xzf "$tmp/cue.tgz" -C "$tmp" cue
tar xJf "$tmp/sqld.txz" -C "$tmp" --strip-components=1 libsql-server-x86_64-unknown-linux-gnu/sqld
tar xzf "$tmp/helm.tgz" -C "$tmp" --strip-components=1 linux-amd64/helm
tar xzf "$tmp/api.tgz" -C "$tmp" --strip-components=2 controller-tools/envtest/{etcd,kube-apiserver,kubectl}
install -m 0700 "$tmp"/{cuenv,cue,sqld,talosctl,helm,etcd,kube-apiserver,kubectl} .tmp/bin/
echo "Lab tools installed in $PWD/.tmp/bin"
