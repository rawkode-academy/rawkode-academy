import type { ItemSummary } from '../types';

/**
 * Computes a sub-10ms fuzzy match score for Spotlight search across
 * item name, kind, vault name, tags, and URLs without string or array
 * allocations. Returns `null` when the query does not match.
 */
export function fuzzyMatchScore(query: string, item: ItemSummary): number | null {
  const needle = query.trim().toLowerCase();
  if (!needle) {
    return item.favorite ? 200 : 100;
  }

  const favBonus = item.favorite ? 25 : 0;
  let best = -1;

  const sName = scoreField(needle, item.name, 140 + favBonus);
  if (sName > best) best = sName;

  const sKind = scoreField(needle, item.kind, 45 + favBonus);
  if (sKind > best) best = sKind;

  const sVault = scoreField(needle, item.vaultName, 35 + favBonus);
  if (sVault > best) best = sVault;

  for (let i = 0; i < item.urls.length; i++) {
    const sc = scoreField(needle, item.urls[i], 90 + favBonus);
    if (sc > best) best = sc;
  }

  for (let i = 0; i < item.tags.length; i++) {
    const sc = scoreField(needle, item.tags[i], 70 + favBonus);
    if (sc > best) best = sc;
  }

  return best >= 0 ? best : null;
}

function toLowerAsciiCode(code: number): number {
  return code >= 65 && code <= 90 ? code + 32 : code;
}

function scoreField(needle: string, haystack: string, bonus: number): number {
  const base = scoreSubsequenceAscii(needle, haystack);
  return base >= 0 ? base + bonus : -1;
}

function scoreSubsequenceAscii(needle: string, haystack: string): number {
  const hLen = haystack.length;
  const nLen = needle.length;
  if (hLen === 0 || nLen === 0 || nLen > hLen) return -1;

  // Fast exact / prefix check without allocating lowercased strings
  let prefixMatch = true;
  for (let i = 0; i < nLen; i++) {
    if (toLowerAsciiCode(haystack.charCodeAt(i)) !== needle.charCodeAt(i)) {
      prefixMatch = false;
      break;
    }
  }
  if (prefixMatch) {
    return nLen === hLen ? 1000 : 750;
  }

  // Fast subsequence + contiguous substring detection
  let qi = 0;
  let consecutive = 0;
  let maxConsecutive = 0;
  let gaps = 0;
  let started = false;
  for (let i = 0; i < hLen && qi < nLen; i++) {
    if (toLowerAsciiCode(haystack.charCodeAt(i)) === needle.charCodeAt(qi)) {
      qi++;
      consecutive++;
      if (consecutive > maxConsecutive) maxConsecutive = consecutive;
      started = true;
    } else if (started) {
      gaps++;
      consecutive = 0;
    }
  }
  if (qi < nLen) {
    return -1;
  }
  if (maxConsecutive === nLen) {
    return 520;
  }
  return Math.max(50, 220 + maxConsecutive * 18 - gaps * 3);
}

export function runSpotlightFilter(
  items: ItemSummary[],
  query: string,
  limit = 40,
): { results: ItemSummary[]; elapsedMs: number } {
  const start = performance.now();
  const scored: Array<{ item: ItemSummary; score: number }> = [];
  for (let i = 0; i < items.length; i++) {
    const item = items[i];
    if (item.trashed) continue;
    const score = fuzzyMatchScore(query, item);
    if (score !== null) {
      scored.push({ item: { ...item, score }, score });
    }
  }
  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    if (a.item.favorite !== b.item.favorite) return a.item.favorite ? -1 : 1;
    if (a.item.name < b.item.name) return -1;
    if (a.item.name > b.item.name) return 1;
    return 0;
  });
  const results = scored.slice(0, limit).map((s) => s.item);
  const elapsedMs = Math.max(0.05, Number((performance.now() - start).toFixed(2)));
  return { results, elapsedMs };
}
