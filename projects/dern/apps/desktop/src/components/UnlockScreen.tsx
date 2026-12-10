import React, { useState } from 'react';
import { Fingerprint, KeyRound, Lock, ShieldCheck, Usb } from 'lucide-react';
import type { DesktopStatus, ProtectorKind, UnlockInput } from '../types';
import { formatLockReason, formatProtectorLabel } from '../utils/format';

interface UnlockScreenProps {
  status: DesktopStatus;
  onUnlock: (input: UnlockInput, profileDid?: string) => Promise<void>;
  onOpenSignIn?: () => void;
}

export const UnlockScreen: React.FC<UnlockScreenProps> = ({ status, onUnlock, onOpenSignIn }) => {
  const [passphrase, setPassphrase] = useState('');
  const [selectedProtector, setSelectedProtector] = useState<ProtectorKind>('passphrase');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const osProtectors = status.availableProtectors.filter((p) => p !== 'passphrase');

  async function handlePassphraseSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!passphrase.trim()) {
      setError('Enter your passphrase to unlock the keyring.');
      return;
    }
    setBusy(true);
    setError(null);
    const entered = passphrase;
    // Clear passphrase from React state immediately before crossing IPC.
    setPassphrase('');
    try {
      await onUnlock({ kind: 'passphrase', passphrase: entered });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleSystemProtector(protector: ProtectorKind) {
    setBusy(true);
    setError(null);
    setSelectedProtector(protector);
    try {
      await onUnlock({ kind: 'systemProtector', protector });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  function protectorIcon(kind: ProtectorKind) {
    switch (kind) {
      case 'touchId':
      case 'windowsHello':
        return <Fingerprint size={15} />;
      case 'fido2':
        return <Usb size={15} />;
      default:
        return <KeyRound size={15} />;
    }
  }

  return (
    <div className="unlock-backdrop">
      <div className="unlock-card">
        <div style={{ display: 'flex', alignItems: 'center', gap: 12, marginBottom: 14 }}>
          <div className="brand-badge" style={{ width: 38, height: 38, fontSize: 16 }}>
            <ShieldCheck size={20} />
          </div>
          <div>
            <div style={{ fontSize: 18, fontWeight: 700 }}>Dern Desktop</div>
            <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
              Post-Quantum Secrets Manager &amp; Authorization Host
            </div>
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 16, flexWrap: 'wrap' }}>
          <span className="pill amber">
            <Lock size={11} />
            {formatLockReason(status.lastLockReason)}
          </span>
          {status.sealedScheme && (
            <span className="pill mono">{status.sealedScheme}</span>
          )}
        </div>

        <form onSubmit={handlePassphraseSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <label htmlFor="unlock-passphrase" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
            Master Passphrase
          </label>
          <input
            id="unlock-passphrase"
            type="password"
            className="input"
            autoFocus
            placeholder="Enter keyring passphrase..."
            value={passphrase}
            onChange={(e) => setPassphrase(e.target.value)}
            disabled={busy}
          />
          <button
            type="submit"
            className="btn btn-primary"
            disabled={busy}
            style={{ width: '100%', padding: '9px 14px' }}
          >
            {busy && selectedProtector === 'passphrase' ? 'Unlocking...' : 'Unlock with Passphrase'}
          </button>
        </form>

        {osProtectors.length > 0 && (
          <div style={{ marginTop: 18, paddingTop: 16, borderTop: '1px solid var(--border)' }}>
            <div style={{ fontSize: 11, fontWeight: 600, color: 'var(--text-muted)', marginBottom: 8, textTransform: 'uppercase', letterSpacing: '0.06em' }}>
              OS &amp; Hardware Protectors
            </div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
              {osProtectors.map((prot) => (
                <button
                  key={prot}
                  type="button"
                  className="btn btn-sm"
                  disabled={busy}
                  onClick={() => handleSystemProtector(prot)}
                >
                  {protectorIcon(prot)}
                  {formatProtectorLabel(prot)}
                </button>
              ))}
            </div>
          </div>
        )}

        {error && (
          <div
            role="alert"
            style={{
              marginTop: 14,
              padding: '8px 10px',
              borderRadius: 8,
              background: 'var(--danger-dim)',
              border: '1px solid rgba(239, 68, 68, 0.4)',
              color: '#fca5a5',
              fontSize: 12,
            }}
          >
            {error}
          </div>
        )}

        <div style={{ marginTop: 14, fontSize: 11, color: 'var(--text-muted)' }}>
          Zero raw vault keys, device private keys, or 2SKD secrets ever leave Rust memory.
        </div>

        {onOpenSignIn && (
          <div style={{ marginTop: 12, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
            <button
              type="button"
              className="btn btn-sm"
              style={{ width: '100%' }}
              disabled={busy}
              onClick={onOpenSignIn}
            >
              Sign in or add another account
            </button>
          </div>
        )}
      </div>
    </div>
  );
};
