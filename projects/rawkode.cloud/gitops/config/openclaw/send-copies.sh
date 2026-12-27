#!/bin/sh
# Encrypts each new copy and sends it to the bucket, over the one of the same day and the one of the
# same week. So the newest copy of each day and week stays: 14 days and 8 weeks of them.
RCLONE_CONFIG_COPIES_PASSWORD=$(rclone obscure "$PASSPHRASE") || exit 1
export RCLONE_CONFIG_COPIES_PASSWORD
send() {
  rclone copyto /copies/openclaw.tar.gz "copies:daily/$(date -u +%F).tar.gz" &&
    rclone copyto /copies/openclaw.tar.gz "copies:weekly/$(date -u +%G-W%V).tar.gz" &&
    rm /copies/openclaw.tar.gz &&
    # Only after a new copy arrived, so nothing is lost while none do.
    rclone delete --min-age 14d copies:daily &&
    rclone delete --min-age 56d copies:weekly
}
trap 'exit 0' TERM
while :; do
  if [ -f /copies/openclaw.tar.gz ]; then
    if send; then echo "Sent a copy at $(date -u +%FT%TZ)"; else echo "SENDING FAILED at $(date -u +%FT%TZ)" >&2; fi
  fi
  sleep 60 &
  wait $!
done
