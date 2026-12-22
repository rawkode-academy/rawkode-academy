import React, { useCallback, useEffect, useState } from 'react';
import {
  Copy,
  Dices,
  Eye,
  EyeOff,
  History,
  KeyRound,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from 'lucide-react';
import type {
  ClipboardStatus,
  GeneratedSecret,
  GeneratorHistorySummary,
  GeneratorInput,
} from '../types';
import { formatRelativeTime } from '../utils/format';

interface GeneratorModalProps {
  open: boolean;
  onClose: () => void;
  onGenerateSecret: (
    request: GeneratorInput,
    domain?: string,
    recordInHistory?: boolean,
  ) => Promise<GeneratedSecret>;
  onCopySecret: (secret: string) => Promise<ClipboardStatus>;
  onListHistory: (limit?: number) => Promise<GeneratorHistorySummary[]>;
  onRevealHistoryEntry: (id: string) => Promise<string>;
  onCopyHistoryEntry: (id: string) => Promise<ClipboardStatus>;
  onClearHistory: () => Promise<void>;
  onApplySecret?: (value: string) => void;
}

type GeneratorPresetKind = 'password' | 'passphrase' | 'pin' | 'apiToken' | 'sshKey';

function levelBadgeClass(level: string): string {
  switch (level) {
    case 'strong':
      return 'emerald';
    case 'good':
      return 'info';
    case 'fair':
      return 'amber';
    default:
      return 'danger';
  }
}

export const GeneratorModal: React.FC<GeneratorModalProps> = ({
  open,
  onClose,
  onGenerateSecret,
  onCopySecret,
  onListHistory,
  onRevealHistoryEntry,
  onCopyHistoryEntry,
  onClearHistory,
  onApplySecret,
}) => {
  const [preset, setPreset] = useState<GeneratorPresetKind>('password');
  const [domainTag, setDomainTag] = useState('');

  // Password options
  const [pwLength, setPwLength] = useState(20);
  const [pwUpper, setPwUpper] = useState(true);
  const [pwLower, setPwLower] = useState(true);
  const [pwDigits, setPwDigits] = useState(true);
  const [pwSymbols, setPwSymbols] = useState(true);
  const [pwExcludeAmbiguous, setPwExcludeAmbiguous] = useState(true);

  // Passphrase options
  const [words, setWords] = useState(6);
  const [separator, setSeparator] = useState('-');
  const [caseStyle, setCaseStyle] = useState<'lower' | 'title' | 'upper' | 'randomWord'>('lower');
  const [includeNumber, setIncludeNumber] = useState(false);
  const [includeSymbol, setIncludeSymbol] = useState(false);

  // PIN options
  const [pinLength, setPinLength] = useState(6);
  const [avoidTrivial, setAvoidTrivial] = useState(true);

  // API Token options
  const [tokenFormat, setTokenFormat] = useState<'base64Url' | 'hex' | 'uuidV4'>('base64Url');
  const [tokenBytes, setTokenBytes] = useState(32);
  const [tokenPrefix, setTokenPrefix] = useState('dern_');

  // SSH Key options
  const [sshComment, setSshComment] = useState('alice@dern');
  const [sshAlgorithm, setSshAlgorithm] = useState<'ssh-ed25519' | 'ssh-mldsa44-ed25519' | 'ssh-rsa'>('ssh-ed25519');

  const [generated, setGenerated] = useState<GeneratedSecret | null>(null);
  const [showSshPrivate, setShowSshPrivate] = useState(false);
  const [history, setHistory] = useState<GeneratorHistorySummary[]>([]);
  const [revealedValues, setRevealedValues] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildRequest = useCallback((): GeneratorInput => {
    switch (preset) {
      case 'password':
        return {
          kind: 'password',
          length: pwLength,
          uppercase: pwUpper,
          lowercase: pwLower,
          digits: pwDigits,
          symbols: pwSymbols,
          excludeAmbiguous: pwExcludeAmbiguous,
        };
      case 'passphrase':
        return {
          kind: 'passphrase',
          words,
          separator,
          caseStyle,
          includeNumber,
          includeSymbol,
        };
      case 'pin':
        return {
          kind: 'pin',
          length: pinLength,
          avoidTrivial,
        };
      case 'apiToken':
        return {
          kind: 'apiToken',
          format: tokenFormat,
          byteLen: tokenBytes,
          prefix: tokenPrefix.trim() || null,
        };
      case 'sshKey':
        return {
          kind: 'sshKey',
          comment: sshComment,
          algorithm: sshAlgorithm,
        };
    }
  }, [
    preset,
    pwLength,
    pwUpper,
    pwLower,
    pwDigits,
    pwSymbols,
    pwExcludeAmbiguous,
    words,
    separator,
    caseStyle,
    includeNumber,
    includeSymbol,
    pinLength,
    avoidTrivial,
    tokenFormat,
    tokenBytes,
    tokenPrefix,
    sshComment,
    sshAlgorithm,
  ]);

  const refreshHistory = useCallback(async () => {
    try {
      const list = await onListHistory(20);
      setHistory(list);
    } catch {
      // Ignore if locked or unavailable
    }
  }, [onListHistory]);

  const runGenerate = useCallback(
    async (recordHistory: boolean) => {
      setBusy(true);
      setError(null);
      setShowSshPrivate(false);
      try {
        const res = await onGenerateSecret(buildRequest(), domainTag.trim() || undefined, recordHistory);
        setGenerated(res);
        if (recordHistory) {
          await refreshHistory();
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [buildRequest, domainTag, onGenerateSecret, refreshHistory],
  );

  useEffect(() => {
    if (!open) {
      setGenerated(null);
      setRevealedValues({});
      return;
    }
    void runGenerate(false);
    void refreshHistory();
  }, [open, preset]);

  if (!open) return null;

  async function run(action: () => Promise<unknown>) {
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleToggleRevealHistory(id: string) {
    if (id in revealedValues) {
      const next = { ...revealedValues };
      delete next[id];
      setRevealedValues(next);
      return;
    }
    const secret = await onRevealHistoryEntry(id);
    setRevealedValues((prev) => ({ ...prev, [id]: secret }));
  }

  async function handleClearHistory() {
    setBusy(true);
    try {
      await onClearHistory();
      setRevealedValues({});
      await refreshHistory();
    } finally {
      setBusy(false);
    }
  }

  const strengthPct = generated
    ? Math.min(100, Math.round(generated.strength.effectiveBits))
    : 0;

  return (
    <div className="modal-overlay" role="dialog" aria-label="Unified Secret Generator">
      <div className="modal-card" style={{ maxWidth: 740 }}>
        <div className="modal-header">
          <strong style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <Dices size={17} color="#10b981" />
            Unified Secret Generator
          </strong>
          <button
            type="button"
            className="btn btn-icon"
            onClick={onClose}
            aria-label="Close Generator"
          >
            <X size={15} />
          </button>
        </div>

        <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          {/* Preset selector */}
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            {(
              [
                ['password', 'Password'],
                ['passphrase', 'Diceware Passphrase'],
                ['pin', 'PIN'],
                ['apiToken', 'API Token'],
                ['sshKey', 'SSH Key'],
              ] as Array<[GeneratorPresetKind, string]>
            ).map(([k, label]) => (
              <button
                key={k}
                type="button"
                className={`btn btn-sm ${preset === k ? 'btn-primary' : ''}`}
                onClick={() => setPreset(k)}
              >
                {label}
              </button>
            ))}
          </div>

          {error && (
            <div
              role="alert"
              style={{
                padding: '8px 10px',
                borderRadius: 8,
                background: 'var(--danger-dim)',
                border: '1px solid rgba(239, 68, 68, 0.45)',
                color: '#fca5a5',
              }}
            >
              {error}
            </div>
          )}

          {/* Output box + Live Strength Meter */}
          <div className="card" style={{ marginBottom: 0 }}>
            {generated?.kind === 'sshKey' ? (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                <div style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                  Public Key (<span className="mono">{generated.fingerprint}</span>)
                </div>
                <div className="code-editor mono" style={{ minHeight: 54, padding: 10, wordBreak: 'break-all' }}>
                  {generated.publicValue}
                </div>
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <span style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                    OpenSSH Private Key PEM
                  </span>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => setShowSshPrivate((prev) => !prev)}
                  >
                    {showSshPrivate ? <EyeOff size={12} /> : <Eye size={12} />}
                    {showSshPrivate ? 'Mask Private Key' : 'Reveal Private Key'}
                  </button>
                </div>
                <div className="code-editor mono" style={{ minHeight: 72, padding: 10 }}>
                  {showSshPrivate
                    ? generated.value
                    : '-----BEGIN OPENSSH PRIVATE KEY-----\n•••••••••••• (masked — copy concealed or reveal) ••••••••••••\n-----END OPENSSH PRIVATE KEY-----'}
                </div>
              </div>
            ) : (
              <div
                aria-label="Generated Secret Output"
                className="mono"
                style={{
                  background: 'var(--bg-input)',
                  border: '1px solid var(--border-strong)',
                  borderRadius: 8,
                  padding: '12px 14px',
                  fontSize: 15,
                  wordBreak: 'break-all',
                  color: '#34d399',
                  marginBottom: 10,
                }}
              >
                {generated?.value ?? '...'}
              </div>
            )}

            {generated && (
              <div style={{ marginTop: 8 }}>
                <div
                  style={{
                    height: 6,
                    borderRadius: 999,
                    background: 'var(--bg-input)',
                    overflow: 'hidden',
                    marginBottom: 8,
                  }}
                >
                  <div
                    style={{
                      width: `${strengthPct}%`,
                      height: '100%',
                      background:
                        generated.strength.level === 'strong'
                          ? '#10b981'
                          : generated.strength.level === 'good'
                            ? '#38bdf8'
                            : generated.strength.level === 'fair'
                              ? '#f59e0b'
                              : '#ef4444',
                      transition: 'width 0.15s ease',
                    }}
                  />
                </div>
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
                  <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
                    <span className={`pill ${levelBadgeClass(generated.strength.level)}`}>
                      <ShieldCheck size={12} />
                      {generated.strength.level.toUpperCase()}
                    </span>
                    <span className="pill mono">
                      {Math.round(generated.strength.effectiveBits)} effective bits
                    </span>
                    <span className="pill mono">
                      pool {generated.strength.poolSize}
                    </span>
                  </div>

                  <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => void runGenerate(true)}
                    >
                      <RefreshCw size={13} />
                      Generate &amp; Save History
                    </button>
                    <button
                      type="button"
                      className="btn btn-primary btn-sm"
                      onClick={() => generated && void run(() => onCopySecret(generated.value))}
                    >
                      <Copy size={13} />
                      Copy Concealed
                    </button>
                    {onApplySecret && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => {
                          if (generated) {
                            onApplySecret(generated.value);
                            onClose();
                          }
                        }}
                      >
                        <KeyRound size={13} />
                        Use Secret
                      </button>
                    )}
                  </div>
                </div>
              </div>
            )}
          </div>

          {/* Preset Controls */}
          <div className="card" style={{ marginBottom: 0 }}>
            <div className="grid-2" style={{ marginBottom: 10 }}>
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                  Optional Domain / Label (for 30-day history)
                </label>
                <input
                  type="text"
                  className="input"
                  placeholder="github.com"
                  value={domainTag}
                  onChange={(e) => setDomainTag(e.target.value)}
                />
              </div>
              <div style={{ display: 'flex', alignItems: 'flex-end' }}>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={busy}
                  onClick={() => void runGenerate(false)}
                >
                  <RefreshCw size={13} />
                  Preview Regenerate
                </button>
              </div>
            </div>

            {preset === 'password' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <div>
                  <label style={{ fontSize: 12 }}>
                    Length: <strong className="mono">{pwLength}</strong> characters
                  </label>
                  <input
                    aria-label="Password Length"
                    type="range"
                    min={8}
                    max={64}
                    value={pwLength}
                    onChange={(e) => setPwLength(Number(e.target.value))}
                    style={{ width: '100%' }}
                  />
                </div>
                <div style={{ display: 'flex', gap: 14, flexWrap: 'wrap' }}>
                  <label><input type="checkbox" checked={pwUpper} onChange={(e) => setPwUpper(e.target.checked)} /> Uppercase (A-Z)</label>
                  <label><input type="checkbox" checked={pwLower} onChange={(e) => setPwLower(e.target.checked)} /> Lowercase (a-z)</label>
                  <label><input type="checkbox" checked={pwDigits} onChange={(e) => setPwDigits(e.target.checked)} /> Digits (0-9)</label>
                  <label><input type="checkbox" checked={pwSymbols} onChange={(e) => setPwSymbols(e.target.checked)} /> Symbols</label>
                  <label><input type="checkbox" checked={pwExcludeAmbiguous} onChange={(e) => setPwExcludeAmbiguous(e.target.checked)} /> Exclude Ambiguous (0O1lI)</label>
                </div>
              </div>
            )}

            {preset === 'passphrase' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <div className="grid-2">
                  <div>
                    <label style={{ fontSize: 12 }}>
                      EFF Words: <strong className="mono">{words}</strong>
                    </label>
                    <input
                      aria-label="Passphrase Words"
                      type="range"
                      min={3}
                      max={12}
                      value={words}
                      onChange={(e) => setWords(Number(e.target.value))}
                      style={{ width: '100%' }}
                    />
                  </div>
                  <div>
                    <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                      Separator &amp; Casing
                    </label>
                    <div style={{ display: 'flex', gap: 6 }}>
                      <select
                        aria-label="Passphrase Separator"
                        className="select"
                        value={separator}
                        onChange={(e) => setSeparator(e.target.value)}
                      >
                        <option value="-">Hyphen (-)</option>
                        <option value=" ">Space ( )</option>
                        <option value=".">Dot (.)</option>
                        <option value="_">Underscore (_)</option>
                      </select>
                      <select
                        aria-label="Passphrase Case"
                        className="select"
                        value={caseStyle}
                        onChange={(e) =>
                          setCaseStyle(e.target.value as 'lower' | 'title' | 'upper' | 'randomWord')
                        }
                      >
                        <option value="lower">lowercase</option>
                        <option value="title">TitleCase</option>
                        <option value="upper">UPPERCASE</option>
                        <option value="randomWord">RandomWord</option>
                      </select>
                    </div>
                  </div>
                </div>
                <div style={{ display: 'flex', gap: 16 }}>
                  <label><input type="checkbox" checked={includeNumber} onChange={(e) => setIncludeNumber(e.target.checked)} /> Include Digit</label>
                  <label><input type="checkbox" checked={includeSymbol} onChange={(e) => setIncludeSymbol(e.target.checked)} /> Include Symbol</label>
                </div>
              </div>
            )}

            {preset === 'pin' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <div>
                  <label style={{ fontSize: 12 }}>
                    PIN Digits: <strong className="mono">{pinLength}</strong>
                  </label>
                  <input
                    aria-label="PIN Length"
                    type="range"
                    min={4}
                    max={16}
                    value={pinLength}
                    onChange={(e) => setPinLength(Number(e.target.value))}
                    style={{ width: '100%' }}
                  />
                </div>
                <label>
                  <input
                    type="checkbox"
                    checked={avoidTrivial}
                    onChange={(e) => setAvoidTrivial(e.target.checked)}
                  />{' '}
                  Avoid trivial sequences &amp; repeats (0000, 1234, 9876)
                </label>
              </div>
            )}

            {preset === 'apiToken' && (
              <div className="grid-2">
                <div>
                  <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                    Token Format
                  </label>
                  <select
                    aria-label="Token Format"
                    className="select"
                    value={tokenFormat}
                    onChange={(e) => setTokenFormat(e.target.value as 'base64Url' | 'hex' | 'uuidV4')}
                  >
                    <option value="base64Url">Base64URL</option>
                    <option value="hex">Hexadecimal</option>
                    <option value="uuidV4">UUID v4</option>
                  </select>
                </div>
                <div>
                  <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                    Prefix &amp; Random Bytes ({tokenBytes}B)
                  </label>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <input
                      type="text"
                      className="input mono"
                      placeholder="dern_"
                      value={tokenPrefix}
                      onChange={(e) => setTokenPrefix(e.target.value)}
                    />
                    {tokenFormat !== 'uuidV4' && (
                      <input
                        aria-label="Token Bytes"
                        type="number"
                        className="input mono"
                        min={16}
                        max={64}
                        value={tokenBytes}
                        onChange={(e) => setTokenBytes(Number(e.target.value))}
                        style={{ width: 90 }}
                      />
                    )}
                  </div>
                </div>
              </div>
            )}

            {preset === 'sshKey' && (
              <div className="grid-2">
                <div>
                  <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                    SSH Key Algorithm
                  </label>
                  <select
                    aria-label="SSH Key Algorithm"
                    className="select mono"
                    value={sshAlgorithm}
                    onChange={(e) => {
                      const next = e.target.value as 'ssh-ed25519' | 'ssh-mldsa44-ed25519' | 'ssh-rsa';
                      setSshAlgorithm(next);
                      setBusy(true);
                      setError(null);
                      void onGenerateSecret(
                        { kind: 'sshKey', comment: sshComment, algorithm: next },
                        domainTag.trim() || undefined,
                        false,
                      )
                        .then((res) => setGenerated(res))
                        .catch((err) => setError(err instanceof Error ? err.message : String(err)))
                        .finally(() => setBusy(false));
                    }}
                  >
                    <option value="ssh-ed25519">ssh-ed25519 (Ed25519)</option>
                    <option value="ssh-mldsa44-ed25519">ssh-mldsa44-ed25519 (Post-Quantum Hybrid)</option>
                    <option value="ssh-rsa">ssh-rsa (Deferred — no-rsa)</option>
                  </select>
                </div>
                <div>
                  <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                    SSH Key Comment
                  </label>
                  <input
                    type="text"
                    className="input mono"
                    value={sshComment}
                    onChange={(e) => setSshComment(e.target.value)}
                  />
                </div>
              </div>
            )}
          </div>

          {/* Encrypted 30-Day History */}
          <div className="card" style={{ marginBottom: 0 }}>
            <div className="card-header">
              <div className="card-title" style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                <History size={14} />
                Encrypted 30-Day Generator History ({history.length})
              </div>
              {history.length > 0 && (
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  disabled={busy}
                  onClick={() => void run(() => handleClearHistory())}
                >
                  <Trash2 size={12} />
                  Clear History
                </button>
              )}
            </div>

            {history.length === 0 ? (
              <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                Click <strong>Generate &amp; Save History</strong> to record secrets locally inside encrypted Turso storage (masked by default).
              </div>
            ) : (
              history.map((entry) => {
                const revealed = revealedValues[entry.id];
                return (
                  <div key={entry.id} className="field-row">
                    <div style={{ flex: 1, minWidth: 0 }}>
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                        <span className="pill mono">{entry.kind}</span>
                        {entry.domain && <span className="pill info">{entry.domain}</span>}
                        <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                          {entry.valueLen} chars · {formatRelativeTime(entry.createdAt)}
                        </span>
                      </div>
                      <div className="mono" style={{ marginTop: 4, fontSize: 12, wordBreak: 'break-all' }}>
                        {revealed ?? entry.maskedPreview}
                      </div>
                    </div>
                    <div style={{ display: 'flex', gap: 6 }}>
                      <button
                        type="button"
                        className="btn btn-sm"
                        aria-label={`Reveal history ${entry.id}`}
                        onClick={() => void run(() => handleToggleRevealHistory(entry.id))}
                      >
                        {revealed ? <EyeOff size={12} /> : <Eye size={12} />}
                        {revealed ? 'Hide' : 'Reveal'}
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        aria-label={`Copy history ${entry.id}`}
                        onClick={() => void run(() => onCopyHistoryEntry(entry.id))}
                      >
                        <Copy size={12} />
                        Copy
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
