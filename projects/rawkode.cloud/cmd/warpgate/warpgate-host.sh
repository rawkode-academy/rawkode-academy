#!/usr/bin/env bash
# Run by the operator on a separately verified and dedicated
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
[[ $# == 1 && ( $1 == check || $1 == apply ) ]]
source ./warpgate-install.sh
for tool in curl jq openssl tar sha256sum systemctl useradd ss ip; do command -v "$tool"; done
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
check_listeners empty
# Only the approved source may reach the private API.
[[ $(ip -4 route get 10.77.0.11 | awk 'NR==1 {for(i=1;i<=NF;i++)if($i=="src") print $(i+1)}') == "$(<gateway-ip)" ]]
jq -e '.http.listen=="127.0.0.1:443" and .kubernetes.listen=="127.0.0.1:8443"' fragment.json
[[ $(openssl x509 -in kubernetes.crt -outform DER | sha256sum | cut -d" " -f1) == "$(<owner)" ]]
# A healthy TLS endpoint on the approved private route is mandatory.
timeout 15 openssl s_client -verify_return_error -verify_ip 10.77.0.11 -CAfile kubernetes.crt \
  -connect 10.77.0.11:6443 </dev/null 2>/dev/null | grep 'Verify return code: 0 (ok)'
if [[ -d $dest ]]; then
  cmp owner "$dest/owner"
elif [[ $1 != apply ]]; then
  echo "Warpgate is absent" >&2; exit 1
fi
files=(owner gateway-ip warpgate-start.sh fragment.json resources.yaml kubernetes.crt)
verified() {
  local file
  for file in "${files[@]}"; do cmp "$file" "$dest/$file" || return 1; done
  check_listeners running && cmp "$unit" "$service" &&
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
    case $rc in 0) result ready ;; 3) exit 1 ;; *) exit 1 ;; esac
  fi
  exit 1
fi
if ! id "$user" >/dev/null 2>&1; then
  useradd --system --user-group --no-create-home --home-dir /var/lib/rawkode-warpgate --shell /usr/sbin/nologin "$user"
fi
[[ $(id -u "$user") != 0 ]]
stage_gateway "$dest" "$user" "$digest" "${files[@]}"
install -o root -g root -m 0644 "$unit" "$service"
systemctl daemon-reload
systemctl enable "$unit"
systemctl restart "$unit"
for ((i=0;i<30;i++)); do
  if verified; then result applied; fi
  sleep 2
done
exit 1
