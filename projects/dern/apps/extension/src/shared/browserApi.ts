/**
 * Cross-browser WebExtension API adapter (Chrome, Edge, Firefox, Safari MV3).
 * Uses `globalThis.browser` when available (Firefox/Safari Promise-based API)
 * and falls back cleanly to `globalThis.chrome`.
 */

export interface NativePortLike {
  name: string;
  postMessage(message: unknown): void;
  disconnect(): void;
  onMessage: {
    addListener(cb: (msg: unknown) => void): void;
    removeListener(cb: (msg: unknown) => void): void;
  };
  onDisconnect: {
    addListener(cb: () => void): void;
    removeListener(cb: () => void): void;
  };
}

export interface StorageAreaLike {
  get(keys?: string | string[] | Record<string, unknown> | null): Promise<Record<string, unknown>>;
  set(items: Record<string, unknown>): Promise<void>;
  remove(keys: string | string[]): Promise<void>;
}

export interface BrowserApi {
  runtime: {
    id?: string;
    getURL(path: string): string;
    connectNative(application: string): NativePortLike;
    sendMessage<T = unknown>(message: unknown): Promise<T>;
    onMessage: {
      addListener(
        cb: (
          message: unknown,
          sender: chrome.runtime.MessageSender,
          sendResponse: (response?: unknown) => void
        ) => boolean | void | Promise<unknown>
      ): void;
    };
    onInstalled?: {
      addListener(cb: () => void): void;
    };
    onStartup?: {
      addListener(cb: () => void): void;
    };
    lastError?: { message?: string };
  };
  tabs?: {
    query(queryInfo: chrome.tabs.QueryInfo): Promise<chrome.tabs.Tab[]>;
    sendMessage<T = unknown>(
      tabId: number,
      message: unknown,
      options?: chrome.tabs.MessageSendOptions
    ): Promise<T>;
  };
  alarms?: {
    create(name: string, alarmInfo: chrome.alarms.AlarmCreateInfo): Promise<void> | void;
    onAlarm: {
      addListener(cb: (alarm: chrome.alarms.Alarm) => void): void;
    };
  };
  storage?: {
    local: StorageAreaLike;
  };
}

function getRawExtensionGlobal(): Record<string, unknown> | undefined {
  const g = globalThis as unknown as {
    browser?: Record<string, unknown>;
    chrome?: Record<string, unknown>;
  };
  return g.browser ?? g.chrome;
}

export function getBrowserApi(): BrowserApi {
  const raw = getRawExtensionGlobal();
  if (!raw) {
    throw new Error("WebExtension runtime API (browser/chrome) is unavailable");
  }
  const rt = raw.runtime as BrowserApi["runtime"];
  const tabsRaw = raw.tabs as
    | {
        query?: (q: chrome.tabs.QueryInfo, cb?: (tabs: chrome.tabs.Tab[]) => void) => unknown;
        sendMessage?: (
          tabId: number,
          msg: unknown,
          opts?: chrome.tabs.MessageSendOptions | ((resp: unknown) => void),
          cb?: (resp: unknown) => void
        ) => unknown;
      }
    | undefined;
  const storageRaw = raw.storage as
    | {
        local?: {
          get: (k?: unknown, cb?: (res: Record<string, unknown>) => void) => unknown;
          set: (items: Record<string, unknown>, cb?: () => void) => unknown;
          remove: (keys: string | string[], cb?: () => void) => unknown;
        };
      }
    | undefined;

  const promisifyStorage = (area: NonNullable<NonNullable<typeof storageRaw>["local"]>): StorageAreaLike => ({
    get(keys) {
      if (area.get.length <= 1) {
        return Promise.resolve(area.get(keys ?? null) as Promise<Record<string, unknown>>);
      }
      return new Promise((resolve, reject) => {
        area.get(keys ?? null, (res) => {
          const err = rt.lastError;
          if (err?.message) reject(new Error(err.message));
          else resolve(res ?? {});
        });
      });
    },
    set(items) {
      if (area.set.length <= 1) {
        return Promise.resolve(area.set(items) as Promise<void>);
      }
      return new Promise((resolve, reject) => {
        area.set(items, () => {
          const err = rt.lastError;
          if (err?.message) reject(new Error(err.message));
          else resolve();
        });
      });
    },
    remove(keys) {
      if (area.remove.length <= 1) {
        return Promise.resolve(area.remove(keys) as Promise<void>);
      }
      return new Promise((resolve, reject) => {
        area.remove(keys, () => {
          const err = rt.lastError;
          if (err?.message) reject(new Error(err.message));
          else resolve();
        });
      });
    }
  });

  return {
    runtime: {
      id: rt.id,
      getURL: (p) => rt.getURL(p),
      connectNative: (app) => rt.connectNative(app),
      sendMessage: <T = unknown>(msg: unknown): Promise<T> => {
        const res = rt.sendMessage(msg) as unknown;
        if (res && typeof (res as Promise<T>).then === "function") {
          return res as Promise<T>;
        }
        return new Promise<T>((resolve, reject) => {
          (
            rt.sendMessage as unknown as (
              m: unknown,
              cb: (reply: T) => void
            ) => void
          )(msg, (reply) => {
            const err = rt.lastError;
            if (err?.message) reject(new Error(err.message));
            else resolve(reply);
          });
        });
      },
      onMessage: rt.onMessage,
      onInstalled: rt.onInstalled,
      onStartup: rt.onStartup,
      get lastError() {
        return rt.lastError;
      }
    },
    tabs: tabsRaw
      ? {
          query(q) {
            const res = tabsRaw.query?.(q);
            if (res && typeof (res as Promise<chrome.tabs.Tab[]>).then === "function") {
              return res as Promise<chrome.tabs.Tab[]>;
            }
            return new Promise((resolve, reject) => {
              tabsRaw.query?.(q, (tabs) => {
                const err = rt.lastError;
                if (err?.message) reject(new Error(err.message));
                else resolve(tabs ?? []);
              });
            });
          },
          sendMessage<T = unknown>(
            tabId: number,
            msg: unknown,
            opts?: chrome.tabs.MessageSendOptions
          ): Promise<T> {
            const res = opts
              ? tabsRaw.sendMessage?.(tabId, msg, opts)
              : tabsRaw.sendMessage?.(tabId, msg);
            if (res && typeof (res as Promise<T>).then === "function") {
              return res as Promise<T>;
            }
            return new Promise<T>((resolve, reject) => {
              const cb = (reply: unknown) => {
                const err = rt.lastError;
                if (err?.message) reject(new Error(err.message));
                else resolve(reply as T);
              };
              if (opts) tabsRaw.sendMessage?.(tabId, msg, opts, cb);
              else tabsRaw.sendMessage?.(tabId, msg, cb);
            });
          }
        }
      : undefined,
    alarms: raw.alarms as BrowserApi["alarms"],
    storage: storageRaw?.local ? { local: promisifyStorage(storageRaw.local) } : undefined
  };
}

/**
 * Resolves the canonical Native Messaging caller origin matching `dern-agent`'s
 * `resolve_caller_origin_from_args` / `normalize_extension_origin`:
 * - Chromium (`chrome-extension://<32-char-id>/`): `chrome-extension://<id>/`
 * - Firefox (`moz-extension://<uuid>/`): `runtime.id` (e.g. `dern@rawkode.academy`),
 *   matching Firefox's `argv[2]` extension ID passed to `dern-nmh`.
 */
export function resolveExtensionOrigin(runtime: Pick<BrowserApi["runtime"], "id" | "getURL">): string {
  const url = runtime.getURL("");
  if (url.startsWith("chrome-extension://")) {
    return url.endsWith("/") ? url : `${url}/`;
  }
  if (url.startsWith("moz-extension://")) {
    if (runtime.id && runtime.id.trim().length > 0) {
      return runtime.id.trim().toLowerCase();
    }
    return url.endsWith("/") ? url : `${url}/`;
  }
  if (runtime.id && runtime.id.includes("@")) {
    return runtime.id.trim().toLowerCase();
  }
  return url.endsWith("/") ? url : `${url}/`;
}
