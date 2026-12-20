# Dern Browser Extension (Manifest V3)

Post-quantum end-to-end encrypted Manifest V3 browser extension for Chrome, Edge, Firefox, and Safari, backed by `dern-agent` over `academy.rawkode.dern` (`dern-nmh`).

## Security Invariants

- **No Code on Pages by Default:** The install asks for no host permission. Dern injects its content script into a tab's top frame only when you fill from the popup (`activeTab`). Inline autofill, save prompts and passkeys run on every HTTPS page only after you turn on **Run Dern on every site** in Settings, which grants the optional `https://*/*` permission and registers the content scripts; turning it off removes them.
- **Zero Secrets in Browser Storage:** `chrome.storage` holds only non-secret UI preferences (`autoCopyTotp`, `showInlineIcons`, `defaultVault`) and non-secret pairing status (`sessionId`, `origin`, `paired`). Vault keys, passphrases, passwords, TOTP secrets, private keys, and decrypted vault items are never written to `chrome.storage`, `localStorage`, `sessionStorage`, or `IndexedDB`.
- **Post-Quantum E2E Native Messaging:** Establishes an ephemeral **X-Wing** (`ML-KEM-768` + `X25519`, draft-06) + **HKDF-SHA256** + **XChaCha20-Poly1305** channel with `dern-agent` via `dern-nmh`, bound to the extension origin and verified by a 6-digit SAS pairing code.
- **Strict Origin & PSL Isolation:** Enforces `https://` (or explicit `http://localhost` for local dev), `psl`-compliant eTLD+1 matching across all 5 `UrlMatchMode` variants (`domain`, `host`, `exact`, `startsWith`, `never`), RFC 3492 Punycode / mixed-script homoglyph detection, and per-frame `MessageSender.url` isolation for `<iframe>`s.
- **Computed Visibility & Closed Shadow DOM:** Re-checks computed `display`, `visibility`, `opacity`, viewport bounding box, and `overflow: hidden` clipping immediately prior to autofill, gates all fills strictly on trusted user gestures, and mounts all UI inside `attachShadow({ mode: "closed" })`. Each UI host carries locked inline styles and sits in the top layer where supported, and a click only acts once the UI has been visible, intact and unobstructed for half a second and the click lands on it. Where the browser reports visibility itself (IntersectionObserver v2, in Chromium), the browser must also have seen the UI visible for that time, which covers an embedder hiding the whole frame; elsewhere, passkey requests from nested frames are left to the browser.
- **Confirmed Card & Identity Fills:** Cards and identities are bound to no origin, so they are released only when the user approves the fill in Dern's confirmation page (`fillConfirm.html`, the only web-accessible resource). The top frame shows it in a locked host; it runs in an extension process, so neither the page nor a compromised renderer or content script can click it, and it lists the fields that will be filled. Only those fields are filled.
- **WebAuthn Passkeys (`UV=1`) + Hardware Fallback:** With **Run Dern on every site** on, bridges `navigator.credentials.create()` and `navigator.credentials.get()` cleanly from `MAIN` world (`document_start`) through `dern-nmh` -> `dern-agent`, enforcing `excludeCredentials` / `allowCredentials` and offering a one-click **Use hardware / device passkey** fallback to the original browser `navigator.credentials`.

## Build & Test

```sh
npm install
npm run typecheck
npm test
npm run build
npm run e2e      # loads dist/chrome into a headless Chromium
```

`npm run e2e` checks that, with no permission granted, the extension runs
no code on web pages: no host permission, no content scripts, the page's
`navigator.credentials` untouched and no Dern UI added. It uses Playwright's
Chromium, or the Chromium named by `DERN_CHROMIUM` (not Google Chrome,
whose branded builds ignore `--load-extension`). CI runs it in
`.github/workflows/dern-extension.yml`.

Build outputs:
- `dist/chrome/` — Chrome / Edge / Safari MV3 bundle (`background.service_worker`)
- `dist/firefox/` — Firefox MV3 bundle (`background.scripts`, `gecko.id: "dern@rawkode.academy"`)

Native Messaging host manifest templates live in `native-manifests/`.
