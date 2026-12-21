import { matchesItemForOrigin, matchesUrlBinding, parseStrictPageOrigin } from "./origin.js";
import type { CustomSection, ItemDetail, PutItemPayload, UrlBinding } from "./protocol.js";

export interface CapturedCredential {
  origin: string;
  url: string;
  username: string;
  password: string;
}

export function deriveDefaultLoginItemName(origin: string, username: string): string {
  const parsed = parseStrictPageOrigin(origin);
  const host = parsed ? parsed.host : origin;
  const user = username.trim();
  return user ? `${host} (${user})` : host;
}

/** `name`, or the first of `name (2)`, `name (3)`... that is not taken. */
export function unusedItemName(name: string, taken: Iterable<string>): string {
  const names = new Set(taken);
  let candidate = name;
  for (let n = 2; names.has(candidate); n += 1) {
    candidate = `${name} (${n})`;
  }
  return candidate;
}

/**
 * Finds an existing active `#Login` item matching `origin` and (when non-empty)
 * matching `username` so Save/Update banners never overwrite unrelated accounts.
 */
/**
 * Finds the saved login a captured credential updates. When the username was
 * set by the page rather than typed by the user or filled by Dern
 * (`usernameFromUser` false), it may not choose between several logins for the
 * site: a page could otherwise send the user's password to another login.
 */
export function findMatchingExistingLogin(
  items: ItemDetail[],
  origin: string,
  username: string,
  usernameFromUser = true
): ItemDetail | null {
  const trimmedUser = username.trim().toLowerCase();
  const siteMatches = items.filter(
    (item) =>
      item.kind === "#Login" &&
      !item.archived &&
      matchesItemForOrigin(origin, {
        urls: item.urls,
        fields: item.fields,
        archived: item.archived
      })
  );
  if (siteMatches.length === 0) return null;
  if (!usernameFromUser && siteMatches.length > 1) return null;
  if (trimmedUser) {
    const exactUser = siteMatches.find(
      (i) => (i.fields.username ?? i.fields.email ?? "").trim().toLowerCase() === trimmedUser
    );
    if (exactUser) return exactUser;
    // Allow matching an existing login that currently has no username
    const blankUser = siteMatches.find(
      (i) => !(i.fields.username ?? i.fields.email ?? "").trim()
    );
    if (blankUser) return blankUser;
    return null;
  }
  return siteMatches.length === 1 ? (siteMatches[0] ?? null) : null;
}

function cloneSections(sections: CustomSection[]): CustomSection[] {
  return sections.map((sec) => ({
    title: sec.title,
    fields: sec.fields.map((f) => ({ ...f }))
  }));
}

function mergeUrlsNonDestructively(existingUrls: UrlBinding[], pageOrigin: string): UrlBinding[] {
  const cloned = existingUrls.map((u) => ({ ...u }));
  const alreadyCovered = cloned.some(
    (binding) => binding.mode !== "never" && matchesUrlBinding(pageOrigin, binding)
  );
  if (!alreadyCovered) {
    cloned.push({ url: pageOrigin, mode: "domain" });
  }
  return cloned;
}

/**
 * Non-destructively merges a newly submitted username/password/URL into an
 * existing matching item, preserving `totp`, `notes`, `tags`, `favorite`,
 * `archived`, custom fields, `sections` (including attached `#Passkey` sections),
 * and existing `urls` bindings.
 */
export function buildPutPayloadForSave(opts: {
  existing: ItemDetail | null;
  capture: CapturedCredential;
  customName?: string;
}): PutItemPayload {
  const { existing, capture, customName } = opts;
  const trimmedUser = capture.username.trim();
  const parsedOrigin = parseStrictPageOrigin(capture.origin)?.origin ?? capture.origin;

  if (!existing) {
    const fields: Record<string, string> = {
      password: capture.password,
      url: capture.url || parsedOrigin
    };
    if (trimmedUser) {
      fields.username = trimmedUser;
    }
    return {
      name: customName?.trim() || deriveDefaultLoginItemName(parsedOrigin, trimmedUser),
      kind: "#Login",
      fields,
      notes: null,
      tags: [],
      favorite: false,
      archived: false,
      urls: [{ url: parsedOrigin, mode: "domain" }],
      sections: []
    };
  }

  const nextFields: Record<string, string> = { ...existing.fields };
  if (trimmedUser) {
    nextFields.username = trimmedUser;
  }
  if (capture.password.length > 0) {
    nextFields.password = capture.password;
  }
  if (!nextFields.url || !nextFields.url.trim()) {
    nextFields.url = capture.url || parsedOrigin;
  }

  const baseUrls =
    existing.urls.length > 0
      ? existing.urls
      : existing.fields.url?.trim()
        ? [{ url: existing.fields.url.trim(), mode: "domain" as const }]
        : [];

  return {
    replaces: { itemId: existing.itemId, version: existing.version },
    name: existing.name,
    kind: existing.kind,
    fields: nextFields,
    notes: existing.notes,
    tags: [...existing.tags],
    favorite: existing.favorite,
    archived: existing.archived,
    urls: mergeUrlsNonDestructively(baseUrls, parsedOrigin),
    sections: cloneSections(existing.sections)
  };
}
