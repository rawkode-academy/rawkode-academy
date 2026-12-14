#!/usr/bin/env bash
# Opens the GPUI desktop client's window headlessly and checks that it draws a
# frame: on Wayland (weston --backend=headless) and on X11 (Xvfb), each with
# Vulkan (Mesa lavapipe) and with Vulkan hidden so wgpu falls back to GLES
# (Mesa llvmpipe through EGL). Uses only Mesa from the `desktop` dev shell
# (GPUI_SMOKE_MESA), never the host's drivers.
# Usage: nix develop .#desktop -c scripts/desktop-window-smoke.sh [binary]
# The binary defaults to a debug build of apps/desktop-gpui.
set -euo pipefail
cd "$(dirname "$0")/.."

mesa=${GPUI_SMOKE_MESA:?run inside nix develop .#desktop}
binary=${1:-}
if [ -z "$binary" ]; then
  cargo build --manifest-path apps/desktop-gpui/Cargo.toml
  binary="$(cargo metadata --manifest-path apps/desktop-gpui/Cargo.toml --format-version 1 --no-deps | jq -r .target_directory)/debug/dern-gpui"
fi

runtime=$(mktemp -d)
chmod 700 "$runtime"
weston_pid=
cleanup() {
  if [ -n "$weston_pid" ]; then kill "$weston_pid" 2>/dev/null || true; fi
  rm -rf "$runtime"
}
trap cleanup EXIT

export XDG_RUNTIME_DIR=$runtime
unset WAYLAND_DISPLAY DISPLAY
export __EGL_VENDOR_LIBRARY_DIRS=$mesa/share/glvnd/egl_vendor.d
lavapipe=$(echo "$mesa"/share/vulkan/icd.d/lvp_icd.*.json)
no_vulkan=$runtime/no-vulkan-driver.json
failures=0

# check <name> <command...>: the command must print "window opened".
check() {
  local name=$1
  shift
  if timeout 60 "$@" >"$runtime/out.log" 2>&1 && grep -q "window opened" "$runtime/out.log"; then
    echo "ok   $name"
  else
    echo "FAIL $name" >&2
    tail -20 "$runtime/out.log" >&2
    failures=$((failures + 1))
  fi
}

weston --backend=headless --fake-seat --idle-time=0 --socket=wayland-smoke >"$runtime/weston.log" 2>&1 &
weston_pid=$!
for _ in $(seq 1 50); do
  test -S "$runtime/wayland-smoke" && break
  sleep 0.1
done
check "wayland, vulkan" env WAYLAND_DISPLAY=wayland-smoke VK_DRIVER_FILES="$lavapipe" "$binary" --smoke
check "wayland, gles" env WAYLAND_DISPLAY=wayland-smoke VK_DRIVER_FILES="$no_vulkan" "$binary" --smoke
kill "$weston_pid"
weston_pid=

check "x11, vulkan" xvfb-run -a env VK_DRIVER_FILES="$lavapipe" "$binary" --smoke
check "x11, gles" xvfb-run -a env VK_DRIVER_FILES="$no_vulkan" "$binary" --smoke

exit "$failures"
