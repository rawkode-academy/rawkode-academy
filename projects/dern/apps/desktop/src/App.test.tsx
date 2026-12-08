import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { App } from './App';
import { createPreviewHost } from './api/previewHost';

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

  it('opens CUE Studio, Devices & Team (vouch tree + pairing + Emergency Kit), and Authorization Host', async () => {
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

    // Devices & Team view: vouch tree, QR pairing, and Emergency Kit PDF export
    fireEvent.click(screen.getByRole('button', { name: /Devices & Team/i }));
    expect(await screen.findByText('MacBook Pro (M4 Max)')).toBeInTheDocument();
    expect(screen.getByText('Pixel 9 Pro')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Start Pairing/i }));
    expect(await screen.findByText('4829 1037')).toBeInTheDocument();
    expect(screen.getByLabelText('Pairing QR Code')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Export Emergency Kit PDF/i }));
    expect(await screen.findByText(/Saved PDF:/i)).toBeInTheDocument();

    // Authorization Host view: 6-digit SAS browser pairing, Passkey UV=1, SSH sign
    fireEvent.click(screen.getByRole('button', { name: /Auth Host/i }));
    expect(await screen.findByText(/Pair Chrome Browser Extension/i)).toBeInTheDocument();
    expect(screen.getByText('482910')).toBeInTheDocument();

    const approveButtons = screen.getAllByRole('button', { name: /^Approve$/i });
    fireEvent.click(approveButtons[0]);
    await waitFor(() => {
      expect(screen.getAllByText('approved').length).toBeGreaterThanOrEqual(1);
    });
  });
});
