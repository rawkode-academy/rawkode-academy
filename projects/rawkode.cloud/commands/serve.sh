#!/bin/bash
# The SSH server, with a limit for the number of processes, so that a runaway command can't use up the
# server's.
ulimit -u 2000
exec /usr/sbin/sshd -D -e "$@"
