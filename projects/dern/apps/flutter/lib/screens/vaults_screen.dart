import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:material_ui/material_ui.dart';

import '../bridge/item_templates.dart';
import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import 'item_detail_screen.dart';
import 'item_editor_screen.dart';

enum _VaultMenuAction { create, join }

/// Responsive vault browser, instant cross-vault Quick Search, grouped item
/// listing, and wide 3-pane master-detail workspace.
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
    final apple = isApplePlatform(context);

    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final showSidebar = width >= 680;
        final masterDetail = width >= 980;
        final searchQuery = ctrl.searchQuery.trim();

        if (!showSidebar) {
          return _buildCompactLayout(
            context,
            ctrl: ctrl,
            vaults: vaults,
            selected: selected,
            searchQuery: searchQuery,
            apple: apple,
          );
        }

        final listWidth = width >= 1080 ? 350.0 : 320.0;
        final listColumn = Column(
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(
                DernSpacing.md,
                DernSpacing.sm,
                DernSpacing.md,
                DernSpacing.xs,
              ),
              child: _buildSearchBar(ctrl, searchQuery, compact: true),
            ),
            Expanded(
              child: searchQuery.isNotEmpty
                  ? _buildSearchResults(
                      context,
                      ctrl,
                      masterDetail: masterDetail,
                    )
                  : _buildItemPane(
                      context,
                      ctrl,
                      selected,
                      compact: false,
                      masterDetail: masterDetail,
                      apple: apple,
                    ),
            ),
          ],
        );

        return Row(
          children: <Widget>[
            SizedBox(
              width: 220,
              child: _buildVaultSidebar(context, ctrl, vaults, selected),
            ),
            const VerticalDivider(width: 1),
            if (masterDetail) ...<Widget>[
              SizedBox(width: listWidth, child: listColumn),
              const VerticalDivider(width: 1),
              Expanded(child: _buildDetailPane(context, ctrl)),
            ] else
              Expanded(child: listColumn),
          ],
        );
      },
    );
  }

  Widget _buildCompactLayout(
    BuildContext context, {
    required DernController ctrl,
    required List<VaultSummary> vaults,
    required VaultSummary? selected,
    required String searchQuery,
    required bool apple,
  }) {
    final canCreateItem =
        selected != null && selected.role != 'reader' && searchQuery.isEmpty;

    final body = Column(
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(
            DernSpacing.md,
            DernSpacing.sm,
            DernSpacing.md,
            DernSpacing.xs,
          ),
          child: Row(
            children: <Widget>[
              Expanded(
                child: _buildSearchBar(ctrl, searchQuery, compact: true),
              ),
              const SizedBox(width: DernSpacing.xs),
              IconButton.filledTonal(
                tooltip: 'Vault actions',
                onPressed: () => _showVaultActionMenu(context, ctrl),
                icon: const Icon(Icons.create_new_folder_outlined, size: 20),
              ),
            ],
          ),
        ),
        if (searchQuery.isEmpty && vaults.isNotEmpty)
          SizedBox(
            height: 48,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              padding: const EdgeInsets.symmetric(
                horizontal: DernSpacing.md,
                vertical: 4,
              ),
              itemCount: vaults.length,
              separatorBuilder: (_, _) => const SizedBox(width: DernSpacing.xs),
              itemBuilder: (context, i) {
                final v = vaults[i];
                return ChoiceChip(
                  label: Text('${v.name} (${v.itemCount})'),
                  avatar: v.safeForTravel
                      ? const Icon(Icons.flight_takeoff, size: 15)
                      : null,
                  selected: selected?.reference == v.reference,
                  onSelected: (_) => ctrl.selectVault(v),
                );
              },
            ),
          ),
        Expanded(
          child: searchQuery.isNotEmpty
              ? _buildSearchResults(context, ctrl, masterDetail: false)
              : _buildItemPane(
                  context,
                  ctrl,
                  selected,
                  compact: true,
                  masterDetail: false,
                  apple: apple,
                ),
        ),
      ],
    );

    if (!canCreateItem || apple) {
      return body;
    }

    return Stack(
      children: <Widget>[
        body,
        Positioned(
          right: DernSpacing.md,
          bottom: DernSpacing.md,
          child: FloatingActionButton(
            key: const Key('new_item_btn'),
            tooltip: 'New item',
            onPressed: () => _openNewItem(context, ctrl, selected),
            child: const Icon(Icons.add),
          ),
        ),
      ],
    );
  }

  Widget _buildSearchBar(
    DernController ctrl,
    String searchQuery, {
    required bool compact,
  }) {
    return SearchBar(
      key: const Key('vaults_quick_search_bar'),
      controller: _searchCtrl,
      elevation: const WidgetStatePropertyAll<double>(0),
      constraints: const BoxConstraints(minHeight: 44, maxHeight: 48),
      hintText: compact
          ? 'Search vaults, tags, URLs…'
          : 'Quick Search across vaults, tags, and URLs…',
      leading: const Icon(Icons.search, size: 20),
      trailing: <Widget>[
        if (searchQuery.isNotEmpty)
          IconButton(
            tooltip: 'Clear search',
            onPressed: () {
              _searchCtrl.clear();
              ctrl.updateSearchQuery('');
            },
            icon: const Icon(Icons.clear, size: 18),
          ),
      ],
      onChanged: ctrl.updateSearchQuery,
    );
  }

  Widget _buildVaultSidebar(
    BuildContext context,
    DernController ctrl,
    List<VaultSummary> vaults,
    VaultSummary? selected,
  ) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(
            DernSpacing.md,
            DernSpacing.sm,
            DernSpacing.xs,
            DernSpacing.xs,
          ),
          child: Row(
            children: <Widget>[
              Expanded(
                child: Text(
                  'Vaults',
                  style: Theme.of(context).textTheme.titleSmall?.copyWith(
                        fontWeight: FontWeight.w600,
                        color: scheme.onSurfaceVariant,
                      ),
                ),
              ),
              IconButton(
                tooltip: 'New vault',
                onPressed: () => _showCreateVaultDialog(context, ctrl),
                icon: const Icon(Icons.create_new_folder_outlined, size: 19),
              ),
              IconButton(
                tooltip: 'Join shared vault',
                onPressed: () => _showJoinVaultDialog(context, ctrl),
                icon: const Icon(Icons.group_add_outlined, size: 19),
              ),
            ],
          ),
        ),
        Expanded(
          child: vaults.isEmpty
              ? const DernEmptyState(
                  icon: Icons.folder_off_outlined,
                  title: 'No vaults yet',
                )
              : ListView(
                  padding: const EdgeInsets.fromLTRB(
                    DernSpacing.sm,
                    DernSpacing.xxs,
                    DernSpacing.sm,
                    DernSpacing.md,
                  ),
                  children: <Widget>[
                    DernSurfaceGroup(
                      children: <Widget>[
                        for (final v in vaults)
                          DernListRow(
                            icon: v.safeForTravel
                                ? Icons.flight_takeoff
                                : Icons.folder_outlined,
                            title: Text(
                              v.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                            subtitle: Text('${v.itemCount} item(s) · ${v.role}'),
                            selected: selected?.reference == v.reference,
                            showChevron: false,
                            padding: const EdgeInsets.symmetric(
                              horizontal: DernSpacing.sm,
                              vertical: 10,
                            ),
                            onTap: () => ctrl.selectVault(v),
                          ),
                      ],
                    ),
                  ],
                ),
        ),
      ],
    );
  }

  Widget _buildDetailPane(BuildContext context, DernController ctrl) {
    final item = ctrl.selectedItem;
    if (item == null) {
      return const DernEmptyState(
        icon: Icons.touch_app_outlined,
        title: 'Select an item',
        message: 'Choose an item from the list to inspect its details, fields, and TOTP codes.',
      );
    }
    return ItemDetailContent(
      controller: ctrl,
      item: item,
      embedded: true,
    );
  }

  Widget _buildSearchResults(
    BuildContext context,
    DernController ctrl, {
    required bool masterDetail,
  }) {
    final hits = ctrl.searchHits;
    if (hits.isEmpty) {
      return const DernEmptyState(
        icon: Icons.search_off_outlined,
        title: 'No matching items',
        message: 'Try a different keyword, domain, tag, or clear the search filter.',
      );
    }

    final apple = isApplePlatform(context);
    return ListView(
      padding: DernInsets.pageCompact,
      children: <Widget>[
        DernSection(
          title: '${hits.length} match${hits.length == 1 ? '' : 'es'}',
          children: <Widget>[
            for (final hit in hits)
              DernListRow(
                icon: iconForItemKind(hit.kind),
                title: Text(hit.name),
                subtitle: Text(
                  '${formatKindLabel(hit.kind)} · '
                  '${hit.vaultName.isEmpty ? hit.vault : hit.vaultName}',
                ),
                selected: masterDetail && ctrl.selectedItem?.itemId == hit.itemId,
                showChevron: !masterDetail && apple,
                trailing: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    if (hit.hasTotp)
                      const Padding(
                        padding: EdgeInsets.only(right: 4),
                        child: Icon(Icons.timer_outlined, size: 17),
                      ),
                    if (hit.favorite)
                      Icon(
                        Icons.star_rounded,
                        size: 18,
                        color: Theme.of(context).colorScheme.primary,
                      ),
                  ],
                ),
                onTap: () => _openItem(
                  context,
                  ctrl,
                  hit.vault,
                  hit.itemId,
                  masterDetail: masterDetail,
                ),
              ),
          ],
        ),
      ],
    );
  }

  Widget _buildItemPane(
    BuildContext context,
    DernController ctrl,
    VaultSummary? selected, {
    required bool compact,
    required bool masterDetail,
    required bool apple,
  }) {
    if (selected == null) {
      return DernEmptyState(
        icon: Icons.folder_open_outlined,
        title: 'No vault selected',
        message: 'Create a new vault or join a shared vault to get started.',
        action: FilledButton.icon(
          onPressed: () => _showCreateVaultDialog(context, ctrl),
          icon: const Icon(Icons.create_new_folder_outlined),
          label: const Text('Create vault'),
        ),
      );
    }

    final list = switch (ctrl.itemFilter) {
      ItemListFilter.active => ctrl.items,
      ItemListFilter.favourites => ctrl.items.where((i) => i.favorite).toList(),
      ItemListFilter.archived => ctrl.archivedItems,
      ItemListFilter.trash => ctrl.trashedItems,
    };

    final canCreateItem = selected.role != 'reader';
    final favCount = ctrl.items.where((i) => i.favorite).length;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(
            DernSpacing.md,
            DernSpacing.xxs,
            DernSpacing.md,
            DernSpacing.xs,
          ),
          child: Row(
            children: <Widget>[
              Expanded(
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: <Widget>[
                      _filterChip(
                        selected: ctrl.itemFilter == ItemListFilter.active,
                        label: 'Active (${ctrl.items.length})',
                        onTap: () => ctrl.setItemFilter(ItemListFilter.active),
                      ),
                      const SizedBox(width: DernSpacing.xs),
                      _filterChip(
                        selected: ctrl.itemFilter == ItemListFilter.favourites,
                        label: 'Favourites ($favCount)',
                        onTap: () => ctrl.setItemFilter(ItemListFilter.favourites),
                      ),
                      const SizedBox(width: DernSpacing.xs),
                      _filterChip(
                        selected: ctrl.itemFilter == ItemListFilter.archived,
                        label: 'Archived (${ctrl.archivedItems.length})',
                        onTap: () => ctrl.setItemFilter(ItemListFilter.archived),
                      ),
                      const SizedBox(width: DernSpacing.xs),
                      _filterChip(
                        selected: ctrl.itemFilter == ItemListFilter.trash,
                        label: 'Trash (${ctrl.trashedItems.length})',
                        onTap: () => ctrl.setItemFilter(ItemListFilter.trash),
                      ),
                    ],
                  ),
                ),
              ),
              if (canCreateItem && (!compact || apple)) ...<Widget>[
                const SizedBox(width: DernSpacing.xs),
                if (compact && apple)
                  IconButton.filledTonal(
                    key: const Key('new_item_btn'),
                    tooltip: 'New item',
                    onPressed: () => _openNewItem(context, ctrl, selected),
                    icon: const Icon(CupertinoIcons.add, size: 19),
                  )
                else
                  FilledButton.icon(
                    key: const Key('new_item_btn'),
                    onPressed: () => _openNewItem(context, ctrl, selected),
                    icon: const Icon(Icons.add, size: 18),
                    label: const Text('New item'),
                  ),
              ],
            ],
          ),
        ),
        Expanded(
          child: list.isEmpty
              ? DernEmptyState(
                  icon: switch (ctrl.itemFilter) {
                    ItemListFilter.active => Icons.lock_outline,
                    ItemListFilter.favourites => Icons.star_outline,
                    ItemListFilter.archived => Icons.archive_outlined,
                    ItemListFilter.trash => Icons.delete_outline,
                  },
                  title: 'No items in ${ctrl.itemFilter.name}',
                  message: ctrl.itemFilter == ItemListFilter.active && canCreateItem
                      ? 'Add logins, API keys, SSH keys, or passports to ${selected.name}.'
                      : null,
                )
              : ListView(
                  padding: EdgeInsets.fromLTRB(
                    DernSpacing.md,
                    DernSpacing.xxs,
                    DernSpacing.md,
                    compact && !apple ? 88 : DernSpacing.lg,
                  ),
                  children: <Widget>[
                    DernSurfaceGroup(
                      children: <Widget>[
                        for (final item in list)
                          DernListRow(
                            icon: iconForItemKind(item.kind),
                            selected: masterDetail &&
                                ctrl.selectedItem?.itemId == item.itemId,
                            showChevron: !masterDetail && apple && !item.trashed,
                            title: Text(
                              item.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                            subtitle: Text(
                              <String>[
                                formatKindLabel(item.kind),
                                if (item.tags.isNotEmpty) item.tags.join(', '),
                                if (item.needsRotation) 'Rotate secret',
                              ].join(' · '),
                            ),
                            trailing: _buildItemTrailing(
                              context,
                              ctrl,
                              selected,
                              item,
                            ),
                            onTap: () => _openItem(
                              context,
                              ctrl,
                              selected.reference,
                              item.itemId,
                              masterDetail: masterDetail,
                            ),
                          ),
                      ],
                    ),
                  ],
                ),
        ),
      ],
    );
  }

  Widget? _buildItemTrailing(
    BuildContext context,
    DernController ctrl,
    VaultSummary selected,
    ItemSummary item,
  ) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;

    final icons = <Widget>[
      if (item.hasTotp)
        const Tooltip(
          message: 'Has 2FA TOTP',
          child: Icon(Icons.timer_outlined, size: 17),
        ),
      if (item.hasPasskey)
        const Tooltip(
          message: 'Has Passkey',
          child: Icon(Icons.key_outlined, size: 17),
        ),
      if (item.favorite && !item.trashed)
        Icon(Icons.star_rounded, size: 17, color: scheme.primary),
      if (item.needsRotation)
        Icon(Icons.warning_amber_rounded, size: 17, color: colors.warning),
      if (item.trashed) ...<Widget>[
        IconButton(
          tooltip: 'Restore',
          onPressed: () =>
              ctrl.restoreTrashedItem(selected.reference, item.itemId),
          icon: const Icon(Icons.restore_from_trash, size: 20),
        ),
        IconButton(
          tooltip: 'Purge permanently',
          onPressed: () async {
            final confirmed = await showDernConfirmDialog(
              context,
              title: 'Purge item permanently?',
              message: '“${item.name}” will be irreversibly removed from ${selected.name}.',
              confirmLabel: 'Purge',
              destructive: true,
            );
            if (confirmed) {
              await ctrl.purgeTrashedItem(selected.reference, item.itemId);
            }
          },
          icon: Icon(Icons.delete_forever_outlined, size: 20, color: colors.danger),
        ),
      ],
    ];

    if (icons.isEmpty) return null;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        for (var i = 0; i < icons.length; i++) ...<Widget>[
          icons[i],
          if (i < icons.length - 1 && !item.trashed) const SizedBox(width: 4),
        ],
      ],
    );
  }

  Widget _filterChip({
    required bool selected,
    required String label,
    required VoidCallback onTap,
  }) {
    return ChoiceChip(
      selected: selected,
      onSelected: (_) => onTap(),
      label: Text(label),
    );
  }

  Future<void> _openNewItem(
    BuildContext context,
    DernController ctrl,
    VaultSummary selected,
  ) async {
    await Navigator.of(context).push(
      dernPageRoute<void>(
        context,
        title: 'New item',
        (_) => ItemEditorScreen(controller: ctrl, vault: selected),
      ),
    );
  }

  Future<void> _openItem(
    BuildContext context,
    DernController ctrl,
    String vaultRef,
    String itemId, {
    required bool masterDetail,
  }) async {
    await ctrl.openItem(vaultRef, itemId);
    if (!masterDetail && context.mounted) {
      await Navigator.of(context).push(
        dernPageRoute<void>(
          context,
          title: ctrl.selectedItem?.name ?? 'Item',
          (_) => ItemDetailScreen(controller: ctrl),
        ),
      );
    }
  }

  Future<void> _showVaultActionMenu(
    BuildContext context,
    DernController ctrl,
  ) async {
    final chosen = await showDernActionSheet<_VaultMenuAction>(
      context,
      title: 'Vaults',
      actions: const <DernSheetAction<_VaultMenuAction>>[
        DernSheetAction<_VaultMenuAction>(
          label: 'Create new vault',
          value: _VaultMenuAction.create,
          icon: Icons.create_new_folder_outlined,
        ),
        DernSheetAction<_VaultMenuAction>(
          label: 'Join shared vault',
          value: _VaultMenuAction.join,
          icon: Icons.group_add_outlined,
        ),
      ],
    );
    if (chosen == null || !context.mounted) return;
    switch (chosen) {
      case _VaultMenuAction.create:
        await _showCreateVaultDialog(context, ctrl);
      case _VaultMenuAction.join:
        await _showJoinVaultDialog(context, ctrl);
    }
  }

  Future<void> _showCreateVaultDialog(
    BuildContext context,
    DernController ctrl,
  ) async {
    final nameCtrl = TextEditingController();
    var personal = false;
    try {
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
                const SizedBox(height: DernSpacing.sm),
                SwitchListTile.adaptive(
                  contentPadding: EdgeInsets.zero,
                  value: personal,
                  onChanged: (v) => setDialog(() => personal = v),
                  title: const Text('Personal only (cannot be shared)'),
                ),
              ],
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(ctx).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () async {
                  Navigator.of(ctx).pop();
                  await ctrl.createVault(
                    name: nameCtrl.text.trim(),
                    personal: personal,
                  );
                },
                child: const Text('Create'),
              ),
            ],
          ),
        ),
      );
    } finally {
      nameCtrl.dispose();
    }
  }

  Future<void> _showJoinVaultDialog(
    BuildContext context,
    DernController ctrl,
  ) async {
    final refCtrl = TextEditingController();
    final fpCtrl = TextEditingController();
    try {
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
              const SizedBox(height: DernInsets.fieldGap),
              TextField(
                controller: fpCtrl,
                decoration: const InputDecoration(
                  labelText: 'Owner root fingerprint (optional if pinned)',
                ),
              ),
            ],
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () async {
                Navigator.of(ctx).pop();
                await ctrl.bridge.joinVault(
                  reference: refCtrl.text.trim(),
                  fingerprint: fpCtrl.text.trim().isEmpty
                      ? null
                      : fpCtrl.text.trim(),
                );
                await ctrl.refreshVaults();
              },
              child: const Text('Join vault'),
            ),
          ],
        ),
      );
    } finally {
      refCtrl.dispose();
      fpCtrl.dispose();
    }
  }
}
