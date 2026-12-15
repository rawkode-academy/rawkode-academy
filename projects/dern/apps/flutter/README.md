# Dern Flutter Client

Flutter client (Android, iOS) for Dern — post-quantum end-to-end encrypted password and secrets management backed by ATProto spaces.

## Modes & Transport

1. **Native Hardware (`MethodChannelBridge` — Android & iOS)**:
   Communicates over `academy.rawkode.dern/bridge` with `DernBridgePlugin.kt` and `DernBridgePlugin.swift`, linking UniFFI `dern_mobile` (`DernClient`) with Android Keystore / StrongBox (`BiometricPrompt`) and Apple Secure Enclave (`LAContext`).
2. **Web: not supported.**
   There is no Flutter web client. `dern-agent` no longer runs the loopback HTTP bridge that `WebCompanionBridge` talks to, so a web build cannot reach a vault. The `web/` target still compiles until Flutter itself is deleted in favour of the native Android and iOS apps.
3. **Preview Sandbox (`PreviewBridge`)**:
   Explicitly badged in-memory sandbox (`PREVIEW SANDBOX`) using `Random.secure()`, RFC 6238 TOTP, GF(256) Shamir secret sharing, Watchtower heuristics, and PDS purge simulation.

## Security Hardening

- **CSPRNG**: Every random value uses `Random.secure()`.
- **Privacy Shield**: `AppLifecycleState` transitions (`inactive` / `paused` / `hidden`), Android `FLAG_SECURE` + `setHideOverlayWindows(true)`, and iOS `SceneDelegate` blur immediately hide secrets on backgrounding.
- **Clipboard Hygiene**: Sensitive copies expire and wipe after 60 seconds (`EXTRA_IS_SENSITIVE` on Android, `localOnly` + expiration on iOS).

## Build & Verification

```bash
# Analyse, run unit/widget tests, and compile the (unsupported) Web target
bash scripts/flutter.sh all

# Android debug APK (add --with-rust-android to cross-compile & bundle dern_mobile)
bash scripts/flutter.sh apk

# iOS Runner build on macOS (add --with-rust-ios to bundle DernMobileFFI.xcframework)
bash scripts/flutter.sh ios
```
