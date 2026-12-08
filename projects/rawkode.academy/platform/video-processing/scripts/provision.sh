#!/bin/sh
# Creates the queue and its dead-letter queue if they are missing. Safe to run on
# every deploy; it changes nothing that exists.
set -eu

queue=platform-video-processing

for name in "$queue" "$queue-dlq"; do
	if npx --no-install wrangler queues info "$name" >/dev/null 2>&1; then
		echo "queue $name exists"
	else
		npx --no-install wrangler queues create "$name"
	fi
done
