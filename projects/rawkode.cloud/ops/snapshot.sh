#!/usr/bin/env bash
source ops/common.sh "${CONTROL_PLANE:-cp01}"
: "${BACKUP_FILE:?New file path required}" "${AGE_RECIPIENT:?Recipient public key required}"
[[ ! -e $BACKUP_FILE && ! -L $BACKUP_FILE ]] || die "Refusing to overwrite a backup"
talos_access
talosctl etcd snapshot "$tmp/etcd"
[[ -s $tmp/etcd ]] || die "Empty snapshot"
# Publish the encrypted file atomically, even across filesystems.
staging=$(mktemp -d "$(dirname -- "$BACKUP_FILE")/.snapshot.XXXXXXXX")
trap 'rm -rf -- "$tmp" "$staging"' EXIT
age -r "$AGE_RECIPIENT" -o "$staging/encrypted" "$tmp/etcd"
ln -T -- "$staging/encrypted" "$BACKUP_FILE"
