import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  GitFork,
  Laptop,
  Link2,
  QrCode,
  RefreshCw,
  ShieldAlert,
  UserPlus,
  Users,
  XCircle,
} from 'lucide-react';
import type {
  AccountCheck,
  DeviceTree,
  DeviceTreeNode,
  MemberInfo,
  PairingSession,
  ReauthInput,
  RootAuthInput,
  VaultSummary,
} from '../types';
import { formatRelativeTime } from '../utils/format';
import { isPairingFinished, isPairingUnsuccessful } from '../utils/pairing';

interface DevicesTeamViewProps {
  vaults: VaultSummary[];
  initialVault: string;
  onGetDeviceTree: () => Promise<DeviceTree>;
  onRevokeDevice: (deviceId: string, auth?: RootAuthInput) => Promise<string[]>;
  onStartPairingSponsor: (
    ticket?: string,
    rootAuth?: RootAuthInput,
    reauth?: ReauthInput,
  ) => Promise<PairingSession>;
  onStartPairingJoiner: (deviceName: string, kind: string, ticket?: string) => Promise<PairingSession>;
  onPairingStatus: (sessionId: string) => Promise<PairingSession>;
  onRespondPairing: (sessionId: string, approved: boolean) => Promise<PairingSession>;
  onListMembers: (vault: string) => Promise<MemberInfo[]>;
  onCheckAccount: (handleOrDid: string) => Promise<AccountCheck>;
  onConfirmAccount: (
    did: string,
    fingerprint: string,
    reauth: ReauthInput,
  ) => Promise<AccountCheck>;
  onShareVault: (
    vault: string,
    did: string,
    role: string,
    ttlSecs?: number,
    reauth?: ReauthInput,
  ) => Promise<string>;
  onUnshareVault: (vault: string, did: string) => Promise<number>;
  onSweepVault: (vault: string) => Promise<string[]>;
  onRotateVault: (vault: string) => Promise<number>;
}

const TTL_PRESETS: Array<{ label: string; secs: number | undefined }> = [
  { label: 'No Expiry', secs: undefined },
  { label: '30 minutes', secs: 1800 },
  { label: '12 hours', secs: 43200 },
  { label: '7 days', secs: 604800 },
  { label: '30 days', secs: 2592000 },
];

export const DevicesTeamView: React.FC<DevicesTeamViewProps> = ({
  vaults,
  initialVault,
  onGetDeviceTree,
  onRevokeDevice,
  onStartPairingSponsor,
  onStartPairingJoiner,
  onPairingStatus,
  onRespondPairing,
  onListMembers,
  onCheckAccount,
  onConfirmAccount,
  onShareVault,
  onUnshareVault,
  onSweepVault,
  onRotateVault,
}) => {
  const [tree, setTree] = useState<DeviceTree | null>(null);
  const [hoveredRevokeId, setHoveredRevokeId] = useState<string | null>(null);
  const [selectedRevokeTarget, setSelectedRevokeTarget] = useState<DeviceTreeNode | null>(null);

  // Pairing
  const [pairingMode, setPairingMode] = useState<'sponsor' | 'joiner'>('sponsor');
  const [pairingTicketInput, setPairingTicketInput] = useState('');
  const [joinerName, setJoinerName] = useState('Desktop Workstation');
  const [joinerKind, setJoinerKind] = useState<'full' | 'machine'>('full');
  const [pairingSession, setPairingSession] = useState<PairingSession | null>(null);
  const [sponsorReauthKind, setSponsorReauthKind] = useState<'passphrase' | 'hardwareKey'>('passphrase');
  const [sponsorReauthPassphrase, setSponsorReauthPassphrase] = useState('');

  // Team & Member management
  const [selectedVault, setSelectedVault] = useState(initialVault || vaults[0]?.vault || '');
  const [members, setMembers] = useState<MemberInfo[]>([]);
  const [inviteHandle, setInviteHandle] = useState('');
  const [checkedAccount, setCheckedAccount] = useState<AccountCheck | null>(null);
  const [inviteRole, setInviteRole] = useState<'reader' | 'writer' | 'owner'>('reader');
  const [inviteTtlIdx, setInviteTtlIdx] = useState(0);
  const [inviteDeepLink, setInviteDeepLink] = useState<string | null>(null);
  const [memberReauthKind, setMemberReauthKind] = useState<'passphrase' | 'hardwareKey'>('passphrase');
  const [memberReauthPassphrase, setMemberReauthPassphrase] = useState('');


  const [banner, setBanner] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function loadAll() {
    setError(null);
    try {
      const t = await onGetDeviceTree();
      setTree(t);
      if (selectedVault) {
        const m = await onListMembers(selectedVault);
        setMembers(m);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [selectedVault]);

  useEffect(() => {
    if (!pairingSession || isPairingFinished(pairingSession.state)) {
      return;
    }
    const timer = setInterval(() => {
      void onPairingStatus(pairingSession.sessionId).then(setPairingSession).catch(() => {});
    }, 1000);
    return () => clearInterval(timer);
  }, [pairingSession, onPairingStatus]);

  const highlightedCascade = new Set<string>();
  if (tree && hoveredRevokeId) {
    highlightedCascade.add(hoveredRevokeId);
    const node = tree.nodes.find((n) => n.deviceId === hoveredRevokeId);
    for (const cid of node?.cascadeRevokeIds ?? []) {
      highlightedCascade.add(cid);
    }
  }

  async function confirmRevoke() {
    if (!selectedRevokeTarget) return;
    setError(null);
    try {
      const auth: RootAuthInput = {kind: 'passkey'};
      const rotated = await onRevokeDevice(selectedRevokeTarget.deviceId, auth);
      setBanner(
        `Revoked ${selectedRevokeTarget.name} (and ${selectedRevokeTarget.cascadeRevokeIds.length} vouched descendants). Rotated ${rotated.length} vault(s).`,
      );
      setSelectedRevokeTarget(null);
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function startPairing() {
    setError(null);
    let sponsorReauth: ReauthInput | undefined;
    if (pairingMode === 'sponsor') {
      if (sponsorReauthKind === 'passphrase' && !sponsorReauthPassphrase) {
        setError('Enter your keyring passphrase (or select hardware key) to sponsor a new device.');
        return;
      }
      sponsorReauth =
        sponsorReauthKind === 'passphrase'
          ? { kind: 'passphrase', passphrase: sponsorReauthPassphrase }
          : { kind: 'hardwareKey' };
      setSponsorReauthPassphrase('');
    }
    try {
      const sess =
        pairingMode === 'sponsor'
          ? await onStartPairingSponsor(pairingTicketInput || undefined, undefined, sponsorReauth)
          : await onStartPairingJoiner(joinerName, joinerKind, pairingTicketInput || undefined);
      setPairingSession(sess);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function respondSas(approved: boolean) {
    if (!pairingSession) return;
    setError(null);
    try {
      const next = await onRespondPairing(pairingSession.sessionId, approved);
      setPairingSession(next);
      if (approved) {
        await loadAll();
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleCheckMember() {
    if (!inviteHandle.trim()) return;
    setError(null);
    try {
      const check = await onCheckAccount(inviteHandle);
      setCheckedAccount(check);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleShareMember() {
    if (!checkedAccount || !selectedVault) return;
    setError(null);
    const needsReauth = !checkedAccount.confirmed || inviteRole === 'owner';
    let memberReauth: ReauthInput | undefined;
    if (needsReauth) {
      if (memberReauthKind === 'passphrase' && !memberReauthPassphrase) {
        setError('Fresh re-authentication is required to confirm a fingerprint or grant Owner role.');
        return;
      }
      memberReauth =
        memberReauthKind === 'passphrase'
          ? { kind: 'passphrase', passphrase: memberReauthPassphrase }
          : { kind: 'hardwareKey' };
      setMemberReauthPassphrase('');
    }
    try {
      if (!checkedAccount.confirmed && memberReauth) {
        const pinned = await onConfirmAccount(
          checkedAccount.did,
          checkedAccount.fingerprint,
          memberReauth,
        );
        setCheckedAccount(pinned);
      }
      const ttlSecs = TTL_PRESETS[inviteTtlIdx]?.secs;
      const link = await onShareVault(
        selectedVault,
        checkedAccount.did,
        inviteRole,
        ttlSecs,
        inviteRole === 'owner' ? memberReauth : undefined,
      );
      setInviteDeepLink(link);
      setBanner(`Shared vault with ${checkedAccount.did} (${inviteRole}).`);
      await loadAll();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  function renderTreeNodes(parentIssuer: string | null, depth: number): React.ReactNode {
    if (!tree) return null;
    const nodes = tree.nodes.filter((n) => n.issuer === parentIssuer);
    return nodes.map((node) => {
      const isHighlighted = highlightedCascade.has(node.deviceId);
      return (
        <div key={node.deviceId} style={{ marginLeft: depth * 22 }}>
          <div
            className={`tree-node ${isHighlighted ? 'cascade-highlight' : ''} ${node.revoked ? 'revoked' : ''}`}
            onMouseEnter={() => !node.revoked && setHoveredRevokeId(node.deviceId)}
            onMouseLeave={() => setHoveredRevokeId(null)}
          >
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <Laptop size={15} color={node.isCurrentDevice ? '#10b981' : '#94a3b8'} />
                <strong>{node.name}</strong>
                <span className="pill mono">{node.kind}</span>
                {node.isCurrentDevice && <span className="pill emerald">This Device</span>}
                {node.issuer && (
                  <span className="pill info">Vouched by {node.issuer}</span>
                )}
                {node.revoked && <span className="pill danger">Revoked</span>}
                {isHighlighted && !node.revoked && node.deviceId !== hoveredRevokeId && (
                  <span className="pill danger">Cascade Revoke</span>
                )}
              </div>
              {!node.revoked && (
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  disabled={node.wouldRevokeSelf}
                  title={
                    node.wouldRevokeSelf
                      ? 'Cannot revoke current device or its vouching ancestor'
                      : `Revoke ${node.name} and ${node.cascadeRevokeIds.length} vouched child(ren)`
                  }
                  onMouseEnter={() => setHoveredRevokeId(node.deviceId)}
                  onMouseLeave={() => setHoveredRevokeId(null)}
                  onClick={() => setSelectedRevokeTarget(node)}
                >
                  Revoke{node.cascadeRevokeIds.length > 0 ? ` (+${node.cascadeRevokeIds.length})` : ''}
                </button>
              )}
            </div>
            <div className="mono" style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 4 }}>
              ID: {node.deviceId}
            </div>
          </div>
          {renderTreeNodes(node.deviceId, depth + 1)}
        </div>
      );
    });
  }

  return (
    <div style={{ padding: 20, overflowY: 'auto', flex: 1 }}>
      <h2 style={{ marginTop: 0, display: 'flex', alignItems: 'center', gap: 8 }}>
        <Users size={20} color="#10b981" />
        Devices, Team Access &amp; Emergency Recovery
      </h2>

      {banner && <div className="pill emerald" style={{ marginBottom: 12 }}>{banner}</div>}
      {error && (
        <div
          role="alert"
          className="card"
          style={{ borderColor: 'rgba(239, 68, 68, 0.5)', background: 'var(--danger-dim)', color: '#fca5a5' }}
        >
          {error}
        </div>
      )}

      <div className="grid-2" style={{ alignItems: 'start' }}>
        {/* Left: Visual Device Vouch Tree & Cascade Revocation */}
        <div className="card">
          <div className="card-header">
            <div className="card-title">
              <GitFork size={14} />
              Device Vouch Tree (Cascade Revocation Preview)
            </div>
            <button type="button" className="btn btn-sm" onClick={() => void loadAll()}>
              <RefreshCw size={12} />
            </button>
          </div>
          {tree && (
            <div style={{ fontSize: 11, color: 'var(--text-secondary)', marginBottom: 10 }}>
              Root Fingerprint: <span className="mono">{tree.rootFingerprint.slice(0, 24)}...</span>
              <br />
              Hover any <strong>Revoke</strong> button to highlight all vouched descendants that will be transitively revoked.
            </div>
          )}
          {renderTreeNodes(null, 0)}

          {selectedRevokeTarget && (
            <div
              style={{
                marginTop: 12,
                padding: 12,
                borderRadius: 8,
                border: '1px solid rgba(239, 68, 68, 0.5)',
                background: 'var(--danger-dim)',
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 6 }}>
                <ShieldAlert size={16} color="#f87171" />
                <strong>Confirm Revocation of {selectedRevokeTarget.name}</strong>
              </div>
              <div style={{ fontSize: 12, marginBottom: 8 }}>
                This revokes {selectedRevokeTarget.cascadeRevokeIds.length + 1} device(s) and rotates every owned vault.
              </div>
              <p>Verify your account security key to revoke this device.</p>
              <div style={{ display: 'flex', gap: 8 }}>
                <button type="button" className="btn btn-danger btn-sm" onClick={() => void confirmRevoke()}>
                  Confirm Revoke &amp; Rotate
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => {
                    setSelectedRevokeTarget(null);
                  }}
                >
                  Cancel
                </button>
              </div>
            </div>
          )}
        </div>

        {/* Right: QR Device Pairing (Sponsor & Joiner + 8-digit SAS) */}
        <div className="card">
          <div className="card-header">
            <div className="card-title">
              <QrCode size={14} />
              QR Device Pairing (Sponsor &amp; Joiner + 8-digit SAS)
            </div>
          </div>

          <div style={{ display: 'flex', gap: 8, marginBottom: 12 }}>
            <button
              type="button"
              className={`btn btn-sm ${pairingMode === 'sponsor' ? 'btn-primary' : ''}`}
              onClick={() => {
                setPairingMode('sponsor');
                setPairingSession(null);
              }}
            >
              Sponsor (Add Device)
            </button>
            <button
              type="button"
              className={`btn btn-sm ${pairingMode === 'joiner' ? 'btn-primary' : ''}`}
              onClick={() => {
                setPairingMode('joiner');
                setPairingSession(null);
              }}
            >
              Joiner (Enroll This Device)
            </button>
          </div>

          {pairingMode === 'sponsor' && (
            <div className="grid-2" style={{ marginBottom: 10 }}>
              <select
                className="select"
                value={sponsorReauthKind}
                onChange={(e) => setSponsorReauthKind(e.target.value as 'passphrase' | 'hardwareKey')}
              >
                <option value="passphrase">Re-auth: Passphrase</option>
                <option value="hardwareKey">Re-auth: Hardware Key</option>
              </select>
              {sponsorReauthKind === 'passphrase' && (
                <input
                  type="password"
                  className="input"
                  placeholder="Keyring passphrase (required to sponsor)"
                  value={sponsorReauthPassphrase}
                  onChange={(e) => setSponsorReauthPassphrase(e.target.value)}
                />
              )}
            </div>
          )}

          {pairingMode === 'joiner' && (
            <div className="grid-2" style={{ marginBottom: 10 }}>
              <input
                type="text"
                className="input"
                placeholder="Device Name"
                value={joinerName}
                onChange={(e) => setJoinerName(e.target.value)}
              />
              <select
                className="select"
                value={joinerKind}
                onChange={(e) => setJoinerKind(e.target.value as 'full' | 'machine')}
              >
                <option value="full">Full Device</option>
                <option value="machine">Machine Device</option>
              </select>
            </div>
          )}

          <div style={{ display: 'flex', gap: 8, marginBottom: 12 }}>
            <input
              type="text"
              className="input mono"
              placeholder="Optional: paste dernpair:... ticket (or leave empty to generate QR)"
              value={pairingTicketInput}
              onChange={(e) => setPairingTicketInput(e.target.value)}
            />
            <button type="button" className="btn btn-primary btn-sm" onClick={() => void startPairing()}>
              Start Pairing
            </button>
          </div>

          {pairingSession && (
            <div
              style={{
                border: '1px solid var(--border-strong)',
                borderRadius: 10,
                padding: 14,
                background: 'var(--bg-elevated)',
              }}
            >
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 10 }}>
                <span className="pill info">{pairingSession.mode.toUpperCase()}</span>
                <span className={`pill ${pairingSession.state === 'Done' ? 'emerald' : isPairingUnsuccessful(pairingSession.state) ? 'danger' : 'amber'}`}>
                  {pairingSession.state}
                </span>
              </div>

              {pairingSession.qrSvg && (
                <div style={{ display: 'flex', gap: 14, alignItems: 'center', marginBottom: 12, flexWrap: 'wrap' }}>
                  <div
                    className="qr-frame"
                    aria-label="Pairing QR Code"
                    dangerouslySetInnerHTML={{ __html: pairingSession.qrSvg }}
                  />
                  {pairingSession.ticket && (
                    <div style={{ flex: 1, minWidth: 180 }}>
                      <div style={{ fontSize: 11, color: 'var(--text-muted)', marginBottom: 4 }}>
                        Pairing Ticket
                      </div>
                      <div className="mono" style={{ fontSize: 11, wordBreak: 'break-all' }}>
                        {pairingSession.ticket}
                      </div>
                    </div>
                  )}
                </div>
              )}

              {pairingSession.sasCode && (
                <div
                  style={{
                    border: '1px solid var(--accent-border)',
                    borderRadius: 8,
                    padding: 12,
                    background: 'var(--accent-dim)',
                    marginBottom: 10,
                  }}
                >
                  <div style={{ fontSize: 11, color: 'var(--text-secondary)', marginBottom: 4 }}>
                    8-Digit SAS Verification Code — confirm both screens match:
                  </div>
                  <div className="mono" style={{ fontSize: 24, fontWeight: 800, letterSpacing: '0.12em', color: '#34d399' }}>
                    {pairingSession.sasCode}
                  </div>
                  {pairingSession.peerDeviceName && (
                    <div style={{ fontSize: 12, marginTop: 4 }}>
                      Device: <strong>{pairingSession.peerDeviceName}</strong> ({pairingSession.peerDeviceKind})
                    </div>
                  )}
                </div>
              )}

              {pairingSession.state === 'AwaitingApproval' && (
                <div style={{ display: 'flex', gap: 8 }}>
                  <button type="button" className="btn btn-primary btn-sm" onClick={() => void respondSas(true)}>
                    <CheckCircle2 size={14} />
                    Codes Match — Approve
                  </button>
                  <button type="button" className="btn btn-danger btn-sm" onClick={() => void respondSas(false)}>
                    <XCircle size={14} />
                    Reject
                  </button>
                </div>
              )}
              {pairingSession.error && (
                <div style={{ color: '#fca5a5', fontSize: 12, marginTop: 8 }}>{pairingSession.error}</div>
              )}
            </div>
          )}
        </div>
      </div>

      {/* Team Members, Roles & TTL Grants */}
      <div className="card">
        <div className="card-header">
          <div className="card-title">
            <Users size={14} />
            Vault Members, Roles &amp; Time-Limited (TTL) Grants
          </div>
          <div style={{ display: 'flex', gap: 8 }}>
            <select
              className="select"
              style={{ width: 200 }}
              value={selectedVault}
              onChange={(e) => setSelectedVault(e.target.value)}
            >
              {vaults.map((v) => (
                <option key={v.vault} value={v.vault}>
                  {v.name} (epoch {v.epoch})
                </option>
              ))}
            </select>
            <button
              type="button"
              className="btn btn-sm"
              onClick={async () => {
                const removed = await onSweepVault(selectedVault);
                setBanner(`Swept ${removed.length} expired grant(s) and rotated revoked devices.`);
                await loadAll();
              }}
            >
              Sweep Expired
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={async () => {
                const epoch = await onRotateVault(selectedVault);
                setBanner(`Rotated vault key to epoch ${epoch}.`);
                await loadAll();
              }}
            >
              Rotate Key
            </button>
          </div>
        </div>

        {/* Share with member */}
        <div style={{ display: 'flex', gap: 8, marginBottom: 12, flexWrap: 'wrap' }}>
          <input
            type="text"
            className="input"
            style={{ flex: 1, minWidth: 200 }}
            placeholder="Handle (alice.bsky.social) or DID (did:plc:...)"
            value={inviteHandle}
            onChange={(e) => setInviteHandle(e.target.value)}
          />
          <button type="button" className="btn btn-sm" onClick={() => void handleCheckMember()}>
            <UserPlus size={13} />
            Verify Fingerprint
          </button>
        </div>

        {checkedAccount && (
          <div
            style={{
              border: '1px solid var(--border-strong)',
              borderRadius: 8,
              padding: 10,
              marginBottom: 12,
              background: 'var(--bg-elevated)',
            }}
          >
            <div style={{ fontSize: 12, marginBottom: 6 }}>
              DID: <span className="mono">{checkedAccount.did}</span> · Fingerprint:{' '}
              <span className="mono">{checkedAccount.fingerprint.slice(0, 24)}...</span>
            </div>
            {(!checkedAccount.confirmed || inviteRole === 'owner') && (
              <div style={{ display: 'flex', gap: 8, marginTop: 8, flexWrap: 'wrap' }}>
                <select
                  className="select"
                  style={{ width: 190 }}
                  value={memberReauthKind}
                  onChange={(e) =>
                    setMemberReauthKind(e.target.value as 'passphrase' | 'hardwareKey')
                  }
                >
                  <option value="passphrase">Re-auth: Passphrase</option>
                  <option value="hardwareKey">Re-auth: Hardware Key</option>
                </select>
                {memberReauthKind === 'passphrase' && (
                  <input
                    type="password"
                    className="input"
                    style={{ flex: 1, minWidth: 180 }}
                    placeholder="Keyring passphrase to confirm/grant"
                    value={memberReauthPassphrase}
                    onChange={(e) => setMemberReauthPassphrase(e.target.value)}
                  />
                )}
              </div>
            )}
            <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
              <select
                className="select"
                style={{ width: 130 }}
                value={inviteRole}
                onChange={(e) => setInviteRole(e.target.value as 'reader' | 'writer' | 'owner')}
              >
                <option value="reader">reader</option>
                <option value="writer">writer</option>
                <option value="owner">owner</option>
              </select>
              <select
                className="select"
                style={{ width: 150 }}
                value={inviteTtlIdx}
                onChange={(e) => setInviteTtlIdx(Number(e.target.value))}
              >
                {TTL_PRESETS.map((p, idx) => (
                  <option key={p.label} value={idx}>
                    {p.label}
                  </option>
                ))}
              </select>
              <button type="button" className="btn btn-primary btn-sm" onClick={() => void handleShareMember()}>
                Confirm Fingerprint &amp; Grant Access
              </button>
            </div>
          </div>
        )}

        {inviteDeepLink && (
          <div className="pill info mono" style={{ marginBottom: 12, wordBreak: 'break-all' }}>
            <Link2 size={12} />
            {inviteDeepLink}
          </div>
        )}

        {members.map((m) => (
          <div key={m.did} className="field-row">
            <div style={{ flex: 1 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <span className="mono" style={{ fontWeight: 600 }}>{m.did}</span>
                <span className="pill emerald mono">{m.role}</span>
                {m.isSelf && <span className="pill info">You</span>}
                {m.expiresAt && (
                  <span className={`pill ${m.expired ? 'danger' : 'amber'}`}>
                    {m.expired ? 'Expired' : `Expires ${formatRelativeTime(m.expiresAt)}`}
                  </span>
                )}
                {!m.confirmed && <span className="pill amber">Unconfirmed</span>}
              </div>
              {m.fingerprint && (
                <div className="mono" style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                  Anchor: {m.fingerprint.slice(0, 24)}...
                </div>
              )}
            </div>
            {!m.isSelf && (
              <button
                type="button"
                className="btn btn-danger btn-sm"
                onClick={async () => {
                  await onUnshareVault(selectedVault, m.did);
                  setBanner(`Removed ${m.did} and rotated vault key.`);
                  await loadAll();
                }}
              >
                Remove &amp; Rotate
              </button>
            )}
          </div>
        ))}
      </div>

    </div>
  );
};
