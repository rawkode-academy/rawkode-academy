import type { LockReason, ProtectorKind } from '../types';

export function formatRelativeTime(unixSecs: number): string {
  if (!unixSecs) return '—';
  const now = Math.floor(Date.now() / 1000);
  const diff = now - unixSecs;
  if (diff < 0) {
    const ahead = Math.abs(diff);
    if (ahead < 60) return `in ${ahead}s`;
    if (ahead < 3600) return `in ${Math.floor(ahead / 60)}m`;
    if (ahead < 86400) return `in ${Math.floor(ahead / 3600)}h`;
    return `in ${Math.floor(ahead / 86400)}d`;
  }
  if (diff < 60) return `${diff}s ago`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return new Date(unixSecs * 1000).toLocaleDateString();
}

export function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const mins = Math.floor(s / 60);
  const rem = s % 60;
  return `${mins}:${rem.toString().padStart(2, '0')}`;
}

/**
 * The message to show for a failed unlock. The backend refuses an unlock
 * while the wrong-secret wait runs with `too many unlock attempts; try again
 * in <seconds>s`; that becomes a sentence with the wait as minutes and
 * seconds. Every other error is shown as the backend wrote it.
 */
export function formatUnlockError(err: unknown): string {
  const message = err instanceof Error ? err.message : String(err);
  const wait = /too many unlock attempts; try again in (\d+)s/.exec(message);
  if (wait) {
    return `Too many wrong attempts. Wait ${formatDuration(Number(wait[1]))} before you try again.`;
  }
  return message;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function formatTotpCode(code: string): string {
  if (code.length === 6) {
    return `${code.slice(0, 3)} ${code.slice(3)}`;
  }
  if (code.length === 8) {
    return `${code.slice(0, 4)} ${code.slice(4)}`;
  }
  return code;
}

export function formatProtectorLabel(kind: ProtectorKind): string {
  switch (kind) {
    case 'passphrase':
      return 'Master Passphrase';
    case 'touchId':
      return 'Touch ID';
    case 'windowsDpapi':
      // DPAPI asks for no Windows Hello or presence check, so do not claim one.
      return 'Windows Account (DPAPI)';
    case 'secretService':
      return 'Secret Service';
    case 'fido2':
      return 'FIDO2 Key';
  }
}

export function formatLockReason(reason: LockReason | null): string {
  switch (reason) {
    case 'manual':
      return 'Locked manually';
    case 'idleTimeout':
      return 'Auto-locked after idle timeout';
    case 'sleepJump':
      return 'Auto-locked after system sleep';
    case 'osSleep':
      return 'Locked on OS suspend';
    case 'osScreenLock':
      return 'Locked on screen lock';
    case 'shutdown':
      return 'Session ended on shutdown';
    case null:
      return 'Session locked';
  }
}

export function isSafeLaunchUrl(raw: string): boolean {
  try {
    const u = new URL(raw.trim());
    if (u.protocol === 'https:') return true;
    if (u.protocol === 'http:') {
      return u.hostname === 'localhost' || u.hostname === '127.0.0.1';
    }
    return false;
  } catch {
    return false;
  }
}

export function estimatePasswordEntropyBits(password: string): number {
  if (!password) return 0;
  let pool = 0;
  if (/[a-z]/.test(password)) pool += 26;
  if (/[A-Z]/.test(password)) pool += 26;
  if (/[0-9]/.test(password)) pool += 10;
  if (/[^a-zA-Z0-9]/.test(password)) pool += 32;
  if (pool === 0) return 0;
  return Math.round(password.length * Math.log2(pool));
}
