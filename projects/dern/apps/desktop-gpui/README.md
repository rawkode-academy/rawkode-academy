# dern-gpui

The Dern desktop client on [GPUI](https://github.com/zed-industries/gpui),
which will replace the Tauri app in `apps/desktop`. This is the build spike
(work package 0): a window with one line of text and no Dern code. It proves
that the exact pins `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` build,
test and open a window on Linux before anything depends on them.

It is its own Cargo workspace with its own `Cargo.lock` and `deny.toml`. The
root workspace, its CI jobs and the default dev shell never build GPUI or
fetch its system libraries.

## Build, test and run

Use the `desktop` dev shell, which adds GPUI's system libraries to the
default shell:

```sh
nix develop .#desktop
cargo build --manifest-path apps/desktop-gpui/Cargo.toml
cargo test --manifest-path apps/desktop-gpui/Cargo.toml   # headless, no display needed
cargo run --manifest-path apps/desktop-gpui/Cargo.toml
nix build .#dern-gpui                                     # Linux only; runs the tests
```

`dern-gpui --smoke` prints `window opened` after the first frame and quits.
`scripts/desktop-window-smoke.sh [binary]` runs it on headless Weston and on
Xvfb, each with Vulkan (lavapipe) and with GLES (llvmpipe), using Mesa from
the dev shell.

GPUI's renderer (wgpu) tries Vulkan, then GLES through EGL. It has no switch
of its own, so to force GLES hide every Vulkan driver:
`VK_DRIVER_FILES=/nonexistent.json dern-gpui`.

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

The package wraps the binary with these on `LD_LIBRARY_PATH`. The graphics
drivers themselves (Mesa or the vendor's) come from the host.
