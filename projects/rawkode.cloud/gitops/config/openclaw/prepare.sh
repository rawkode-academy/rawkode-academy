#!/bin/sh
# Before each start: OpenClaw's settings from the repository, and its side of the SSH connection to the
# commands pod.
set -eu
umask 077
mkdir -p /volume/openclaw /scratch/tmp/own /scratch/cache/own /ssh/own
cp /settings/openclaw.json /settings/exec-approvals.json /volume/openclaw/
cp /keys/client /ssh/own/key
echo "[commands]:2222 $(cat /keys/host.pub)" >/ssh/own/known_hosts
