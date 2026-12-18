# Never infer trust from the unauthenticated API. This pin is an input
# from the verified console of the particular machine (or local hypervisor).
apply_pinned() {
  local config=$1
  shift
  [[ $REVIEWED_FINGERPRINT =~ ^[A-Za-z0-9+/]{43}=$ ]] || return 1
  talosctl apply-config --insecure -n "$ip" -e "$ip" --cert-fingerprint "$REVIEWED_FINGERPRINT" --file "$config" "$@"
}
