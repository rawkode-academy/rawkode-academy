#!/usr/bin/env bash
# Opens the GPUI desktop client's window headlessly and checks that it draws a
# frame, on every Linux display server design-gpui WP-0 names:
#   - GNOME (Wayland): gnome-shell --headless with a virtual monitor
#   - KDE (Wayland): kwin_wayland --virtual
#   - Weston (Wayland): weston --backend=headless
#   - X11: Xvfb
# each with Vulkan (Mesa lavapipe) and with Vulkan hidden so wgpu falls back
# to GLES (Mesa llvmpipe through EGL). The client uses only Mesa from the dev
# shell (GPUI_SMOKE_MESA), never the host's drivers. gnome-shell and kwin come
# from this flake's locked nixpkgs, built on first use. Each compositor runs
# on a private D-Bus session that activates no host services.
# Usage: nix develop -c scripts/desktop-window-smoke.sh [binary]
# The binary defaults to a debug build of apps/desktop-gpui.
set -euo pipefail
cd "$(dirname "$0")/.."

mesa=${GPUI_SMOKE_MESA:?run inside nix develop}
binary=${1:-}
if [ -z "$binary" ]; then
  cargo build --manifest-path apps/desktop-gpui/Cargo.toml
  binary="$(cargo metadata --manifest-path apps/desktop-gpui/Cargo.toml --format-version 1 --no-deps | jq -r .target_directory)/debug/dern-gpui"
fi

# store_path <attribute> <binary>: the binary from this flake's nixpkgs.
store_path() {
  echo "$(nix build --inputs-from . --no-link --print-out-paths "nixpkgs#$1^out")/bin/$2"
}
gnome_shell=$(store_path gnome-shell gnome-shell)
kwin_wayland=$(store_path kdePackages.kwin kwin_wayland)
dbus_run_session=$(store_path dbus dbus-run-session)

runtime=$(mktemp -d)
chmod 700 "$runtime"
compositor_pid=
cleanup() {
  if [ -n "$compositor_pid" ]; then kill -- "-$compositor_pid" 2>/dev/null || true; fi
  if [ -n "${GPUI_SMOKE_KEEP:-}" ]; then echo "logs in $runtime" >&2; else rm -rf "$runtime"; fi
}
trap cleanup EXIT

export XDG_RUNTIME_DIR=$runtime HOME=$runtime/home
mkdir -p "$HOME" "$runtime/data"
# No host D-Bus services, desktop files or portals are found from here.
export XDG_DATA_DIRS=$runtime/data XDG_CONFIG_DIRS=$runtime/data
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
export __EGL_VENDOR_LIBRARY_DIRS=$mesa/share/glvnd/egl_vendor.d
lavapipe=$(echo "$mesa"/share/vulkan/icd.d/lvp_icd.*.json)
no_vulkan=$runtime/no-vulkan-driver.json
cat >"$runtime/session.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$runtime</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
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

# on_wayland <label> <socket> <compositor command...>: starts the compositor,
# waits for its socket, and opens the window on it with Vulkan and with GLES.
on_wayland() {
  local label=$1 socket=$2
  shift 2
  # Its own process group, so stopping it also stops the compositor that
  # dbus-run-session started.
  setsid "$@" >"$runtime/$socket.log" 2>&1 &
  compositor_pid=$!
  for _ in $(seq 1 200); do
    test -S "$runtime/$socket" && break
    sleep 0.1
  done
  check "$label, vulkan" env WAYLAND_DISPLAY="$socket" VK_DRIVER_FILES="$lavapipe" "$binary" --smoke
  check "$label, gles" env WAYLAND_DISPLAY="$socket" VK_DRIVER_FILES="$no_vulkan" "$binary" --smoke
  kill -- "-$compositor_pid" 2>/dev/null || true
  wait "$compositor_pid" 2>/dev/null || true
  compositor_pid=
}

on_wayland "gnome (wayland)" wayland-gnome \
  "$dbus_run_session" --config-file="$runtime/session.conf" -- \
  "$gnome_shell" --headless --wayland --no-x11 --wayland-display=wayland-gnome --virtual-monitor 1280x800
on_wayland "kde (wayland)" wayland-kde \
  "$dbus_run_session" --config-file="$runtime/session.conf" -- \
  "$kwin_wayland" --virtual --no-lockscreen --socket wayland-kde --width 1280 --height 800
on_wayland "weston (wayland)" wayland-weston \
  weston --backend=headless --fake-seat --idle-time=0 --socket=wayland-weston

check "x11, vulkan" xvfb-run -a env VK_DRIVER_FILES="$lavapipe" "$binary" --smoke
check "x11, gles" xvfb-run -a env VK_DRIVER_FILES="$no_vulkan" "$binary" --smoke

exit "$failures"
