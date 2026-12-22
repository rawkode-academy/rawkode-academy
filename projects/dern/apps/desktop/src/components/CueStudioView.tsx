import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  Code2,
  Download,
  FilePlus2,
  GitCompare,
  Play,
  UploadCloud,
  XCircle,
} from 'lucide-react';
import type {
  CueEvalPreview,
  SampleCueItemInput,
  VaultConfig,
  VaultSummary,
} from '../types';

interface CueStudioViewProps {
  vaults: VaultSummary[];
  initialVault: string;
  onGetConfig: (vault: string) => Promise<VaultConfig>;
  onPullConfig: (vault: string) => Promise<VaultConfig>;
  onPreviewConfig: (
    vault: string,
    files: Record<string, string>,
    sampleItem?: SampleCueItemInput,
  ) => Promise<CueEvalPreview>;
  onPushConfig: (
    vault: string,
    files: Record<string, string>,
    baseVersion?: number,
  ) => Promise<VaultConfig>;
}

export const CueStudioView: React.FC<CueStudioViewProps> = ({
  vaults,
  initialVault,
  onGetConfig,
  onPullConfig,
  onPreviewConfig,
  onPushConfig,
}) => {
  const [selectedVault, setSelectedVault] = useState(initialVault || vaults[0]?.vault || '');
  const [config, setConfig] = useState<VaultConfig | null>(null);
  const [draftFiles, setDraftFiles] = useState<Record<string, string>>({});
  const [activeFile, setActiveFile] = useState('vault.cue');
  const [newFilename, setNewFilename] = useState('');
  const [preview, setPreview] = useState<CueEvalPreview | null>(null);
  const [sampleDbHost, setSampleDbHost] = useState('db.prod.internal');
  const [sampleDbUser, setSampleDbUser] = useState('svc_api');
  const [busy, setBusy] = useState(false);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!selectedVault && vaults[0]) {
      setSelectedVault(vaults[0].vault);
    }
  }, [vaults, selectedVault]);

  useEffect(() => {
    if (!selectedVault) return;
    // Another vault's files must never be on screen, or be pushed, for this one.
    let current = true;
    setError(null);
    setStatusMsg(null);
    setPreview(null);
    setConfig(null);
    setDraftFiles({});
    void onGetConfig(selectedVault)
      .then((cfg) => {
        if (!current) return;
        setConfig(cfg);
        setDraftFiles(cfg.files);
        const first = Object.keys(cfg.files).includes('vault.cue')
          ? 'vault.cue'
          : Object.keys(cfg.files)[0] || '';
        setActiveFile(first);
      })
      .catch((err) => {
        if (current) setError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      current = false;
    };
  }, [selectedVault, onGetConfig]);

  async function runPreview() {
    if (!selectedVault) return;
    setBusy(true);
    setError(null);
    try {
      const sample: SampleCueItemInput = {
        name: 'StudioSampleDb',
        kind: '#Database',
        fields: {
          user: sampleDbUser,
          password: 'studio-sample-password',
          host: sampleDbHost,
          port: '5432',
          name: 'studio_db',
          scheme: 'postgres',
        },
      };
      const res = await onPreviewConfig(selectedVault, draftFiles, sample);
      setPreview(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handlePull() {
    if (!selectedVault) return;
    setBusy(true);
    setError(null);
    try {
      const cfg = await onPullConfig(selectedVault);
      setConfig(cfg);
      setDraftFiles(cfg.files);
      setStatusMsg(`Pulled remote config v${cfg.remoteVersion}`);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handlePush() {
    if (!selectedVault || !config) return;
    setBusy(true);
    setError(null);
    try {
      const cfg = await onPushConfig(selectedVault, draftFiles, config.remoteVersion);
      setConfig(cfg);
      setDraftFiles(cfg.files);
      setStatusMsg(`Pushed config v${cfg.remoteVersion} cleanly`);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  function addCueFile() {
    const clean = newFilename.trim();
    if (!clean) return;
    const normalized = clean.endsWith('.cue') ? clean : `${clean}.cue`;
    setDraftFiles((prev) => ({
      ...prev,
      [normalized]: 'package vault\n\n// Custom type definition\n',
    }));
    setActiveFile(normalized);
    setNewFilename('');
  }

  const fileNames = Object.keys(draftFiles).sort();
  const changedCount = fileNames.filter(
    (name) => draftFiles[name] !== config?.files[name],
  ).length + (config?.diffs.filter((d) => d.status !== 'unchanged').length ?? 0);

  return (
    <div style={{ padding: 20, overflowY: 'auto', flex: 1 }}>
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginBottom: 14,
          gap: 12,
          flexWrap: 'wrap',
        }}
      >
        <div>
          <h2 style={{ margin: 0, display: 'flex', alignItems: 'center', gap: 8 }}>
            <Code2 size={20} color="#10b981" />
            CUE Schema Studio
          </h2>
          <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
            Pure in-memory `cue/load` Config.Overlay evaluation, `#Database.url` derived preview, and optimistic pull/push diffing.
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <select
            className="select"
            style={{ width: 220 }}
            value={selectedVault}
            disabled={busy}
            onChange={(e) => setSelectedVault(e.target.value)}
          >
            {vaults.map((v) => (
              <option key={v.vault} value={v.vault}>
                {v.name} (v{v.epoch})
              </option>
            ))}
          </select>
          <button type="button" className="btn btn-sm" onClick={() => void handlePull()} disabled={busy}>
            <Download size={13} />
            Pull
          </button>
          <button type="button" className="btn btn-sm" onClick={() => void runPreview()} disabled={busy}>
            <Play size={13} />
            Validate &amp; Preview
          </button>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            onClick={() => void handlePush()}
            disabled={busy || !config}
          >
            <UploadCloud size={13} />
            Push Config {config ? `(base v${config.remoteVersion})` : ''}
          </button>
        </div>
      </div>

      {statusMsg && (
        <div className="pill emerald" style={{ marginBottom: 12 }}>
          {statusMsg}
        </div>
      )}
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
        {/* Left: Module Files + Editor */}
        <div className="card">
          <div className="card-header">
            <div className="card-title">Vault CUE Module Files</div>
            <span className="pill mono">{changedCount} modified</span>
          </div>

          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginBottom: 10 }}>
            {fileNames.map((fn) => (
              <button
                key={fn}
                type="button"
                className={`btn btn-sm mono ${fn === activeFile ? 'btn-primary' : ''}`}
                onClick={() => setActiveFile(fn)}
              >
                {fn}
              </button>
            ))}
          </div>

          <div style={{ display: 'flex', gap: 6, marginBottom: 10 }}>
            <input
              type="text"
              className="input mono"
              placeholder="custom_types.cue"
              value={newFilename}
              onChange={(e) => setNewFilename(e.target.value)}
            />
            <button type="button" className="btn btn-sm" onClick={addCueFile}>
              <FilePlus2 size={13} />
              Add File
            </button>
          </div>

          <textarea
            aria-label={`CUE editor for ${activeFile}`}
            className="code-editor"
            value={draftFiles[activeFile] ?? ''}
            onChange={(e) =>
              setDraftFiles((prev) => ({ ...prev, [activeFile]: e.target.value }))
            }
          />
        </div>

        {/* Right: Live Validation, Derived Preview (#Database.url), & Pull/Push Diff */}
        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div className="card" style={{ marginBottom: 0 }}>
            <div className="card-header">
              <div className="card-title">Live Item Validation &amp; Derived Field Preview</div>
              {preview && (
                <span className={`pill ${preview.valid ? 'emerald' : 'danger'}`}>
                  {preview.valid ? <CheckCircle2 size={12} /> : <XCircle size={12} />}
                  {preview.valid ? 'CUE Valid' : 'Validation Error'}
                </span>
              )}
            </div>

            <div className="grid-2" style={{ marginBottom: 10 }}>
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-muted)' }}>Sample `#Database.user`</label>
                <input
                  type="text"
                  className="input mono"
                  value={sampleDbUser}
                  onChange={(e) => setSampleDbUser(e.target.value)}
                />
              </div>
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-muted)' }}>Sample `#Database.host`</label>
                <input
                  type="text"
                  className="input mono"
                  value={sampleDbHost}
                  onChange={(e) => setSampleDbHost(e.target.value)}
                />
              </div>
            </div>

            {!preview ? (
              <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                Click <strong>Validate &amp; Preview</strong> to evaluate this draft module in memory and inspect derived `#Database.url` interpolations and `env` exports.
              </div>
            ) : (
              <>
                {preview.errors.map((err, i) => (
                  <div key={i} className="diff-removed mono" style={{ padding: 8, borderRadius: 6, marginBottom: 6, fontSize: 12 }}>
                    {err}
                  </div>
                ))}
                {preview.warnings.map((w, i) => (
                  <div key={i} className="diff-modified mono" style={{ padding: 8, borderRadius: 6, marginBottom: 6, fontSize: 12 }}>
                    {w}
                  </div>
                ))}
                {Object.entries(preview.evaluatedItems).map(([itemName, fields]) => (
                  <div
                    key={itemName}
                    style={{
                      background: 'var(--bg-input)',
                      border: '1px solid var(--border)',
                      borderRadius: 7,
                      padding: 10,
                      marginBottom: 8,
                    }}
                  >
                    <div style={{ fontWeight: 600, marginBottom: 4 }}>{itemName}</div>
                    {Object.entries(fields).map(([fk, fv]) => (
                      <div key={fk} className="mono" style={{ fontSize: 11, color: fk === 'url' ? '#34d399' : 'var(--text-secondary)' }}>
                        {fk}: {String(fv)}
                      </div>
                    ))}
                  </div>
                ))}
                {Object.keys(preview.envVars).length > 0 && (
                  <div style={{ marginTop: 8 }}>
                    <div style={{ fontSize: 11, fontWeight: 700, color: 'var(--text-secondary)', marginBottom: 4 }}>
                      DERIVED `env` EXPORT PREVIEW
                    </div>
                    {Object.entries(preview.envVars).map(([ek, ev]) => (
                      <div key={ek} className="mono" style={{ fontSize: 11, color: '#7dd3fc' }}>
                        {ek}={ev}
                      </div>
                    ))}
                  </div>
                )}
              </>
            )}
          </div>

          <div className="card" style={{ marginBottom: 0 }}>
            <div className="card-header">
              <div className="card-title">
                <GitCompare size={13} />
                Local vs Remote Diff
              </div>
            </div>
            {fileNames.map((fn) => {
              const local = draftFiles[fn] ?? '';
              const remote = config?.files[fn] ?? '';
              const modified = local !== remote;
              return (
                <div
                  key={fn}
                  style={{
                    padding: '6px 10px',
                    borderRadius: 6,
                    marginBottom: 6,
                    border: '1px solid var(--border)',
                    background: modified ? 'rgba(245, 158, 11, 0.08)' : 'var(--bg-input)',
                  }}
                >
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                    <span className="mono" style={{ fontSize: 12 }}>{fn}</span>
                    <span className={`pill ${modified ? 'amber' : 'emerald'}`}>
                      {modified ? 'modified' : 'in sync'}
                    </span>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
};
