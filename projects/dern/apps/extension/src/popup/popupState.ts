import { matchesItemForOrigin, parseStrictPageOrigin } from "../shared/origin.js";
import type { GeneratorStrength } from "../shared/passwordGen.js";
import type { ItemSearchResult, SessionConnectionState } from "../shared/protocol.js";
import {
  evaluateItemWatchtowerRisks,
  type TabWatchtowerRiskSummary,
  type WatchtowerItemRisk
} from "../shared/watchtower.js";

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

export function formatStrengthSummary(strength: GeneratorStrength): {
  label: string;
  badgeClass: string;
  fillPercent: number;
} {
  const bits = Math.round(strength.effectiveBits);
  const title = strength.level.charAt(0).toUpperCase() + strength.level.slice(1);
  return {
    label: `${title} • ${bits} bits`,
    badgeClass: `pill pill-${strength.level}`,
    fillPercent: Math.max(8, Math.min(100, strength.score))
  };
}

export function buildItemRiskMap(
  tabSummary: TabWatchtowerRiskSummary | null,
  items: ItemSearchResult[]
): Map<string, WatchtowerItemRisk> {
  const map = new Map<string, WatchtowerItemRisk>();
  if (tabSummary) {
    for (const entry of tabSummary.flaggedItems) {
      map.set(`${entry.vault}:${entry.itemId}`, entry);
    }
  }
  for (const item of items) {
    const key = `${item.vault}:${item.itemId}`;
    if (map.has(key)) continue;
    const fallback = evaluateItemWatchtowerRisks(item, null);
    if (fallback) {
      map.set(key, fallback);
    }
  }
  return map;
}

export function formatWatchtowerBannerText(summary: TabWatchtowerRiskSummary | null): string | null {
  if (!summary || summary.flaggedItems.length === 0) return null;
  return summary.headline;
}
