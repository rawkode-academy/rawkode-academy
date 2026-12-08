# Dern Desktop App (`apps/desktop`)

Tauri v2 desktop application and local Authorization Host for Dern, pairing a Rust cryptographic backend (`src-tauri`) with a strict-CSP React/TypeScript UI (`src/`).

## Security Architecture

- **Zero raw secrets over IPC**: Raw vault keys (`VaultKey`), device private keys (`DeviceKeys`), account keys (`AccountKeys`), Master Passwords, `DERN-A1` Secret Keys, and Passkey `privateKey` material never leave Rust memory across WebView IPC.
- **Masked fields & concealed clipboard**: Item listings and Inspector details transmit masked placeholders (`secret: true`). Only an explicitly revealed single active field returns cleartext for display, and copy actions route directly through `dern_agent::ConcealedClipboard` in Rust with a 30-second auto-clear and immediate wipe on lock.
- **Strict WebView CSP**: Configured in `src-tauri/tauri.conf.json` and `index.html` with `connect-src 'none'`, `script-src 'self'`, `object-src 'none'`, `base-uri 'none'`, `form-action 'none'`.
- **Workspace Isolation**: `src-tauri/Cargo.toml` defines an isolated `[workspace]` so `projects/dern/Cargo.toml`, `cargo test --workspace`, and `nix build .#dern` remain completely unaffected.

## Development & Verification

### Pure-Rust Backend Tests & Clippy (headless Linux / CI)

```bash
cd projects/dern/apps/desktop/src-tauri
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
