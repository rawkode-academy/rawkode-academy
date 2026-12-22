import React, { useMemo, useState } from 'react';
import { Dices, Plus, Trash2, X } from 'lucide-react';
import type {
  CustomFieldKind,
  ItemDetail,
  ItemTypeSpec,
  PutItemInput,
  PutSectionInput,
  UrlBinding,
  UrlMatchMode,
  VaultSummary,
} from '../types';

interface ItemEditorModalProps {
  open: boolean;
  vaults: VaultSummary[];
  defaultVault: string;
  coreTypes: ItemTypeSpec[];
  editingItem: ItemDetail | null;
  onClose: () => void;
  onSave: (input: PutItemInput) => Promise<void>;
  onGeneratePassword: (length: number, symbols: boolean) => Promise<string>;
}

const CUSTOM_FIELD_KINDS: CustomFieldKind[] = [
  'text',
  'concealed',
  'totp',
  'url',
  'email',
  'date',
  'monthYear',
  'phone',
  'address',
  'reference',
];

const URL_MODES: UrlMatchMode[] = ['domain', 'host', 'exact', 'startsWith', 'never'];

export const ItemEditorModal: React.FC<ItemEditorModalProps> = ({
  open,
  vaults,
  defaultVault,
  coreTypes,
  editingItem,
  onClose,
  onSave,
  onGeneratePassword,
}) => {
  const [vault, setVault] = useState(editingItem?.vault || defaultVault || vaults[0]?.vault || '');
  const [name, setName] = useState(editingItem?.name || '');
  const [kind, setKind] = useState(editingItem?.kind || '#Login');
  const [fields, setFields] = useState<Record<string, string>>(() => {
    if (!editingItem) return {};
    const init: Record<string, string> = {};
    for (const f of editingItem.fields) {
      if (f.secret) {
        if (f.hasValue) init[f.key] = '__DERN_PRESERVE__';
      } else if (f.value !== null) {
        init[f.key] = f.value;
      }
    }
    return init;
  });
  const [notes, setNotes] = useState(editingItem?.notes || '');
  const [tagsRaw, setTagsRaw] = useState((editingItem?.tags ?? []).join(', '));
  const [favorite, setFavorite] = useState(editingItem?.favorite ?? false);
  const [urls, setUrls] = useState<UrlBinding[]>(editingItem?.urls ?? []);
  const [sections, setSections] = useState<PutSectionInput[]>(() =>
    (editingItem?.sections ?? []).map((sec, section) => ({
      title: sec.title,
      fields: sec.fields.map((f, field) => ({
        label: f.label,
        value: f.secret ? '' : f.value || '',
        kind: f.kind,
        preservedFrom: f.secret && f.hasValue ? { section, field } : undefined,
      })),
    })),
  );
  const [customKey, setCustomKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const spec = useMemo(
    () => coreTypes.find((t) => t.kind === kind) ?? coreTypes[0],
    [coreTypes, kind],
  );

  if (!open) return null;

  const visibleFieldKeys = new Set<string>([
    ...(spec?.fields.map((f) => f.key) ?? []),
    ...Object.keys(fields),
  ]);

  async function handleGenerateForField(fieldKey: string) {
    const pw = await onGeneratePassword(24, true);
    setFields((prev) => ({ ...prev, [fieldKey]: pw }));
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!name.trim()) {
      setError('Item name is required.');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const tags = tagsRaw
        .split(',')
        .map((t) => t.trim())
        .filter(Boolean);
      await onSave({
        replaces: editingItem ? { itemId: editingItem.itemId, version: editingItem.version } : undefined,
        vault,
        name: name.trim(),
        kind,
        fields,
        notes: notes.trim() ? notes : null,
        tags,
        favorite,
        archived: editingItem?.archived ?? false,
        urls: urls.filter((u) => u.url.trim().length > 0),
        sections: sections.filter((s) => s.title.trim().length > 0 || s.fields.length > 0),
      });
      // Wipe sensitive draft fields from memory on close.
      setFields({});
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="modal-overlay" role="dialog" aria-label={editingItem ? 'Edit Item' : 'New Item'}>
      <div className="modal-card" style={{ maxWidth: 720 }}>
        <div className="modal-header">
          <strong>{editingItem ? `Edit ${editingItem.name}` : 'Create Encrypted Item'}</strong>
          <button type="button" className="btn btn-icon" onClick={onClose} aria-label="Close Editor">
            <X size={15} />
          </button>
        </div>

        <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', minHeight: 0, flex: 1 }}>
          <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            <div className="grid-2">
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                  Vault
                </label>
                <select
                  className="select"
                  value={vault}
                  disabled={Boolean(editingItem)}
                  onChange={(e) => setVault(e.target.value)}
                >
                  {vaults.map((v) => (
                    <option key={v.vault} value={v.vault}>
                      {v.name} ({v.role || 'member'})
                    </option>
                  ))}
                </select>
              </div>
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                  CUE Item Type
                </label>
                <select
                  className="select mono"
                  value={kind}
                  disabled={Boolean(editingItem)}
                  onChange={(e) => setKind(e.target.value)}
                >
                  {coreTypes.map((t) => (
                    <option key={t.kind} value={t.kind}>
                      {t.kind} — {t.description}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="grid-2">
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                  Item Name *
                </label>
                <input
                  type="text"
                  className="input"
                  value={name}
                  placeholder="e.g. GitHub, Production DB..."
                  onChange={(e) => setName(e.target.value)}
                />
              </div>
              <div>
                <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                  Tags (comma-separated)
                </label>
                <input
                  type="text"
                  className="input"
                  value={tagsRaw}
                  placeholder="prod, dev, finance"
                  onChange={(e) => setTagsRaw(e.target.value)}
                />
              </div>
            </div>

            {/* Schema fields */}
            <div className="card" style={{ marginBottom: 0 }}>
              <div className="card-header">
                <div className="card-title">{kind} Schema Fields</div>
                <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12 }}>
                  <input
                    type="checkbox"
                    checked={favorite}
                    onChange={(e) => setFavorite(e.target.checked)}
                  />
                  Favourite
                </label>
              </div>
              {Array.from(visibleFieldKeys).map((fk) => {
                const fspec = spec?.fields.find((s) => s.key === fk);
                const val = fields[fk] ?? '';
                const isPreserved = val === '__DERN_PRESERVE__';
                const isSecret = fspec?.secret ?? /password|secret|key|pin|cvc|totp/i.test(fk);
                return (
                  <div key={fk} style={{ marginBottom: 10 }}>
                    <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 4 }}>
                      <label style={{ fontSize: 11, fontWeight: 600, color: 'var(--text-secondary)' }}>
                        {fk}
                        {fspec?.required && <span style={{ color: 'var(--accent)' }}> *</span>}
                      </label>
                      {fspec?.hint && (
                        <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>{fspec.hint}</span>
                      )}
                    </div>
                    <div style={{ display: 'flex', gap: 6 }}>
                      {fspec?.multiline ? (
                        <textarea
                          className="textarea mono"
                          value={isPreserved ? '' : val}
                          placeholder={isPreserved ? '•••••••••••• (unchanged — type to replace)' : ''}
                          onChange={(e) =>
                            setFields((prev) => ({ ...prev, [fk]: e.target.value }))
                          }
                        />
                      ) : (
                        <input
                          type={isSecret ? 'password' : 'text'}
                          className="input mono"
                          value={isPreserved ? '' : val}
                          placeholder={isPreserved ? '•••••••••••• (unchanged — type to replace)' : ''}
                          onChange={(e) =>
                            setFields((prev) => ({ ...prev, [fk]: e.target.value }))
                          }
                        />
                      )}
                      {isSecret && fk.toLowerCase().includes('password') && (
                        <button
                          type="button"
                          className="btn btn-sm"
                          title="Generate random password"
                          onClick={() => void handleGenerateForField(fk)}
                        >
                          <Dices size={14} />
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
              {spec?.open && (
                <div style={{ display: 'flex', gap: 6, marginTop: 8 }}>
                  <input
                    type="text"
                    className="input mono"
                    placeholder="ENV_VAR_NAME"
                    value={customKey}
                    onChange={(e) => setCustomKey(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      if (customKey.trim()) {
                        setFields((prev) => ({ ...prev, [customKey.trim()]: '' }));
                        setCustomKey('');
                      }
                    }}
                  >
                    <Plus size={13} />
                    Add Variable
                  </button>
                </div>
              )}
            </div>

            {/* Multi-URLs */}
            <div className="card" style={{ marginBottom: 0 }}>
              <div className="card-header">
                <div className="card-title">Autofill URLs ({urls.length})</div>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() =>
                    setUrls((prev) => [...prev, { url: 'https://', mode: 'domain', label: '' }])
                  }
                >
                  <Plus size={13} />
                  Add URL
                </button>
              </div>
              {urls.map((u, idx) => (
                <div key={idx} style={{ display: 'flex', gap: 6, marginBottom: 6 }}>
                  <input
                    type="text"
                    className="input mono"
                    placeholder="https://example.com"
                    value={u.url}
                    onChange={(e) => {
                      const next = [...urls];
                      next[idx] = { ...u, url: e.target.value };
                      setUrls(next);
                    }}
                  />
                  <select
                    className="select"
                    style={{ width: 130 }}
                    value={u.mode}
                    onChange={(e) => {
                      const next = [...urls];
                      next[idx] = { ...u, mode: e.target.value as UrlMatchMode };
                      setUrls(next);
                    }}
                  >
                    {URL_MODES.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                  <button
                    type="button"
                    className="btn btn-danger btn-icon btn-sm"
                    onClick={() => setUrls((prev) => prev.filter((_, i) => i !== idx))}
                  >
                    <Trash2 size={13} />
                  </button>
                </div>
              ))}
            </div>

            {/* Custom Sections */}
            <div className="card" style={{ marginBottom: 0 }}>
              <div className="card-header">
                <div className="card-title">Custom Sections ({sections.length})</div>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() =>
                    setSections((prev) => [
                      ...prev,
                      {
                        title: `Section ${prev.length + 1}`,
                        fields: [{ label: 'Field', value: '', kind: 'text' }],
                      },
                    ])
                  }
                >
                  <Plus size={13} />
                  Add Section
                </button>
              </div>
              {sections.map((sec, sIdx) => (
                <div
                  key={sIdx}
                  style={{
                    border: '1px solid var(--border)',
                    borderRadius: 8,
                    padding: 10,
                    marginBottom: 8,
                  }}
                >
                  <div style={{ display: 'flex', gap: 6, marginBottom: 8 }}>
                    <input
                      type="text"
                      className="input"
                      value={sec.title}
                      placeholder="Section title"
                      onChange={(e) => {
                        const next = [...sections];
                        next[sIdx] = { ...sec, title: e.target.value };
                        setSections(next);
                      }}
                    />
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => {
                        const next = [...sections];
                        next[sIdx] = {
                          ...sec,
                          fields: [
                            ...sec.fields,
                            { label: '', value: '', kind: 'text' },
                          ],
                        };
                        setSections(next);
                      }}
                    >
                      <Plus size={12} />
                      Field
                    </button>
                    <button
                      type="button"
                      className="btn btn-danger btn-icon btn-sm"
                      onClick={() => setSections((prev) => prev.filter((_, i) => i !== sIdx))}
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                  {sec.fields.map((cf, fIdx) => (
                    <div key={fIdx} style={{ display: 'flex', gap: 6, marginBottom: 6 }}>
                      <input
                        type="text"
                        className="input"
                        placeholder="Label"
                        value={cf.label}
                        onChange={(e) => {
                          const next = [...sections];
                          const flds = [...sec.fields];
                          flds[fIdx] = { ...cf, label: e.target.value };
                          next[sIdx] = { ...sec, fields: flds };
                          setSections(next);
                        }}
                      />
                      <select
                        className="select"
                        style={{ width: 130 }}
                        value={cf.kind}
                        onChange={(e) => {
                          const next = [...sections];
                          const flds = [...sec.fields];
                          flds[fIdx] = { ...cf, kind: e.target.value as CustomFieldKind };
                          next[sIdx] = { ...sec, fields: flds };
                          setSections(next);
                        }}
                      >
                        {CUSTOM_FIELD_KINDS.map((ck) => (
                          <option key={ck} value={ck}>
                            {ck}
                          </option>
                        ))}
                      </select>
                      <input
                        type={cf.kind === 'concealed' || cf.kind === 'totp' ? 'password' : 'text'}
                        className="input mono"
                        placeholder={cf.preservedFrom ? '•••••••• (unchanged)' : 'Value'}
                        value={cf.value}
                        onChange={(e) => {
                          const next = [...sections];
                          const flds = [...sec.fields];
                          flds[fIdx] = { ...cf, value: e.target.value, preservedFrom: undefined };
                          next[sIdx] = { ...sec, fields: flds };
                          setSections(next);
                        }}
                      />
                    </div>
                  ))}
                </div>
              ))}
            </div>

            <div>
              <label style={{ fontSize: 11, color: 'var(--text-secondary)', display: 'block', marginBottom: 4 }}>
                Notes
              </label>
              <textarea
                className="textarea"
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
              />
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
          </div>

          <div className="modal-footer">
            <button type="button" className="btn" onClick={onClose}>
              Cancel
            </button>
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {busy ? 'Encrypting & Saving...' : 'Save Encrypted Item'}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
