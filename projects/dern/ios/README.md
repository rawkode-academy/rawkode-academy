# Dern for iOS

Native SwiftUI client and AutoFill Credential Provider extension backed by `dern-mobile` (`UniFFI`), which evaluates CUE in memory with rscue.

## Targets

- **DernKit**: Embedded dynamic framework shared by the host app and AutoFill extension (`APPLICATION_EXTENSION_API_ONLY = YES`). Wraps `Generated/dern_mobile.swift` + `DernMobileFFI.xcframework`, `SecureEnclaveVault`, `AppGroupSessionStore`, `ClipboardManager`, `QRScannerSheet`, and `CredentialIdentitySync`.
- **Dern (`DernApp`)**: SwiftUI host application (adaptive `NavigationSplitView` on regular width / iPad and `TabView` on compact width / iPhone). Supports passkey onboarding, pairing & recovery, vaults & all 20+ item types, live TOTP, Watchtower, Unified Generator, Offline Outbox & conflict resolution, Sharing & fingerprint verification, Device management & cascade revocation, and Migration Import / `.dern-backup`.
- **DernCredentialProvider (`DernCredentialProvider`)**: `ASCredentialProviderViewController` AutoFill extension providing passwords, WebAuthn passkeys (`create` & `get` with `ios:webcredentials:<rpId>` and hardware-backed `UV=1`), and TOTP verification codes.

## Building on macOS

1. Install Xcode 16+, `rustup` (Rust 1.100 or newer), and optionally XcodeGen (`brew install xcodegen`).
2. From `projects/dern`, build `DernMobileFFI.xcframework`, regenerate Swift bindings, and compile for the iOS Simulator:

   ```bash
   ./scripts/ios.sh
   ```

   Pass `--test` to also run `swift test` and `xcodebuild test`.
3. Open `projects/dern/ios/Dern.xcodeproj` in Xcode, select your Apple Development Team for **Dern** and **DernCredentialProvider**, and verify matching App Group (`group.academy.rawkode.dern`) and Keychain Access Group (`$(AppIdentifierPrefix)academy.rawkode.dern.shared`) capabilities.
4. On a physical iPhone (Credential Provider extensions do not activate in the Simulator), enable AutoFill under **Settings -> General -> AutoFill & Passwords -> Dern**.

## CI

The `dern-ios` workflow (`.github/workflows/dern-ios.yml`) runs `./scripts/ios.sh --test` on a macOS runner for every change to `ios/` or the Rust crates, then checks `ios/Generated` matches the committed bindings.

## Regenerating Bindings on Linux

To update `ios/Generated/` after changing Rust UniFFI signatures in `crates/dern-mobile`:

```bash
./scripts/ios.sh --bindings-only
```
