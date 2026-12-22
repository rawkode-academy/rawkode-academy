import React, { useEffect, useMemo, useState } from 'react';
import {
  Check,
  Clock,
  Copy,
  Dices,
  ExternalLink,
  KeyRound,
  RefreshCw,
  Search,
  Star,
  X,
} from 'lucide-react';
import type { ClipboardStatus, ItemSummary } from '../types';
import { estimatePasswordEntropyBits, isSafeLaunchUrl } from '../utils/format';
import { runSpotlightFilter } from '../utils/fuzzy';

interface SpotlightModalProps {
  open: boolean;
  items: ItemSummary[];
  onClose: () => void;
  onSelectItem: (item: ItemSummary) => void;
  onCopyField: (vault: string, itemId: string, scope: string, key: string) => Promise<ClipboardStatus>;
  onGeneratePassword: (length: number, symbols: boolean) => Promise<string>;
  onCopyGeneratedPassword: (password: string) => Promise<ClipboardStatus>;
  onLaunchUrl: (url: string) => Promise<void>;
  onOpenFullGenerator?: () => void;
}

export const SpotlightModal: React.FC<SpotlightModalProps> = ({
  open,
  items,
  onClose,
  onSelectItem,
  onCopyField,
  onGeneratePassword,
  onCopyGeneratedPassword,
  onLaunchUrl,
  onOpenFullGenerator,
}) => {
  const [tab, setTab] = useState<'search' | 'generator'>('search');
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  // Quick Password Generator state
  const [pwLength, setPwLength] = useState(24);
  const [pwSymbols, setPwSymbols] = useState(true);
  const [generatedPw, setGeneratedPw] = useState('');
  const [pwCopied, setPwCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const { results, elapsedMs } = useMemo(
    () => runSpotlightFilter(items, query, 30),
    [items, query],
  );

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  useEffect(() => {
    if (!open) {
      setQuery('');
      setGeneratedPw('');
      setPwCopied(false);
      setError(null);
      return;
    }
    if (tab === 'generator' && !generatedPw) {
      void onGeneratePassword(pwLength, pwSymbols).then(setGeneratedPw);
    }
  }, [open, tab, generatedPw, pwLength, pwSymbols, onGeneratePassword]);

  if (!open) return null;

  async function handleCopyQuick(e: React.MouseEvent, item: ItemSummary, scope: string, key: string) {
    e.stopPropagation();
    setError(null);
    try {
      await onCopyField(item.vault, item.itemId, scope, key);
    } catch (err) {
      setError(`Nothing was copied: ${err instanceof Error ? err.message : String(err)}`);
      return;
    }
    setCopiedId(`${item.itemId}:${key}`);
    setTimeout(() => setCopiedId(null), 1500);
  }

  function handleKeyDown(e: React.KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
      return;
    }
    if (tab !== 'search' || results.length === 0) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActiveIndex((prev) => (prev + 1) % results.length);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActiveIndex((prev) => (prev - 1 + results.length) % results.length);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const target = results[activeIndex];
      if (target) {
        onSelectItem(target);
        onClose();
      }
    }
  }

  async function regenerate() {
    setPwCopied(false);
    const next = await onGeneratePassword(pwLength, pwSymbols);
    setGeneratedPw(next);
  }

  return (
    <div
      className="modal-overlay"
      role="dialog"
      aria-label="Quick Access Spotlight"
      onClick={onClose}
      onKeyDown={handleKeyDown}
    >
      <div className="modal-card" style={{ maxWidth: 660 }} onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <button
              type="button"
              className={`btn btn-sm ${tab === 'search' ? 'btn-primary' : ''}`}
              onClick={() => setTab('search')}
            >
              <Search size={13} />
              Spotlight Search
            </button>
            <button
              type="button"
              className={`btn btn-sm ${tab === 'generator' ? 'btn-primary' : ''}`}
              onClick={() => setTab('generator')}
            >
              <Dices size={13} />
              Password Generator
            </button>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            {tab === 'search' && (
              <span className="pill emerald mono">{elapsedMs.toFixed(2)} ms</span>
            )}
            <button type="button" className="btn btn-icon" onClick={onClose} aria-label="Close Spotlight">
              <X size={15} />
            </button>
          </div>
        </div>

        {error && (
          <div role="alert" style={{ padding: '8px 16px', color: '#fca5a5', background: 'var(--danger-dim)' }}>
            {error}
          </div>
        )}

        {tab === 'search' ? (
          <>
            <div style={{ padding: '12px 16px', borderBottom: '1px solid var(--border)' }}>
              <div style={{ position: 'relative', display: 'flex', alignItems: 'center' }}>
                <Search
                  size={16}
                  style={{ position: 'absolute', left: 11, color: 'var(--text-muted)' }}
                />
                <input
                  type="text"
                  autoFocus
                  className="input"
                  style={{ paddingLeft: 34, fontSize: 14 }}
                  placeholder="Fuzzy search across all accounts & vaults (items, URLs, tags)..."
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
              </div>
            </div>

            <div className="modal-body" style={{ padding: 8, maxHeight: 380 }}>
              {results.length === 0 ? (
                <div style={{ padding: 28, textAlign: 'center', color: 'var(--text-muted)' }}>
                  No matching items found.
                </div>
              ) : (
                results.map((item, idx) => {
                  const firstUrl = item.urls[0];
                  const safeUrl = firstUrl && isSafeLaunchUrl(firstUrl) ? firstUrl : null;
                  const secretFieldKey =
                    item.kind === '#Login'
                      ? 'password'
                      : item.kind === '#ApiKey'
                        ? 'key'
                        : item.kind === '#Database'
                          ? 'password'
                          : item.kind === '#Secret'
                            ? 'value'
                            : null;
                  return (
                    <div
                      key={`${item.vault}:${item.itemId}`}
                      role="button"
                      tabIndex={0}
                      className={`item-row ${idx === activeIndex ? 'active' : ''}`}
                      onClick={() => {
                        onSelectItem(item);
                        onClose();
                      }}
                      onMouseEnter={() => setActiveIndex(idx)}
                      style={{ marginBottom: 4, cursor: 'pointer' }}
                    >
                      <div style={{ minWidth: 0 }}>
                        <div className="item-row-title">
                          <KeyRound size={14} style={{ color: 'var(--accent)' }} />
                          <span>{item.name}</span>
                          {item.favorite && <Star size={12} fill="#fbbf24" color="#fbbf24" />}
                          <span className="pill mono">{item.kind}</span>
                        </div>
                        <div className="item-row-sub">
                          <span>{item.vaultName}</span>
                          {firstUrl && <span className="mono">{firstUrl}</span>}
                        </div>
                      </div>

                      <div className="field-actions" onClick={(e) => e.stopPropagation()}>
                        {secretFieldKey && (
                          <button
                            type="button"
                            className="btn btn-sm"
                            title="Copy concealed secret (30s auto-clear)"
                            onClick={(e) => void handleCopyQuick(e, item, 'field', secretFieldKey)}
                          >
                            {copiedId === `${item.itemId}:${secretFieldKey}` ? (
                              <Check size={13} color="#34d399" />
                            ) : (
                              <Copy size={13} />
                            )}
                            Secret
                          </button>
                        )}
                        {item.hasTotp && (
                          <button
                            type="button"
                            className="btn btn-sm"
                            title="Copy live TOTP code"
                            onClick={(e) => void handleCopyQuick(e, item, 'totp', 'totp')}
                          >
                            {copiedId === `${item.itemId}:totp` ? (
                              <Check size={13} color="#34d399" />
                            ) : (
                              <Clock size={13} />
                            )}
                            TOTP
                          </button>
                        )}
                        {safeUrl && (
                          <button
                            type="button"
                            className="btn btn-sm"
                            title={`Launch ${safeUrl}`}
                            onClick={(e) => {
                              e.stopPropagation();
                              void onLaunchUrl(safeUrl);
                            }}
                          >
                            <ExternalLink size={13} />
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </>
        ) : (
          <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <div
              className="card"
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: 10,
                marginBottom: 0,
              }}
            >
              <div className="mono" style={{ fontSize: 15, wordBreak: 'break-all', flex: 1 }}>
                {generatedPw || 'Generating...'}
              </div>
              <button type="button" className="btn btn-sm" onClick={() => void regenerate()}>
                <RefreshCw size={13} />
                New
              </button>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={async () => {
                  if (!generatedPw) return;
                  await onCopyGeneratedPassword(generatedPw);
                  setPwCopied(true);
                }}
              >
                {pwCopied ? <Check size={13} /> : <Copy size={13} />}
                {pwCopied ? 'Copied Concealed' : 'Copy Concealed'}
              </button>
            </div>

            <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                <span>Length: <strong className="mono">{pwLength}</strong> characters</span>
                <span className="pill emerald mono">
                  ~{estimatePasswordEntropyBits(generatedPw)} bits entropy
                </span>
              </div>
              <input
                type="range"
                min={8}
                max={128}
                value={pwLength}
                onChange={async (e) => {
                  const nextLen = Number(e.target.value);
                  setPwLength(nextLen);
                  const next = await onGeneratePassword(nextLen, pwSymbols);
                  setGeneratedPw(next);
                }}
              />
                <label style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
                <input
                  type="checkbox"
                  checked={pwSymbols}
                  onChange={async (e) => {
                    const nextSym = e.target.checked;
                    setPwSymbols(nextSym);
                    const next = await onGeneratePassword(pwLength, nextSym);
                    setGeneratedPw(next);
                  }}
                />
                Include symbols (`!#$%&...`, excluding ambiguous `0O1lI`)
              </label>
              {onOpenFullGenerator && (
                <div>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      onClose();
                      onOpenFullGenerator();
                    }}
                  >
                    <Dices size={13} />
                    Open Passphrase / PIN / Token / SSH Studio
                  </button>
                </div>
              )}
            </div>
          </div>
        )}

        <div className="modal-footer" style={{ justifyContent: 'space-between', fontSize: 11, color: 'var(--text-muted)' }}>
          <span>↑/↓ Navigate · Enter Open · Esc Close</span>
          <span>Concealed copies auto-clear in 30s</span>
        </div>
      </div>
    </div>
  );
};
