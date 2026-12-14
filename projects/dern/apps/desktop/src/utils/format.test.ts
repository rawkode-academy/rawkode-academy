import { describe, expect, it } from 'vitest';
import { formatProtectorLabel } from './format';

describe('formatProtectorLabel', () => {
  it('names the Windows protector for what it is, not Windows Hello', () => {
    const label = formatProtectorLabel('windowsDpapi');
    expect(label).toContain('DPAPI');
    expect(label).not.toMatch(/hello/i);
  });
});
