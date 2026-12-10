import psl from "psl";
import { auditPassword } from "./passwordGen.js";
import type { ItemDetail, ItemSearchResult, UrlBinding } from "./protocol.js";

/**
 * Non-secret Watchtower hygiene checks matching `crates/dern-watchtower/src/audit.rs`
 * and `crates/dern-watchtower/src/lib.rs`:
 * - HTTP-only / mixed-HTTP / missing-HTTPS URL bindings
 * - Missing TOTP 2FA on bundled `2fa.directory` domains (`SERVICE_DIRECTORY`)
 * - Local weak password checks (executed ONLY inside background worker; ZERO password bytes leave background)
 * - Rotation / summary metadata flags (`needsRotation`, `weakPassword`, `insecureUrl`)
 */

export interface ServiceDirectoryEntry {
  readonly domain: string;
  readonly name: string;
  readonly supportsTotp: boolean;
  readonly supportsHardwareKey: boolean;
  readonly supportsPasskey: boolean;
  readonly documentation: string | null;
}

function svc(
  domain: string,
  name: string,
  supportsTotp: boolean,
  supportsHardwareKey: boolean,
  supportsPasskey: boolean,
  documentation: string | null
): ServiceDirectoryEntry {
  return {
    domain,
    name,
    supportsTotp,
    supportsHardwareKey,
    supportsPasskey,
    documentation
  };
}

/**
 * Offline bundled snapshot of major services supporting 2FA (`2fa.directory`)
 * and Passkeys (`passkeys.directory`), sorted strictly by `domain`.
 */
export const SERVICE_DIRECTORY: readonly ServiceDirectoryEntry[] = [
  svc("1password.com", "1Password", true, true, true, "https://support.1password.com/two-factor-authentication/"),
  svc("adobe.com", "Adobe", true, false, true, "https://helpx.adobe.com/manage-account/using/two-step-verification.html"),
  svc("airbnb.com", "Airbnb", false, false, true, null),
  svc("amazon.com", "Amazon", true, true, true, "https://www.amazon.com/gp/help/customer/display.html?nodeId=G3PWZPU52FKN7PW4"),
  svc("americanexpress.com", "American Express", true, false, true, null),
  svc("anthropic.com", "Anthropic", true, true, false, null),
  svc("aol.com", "AOL", true, true, true, null),
  svc("apple.com", "Apple", true, true, true, "https://support.apple.com/en-us/102660"),
  svc("archlinux.org", "Arch Linux", true, false, false, null),
  svc("atlassian.com", "Atlassian", true, true, true, "https://support.atlassian.com/atlassian-account/docs/manage-two-step-verification-for-your-atlassian-account/"),
  svc("auth0.com", "Auth0", true, true, true, null),
  svc("aws.amazon.com", "Amazon Web Services", true, true, true, "https://docs.aws.amazon.com/IAM/latest/UserGuide/id_credentials_mfa.html"),
  svc("backblaze.com", "Backblaze", true, false, false, null),
  svc("bankofamerica.com", "Bank of America", false, true, false, null),
  svc("basecamp.com", "Basecamp", true, false, false, null),
  svc("bestbuy.com", "Best Buy", true, false, true, null),
  svc("binance.com", "Binance", true, true, true, null),
  svc("bitbucket.org", "Bitbucket", true, true, false, null),
  svc("bitwarden.com", "Bitwarden", true, true, true, "https://bitwarden.com/help/setup-two-step-login/"),
  svc("booking.com", "Booking.com", true, false, true, null),
  svc("box.com", "Box", true, false, false, null),
  svc("bsky.app", "Bluesky", true, false, false, null),
  svc("bsky.social", "Bluesky", true, false, false, null),
  svc("buildkite.com", "Buildkite", true, true, true, null),
  svc("bunny.net", "Bunny.net", true, false, false, null),
  svc("canva.com", "Canva", true, false, true, null),
  svc("capitalone.com", "Capital One", false, false, true, null),
  svc("chase.com", "Chase", false, false, true, null),
  svc("circleci.com", "CircleCI", true, false, false, null),
  svc("cloudflare.com", "Cloudflare", true, true, true, "https://developers.cloudflare.com/fundamentals/setup/account/account-security/2fa/"),
  svc("codeberg.org", "Codeberg", true, true, true, null),
  svc("coinbase.com", "Coinbase", true, true, true, null),
  svc("crates.io", "crates.io", true, false, false, null),
  svc("dashlane.com", "Dashlane", true, true, true, null),
  svc("datadoghq.com", "Datadog", true, true, false, null),
  svc("digitalocean.com", "DigitalOcean", true, true, false, null),
  svc("discord.com", "Discord", true, true, true, "https://support.discord.com/hc/en-us/articles/219576828"),
  svc("docker.com", "Docker", true, true, false, null),
  svc("docusign.com", "DocuSign", true, true, true, null),
  svc("doordash.com", "DoorDash", false, false, true, null),
  svc("dropbox.com", "Dropbox", true, true, true, "https://help.dropbox.com/account-access/enable-two-step-verification"),
  svc("duckdns.org", "DuckDNS", false, false, false, null),
  svc("ebay.com", "eBay", true, false, true, null),
  svc("epicgames.com", "Epic Games", true, false, false, null),
  svc("etsy.com", "Etsy", true, false, false, null),
  svc("evernote.com", "Evernote", true, false, false, null),
  svc("facebook.com", "Facebook", true, true, true, null),
  svc("fastly.com", "Fastly", true, true, false, null),
  svc("fastmail.com", "Fastmail", true, true, true, "https://www.fastmail.help/hc/en-us/articles/360060591073"),
  svc("fedoraproject.org", "Fedora Project", true, true, false, null),
  svc("fidelity.com", "Fidelity", true, false, true, null),
  svc("figma.com", "Figma", true, true, false, null),
  svc("firefox.com", "Mozilla Firefox", true, false, false, null),
  svc("fly.io", "Fly.io", true, true, false, null),
  svc("gandi.net", "Gandi", true, true, false, null),
  svc("github.com", "GitHub", true, true, true, "https://docs.github.com/en/authentication/securing-your-account-with-two-factor-authentication-2fa"),
  svc("gitlab.com", "GitLab", true, true, true, "https://docs.gitlab.com/ee/user/profile/account/two_factor_authentication.html"),
  svc("godaddy.com", "GoDaddy", true, true, true, null),
  svc("google.com", "Google", true, true, true, "https://myaccount.google.com/security"),
  svc("grafana.com", "Grafana", true, false, false, null),
  svc("grammarly.com", "Grammarly", true, false, false, null),
  svc("hackerone.com", "HackerOne", true, true, false, null),
  svc("heroku.com", "Heroku", true, true, false, null),
  svc("hetzner.com", "Hetzner", true, true, true, null),
  svc("hubspot.com", "HubSpot", true, true, true, null),
  svc("huggingface.co", "Hugging Face", true, false, false, null),
  svc("icloud.com", "iCloud", true, true, true, null),
  svc("instagram.com", "Instagram", true, true, false, null),
  svc("intuit.com", "Intuit", true, false, true, null),
  svc("jetbrains.com", "JetBrains", true, false, false, null),
  svc("kayak.com", "KAYAK", false, false, true, null),
  svc("keepersecurity.com", "Keeper", true, true, true, null),
  svc("kickstarter.com", "Kickstarter", true, false, false, null),
  svc("kraken.com", "Kraken", true, true, true, null),
  svc("lastpass.com", "LastPass", true, true, false, null),
  svc("lichess.org", "Lichess", true, false, false, null),
  svc("linear.app", "Linear", true, false, true, null),
  svc("linkedin.com", "LinkedIn", true, false, true, null),
  svc("linode.com", "Akamai Linode", true, true, false, null),
  svc("live.com", "Microsoft Live", true, true, true, null),
  svc("mailbox.org", "mailbox.org", true, true, false, null),
  svc("mailchimp.com", "Mailchimp", true, true, false, null),
  svc("mailgun.com", "Mailgun", true, false, false, null),
  svc("mastodon.social", "Mastodon", true, true, false, null),
  svc("mega.nz", "MEGA", true, false, false, null),
  svc("mercury.com", "Mercury", true, true, true, null),
  svc("meta.com", "Meta", true, true, true, null),
  svc("microsoft.com", "Microsoft", true, true, true, "https://support.microsoft.com/en-us/account-billing/how-to-use-two-step-verification-with-your-microsoft-account-c7910146-672f-01e9-50a0-93b4585e72a0"),
  svc("mozilla.org", "Mozilla", true, false, false, null),
  svc("namecheap.com", "Namecheap", true, true, false, null),
  svc("netlify.com", "Netlify", true, true, true, null),
  svc("nextcloud.com", "Nextcloud", true, true, true, null),
  svc("nintendo.com", "Nintendo", true, false, true, null),
  svc("notion.so", "Notion", true, true, true, null),
  svc("npmjs.com", "npm", true, true, true, null),
  svc("nvidia.com", "NVIDIA", true, false, true, null),
  svc("office.com", "Microsoft 365", true, true, true, null),
  svc("okta.com", "Okta", true, true, true, null),
  svc("openai.com", "OpenAI", true, false, false, null),
  svc("oracle.com", "Oracle", true, false, false, null),
  svc("outlook.com", "Outlook", true, true, true, null),
  svc("ovhcloud.com", "OVHcloud", true, true, false, null),
  svc("pagerduty.com", "PagerDuty", true, false, false, null),
  svc("patreon.com", "Patreon", true, false, false, null),
  svc("paypal.com", "PayPal", true, true, true, "https://www.paypal.com/us/cshelp/article/what-is-2-step-verification-and-how-do-i-turn-it-on-help167"),
  svc("pinterest.com", "Pinterest", true, false, false, null),
  svc("playstation.com", "PlayStation", true, false, true, null),
  svc("porkbun.com", "Porkbun", true, true, false, null),
  svc("proton.me", "Proton", true, true, true, "https://proton.me/support/two-factor-authentication-2fa"),
  svc("protonmail.com", "Proton Mail", true, true, true, null),
  svc("pypi.org", "PyPI", true, true, false, null),
  svc("railway.app", "Railway", true, false, false, null),
  svc("reddit.com", "Reddit", true, false, false, null),
  svc("redhat.com", "Red Hat", true, true, false, null),
  svc("render.com", "Render", true, false, false, null),
  svc("revolut.com", "Revolut", false, false, true, null),
  svc("robinhood.com", "Robinhood", true, false, true, null),
  svc("roblox.com", "Roblox", true, true, true, null),
  svc("rubygems.org", "RubyGems", true, true, false, null),
  svc("salesforce.com", "Salesforce", true, true, true, null),
  svc("samsung.com", "Samsung", true, false, true, null),
  svc("schwab.com", "Charles Schwab", true, true, false, null),
  svc("sendgrid.com", "SendGrid", true, false, false, null),
  svc("sentry.io", "Sentry", true, true, false, null),
  svc("shopify.com", "Shopify", true, true, true, null),
  svc("slack.com", "Slack", true, false, false, null),
  svc("snapchat.com", "Snapchat", true, false, false, null),
  svc("sony.com", "Sony", true, false, true, null),
  svc("squarespace.com", "Squarespace", true, false, false, null),
  svc("stackexchange.com", "Stack Exchange", true, false, false, null),
  svc("stackoverflow.com", "Stack Overflow", true, false, false, null),
  svc("steampowered.com", "Steam", true, false, false, null),
  svc("stripe.com", "Stripe", true, true, true, null),
  svc("substack.com", "Substack", true, false, false, null),
  svc("supabase.com", "Supabase", true, false, false, null),
  svc("synology.com", "Synology", true, true, true, null),
  svc("tailscale.com", "Tailscale", true, true, true, null),
  svc("target.com", "Target", true, false, true, null),
  svc("tiktok.com", "TikTok", true, false, true, null),
  svc("trello.com", "Trello", true, true, true, null),
  svc("tuta.com", "Tuta", true, true, false, null),
  svc("twilio.com", "Twilio", true, false, false, null),
  svc("twitch.tv", "Twitch", true, false, false, null),
  svc("twitter.com", "X (Twitter)", true, true, true, null),
  svc("uber.com", "Uber", true, false, true, null),
  svc("ubuntu.com", "Ubuntu One", true, false, false, null),
  svc("vanguard.com", "Vanguard", true, true, false, null),
  svc("vercel.com", "Vercel", true, true, true, null),
  svc("vultr.com", "Vultr", true, true, false, null),
  svc("walmart.com", "Walmart", false, false, true, null),
  svc("wise.com", "Wise", true, false, true, null),
  svc("wordpress.com", "WordPress.com", true, true, true, null),
  svc("x.com", "X", true, true, true, null),
  svc("xbox.com", "Xbox", true, true, true, null),
  svc("yahoo.com", "Yahoo", true, true, true, null),
  svc("yubico.com", "Yubico", true, true, true, null),
  svc("zendesk.com", "Zendesk", true, false, false, null),
  svc("zoho.com", "Zoho", true, true, true, null),
  svc("zoom.us", "Zoom", true, false, true, null)
] as const;

const SERVICE_BY_DOMAIN = new Map<string, ServiceDirectoryEntry>(
  SERVICE_DIRECTORY.map((entry) => [entry.domain, entry])
);

const IPV4_RE = /^(\d{1,3}\.){3}\d{1,3}$/;

export function extractUrlHost(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.toLowerCase().startsWith("androidapp://")) {
    return null;
  }
  let parsed: URL;
  try {
    parsed = trimmed.includes("://") ? new URL(trimmed) : new URL(`https://${trimmed}`);
  } catch {
    return null;
  }
  const clean = parsed.hostname.replace(/\.+$/, "").toLowerCase();
  if (!clean || IPV4_RE.test(clean) || clean.startsWith("[")) {
    return null;
  }
  return clean;
}

/**
 * Looks up a URL or hostname in `SERVICE_DIRECTORY` using PSL registrable-domain
 * boundaries (`psl.get`) with zero network telemetry.
 */
export function lookupServiceSupport(urlOrHost: string): ServiceDirectoryEntry | null {
  const host = extractUrlHost(urlOrHost);
  if (!host) return null;
  const etld1 = psl.get(host);
  if (!etld1) return null;

  let cur: string = host;
  while (true) {
    const match = SERVICE_BY_DOMAIN.get(cur);
    if (match) return match;
    if (cur === etld1) return null;
    const dot = cur.indexOf(".");
    if (dot < 0) return null;
    cur = cur.slice(dot + 1);
  }
}

export type UrlIssueKind =
  | "insecureHttpOnly"
  | "insecureHttpPresent"
  | "missingHttpsScheme";

export interface UrlAuditHit {
  url: string;
  kind: UrlIssueKind;
}

function isLoopbackHost(hostname: string): boolean {
  const clean = hostname.replace(/^\[|\]$/g, "").toLowerCase();
  if (clean === "localhost" || clean === "::1") return true;
  if (/^127\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.test(clean)) return true;
  return false;
}

export function collectItemUrls(
  summary: Pick<ItemSearchResult, "urls">,
  detail?: Pick<ItemDetail, "urls" | "fields" | "sections"> | null
): string[] {
  const urls: string[] = [];
  const seenLower = new Set<string>();
  const pushUnique = (raw: string | undefined | null): void => {
    if (!raw) return;
    const trimmed = raw.trim();
    if (!trimmed) return;
    const lower = trimmed.toLowerCase();
    if (!seenLower.has(lower)) {
      seenLower.add(lower);
      urls.push(trimmed);
    }
  };

  if (detail) {
    for (const binding of detail.urls ?? []) {
      pushUnique(binding.url);
    }
    for (const key of ["url", "adminUrl", "website"] as const) {
      pushUnique(detail.fields?.[key]);
    }
    for (const sec of detail.sections ?? []) {
      for (const field of sec.fields ?? []) {
        if (field.kind === "url") {
          pushUnique(field.value);
        }
      }
    }
  }
  for (const u of summary.urls ?? []) {
    pushUnique(u);
  }
  return urls;
}

export function auditItemUrls(
  rawUrls: Array<string | UrlBinding>,
  flagLocalhostHttp = false
): UrlAuditHit[] {
  const urls: string[] = [];
  const seen = new Set<string>();
  for (const entry of rawUrls) {
    const raw = typeof entry === "string" ? entry : entry.url;
    const trimmed = raw.trim();
    if (!trimmed) continue;
    const lower = trimmed.toLowerCase();
    if (!seen.has(lower)) {
      seen.add(lower);
      urls.push(trimmed);
    }
  }

  const hasHttps = urls.some((u) => u.toLowerCase().startsWith("https://"));
  const hits: UrlAuditHit[] = [];

  for (const url of urls) {
    const lower = url.toLowerCase();
    if (lower.startsWith("androidapp://") || lower.startsWith("https://")) {
      continue;
    }
    if (lower.startsWith("http://")) {
      try {
        const parsed = new URL(url);
        if (!flagLocalhostHttp && isLoopbackHost(parsed.hostname)) {
          continue;
        }
      } catch {
        // Treat unparseable http:// URL as insecure
      }
      hits.push({
        url,
        kind: hasHttps ? "insecureHttpPresent" : "insecureHttpOnly"
      });
      continue;
    }
    hits.push({
      url,
      kind: "missingHttpsScheme"
    });
  }

  return hits;
}

export type WatchtowerRiskKind =
  | "weakPassword"
  | "insecureUrl"
  | "needsRotation"
  | "missingTwoFactor";

export type WatchtowerRiskSeverity = "high" | "medium";

export interface WatchtowerItemRisk {
  vault: string;
  itemId: string;
  itemName: string;
  risks: WatchtowerRiskKind[];
  highestSeverity: WatchtowerRiskSeverity;
  serviceName?: string;
  serviceDomain?: string;
  documentationUrl?: string;
  labels: string[];
}

export interface TabWatchtowerRiskSummary {
  origin: string | null;
  totalMatchingItems: number;
  flaggedItems: WatchtowerItemRisk[];
  counts: {
    weakPassword: number;
    insecureUrl: number;
    needsRotation: number;
    missingTwoFactor: number;
  };
  headline: string | null;
}

function detailNeedsRotation(detail: ItemDetail | null): boolean {
  if (!detail) return false;
  if (detail.needsRotation) return true;
  return detail.sections.some(
    (sec) =>
      sec.title === "Passkey Metadata" &&
      sec.fields.some((f) => f.label === "needsRotation" && f.value === "true")
  );
}

function detailHasTotp(detail: ItemDetail | null): boolean {
  if (!detail) return false;
  if (detail.fields.totp && detail.fields.totp.trim().length > 0) return true;
  return detail.sections.some((sec) =>
    sec.fields.some((f) => f.kind === "totp" && f.value.trim().length > 0)
  );
}

/**
 * Evaluates a single item for non-secret Watchtower risks.
 * When `detail` is supplied inside the background worker, password strength is
 * audited in-memory and NEVER serialized or returned in the result.
 */
export function evaluateItemWatchtowerRisks(
  summary: ItemSearchResult,
  detail: ItemDetail | null = null,
  options?: { flagLocalhostHttp?: boolean }
): WatchtowerItemRisk | null {
  if (summary.archived || summary.trashed) return null;

  const risks: WatchtowerRiskKind[] = [];
  const labels: string[] = [];
  let isHigh = false;

  const urls = collectItemUrls(summary, detail);
  const urlHits = auditItemUrls(urls, options?.flagLocalhostHttp ?? false);

  if (detail && (detail.kind === "#Login" || Boolean(detail.fields.password))) {
    const pw = detail.fields.password ?? "";
    if (pw.length > 0) {
      const pwAudit = auditPassword(pw);
      if (pwAudit.level === "weak" || pwAudit.level === "fair") {
        risks.push("weakPassword");
        labels.push(pwAudit.level === "weak" ? "Weak password" : "Fair password");
        if (pwAudit.level === "weak") {
          isHigh = true;
        }
      }
    }
  } else if (summary.weakPassword) {
    risks.push("weakPassword");
    labels.push("Weak password");
    isHigh = true;
  }

  if (urlHits.length > 0 || summary.insecureUrl) {
    risks.push("insecureUrl");
    const hasHttpOnly = urlHits.some((h) => h.kind === "insecureHttpOnly");
    const hasMissingHttps = urlHits.some((h) => h.kind === "missingHttpsScheme");
    if (hasHttpOnly || summary.insecureUrl) {
      labels.push("Insecure HTTP");
      isHigh = true;
    } else if (hasMissingHttps) {
      labels.push("Missing HTTPS");
    } else {
      labels.push("HTTP URL");
    }
  }

  if (summary.needsRotation || detailNeedsRotation(detail)) {
    risks.push("needsRotation");
    labels.push("Rotate password");
    isHigh = true;
  }

  const isLoginLike =
    summary.kind === "#Login" || detail?.kind === "#Login" || Boolean(detail?.fields.password);
  const hasTotp = Boolean(summary.hasTotp || detailHasTotp(detail));
  let serviceName: string | undefined;
  let serviceDomain: string | undefined;
  let documentationUrl: string | undefined;

  if (isLoginLike && !hasTotp) {
    for (const u of urls) {
      const svcEntry = lookupServiceSupport(u);
      if (svcEntry && svcEntry.supportsTotp) {
        risks.push("missingTwoFactor");
        labels.push("2FA available");
        serviceName = svcEntry.name;
        serviceDomain = svcEntry.domain;
        documentationUrl = svcEntry.documentation ?? undefined;
        break;
      }
    }
  }

  if (risks.length === 0) return null;

  return {
    vault: summary.vault,
    itemId: summary.itemId,
    itemName: summary.name,
    risks,
    highestSeverity: isHigh ? "high" : "medium",
    serviceName,
    serviceDomain,
    documentationUrl,
    labels
  };
}

export function summarizeTabWatchtowerRisks(
  origin: string | null,
  matchingItems: Array<{ summary: ItemSearchResult; detail: ItemDetail | null }>,
  options?: { flagLocalhostHttp?: boolean }
): TabWatchtowerRiskSummary {
  const flaggedItems: WatchtowerItemRisk[] = [];
  const counts = {
    weakPassword: 0,
    insecureUrl: 0,
    needsRotation: 0,
    missingTwoFactor: 0
  };

  for (const { summary, detail } of matchingItems) {
    const risk = evaluateItemWatchtowerRisks(summary, detail, options);
    if (!risk) continue;
    flaggedItems.push(risk);
    for (const kind of risk.risks) {
      counts[kind] += 1;
    }
  }

  flaggedItems.sort((a, b) => {
    if (a.highestSeverity !== b.highestSeverity) {
      return a.highestSeverity === "high" ? -1 : 1;
    }
    return a.itemName.localeCompare(b.itemName);
  });

  let headline: string | null = null;
  if (flaggedItems.length > 0) {
    const parts: string[] = [];
    if (counts.weakPassword > 0) parts.push(`${counts.weakPassword} weak password`);
    if (counts.insecureUrl > 0) parts.push(`${counts.insecureUrl} insecure URL`);
    if (counts.needsRotation > 0) parts.push(`${counts.needsRotation} needs rotation`);
    if (counts.missingTwoFactor > 0) parts.push(`${counts.missingTwoFactor} missing 2FA`);
    const itemNoun = flaggedItems.length === 1 ? "login" : "logins";
    headline = `Watchtower: ${flaggedItems.length} ${itemNoun} flagged (${parts.join(", ")})`;
  }

  return {
    origin,
    totalMatchingItems: matchingItems.length,
    flaggedItems,
    counts,
    headline
  };
}
