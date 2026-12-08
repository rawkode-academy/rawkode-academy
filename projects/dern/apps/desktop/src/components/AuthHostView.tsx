import React, { useState } from 'react';
import {
  CheckCircle2,
  Fingerprint,
  Globe,
  KeyRound,
  ShieldCheck,
  Terminal,
  XCircle,
} from 'lucide-react';
import type { ApprovalKind, ApprovalRequest } from '../types';
import { formatRelativeTime } from '../utils/format';

interface AuthHostViewProps {
  approvals: ApprovalRequest[];
  onResolve: (id: string, approved: boolean, confirmCode?: string) => Promise<void>;
  onRefresh: () => Promise<void>;
}

function kindBadge(kind: ApprovalKind) {
  switch (kind) {
    case 'nmhPairing':
      return { label: 'Browser Extension Pairing', icon: <Globe size={13} /> };
    case 'createPasskey':
      return { label: 'Passkey Create (UV=1)', icon: <Fingerprint size={13} /> };
    case 'assertPasskey':
      return { label: 'Passkey Assert (UV=1)', icon: <Fingerprint size={13} /> };
    case 'cliUnlock':
      return { label: 'CLI Daemon Unlock', icon: <Terminal size={13} /> };
    case 'sshSign':
      return { label: 'SSH Agent Sign', icon: <KeyRound size={13} /> };
  }
}

export const AuthHostView: React.FC<AuthHostViewProps> = ({
  approvals,
  onResolve,
  onRefresh,
}) => {
  const [sasInputs, setSasInputs] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);

  const pending = approvals.filter((a) => a.status === 'pending');
  const history = approvals.filter((a) => a.status !== 'pending');

  async function handleAction(req: ApprovalRequest, approved: boolean) {
    setError(null);
    try {
      const code = req.kind === 'nmhPairing' ? (sasInputs[req.id] ?? req.sasCode ?? undefined) : undefined;
      await onResolve(req.id, approved, code);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  return (
    <div style={{ padding: 20, overflowY: 'auto', flex: 1 }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 14 }}>
        <div>
          <h2 style={{ margin: 0, display: 'flex', alignItems: 'center', gap: 8 }}>
            <ShieldCheck size={20} color="#10b981" />
            Authorization Host
          </h2>
          <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
            Approve or deny Browser Extension E2E Native Messaging pairing (6-digit SAS), WebAuthn Passkey `UV=1`, CLI unlock, and SSH agent signing requests.
          </div>
        </div>
        <button type="button" className="btn btn-sm" onClick={() => void onRefresh()}>
          Refresh Queue
        </button>
      </div>

      {error && (
        <div
          role="alert"
          className="card"
          style={{ borderColor: 'rgba(239, 68, 68, 0.5)', background: 'var(--danger-dim)', color: '#fca5a5' }}
        >
          {error}
        </div>
      )}

      <div className="card">
        <div className="card-header">
          <div className="card-title">Pending Authorization Requests ({pending.length})</div>
        </div>
        {pending.length === 0 ? (
          <div style={{ color: 'var(--text-muted)', fontSize: 12 }}>
            No pending browser extension, passkey, CLI, or SSH prompts.
          </div>
        ) : (
          pending.map((req) => {
            const meta = kindBadge(req.kind);
            return (
              <div
                key={req.id}
                style={{
                  border: '1px solid var(--border-strong)',
                  borderRadius: 9,
                  padding: 14,
                  marginBottom: 10,
                  background: 'var(--bg-elevated)',
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 8, flexWrap: 'wrap', gap: 6 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <span className="pill info">
                      {meta.icon}
                      {meta.label}
                    </span>
                    {req.uvRequired && <span className="pill emerald mono">UV=1</span>}
                  </div>
                  <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                    {formatRelativeTime(req.createdAt)}
                  </span>
                </div>

                <div style={{ fontWeight: 600, fontSize: 14, marginBottom: 6 }}>{req.summary}</div>

                <div style={{ fontSize: 12, color: 'var(--text-secondary)', display: 'flex', flexWrap: 'wrap', gap: 12, marginBottom: 10 }}>
                  {req.origin && (
                    <span>Origin: <span className="mono">{req.origin}</span></span>
                  )}
                  {req.rpId && (
                    <span>RP ID: <span className="mono">{req.rpId}</span></span>
                  )}
                  {req.userName && (
                    <span>User: <span className="mono">{req.userName}</span></span>
                  )}
                  {req.peerProcess && (
                    <span>Process: <span className="mono">{req.peerProcess}{req.peerPid ? ` (PID ${req.peerPid})` : ''}</span></span>
                  )}
                  {req.keyId && (
                    <span>Key: <span className="mono">{req.keyId}</span></span>
                  )}
                  {req.sshNamespace && (
                    <span>Namespace: <span className="mono">{req.sshNamespace}</span></span>
                  )}
                </div>

                {req.kind === 'nmhPairing' && req.sasCode && (
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: 12,
                      padding: 10,
                      borderRadius: 8,
                      background: 'var(--accent-dim)',
                      border: '1px solid var(--accent-border)',
                      marginBottom: 10,
                      flexWrap: 'wrap',
                    }}
                  >
                    <div>
                      <div style={{ fontSize: 11, color: 'var(--text-secondary)' }}>6-Digit SAS Code</div>
                      <div className="mono" style={{ fontSize: 20, fontWeight: 800, color: '#34d399', letterSpacing: '0.14em' }}>
                        {req.sasCode}
                      </div>
                    </div>
                    <input
                      type="text"
                      className="input mono"
                      style={{ width: 180 }}
                      placeholder="Confirm 6-digit SAS"
                      value={sasInputs[req.id] ?? ''}
                      onChange={(e) =>
                        setSasInputs((prev) => ({ ...prev, [req.id]: e.target.value }))
                      }
                    />
                  </div>
                )}

                <div style={{ display: 'flex', gap: 8 }}>
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => void handleAction(req, true)}
                  >
                    <CheckCircle2 size={14} />
                    Approve
                  </button>
                  <button
                    type="button"
                    className="btn btn-danger btn-sm"
                    onClick={() => void handleAction(req, false)}
                  >
                    <XCircle size={14} />
                    Deny
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>

      {history.length > 0 && (
        <div className="card">
          <div className="card-header">
            <div className="card-title">Recent Decisions ({history.length})</div>
          </div>
          {history.map((req) => (
            <div key={req.id} className="field-row">
              <div style={{ flex: 1 }}>
                <div style={{ fontWeight: 600 }}>{req.summary}</div>
                <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                  {req.origin || req.peerProcess || req.id} · {formatRelativeTime(req.createdAt)}
                </div>
              </div>
              <span className={`pill ${req.status === 'approved' ? 'emerald' : 'danger'}`}>
                {req.status}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
