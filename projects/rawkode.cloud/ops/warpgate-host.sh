#!/usr/bin/env bash
# Executed via the independently pinned management SSH channel on a dedicated
# external host. The input archive contains public files only.
set -euo pipefail
umask 077
exec 3>&1 >/dev/null
result() { printf '%s\n' "$1" >&3; exit 0; }
dest=/opt/rawkode-warpgate
unit=rawkode-warpgate.service
service=/etc/systemd/system/$unit
user=rawkode-warpgate
digest=a38edbd7f4a60fb64d2924992cc575190ef918b76601997f6b6dc84e9200e257
[[ $EUID == 0 && $(uname -sm) == 'Linux x86_64' && -d /run/systemd/system ]]
for tool in curl jq openssl tar sha256sum systemctl useradd; do command -v "$tool"; done
for name in tls.crt tls.key academy-secret admin-password encryption-key; do
  f="/run/rawkode-cloud/$name"
  [[ -f $f && ! -L $f && -O $f && -s $f && $(stat -c %a "$f") == 600 ]]
done
openssl x509 -checkend 3600 -noout -in /run/rawkode-cloud/tls.crt
openssl x509 -checkhost access.rawkode.cloud -noout -in /run/rawkode-cloud/tls.crt | grep -Fq 'does match certificate'
[[ ! -L $dest && ! -L $service ]]
if [[ ! -e $dest ]]; then
  [[ ! -e $service && ! -e /var/lib/rawkode-warpgate ]]
else
  [[ -O $dest && -f $dest/owner ]]
fi
if [[ $1 == probe ]]; then exit 0; fi
[[ $(cat owner) =~ ^[0-9a-f]{64}$ && $(cat revision) =~ ^[0-9a-f]{64}$ ]]
# A healthy TLS endpoint on the approved private route is mandatory.
timeout 15 openssl s_client -verify_return_error -verify_ip 10.77.0.11 -CAfile kubernetes.crt \
  -connect 10.77.0.11:6443 </dev/null 2>/dev/null | grep 'Verify return code: 0 (ok)'
if [[ -d $dest ]]; then
  cmp owner "$dest/owner"
elif [[ $1 != apply ]]; then
  result absent
fi
files=(owner revision warpgate-start.sh fragment.json resources.yaml kubernetes.crt)
verified() {
  local file
  for file in "${files[@]}"; do cmp "$file" "$dest/$file" || return 1; done
  cmp "$unit" "$service" &&
    echo "$digest  $dest/warpgate" | sha256sum -c - &&
    systemctl is-enabled --quiet "$unit" && systemctl is-active --quiet "$unit" &&
    curl -q -fsS --connect-timeout 5 --max-time 10 --resolve access.rawkode.cloud:443:127.0.0.1 \
      https://access.rawkode.cloud/@warpgate/api/info &&
    timeout 10 openssl s_client -verify_return_error -verify_hostname access.rawkode.cloud \
      -servername access.rawkode.cloud -connect 127.0.0.1:8443 </dev/null 2>/dev/null |
      grep 'Verify return code: 0 (ok)'
}
if [[ $1 != apply ]]; then
  if verified; then
    export WARPGATE_ENCRYPTION_KEY
    WARPGATE_ENCRYPTION_KEY=$(</run/rawkode-cloud/encryption-key)
    # Read the live dedicated database without changing its ownership.
    rc=0
    "$dest/warpgate" --skip-securing-files -c /run/rawkode-warpgate/daemon.yaml \
      config plan "$dest/resources.yaml" >/dev/null 2>&1 || rc=$?
    case $rc in 0) result ready ;; 3) result drift ;; *) exit 1 ;; esac
  fi
  result drift
fi
if ! id "$user" >/dev/null 2>&1; then
  useradd --system --user-group --no-create-home --home-dir /var/lib/rawkode-warpgate --shell /usr/sbin/nologin "$user"
fi
[[ $(id -u "$user") != 0 ]]
if ! echo "$digest  $dest/warpgate" | sha256sum --check --status 2>/dev/null; then
  curl -q --proto '=https' --proto-redir '=https' --connect-timeout 10 --max-time 150 -fsSL \
    https://github.com/warp-tech/warpgate/releases/download/v0.32.0/warpgate-v0.32.0-x86_64-linux -o warpgate
  echo "$digest  warpgate" | sha256sum --check
  install -d -o root -g "$user" -m 0750 "$dest"
  install -o root -g "$user" -m 0750 warpgate "$dest/warpgate.new"
  mv "$dest/warpgate.new" "$dest/warpgate"
fi
install -o root -g "$user" -m 0640 "${files[@]}" "$dest/"
install -o root -g root -m 0644 "$unit" "$service"
systemctl daemon-reload
systemctl enable "$unit"
systemctl restart "$unit"
for ((i=0;i<30;i++)); do
  if verified; then result applied; fi
  sleep 2
done
exit 1
