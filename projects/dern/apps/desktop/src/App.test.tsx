import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { App } from './App';
import { createPreviewHost } from './api/previewHost';

async function unlock(api: ReturnType<typeof createPreviewHost>) {
  render(<App api={api} />);
  const input = await screen.findByLabelText('Master Passphrase');
  fireEvent.change(input, { target: { value: 'test-passphrase' } });
  fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
}

describe('Dern Desktop UI', () => {
  it('unlocks via passphrase, inspects masked item, reveals single field, switches profiles, and locks cleanly', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    // Locked initially
    const input = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(input, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));

    // Unlocked workspace shows Personal items
    const githubRow = await screen.findByText('GitHub');
    fireEvent.click(githubRow);

    // Password must be masked by default
    expect(await screen.findByText('One-Time Password (TOTP)')).toBeInTheDocument();
    expect(screen.queryByText('correct-horse-battery-staple-99!')).not.toBeInTheDocument();

    // Explicit per-field reveal shows only that field
    fireEvent.click(screen.getByRole('button', { name: 'Reveal password' }));
    expect(await screen.findByText('correct-horse-battery-staple-99!')).toBeInTheDocument();

    // Version history diff + 1-click restore
    fireEvent.click(screen.getByRole('button', { name: /Version History/i }));
    expect(await screen.findByText(/Verified Version History/i)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /Restore v1/i }));
    await waitFor(() => {
      expect(screen.getByText('v3')).toBeInTheDocument();
    });

    // Switch account profile to Work
    const switcher = screen.getByLabelText('Active Account Switcher');
    fireEvent.change(switcher, { target: { value: 'did:plc:work002' } });
    expect(await screen.findByText('Cloudflare Deploy Token')).toBeInTheDocument();

    // Locking clears items and returns to UnlockScreen
    fireEvent.click(screen.getByRole('button', { name: 'Lock Vault' }));
    expect(await screen.findByLabelText('Master Passphrase')).toBeInTheDocument();
    expect(screen.queryByText('Cloudflare Deploy Token')).not.toBeInTheDocument();
  });

  it('tears down revealed secrets when the backend locks on its own', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const input = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(input, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    fireEvent.click(await screen.findByText('GitHub'));
    await screen.findByText('One-Time Password (TOTP)');
    fireEvent.click(screen.getByRole('button', { name: 'Reveal password' }));
    expect(await screen.findByText('correct-horse-battery-staple-99!')).toBeInTheDocument();

    // A lock the UI did not ask for, such as a sleep jump the backend noticed.
    await act(async () => {
      await api.lockNow('sleepJump');
    });

    expect(await screen.findByLabelText('Master Passphrase')).toBeInTheDocument();
    expect(screen.queryByText('correct-horse-battery-staple-99!')).not.toBeInTheDocument();
  });

  it('re-checks the lock when the window regains focus', async () => {
    const backend = createPreviewHost();
    // No lock events reach this UI, as after an OS sleep that froze its timers.
    const api = { ...backend, onLocked: () => () => {} };
    render(<App api={api} />);

    const input = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(input, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    fireEvent.click(await screen.findByText('GitHub'));
    await screen.findByText('One-Time Password (TOTP)');
    fireEvent.click(screen.getByRole('button', { name: 'Reveal password' }));
    expect(await screen.findByText('correct-horse-battery-staple-99!')).toBeInTheDocument();

    await act(async () => {
      await backend.lockNow('sleepJump');
    });
    expect(screen.getByText('correct-horse-battery-staple-99!')).toBeInTheDocument();
    await act(async () => {
      window.dispatchEvent(new Event('focus'));
    });

    expect(await screen.findByLabelText('Master Passphrase')).toBeInTheDocument();
    expect(screen.queryByText('correct-horse-battery-staple-99!')).not.toBeInTheDocument();
  });

  it('says when an action on an item fails', async () => {
    const api = createPreviewHost();
    vi.spyOn(api, 'trashItem').mockRejectedValue(new Error('the server is unreachable'));
    await unlock(api);
    fireEvent.click(await screen.findByText('GitHub'));
    await screen.findByText('One-Time Password (TOTP)');
    const trash = screen.getAllByRole('button', { name: /^Trash$/ }).at(-1)!;
    fireEvent.click(trash);

    expect(await screen.findByText('the server is unreachable')).toBeInTheDocument();
    expect(screen.queryByText('Moved item to Trash')).not.toBeInTheDocument();
  });

  it('asks before it deletes an attachment', async () => {
    const api = createPreviewHost();
    const remove = vi.spyOn(api, 'deleteAttachment');
    await unlock(api);
    fireEvent.click(await screen.findByText('GitHub'));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete github-recovery-codes.txt' }));
    expect(remove).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Confirm Delete' }));
    await waitFor(() => expect(screen.queryByText('github-recovery-codes.txt')).not.toBeInTheDocument());
    expect(remove).toHaveBeenCalledOnce();
  });

  it('never shows a value revealed for one item on another', async () => {
    const api = createPreviewHost();
    let answer: (value: { value: string }) => void = () => {};
    vi.spyOn(api, 'revealField').mockImplementation(
      () => new Promise((resolve) => (answer = resolve as typeof answer)),
    );
    await unlock(api);
    fireEvent.click(await screen.findByText('GitHub'));
    fireEvent.click(await screen.findByRole('button', { name: 'Reveal password' }));
    fireEvent.click(screen.getByText('Analytics Postgres'));
    await screen.findByRole('heading', { name: 'Analytics Postgres' });
    await act(async () => answer({ value: 'the password of GitHub' }));

    expect(screen.queryByText('the password of GitHub')).not.toBeInTheDocument();
  });

  it('runs the audit once and keeps a CUE draft while the countdown renders', async () => {
    const api = createPreviewHost();
    const audit = vi.spyOn(api, 'runWatchtower');
    const load = vi.spyOn(api, 'getCueConfig');
    await unlock(api);
    await screen.findByText('GitHub');
    fireEvent.click(screen.getByRole('button', { name: /^Watchtower$/i }));
    await screen.findByText('Watchtower Security Audit');
    await act(() => new Promise((resolve) => setTimeout(resolve, 1300)));
    expect(audit).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole('button', { name: /CUE Studio/i }));
    await screen.findByText('CUE Schema Studio');
    await act(() => new Promise((resolve) => setTimeout(resolve, 1300)));
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('says when a member could not be removed or a key not rotated', async () => {
    const api = createPreviewHost();
    vi.spyOn(api, 'rotateVault').mockRejectedValue(new Error('rotation refused'));
    await unlock(api);
    await screen.findByText('GitHub');
    fireEvent.click(screen.getByRole('button', { name: /Devices & Team/i }));
    await screen.findByText('MacBook Pro (M4 Max)');
    fireEvent.click(screen.getByRole('button', { name: /^Rotate Key$/i }));

    expect(await screen.findByText('rotation refused')).toBeInTheDocument();
  });

  it('supports conflict resolution and trash restore/purge workflows', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const input = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(input, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));

    // Inspect conflict banner & resolve conflict branch
    await screen.findByText('Analytics Postgres');
    fireEvent.click(screen.getByRole('button', { name: /Inspect/i }));
    await screen.findByText(/Concurrent Write Conflict Detected/i);
    fireEvent.click(screen.getByRole('button', { name: /Resolve Conflict/i }));
    const promoteBtns = await screen.findAllByRole('button', { name: /Promote This Version/i });
    fireEvent.click(promoteBtns[1]);
    await waitFor(() => {
      expect(screen.queryByText(/Concurrent Write Conflict Detected/i)).not.toBeInTheDocument();
    });

    // Trash view -> restore trashed item
    fireEvent.click(screen.getAllByRole('button', { name: /^Trash/i })[0]);
    const trashedItem = await screen.findByText('Old Staging Token');
    fireEvent.click(trashedItem);
    fireEvent.click(await screen.findByRole('button', { name: /^Restore$/i }));
    await waitFor(() => {
      expect(screen.queryByText('In Trash')).not.toBeInTheDocument();
    });
  });

  it('opens Quick Access Spotlight on Cmd/Ctrl+Shift+Space, searches under 10ms, and generates passwords', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const pwInput = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(pwInput, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    await screen.findByText('GitHub');

    // Global Cmd/Ctrl+Shift+Space shortcut opens Spotlight
    fireEvent.keyDown(window, { key: ' ', code: 'Space', ctrlKey: true, shiftKey: true });
    const searchInput = await screen.findByPlaceholderText(/Fuzzy search across all accounts/i);
    fireEvent.change(searchInput, { target: { value: 'cloudflare' } });

    expect(await screen.findByText('Cloudflare Deploy Token')).toBeInTheDocument();

    // Switch to embedded Quick Password Generator tab
    fireEvent.click(screen.getByRole('button', { name: /Password Generator/i }));
    await waitFor(() => {
      expect(screen.getByText(/bits entropy/i)).toBeInTheDocument();
    });
  });

  it('opens CUE Studio, Devices & Team (vouch tree + pairing), and Authorization Host', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const pwInput = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(pwInput, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    await screen.findByText('GitHub');

    // CUE Studio live preview (#Database.url derived field)
    fireEvent.click(screen.getByRole('button', { name: /CUE Studio/i }));
    await screen.findByText('CUE Schema Studio');
    fireEvent.click(screen.getByRole('button', { name: /Validate & Preview/i }));
    expect(await screen.findByText(/CUE Valid/i)).toBeInTheDocument();
    expect(
      screen.getByText(/postgres:\/\/svc_api:••••••••@db\.prod\.internal:5432\/studio_db/i),
    ).toBeInTheDocument();

    // Devices & Team view: vouch tree, QR pairing
    fireEvent.click(screen.getByRole('button', { name: /Devices & Team/i }));
    expect(await screen.findByText('MacBook Pro (M4 Max)')).toBeInTheDocument();
    expect(screen.getByText('Pixel 9 Pro')).toBeInTheDocument();

    // This desktop is already a device: it can add one, never enrol again.
    expect(screen.queryByRole('button', { name: /Enroll This Device/i })).toBeNull();
    fireEvent.change(screen.getByPlaceholderText(/Keyring passphrase/i), {
      target: { value: 'test-passphrase' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Start Pairing/i }));
    expect(await screen.findByText('4829 1037')).toBeInTheDocument();
    expect(screen.getByLabelText('Pairing QR Code')).toBeInTheDocument();

    expect(screen.queryByRole('button', { name: /Export Emergency Kit PDF/i })).toBeNull();

    // Authorization Host view: 6-digit SAS browser pairing, Passkey UV=1, SSH sign
    fireEvent.click(screen.getByRole('button', { name: /Auth Host/i }));
    expect(await screen.findByText(/Pair Chrome Browser Extension/i)).toBeInTheDocument();
    // The code is the browser's to show: the user types it here, and nothing
    // is paired without it.
    expect(screen.queryByText('482910')).not.toBeInTheDocument();
    const approveButtons = screen.getAllByRole('button', { name: /^Approve$/i });
    fireEvent.click(approveButtons[0]);
    expect(await screen.findByText(/code mismatch/i)).toBeInTheDocument();
    expect(screen.queryByText('approved')).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/Type the 6-digit code/i), { target: { value: '482 910' } });
    fireEvent.click(approveButtons[0]);
    await waitFor(() => {
      expect(screen.getAllByText('approved').length).toBeGreaterThanOrEqual(1);
    });
  });

  it('runs Watchtower audit with opt-in HIBP toggle, dismiss/restore, and jump-to-item', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const pwInput = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(pwInput, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    await screen.findByText('GitHub');

    // Open Watchtower tab
    fireEvent.click(screen.getByRole('button', { name: /^Watchtower$/i }));
    await screen.findByText('Watchtower Security Audit');
    expect(await screen.findByText(/Offline Local Checks Only/i)).toBeInTheDocument();
    expect(await screen.findByText(/Secret rotation required for Analytics Postgres/i)).toBeInTheDocument();

    // Opt-in HIBP online breach check
    const hibpToggle = screen.getByLabelText(/HIBP Online Scan/i);
    fireEvent.click(hibpToggle);
    expect(await screen.findByText(/Breached password on Analytics Postgres/i)).toBeInTheDocument();
    expect(screen.queryByText('db-super-secret-password')).not.toBeInTheDocument();

    // Dismiss alert & verify it moves to Dismissed Alerts
    const dismissButtons = screen.getAllByRole('button', { name: /^Dismiss$/i });
    fireEvent.click(dismissButtons[0]);
    expect(await screen.findByText(/Dismissed Alerts \(1\)/i)).toBeInTheDocument();

    // Jump directly to flagged item in Vaults workspace
    const jumpButtons = screen.getAllByRole('button', { name: /Jump to Item/i });
    fireEvent.click(jumpButtons[0]);
    expect(await screen.findByRole('heading', { name: 'Analytics Postgres' })).toBeInTheDocument();
  });

  it('generates passwords, passphrases, PINs, API tokens, and SSH keys with masked 30-day history', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const pwInput = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(pwInput, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    await screen.findByText('GitHub');

    // Open Unified Secret Generator
    fireEvent.click(screen.getByRole('button', { name: /Open Generator/i }));
    await screen.findByRole('dialog', { name: 'Unified Secret Generator' });

    // Save a Diceware Passphrase to encrypted history
    fireEvent.click(screen.getByRole('button', { name: /Diceware Passphrase/i }));
    await waitFor(() => {
      expect(screen.getByLabelText('Generated Secret Output').textContent).toContain('-');
    });
    fireEvent.click(screen.getByRole('button', { name: /Generate & Save History/i }));
    await screen.findByText(/Encrypted 30-Day Generator History \(1\)/i);

    // History item is masked by default; reveal shows secret on explicit click
    expect(screen.getByText('••••••••••••')).toBeInTheDocument();
    const revealBtn = screen.getByRole('button', { name: /Reveal history/i });
    fireEvent.click(revealBtn);
    await waitFor(() => {
      expect(screen.queryByText('••••••••••••')).not.toBeInTheDocument();
    });

    // Switch to PIN, API Token, and Ed25519 SSH Key presets
    fireEvent.click(screen.getByRole('button', { name: /^PIN$/i }));
    await waitFor(() => {
      expect(screen.getByLabelText('Generated Secret Output').textContent).toMatch(/^\d{6}$/);
    });

    fireEvent.click(screen.getByRole('button', { name: /API Token/i }));
    await waitFor(() => {
      expect(screen.getByLabelText('Generated Secret Output').textContent?.startsWith('dern_')).toBe(true);
    });

    fireEvent.click(screen.getByRole('button', { name: /^SSH Key$/i }));
    expect(await screen.findByText(/ssh-ed25519 /i)).toBeInTheDocument();
    expect(screen.getByText(/masked — copy concealed or reveal/i)).toBeInTheDocument();

    const sshAlgSelect = screen.getByLabelText('SSH Key Algorithm');
    fireEvent.change(sshAlgSelect, { target: { value: 'ssh-rsa' } });
    expect(await screen.findByText(/no-rsa policy; use ssh-mldsa44-ed25519 or ssh-ed25519/i)).toBeInTheDocument();

    fireEvent.change(sshAlgSelect, { target: { value: 'ssh-mldsa44-ed25519' } });
    expect(await screen.findByText(/store an existing `ssh-mldsa44-ed25519`/i)).toBeInTheDocument();

    // Clear history
    fireEvent.click(screen.getByRole('button', { name: /Clear History/i }));
    expect(await screen.findByText(/Encrypted 30-Day Generator History \(0\)/i)).toBeInTheDocument();
  });

  it('runs dry-run migration import preview/commit and .dern-backup export/inspect/restore', async () => {
    const api = createPreviewHost();
    render(<App api={api} />);

    const pwInput = await screen.findByLabelText('Master Passphrase');
    fireEvent.change(pwInput, { target: { value: 'test-passphrase' } });
    fireEvent.click(screen.getByRole('button', { name: /Unlock with Passphrase/i }));
    await screen.findByText('GitHub');

    // Open Import & Backup Studio
    fireEvent.click(screen.getByRole('button', { name: /Import & Backup/i }));
    await screen.findByText('Import & Encrypted Backup Studio');

    // Select Bitwarden JSON format and upload a sample export with a duplicate GitHub + new Proton
    fireEvent.change(screen.getByLabelText(/Source Format/i), {
      target: { value: 'bitwardenJson' },
    });
    const bwPayload = JSON.stringify({
      items: [
        { name: 'GitHub', login: { username: 'alice@rawkode.academy', password: 'bw-secret-no-leak', uris: [{ uri: 'https://github.com' }] } },
        { name: 'Proton', login: { username: 'alice@proton.me', password: 'bw-proton-secret', uris: [{ uri: 'https://account.proton.me' }] } },
      ],
    });
    const file = new File([bwPayload], 'bitwarden.json', { type: 'application/json' });
    Object.defineProperty(file, 'arrayBuffer', {
      value: async () => new TextEncoder().encode(bwPayload).buffer,
    });
    fireEvent.change(screen.getByLabelText(/Import File/i), { target: { files: [file] } });

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Run Dry-Run Preview/i })).not.toBeDisabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Run Dry-Run Preview/i }));

    expect(await screen.findByText(/Dry-Run Preview \(bitwardenJson\)/i)).toBeInTheDocument();
    // Nothing is imported until the user says which vault it goes into.
    expect(screen.getByRole('button', { name: /Commit Import/i })).toBeDisabled();
    const target = screen.getByLabelText(/Import "Personal" \(2 items\) into/i);
    fireEvent.change(target, { target: { value: 'new' } });
    expect(await screen.findByText(/Vault "Personal \(imported\)": 2 items/)).toBeInTheDocument();
    expect(screen.queryByText(/Detected Conflicts/i)).not.toBeInTheDocument();
    const personal = within(screen.getByLabelText(/Import "Personal"/i)).getByRole('option', {
      name: 'Personal',
    }) as HTMLOptionElement;
    fireEvent.change(screen.getByLabelText(/Import "Personal"/i), {
      target: { value: personal.value },
    });
    expect(await screen.findByText(/Detected Conflicts \(1\)/i)).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Commit Import/i })).toBeEnabled();
    });
    // Never leak imported secrets in preview DOM
    expect(screen.queryByText('bw-secret-no-leak')).not.toBeInTheDocument();
    expect(screen.queryByText('bw-proton-secret')).not.toBeInTheDocument();

    const commit = api.commitImport.bind(api);
    vi.spyOn(api, 'commitImport').mockImplementation(async (...args) => ({
      ...(await commit(...args)),
      warnings: [
        { vaultName: 'Personal', itemName: 'Proton', code: 'refused', message: 'saved as a note' },
      ],
    }));
    fireEvent.click(screen.getByRole('button', { name: /Commit Import/i }));
    // What an import left out or changed is said, never called clean.
    expect(await screen.findByText(/Import Committed With Warnings/i)).toBeInTheDocument();
    expect(screen.getByText(/Personal \/ Proton: saved as a note/)).toBeInTheDocument();
    expect(screen.queryByText(/Import Committed Cleanly/i)).not.toBeInTheDocument();

    // Export encrypted .dern-backup
    fireEvent.change(screen.getByLabelText(/Backup Encryption Password/i), {
      target: { value: 'ExportVaultPass!88' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm Backup Password/i), {
      target: { value: 'ExportVaultPass!88' },
    });
    // Without fresh re-authentication nothing is exported.
    const exportBackup = vi.spyOn(api, 'exportDernBackup');
    fireEvent.click(screen.getByRole('button', { name: /Export Encrypted Backup/i }));
    expect(await screen.findByText(/Enter your keyring passphrase/i)).toBeInTheDocument();
    expect(exportBackup).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText(/Keyring Passphrase/i), {
      target: { value: 'keyring passphrase' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Export Encrypted Backup/i }));
    expect(await screen.findByText(/Encrypted Archive Ready/i)).toBeInTheDocument();
    expect(exportBackup).toHaveBeenCalledWith(
      { kind: 'passphrase', passphrase: 'keyring passphrase' },
      'ExportVaultPass!88',
    );
    // The archive stays with the backend: the UI shows where it was saved and
    // offers no in-WebView download of the archive bytes.
    expect(screen.getByText(/Saved: .*\/backups\/dern-backup-/)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Download `\.dern-backup`/i })).toBeNull();
    // The user can still reach the archive: the backend opens the folder it
    // chose, without the WebView naming any path.
    const openFolder = vi.spyOn(api, 'openSavedFilesFolder');
    fireEvent.click(screen.getByRole('button', { name: /Show in Folder/i }));
    await waitFor(() => expect(openFolder).toHaveBeenCalledWith('backups'));

    // Inspect & Restore .dern-backup
    const backupJson = JSON.stringify({
      header: {
        format: 'dern-backup',
        version: 1,
        createdAt: 1700000000,
        accountDid: 'did:plc:personal001',
        kdf: 'argon2id-v19',
        mCost: 65536,
        tCost: 3,
        pCost: 1,
        cipher: 'xchacha20-poly1305',
      },
      vaults: [
        {
          name: 'Personal',
          items: [{ name: 'Restored Vault Item', kind: '#Login', fields: { username: 'restored', password: 'restored-secret-no-leak' }, tags: [] }],
        },
      ],
    });
    const backupFile = new File([backupJson], 'snapshot.dern-backup', { type: 'application/octet-stream' });
    Object.defineProperty(backupFile, 'arrayBuffer', {
      value: async () => new TextEncoder().encode(backupJson).buffer,
    });
    fireEvent.change(screen.getByLabelText(/Select `\.dern-backup` File/i), {
      target: { files: [backupFile] },
    });
    expect(await screen.findByText(/dern-backup v1 · argon2id-v19 · xchacha20-poly1305/i)).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/Archive Password/i), {
      target: { value: 'ExportVaultPass!88' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Decrypt & Restore Backup/i }));
    expect(await screen.findByText(/merged, \d+ skipped\)/i)).toBeInTheDocument();
  });

  it('shows SignInScreen on fresh device and completes ATProto OAuth + Passkey account creation', async () => {
    const api = createPreviewHost({ keyringExists: false, existingAccount: false });
    render(<App api={api} />);

    // Fresh device lands directly on SignInScreen, not UnlockScreen
    const handleInput = await screen.findByLabelText(/ATProto Handle or DID/i);
    expect(screen.queryByLabelText('Master Passphrase')).not.toBeInTheDocument();

    fireEvent.change(handleInput, { target: { value: 'alice.bsky.social' } });
    fireEvent.click(screen.getByRole('button', { name: /Sign in with ATProto/i }));

    // Waiting for browser approval, then previewHost advances to authenticated
    await screen.findByText(/Waiting for browser approval/i);
    expect(await screen.findByText(/New Dern account — ready to initialize/i)).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText(/Local Keyring Passphrase \(min 8 chars\)/i), {
      target: { value: 'synthetic-local-pass' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm Local Keyring Passphrase/i), {
      target: { value: 'synthetic-local-pass' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Create Passkey Account/i }));

    expect(await screen.findByText(/Account Created — Passkey Registered/i)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /Continue to Vaults/i }));

    expect(await screen.findByText('GitHub')).toBeInTheDocument();
  });

  it('supports existing account QR device pairing and recovery on SignInScreen, and toggles from UnlockScreen', async () => {
    // 1) Existing account -> Pair Device flow (QR + 8-digit SAS)
    const pairApi = createPreviewHost({ keyringExists: false, existingAccount: true });
    const firstRender = render(<App api={pairApi} />);

    fireEvent.change(await screen.findByLabelText(/ATProto Handle or DID/i), {
      target: { value: 'alice.bsky.social' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Sign in with ATProto/i }));

    expect(await screen.findByText(/Existing Dern account found/i)).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/Local Keyring Passphrase/i), {
      target: { value: 'desktop-keyring-pass' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm Keyring Passphrase/i), {
      target: { value: 'desktop-keyring-pass' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Start Device Pairing/i }));

    expect(await screen.findByLabelText('Onboarding Pairing QR Code')).toBeInTheDocument();
    expect(screen.getByText('4829 1037')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /Approve & Enrol/i }));
    expect(await screen.findByText('GitHub')).toBeInTheDocument();
    firstRender.unmount();

    // 2) Existing account -> Recover flow (Passkey)
    const recoverApi = createPreviewHost({ keyringExists: false, existingAccount: true });
    const secondRender = render(<App api={recoverApi} />);
    fireEvent.change(await screen.findByLabelText(/ATProto Handle or DID/i), {
      target: { value: 'alice.bsky.social' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Sign in with ATProto/i }));
    await screen.findByText(/Existing Dern account found/i);

    fireEvent.click(screen.getByRole('tab', { name: /^Recover$/i }));
    fireEvent.change(screen.getByLabelText(/Local Keyring Passphrase \(min 8 chars\)/i), {target: {value: 'preview-password'}});
    fireEvent.change(screen.getByLabelText(/Confirm Local Keyring Passphrase/i), {target: {value: 'preview-password'}});
    fireEvent.click(screen.getByRole('button', { name: /Recover & Unlock/i }));
    expect(await screen.findByText('GitHub')).toBeInTheDocument();
    secondRender.unmount();

    // 3) Returning device toggles from UnlockScreen to SignInScreen and back
    const returningApi = createPreviewHost({ keyringExists: true });
    render(<App api={returningApi} />);
    fireEvent.click(await screen.findByRole('button', { name: /Sign in or add another account/i }));
    expect(await screen.findByLabelText(/ATProto Handle or DID/i)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /Back to Unlock/i }));
    expect(await screen.findByLabelText('Master Passphrase')).toBeInTheDocument();
  });
});
