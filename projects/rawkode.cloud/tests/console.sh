# Talos can reissue a certificate after printing the first apply-config hint.
# Select the most recent issuance on this VM's own serial console and require
# the presented SPKI to match it. apply-config performs its own TLS check too.
console_pin() {
  local log=$1 address=$2 guest=${3:-${2%:*}} expected observed
  for ((attempt=0;attempt<120;attempt++)); do
    if [[ -s $log ]] && grep -Fq -- "--nodes $guest " "$log"; then
      expected=$(sed -nE 's/^.*server certificate issued.*"fingerprint": "([A-Za-z0-9+/]{43}=)".*/\1/p' "$log" | tail -1)
      if [[ -n $expected ]] && observed=$(timeout 4 openssl s_client -connect "$address" </dev/null 2>/dev/null |
        openssl x509 -pubkey -noout 2>/dev/null | openssl pkey -pubin -outform der 2>/dev/null |
        openssl dgst -sha256 -binary | base64) && [[ $observed == "$expected" ]]; then
        echo "$expected"
        return 0
      fi
    fi
    sleep 2
  done
  echo "No verified serial-console pin for $address" >&2
  return 1
}
