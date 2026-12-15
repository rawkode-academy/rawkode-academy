import { describe, expect, it } from 'vitest';
import { formatProtectorLabel, formatUnlockError } from './format';

describe('formatProtectorLabel', () => {
  it('names the Windows protector for what it is, not Windows Hello', () => {
    const label = formatProtectorLabel('windowsDpapi');
    expect(label).toContain('DPAPI');
    expect(label).not.toMatch(/hello/i);
  });
});

describe('formatUnlockError', () => {
  it('turns the backend wrong-secret wait into a sentence', () => {
    expect(formatUnlockError('too many unlock attempts; try again in 90s')).toBe(
      'Too many wrong attempts. Wait 1:30 before you try again.',
    );
  });

  it('shows every other error as the backend wrote it', () => {
    expect(formatUnlockError(new Error('vault is locked'))).toBe('vault is locked');
    expect(formatUnlockError('unauthorized: wrong passphrase')).toBe('unauthorized: wrong passphrase');
  });
});
