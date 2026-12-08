import { describe, expect, it } from "vitest";
import {
  decodePunycodeLabel,
  inspectIdnSpoofing,
  matchesItemForOrigin,
  matchesUrlBinding,
  parseStrictPageOrigin,
  resolveIsolatedFrameOrigin,
  validateWebAuthnRpAndOrigin
} from "../src/shared/origin.js";

describe("Origin Isolation, PSL eTLD+1 Matching, UrlMatchMode & IDN Spoofing", () => {
  it("enforces strict HTTPS or explicit http://localhost only", () => {
    expect(parseStrictPageOrigin("https://github.com/login")?.origin).toBe("https://github.com");
    expect(parseStrictPageOrigin("https://GIST.GITHUB.COM:8443/foo")?.origin).toBe(
      "https://gist.github.com:8443"
    );
    expect(parseStrictPageOrigin("http://localhost:3000/callback")?.origin).toBe(
      "http://localhost:3000"
    );
    expect(parseStrictPageOrigin("https://localhost:8443")?.origin).toBe("https://localhost:8443");

    // Insecure http, IP literals, userinfo, public suffixes, file/data schemes MUST fail closed
    expect(parseStrictPageOrigin("http://github.com/login")).toBeNull();
    expect(parseStrictPageOrigin("http://example.com")).toBeNull();
    expect(parseStrictPageOrigin("http://127.0.0.1:3000")).toBeNull();
    expect(parseStrictPageOrigin("https://127.0.0.1")).toBeNull();
    expect(parseStrictPageOrigin("https://[::1]")).toBeNull();
    expect(parseStrictPageOrigin("https://user:pass@github.com")).toBeNull();
    expect(parseStrictPageOrigin("https://co.uk")).toBeNull();
    expect(parseStrictPageOrigin("https://github.io")).toBeNull();
    expect(parseStrictPageOrigin("https://pages.dev")).toBeNull();
    expect(parseStrictPageOrigin("https://com")).toBeNull();
    expect(parseStrictPageOrigin("file:///etc/passwd")).toBeNull();
    expect(parseStrictPageOrigin("data:text/html,<script>")).toBeNull();
    expect(parseStrictPageOrigin("javascript:alert(1)")).toBeNull();
  });

  it("enforces PSL boundaries and all 5 UrlMatchMode variants", () => {
    // Domain (eTLD+1)
    expect(
      matchesUrlBinding("https://gist.github.com/rawkode", {
        url: "https://github.com/login",
        mode: "domain"
      })
    ).toBe(true);
    expect(
      matchesUrlBinding("https://alice.github.io/docs", {
        url: "https://bob.github.io/login",
        mode: "domain"
      })
    ).toBe(false);
    expect(
      matchesUrlBinding("https://github.com.evil.example/login", {
        url: "https://github.com/login",
        mode: "domain"
      })
    ).toBe(false);
    expect(
      matchesUrlBinding("https://notgithub.com/login", {
        url: "https://github.com/login",
        mode: "domain"
      })
    ).toBe(false);

    // Host
    expect(
      matchesUrlBinding("https://www.example.com/a", {
        url: "https://www.example.com/login",
        mode: "host"
      })
    ).toBe(true);
    expect(
      matchesUrlBinding("https://example.com/login", {
        url: "https://www.example.com/login",
        mode: "host"
      })
    ).toBe(false);

    // Exact
    expect(
      matchesUrlBinding("https://github.com/login", {
        url: "https://github.com/login",
        mode: "exact"
      })
    ).toBe(true);
    expect(
      matchesUrlBinding("https://github.com/signup", {
        url: "https://github.com/login",
        mode: "exact"
      })
    ).toBe(false);

    // StartsWith (strictly requires same origin so prefix tricks fail)
    expect(
      matchesUrlBinding("https://github.com/orgs/rawkode/settings", {
        url: "https://github.com/orgs/rawkode",
        mode: "startsWith"
      })
    ).toBe(true);
    expect(
      matchesUrlBinding("https://github.com.evil.com/orgs/rawkode", {
        url: "https://github.com/orgs/rawkode",
        mode: "startsWith"
      })
    ).toBe(false);

    // Never
    expect(
      matchesUrlBinding("https://github.com/login", {
        url: "https://github.com/login",
        mode: "never"
      })
    ).toBe(false);
  });

  it("blocks HTTPS->HTTP downgrades, port mismatches, and archived/trashed items", () => {
    expect(
      matchesUrlBinding("http://localhost:3000", {
        url: "https://localhost:3000",
        mode: "domain"
      })
    ).toBe(false);
    expect(
      matchesUrlBinding("http://localhost:3000", {
        url: "http://localhost:8080",
        mode: "domain"
      })
    ).toBe(false);
    expect(
      matchesUrlBinding("http://localhost:3000", {
        url: "http://localhost:3000",
        mode: "domain"
      })
    ).toBe(true);
    expect(
      matchesUrlBinding("https://app.example.net:8443/login", {
        url: "https://app.example.net:9443/login",
        mode: "domain"
      })
    ).toBe(false);

    expect(
      matchesItemForOrigin("https://github.com", {
        urls: ["https://github.com"],
        archived: true
      })
    ).toBe(false);
    expect(
      matchesItemForOrigin("https://github.com", {
        urls: ["https://github.com"],
        trashed: true
      })
    ).toBe(false);
  });

  it("detects Punycode and mixed-script IDN homoglyph spoofing", () => {
    expect(decodePunycodeLabel("xn--80ak6aa92e")).toBe("аррӏе");
    const cyrillicSpoof = inspectIdnSpoofing("https://xn--80ak6aa92e.com");
    expect(cyrillicSpoof.isPunycode).toBe(true);
    expect(cyrillicSpoof.suspiciousHomoglyph).toBe(true);
    expect(cyrillicSpoof.decodedUnicodeHost).toBe("аррӏе.com");
    expect(cyrillicSpoof.warning).toMatch(/Punycode|homoglyph/i);

    const mixed = inspectIdnSpoofing("https://githuб.com");
    expect(mixed.isPunycode).toBe(true);
    expect(mixed.mixedScript).toBe(true);
    expect(mixed.warning).toMatch(/Mixed-script/i);

    const clean = inspectIdnSpoofing("https://github.com");
    expect(clean.isPunycode).toBe(false);
    expect(clean.warning).toBeNull();
  });

  it("enforces WebAuthn rpId and origin parity with dern-core passkey.rs", () => {
    expect(validateWebAuthnRpAndOrigin("github.com", "https://github.com").ok).toBe(true);
    expect(validateWebAuthnRpAndOrigin("github.com", "https://gist.github.com").ok).toBe(true);
    expect(validateWebAuthnRpAndOrigin("alice.github.io", "https://docs.alice.github.io").ok).toBe(true);
    expect(validateWebAuthnRpAndOrigin("localhost", "http://localhost:3000").ok).toBe(true);

    expect(validateWebAuthnRpAndOrigin("co.uk", "https://example.co.uk").ok).toBe(false);
    expect(validateWebAuthnRpAndOrigin("github.io", "https://alice.github.io").ok).toBe(false);
    expect(validateWebAuthnRpAndOrigin("gist.github.com", "https://github.com").ok).toBe(false);
    expect(validateWebAuthnRpAndOrigin("github.com", "https://evilgithub.com").ok).toBe(false);
    expect(validateWebAuthnRpAndOrigin("github.com", "http://github.com").ok).toBe(false);
    expect(validateWebAuthnRpAndOrigin("github.com", "https://github.com/").ok).toBe(false);
  });

  it("enforces frame origin isolation against spoofed claimed URLs", () => {
    const ok = resolveIsolatedFrameOrigin(
      "https://auth.stripe.com/embed",
      "https://auth.stripe.com/embed"
    );
    expect(ok.ok).toBe(true);

    const spoofed = resolveIsolatedFrameOrigin(
      "https://evil-iframe.example/widget",
      "https://github.com/login"
    );
    expect(spoofed.ok).toBe(false);

    const missing = resolveIsolatedFrameOrigin(undefined, "https://github.com/login");
    expect(missing.ok).toBe(false);
  });
});
