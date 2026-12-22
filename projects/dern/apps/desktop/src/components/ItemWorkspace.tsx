import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  Archive,
  Check,
  Clock,
  Copy,
  Download,
  Edit3,
  ExternalLink,
  Eye,
  EyeOff,
  FileText,
  FolderOpen,
  GitBranch,
  History,
  Key,
  Paperclip,
  RotateCcw,
  ShieldAlert,
  Star,
  Trash2,
  Upload,
} from 'lucide-react';
import type {
  ClipboardStatus,
  ItemConflict,
  ItemDetail,
  ItemVersion,
  TotpResult,
} from '../types';
import {
  formatBytes,
  formatRelativeTime,
  formatTotpCode,
  isSafeLaunchUrl,
} from '../utils/format';

interface ItemWorkspaceProps {
  item: ItemDetail;
  conflicts: ItemConflict[];
  onRefreshItem: () => Promise<void>;
  onEdit: () => void;
  onToggleFavorite: (favorite: boolean) => Promise<void>;
  onToggleArchived: (archived: boolean) => Promise<void>;
  onTrash: () => Promise<void>;
  onRestoreTrash: () => Promise<void>;
  onPurgeTrash: () => Promise<void>;
  onRevealField: (scope: string, key: string) => Promise<string>;
  onCopyField: (scope: string, key: string) => Promise<ClipboardStatus>;
  onGetTotp: () => Promise<TotpResult>;
  onLaunchUrl: (url: string) => Promise<void>;
  onLoadHistory: () => Promise<ItemVersion[]>;
  onRestoreVersion: (version: number) => Promise<void>;
  onResolveConflict: (itemId: string, branchDigestHex: string) => Promise<void>;
  onUploadAttachment: (filename: string, mimeType: string, dataB64: string) => Promise<void>;
  onDownloadAttachment: (blobId: string, filename: string) => Promise<void>;
  onOpenDownloadsFolder: () => Promise<void>;
  onDeleteAttachment: (blobId: string) => Promise<void>;
}

export const ItemWorkspace: React.FC<ItemWorkspaceProps> = ({
  item,
  conflicts,
  onEdit,
  onToggleFavorite,
  onToggleArchived,
  onTrash,
  onRestoreTrash,
  onPurgeTrash,
  onRevealField,
  onCopyField,
  onGetTotp,
  onLaunchUrl,
  onLoadHistory,
  onRestoreVersion,
  onResolveConflict,
  onUploadAttachment,
  onDownloadAttachment,
  onOpenDownloadsFolder,
  onDeleteAttachment,
}) => {
  const [subTab, setSubTab] = useState<'details' | 'history' | 'conflicts'>('details');
  const [revealed, setRevealed] = useState<Record<string, string>>({});
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [totp, setTotp] = useState<TotpResult | null>(item.liveTotp);
  const [history, setHistory] = useState<ItemVersion[]>([]);
  const [loadingHist, setLoadingHist] = useState(false);
  const [busyAction, setBusyAction] = useState(false);
  const [confirmPurge, setConfirmPurge] = useState(false);
  const [confirmDeleteBlob, setConfirmDeleteBlob] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Clear any actively revealed single fields immediately when switching items.
  useEffect(() => {
    setRevealed({});
    setCopiedKey(null);
    setTotp(item.liveTotp);
    setSubTab('details');
    setConfirmPurge(false);
    setError(null);
  }, [item.vault, item.itemId, item.version, item.liveTotp]);

  // Live 1-second TOTP countdown ring and period rollover refresh.
  useEffect(() => {
    if (!item.liveTotp) return;
    const timer = setInterval(() => {
      setTotp((prev) => {
        if (!prev) return prev;
        if (prev.remaining <= 1) {
          void onGetTotp().then(setTotp).catch(() => {});
          return { ...prev, remaining: prev.period };
        }
        return { ...prev, remaining: prev.remaining - 1 };
      });
    }, 1000);
    return () => clearInterval(timer);
  }, [item.vault, item.itemId, item.liveTotp, onGetTotp]);

  /** Runs an action on the item and shows its failure: a silent one looks done. */
  async function run(action: () => Promise<void>) {
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function toggleReveal(scope: string, key: string) {
    const id = `${scope}:${key}`;
    if (revealed[id] !== undefined) {
      setRevealed((prev) => {
        const next = { ...prev };
        delete next[id];
        return next;
      });
      return;
    }
    try {
      setError(null);
      const val = await onRevealField(scope, key);
      setRevealed((prev) => ({ ...prev, [id]: val }));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleCopy(scope: string, key: string) {
    try {
      setError(null);
      await onCopyField(scope, key);
      const id = `${scope}:${key}`;
      setCopiedKey(id);
      setTimeout(() => setCopiedKey((c) => (c === id ? null : c)), 1500);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function openHistoryTab() {
    setSubTab('history');
    setLoadingHist(true);
    setError(null);
    try {
      const vers = await onLoadHistory();
      setHistory(vers);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoadingHist(false);
    }
  }

  async function handleFileUpload(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    setBusyAction(true);
    setError(null);
    try {
      const buf = await file.arrayBuffer();
      const bytes = new Uint8Array(buf);
      let binary = '';
      for (let i = 0; i < bytes.length; i++) {
        binary += String.fromCharCode(bytes[i]);
      }
      const b64 = btoa(binary);
      await onUploadAttachment(
        file.name,
        file.type || 'application/octet-stream',
        b64,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(false);
      e.target.value = '';
    }
  }

  const itemConflicts = conflicts.filter((c) => c.itemId === item.itemId);
  const totpCircumference = 2 * Math.PI * 16;
  const totpFraction = totp ? totp.remaining / Math.max(1, totp.period) : 0;

  return (
    <div style={{ maxWidth: 820 }}>
      {/* Header */}
      <div
        style={{
          display: 'flex',
          alignItems: 'flex-start',
          justifyContent: 'space-between',
          gap: 14,
          marginBottom: 16,
          flexWrap: 'wrap',
        }}
      >
        <div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <h1 style={{ margin: 0, fontSize: 22, fontWeight: 700 }}>{item.name}</h1>
            <span className="pill emerald mono">{item.kind}</span>
            <span className="pill mono">v{item.version}</span>
            <span className="pill">{item.vaultName}</span>
            {item.archived && <span className="pill amber">Archived</span>}
            {item.trashed && <span className="pill danger">In Trash</span>}
          </div>
          <div style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 4 }}>
            Updated {formatRelativeTime(item.updatedAt)} · ID{' '}
            <span className="mono">{item.itemId}</span>
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => void run(() => onToggleFavorite(!item.favorite))}
            aria-label={item.favorite ? 'Remove favourite' : 'Mark favourite'}
          >
            <Star
              size={14}
              fill={item.favorite ? '#fbbf24' : 'none'}
              color={item.favorite ? '#fbbf24' : 'currentColor'}
            />
          </button>
          {!item.trashed && (
            <>
              <button type="button" className="btn btn-sm" onClick={onEdit}>
                <Edit3 size={13} />
                Edit
              </button>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => void run(() => onToggleArchived(!item.archived))}
              >
                <Archive size={13} />
                {item.archived ? 'Unarchive' : 'Archive'}
              </button>
              <button type="button" className="btn btn-danger btn-sm" onClick={() => void run(() => onTrash())}>
                <Trash2 size={13} />
                Trash
              </button>
            </>
          )}
          {item.trashed && (
            <>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={() => void run(() => onRestoreTrash())}
              >
                <RotateCcw size={13} />
                Restore
              </button>
              {!confirmPurge ? (
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  onClick={() => setConfirmPurge(true)}
                >
                  <Trash2 size={13} />
                  Purge Permanently
                </button>
              ) : (
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  onClick={() => void run(() => onPurgeTrash())}
                >
                  Confirm Purge
                </button>
              )}
            </>
          )}
        </div>
      </div>

      {/* Banners */}
      {item.needsRotation && (
        <div
          className="card"
          style={{
            borderColor: 'rgba(245, 158, 11, 0.5)',
            background: 'var(--amber-dim)',
            display: 'flex',
            alignItems: 'center',
            gap: 10,
          }}
        >
          <ShieldAlert size={18} color="#fbbf24" />
          <div style={{ flex: 1 }}>
            <strong style={{ color: '#fcd34d' }}>Needs Secret Rotation</strong>
            <div style={{ fontSize: 12, color: 'var(--text-primary)' }}>
              A vault member or device lost access after this secret was readable. Rotate this secret at its provider and save a new version.
            </div>
          </div>
          <button type="button" className="btn btn-sm" onClick={onEdit}>
            Rotate Secret
          </button>
        </div>
      )}

      {itemConflicts.length > 0 && (
        <div
          className="card"
          style={{
            borderColor: 'rgba(239, 68, 68, 0.5)',
            background: 'var(--danger-dim)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 10,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <GitBranch size={18} color="#f87171" />
            <div>
              <strong>Concurrent Write Conflict Detected</strong>
              <div style={{ fontSize: 12 }}>
                {itemConflicts[0].branches.length} competing version branch(es) exist at v{itemConflicts[0].winner.version}.
              </div>
            </div>
          </div>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setSubTab('conflicts')}
          >
            Resolve Conflict
          </button>
        </div>
      )}

      {error && (
        <div
          role="alert"
          className="card"
          style={{
            borderColor: 'rgba(239, 68, 68, 0.5)',
            background: 'var(--danger-dim)',
            color: '#fca5a5',
          }}
        >
          {error}
        </div>
      )}

      {/* Sub-navigation tabs */}
      <div style={{ display: 'flex', gap: 8, marginBottom: 14 }}>
        <button
          type="button"
          className={`btn btn-sm ${subTab === 'details' ? 'btn-primary' : ''}`}
          onClick={() => setSubTab('details')}
        >
          <FileText size={13} />
          Item Details
        </button>
        <button
          type="button"
          className={`btn btn-sm ${subTab === 'history' ? 'btn-primary' : ''}`}
          onClick={() => void openHistoryTab()}
        >
          <History size={13} />
          Version History
        </button>
        {itemConflicts.length > 0 && (
          <button
            type="button"
            className={`btn btn-sm ${subTab === 'conflicts' ? 'btn-primary' : ''}`}
            onClick={() => setSubTab('conflicts')}
          >
            <AlertTriangle size={13} />
            Conflicts ({itemConflicts.length})
          </button>
        )}
      </div>

      {subTab === 'details' && (
        <>
          {/* Live TOTP Countdown Widget */}
          {totp && (
            <div className="totp-widget" aria-label="Live TOTP Authenticator">
              <div>
                <div style={{ fontSize: 11, color: 'var(--text-secondary)', fontWeight: 600, textTransform: 'uppercase', letterSpacing: '0.06em' }}>
                  One-Time Password (TOTP)
                </div>
                <div className="totp-code">{formatTotpCode(totp.code)}</div>
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <svg width="40" height="40" viewBox="0 0 40 40" aria-label={`Expires in ${totp.remaining} seconds`}>
                    <circle
                      cx="20"
                      cy="20"
                      r="16"
                      fill="none"
                      stroke="rgba(148, 163, 184, 0.2)"
                      strokeWidth="3.5"
                    />
                    <circle
                      cx="20"
                      cy="20"
                      r="16"
                      fill="none"
                      stroke={totp.remaining <= 5 ? '#f59e0b' : '#10b981'}
                      strokeWidth="3.5"
                      strokeLinecap="round"
                      strokeDasharray={totpCircumference}
                      strokeDashoffset={totpCircumference * (1 - totpFraction)}
                      transform="rotate(-90 20 20)"
                    />
                    <text
                      x="20"
                      y="24"
                      textAnchor="middle"
                      fontSize="11"
                      fontWeight="700"
                      fill="#f1f5f9"
                    >
                      {totp.remaining}
                    </text>
                  </svg>
                </div>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={() => void handleCopy('totp', 'totp')}
                >
                  {copiedKey === 'totp:totp' ? <Check size={13} /> : <Copy size={13} />}
                  {copiedKey === 'totp:totp' ? 'Copied' : 'Copy Code'}
                </button>
              </div>
            </div>
          )}

          {/* Core & Schema Fields */}
          <div className="card">
            <div className="card-header">
              <div className="card-title">Fields</div>
            </div>
            {item.fields
              .filter((f) => f.hasValue || f.required)
              .map((f) => {
                const revKey = `field:${f.key}`;
                const isRev = revealed[revKey] !== undefined;
                const displayVal = f.secret
                  ? isRev
                    ? revealed[revKey]
                    : f.maskedPreview || '—'
                  : f.value || '—';
                const unrevealable = item.kind === '#Passkey' && f.key === 'privateKey';

                return (
                  <div key={f.key} className="field-row">
                    <div className="field-key">
                      {f.key}
                      {f.required && <span style={{ color: 'var(--accent)' }}> *</span>}
                    </div>
                    <div className="field-val" style={{ whiteSpace: f.multiline && isRev ? 'pre-wrap' : undefined }}>
                      {unrevealable ? (
                        <span className="pill info">Protected Hardware/Vault Key</span>
                      ) : (
                        displayVal
                      )}
                    </div>
                    <div className="field-actions">
                      {f.secret && f.hasValue && !unrevealable && (
                        <button
                          type="button"
                          className="btn btn-icon btn-sm"
                          onClick={() => void toggleReveal('field', f.key)}
                          aria-label={isRev ? `Hide ${f.key}` : `Reveal ${f.key}`}
                        >
                          {isRev ? <EyeOff size={13} /> : <Eye size={13} />}
                        </button>
                      )}
                      {f.hasValue && !unrevealable && (
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() => void handleCopy('field', f.key)}
                          aria-label={`Copy ${f.key}`}
                        >
                          {copiedKey === `field:${f.key}` ? (
                            <Check size={13} color="#34d399" />
                          ) : (
                            <Copy size={13} />
                          )}
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}

            {item.derivedFields.map((df) => {
              // A derived value can carry secrets, so the backend masks it
              // and reveals it only on request.
              const revKey = `derived:${df.key}`;
              const isRev = revealed[revKey] !== undefined;
              const displayVal = df.secret
                ? isRev
                  ? revealed[revKey]
                  : df.maskedPreview || '—'
                : df.value || '—';
              return (
                <div key={`derived-${df.key}`} className="field-row">
                  <div className="field-key">
                    {df.key}
                    <div style={{ fontSize: 10, color: 'var(--info)', textTransform: 'none' }}>CUE derived</div>
                  </div>
                  <div className="field-val">{displayVal}</div>
                  <div className="field-actions">
                    {df.secret && df.hasValue && (
                      <button
                        type="button"
                        className="btn btn-icon btn-sm"
                        onClick={() => void toggleReveal('derived', df.key)}
                        aria-label={isRev ? `Hide ${df.key}` : `Reveal ${df.key}`}
                      >
                        {isRev ? <EyeOff size={13} /> : <Eye size={13} />}
                      </button>
                    )}
                    <span className="pill info">Derived</span>
                  </div>
                </div>
              );
            })}
          </div>

          {/* Multi-URL Bindings */}
          {item.urls.length > 0 && (
            <div className="card">
              <div className="card-header">
                <div className="card-title">Website &amp; App URLs</div>
              </div>
              {item.urls.map((binding, idx) => (
                <div key={`${binding.url}-${idx}`} className="field-row">
                  <div className="field-key">{binding.label || `URL ${idx + 1}`}</div>
                  <div className="field-val">{binding.url}</div>
                  <div className="field-actions">
                    <span className="pill mono">{binding.mode}</span>
                    {isSafeLaunchUrl(binding.url) && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => void onLaunchUrl(binding.url)}
                      >
                        <ExternalLink size={13} />
                        Launch
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}

          {/* Attached Passkeys */}
          {item.passkeys.length > 0 && (
            <div className="card">
              <div className="card-header">
                <div className="card-title">
                  <Key size={13} />
                  Passkeys (WebAuthn / FIDO2)
                </div>
              </div>
              {item.passkeys.map((pk) => (
                <div key={pk.credentialIdB64} className="field-row">
                  <div style={{ flex: 1 }}>
                    <div style={{ fontWeight: 600 }}>
                      {pk.rpName || pk.rpId} · <span className="mono">{pk.userName}</span>
                    </div>
                    <div style={{ fontSize: 11, color: 'var(--text-secondary)', marginTop: 2 }}>
                      Algorithm <span className="mono">{pk.algorithm}</span> · signCount{' '}
                      <span className="mono">{pk.signCount}</span> · Credential{' '}
                      <span className="mono">{pk.credentialIdB64.slice(0, 16)}...</span>
                    </div>
                  </div>
                  <div className="field-actions">
                    {pk.backedUp && <span className="pill emerald">Synced</span>}
                    <span className="pill info">UV=1</span>
                  </div>
                </div>
              ))}
            </div>
          )}

          {/* Custom Sections */}
          {item.sections.map((sec, sectionIndex) => (
            <div key={sectionIndex} className="card">
              <div className="card-header">
                <div className="card-title">{sec.title}</div>
              </div>
              {sec.fields.map((cf, fieldIndex) => {
                // By position: titles and labels can repeat.
                const scope = `section:${sectionIndex}:${fieldIndex}`;
                const revKey = `${scope}:${cf.label}`;
                const isRev = revealed[revKey] !== undefined;
                return (
                  <div key={scope} className="field-row">
                    <div className="field-key">
                      {cf.label}
                      <div style={{ fontSize: 10, color: 'var(--text-muted)', textTransform: 'none' }}>
                        {cf.kind}
                      </div>
                    </div>
                    <div className="field-val">
                      {cf.secret
                        ? isRev
                          ? revealed[revKey]
                          : cf.maskedPreview || '—'
                        : cf.value || '—'}
                    </div>
                    <div className="field-actions">
                      {cf.secret && cf.hasValue && (
                        <button
                          type="button"
                          className="btn btn-icon btn-sm"
                          onClick={() => void toggleReveal(scope, cf.label)}
                        >
                          {isRev ? <EyeOff size={13} /> : <Eye size={13} />}
                        </button>
                      )}
                      {cf.hasValue && (
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() => void handleCopy(scope, cf.label)}
                        >
                          {copiedKey === revKey ? <Check size={13} color="#34d399" /> : <Copy size={13} />}
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          ))}

          {/* Notes & Tags */}
          {(item.notes || item.tags.length > 0) && (
            <div className="card">
              <div className="card-header">
                <div className="card-title">Notes &amp; Tags</div>
              </div>
              {item.notes && (
                <div style={{ whiteSpace: 'pre-wrap', marginBottom: item.tags.length > 0 ? 10 : 0 }}>
                  {item.notes}
                </div>
              )}
              {item.tags.length > 0 && (
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                  {item.tags.map((tag) => (
                    <span key={tag} className="pill">#{tag}</span>
                  ))}
                </div>
              )}
            </div>
          )}

          {/* Encrypted Attachments */}
          <div className="card">
            <div className="card-header">
              <div className="card-title">
                <Paperclip size={13} />
                Encrypted Attachments ({item.attachments.length})
              </div>
              <div style={{ display: 'flex', gap: 6 }}>
                {item.attachments.length > 0 && (
                  <button type="button" className="btn btn-sm" onClick={() => void onOpenDownloadsFolder()}>
                    <FolderOpen size={13} />
                    Show Downloads
                  </button>
                )}
                {!item.trashed && (
                  <label className="btn btn-sm" style={{ cursor: busyAction ? 'wait' : 'pointer' }}>
                    <Upload size={13} />
                    Attach File
                    <input
                      type="file"
                      style={{ display: 'none' }}
                      disabled={busyAction}
                      onChange={(e) => void handleFileUpload(e)}
                    />
                  </label>
                )}
              </div>
            </div>
            {item.attachments.length === 0 ? (
              <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                No encrypted attachments on this item. Files are padded into 64 KiB XChaCha20-Poly1305 chunks.
              </div>
            ) : (
              item.attachments.map((att) => (
                <div key={att.blobId} className="field-row">
                  <div style={{ flex: 1 }}>
                    <div style={{ fontWeight: 600 }}>{att.filename}</div>
                    <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                      {att.mimeType} · {formatBytes(att.sizeBytes)} · SHA-256{' '}
                      <span className="mono">{att.sha256Prefix}...</span>
                    </div>
                  </div>
                  <div className="field-actions">
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void run(() => onDownloadAttachment(att.blobId, att.filename))}
                    >
                      <Download size={13} />
                      Verify &amp; Save
                    </button>
                    {!item.trashed &&
                      (confirmDeleteBlob !== att.blobId ? (
                        <button
                          type="button"
                          className="btn btn-danger btn-sm"
                          aria-label={`Delete ${att.filename}`}
                          onClick={() => setConfirmDeleteBlob(att.blobId)}
                        >
                          <Trash2 size={13} />
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="btn btn-danger btn-sm"
                          onClick={() => void run(() => onDeleteAttachment(att.blobId))}
                        >
                          Confirm Delete
                        </button>
                      ))}
                  </div>
                </div>
              ))
            )}
          </div>
        </>
      )}

      {/* Version History Diff & 1-Click Restore */}
      {subTab === 'history' && (
        <div className="card">
          <div className="card-header">
            <div className="card-title">
              <Clock size={13} />
              Verified Version History ({history.length})
            </div>
          </div>
          {loadingHist ? (
            <div style={{ color: 'var(--text-muted)' }}>Loading version chain...</div>
          ) : history.length === 0 ? (
            <div style={{ color: 'var(--text-muted)' }}>No historical versions recorded.</div>
          ) : (
            history.map((ver) => (
              <div
                key={`${ver.version}-${ver.digestHex}`}
                style={{
                  border: '1px solid var(--border)',
                  borderRadius: 8,
                  padding: 12,
                  marginBottom: 10,
                  background: 'var(--bg-elevated)',
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 8 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <span className="pill emerald mono">v{ver.version}</span>
                    <span className="pill mono">epoch {ver.epoch}</span>
                    <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                      {formatRelativeTime(ver.createdAt)} by{' '}
                      <span className="mono">{ver.authorDevice}</span>
                    </span>
                  </div>
                  {ver.version !== item.version && (
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void run(() => onRestoreVersion(ver.version))}
                    >
                      <RotateCcw size={13} />
                      Restore v{ver.version}
                    </button>
                  )}
                </div>
                {ver.diffs.length === 0 ? (
                  <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>No field diffs</div>
                ) : (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                    {ver.diffs.map((d) => (
                      <div
                        key={d.key}
                        className={
                          d.change === 'added'
                            ? 'diff-added'
                            : d.change === 'removed'
                              ? 'diff-removed'
                              : 'diff-modified'
                        }
                        style={{ padding: '4px 8px', borderRadius: 6, fontSize: 12 }}
                      >
                        <strong className="mono">{d.key}</strong> ({d.change}):{' '}
                        {d.oldPreview && <span className="mono">{d.oldPreview}</span>}
                        {d.oldPreview && d.newPreview && ' → '}
                        {d.newPreview && <span className="mono">{d.newPreview}</span>}
                      </div>
                    ))}
                  </div>
                )}
              </div>
            ))
          )}
        </div>
      )}

      {/* Conflict Copy Resolver */}
      {subTab === 'conflicts' && (
        <div className="card">
          <div className="card-header">
            <div className="card-title">
              <GitBranch size={13} />
              Conflict Copy Resolution
            </div>
          </div>
          {itemConflicts.map((c) => {
            const allBranches = [c.winner, ...c.branches];
            return (
              <div key={c.itemId} className="grid-2">
                {allBranches.map((br) => (
                  <div
                    key={br.digestHex}
                    style={{
                      border: br.isWinner ? '1px solid var(--accent-border)' : '1px solid var(--border)',
                      borderRadius: 9,
                      padding: 12,
                      background: 'var(--bg-elevated)',
                    }}
                  >
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 8 }}>
                      <span className={`pill ${br.isWinner ? 'emerald' : 'amber'}`}>
                        {br.isWinner ? 'Deterministic Winner' : 'Competing Branch'}
                      </span>
                      <span className="mono" style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                        {br.authorDevice}
                      </span>
                    </div>
                    <div style={{ marginBottom: 10 }}>
                      {br.fields.map((f) => (
                        <div key={f.key} style={{ fontSize: 12, marginBottom: 4 }}>
                          <span className="mono" style={{ color: 'var(--text-muted)' }}>{f.key}: </span>
                          <span className="mono">{f.secret ? f.maskedPreview : f.value}</span>
                        </div>
                      ))}
                      {br.notes && (
                        <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 6 }}>
                          Notes: {br.notes}
                        </div>
                      )}
                    </div>
                    <button
                      type="button"
                      className="btn btn-primary btn-sm"
                      onClick={() => void run(() => onResolveConflict(c.itemId, br.digestHex))}
                    >
                      Promote This Version
                    </button>
                  </div>
                ))}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
