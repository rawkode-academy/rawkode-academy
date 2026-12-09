import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  ArchiveRestore,
  CheckCircle2,
  EyeOff,
  ExternalLink,
  KeyRound,
  Lock,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Unlock,
} from 'lucide-react';
import type { WatchtowerCategory, WatchtowerFinding, WatchtowerReport } from '../types';
import { formatRelativeTime } from '../utils/format';

interface WatchtowerViewProps {
  onRunWatchtower: (checkBreaches: boolean, includeArchived: boolean) => Promise<WatchtowerReport>;
  onDismissAlert: (dismissalId: string, dismiss: boolean) => Promise<void>;
  onJumpToItem: (vault: string, itemId: string) => Promise<void>;
}

interface CategoryCardSpec {
  key: string;
  label: string;
  categories: WatchtowerCategory[];
  count: (r: WatchtowerReport) => number;
  tone: 'danger' | 'amber' | 'info' | 'emerald';
}

const CATEGORY_CARDS: CategoryCardSpec[] = [
  {
    key: 'breached',
    label: 'Compromised',
    categories: ['breachedPassword'],
    count: (r) => r.summary.breachedPasswords,
    tone: 'danger',
  },
  {
    key: 'reused',
    label: 'Reused',
    categories: ['reusedPassword'],
    count: (r) => r.summary.reusedPasswords,
    tone: 'danger',
  },
  {
    key: 'weak',
    label: 'Weak Passwords',
    categories: ['weakPassword'],
    count: (r) => r.summary.weakPasswords,
    tone: 'amber',
  },
  {
    key: 'twoFactor',
    label: 'Missing 2FA / Passkey',
    categories: ['missingTwoFactor', 'passkeyAvailable'],
    count: (r) => r.summary.missingTwoFactor + r.summary.passkeyUpgrades,
    tone: 'info',
  },
  {
    key: 'http',
    label: 'Unencrypted HTTP',
    categories: ['insecureUrl'],
    count: (r) => r.summary.insecureUrls,
    tone: 'amber',
  },
  {
    key: 'expiring',
    label: 'Expiring Docs & Grants',
    categories: ['expiredDocument', 'expiringDocument', 'expiredVaultGrant', 'oauthExpiring'],
    count: (r) =>
      r.summary.expiredOrExpiringDocuments +
      r.summary.expiredVaultGrants +
      r.summary.expiringOauthSessions,
    tone: 'amber',
  },
  {
    key: 'rotation',
    label: 'Revocation & Rotation',
    categories: ['needsRotation', 'revokedDeviceAlert', 'unconfirmedMember'],
    count: (r) =>
      r.summary.needsRotation + r.summary.revocationAlerts + r.summary.unconfirmedMembers,
    tone: 'danger',
  },
];

function severityPillClass(sev: WatchtowerFinding['severity']): string {
  switch (sev) {
    case 'critical':
    case 'high':
      return 'danger';
    case 'medium':
      return 'amber';
    case 'low':
      return 'info';
    default:
      return '';
  }
}

function scoreColor(score: number): string {
  if (score >= 80) return '#34d399';
  if (score >= 50) return '#fbbf24';
  return '#f87171';
}

export const WatchtowerView: React.FC<WatchtowerViewProps> = ({
  onRunWatchtower,
  onDismissAlert,
  onJumpToItem,
}) => {
  const [report, setReport] = useState<WatchtowerReport | null>(null);
  const [checkBreaches, setCheckBreaches] = useState(false);
  const [includeArchived, setIncludeArchived] = useState(false);
  const [selectedFilter, setSelectedFilter] = useState<string>('all');
  const [showDismissed, setShowDismissed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const runScan = useCallback(
    async (onlineBreaches: boolean, archived: boolean) => {
      setBusy(true);
      setError(null);
      try {
        const res = await onRunWatchtower(onlineBreaches, archived);
        setReport(res);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [onRunWatchtower],
  );

  useEffect(() => {
    void runScan(checkBreaches, includeArchived);
  }, [runScan, checkBreaches, includeArchived]);

  async function handleToggleDismiss(dismissalId: string, dismiss: boolean) {
    setBusy(true);
    setError(null);
    try {
      await onDismissAlert(dismissalId, dismiss);
      const refreshed = await onRunWatchtower(checkBreaches, includeArchived);
      setReport(refreshed);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  const visibleFindings = useMemo(() => {
    if (!report) return [];
    if (selectedFilter === 'all') return report.findings;
    const spec = CATEGORY_CARDS.find((c) => c.key === selectedFilter);
    if (!spec) return report.findings;
    return report.findings.filter((f) => spec.categories.includes(f.category));
  }, [report, selectedFilter]);

  return (
    <div style={{ padding: 20, overflowY: 'auto', flex: 1 }}>
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginBottom: 16,
          gap: 12,
          flexWrap: 'wrap',
        }}
      >
        <div>
          <h2 style={{ margin: 0, display: 'flex', alignItems: 'center', gap: 8 }}>
            <ShieldAlert size={20} color="#10b981" />
            Watchtower Security Audit
          </h2>
          <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
            100% local password strength, blinded cross-vault reuse, HTTP/2FA/passkey hygiene, and opt-in k-Anonymity HIBP breach checks inside Rust.
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <label
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 6,
              padding: '5px 10px',
              borderRadius: 7,
              border: '1px solid var(--border)',
              background: 'var(--bg-surface)',
              fontSize: 12,
              cursor: 'pointer',
            }}
          >
            <input
              type="checkbox"
              checked={checkBreaches}
              onChange={(e) => setCheckBreaches(e.target.checked)}
              disabled={busy}
            />
            <span>HIBP Online Scan (k-Anonymity)</span>
          </label>
          <label
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 6,
              padding: '5px 10px',
              borderRadius: 7,
              border: '1px solid var(--border)',
              background: 'var(--bg-surface)',
              fontSize: 12,
              cursor: 'pointer',
            }}
          >
            <input
              type="checkbox"
              checked={includeArchived}
              onChange={(e) => setIncludeArchived(e.target.checked)}
              disabled={busy}
            />
            <span>Include Archived</span>
          </label>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            onClick={() => void runScan(checkBreaches, includeArchived)}
            disabled={busy}
          >
            <RefreshCw size={13} />
            {busy ? 'Auditing...' : 'Run Audit'}
          </button>
        </div>
      </div>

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

      {report && (
        <>
          {/* Health Score Banner */}
          <div className="card" style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 18, flexWrap: 'wrap' }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 16 }}>
              <div
                aria-label="Watchtower Health Score"
                style={{
                  width: 72,
                  height: 72,
                  borderRadius: '50%',
                  border: `4px solid ${scoreColor(report.summary.overallScore)}`,
                  display: 'flex',
                  flexDirection: 'column',
                  alignItems: 'center',
                  justifyContent: 'center',
                  background: 'var(--bg-input)',
                }}
              >
                <span className="mono" style={{ fontSize: 22, fontWeight: 800, color: scoreColor(report.summary.overallScore) }}>
                  {report.summary.overallScore}
                </span>
                <span style={{ fontSize: 9, color: 'var(--text-muted)', textTransform: 'uppercase' }}>
                  / 100
                </span>
              </div>
              <div>
                <div style={{ fontSize: 16, fontWeight: 700 }}>
                  {report.summary.overallScore >= 85
                    ? 'Strong Vault Hygiene'
                    : report.summary.overallScore >= 55
                      ? 'Actionable Risks Found'
                      : 'Critical Remediation Needed'}
                </div>
                <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 2 }}>
                  Audited <strong>{report.summary.totalItemsAudited}</strong> items and{' '}
                  <strong>{report.summary.totalPasswordsAudited}</strong> passwords · Last run{' '}
                  {formatRelativeTime(report.auditedAt)}
                </div>
                <div style={{ display: 'flex', gap: 8, marginTop: 6, flexWrap: 'wrap' }}>
                  <span className={`pill ${report.summary.hibpUnavailable ? 'amber' : 'emerald'}`}>
                    {report.summary.hibpUnavailable ? (
                      <>
                        <Lock size={11} />
                        Offline Local Checks Only
                      </>
                    ) : (
                      <>
                        <ShieldCheck size={11} />
                        HIBP k-Anonymity Verified
                      </>
                    )}
                  </span>
                  <span className="pill">
                    {report.findings.length} active · {report.summary.dismissedCount} dismissed
                  </span>
                </div>
              </div>
            </div>

            <button
              type="button"
              className={`btn btn-sm ${selectedFilter === 'all' ? 'btn-primary' : ''}`}
              onClick={() => setSelectedFilter('all')}
            >
              Show All Findings ({report.findings.length})
            </button>
          </div>

          {report.warnings.length > 0 && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginBottom: 14 }}>
              {report.warnings.map((w, i) => (
                <div key={i} className="pill amber">
                  <AlertTriangle size={12} />
                  {w}
                </div>
              ))}
            </div>
          )}

          {/* Category Cards */}
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(170px, 1fr))',
              gap: 10,
              marginBottom: 16,
            }}
          >
            {CATEGORY_CARDS.map((card) => {
              const cnt = card.count(report);
              const active = selectedFilter === card.key;
              return (
                <button
                  key={card.key}
                  type="button"
                  onClick={() => setSelectedFilter(active ? 'all' : card.key)}
                  style={{
                    textAlign: 'left',
                    padding: 12,
                    borderRadius: 10,
                    background: active ? 'var(--bg-hover)' : 'var(--bg-surface)',
                    border: active
                      ? '1px solid var(--accent-border)'
                      : '1px solid var(--border)',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 6,
                  }}
                >
                  <div style={{ fontSize: 11, color: 'var(--text-secondary)', fontWeight: 600 }}>
                    {card.label}
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
                    <span className="mono" style={{ fontSize: 20, fontWeight: 700 }}>
                      {cnt}
                    </span>
                    <span className={`pill ${cnt > 0 ? card.tone : 'emerald'}`}>
                      {cnt > 0 ? 'Review' : 'Clean'}
                    </span>
                  </div>
                </button>
              );
            })}
          </div>

          {/* Active Findings List */}
          <div className="card">
            <div className="card-header">
              <div className="card-title">
                Active Security Findings ({visibleFindings.length})
              </div>
              {selectedFilter !== 'all' && (
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setSelectedFilter('all')}
                >
                  Clear Filter
                </button>
              )}
            </div>

            {visibleFindings.length === 0 ? (
              <div style={{ padding: 20, textAlign: 'center', color: 'var(--text-muted)' }}>
                <CheckCircle2 size={24} color="#34d399" style={{ marginBottom: 6 }} />
                <div>No active Watchtower findings in this filter.</div>
              </div>
            ) : (
              visibleFindings.map((f) => (
                <div
                  key={f.dismissalId}
                  style={{
                    border: '1px solid var(--border)',
                    borderRadius: 9,
                    padding: 12,
                    marginBottom: 10,
                    background: 'var(--bg-elevated)',
                  }}
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                      marginBottom: 6,
                      flexWrap: 'wrap',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                      <span className={`pill ${severityPillClass(f.severity)}`}>
                        {f.severity.toUpperCase()}
                      </span>
                      <span className="pill mono">{f.category}</span>
                      {f.vaultName && <span className="pill">{f.vaultName}</span>}
                      {f.maskedHint && (
                        <span className="pill mono" title="Masked non-secret item hint">
                          {f.maskedHint}
                        </span>
                      )}
                    </div>

                    <div style={{ display: 'flex', gap: 6 }}>
                      {f.vault && f.itemId && (
                        <button
                          type="button"
                          className="btn btn-sm btn-primary"
                          onClick={() => void onJumpToItem(f.vault!, f.itemId!)}
                        >
                          <KeyRound size={12} />
                          Jump to Item
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={busy}
                        onClick={() => void handleToggleDismiss(f.dismissalId, true)}
                      >
                        <EyeOff size={12} />
                        Dismiss
                      </button>
                    </div>
                  </div>

                  <div style={{ fontWeight: 600, fontSize: 14, marginBottom: 4 }}>{f.title}</div>
                  <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginBottom: 6 }}>
                    {f.detail}
                  </div>
                  <div style={{ fontSize: 12, color: '#34d399' }}>
                    Recommendation: {f.recommendation}
                  </div>

                  {f.documentationUrl && (
                    <div style={{ marginTop: 6, fontSize: 11, color: 'var(--info)' }}>
                      <ExternalLink size={11} style={{ verticalAlign: 'middle', marginRight: 4 }} />
                      <span className="mono">{f.documentationUrl}</span>
                    </div>
                  )}

                  {f.relatedItems.length > 0 && (
                    <div style={{ marginTop: 8, display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
                      <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>Also reused by:</span>
                      {f.relatedItems.map((rel) => (
                        <button
                          key={`${rel.vault}:${rel.itemId}`}
                          type="button"
                          className="btn btn-sm"
                          onClick={() => void onJumpToItem(rel.vault, rel.itemId)}
                        >
                          {rel.itemName} ({rel.vaultName})
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              ))
            )}
          </div>

          {/* Dismissed Alerts */}
          {report.dismissedFindings.length > 0 && (
            <div className="card">
              <div className="card-header">
                <div className="card-title">
                  Dismissed Alerts ({report.dismissedFindings.length})
                </div>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setShowDismissed((prev) => !prev)}
                >
                  {showDismissed ? 'Hide Dismissed' : 'Show Dismissed'}
                </button>
              </div>
              {showDismissed &&
                report.dismissedFindings.map((f) => (
                  <div key={f.dismissalId} className="field-row">
                    <div style={{ flex: 1 }}>
                      <div style={{ fontWeight: 600 }}>{f.title}</div>
                      <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                        {f.vaultName ?? 'Account'} · {f.category}
                      </div>
                    </div>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => void handleToggleDismiss(f.dismissalId, false)}
                    >
                      <ArchiveRestore size={12} />
                      Restore
                    </button>
                  </div>
                ))}
            </div>
          )}

          {!report.summary.hibpUnavailable && report.summary.breachedPasswords === 0 && (
            <div className="pill emerald">
              <Unlock size={12} />
              Zero passwords matched known HIBP breaches.
            </div>
          )}
        </>
      )}
    </div>
  );
};
