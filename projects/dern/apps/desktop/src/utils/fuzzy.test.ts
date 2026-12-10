import { describe, expect, it } from 'vitest';
import type { ItemSummary } from '../types';
import { runSpotlightFilter } from './fuzzy';

function makeItems(count: number): ItemSummary[] {
  const out: ItemSummary[] = [];
  for (let i = 0; i < count; i++) {
    out.push({
      vault: 'at:space/did:plc:test/academy.rawkode.dern.vault/v1',
      vaultName: i % 2 === 0 ? 'Personal' : 'Engineering',
      itemId: `id-${i}`,
      name: i === 777 ? 'Cloudflare Production Gateway' : `Service Credential ${i}`,
      kind: i % 3 === 0 ? '#Login' : '#ApiKey',
      tags: i === 777 ? ['cf', 'prod'] : ['tag'],
      urls: i === 777 ? ['https://dash.cloudflare.com'] : [`https://svc-${i}.example.com`],
      favorite: i === 777,
      archived: false,
      trashed: false,
      hasTotp: i % 4 === 0,
      hasPasskey: false,
      needsRotation: false,
      attachmentCount: 0,
      conflictCount: 0,
      updatedAt: 1700000000 + i,
      createdAt: 1700000000,
      deletedAt: null,
      score: null,
    });
  }
  return out;
}

describe('Spotlight fuzzy search', () => {
  it('filters 1,000 items in under 10ms and ranks exact/prefix matches first', () => {
    const items = makeItems(1000);
    // Warm up JIT once (as in an unlocked desktop session) before measuring steady-state keystroke latency.
    runSpotlightFilter(items, 'warm', 20);
    const { results, elapsedMs } = runSpotlightFilter(items, 'clflpro', 20);
    expect(elapsedMs).toBeLessThan(10);
    expect(results[0]?.name).toBe('Cloudflare Production Gateway');
  });

  it('excludes trashed items from Spotlight results', () => {
    const items = makeItems(10);
    items[0].trashed = true;
    items[0].name = 'Trashed Secret Target';
    const { results } = runSpotlightFilter(items, 'Trashed Secret', 20);
    expect(results).toHaveLength(0);
  });
});
