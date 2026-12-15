import { describe, expect, it } from 'vitest';
import { isPairingFinished, isPairingUnsuccessful } from './pairing';

describe('isPairingFinished', () => {
  it('stops polling once a pairing is done, failed or cancelled by a lock', () => {
    expect(isPairingFinished('Done')).toBe(true);
    expect(isPairingFinished('Failed')).toBe(true);
    expect(isPairingFinished('Cancelled')).toBe(true);
  });

  it('keeps polling while a pairing is in progress', () => {
    expect(isPairingFinished('AwaitingHello')).toBe(false);
    expect(isPairingFinished('AwaitingApproval')).toBe(false);
  });
});

describe('isPairingUnsuccessful', () => {
  it('treats a cancelled pairing like a failed one', () => {
    expect(isPairingUnsuccessful('Failed')).toBe(true);
    expect(isPairingUnsuccessful('Cancelled')).toBe(true);
    expect(isPairingUnsuccessful('Done')).toBe(false);
    expect(isPairingUnsuccessful('AwaitingApproval')).toBe(false);
  });
});
