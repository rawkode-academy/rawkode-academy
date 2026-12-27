#!/bin/sh
# Runs OpenClaw, and beside it a loop that writes a copy of its data to /copies once an hour. OpenClaw
# only allows that from its own container. send-copies.sh encrypts it and sends it away.
make_copies() {
  while :; do
    sleep 300
    rm -rf /copies/new && mkdir /copies/new
    if node openclaw.mjs backup create --verify --output /copies/new/openclaw.tar.gz >/tmp/copy.log 2>&1; then
      mv /copies/new/openclaw.tar.gz /copies/openclaw.tar.gz
      sleep 3300
    else
      echo "THE COPY FAILED, next try in 5 minutes" && tail -n 20 /tmp/copy.log
    fi
  done
}
make_copies &
exec node docker-entrypoint.mjs node openclaw.mjs gateway
