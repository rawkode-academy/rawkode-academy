import psl from "psl";
import type { ItemDetail, ItemSearchResult, UrlBinding, UrlMatchMode } from "./protocol.js";

export interface ParsedPageOrigin {
  scheme: "https" | "http";
  host: string;
  port: number;
  origin: string;
  etld1: string | null;
  isLocalhost: boolean;
  hrefWithoutHash: string;
  hash: string;
  idn: IdnInspection;
}

export interface IdnInspection {
  isPunycode: boolean;
  rawHost: string;
  asciiHost: string;
  decodedUnicodeHost: string;
  mixedScript: boolean;
  suspiciousHomoglyph: boolean;
  warning: string | null;
}

const IPV4_RE = /^(\d{1,3}\.){3}\d{1,3}$/;
const DNS_LABEL_RE = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;

function isValidAsciiDomainSyntax(domain: string): boolean {
  if (!domain || domain.length > 253 || domain.startsWith(".") || domain.endsWith(".")) {
    return false;
  }
  if (domain.includes(":") || IPV4_RE.test(domain) || domain.startsWith("[")) {
    return false;
  }
  const labels = domain.split(".");
  return labels.every((l) => DNS_LABEL_RE.test(l));
}

function defaultPortForScheme(scheme: string): number | null {
  if (scheme === "https") return 443;
  if (scheme === "http") return 80;
  return null;
}

/**
 * RFC 3492 Punycode decoder for a single `xn--` label so IDN warnings can
 * surface decoded Unicode lookalikes alongside the ASCII punycode form.
 */
export function decodePunycodeLabel(label: string): string {
  const lower = label.toLowerCase();
  if (!lower.startsWith("xn--")) return label;
  const input = lower.slice(4);
  const base = 36;
  const tmin = 1;
  const tmax = 26;
  const skew = 38;
  const damp = 700;
  const initialBias = 72;
  const initialN = 128;

  const adapt = (delta: number, numpoints: number, firstTime: boolean): number => {
    let d = firstTime ? Math.floor(delta / damp) : delta >> 1;
    d += Math.floor(d / numpoints);
    let k = 0;
    while (d > (((base - tmin) * tmax) >> 1)) {
      d = Math.floor(d / (base - tmin));
      k += base;
    }
    return Math.floor(k + ((base - tmin + 1) * d) / (d + skew));
  };

  const decodeDigit = (cp: number): number => {
    if (cp >= 48 && cp <= 57) return cp - 22;
    if (cp >= 65 && cp <= 90) return cp - 65;
    if (cp >= 97 && cp <= 122) return cp - 97;
    return base;
  };

  const output: number[] = [];
  let basicEnd = input.lastIndexOf("-");
  if (basicEnd < 0) basicEnd = 0;
  for (let j = 0; j < basicEnd; j += 1) {
    const c = input.charCodeAt(j);
    if (c >= 0x80) return label;
    output.push(c);
  }

  let n = initialN;
  let i = 0;
  let bias = initialBias;
  let index = basicEnd > 0 ? basicEnd + 1 : 0;

  while (index < input.length) {
    const oldi = i;
    let w = 1;
    for (let k = base; ; k += base) {
      if (index >= input.length) return label;
      const digit = decodeDigit(input.charCodeAt(index++));
      if (digit >= base) return label;
      i += digit * w;
      const t = k <= bias ? tmin : k >= bias + tmax ? tmax : k - bias;
      if (digit < t) break;
      w *= base - t;
    }
    const outLen = output.length + 1;
    bias = adapt(i - oldi, outLen, oldi === 0);
    n += Math.floor(i / outLen);
    i %= outLen;
    if (n > 0x10ffff) return label;
    output.splice(i, 0, n);
    i += 1;
  }

  try {
    return String.fromCodePoint(...output);
  } catch {
    return label;
  }
}

function classifyCharScript(cp: number): "latin" | "cyrillic" | "greek" | "other-non-ascii" | "common" {
  if ((cp >= 0x41 && cp <= 0x5a) || (cp >= 0x61 && cp <= 0x7a) || (cp >= 0xc0 && cp <= 0x024f)) {
    return "latin";
  }
  if (cp >= 0x0400 && cp <= 0x04ff) {
    return "cyrillic";
  }
  if (cp >= 0x0370 && cp <= 0x03ff) {
    return "greek";
  }
  if (cp >= 0x80) {
    return "other-non-ascii";
  }
  return "common";
}

function extractRawAuthorityHost(rawUrl: string): string {
  const m = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\/([^/?#]+)/.exec(rawUrl.trim());
  if (!m || !m[1]) return rawUrl.trim();
  const authority = m[1];
  const atIdx = authority.lastIndexOf("@");
  const hostPort = atIdx >= 0 ? authority.slice(atIdx + 1) : authority;
  if (hostPort.startsWith("[")) return hostPort;
  const colonIdx = hostPort.indexOf(":");
  return colonIdx >= 0 ? hostPort.slice(0, colonIdx) : hostPort;
}

/**
 * Inspects a URL or hostname for IDN / Punycode (`xn--`) and mixed-script homoglyph spoofing.
 */
export function inspectIdnSpoofing(rawUrlOrHost: string, asciiHostOverride?: string): IdnInspection {
  const rawHost = rawUrlOrHost.includes("://")
    ? extractRawAuthorityHost(rawUrlOrHost)
    : rawUrlOrHost.trim();
  let asciiHost = asciiHostOverride?.toLowerCase() ?? "";
  if (!asciiHost) {
    try {
      const parsed = rawUrlOrHost.includes("://")
        ? new URL(rawUrlOrHost)
        : new URL(`https://${rawHost}`);
      asciiHost = parsed.hostname.replace(/\.+$/, "").toLowerCase();
    } catch {
      asciiHost = rawHost.replace(/\.+$/, "").toLowerCase();
    }
  }
  const labels = asciiHost.split(".");
  const hasPunycodeLabel = labels.some((l) => l.startsWith("xn--"));
  const hasNonAsciiRaw = /[^\x00-\x7f]/.test(rawHost);
  const decodedLabels = labels.map((l) => (l.startsWith("xn--") ? decodePunycodeLabel(l) : l));
  const decodedUnicodeHost = hasNonAsciiRaw && !hasPunycodeLabel ? rawHost : decodedLabels.join(".");

  const scripts = new Set<string>();
  for (const ch of decodedUnicodeHost) {
    const cp = ch.codePointAt(0) ?? 0;
    const sc = classifyCharScript(cp);
    if (sc !== "common") scripts.add(sc);
  }
  const mixedScript =
    scripts.size > 1 &&
    (scripts.has("latin") || scripts.has("cyrillic") || scripts.has("greek"));
  const suspiciousHomoglyph =
    mixedScript ||
    scripts.has("cyrillic") ||
    scripts.has("greek") ||
    (hasPunycodeLabel && decodedLabels.some((dl) => /[^\x00-\x7f]/.test(dl)));

  const isPunycode = hasPunycodeLabel || hasNonAsciiRaw;
  let warning: string | null = null;
  if (mixedScript) {
    warning = `Mixed-script IDN domain detected (${decodedUnicodeHost} / ${asciiHost}) — possible homoglyph spoofing`;
  } else if (suspiciousHomoglyph || isPunycode) {
    warning = `Internationalized (Punycode) domain (${decodedUnicodeHost} / ${asciiHost}) — verify domain before autofilling`;
  }

  return {
    isPunycode,
    rawHost,
    asciiHost,
    decodedUnicodeHost,
    mixedScript,
    suspiciousHomoglyph,
    warning
  };
}

/**
 * Parses a live browser frame URL under strict security rules:
 * - Requires `https://` with valid non-IP, non-public-suffix domain (or `localhost`),
 *   OR explicit `http://localhost[:port]` for local development.
 * - Rejects `http://` non-localhost, IPv4/IPv6 literals, `file://`, `data:`,
 *   `blob:`, userinfo (`user:pass@`), and bare public suffixes (`co.uk`, `github.io`).
 */
export function parseStrictPageOrigin(rawUrl: string): ParsedPageOrigin | null {
  if (!rawUrl || rawUrl !== rawUrl.trim()) return null;
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return null;
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return null;
  }
  const schemeRaw = parsed.protocol.slice(0, -1).toLowerCase();
  if (schemeRaw !== "https" && schemeRaw !== "http") {
    return null;
  }
  const scheme = schemeRaw;
  const hostNoTrail = parsed.hostname.replace(/\.+$/, "").toLowerCase();
  if (!isValidAsciiDomainSyntax(hostNoTrail)) {
    return null;
  }

  const isLocalhost = hostNoTrail === "localhost";
  if (scheme === "http" && !isLocalhost) {
    return null;
  }

  let etld1: string | null = null;
  if (!isLocalhost) {
    etld1 = psl.get(hostNoTrail);
    if (!etld1) {
      return null;
    }
  }

  const defPort = defaultPortForScheme(scheme);
  if (defPort === null) return null;
  const port = parsed.port ? Number.parseInt(parsed.port, 10) : defPort;
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    return null;
  }
  const origin = port === defPort ? `${scheme}://${hostNoTrail}` : `${scheme}://${hostNoTrail}:${port}`;
  const hrefWithoutHash = `${origin}${parsed.pathname}${parsed.search}`;
  const idn = inspectIdnSpoofing(rawUrl, hostNoTrail);

  return {
    scheme,
    host: hostNoTrail,
    port,
    origin,
    etld1,
    isLocalhost,
    hrefWithoutHash,
    hash: parsed.hash,
    idn
  };
}

/**
 * Parses a saved URL binding (allows `https://` or `http://` saved entries so
 * `http://` saved entries can safely upgrade onto `https://` pages without ever
 * downgrading `https://` -> `http://`).
 */
export function parseSavedUrl(rawUrl: string): ParsedPageOrigin | null {
  if (!rawUrl || rawUrl !== rawUrl.trim()) return null;
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return null;
  }
  if (parsed.username !== "" || parsed.password !== "") return null;
  const schemeRaw = parsed.protocol.slice(0, -1).toLowerCase();
  if (schemeRaw !== "https" && schemeRaw !== "http") return null;
  const scheme = schemeRaw;
  const hostNoTrail = parsed.hostname.replace(/\.+$/, "").toLowerCase();
  if (!isValidAsciiDomainSyntax(hostNoTrail)) return null;
  const isLocalhost = hostNoTrail === "localhost";
  let etld1: string | null = null;
  if (!isLocalhost) {
    etld1 = psl.get(hostNoTrail);
    if (!etld1) return null;
  }
  const defPort = defaultPortForScheme(scheme);
  if (defPort === null) return null;
  const port = parsed.port ? Number.parseInt(parsed.port, 10) : defPort;
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  const origin = port === defPort ? `${scheme}://${hostNoTrail}` : `${scheme}://${hostNoTrail}:${port}`;
  const hrefWithoutHash = `${origin}${parsed.pathname}${parsed.search}`;
  const idn = inspectIdnSpoofing(rawUrl, hostNoTrail);
  return {
    scheme,
    host: hostNoTrail,
    port,
    origin,
    etld1,
    isLocalhost,
    hrefWithoutHash,
    hash: parsed.hash,
    idn
  };
}

function isSchemeAndPortCompatible(page: ParsedPageOrigin, saved: ParsedPageOrigin): boolean {
  if (page.scheme === "https" && saved.scheme === "https") {
    return page.port === saved.port;
  }
  if (page.scheme === "http" && saved.scheme === "http") {
    return page.isLocalhost && saved.isLocalhost && page.port === saved.port;
  }
  // Safe http -> https upgrade only on standard ports (never https -> http downgrade)
  if (page.scheme === "https" && saved.scheme === "http") {
    return page.port === 443 && saved.port === 80;
  }
  return false;
}

/**
 * Matches a live page URL against a `dern-core` `UrlBinding` honoring all 5
 * `UrlMatchMode` variants (`domain`, `host`, `exact`, `startsWith`, `never`),
 * PSL eTLD+1 boundaries, ports, and HTTPS-only anti-downgrade policy.
 */
export function matchesUrlBinding(pageUrl: string, binding: UrlBinding): boolean {
  if (binding.mode === "never") return false;
  const page = parseStrictPageOrigin(pageUrl);
  if (!page) return false;
  const saved = parseSavedUrl(binding.url);
  if (!saved) return false;

  if (!isSchemeAndPortCompatible(page, saved)) {
    return false;
  }

  switch (binding.mode) {
    case "domain": {
      if (page.isLocalhost || saved.isLocalhost) {
        return page.isLocalhost && saved.isLocalhost;
      }
      return page.etld1 !== null && saved.etld1 !== null && page.etld1 === saved.etld1;
    }
    case "host": {
      return page.host === saved.host;
    }
    case "exact": {
      if (page.origin !== saved.origin) return false;
      if (page.hrefWithoutHash !== saved.hrefWithoutHash) return false;
      if (saved.hash && page.hash !== saved.hash) return false;
      return true;
    }
    case "startsWith": {
      if (page.origin !== saved.origin) return false;
      return page.hrefWithoutHash.startsWith(saved.hrefWithoutHash);
    }
  }
}

export function normalizeUrlBindingsFromItem(
  item: Pick<ItemDetail, "urls" | "fields"> | Pick<ItemSearchResult, "urls">
): UrlBinding[] {
  if ("fields" in item) {
    if (item.urls && item.urls.length > 0) {
      return item.urls;
    }
    const legacy = item.fields.url?.trim();
    if (legacy) {
      return [{ url: legacy, mode: "domain" }];
    }
    return [];
  }
  return (item.urls ?? []).map((u) => ({ url: u, mode: "domain" as UrlMatchMode }));
}

export function matchesItemForOrigin(
  pageUrl: string,
  item: {
    urls?: string[] | UrlBinding[];
    fields?: Record<string, string>;
    archived?: boolean;
    trashed?: boolean;
  }
): boolean {
  if (item.archived || item.trashed) return false;
  const bindings: UrlBinding[] = [];
  if (Array.isArray(item.urls)) {
    for (const u of item.urls) {
      if (typeof u === "string") {
        bindings.push({ url: u, mode: "domain" });
      } else if (u && typeof u.url === "string") {
        bindings.push(u);
      }
    }
  }
  if (bindings.length === 0 && item.fields?.url?.trim()) {
    bindings.push({ url: item.fields.url.trim(), mode: "domain" });
  }
  return bindings.some((b) => matchesUrlBinding(pageUrl, b));
}

/**
 * Validates WebAuthn `rpId` against `origin` matching `dern-core`'s
 * `validate_rp_and_origin` (`crates/dern-core/src/passkey.rs`) using PSL.
 */
export function validateWebAuthnRpAndOrigin(
  rpIdRaw: string,
  originRaw: string
): { ok: true; rpId: string; origin: string } | { ok: false; reason: string } {
  if (!originRaw || originRaw !== originRaw.trim()) {
    return { ok: false, reason: "empty or whitespace-padded origin" };
  }
  if (originRaw.endsWith("/")) {
    return { ok: false, reason: "origin must not end with '/'" };
  }
  const page = parseStrictPageOrigin(originRaw);
  if (!page) {
    return { ok: false, reason: `insecure or invalid WebAuthn origin: ${originRaw}` };
  }
  const parsedRaw = new URL(originRaw);
  if (parsedRaw.pathname !== "/" || parsedRaw.search !== "" || parsedRaw.hash !== "") {
    return { ok: false, reason: "origin must contain only scheme, host, and optional port" };
  }
  const rpId = rpIdRaw.trim().toLowerCase();
  if (!isValidAsciiDomainSyntax(rpId)) {
    return { ok: false, reason: `invalid WebAuthn rpId: ${rpIdRaw}` };
  }
  if (page.isLocalhost || rpId === "localhost") {
    if (page.isLocalhost && rpId === "localhost") {
      return { ok: true, rpId, origin: page.origin };
    }
    return { ok: false, reason: `localhost origin and rpId ${rpId} do not match` };
  }
  const rpEtld1 = psl.get(rpId);
  if (!rpEtld1) {
    return { ok: false, reason: `rpId ${rpId} is a public suffix or lacks registrable domain` };
  }
  if (page.etld1 !== rpEtld1) {
    return { ok: false, reason: `origin ${page.origin} is outside eTLD+1 for rpId ${rpId}` };
  }
  const hostMatches = page.host === rpId || page.host.endsWith(`.${rpId}`);
  if (!hostMatches) {
    return { ok: false, reason: `origin ${page.origin} is not authorized for rpId ${rpId}` };
  }
  return { ok: true, rpId, origin: page.origin };
}

/**
 * Verifies frame origin isolation from a trusted browser `MessageSender.url` (or
 * active frame URL), rejecting mismatches or cross-origin spoofing attempts.
 */
export function resolveIsolatedFrameOrigin(
  trustedSenderUrl: string | undefined,
  claimedPageUrl?: string
): { ok: true; page: ParsedPageOrigin } | { ok: false; reason: string } {
  if (!trustedSenderUrl) {
    return { ok: false, reason: "missing trusted sender URL" };
  }
  const trusted = parseStrictPageOrigin(trustedSenderUrl);
  if (!trusted) {
    return { ok: false, reason: "frame URL violates strict HTTPS/localhost policy" };
  }
  if (claimedPageUrl) {
    const claimed = parseStrictPageOrigin(claimedPageUrl);
    if (!claimed || claimed.origin !== trusted.origin) {
      return {
        ok: false,
        reason: `frame origin mismatch: claimed ${claimed?.origin ?? claimedPageUrl} != trusted ${trusted.origin}`
      };
    }
    return { ok: true, page: claimed };
  }
  return { ok: true, page: trusted };
}
