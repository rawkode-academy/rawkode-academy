import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import 'item_detail_screen.dart';
import 'item_editor_screen.dart';

/// Vault browser, instant cross-vault Quick Search, and item list view.
class VaultsScreen extends StatefulWidget {
  const VaultsScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<VaultsScreen> createState() => _VaultsScreenState();
}

class _VaultsScreenState extends State<VaultsScreen> {
  final TextEditingController _searchCtrl = TextEditingController();

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final vaults = ctrl.vaults;
    final selected = ctrl.selectedVault;

    return LayoutBuilder(
      builder: (context, constraints) {
        final wide = constraints.maxWidth >= 860;
        final searchQuery = ctrl.searchQuery.trim();
        final listBody = _buildItemPane(context, ctrl, selected, wide: wide);

        return Column(
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
              child: wide
                  ? Row(
                      children: <Widget>[
                        Expanded(
                          child: SearchBar(
                            key: const Key('vaults_quick_search_bar'),
                            controller: _searchCtrl,
                            hintText: 'Quick Search across vaults, tags, and URLs…',
                            leading: const Icon(Icons.search),
                            trailing: <Widget>[
                              if (searchQuery.isNotEmpty)
                                IconButton(
                                  onPressed: () {
                                    _searchCtrl.clear();
                                    ctrl.updateSearchQuery('');
                                  },
                                  icon: const Icon(Icons.clear),
                                ),
                            ],
                            onChanged: ctrl.updateSearchQuery,
                          ),
                        ),
                        const SizedBox(width: 10),
                        FilledButton.tonalIcon(
                          onPressed: () => _showCreateVaultDialog(context, ctrl),
                          icon: const Icon(Icons.create_new_folder_outlined),
                          label: const Text('New vault'),
                        ),
                        const SizedBox(width: 8),
                        OutlinedButton.icon(
                          onPressed: () => _showJoinVaultDialog(context, ctrl),
                          icon: const Icon(Icons.group_add_outlined),
                          label: const Text('Join'),
                        ),
                      ],
                    )
                  : Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        SearchBar(
                          key: const Key('vaults_quick_search_bar'),
                          controller: _searchCtrl,
                          hintText: 'Quick Search vaults, tags, URLs…',
                          leading: const Icon(Icons.search),
                          trailing: <Widget>[
                            if (searchQuery.isNotEmpty)
                              IconButton(
                                onPressed: () {
                                  _searchCtrl.clear();
                                  ctrl.updateSearchQuery('');
                                },
                                icon: const Icon(Icons.clear),
                              ),
                          ],
                          onChanged: ctrl.updateSearchQuery,
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 8,
                          runSpacing: 6,
                          children: <Widget>[
                            FilledButton.tonalIcon(
                              onPressed: () => _showCreateVaultDialog(context, ctrl),
                              icon: const Icon(Icons.create_new_folder_outlined, size: 18),
                              label: const Text('New vault'),
                            ),
                            OutlinedButton.icon(
                              onPressed: () => _showJoinVaultDialog(context, ctrl),
                              icon: const Icon(Icons.group_add_outlined, size: 18),
                              label: const Text('Join'),
                            ),
                          ],
                        ),
                      ],
                    ),
            ),
            if (searchQuery.isNotEmpty)
              Expanded(child: _buildSearchResults(context, ctrl))
            else if (wide)
              Expanded(
                child: Row(
                  children: <Widget>[
                    SizedBox(
                      width: 280,
                      child: ListView.builder(
                        padding: const EdgeInsets.fromLTRB(12, 4, 8, 16),
                        itemCount: vaults.length,
                        itemBuilder: (context, i) => _VaultTile(
                          vault: vaults[i],
                          selected: selected?.reference == vaults[i].reference,
                          onTap: () => ctrl.selectVault(vaults[i]),
                        ),
                      ),
                    ),
                    const VerticalDivider(width: 1),
                    Expanded(child: listBody),
                  ],
                ),
              )
            else ...<Widget>[
              SizedBox(
                height: 62,
                child: ListView.separated(
                  scrollDirection: Axis.horizontal,
                  padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
                  itemCount: vaults.length,
                  separatorBuilder: (_, _) => const SizedBox(width: 8),
                  itemBuilder: (context, i) {
                    final v = vaults[i];
                    return ChoiceChip(
                      label: Text('${v.name} (${v.itemCount})'),
                      avatar: v.safeForTravel ? const Icon(Icons.flight_takeoff, size: 16) : null,
                      selected: selected?.reference == v.reference,
                      onSelected: (_) => ctrl.selectVault(v),
                    );
                  },
                ),
              ),
              Expanded(child: listBody),
            ],
          ],
        );
      },
    );
  }

  Widget _buildSearchResults(BuildContext context, DernController ctrl) {
    final hits = ctrl.searchHits;
    if (hits.isEmpty) {
      return const Center(child: Text('No items match your search.'));
    }
    return ListView.separated(
      padding: const EdgeInsets.all(16),
      itemCount: hits.length,
      separatorBuilder: (_, _) => const SizedBox(height: 8),
      itemBuilder: (context, index) {
        final hit = hits[index];
        return Card(
          child: ListTile(
            leading: Icon(_iconForKind(hit.kind)),
            title: Text(hit.name),
            subtitle: Text('${hit.kind} · ${hit.vaultName.isEmpty ? hit.vault : hit.vaultName}'),
            trailing: Wrap(
              spacing: 6,
              children: <Widget>[
                if (hit.hasTotp) const Icon(Icons.timer_outlined, size: 18),
                if (hit.favorite) const Icon(Icons.star, size: 18),
              ],
            ),
            onTap: () async {
              await ctrl.openItem(hit.vault, hit.itemId);
              if (context.mounted) {
                await Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => ItemDetailScreen(controller: ctrl),
                  ),
                );
              }
            },
          ),
        );
      },
    );
  }

  Widget _buildItemPane(
    BuildContext context,
    DernController ctrl,
    VaultSummary? selected, {
    required bool wide,
  }) {
    if (selected == null) {
      return const Center(child: Text('Create or select a vault to view items.'));
    }

    final list = switch (ctrl.itemFilter) {
      ItemListFilter.active => ctrl.items,
      ItemListFilter.favourites => ctrl.items.where((i) => i.favorite).toList(),
      ItemListFilter.archived => ctrl.archivedItems,
      ItemListFilter.trash => ctrl.trashedItems,
    };

    return Column(
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
          child: Row(
            children: <Widget>[
              Expanded(
                child: Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  children: <Widget>[
                    FilterChip(
                      selected: ctrl.itemFilter == ItemListFilter.active,
                      onSelected: (_) => ctrl.setItemFilter(ItemListFilter.active),
                      label: Text('Active (${ctrl.items.length})'),
                    ),
                    FilterChip(
                      selected: ctrl.itemFilter == ItemListFilter.favourites,
                      onSelected: (_) => ctrl.setItemFilter(ItemListFilter.favourites),
                      label: Text('Favourites (${ctrl.items.where((i) => i.favorite).length})'),
                    ),
                    FilterChip(
                      selected: ctrl.itemFilter == ItemListFilter.archived,
                      onSelected: (_) => ctrl.setItemFilter(ItemListFilter.archived),
                      label: Text('Archived (${ctrl.archivedItems.length})'),
                    ),
                    FilterChip(
                      selected: ctrl.itemFilter == ItemListFilter.trash,
                      onSelected: (_) => ctrl.setItemFilter(ItemListFilter.trash),
                      label: Text('Trash (${ctrl.trashedItems.length})'),
                    ),
                  ],
                ),
              ),
              if (selected.role != 'reader')
                FilledButton.icon(
                  key: const Key('new_item_btn'),
                  onPressed: () async {
                    await Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => ItemEditorScreen(
                          controller: ctrl,
                          vault: selected,
                        ),
                      ),
                    );
                  },
                  icon: const Icon(Icons.add),
                  label: const Text('New item'),
                ),
            ],
          ),
        ),
        Expanded(
          child: list.isEmpty
              ? Center(
                  child: Text(
                    'No items in ${ctrl.itemFilter.name}.',
                    style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                          color: Theme.of(context).colorScheme.onSurfaceVariant,
                        ),
                  ),
                )
              : ListView.separated(
                  padding: const EdgeInsets.fromLTRB(16, 4, 16, 24),
                  itemCount: list.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 8),
                  itemBuilder: (context, index) {
                    final item = list[index];
                    return Card(
                      child: ListTile(
                        leading: CircleAvatar(
                          child: Icon(_iconForKind(item.kind), size: 20),
                        ),
                        title: Text(item.name),
                        subtitle: Text(
                          <String>[
                            item.kind,
                            if (item.tags.isNotEmpty) item.tags.join(', '),
                            if (item.needsRotation) 'Rotate secret',
                          ].join(' · '),
                        ),
                        trailing: Wrap(
                          spacing: 6,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: <Widget>[
                            if (item.hasTotp)
                              const Tooltip(
                                message: 'Has 2FA TOTP',
                                child: Icon(Icons.timer_outlined, size: 18),
                              ),
                            if (item.hasPasskey)
                              const Tooltip(
                                message: 'Has Passkey',
                                child: Icon(Icons.key_outlined, size: 18),
                              ),
                            if (item.needsRotation)
                              Icon(
                                Icons.warning_amber_rounded,
                                size: 18,
                                color: Theme.of(context).colorScheme.error,
                              ),
                            if (item.trashed) ...<Widget>[
                              IconButton(
                                tooltip: 'Restore',
                                onPressed: () => ctrl.restoreTrashedItem(
                                  selected.reference,
                                  item.itemId,
                                ),
                                icon: const Icon(Icons.restore_from_trash),
                              ),
                              IconButton(
                                tooltip: 'Purge permanently',
                                onPressed: () => ctrl.purgeTrashedItem(
                                  selected.reference,
                                  item.itemId,
                                ),
                                icon: const Icon(Icons.delete_forever),
                              ),
                            ],
                          ],
                        ),
                        onTap: () async {
                          await ctrl.openItem(selected.reference, item.itemId);
                          if (context.mounted) {
                            await Navigator.of(context).push(
                              MaterialPageRoute<void>(
                                builder: (_) => ItemDetailScreen(controller: ctrl),
                              ),
                            );
                          }
                        },
                      ),
                    );
                  },
                ),
        ),
      ],
    );
  }

  IconData _iconForKind(String kind) => switch (kind) {
        '#Login' => Icons.login,
        '#Passkey' => Icons.fingerprint,
        '#Database' => Icons.storage,
        '#SshKey' => Icons.terminal,
        '#CreditCard' => Icons.credit_card,
        '#Passport' || '#DrivingLicence' => Icons.badge_outlined,
        '#ApiKey' || '#Env' => Icons.code,
        '#CryptoWallet' => Icons.account_balance_wallet_outlined,
        '#WirelessRouter' => Icons.wifi,
        _ => Icons.lock_outline,
      };

  Future<void> _showCreateVaultDialog(BuildContext context, DernController ctrl) async {
    final nameCtrl = TextEditingController();
    var personal = false;
    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialog) => AlertDialog(
          title: const Text('Create vault'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              TextField(
                controller: nameCtrl,
                decoration: const InputDecoration(labelText: 'Vault name'),
              ),
              const SizedBox(height: 10),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                value: personal,
                onChanged: (v) => setDialog(() => personal = v),
                title: const Text('Personal only (cannot be shared)'),
              ),
            ],
          ),
          actions: <Widget>[
            TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
            FilledButton(
              onPressed: () async {
                Navigator.of(ctx).pop();
                await ctrl.createVault(name: nameCtrl.text.trim(), personal: personal);
              },
              child: const Text('Create'),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _showJoinVaultDialog(BuildContext context, DernController ctrl) async {
    final refCtrl = TextEditingController();
    final fpCtrl = TextEditingController();
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Join shared vault'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TextField(
              controller: refCtrl,
              decoration: const InputDecoration(
                labelText: 'Vault reference (at:space/...)',
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: fpCtrl,
              decoration: const InputDecoration(
                labelText: 'Owner root fingerprint (optional if already pinned)',
              ),
            ),
          ],
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
          FilledButton(
            onPressed: () async {
              Navigator.of(ctx).pop();
              await ctrl.bridge.joinVault(
                reference: refCtrl.text.trim(),
                fingerprint: fpCtrl.text.trim().isEmpty ? null : fpCtrl.text.trim(),
              );
              await ctrl.refreshVaults();
            },
            child: const Text('Join vault'),
          ),
        ],
      ),
    );
  }
}

class _VaultTile extends StatelessWidget {
  const _VaultTile({
    required this.vault,
    required this.selected,
    required this.onTap,
  });

  final VaultSummary vault;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      color: selected ? scheme.primaryContainer : scheme.surfaceContainerLow,
      child: ListTile(
        leading: Icon(
          vault.safeForTravel ? Icons.flight_takeoff : Icons.folder_shared_outlined,
          color: selected ? scheme.onPrimaryContainer : scheme.primary,
        ),
        title: Text(
          vault.name,
          style: TextStyle(
            fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
            color: selected ? scheme.onPrimaryContainer : scheme.onSurface,
          ),
        ),
        subtitle: Text('${vault.itemCount} item(s) · ${vault.role} · epoch ${vault.epoch}'),
        onTap: onTap,
      ),
    );
  }
}
