import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  ALL_SITES_ORIGINS,
  CONTENT_SCRIPT_FILE,
  CONTENT_SCRIPT_ID,
  PAGE_WEBAUTHN_FILE,
  PAGE_WEBAUTHN_SCRIPT_ID,
  type RegisteredScript,
  type SiteAccessApi,
  injectOnDemand,
  syncSiteAccess
} from "../src/background/siteAccess.js";

const manifest = JSON.parse(
  fs.readFileSync(path.resolve(import.meta.dirname, "../manifest.json"), "utf8")
) as Record<string, unknown>;

function fakeApi(granted: boolean) {
  const registered = new Map<string, RegisteredScript>();
  const injected: { tabId: number; file: string }[] = [];
  const api: SiteAccessApi = {
    containsAllSites: async () => granted,
    registeredScriptIds: async () => [...registered.keys(), "someone-elses-script"],
    register: async (scripts) => {
      for (const script of scripts) {
        if (registered.has(script.id)) throw new Error(`duplicate ${script.id}`);
        registered.set(script.id, script);
      }
    },
    unregister: async (ids) => {
      for (const id of ids) {
        if (!registered.delete(id)) throw new Error(`unknown ${id}`);
      }
    },
    injectTopFrame: async (tabId, file) => {
      injected.push({ tabId, file });
    }
  };
  return {
    api,
    registered,
    injected,
    setGranted(value: boolean) {
      granted = value;
    }
  };
}

describe("the default install", () => {
  it("runs no Dern script on any page until the user acts", () => {
    expect(manifest.content_scripts).toBeUndefined();
  });

  it("asks for no host access and no tabs access, so the prompt has no all-sites warning", () => {
    expect(manifest.host_permissions).toBeUndefined();
    expect(manifest.permissions).not.toContain("tabs");
    expect(manifest.permissions).toContain("activeTab");
    expect(manifest.optional_host_permissions).toEqual(ALL_SITES_ORIGINS);
  });

  it("serves the confirmation page only at a per-session URL", () => {
    const resources = manifest.web_accessible_resources as { resources: string[]; use_dynamic_url?: boolean }[];
    expect(resources).toHaveLength(1);
    expect(resources[0]?.resources).toEqual(["fillConfirm.html"]);
    expect(resources[0]?.use_dynamic_url).toBe(true);
  });
});

describe("syncSiteAccess", () => {
  it("registers nothing while the all-sites permission is not granted", async () => {
    const fake = fakeApi(false);
    await expect(syncSiteAccess(fake.api)).resolves.toBe("unregistered");
    expect(fake.registered.size).toBe(0);
  });

  it("registers the content script and the page-world passkey script once granted", async () => {
    const fake = fakeApi(true);
    await syncSiteAccess(fake.api);
    await syncSiteAccess(fake.api);
    expect([...fake.registered.keys()].sort()).toEqual([CONTENT_SCRIPT_ID, PAGE_WEBAUTHN_SCRIPT_ID].sort());
    const page = fake.registered.get(PAGE_WEBAUTHN_SCRIPT_ID)!;
    expect(page.js).toEqual([PAGE_WEBAUTHN_FILE]);
    expect(page.world).toBe("MAIN");
    expect(page.matches).toEqual(ALL_SITES_ORIGINS);
    expect(fake.registered.get(CONTENT_SCRIPT_ID)!.js).toEqual([CONTENT_SCRIPT_FILE]);
  });

  it("removes only its own scripts when the permission is taken away", async () => {
    const fake = fakeApi(true);
    await syncSiteAccess(fake.api);
    fake.setGranted(false);
    await expect(syncSiteAccess(fake.api)).resolves.toBe("unregistered");
    expect(fake.registered.size).toBe(0);
  });
});

describe("injectOnDemand", () => {
  it("injects only the isolated content script, into the top frame of the tab the user acted in", async () => {
    const fake = fakeApi(false);
    await injectOnDemand(fake.api, 42);
    expect(fake.injected).toEqual([{ tabId: 42, file: CONTENT_SCRIPT_FILE }]);
  });
});
