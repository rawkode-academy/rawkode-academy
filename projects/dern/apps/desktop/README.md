# Dern Desktop App (`apps/desktop`)

Tauri v2 desktop application and local Authorization Host for Dern, pairing a Rust cryptographic backend with a strict-CSP React/TypeScript UI (`src/`). The backend lives in `crates/dern-desktop-core`, a member of the root workspace; `src-tauri` only wraps it in Tauri commands and turns the pairing QR matrix into SVG.

## Security Architecture

- **Zero raw secrets over IPC**: Raw vault keys (`VaultKey`), device private keys (`DeviceKeys`), account keys (`AccountKeys`), account PRF results, and Passkey `privateKey` material never cross WebView IPC.
- **Masked fields & concealed clipboard**: Item listings and Inspector details transmit masked placeholders (`secret: true`). Only an explicitly revealed single active field returns cleartext for display, and copy actions go straight to the concealed clipboard in Rust under `dern-session`'s policy: secrets clear after 30 seconds unless the user copied something else since, and are wiped on lock and on quit.
- **Session lifecycle**: The backend locks on its own at the idle deadline (300 seconds by default, clamped to 30-3600), on an OS screen lock and before sleep, and on quit; a lock wins over an unlock or a reveal in flight and cancels sign-ins and pairings. After five wrong secrets with any protector, each unlock waits.
- **Strict WebView CSP**: Configured in `src-tauri/tauri.conf.json` and `index.html` with `connect-src 'none'`, `script-src 'self'`, `object-src 'none'`, `base-uri 'none'`, `form-action 'none'`.
- **Workspace Isolation**: `src-tauri/Cargo.toml` defines an isolated `[workspace]`, so Tauri's dependencies stay out of `projects/dern/Cargo.toml` and `nix build .#dern`; `cargo test --workspace` runs the backend tests in `dern-desktop-core`.

## Development & Verification

### Pure-Rust Backend Tests & Clippy (headless Linux / CI)

```bash
cd projects/dern
cargo test -p dern-desktop-core
cargo clippy -p dern-desktop-core --all-targets -- -D warnings
cd apps/desktop/src-tauri
cargo test
cargo clippy --all-targets -- -D warnings
```

### Frontend Build & Vitest UI Tests

```bash
cd projects/dern/apps/desktop
npm install
npm run build
npm test
```

### Native Tauri v2 Desktop Build (requires WebKitGTK on Linux, WKWebView on macOS, or WebView2 on Windows)

```bash
cd projects/dern/apps/desktop/src-tauri
cargo build --features tauri-desktop
```
