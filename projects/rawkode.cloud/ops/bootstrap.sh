#!/usr/bin/env bash
source ops/common.sh cp01
confirm
talos_access
talosctl bootstrap
