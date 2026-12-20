/**
 * When Dern's code runs on web pages.
 *
 * By default it runs on none. The extension holds only `activeTab`, so a page
 * gets Dern's content script only when the user acts in the popup, and then
 * only in that tab's top frame (`injectOnDemand`).
 *
 * Inline autofill, save prompts and passkey interception need Dern on every
 * page before the user acts. They are an opt-in: the user grants the optional
 * all-sites host permission from the popup, and only then are the content
 * scripts registered (`syncSiteAccess`). Removing the permission unregisters
 * them.
 */

/** The origins the optional host permission covers. */
export const ALL_SITES_ORIGINS = ["https://*/*", "http://localhost/*"];

/** The isolated-world content script: autofill, the in-page UI and the bridge. */
export const CONTENT_SCRIPT_FILE = "contentMain.js";
/** The page-world script that intercepts `navigator.credentials`. */
export const PAGE_WEBAUTHN_FILE = "pageWebAuthn.js";

export const CONTENT_SCRIPT_ID = "dern-content";
export const PAGE_WEBAUTHN_SCRIPT_ID = "dern-page-webauthn";

/** A registered content script, as `scripting.registerContentScripts` takes it. */
export interface RegisteredScript {
  id: string;
  matches: string[];
  js: string[];
  runAt: "document_start";
  allFrames: boolean;
  world?: "MAIN" | "ISOLATED";
  persistAcrossSessions?: boolean;
}

/** The slice of the `scripting` and `permissions` APIs this module uses. */
export interface SiteAccessApi {
  containsAllSites(): Promise<boolean>;
  registeredScriptIds(): Promise<string[]>;
  register(scripts: RegisteredScript[]): Promise<void>;
  unregister(ids: string[]): Promise<void>;
  injectTopFrame(tabId: number, file: string): Promise<void>;
}

/** The scripts registered while the all-sites permission is granted. */
export function allSitesScripts(): RegisteredScript[] {
  return [
    {
      id: PAGE_WEBAUTHN_SCRIPT_ID,
      matches: ALL_SITES_ORIGINS,
      js: [PAGE_WEBAUTHN_FILE],
      runAt: "document_start",
      allFrames: true,
      world: "MAIN",
      persistAcrossSessions: true
    },
    {
      id: CONTENT_SCRIPT_ID,
      matches: ALL_SITES_ORIGINS,
      js: [CONTENT_SCRIPT_FILE],
      runAt: "document_start",
      allFrames: true,
      persistAcrossSessions: true
    }
  ];
}

/**
 * Registers the all-sites scripts if the permission is granted, and removes
 * them if it is not. Safe to call any number of times.
 */
export async function syncSiteAccess(api: SiteAccessApi): Promise<"registered" | "unregistered"> {
  const granted = await api.containsAllSites();
  const ours = new Set([CONTENT_SCRIPT_ID, PAGE_WEBAUTHN_SCRIPT_ID]);
  const present = (await api.registeredScriptIds()).filter((id) => ours.has(id));
  if (granted) {
    const missing = allSitesScripts().filter((script) => !present.includes(script.id));
    if (missing.length > 0) await api.register(missing);
    return "registered";
  }
  if (present.length > 0) await api.unregister(present);
  return "unregistered";
}

/**
 * Puts the content script into `tabId`'s top frame for a fill the user just
 * asked for in the popup. `activeTab` allows this only after that gesture.
 * When the all-sites scripts are registered the page already has it, and the
 * script ignores a second injection.
 */
export async function injectOnDemand(api: SiteAccessApi, tabId: number): Promise<void> {
  await api.injectTopFrame(tabId, CONTENT_SCRIPT_FILE);
}

interface RawScripting {
  getRegisteredContentScripts?(filter?: { ids?: string[] }): Promise<{ id: string }[]>;
  registerContentScripts?(scripts: RegisteredScript[]): Promise<void>;
  unregisterContentScripts?(filter?: { ids?: string[] }): Promise<void>;
  executeScript?(injection: { target: { tabId: number; frameIds?: number[] }; files: string[] }): Promise<unknown>;
}

interface RawPermissions {
  contains?(permissions: { origins?: string[] }): Promise<boolean>;
}

/** Binds `SiteAccessApi` to the browser's `scripting` and `permissions` APIs. */
export function browserSiteAccess(raw: { scripting?: RawScripting; permissions?: RawPermissions }): SiteAccessApi {
  const scripting = raw.scripting;
  const permissions = raw.permissions;
  return {
    containsAllSites: async () =>
      permissions?.contains ? await permissions.contains({ origins: ALL_SITES_ORIGINS }) : false,
    registeredScriptIds: async () =>
      scripting?.getRegisteredContentScripts
        ? (await scripting.getRegisteredContentScripts()).map((script) => script.id)
        : [],
    register: async (scripts) => {
      if (!scripting?.registerContentScripts) throw new Error("scripting API unavailable");
      await scripting.registerContentScripts(scripts);
    },
    unregister: async (ids) => {
      if (!scripting?.unregisterContentScripts) return;
      await scripting.unregisterContentScripts({ ids });
    },
    injectTopFrame: async (tabId, file) => {
      if (!scripting?.executeScript) throw new Error("scripting API unavailable");
      await scripting.executeScript({ target: { tabId, frameIds: [0] }, files: [file] });
    }
  };
}
