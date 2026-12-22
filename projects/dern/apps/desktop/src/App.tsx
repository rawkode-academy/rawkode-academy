import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Archive,
  ChevronDown,
  Clock,
  Code2,
  Dices,
  FolderPlus,
  KeyRound,
  Lock,
  Plus,
  Search,
  ShieldAlert,
  ShieldCheck,
  Star,
  Tag,
  Trash2,
  Users,
  Vault,
  X,
} from 'lucide-react';
import { getDesktopApi, type DesktopApi } from './api/client';
import { AuthHostView } from './components/AuthHostView';
import { CueStudioView } from './components/CueStudioView';
import { DevicesTeamView } from './components/DevicesTeamView';
import { GeneratorModal } from './components/GeneratorModal';
import { ImportBackupView } from './components/ImportBackupView';
import { ItemEditorModal } from './components/ItemEditorModal';
import { ItemWorkspace } from './components/ItemWorkspace';
import { SignInScreen } from './components/SignInScreen';
import { SpotlightModal } from './components/SpotlightModal';
import { UnlockScreen } from './components/UnlockScreen';
import { WatchtowerView } from './components/WatchtowerView';
import type {
  ApprovalRequest,
  ClipboardStatus,
  DesktopStatus,
  ItemConflict,
  ItemDetail,
  ItemSummary,
  ItemTypeSpec,
  LockReason,
  PutItemInput,
  UnlockInput,
  VaultSummary,
} from './types';
import { formatDuration, isSafeLaunchUrl } from './utils/format';

type WorkspaceMode =
  | 'vaults'
  | 'watchtower'
  | 'cueStudio'
  | 'devicesTeam'
  | 'importBackup'
  | 'authHost';
type SmartFilter = 'all' | 'favorites' | 'rotation' | 'passkeys' | 'archived' | 'trash';

interface AppProps {
  api?: DesktopApi;
}

export const App: React.FC<AppProps> = ({ api: injectedApi }) => {
  const api = useMemo(() => injectedApi ?? getDesktopApi(), [injectedApi]);

  const [status, setStatus] = useState<DesktopStatus | null>(null);
  const [mode, setMode] = useState<WorkspaceMode>('vaults');
  const [vaults, setVaults] = useState<VaultSummary[]>([]);
  const [allItems, setAllItems] = useState<ItemSummary[]>([]);
  const [spotlightItems, setSpotlightItems] = useState<ItemSummary[]>([]);
  const [coreTypes, setCoreTypes] = useState<ItemTypeSpec[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRequest[]>([]);
  const [conflicts, setConflicts] = useState<ItemConflict[]>([]);

  const [selectedVault, setSelectedVault] = useState<string | null>(null);
  const [smartFilter, setSmartFilter] = useState<SmartFilter>('all');
  const [selectedTag, setSelectedTag] = useState<string | null>(null);
  const [listSearch, setListSearch] = useState('');
  const [selectedItem, setSelectedItem] = useState<ItemDetail | null>(null);

  const [spotlightOpen, setSpotlightOpen] = useState(false);
  const [generatorOpen, setGeneratorOpen] = useState(false);
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingItem, setEditingItem] = useState<ItemDetail | null>(null);
  const [newVaultOpen, setNewVaultOpen] = useState(false);
  const [newVaultName, setNewVaultName] = useState('');
  const [newVaultPersonal, setNewVaultPersonal] = useState(false);

  const [clipboard, setClipboard] = useState<ClipboardStatus>({
    active: false,
    remainingSecs: 0,
    generation: 0,
  });
  const [idleRemaining, setIdleRemaining] = useState<number | null>(null);
  const [showSignIn, setShowSignIn] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => {
      setToast((prev) => (prev === msg ? null : prev));
    }, 3200);
  }, []);

  const loadWorkspaceData = useCallback(async () => {
    const [vList, itemsList, spotList, types, auths] = await Promise.all([
      api.listVaults(),
      api.listItems(undefined, true, true),
      api.searchSpotlight('', 120),
      api.listCoreTypes(),
      api.listApprovals(),
    ]);
    setVaults(vList);
    setAllItems(itemsList);
    setSpotlightItems(spotList);
    setCoreTypes(types);
    setApprovals(auths);

    const conflictLists = await Promise.all(
      vList.map((v) => api.listConflicts(v.vault).catch(() => [])),
    );
    setConflicts(conflictLists.flat());

    if (vList.length > 0) {
      setSelectedVault((prev) => (prev && vList.some((v) => v.vault === prev) ? prev : null));
    }
  }, [api]);

  const refreshStatus = useCallback(async () => {
    try {
      const st = await api.status();
      setStatus(st);
      setIdleRemaining(st.idleRemainingSecs);
      if (st.unlocked) {
        await loadWorkspaceData();
      } else {
        setSelectedItem(null);
        setAllItems([]);
        setVaults([]);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [api, loadWorkspaceData]);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus]);

  // Global keyboard shortcuts: Cmd/Ctrl+Shift+Space (Spotlight), Cmd/Ctrl+K, Cmd/Ctrl+L (Lock)
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.shiftKey && e.code === 'Space') {
        e.preventDefault();
        if (status?.unlocked) {
          setSpotlightOpen((prev) => !prev);
        }
        return;
      }
      if (mod && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (status?.unlocked) {
          setSpotlightOpen(true);
        }
        return;
      }
      if (mod && e.key.toLowerCase() === 'l') {
        e.preventDefault();
        if (status?.unlocked) {
          void handleLock('manual');
        }
      }
    }
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [status?.unlocked]);

  // Auto-lock & clipboard clear countdown timers. The idle countdown uses
  // wall-clock time, because interval timers do not run while the OS sleeps.
  useEffect(() => {
    if (!status?.unlocked) return;
    let lastTick = Date.now();
    const timer = setInterval(() => {
      const now = Date.now();
      const elapsedSecs = Math.max(1, Math.round((now - lastTick) / 1000));
      lastTick = now;
      setIdleRemaining((prev) => {
        if (prev === null) return null;
        if (prev <= elapsedSecs) {
          void handleLock('idleTimeout');
          return 0;
        }
        return prev - elapsedSecs;
      });
      setClipboard((prev) => {
        if (!prev.active) return prev;
        if (prev.remainingSecs <= 1) {
          void api.wipeClipboard().catch(() => {});
          return { ...prev, active: false, remainingSecs: 0 };
        }
        return { ...prev, remainingSecs: prev.remainingSecs - 1 };
      });
    }, 1000);
    return () => clearInterval(timer);
  }, [status?.unlocked, api]);

  async function handleUnlock(input: UnlockInput, profileDid?: string) {
    const st = await api.unlock(input, profileDid);
    setStatus(st);
    setIdleRemaining(st.idleRemainingSecs);
    await loadWorkspaceData();
  }

  // Drops everything decrypted that the unlocked UI holds, revealed fields
  // included, since they live in components that unmount with it.
  const clearUnlockedState = useCallback(() => {
    setSpotlightOpen(false);
    setGeneratorOpen(false);
    setEditorOpen(false);
    setEditingItem(null);
    setSelectedItem(null);
    setAllItems([]);
    setVaults([]);
    setConflicts([]);
    setSpotlightItems([]);
    setApprovals([]);
    setMode((prev) => (prev === 'authHost' ? 'vaults' : prev));
    setClipboard((prev) => ({ active: false, remainingSecs: 0, generation: prev.generation }));
    setIdleRemaining(null);
  }, []);

  async function handleLock(reason: LockReason = 'manual') {
    clearUnlockedState();
    const st = await api.lockNow(reason);
    setStatus(st);
    setIdleRemaining(null);
  }

  // The backend can lock on its own (idle timeout, sleep jump, OS screen
  // lock). Tear the unlocked UI down as soon as it says so, and check again
  // whenever the window comes back, since timers stop while the OS sleeps.
  useEffect(() => {
    if (!status?.unlocked) return;
    let active = true;
    const syncLockState = async () => {
      try {
        const st = await api.status();
        if (active && !st.unlocked) {
          clearUnlockedState();
          setStatus(st);
        }
      } catch {
        // A failed status check leaves the UI as it is; the next one retries.
      }
    };
    const unsubscribe = api.onLocked((reason) => {
      clearUnlockedState();
      setStatus((prev) => (prev ? { ...prev, unlocked: false, lastLockReason: reason } : prev));
      void syncLockState();
    });
    const onVisibilityChange = () => {
      if (document.visibilityState === 'visible') void syncLockState();
    };
    const onFocus = () => void syncLockState();
    document.addEventListener('visibilitychange', onVisibilityChange);
    window.addEventListener('focus', onFocus);
    return () => {
      active = false;
      unsubscribe();
      document.removeEventListener('visibilitychange', onVisibilityChange);
      window.removeEventListener('focus', onFocus);
    };
  }, [status?.unlocked, api, clearUnlockedState]);

  async function handleSwitchProfile(did: string) {
    setSelectedItem(null);
    setSelectedVault(null);
    const st = await api.switchProfile(did);
    setStatus(st);
    setIdleRemaining(st.idleRemainingSecs);
    await loadWorkspaceData();
    showToast(`Switched account to ${st.activeLabel ?? did}`);
  }

  async function openItemDetail(vault: string, itemId: string) {
    setError(null);
    try {
      const detail = await api.getItem(vault, itemId);
      setSelectedItem(detail);
      setMode('vaults');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleCopyField(vault: string, itemId: string, scope: string, key: string) {
    const st = await api.copyField(vault, itemId, scope, key);
    setClipboard(st);
    if (st.active) {
      showToast(`Copied concealed (${st.remainingSecs}s auto-clear)`);
    } else {
      showToast(`Copied ${key}`);
    }
    return st;
  }

  async function handleCopyGenerated(pw: string) {
    const st = await api.copyGeneratedPassword(pw);
    setClipboard(st);
    showToast(`Copied generated password (${st.remainingSecs}s auto-clear)`);
    return st;
  }

  async function handleLaunchUrl(rawUrl: string) {
    if (!isSafeLaunchUrl(rawUrl)) {
      setError('Refused unsafe non-HTTPS URL.');
      return;
    }
    try {
      const safe = await api.validateUrl(rawUrl);
      window.open(safe, '_blank', 'noopener,noreferrer');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleSaveItem(input: PutItemInput) {
    const saved = await api.putItem(input);
    await loadWorkspaceData();
    setSelectedItem(saved);
    showToast(`Saved encrypted item "${saved.name}" (v${saved.version})`);
  }

  async function handleCreateVault(e: React.FormEvent) {
    e.preventDefault();
    if (!newVaultName.trim()) return;
    try {
      const created = await api.createVault(newVaultName.trim(), newVaultPersonal);
      setNewVaultName('');
      setNewVaultOpen(false);
      await loadWorkspaceData();
      setSelectedVault(created.vault);
      showToast(`Created vault "${created.name}"`);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  // The countdown renders this component every second. These callbacks start
  // work in the views they go to, so they must stay the same between renders:
  // a new one reloads the CUE draft over the user's edits, and runs the audit
  // (with its online breach check) again.
  const getCueConfig = useCallback((vault: string) => api.getCueConfig(vault), [api]);
  const runWatchtower = useCallback(
    (checkBreaches: boolean, includeArchived: boolean) =>
      api.runWatchtower(checkBreaches, includeArchived),
    [api],
  );
  const pairingStatus = useCallback((sessionId: string) => api.pairingStatus(sessionId), [api]);
  const openVault = selectedItem?.vault ?? '';
  const openItemId = selectedItem?.itemId ?? '';
  const getTotp = useCallback(() => api.getTotp(openVault, openItemId), [api, openVault, openItemId]);

  const allTags = useMemo(() => {
    const map = new Map<string, number>();
    for (const it of allItems) {
      if (it.trashed) continue;
      for (const t of it.tags) {
        map.set(t, (map.get(t) ?? 0) + 1);
      }
    }
    return Array.from(map.entries()).sort((a, b) => a[0].localeCompare(b[0]));
  }, [allItems]);

  const filteredItems = useMemo(() => {
    const q = listSearch.trim().toLowerCase();
    return allItems.filter((it) => {
      if (selectedVault && it.vault !== selectedVault) return false;
      if (selectedTag && !it.tags.includes(selectedTag)) return false;

      if (smartFilter === 'trash') {
        if (!it.trashed) return false;
      } else if (smartFilter === 'archived') {
        if (it.trashed || !it.archived) return false;
      } else {
        if (it.trashed || it.archived) return false;
        if (smartFilter === 'favorites' && !it.favorite) return false;
        if (smartFilter === 'rotation' && !it.needsRotation) return false;
        if (smartFilter === 'passkeys' && !it.hasPasskey) return false;
      }

      if (q) {
        const hay = `${it.name} ${it.kind} ${it.vaultName} ${it.tags.join(' ')} ${it.urls.join(' ')}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [allItems, selectedVault, selectedTag, smartFilter, listSearch]);

  if (!status) {
    return (
      <div className="unlock-backdrop">
        <div className="pill">Initializing Dern secure runtime...</div>
      </div>
    );
  }

  if (!status.unlocked) {
    if (!status.keyringExists || showSignIn) {
      return (
        <SignInScreen
          api={api}
          status={status}
          onComplete={async () => {
            setShowSignIn(false);
            await refreshStatus();
          }}
          onBackToUnlock={status.keyringExists ? () => setShowSignIn(false) : undefined}
        />
      );
    }
    return (
      <UnlockScreen
        status={status}
        onUnlock={handleUnlock}
        onOpenSignIn={() => setShowSignIn(true)}
      />
    );
  }

  const pendingAuthCount = approvals.filter((a) => a.status === 'pending').length;
  const activeCounts = {
    all: allItems.filter((i) => !i.trashed && !i.archived).length,
    favorites: allItems.filter((i) => !i.trashed && !i.archived && i.favorite).length,
    rotation: allItems.filter((i) => !i.trashed && !i.archived && i.needsRotation).length,
    passkeys: allItems.filter((i) => !i.trashed && !i.archived && i.hasPasskey).length,
    archived: allItems.filter((i) => !i.trashed && i.archived).length,
    trash: allItems.filter((i) => i.trashed).length,
  };

  return (
    <div className="app-shell">
      {/* Top Bar */}
      <header className="topbar">
        <div className="topbar-left">
          <div className="brand-mark">
            <div className="brand-badge">D</div>
            <span>Dern</span>
          </div>

          {/* Multi-Account Switcher */}
          <div style={{ position: 'relative', display: 'inline-flex', alignItems: 'center' }}>
            <select
              aria-label="Active Account Switcher"
              className="select"
              style={{ width: 190, paddingRight: 26, fontWeight: 600 }}
              value={status.activeDid ?? ''}
              onChange={(e) => void handleSwitchProfile(e.target.value)}
            >
              {status.profiles.map((p) => (
                <option key={p.did} value={p.did}>
                  {p.label} ({p.handle || p.did.slice(0, 14)})
                </option>
              ))}
            </select>
            <ChevronDown
              size={14}
              style={{ position: 'absolute', right: 8, pointerEvents: 'none', color: 'var(--text-muted)' }}
            />
          </div>

          {/* Quick Access Spotlight trigger */}
          <button
            type="button"
            className="spotlight-trigger"
            onClick={() => setSpotlightOpen(true)}
          >
            <Search size={14} />
            <span>Quick Access Spotlight...</span>
            <span className="kbd">⌘⇧Space</span>
          </button>
        </div>

        <div className="topbar-right">
          {/* Workspace mode pills */}
          <button
            type="button"
            className={`btn btn-sm ${mode === 'vaults' ? 'btn-primary' : ''}`}
            onClick={() => setMode('vaults')}
          >
            <Vault size={13} />
            Vaults
          </button>
          <button
            type="button"
            className={`btn btn-sm ${mode === 'watchtower' ? 'btn-primary' : ''}`}
            onClick={() => setMode('watchtower')}
          >
            <ShieldAlert size={13} />
            Watchtower
          </button>
          <button
            type="button"
            className={`btn btn-sm ${mode === 'cueStudio' ? 'btn-primary' : ''}`}
            onClick={() => setMode('cueStudio')}
          >
            <Code2 size={13} />
            CUE Studio
          </button>
          <button
            type="button"
            className={`btn btn-sm ${mode === 'devicesTeam' ? 'btn-primary' : ''}`}
            onClick={() => setMode('devicesTeam')}
          >
            <Users size={13} />
            Devices &amp; Team
          </button>
          <button
            type="button"
            className={`btn btn-sm ${mode === 'importBackup' ? 'btn-primary' : ''}`}
            onClick={() => setMode('importBackup')}
          >
            <Archive size={13} />
            Import &amp; Backup
          </button>
          <button
            type="button"
            className={`btn btn-sm ${mode === 'authHost' ? 'btn-primary' : ''}`}
            onClick={() => setMode('authHost')}
          >
            <ShieldCheck size={13} />
            Auth Host
            {pendingAuthCount > 0 && (
              <span className="pill amber mono" style={{ padding: '0 6px' }}>
                {pendingAuthCount}
              </span>
            )}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setGeneratorOpen(true)}
            aria-label="Open Generator"
          >
            <Dices size={13} />
            Generator
          </button>

          {idleRemaining !== null && (
            <span
              className={`pill mono ${idleRemaining <= 60 ? 'amber' : ''}`}
              title="Auto-lock countdown"
            >
              <Clock size={11} />
              {formatDuration(idleRemaining)}
            </span>
          )}

          <button
            type="button"
            className="btn btn-sm"
            onClick={() => void handleLock('manual')}
            aria-label="Lock Vault"
          >
            <Lock size={13} />
            Lock
          </button>
        </div>
      </header>

      {error && (
        <div
          role="alert"
          style={{
            padding: '8px 16px',
            background: 'var(--danger-dim)',
            borderBottom: '1px solid rgba(239, 68, 68, 0.45)',
            color: '#fca5a5',
            display: 'flex',
            justifyContent: 'space-between',
            alignItems: 'center',
          }}
        >
          <span>{error}</span>
          <button type="button" className="btn btn-icon btn-sm" onClick={() => setError(null)}>
            <X size={13} />
          </button>
        </div>
      )}

      {/* Main Content */}
      <div className="workspace-body">
        {mode === 'vaults' && (
          <>
            {/* Sidebar */}
            <aside className="sidebar">
              <div>
                <div className="nav-section-title">Views</div>
                <div className="nav-list">
                  <button
                    type="button"
                    className={`nav-item ${smartFilter === 'all' && !selectedVault && !selectedTag ? 'active' : ''}`}
                    onClick={() => {
                      setSmartFilter('all');
                      setSelectedVault(null);
                      setSelectedTag(null);
                    }}
                  >
                    <span className="nav-item-label">
                      <KeyRound size={14} />
                      All Items
                    </span>
                    <span className="nav-count">{activeCounts.all}</span>
                  </button>
                  <button
                    type="button"
                    className={`nav-item ${smartFilter === 'favorites' ? 'active' : ''}`}
                    onClick={() => {
                      setSmartFilter('favorites');
                      setSelectedVault(null);
                      setSelectedTag(null);
                    }}
                  >
                    <span className="nav-item-label">
                      <Star size={14} />
                      Favorites
                    </span>
                    <span className="nav-count">{activeCounts.favorites}</span>
                  </button>
                  <button
                    type="button"
                    className={`nav-item ${smartFilter === 'passkeys' ? 'active' : ''}`}
                    onClick={() => {
                      setSmartFilter('passkeys');
                      setSelectedVault(null);
                      setSelectedTag(null);
                    }}
                  >
                    <span className="nav-item-label">
                      <KeyRound size={14} />
                      Passkeys
                    </span>
                    <span className="nav-count">{activeCounts.passkeys}</span>
                  </button>
                  <button
                    type="button"
                    className={`nav-item ${smartFilter === 'rotation' ? 'active' : ''}`}
                    onClick={() => {
                      setSmartFilter('rotation');
                      setSelectedVault(null);
                      setSelectedTag(null);
                    }}
                  >
                    <span className="nav-item-label">
                      <AlertTriangle size={14} color={activeCounts.rotation > 0 ? '#fbbf24' : 'currentColor'} />
                      Needs Rotation
                    </span>
                    <span className="nav-count">{activeCounts.rotation}</span>
                  </button>
                  <button
                    type="button"
                    className={`nav-item ${smartFilter === 'archived' ? 'active' : ''}`}
                    onClick={() => {
                      setSmartFilter('archived');
                      setSelectedVault(null);
                      setSelectedTag(null);
                    }}
                  >
                    <span className="nav-item-label">
                      <Archive size={14} />
                      Archive
                    </span>
                    <span className="nav-count">{activeCounts.archived}</span>
                  </button>
                  <button
                    type="button"
                    className={`nav-item ${smartFilter === 'trash' ? 'active' : ''}`}
                    onClick={() => {
                      setSmartFilter('trash');
                      setSelectedVault(null);
                      setSelectedTag(null);
                    }}
                  >
                    <span className="nav-item-label">
                      <Trash2 size={14} />
                      Trash
                    </span>
                    <span className="nav-count">{activeCounts.trash}</span>
                  </button>
                </div>
              </div>

              <div>
                <div className="nav-section-title">
                  <span>Vaults</span>
                  <button
                    type="button"
                    className="btn btn-icon btn-sm"
                    title="Create Vault"
                    onClick={() => setNewVaultOpen(true)}
                  >
                    <FolderPlus size={12} />
                  </button>
                </div>
                <div className="nav-list">
                  {vaults.map((v) => (
                    <button
                      key={v.vault}
                      type="button"
                      className={`nav-item ${selectedVault === v.vault ? 'active' : ''}`}
                      onClick={() => {
                        setSelectedVault(v.vault);
                        setSmartFilter('all');
                        setSelectedTag(null);
                      }}
                    >
                      <span className="nav-item-label">
                        <Vault size={14} />
                        {v.name}
                      </span>
                      <span className="nav-count">{v.itemCount}</span>
                    </button>
                  ))}
                </div>
              </div>

              {allTags.length > 0 && (
                <div>
                  <div className="nav-section-title">Tags</div>
                  <div className="nav-list">
                    {allTags.map(([tag, count]) => (
                      <button
                        key={tag}
                        type="button"
                        className={`nav-item ${selectedTag === tag ? 'active' : ''}`}
                        onClick={() => {
                          setSelectedTag(selectedTag === tag ? null : tag);
                          setSmartFilter('all');
                        }}
                      >
                        <span className="nav-item-label">
                          <Tag size={13} />
                          #{tag}
                        </span>
                        <span className="nav-count">{count}</span>
                      </button>
                    ))}
                  </div>
                </div>
              )}
            </aside>

            {/* Item List */}
            <section className="item-list-pane" aria-label="Vault Items">
              <div className="item-list-header">
                <div style={{ display: 'flex', gap: 6 }}>
                  <input
                    type="text"
                    className="input"
                    placeholder="Filter items..."
                    value={listSearch}
                    onChange={(e) => setListSearch(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => {
                      setEditingItem(null);
                      setEditorOpen(true);
                    }}
                  >
                    <Plus size={14} />
                    New
                  </button>
                </div>
                {conflicts.length > 0 && (
                  <div className="pill danger" style={{ justifyContent: 'space-between' }}>
                    <span>{conflicts.length} item conflict(s)</span>
                    <button
                      type="button"
                      className="btn btn-sm"
                      style={{ padding: '1px 6px', fontSize: 11 }}
                      onClick={() => {
                        const first = conflicts[0];
                        if (first) void openItemDetail(first.vault, first.itemId);
                      }}
                    >
                      Inspect
                    </button>
                  </div>
                )}
              </div>

              <div className="item-list-scroll">
                {filteredItems.length === 0 ? (
                  <div style={{ padding: 20, textAlign: 'center', color: 'var(--text-muted)' }}>
                    No items in this view.
                  </div>
                ) : (
                  filteredItems.map((it) => {
                    const active =
                      selectedItem?.vault === it.vault && selectedItem?.itemId === it.itemId;
                    return (
                      <button
                        key={`${it.vault}:${it.itemId}`}
                        type="button"
                        className={`item-row ${active ? 'active' : ''}`}
                        onClick={() => void openItemDetail(it.vault, it.itemId)}
                      >
                        <div style={{ minWidth: 0 }}>
                          <div className="item-row-title">
                            <span>{it.name}</span>
                            {it.favorite && <Star size={12} fill="#fbbf24" color="#fbbf24" />}
                            {it.needsRotation && <AlertTriangle size={12} color="#fbbf24" />}
                          </div>
                          <div className="item-row-sub">
                            <span className="mono">{it.kind}</span>
                            <span>·</span>
                            <span>{it.vaultName}</span>
                            {it.hasTotp && <span className="pill emerald" style={{ padding: '0 5px' }}>TOTP</span>}
                            {it.hasPasskey && <span className="pill info" style={{ padding: '0 5px' }}>Passkey</span>}
                          </div>
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            </section>

            {/* Rich Detail Pane */}
            <main className="detail-pane">
              {selectedItem ? (
                <ItemWorkspace
                  // A new instance for each item and version, so an answer
                  // that arrives late never shows another one's value.
                  key={`${selectedItem.vault}:${selectedItem.itemId}:${selectedItem.version}`}
                  item={selectedItem}
                  conflicts={conflicts.filter((c) => c.vault === selectedItem.vault)}
                  onRefreshItem={async () => {
                    await openItemDetail(selectedItem.vault, selectedItem.itemId);
                  }}
                  onEdit={() => {
                    setEditingItem(selectedItem);
                    setEditorOpen(true);
                  }}
                  onToggleFavorite={async (fav) => {
                    const updated = await api.setFavorite(selectedItem.vault, selectedItem.itemId, fav);
                    setSelectedItem(updated);
                    await loadWorkspaceData();
                  }}
                  onToggleArchived={async (arch) => {
                    const updated = await api.setArchived(selectedItem.vault, selectedItem.itemId, arch);
                    setSelectedItem(updated);
                    await loadWorkspaceData();
                  }}
                  onTrash={async () => {
                    await api.trashItem(selectedItem.vault, selectedItem.itemId);
                    setSelectedItem(null);
                    await loadWorkspaceData();
                    showToast('Moved item to Trash');
                  }}
                  onRestoreTrash={async () => {
                    const restored = await api.restoreTrashedItem(selectedItem.vault, selectedItem.itemId);
                    setSelectedItem(restored);
                    await loadWorkspaceData();
                    showToast('Restored item from Trash');
                  }}
                  onPurgeTrash={async () => {
                    await api.purgeTrashedItem(selectedItem.vault, selectedItem.itemId);
                    setSelectedItem(null);
                    await loadWorkspaceData();
                    showToast('Permanently purged item');
                  }}
                  onRevealField={async (scope, key) => {
                    const res = await api.revealField(selectedItem.vault, selectedItem.itemId, scope, key);
                    return res.value;
                  }}
                  onCopyField={(scope, key) =>
                    handleCopyField(selectedItem.vault, selectedItem.itemId, scope, key)
                  }
                  onGetTotp={getTotp}
                  onLaunchUrl={handleLaunchUrl}
                  onLoadHistory={() => api.itemHistory(selectedItem.vault, selectedItem.itemId)}
                  onRestoreVersion={async (ver) => {
                    const restored = await api.restoreVersion(selectedItem.vault, selectedItem.itemId, ver);
                    setSelectedItem(restored);
                    await loadWorkspaceData();
                    showToast(`Restored item to v${ver}`);
                  }}
                  onResolveConflict={async (itemId, digest) => {
                    const resolved = await api.resolveConflict(selectedItem.vault, itemId, digest);
                    setSelectedItem(resolved);
                    await loadWorkspaceData();
                    showToast('Resolved conflict branch');
                  }}
                  onUploadAttachment={async (filename, mimeType, dataB64) => {
                    await api.uploadAttachment(selectedItem.vault, selectedItem.itemId, filename, mimeType, dataB64);
                    await openItemDetail(selectedItem.vault, selectedItem.itemId);
                    showToast(`Encrypted & uploaded ${filename}`);
                  }}
                  onDownloadAttachment={async (blobId) => {
                    const saved = await api.downloadAttachment(selectedItem.vault, selectedItem.itemId, blobId);
                    showToast(`Verified & saved to ${saved.savedPath}`);
                  }}
                  onOpenDownloadsFolder={async () => {
                    try {
                      await api.openSavedFilesFolder('downloads');
                    } catch (err) {
                      showToast(err instanceof Error ? err.message : String(err));
                    }
                  }}
                  onDeleteAttachment={async (blobId) => {
                    const updated = await api.deleteAttachment(selectedItem.vault, selectedItem.itemId, blobId);
                    setSelectedItem(updated);
                    showToast('Removed attachment');
                  }}
                />
              ) : (
                <div style={{ padding: 48, textAlign: 'center', color: 'var(--text-muted)' }}>
                  <KeyRound size={36} style={{ opacity: 0.4, marginBottom: 10 }} />
                  <div style={{ fontSize: 15, fontWeight: 600, color: 'var(--text-secondary)' }}>
                    Select an item or press ⌘⇧Space for Quick Access Spotlight
                  </div>
                  <div style={{ fontSize: 12, marginTop: 4 }}>
                    End-to-end encrypted with ML-DSA-65, X-Wing KEM, and XChaCha20-Poly1305.
                  </div>
                </div>
              )}
            </main>
          </>
        )}

        {mode === 'cueStudio' && (
          <CueStudioView
            vaults={vaults}
            initialVault={selectedVault ?? vaults[0]?.vault ?? ''}
            onGetConfig={getCueConfig}
            onPullConfig={(v) => api.pullCueConfig(v)}
            onPreviewConfig={(v, files, sample) => api.previewCueConfig(v, files, sample)}
            onPushConfig={(v, files, base) => api.pushCueConfig(v, files, base)}
          />
        )}

        {mode === 'devicesTeam' && (
          <DevicesTeamView
            vaults={vaults}
            initialVault={selectedVault ?? vaults[0]?.vault ?? ''}
            onGetDeviceTree={() => api.getDeviceTree()}
            onRevokeDevice={(id, auth) => api.revokeDevice(id, auth)}
            onStartPairingSponsor={(t, auth, reauth) => api.startPairingSponsor(t, auth, reauth)}
            onPairingStatus={pairingStatus}
            onRespondPairing={(sid, ok) => api.respondPairing(sid, ok)}
            onListMembers={(v) => api.listMembers(v)}
            onCheckAccount={(h) => api.checkAccount(h)}
            onConfirmAccount={(d, fp, reauth) => api.confirmAccount(d, fp, reauth)}
            onShareVault={(v, d, r, ttl, reauth) => api.shareVault(v, d, r, ttl, reauth)}
            onUnshareVault={(v, d) => api.unshareVault(v, d)}
            onSweepVault={(v) => api.sweepVault(v)}
            onRotateVault={(v) => api.rotateVault(v)}
          />
        )}

        {mode === 'watchtower' && (
          <WatchtowerView
            onRunWatchtower={runWatchtower}
            onDismissAlert={(id, dismiss) => api.dismissWatchtowerAlert(id, dismiss)}
            onJumpToItem={openItemDetail}
          />
        )}

        {mode === 'importBackup' && (
          <ImportBackupView
            onPreviewImport={(input) => api.previewImport(input)}
            onCommitImport={(id, policy, ov, personal, cont) =>
              api.commitImport(id, policy, ov, personal, cont)
            }
            onCancelImport={(id) => api.cancelImport(id)}
            onInspectBackup={(b64) => api.inspectDernBackup(b64)}
            onExportBackup={(reauth, pw) => api.exportDernBackup(reauth, pw)}
            onOpenBackupsFolder={async () => {
              await api.openSavedFilesFolder('backups');
            }}
            onRestoreBackup={(pw, policy, personal, b64) =>
              api.restoreDernBackup(pw, policy, personal, b64)
            }
            onWorkspaceChanged={loadWorkspaceData}
          />
        )}

        {mode === 'authHost' && (
          <AuthHostView
            approvals={approvals}
            onResolve={async (id, approved, code) => {
              await api.resolveApproval(id, approved, code);
              const next = await api.listApprovals();
              setApprovals(next);
              showToast(approved ? 'Authorization approved' : 'Authorization denied');
            }}
            onRefresh={async () => {
              const next = await api.listApprovals();
              setApprovals(next);
            }}
          />
        )}
      </div>

      {/* Spotlight Modal */}
      <SpotlightModal
        open={spotlightOpen}
        items={spotlightItems}
        onClose={() => setSpotlightOpen(false)}
        onSelectItem={(item) => void openItemDetail(item.vault, item.itemId)}
        onCopyField={handleCopyField}
        onGeneratePassword={(len, sym) => api.generatePassword(len, sym)}
        onCopyGeneratedPassword={handleCopyGenerated}
        onLaunchUrl={handleLaunchUrl}
        onOpenFullGenerator={() => setGeneratorOpen(true)}
      />

      {/* Unified Secret Generator Modal */}
      <GeneratorModal
        open={generatorOpen}
        onClose={() => setGeneratorOpen(false)}
        onGenerateSecret={(req, domain, record) => api.generateSecret(req, domain, record)}
        onCopySecret={async (secret) => {
          const st = await api.copyGeneratedSecret(secret);
          setClipboard(st);
          showToast(`Copied concealed secret (${st.remainingSecs}s auto-clear)`);
          return st;
        }}
        onListHistory={(limit) => api.listGeneratorHistory(limit)}
        onRevealHistoryEntry={async (id) => {
          const res = await api.revealGeneratorHistoryEntry(id);
          return res.value;
        }}
        onCopyHistoryEntry={async (id) => {
          const st = await api.copyGeneratorHistoryEntry(id);
          setClipboard(st);
          showToast(`Copied concealed secret (${st.remainingSecs}s auto-clear)`);
          return st;
        }}
        onClearHistory={() => api.clearGeneratorHistory()}
      />

      {/* Item Editor Modal */}
      {editorOpen && (
        <ItemEditorModal
          open={editorOpen}
          vaults={vaults}
          defaultVault={selectedVault ?? vaults[0]?.vault ?? ''}
          coreTypes={coreTypes}
          editingItem={editingItem}
          onClose={() => {
            setEditorOpen(false);
            setEditingItem(null);
          }}
          onSave={handleSaveItem}
          onGeneratePassword={(len, sym) => api.generatePassword(len, sym)}
        />
      )}

      {/* New Vault Modal */}
      {newVaultOpen && (
        <div className="modal-overlay" role="dialog" aria-label="Create Vault">
          <div className="modal-card" style={{ maxWidth: 420 }}>
            <div className="modal-header">
              <strong>Create Encrypted Vault</strong>
              <button type="button" className="btn btn-icon" onClick={() => setNewVaultOpen(false)}>
                <X size={15} />
              </button>
            </div>
            <form onSubmit={handleCreateVault}>
              <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <input
                  type="text"
                  autoFocus
                  className="input"
                  placeholder="Vault name (e.g. Infrastructure, Engineering)"
                  value={newVaultName}
                  onChange={(e) => setNewVaultName(e.target.value)}
                />
                <label style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <input
                    type="checkbox"
                    checked={newVaultPersonal}
                    onChange={(e) => setNewVaultPersonal(e.target.checked)}
                  />
                  Personal-only space (cannot be shared)
                </label>
              </div>
              <div className="modal-footer">
                <button type="button" className="btn" onClick={() => setNewVaultOpen(false)}>
                  Cancel
                </button>
                <button type="submit" className="btn btn-primary">
                  Create Vault
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Concealed Clipboard & Action Toast */}
      {(toast || clipboard.active) && (
        <div className="toast-banner" role="status">
          {clipboard.active && (
            <>
              <span className="pill emerald mono">
                Clipboard concealed · {clipboard.remainingSecs}s
              </span>
              <button
                type="button"
                className="btn btn-sm"
                onClick={async () => {
                  const st = await api.wipeClipboard();
                  setClipboard(st);
                  showToast('Clipboard cleared');
                }}
              >
                Wipe Now
              </button>
            </>
          )}
          {toast && <span style={{ fontSize: 12 }}>{toast}</span>}
        </div>
      )}
    </div>
  );
};
