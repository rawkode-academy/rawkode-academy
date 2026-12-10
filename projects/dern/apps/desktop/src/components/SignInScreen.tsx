import React, { useEffect, useState } from 'react';
import {
  ArrowLeft,
  CheckCircle2,
  ExternalLink,
  KeyRound,
  Link2,
  PlusCircle,
  QrCode,
  RefreshCw,
  ShieldCheck,
  XCircle,
} from 'lucide-react';
import type { DesktopApi } from '../api/client';
import type {
  DesktopStatus,
  OnboardingInitResult,
  PairingSession,
  SignInSession,
} from '../types';

interface SignInScreenProps {
  api: DesktopApi;
  status: DesktopStatus;
  onComplete: () => Promise<void>;
  onBackToUnlock?: () => void;
}

type OnboardingTab = 'pair' | 'recover' | 'create';
type RecoverMode = 'twoSecret' | 'recoveryKit';

export const SignInScreen: React.FC<SignInScreenProps> = ({
  api,
  status,
  onComplete,
  onBackToUnlock,
}) => {
  // Step 1: ATProto OAuth
  const [handle, setHandle] = useState('');
  const [showAdvancedEndpoints, setShowAdvancedEndpoints] = useState(false);
  const [plcUrl, setPlcUrl] = useState('');
  const [pdsUrl, setPdsUrl] = useState('');
  const [signInSession, setSignInSession] = useState<SignInSession | null>(null);
  const [showManualCallback, setShowManualCallback] = useState(false);
  const [callbackInput, setCallbackInput] = useState('');

  // Step 2: Enrol / Recover / Create
  const [activeTab, setActiveTab] = useState<OnboardingTab>('create');
  const [deviceName, setDeviceName] = useState('Dern Desktop');

  // Pair tab state
  const [pairPassphrase, setPairPassphrase] = useState('');
  const [pairPassphraseConfirm, setPairPassphraseConfirm] = useState('');
  const [pairTicket, setPairTicket] = useState('');
  const [pairingSession, setPairingSession] = useState<PairingSession | null>(null);

  // Recover tab state
  const [recoverMode, setRecoverMode] = useState<RecoverMode>('twoSecret');
  const [recoverMasterPw, setRecoverMasterPw] = useState('');
  const [recoverSecretKey, setRecoverSecretKey] = useState('');
  const [recoverKit, setRecoverKit] = useState('');
  const [recoverKeyringPw, setRecoverKeyringPw] = useState('');
  const [recoverKeyringPwConfirm, setRecoverKeyringPwConfirm] = useState('');

  // Create Account (2SKD) tab state
  const [createMasterPw, setCreateMasterPw] = useState('');
  const [createMasterPwConfirm, setCreateMasterPwConfirm] = useState('');
  const [initResult, setInitResult] = useState<OnboardingInitResult | null>(null);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Poll OAuth loopback status while awaiting browser approval.
  useEffect(() => {
    if (!signInSession || signInSession.state !== 'awaitingCallback') {
      return;
    }
    let cancelled = false;
    const timer = setInterval(() => {
      void (async () => {
        try {
          const next = await api.signInStatus(signInSession.sessionId);
          if (cancelled) return;
          setSignInSession(next);
          if (next.state === 'authenticated') {
            setActiveTab(next.accountExists ? 'pair' : 'create');
            setError(null);
          } else if (next.state === 'failed') {
            setError(next.error ?? 'ATProto OAuth sign-in failed.');
          }
        } catch (err) {
          if (!cancelled) {
            setError(err instanceof Error ? err.message : String(err));
          }
        }
      })();
    }, 500);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [api, signInSession]);

  // Poll QR pairing status while pairing is in progress.
  useEffect(() => {
    if (!pairingSession || pairingSession.state === 'Done' || pairingSession.state === 'Failed') {
      return;
    }
    let cancelled = false;
    const timer = setInterval(() => {
      void (async () => {
        try {
          const next = await api.pairingStatus(pairingSession.sessionId);
          if (cancelled) return;
          setPairingSession(next);
          if (next.state === 'Done') {
            await onComplete();
          } else if (next.state === 'Failed') {
            setError(next.error ?? 'Device pairing failed.');
          }
        } catch (err) {
          if (!cancelled) {
            setError(err instanceof Error ? err.message : String(err));
          }
        }
      })();
    }, 500);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [api, onComplete, pairingSession]);

  async function handleStartSignIn(e: React.FormEvent) {
    e.preventDefault();
    if (!handle.trim()) {
      setError('Enter your ATProto handle or DID.');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const sess = await api.startOauthSignIn(
        handle.trim(),
        plcUrl.trim() || undefined,
        pdsUrl.trim() || undefined,
      );
      setSignInSession(sess);
      if (sess.state === 'authenticated') {
        setActiveTab(sess.accountExists ? 'pair' : 'create');
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleReopenBrowser() {
    if (!signInSession?.authUrl) return;
    setError(null);
    try {
      await api.openExternalUrl(signInSession.authUrl);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleSubmitManualCallback(e: React.FormEvent) {
    e.preventDefault();
    if (!signInSession || !callbackInput.trim()) return;
    setBusy(true);
    setError(null);
    const pasted = callbackInput.trim();
    try {
      const next = await api.submitOauthCallback(signInSession.sessionId, pasted);
      setCallbackInput('');
      setSignInSession(next);
      if (next.state === 'authenticated') {
        setActiveTab(next.accountExists ? 'pair' : 'create');
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleCancelSignIn() {
    if (!signInSession) return;
    setBusy(true);
    setError(null);
    try {
      await api.cancelOauthSignIn(signInSession.sessionId);
      setSignInSession(null);
      setCallbackInput('');
      setShowManualCallback(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleStartPairing(e: React.FormEvent) {
    e.preventDefault();
    if (!signInSession) return;
    if (!deviceName.trim()) {
      setError('Enter a device name.');
      return;
    }
    if (pairPassphrase.length < 8) {
      setError('Local keyring passphrase must be at least 8 characters.');
      return;
    }
    if (pairPassphrase !== pairPassphraseConfirm) {
      setError('Keyring passphrases do not match.');
      return;
    }
    setBusy(true);
    setError(null);
    const enteredPass = pairPassphrase;
    const enteredTicket = pairTicket.trim() || undefined;
    // Clear secrets from React state immediately before crossing IPC.
    setPairPassphrase('');
    setPairPassphraseConfirm('');
    setPairTicket('');
    try {
      const session = await api.onboardingStartPairing({
        signInSessionId: signInSession.sessionId,
        deviceName: deviceName.trim(),
        keyringPassphrase: enteredPass,
        ticket: enteredTicket,
      });
      setPairingSession(session);
      if (session.state === 'Done') {
        await onComplete();
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRespondPairing(approved: boolean) {
    if (!pairingSession) return;
    setBusy(true);
    setError(null);
    try {
      const next = await api.respondPairing(pairingSession.sessionId, approved);
      setPairingSession(next);
      if (next.state === 'Done') {
        await onComplete();
      } else if (next.state === 'Failed') {
        setError(next.error ?? 'Pairing rejected or failed.');
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRecoverSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!signInSession) return;
    if (!deviceName.trim()) {
      setError('Enter a device name.');
      return;
    }
    if (recoverMode === 'twoSecret') {
      if (!recoverMasterPw || !recoverSecretKey.trim()) {
        setError('Enter both your Master Password and DERN-A1 Secret Key.');
        return;
      }
      if (recoverKeyringPw && recoverKeyringPw !== recoverKeyringPwConfirm) {
        setError('Local keyring passphrases do not match.');
        return;
      }
    } else {
      if (!recoverKit.trim()) {
        setError('Enter your DERN Recovery Kit.');
        return;
      }
      if (recoverKeyringPw.length < 8) {
        setError('Local keyring passphrase must be at least 8 characters.');
        return;
      }
      if (recoverKeyringPw !== recoverKeyringPwConfirm) {
        setError('Local keyring passphrases do not match.');
        return;
      }
    }

    setBusy(true);
    setError(null);
    const mp = recoverMasterPw;
    const sk = recoverSecretKey.trim();
    const rk = recoverKit.trim();
    const kp = recoverKeyringPw;
    // Clear secret values from React state immediately before crossing IPC.
    setRecoverMasterPw('');
    setRecoverSecretKey('');
    setRecoverKit('');
    setRecoverKeyringPw('');
    setRecoverKeyringPwConfirm('');
    try {
      await api.onboardingRecover({
        signInSessionId: signInSession.sessionId,
        mode: recoverMode,
        deviceName: deviceName.trim(),
        masterPassword: recoverMode === 'twoSecret' ? mp : undefined,
        secretKey: recoverMode === 'twoSecret' ? sk : undefined,
        recoveryKit: recoverMode === 'recoveryKit' ? rk : undefined,
        keyringPassphrase: kp || undefined,
      });
      await onComplete();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleCreateSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!signInSession) return;
    if (!deviceName.trim()) {
      setError('Enter a device name.');
      return;
    }
    if (createMasterPw.length < 8) {
      setError('Master Password must be at least 8 characters.');
      return;
    }
    if (createMasterPw !== createMasterPwConfirm) {
      setError('Master Passwords do not match.');
      return;
    }

    setBusy(true);
    setError(null);
    const mp = createMasterPw;
    // Clear secret values from React state immediately before crossing IPC.
    setCreateMasterPw('');
    setCreateMasterPwConfirm('');
    try {
      const result = await api.onboardingInit2skd({
        signInSessionId: signInSession.sessionId,
        deviceName: deviceName.trim(),
        masterPassword: mp,
      });
      setInitResult(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  function resetToHandleStep() {
    setSignInSession(null);
    setPairingSession(null);
    setInitResult(null);
    setCallbackInput('');
    setShowManualCallback(false);
    setError(null);
  }

  return (
    <div className="unlock-backdrop">
      <div className="unlock-card signin-card">
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 12,
            marginBottom: 14,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
            <div className="brand-badge" style={{ width: 38, height: 38, fontSize: 16 }}>
              <ShieldCheck size={20} />
            </div>
            <div>
              <div style={{ fontSize: 18, fontWeight: 700 }}>Sign in to Dern</div>
              <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                Post-Quantum Secrets Manager &amp; ATProto Spaces
              </div>
            </div>
          </div>

          {status.keyringExists && onBackToUnlock && !initResult && (
            <button
              type="button"
              className="btn btn-sm"
              onClick={onBackToUnlock}
              disabled={busy}
            >
              <ArrowLeft size={13} />
              Back to Unlock
            </button>
          )}
        </div>

        {/* Account created summary (Emergency Kit PDF saved in Rust) */}
        {initResult && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <span className="pill emerald">
                <CheckCircle2 size={12} />
                Account Created — Emergency Kit Saved
              </span>
            </div>
            <div
              style={{
                background: 'var(--bg-elevated)',
                border: '1px solid var(--border)',
                borderRadius: 10,
                padding: 12,
                display: 'flex',
                flexDirection: 'column',
                gap: 8,
              }}
            >
              <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                Your 2SKD Emergency Kit PDF (containing your <span className="mono">DERN-A1</span>{' '}
                Secret Key and recovery QR) was saved directly by Rust with{' '}
                <span className="mono">0600</span> permissions:
              </div>
              <div className="mono" style={{ fontSize: 11, wordBreak: 'break-all', color: '#6ee7b7' }}>
                {initResult.emergencyKit.savedPath ?? 'Saved in Dern home directory'}
              </div>
              <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                Trust Anchor
              </div>
              <div className="mono" style={{ fontSize: 11, wordBreak: 'break-all' }}>
                {initResult.trustAnchor}
              </div>
            </div>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => void onComplete()}
              style={{ width: '100%', padding: '9px 14px' }}
            >
              Continue to Vaults
            </button>
          </div>
        )}

        {/* Step 1: Enter handle & complete ATProto OAuth */}
        {!initResult && (!signInSession || signInSession.state !== 'authenticated') && (
          <>
            {!signInSession || signInSession.state === 'failed' || signInSession.state === 'cancelled' ? (
              <form onSubmit={handleStartSignIn} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <label
                  htmlFor="signin-handle"
                  style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}
                >
                  ATProto Handle or DID
                </label>
                <input
                  id="signin-handle"
                  type="text"
                  className="input"
                  autoFocus
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  placeholder="you.bsky.social or did:plc:..."
                  value={handle}
                  onChange={(e) => setHandle(e.target.value)}
                  disabled={busy}
                />

                <div>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => setShowAdvancedEndpoints((v) => !v)}
                  >
                    {showAdvancedEndpoints ? 'Hide Custom PLC / PDS' : 'Custom PLC / PDS URL'}
                  </button>
                </div>

                {showAdvancedEndpoints && (
                  <div
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 8,
                      padding: 10,
                      borderRadius: 8,
                      background: 'var(--bg-input)',
                      border: '1px solid var(--border)',
                    }}
                  >
                    <label htmlFor="signin-plc" style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                      PLC Directory URL (optional)
                    </label>
                    <input
                      id="signin-plc"
                      type="text"
                      className="input"
                      placeholder="https://plc.directory"
                      value={plcUrl}
                      onChange={(e) => setPlcUrl(e.target.value)}
                      disabled={busy}
                    />
                    <label htmlFor="signin-pds" style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                      PDS Endpoint URL (optional)
                    </label>
                    <input
                      id="signin-pds"
                      type="text"
                      className="input"
                      placeholder="https://bsky.social"
                      value={pdsUrl}
                      onChange={(e) => setPdsUrl(e.target.value)}
                      disabled={busy}
                    />
                  </div>
                )}

                <button
                  type="submit"
                  className="btn btn-primary"
                  disabled={busy}
                  style={{ width: '100%', padding: '9px 14px', marginTop: 4 }}
                >
                  <Link2 size={14} />
                  {busy ? 'Resolving & Opening Browser...' : 'Sign in with ATProto'}
                </button>
              </form>
            ) : (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <span className="pill amber">
                    <RefreshCw size={11} />
                    Waiting for browser approval...
                  </span>
                  {signInSession.did && (
                    <span className="pill mono">{signInSession.did}</span>
                  )}
                </div>

                <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  Approve Dern in your browser for{' '}
                  <strong style={{ color: 'var(--text-primary)' }}>@{signInSession.handle}</strong>.
                  Once approved, the loopback callback will advance this screen automatically.
                </div>

                {signInSession.authUrl && (
                  <div
                    style={{
                      background: 'var(--bg-input)',
                      border: '1px solid var(--border)',
                      borderRadius: 8,
                      padding: 10,
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 8,
                    }}
                  >
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        onClick={() => void handleReopenBrowser()}
                      >
                        <ExternalLink size={13} />
                        Open in Browser
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => setShowManualCallback((v) => !v)}
                      >
                        {showManualCallback ? 'Hide Manual Callback' : 'Paste callback URL manually'}
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => void handleCancelSignIn()}
                        disabled={busy}
                      >
                        Cancel
                      </button>
                    </div>
                    <div
                      className="mono"
                      style={{
                        fontSize: 10,
                        color: 'var(--text-muted)',
                        wordBreak: 'break-all',
                        userSelect: 'all',
                      }}
                    >
                      {signInSession.authUrl}
                    </div>
                  </div>
                )}

                {showManualCallback && (
                  <form
                    onSubmit={handleSubmitManualCallback}
                    style={{ display: 'flex', flexDirection: 'column', gap: 8 }}
                  >
                    <label
                      htmlFor="oauth-callback-url"
                      style={{ fontSize: 11, color: 'var(--text-secondary)' }}
                    >
                      Redirect URL from browser address bar
                    </label>
                    <input
                      id="oauth-callback-url"
                      type="text"
                      className="input mono"
                      placeholder="http://127.0.0.1:.../callback?code=...&state=..."
                      value={callbackInput}
                      onChange={(e) => setCallbackInput(e.target.value)}
                      disabled={busy}
                    />
                    <button type="submit" className="btn btn-sm" disabled={busy || !callbackInput.trim()}>
                      Complete Sign-In
                    </button>
                  </form>
                )}
              </div>
            )}
          </>
        )}

        {/* Step 2: Authenticated with ATProto — Enrol Desktop Device */}
        {!initResult && signInSession?.state === 'authenticated' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div
              style={{
                background: 'var(--bg-elevated)',
                border: '1px solid var(--border)',
                borderRadius: 10,
                padding: '10px 12px',
                display: 'flex',
                flexDirection: 'column',
                gap: 6,
              }}
            >
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <div>
                  <strong style={{ fontSize: 13 }}>@{signInSession.handle}</strong>
                  {signInSession.did && (
                    <div className="mono" style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                      {signInSession.did}
                    </div>
                  )}
                </div>
                <button type="button" className="btn btn-sm" onClick={resetToHandleStep} disabled={busy}>
                  Switch Account
                </button>
              </div>
              <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                {signInSession.accountExists ? (
                  <span className="pill info">
                    Existing Dern account found
                    {signInSession.activeDeviceCount !== null
                      ? ` (${signInSession.activeDeviceCount} device${signInSession.activeDeviceCount === 1 ? '' : 's'})`
                      : ''}
                  </span>
                ) : (
                  <span className="pill emerald">New Dern account — ready to initialize</span>
                )}
                {signInSession.rootFingerprint && (
                  <span className="pill mono">
                    Root {signInSession.rootFingerprint.slice(0, 12)}…
                  </span>
                )}
              </div>
            </div>

            {!pairingSession && (
              <div className="signin-tabs" role="tablist" aria-label="Onboarding Method">
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'pair'}
                  className={`signin-tab ${activeTab === 'pair' ? 'active' : ''}`}
                  onClick={() => {
                    setActiveTab('pair');
                    setError(null);
                  }}
                >
                  Pair Device
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'recover'}
                  className={`signin-tab ${activeTab === 'recover' ? 'active' : ''}`}
                  onClick={() => {
                    setActiveTab('recover');
                    setError(null);
                  }}
                >
                  Recover
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'create'}
                  className={`signin-tab ${activeTab === 'create' ? 'active' : ''}`}
                  onClick={() => {
                    setActiveTab('create');
                    setError(null);
                  }}
                >
                  Create Account
                </button>
              </div>
            )}

            {/* Tab: Pair Device */}
            {activeTab === 'pair' && !pairingSession && (
              <form onSubmit={handleStartPairing} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <label htmlFor="pair-device-name" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Device Name
                </label>
                <input
                  id="pair-device-name"
                  type="text"
                  className="input"
                  value={deviceName}
                  onChange={(e) => setDeviceName(e.target.value)}
                  disabled={busy}
                />

                <label htmlFor="pair-keyring-pass" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Local Keyring Passphrase (min 8 chars)
                </label>
                <input
                  id="pair-keyring-pass"
                  type="password"
                  className="input"
                  placeholder="Create a passphrase for this device..."
                  value={pairPassphrase}
                  onChange={(e) => setPairPassphrase(e.target.value)}
                  disabled={busy}
                />

                <label htmlFor="pair-keyring-pass-confirm" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Confirm Keyring Passphrase
                </label>
                <input
                  id="pair-keyring-pass-confirm"
                  type="password"
                  className="input"
                  placeholder="Re-enter passphrase..."
                  value={pairPassphraseConfirm}
                  onChange={(e) => setPairPassphraseConfirm(e.target.value)}
                  disabled={busy}
                />

                <label htmlFor="pair-ticket" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Pairing Ticket (optional — leave blank to show QR code)
                </label>
                <input
                  id="pair-ticket"
                  type="text"
                  className="input mono"
                  placeholder="dernpair:..."
                  value={pairTicket}
                  onChange={(e) => setPairTicket(e.target.value)}
                  disabled={busy}
                />

                <button
                  type="submit"
                  className="btn btn-primary"
                  disabled={busy}
                  style={{ width: '100%', padding: '9px 14px', marginTop: 4 }}
                >
                  <QrCode size={14} />
                  {busy ? 'Starting Pairing...' : 'Start Device Pairing'}
                </button>
              </form>
            )}

            {/* Active Pairing QR / SAS view */}
            {activeTab === 'pair' && pairingSession && (
              <div
                style={{
                  background: 'var(--bg-elevated)',
                  border: '1px solid var(--border)',
                  borderRadius: 10,
                  padding: 12,
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 10,
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <span className="pill info">DEVICE PAIRING</span>
                  <span
                    className={`pill ${
                      pairingSession.state === 'Done'
                        ? 'emerald'
                        : pairingSession.state === 'Failed'
                          ? 'danger'
                          : 'amber'
                    }`}
                  >
                    {pairingSession.state}
                  </span>
                </div>

                {pairingSession.qrSvg && (
                  <div style={{ display: 'flex', gap: 12, alignItems: 'center', flexWrap: 'wrap' }}>
                    <div
                      className="qr-frame"
                      aria-label="Onboarding Pairing QR Code"
                      dangerouslySetInnerHTML={{ __html: pairingSession.qrSvg }}
                    />
                    {pairingSession.ticket && (
                      <div style={{ flex: 1, minWidth: 160 }}>
                        <div style={{ fontSize: 11, color: 'var(--text-muted)', marginBottom: 4 }}>
                          Scan or run <span className="mono">dern device add -</span> on an enrolled device:
                        </div>
                        <div className="mono" style={{ fontSize: 11, wordBreak: 'break-all', userSelect: 'all' }}>
                          {pairingSession.ticket}
                        </div>
                      </div>
                    )}
                  </div>
                )}

                {pairingSession.sasCode && pairingSession.state === 'AwaitingApproval' && (
                  <div
                    style={{
                      padding: 10,
                      borderRadius: 8,
                      background: 'var(--amber-dim)',
                      border: '1px solid rgba(245, 158, 11, 0.45)',
                    }}
                  >
                    <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 4 }}>
                      Confirm 8-digit SAS code on your enrolled device:
                    </div>
                    <div className="mono" style={{ fontSize: 20, fontWeight: 700, letterSpacing: '0.12em', marginBottom: 8 }}>
                      {pairingSession.sasCode}
                    </div>
                    <div style={{ display: 'flex', gap: 8 }}>
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        disabled={busy}
                        onClick={() => void handleRespondPairing(true)}
                      >
                        <CheckCircle2 size={13} />
                        Approve &amp; Enrol
                      </button>
                      <button
                        type="button"
                        className="btn btn-danger btn-sm"
                        disabled={busy}
                        onClick={() => void handleRespondPairing(false)}
                      >
                        <XCircle size={13} />
                        Reject
                      </button>
                    </div>
                  </div>
                )}

                {pairingSession.state === 'Failed' && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setPairingSession(null);
                      setError(null);
                    }}
                  >
                    Try Pairing Again
                  </button>
                )}
              </div>
            )}

            {/* Tab: Recover Account */}
            {activeTab === 'recover' && (
              <form onSubmit={handleRecoverSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <div style={{ display: 'flex', gap: 8 }}>
                  <button
                    type="button"
                    className={`btn btn-sm ${recoverMode === 'twoSecret' ? 'btn-primary' : ''}`}
                    onClick={() => setRecoverMode('twoSecret')}
                  >
                    2SKD (Password + Secret Key)
                  </button>
                  <button
                    type="button"
                    className={`btn btn-sm ${recoverMode === 'recoveryKit' ? 'btn-primary' : ''}`}
                    onClick={() => setRecoverMode('recoveryKit')}
                  >
                    Legacy Recovery Kit
                  </button>
                </div>

                <label htmlFor="recover-device-name" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Device Name
                </label>
                <input
                  id="recover-device-name"
                  type="text"
                  className="input"
                  value={deviceName}
                  onChange={(e) => setDeviceName(e.target.value)}
                  disabled={busy}
                />

                {recoverMode === 'twoSecret' ? (
                  <>
                    <label htmlFor="recover-master-pw" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      2SKD Master Password
                    </label>
                    <input
                      id="recover-master-pw"
                      type="password"
                      className="input"
                      placeholder="Enter your 2SKD Master Password..."
                      value={recoverMasterPw}
                      onChange={(e) => setRecoverMasterPw(e.target.value)}
                      disabled={busy}
                    />
                    <label htmlFor="recover-secret-key" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      DERN-A1 Secret Key
                    </label>
                    <input
                      id="recover-secret-key"
                      type="password"
                      className="input mono"
                      placeholder="DERN-A1-..."
                      value={recoverSecretKey}
                      onChange={(e) => setRecoverSecretKey(e.target.value)}
                      disabled={busy}
                    />
                  </>
                ) : (
                  <>
                    <label htmlFor="recover-kit" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      Recovery Kit
                    </label>
                    <input
                      id="recover-kit"
                      type="password"
                      className="input mono"
                      placeholder="DERN-..."
                      value={recoverKit}
                      onChange={(e) => setRecoverKit(e.target.value)}
                      disabled={busy}
                    />
                  </>
                )}

                <label htmlFor="recover-keyring-pw" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  {recoverMode === 'twoSecret'
                    ? 'Local Keyring Passphrase (optional, defaults to Master Password)'
                    : 'Local Keyring Passphrase (min 8 chars)'}
                </label>
                <input
                  id="recover-keyring-pw"
                  type="password"
                  className="input"
                  placeholder={recoverMode === 'twoSecret' ? 'Optional local passphrase...' : 'Create local passphrase...'}
                  value={recoverKeyringPw}
                  onChange={(e) => setRecoverKeyringPw(e.target.value)}
                  disabled={busy}
                />

                {(recoverMode === 'recoveryKit' || recoverKeyringPw.length > 0) && (
                  <>
                    <label htmlFor="recover-keyring-pw-confirm" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      Confirm Local Keyring Passphrase
                    </label>
                    <input
                      id="recover-keyring-pw-confirm"
                      type="password"
                      className="input"
                      placeholder="Re-enter local passphrase..."
                      value={recoverKeyringPwConfirm}
                      onChange={(e) => setRecoverKeyringPwConfirm(e.target.value)}
                      disabled={busy}
                    />
                  </>
                )}

                <button
                  type="submit"
                  className="btn btn-primary"
                  disabled={busy}
                  style={{ width: '100%', padding: '9px 14px', marginTop: 4 }}
                >
                  <KeyRound size={14} />
                  {busy ? 'Recovering Account...' : 'Recover & Unlock'}
                </button>
              </form>
            )}

            {/* Tab: Create New 2SKD Account */}
            {activeTab === 'create' && (
              <form onSubmit={handleCreateSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <label htmlFor="create-device-name" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Device Name
                </label>
                <input
                  id="create-device-name"
                  type="text"
                  className="input"
                  value={deviceName}
                  onChange={(e) => setDeviceName(e.target.value)}
                  disabled={busy}
                />

                <label htmlFor="create-master-pw" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Master Password (min 8 chars)
                </label>
                <input
                  id="create-master-pw"
                  type="password"
                  className="input"
                  placeholder="Choose a strong Master Password..."
                  value={createMasterPw}
                  onChange={(e) => setCreateMasterPw(e.target.value)}
                  disabled={busy}
                />

                <label htmlFor="create-master-pw-confirm" style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  Confirm Master Password
                </label>
                <input
                  id="create-master-pw-confirm"
                  type="password"
                  className="input"
                  placeholder="Re-enter Master Password..."
                  value={createMasterPwConfirm}
                  onChange={(e) => setCreateMasterPwConfirm(e.target.value)}
                  disabled={busy}
                />

                <button
                  type="submit"
                  className="btn btn-primary"
                  disabled={busy}
                  style={{ width: '100%', padding: '9px 14px', marginTop: 4 }}
                >
                  <PlusCircle size={14} />
                  {busy ? 'Initializing 2SKD Account...' : 'Create 2SKD Account'}
                </button>
              </form>
            )}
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
      </div>
    </div>
  );
};
