#!/bin/sh
# Creates what the fingerprinter's Worker consumes, if it is missing: its queue,
# the dead-letter queue, and the R2 notification that feeds the queue. Safe to
# run on every deploy; it changes nothing that exists.
set -eu

bucket=rawkode-academy-review-drafts
queue=collab-fingerprinter

for name in "$queue" "$queue-dlq"; do
	if npx --no-install wrangler queues info "$name" >/dev/null 2>&1; then
		echo "queue $name exists"
	else
		npx --no-install wrangler queues create "$name"
	fi
done

if npx --no-install wrangler r2 bucket notification list "$bucket" 2>&1 | grep -q "$queue"; then
	echo "notification to $queue exists"
else
	npx --no-install wrangler r2 bucket notification create "$bucket" --event-type object-create --queue "$queue" --prefix reviews/ --suffix .mp4
fi
