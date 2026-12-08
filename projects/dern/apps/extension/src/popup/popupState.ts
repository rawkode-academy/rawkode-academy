import { matchesItemForOrigin, parseStrictPageOrigin } from "../shared/origin.js";
import type { ItemSearchResult, SessionConnectionState } from "../shared/protocol.js";

export type PopupViewMode = "disconnected" | "pairing" | "locked" | "unlocked";

export function derivePopupViewMode(state: SessionConnectionState): PopupViewMode {
  if (!state.connected) return "disconnected";
  if (state.pairingRequired) return "pairing";
  if (!state.agentStatus?.unlocked) return "locked";
  return "unlocked";
}

export function formatSasCode(code: string | null): string {
  if (!code) return "--- ---";
  const clean = code.replace(/\s+/g, "");
  if (clean.length === 6) {
    return `${clean.slice(0, 3)} ${clean.slice(3)}`;
  }
  return clean;
}

export function partitionTabMatches(
  items: ItemSearchResult[],
  activeTabUrl: string | undefined
): {
  tabOrigin: string | null;
  idnWarning: string | null;
  matching: ItemSearchResult[];
  others: ItemSearchResult[];
} {
  const parsed = activeTabUrl ? parseStrictPageOrigin(activeTabUrl) : null;
  if (!parsed) {
    return { tabOrigin: null, idnWarning: null, matching: [], others: items };
  }
  const matching: ItemSearchResult[] = [];
  const others: ItemSearchResult[] = [];
  for (const item of items) {
    if (
      item.kind === "#Login" &&
      matchesItemForOrigin(parsed.hrefWithoutHash, {
        urls: item.urls,
        archived: item.archived,
        trashed: item.trashed
      })
    ) {
      matching.push(item);
    } else {
      others.push(item);
    }
  }
  return {
    tabOrigin: parsed.origin,
    idnWarning: parsed.idn.warning,
    matching,
    others
  };
}
