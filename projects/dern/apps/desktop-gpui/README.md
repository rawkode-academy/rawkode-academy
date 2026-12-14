# dern-gpui

The Dern desktop client on [GPUI](https://github.com/zed-industries/gpui),
which will replace the Tauri app in `apps/desktop`. This is the build spike
(work package 0): a window with one line of text and no Dern code. It proves
that the exact pins `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` build,
test and open a window on Linux before anything depends on them.

It is its own Cargo workspace with its own `Cargo.lock` and `deny.toml`. The
root workspace and its CI jobs never build GPUI. On Linux the default dev
shell carries GPUI's system libraries and the tools for headless window
checks (design-gpui section 9.2); the macOS shell is unchanged.

## Build, test and run

From `projects/dern`:

```sh
nix develop
cargo build --manifest-path apps/desktop-gpui/Cargo.toml
cargo test --manifest-path apps/desktop-gpui/Cargo.toml   # headless, no display needed
cargo run --manifest-path apps/desktop-gpui/Cargo.toml
nix build .#dern-gpui                                     # Linux only; runs the tests
nix build .#dern-gpui-aarch64-linux                       # from x86_64-linux, see below
```

Run the tests in a debug build: release builds do not record the debug
selectors `window_paints_the_greeting` reads, so it is ignored there.

`dern-gpui --smoke` prints `window opened` after the first frame and quits.
`scripts/desktop-window-smoke.sh [binary]` runs it on GNOME Shell
(`--headless`, Wayland), KWin (`--virtual`, Wayland), headless Weston and
Xvfb, each with Vulkan (lavapipe) and with GLES (llvmpipe), using Mesa from
the dev shell. GNOME Shell and KWin come from the flake's locked nixpkgs and
are built on first use. Set `GPUI_SMOKE_KEEP=1` to keep the logs.

GPUI's renderer (wgpu) tries Vulkan, then GLES through EGL. It has no switch
of its own, so to force GLES hide every Vulkan driver:
`VK_DRIVER_FILES=/nonexistent.json dern-gpui`.

### aarch64-linux

`packages.aarch64-linux.dern-gpui` needs an aarch64 builder. Without one,
`packages.x86_64-linux.dern-gpui-aarch64-linux` cross-builds the same
package against nixpkgs' aarch64 libraries and runs the tests under
qemu-user. `nix flake check` on x86_64-linux builds it.

## System libraries

Checked against the resolved gpui 0.3.0 tree (`flake.nix`,
`gpuiBuildLibraries` and `gpuiRuntimeLibraries`):

| Library | Why |
| --- | --- |
| `fontconfig` | build: `yeslogic-fontconfig-sys` needs it through pkg-config |
| `freetype` | build: `freetype-sys` uses the system FreeType instead of compiling its bundled copy |
| `libxkbcommon` | linked: `libxkbcommon.so.0` and `libxkbcommon-x11.so.0` |
| `libxcb` | linked: `libxcb.so.1` (with `libXau` and `libXdmcp`); loaded for EGL on X11 |
| `libx11` | loaded by wgpu's GLES backend on X11 |
| `wayland` | loaded: `libwayland-client` and `libwayland-egl` |
| `vulkan-loader` | loaded: `libvulkan.so.1` |
| `libGL` (libglvnd) | loaded: `libEGL.so.1` for the GLES fallback |

The package wraps the binary with these on `LD_LIBRARY_PATH`, and the dev
shell exports the same `LD_LIBRARY_PATH`. The graphics drivers themselves
(Mesa or the vendor's) come from the host.

The final `buildInputs` of `dern-gpui` on both `x86_64-linux` and
`aarch64-linux` (cross) are, in order: `fontconfig`, `freetype`,
`libxkbcommon`, `libGL` (libglvnd), `vulkan-loader`, `wayland`, `libx11`, `libxcb`.
