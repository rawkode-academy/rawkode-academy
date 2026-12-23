import React, { useState } from 'react';
import {
  AlertTriangle,
  Archive,
  CheckCircle2,
  Download,
  FileUp,
  FolderOpen,
  Lock,
  RotateCcw,
  ShieldCheck,
  Upload,
} from 'lucide-react';
import type {
  BackupExportSummary,
  BackupHeader,
  ImportApplyReport,
  ImportConflictPolicy,
  ImportFormat,
  ImportOverrideInput,
  ImportPreview,
  ImportPreviewInput,
  ImportWarning,
  ReauthInput,
} from '../types';
import { formatBytes, formatRelativeTime } from '../utils/format';

interface ImportBackupViewProps {
  onPreviewImport: (input: ImportPreviewInput) => Promise<ImportPreview>;
  onCommitImport: (
    previewId: string,
    defaultPolicy: ImportConflictPolicy,
    overrides: ImportOverrideInput[],
    newVaultPersonal: boolean,
    continueOnItemError: boolean,
  ) => Promise<ImportApplyReport>;
  onCancelImport: (previewId: string) => Promise<void>;
  onInspectBackup: (dataB64: string) => Promise<BackupHeader>;
  onExportBackup: (reauth: ReauthInput, backupPassword: string) => Promise<BackupExportSummary>;
  onOpenBackupsFolder: () => Promise<void>;
  onRestoreBackup: (
    backupPassword: string,
    defaultPolicy: ImportConflictPolicy,
    newVaultPersonal: boolean,
    dataB64: string,
  ) => Promise<ImportApplyReport>;
  onWorkspaceChanged: () => Promise<void>;
}

const IMPORT_FORMATS: Array<{ value: ImportFormat; label: string; accept: string }> = [
  { value: 'onePux', label: '1Password (.1pux)', accept: '.1pux,.zip' },
  { value: 'onePasswordCsv', label: '1Password (CSV)', accept: '.csv' },
  { value: 'bitwardenJson', label: 'Bitwarden / Vaultwarden (JSON)', accept: '.json' },
  { value: 'bitwardenCsv', label: 'Bitwarden / Vaultwarden (CSV)', accept: '.csv' },
  { value: 'kdbx', label: 'KeePassXC / KeePass2 (.kdbx v3/v4)', accept: '.kdbx' },
  { value: 'applePasswordsCsv', label: 'Apple Passwords (CSV)', accept: '.csv' },
  { value: 'chromeCsv', label: 'Google Chrome (CSV)', accept: '.csv' },
  { value: 'edgeCsv', label: 'Microsoft Edge (CSV)', accept: '.csv' },
  { value: 'firefoxCsv', label: 'Mozilla Firefox (CSV)', accept: '.csv' },
  { value: 'browserCsv', label: 'Browser CSV (Auto-Detect)', accept: '.csv' },
  { value: 'dotEnv', label: 'Developer .env', accept: '.env,text/plain' },
  { value: 'jsonSecrets', label: 'Developer JSON Secrets', accept: '.json' },
  { value: 'fidoCxf', label: 'FIDO Passkey Batch (CXF JSON)', accept: '.json' },
  { value: 'dernBackup', label: 'Dern Backup (.dern-backup)', accept: '.dern-backup' },
];

const NEW_VAULT = 'new';

function arrayBufferToBase64(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let bin = '';
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]!);
  }
  return btoa(bin);
}

/** Everything an import or a restore changed or left out, in full. */
const ReportWarnings: React.FC<{ warnings: ImportWarning[] }> = ({ warnings }) =>
  warnings.length === 0 ? null : (
    <div role="alert" style={{ marginTop: 8, fontSize: 12, color: '#fcd34d' }}>
      <strong>Check these before you delete the original ({warnings.length}):</strong>
      <ul style={{ margin: '4px 0 0', paddingLeft: 18, maxHeight: 220, overflowY: 'auto' }}>
        {warnings.map((w, idx) => (
          <li key={idx}>
            {[w.vaultName, w.itemName].filter(Boolean).join(' / ')}
            {w.vaultName || w.itemName ? ': ' : ''}
            {w.message}
          </li>
        ))}
      </ul>
    </div>
  );

export const ImportBackupView: React.FC<ImportBackupViewProps> = ({
  onPreviewImport,
  onCommitImport,
  onCancelImport,
  onInspectBackup,
  onExportBackup,
  onOpenBackupsFolder,
  onRestoreBackup,
  onWorkspaceChanged,
}) => {
  // Import wizard state
  const [format, setFormat] = useState<ImportFormat>('bitwardenJson');
  const [fileName, setFileName] = useState('');
  const [fileB64, setFileB64] = useState<string | null>(null);
  const [keyfileB64, setKeyfileB64] = useState<string | null>(null);
  const [importPassword, setImportPassword] = useState('');
  const [vaultName, setVaultName] = useState('Personal');
  const [itemName, setItemName] = useState('env');
  const [smartSplit, setSmartSplit] = useState(true);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [defaultPolicy, setDefaultPolicy] = useState<ImportConflictPolicy>('rename');
  // Where each vault in the file goes, by its name there: a vault reference,
  // or NEW_VAULT. Missing until the user chooses.
  const [targets, setTargets] = useState<Record<string, string>>({});
  const [overrides, setOverrides] = useState<Record<string, ImportConflictPolicy>>({});
  const [newVaultPersonal, setNewVaultPersonal] = useState(true);
  const [continueOnError, setContinueOnError] = useState(false);
  const [importReport, setImportReport] = useState<ImportApplyReport | null>(null);

  // Encrypted .dern-backup Export & Restore wizard state
  const [exportPassword, setExportPassword] = useState('');
  const [exportConfirm, setExportConfirm] = useState('');
  // Whoever exports chooses the backup password, so Rust asks for fresh
  // proof that it is the user: the keyring passphrase or the hardware key.
  const [exportReauthKind, setExportReauthKind] = useState<ReauthInput['kind']>('passphrase');
  const [exportReauthPassphrase, setExportReauthPassphrase] = useState('');
  const [exportSummary, setExportSummary] = useState<BackupExportSummary | null>(null);

  const [restoreB64, setRestoreB64] = useState<string | null>(null);
  const [restoreFileName, setRestoreFileName] = useState('');
  const [restoreHeader, setRestoreHeader] = useState<BackupHeader | null>(null);
  const [restorePassword, setRestorePassword] = useState('');
  const [restorePolicy, setRestorePolicy] = useState<ImportConflictPolicy>('rename');
  const [restoreReport, setRestoreReport] = useState<ImportApplyReport | null>(null);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleSelectImportFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    setFileName(file.name);
    const buf = await file.arrayBuffer();
    setFileB64(arrayBufferToBase64(buf));
    setImportReport(null);
  }

  async function handleSelectKeyfile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    const buf = await file.arrayBuffer();
    setKeyfileB64(arrayBufferToBase64(buf));
  }

  async function handleRunPreview(chosen: Record<string, string> = {}) {
    if (!fileB64) {
      setError('Select an import file first.');
      return;
    }
    setBusy(true);
    setError(null);
    setImportReport(null);
    try {
      const res = await onPreviewImport({
        format,
        dataB64: fileB64,
        password: importPassword || null,
        keyfileB64,
        vaultName,
        itemName,
        smartSplit,
        destinations: Object.entries(chosen).map(([sourceVault, target]) => ({
          sourceVault,
          existingVault: target === NEW_VAULT ? null : target,
        })),
      });
      // The earlier dry run is still staged: drop it.
      if (preview) await onCancelImport(preview.previewId);
      setPreview(res);
      setTargets(chosen);
      setOverrides({});
    } catch (err) {
      // What is staged may not match the choices any more: ask again.
      setTargets({});
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  // The duplicates depend on the destinations, so once every vault has one
  // the dry run runs again.
  function handleChooseTarget(sourceVault: string, target: string) {
    if (!preview) return;
    const chosen = { ...targets, [sourceVault]: target };
    setTargets(chosen);
    if (preview.sourceVaults.every((v) => chosen[v.name])) void handleRunPreview(chosen);
  }

  async function handleCommit() {
    if (!preview) return;
    setBusy(true);
    setError(null);
    try {
      const ovList: ImportOverrideInput[] = Object.entries(overrides).map(([k, policy]) => {
        const [vaultName, itemName] = JSON.parse(k) as [string, string];
        return { vaultName, itemName, policy };
      });
      const report = await onCommitImport(
        preview.previewId,
        defaultPolicy,
        ovList,
        newVaultPersonal,
        continueOnError,
      );
      setImportReport(report);
      setPreview(null);
      setImportPassword('');
      setFileB64(null);
      setKeyfileB64(null);
      await onWorkspaceChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleCancelPreview() {
    if (!preview) return;
    setBusy(true);
    try {
      await onCancelImport(preview.previewId);
      setPreview(null);
    } finally {
      setBusy(false);
    }
  }

  async function handleExportBackup(e: React.FormEvent) {
    e.preventDefault();
    if (!exportPassword) {
      setError('Enter a strong backup password.');
      return;
    }
    if (exportPassword !== exportConfirm) {
      setError('Backup passwords do not match.');
      return;
    }
    if (exportReauthKind === 'passphrase' && !exportReauthPassphrase) {
      setError('Enter your keyring passphrase to confirm it is you.');
      return;
    }
    setBusy(true);
    setError(null);
    const pw = exportPassword;
    const reauth: ReauthInput =
      exportReauthKind === 'passphrase'
        ? { kind: 'passphrase', passphrase: exportReauthPassphrase }
        : { kind: 'hardwareKey' };
    setExportPassword('');
    setExportConfirm('');
    setExportReauthPassphrase('');
    try {
      const summary = await onExportBackup(reauth, pw);
      setExportSummary(summary);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleSelectRestoreFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    setRestoreFileName(file.name);
    setRestoreReport(null);
    setError(null);
    const buf = await file.arrayBuffer();
    const b64 = arrayBufferToBase64(buf);
    setRestoreB64(b64);
    try {
      const header = await onInspectBackup(b64);
      setRestoreHeader(header);
    } catch (err) {
      setRestoreHeader(null);
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleRestoreBackup(e: React.FormEvent) {
    e.preventDefault();
    if (!restoreB64 || !restorePassword) {
      setError('Select a .dern-backup archive and enter its decryption password.');
      return;
    }
    setBusy(true);
    setError(null);
    const pw = restorePassword;
    setRestorePassword('');
    try {
      const report = await onRestoreBackup(pw, restorePolicy, true, restoreB64);
      setRestoreReport(report);
      setRestoreB64(null);
      await onWorkspaceChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  const needsTarget =
    preview !== null &&
    preview.asksDestination &&
    preview.sourceVaults.some((v) => !targets[v.name]);
  const activeFormatSpec = IMPORT_FORMATS.find((f) => f.value === format);
  const needsPassword = format === 'kdbx' || format === 'dernBackup';
  const supportsVaultTarget =
    format === 'dotEnv' || format === 'jsonSecrets' || format === 'fidoCxf';

  return (
    <div style={{ padding: 20, overflowY: 'auto', flex: 1 }}>
      <div style={{ marginBottom: 16 }}>
        <h2 style={{ margin: 0, display: 'flex', alignItems: 'center', gap: 8 }}>
          <Archive size={20} color="#10b981" />
          Import &amp; Encrypted Backup Studio
        </h2>
        <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
          Dry-run migration from 1Password, Bitwarden, KeePass KDBX, browsers, .env, and FIDO CXF, plus Argon2id + XChaCha20-Poly1305 `.dern-backup` archives.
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

      <div className="grid-2" style={{ alignItems: 'start' }}>
        {/* Left: Migration Import Wizard */}
        <div className="card">
          <div className="card-header">
            <div className="card-title">
              <FileUp size={14} /> Migration Import Wizard
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div>
              <label
                htmlFor="import-format-select"
                style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
              >
                Source Format
              </label>
              <select
                id="import-format-select"
                className="select"
                value={format}
                onChange={(e) => {
                  setFormat(e.target.value as ImportFormat);
                  setPreview(null);
                  setImportReport(null);
                }}
              >
                {IMPORT_FORMATS.map((f) => (
                  <option key={f.value} value={f.value}>
                    {f.label}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label
                htmlFor="import-file-input"
                style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
              >
                Import File {fileName ? `(${fileName})` : ''}
              </label>
              <input
                id="import-file-input"
                type="file"
                accept={activeFormatSpec?.accept}
                onChange={(e) => void handleSelectImportFile(e)}
              />
            </div>

            {needsPassword && (
              <div>
                <label
                  htmlFor="import-password-input"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  {format === 'kdbx' ? 'KeePass Master Password' : 'Backup Decryption Password'}
                </label>
                <input
                  id="import-password-input"
                  type="password"
                  className="input"
                  value={importPassword}
                  onChange={(e) => setImportPassword(e.target.value)}
                  placeholder="Enter archive password..."
                />
              </div>
            )}

            {format === 'kdbx' && (
              <div>
                <label
                  htmlFor="kdbx-keyfile-input"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  Optional KeePass Keyfile
                </label>
                <input
                  id="kdbx-keyfile-input"
                  type="file"
                  onChange={(e) => void handleSelectKeyfile(e)}
                />
              </div>
            )}

            {supportsVaultTarget && (
              <div className="grid-2">
                <div>
                  <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                    Target Vault Name
                  </label>
                  <input
                    type="text"
                    className="input"
                    value={vaultName}
                    onChange={(e) => setVaultName(e.target.value)}
                  />
                </div>
                {format !== 'fidoCxf' && (
                  <div>
                    <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                      Target Item Name
                    </label>
                    <input
                      type="text"
                      className="input"
                      value={itemName}
                      onChange={(e) => setItemName(e.target.value)}
                    />
                  </div>
                )}
              </div>
            )}

            {format === 'dotEnv' && (
              <label style={{ fontSize: 12 }}>
                <input
                  type="checkbox"
                  checked={smartSplit}
                  onChange={(e) => setSmartSplit(e.target.checked)}
                />{' '}
                Smart Split `DATABASE_URL` into `#Database` and API keys into `#ApiKey`
              </label>
            )}

            <button
              type="button"
              className="btn btn-primary"
              disabled={busy || !fileB64}
              onClick={() => void handleRunPreview()}
            >
              <Upload size={14} />
              {busy ? 'Parsing...' : 'Run Dry-Run Preview'}
            </button>
          </div>

          {preview && (
            <div
              style={{
                marginTop: 14,
                paddingTop: 14,
                borderTop: '1px solid var(--border)',
                display: 'flex',
                flexDirection: 'column',
                gap: 10,
              }}
            >
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 6 }}>
                <strong>Dry-Run Preview ({preview.source})</strong>
                <span className="pill emerald">
                  {preview.totalItems} items · {preview.totalPasskeys} passkeys · {preview.totalAttachments} attachments
                </span>
              </div>

              <div className="pill amber" style={{ whiteSpace: 'normal', borderRadius: 8, padding: '6px 10px' }}>
                <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                <span>{preview.securityReminder}</span>
              </div>

              {preview.asksDestination &&
                preview.sourceVaults.map((v) => (
                  <div key={v.name}>
                    <label
                      htmlFor={`import-target-${v.name}`}
                      style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                    >
                      Import "{v.name}" ({v.itemCount} items) into
                    </label>
                    <select
                      id={`import-target-${v.name}`}
                      className="select"
                      disabled={busy}
                      value={targets[v.name] ?? ''}
                      onChange={(e) => handleChooseTarget(v.name, e.target.value)}
                    >
                      <option value="" disabled>
                        Choose a vault
                      </option>
                      <option value={NEW_VAULT}>A new vault</option>
                      {preview.targetVaults.map((t) => (
                        <option key={t.vault} value={t.vault}>
                          {t.name}
                          {t.vault === v.previousVault && ' (imported here before, updates those items)'}
                        </option>
                      ))}
                    </select>
                  </div>
                ))}

              <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                {preview.plannedVaults.map((v) => (
                  <span key={v.name} className="pill info">
                    Vault "{v.name}": {v.itemCount} items
                  </span>
                ))}
                {Object.entries(preview.typeBreakdown).map(([kind, cnt]) => (
                  <span key={kind} className="pill mono">
                    {kind}: {cnt}
                  </span>
                ))}
              </div>

              {preview.warnings.length > 0 && (
                <div>
                  <div style={{ fontSize: 11, fontWeight: 700, color: 'var(--text-secondary)', marginBottom: 4 }}>
                    Warnings ({preview.warnings.length})
                  </div>
                  {preview.warnings.map((w, idx) => (
                    <div key={idx} style={{ fontSize: 11, color: '#fbbf24', marginBottom: 3 }}>
                      [{w.code}] {w.itemName ? `${w.itemName}: ` : ''}{w.message}
                    </div>
                  ))}
                </div>
              )}

              {preview.conflicts.length > 0 && (
                <div>
                  <div style={{ fontSize: 11, fontWeight: 700, color: '#fca5a5', marginBottom: 6 }}>
                    Detected Conflicts ({preview.conflicts.length})
                  </div>
                  {preview.conflicts.map((c) => {
                    const key = JSON.stringify([c.vaultName, c.importedName]);
                    const policy = overrides[key] ?? defaultPolicy;
                    return (
                      <div key={key} className="field-row">
                        <div style={{ flex: 1 }}>
                          <div style={{ fontWeight: 600 }}>{c.importedName}</div>
                          <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                            {c.vaultName} · matches "{c.existingName}" ({c.reason})
                          </div>
                        </div>
                        <select
                          aria-label={`Conflict policy for ${c.importedName}`}
                          className="select"
                          style={{ width: 130 }}
                          value={policy}
                          onChange={(e) =>
                            setOverrides((prev) => ({
                              ...prev,
                              [key]: e.target.value as ImportConflictPolicy,
                            }))
                          }
                        >
                          <option value="merge">Merge</option>
                          <option value="skip">Skip</option>
                          <option value="rename">Rename Copy</option>
                          <option value="overwrite">Overwrite</option>
                        </select>
                      </div>
                    );
                  })}
                </div>
              )}

              <div className="grid-2">
                <div>
                  <label
                    htmlFor="default-conflict-policy"
                    style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                  >
                    Default Conflict Policy
                  </label>
                  <select
                    id="default-conflict-policy"
                    className="select"
                    value={defaultPolicy}
                    onChange={(e) => setDefaultPolicy(e.target.value as ImportConflictPolicy)}
                  >
                    <option value="merge">Merge (preserve TOTP &amp; passkeys)</option>
                    <option value="skip">Skip Duplicates</option>
                    <option value="rename">Rename Copy</option>
                    <option value="overwrite">Overwrite Existing</option>
                  </select>
                </div>
                <div style={{ display: 'flex', flexDirection: 'column', justifyContent: 'flex-end', gap: 4 }}>
                  <label style={{ fontSize: 12 }}>
                    <input
                      type="checkbox"
                      checked={newVaultPersonal}
                      onChange={(e) => setNewVaultPersonal(e.target.checked)}
                    />{' '}
                    Create new vaults as Personal
                  </label>
                  <label style={{ fontSize: 12 }}>
                    <input
                      type="checkbox"
                      checked={continueOnError}
                      onChange={(e) => setContinueOnError(e.target.checked)}
                    />{' '}
                    Continue if CUE rejects an item
                  </label>
                </div>
              </div>

              <div style={{ display: 'flex', gap: 8 }}>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy || needsTarget}
                  onClick={() => void handleCommit()}
                >
                  <CheckCircle2 size={14} />
                  Commit Import ({preview.totalItems} items)
                </button>
                <button
                  type="button"
                  className="btn"
                  disabled={busy}
                  onClick={() => void handleCancelPreview()}
                >
                  Cancel
                </button>
              </div>
            </div>
          )}

          {importReport && (
            <div
              style={{
                marginTop: 14,
                padding: 12,
                borderRadius: 8,
                background: 'var(--accent-dim)',
                border: '1px solid var(--accent-border)',
              }}
            >
              <div style={{ fontWeight: 700, color: '#34d399', marginBottom: 4 }}>
                {importReport.warnings.length === 0
                  ? 'Import Committed Cleanly'
                  : 'Import Committed With Warnings'}
              </div>
              <div style={{ fontSize: 12 }}>
                Written: <strong>{importReport.writtenItems}</strong> · Merged:{' '}
                <strong>{importReport.mergedItems}</strong> · Skipped:{' '}
                <strong>{importReport.skippedItems}</strong> · Passkeys:{' '}
                <strong>{importReport.importedPasskeys}</strong> · Attachments:{' '}
                <strong>{importReport.uploadedAttachments}</strong>
              </div>
              {importReport.createdVaults.length > 0 && (
                <div style={{ fontSize: 11, color: 'var(--text-secondary)', marginTop: 4 }}>
                  Created vaults: {importReport.createdVaults.join(', ')}
                </div>
              )}
              <ReportWarnings warnings={importReport.warnings} />
            </div>
          )}
        </div>

        {/* Right: Encrypted .dern-backup Export & Restore Wizard */}
        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div className="card" style={{ marginBottom: 0 }}>
            <div className="card-header">
              <div className="card-title">
                <Lock size={14} /> Export Encrypted `.dern-backup`
              </div>
            </div>
            <form onSubmit={handleExportBackup} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div>
                <label
                  htmlFor="backup-export-pw"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  Backup Encryption Password (Argon2id + XChaCha20-Poly1305)
                </label>
                <input
                  id="backup-export-pw"
                  type="password"
                  className="input"
                  value={exportPassword}
                  onChange={(e) => setExportPassword(e.target.value)}
                  placeholder="Enter strong backup password..."
                />
              </div>
              <div>
                <label
                  htmlFor="backup-export-confirm"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  Confirm Backup Password
                </label>
                <input
                  id="backup-export-confirm"
                  type="password"
                  className="input"
                  value={exportConfirm}
                  onChange={(e) => setExportConfirm(e.target.value)}
                  placeholder="Re-enter backup password..."
                />
              </div>
              <div>
                <label
                  htmlFor="backup-export-reauth-kind"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  Confirm it is you
                </label>
                <select
                  id="backup-export-reauth-kind"
                  className="input"
                  value={exportReauthKind}
                  onChange={(e) => setExportReauthKind(e.target.value as ReauthInput['kind'])}
                >
                  <option value="passphrase">Keyring passphrase</option>
                  <option value="hardwareKey">Hardware security key</option>
                </select>
              </div>
              {exportReauthKind === 'passphrase' && (
                <div>
                  <label
                    htmlFor="backup-export-reauth"
                    style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                  >
                    Keyring Passphrase
                  </label>
                  <input
                    id="backup-export-reauth"
                    type="password"
                    className="input"
                    autoComplete="current-password"
                    value={exportReauthPassphrase}
                    onChange={(e) => setExportReauthPassphrase(e.target.value)}
                    placeholder="Enter your keyring passphrase..."
                  />
                </div>
              )}
              <button type="submit" className="btn btn-primary" disabled={busy}>
                <Download size={14} />
                Export Encrypted Backup
              </button>
            </form>

            {exportSummary && (
              <div
                style={{
                  marginTop: 12,
                  padding: 10,
                  borderRadius: 8,
                  background: 'var(--bg-elevated)',
                  border: '1px solid var(--border-strong)',
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 6 }}>
                  <span className="pill emerald">
                    <ShieldCheck size={12} />
                    Encrypted Archive Ready
                  </span>
                  <span className="mono" style={{ fontSize: 11 }}>
                    {formatBytes(exportSummary.sizeBytes)}
                  </span>
                </div>
                <div style={{ fontSize: 12 }}>
                  Vaults: <strong>{exportSummary.vaultCount}</strong> · Items:{' '}
                  <strong>{exportSummary.itemCount}</strong> · Attachments:{' '}
                  <strong>{exportSummary.attachmentCount}</strong>
                </div>
                <div className="mono" style={{ fontSize: 11, color: 'var(--text-secondary)', marginTop: 4 }}>
                  Saved: {exportSummary.savedPath}
                </div>
                {exportSummary.warnings.length > 0 && (
                  <div role="alert" style={{ fontSize: 12, marginTop: 8 }}>
                    <strong>This backup may not hold everything.</strong>
                    <ul style={{ margin: '4px 0 0', paddingLeft: 18 }}>
                      {exportSummary.warnings.map((w, idx) => (
                        <li key={idx}>
                          {w.vaultName ? `${w.vaultName}: ` : ''}
                          {w.message}
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
                <button
                  type="button"
                  className="btn btn-sm"
                  style={{ marginTop: 8 }}
                  onClick={() => {
                    onOpenBackupsFolder().catch((err: unknown) => {
                      setError(err instanceof Error ? err.message : String(err));
                    });
                  }}
                >
                  <FolderOpen size={13} />
                  Show in Folder
                </button>
              </div>
            )}
          </div>

          <div className="card" style={{ marginBottom: 0 }}>
            <div className="card-header">
              <div className="card-title">
                <RotateCcw size={14} /> Inspect &amp; Restore `.dern-backup`
              </div>
            </div>
            <form onSubmit={handleRestoreBackup} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div>
                <label
                  htmlFor="backup-restore-file"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  Select `.dern-backup` File {restoreFileName ? `(${restoreFileName})` : ''}
                </label>
                <input
                  id="backup-restore-file"
                  type="file"
                  accept=".dern-backup"
                  onChange={(e) => void handleSelectRestoreFile(e)}
                />
              </div>

              {restoreHeader && (
                <div
                  style={{
                    padding: 8,
                    borderRadius: 7,
                    background: 'var(--bg-input)',
                    border: '1px solid var(--border)',
                    fontSize: 11,
                  }}
                >
                  <div className="mono">
                    {restoreHeader.format} v{restoreHeader.version} · {restoreHeader.kdf} · {restoreHeader.cipher}
                  </div>
                  <div style={{ color: 'var(--text-secondary)', marginTop: 2 }}>
                    Created {formatRelativeTime(restoreHeader.createdAt)}
                    {restoreHeader.accountDid ? ` · ${restoreHeader.accountDid}` : ''}
                  </div>
                </div>
              )}

              <div>
                <label
                  htmlFor="backup-restore-pw"
                  style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}
                >
                  Archive Password
                </label>
                <input
                  id="backup-restore-pw"
                  type="password"
                  className="input"
                  value={restorePassword}
                  onChange={(e) => setRestorePassword(e.target.value)}
                  placeholder="Enter archive password..."
                />
              </div>

              <div>
                <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                  Restore Conflict Policy
                </label>
                <select
                  className="select"
                  value={restorePolicy}
                  onChange={(e) => setRestorePolicy(e.target.value as ImportConflictPolicy)}
                >
                  <option value="merge">Merge non-destructively</option>
                  <option value="skip">Skip existing items</option>
                  <option value="rename">Keep both (rename copy)</option>
                  <option value="overwrite">Overwrite existing items</option>
                </select>
              </div>

              <button type="submit" className="btn btn-primary" disabled={busy || !restoreB64}>
                <RotateCcw size={14} />
                Decrypt &amp; Restore Backup
              </button>
            </form>

            {restoreReport && (
              <div
                style={{
                  marginTop: 10,
                  padding: 10,
                  borderRadius: 8,
                  background: 'var(--accent-dim)',
                  border: '1px solid var(--accent-border)',
                  fontSize: 12,
                }}
              >
                Restored <strong>{restoreReport.writtenItems}</strong> items (
                {restoreReport.mergedItems} merged, {restoreReport.skippedItems} skipped).
                <ReportWarnings warnings={restoreReport.warnings} />
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
