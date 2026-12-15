import 'dart:async';

import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:material_ui/material_ui.dart';

import '../bridge/item_templates.dart';
import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../state/generator_settings.dart';
import 'import_export_screen.dart';
import 'item_detail_screen.dart';
import 'item_editor_screen.dart';

enum _VaultMenuAction { create, join }

/// Search-first Home & responsive vault browser featuring pinned favourites,
/// default system contact card sync, clean vault drill-down, 1Password import
/// shortcut, and wide 3-pane master-detail workspace.
class VaultsScreen extends StatefulWidget {
  const VaultsScreen({
    super.key,
    required this.controller,
    this.themeController,
    this.generatorSettingsController,
    this.onOpenImport,
  });

  final DernController controller;
  final ThemeController? themeController;
  final GeneratorSettingsController? generatorSettingsController;
  final VoidCallback? onOpenImport;

  @override
  State<VaultsScreen> createState() => _VaultsScreenState();
}

class _VaultsScreenState extends State<VaultsScreen> {
  final TextEditingController _searchCtrl = TextEditingController();
  bool _wideShowingHome = true;
  bool _wideAllItemsMode = false;

  bool get _showWebsiteIcons =>
      widget.themeController?.showWebsiteIcons ?? false;

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.controller,
      builder: (context, _) {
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

            final listWidth = width >= 1080 ? 360.0 : 320.0;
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
                      : (_wideShowingHome
                          ? _buildWideHomeList(
                              context,
                              ctrl,
                              selected: selected,
                              masterDetail: masterDetail,
                              apple: apple,
                            )
                          : (_wideAllItemsMode
                              ? _buildAllActiveItemsPane(
                                  context,
                                  ctrl,
                                  masterDetail: masterDetail,
                                  apple: apple,
                                )
                              : _buildVaultItemPane(
                                  context,
                                  ctrl,
                                  selected,
                                  masterDetail: masterDetail,
                                  apple: apple,
                                ))),
                ),
              ],
            );

            return Row(
              children: <Widget>[
                SizedBox(
                  width: 236,
                  child: _buildSidebar(context, ctrl, vaults, selected),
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
              if (canCreateItem && apple) ...<Widget>[
                const SizedBox(width: DernSpacing.xs),
                IconButton.filledTonal(
                  key: const Key('new_item_btn'),
                  tooltip: 'New item',
                  onPressed: () => _openNewItem(context, ctrl, selected),
                  icon: const Icon(CupertinoIcons.add, size: 19),
                ),
              ],
            ],
          ),
        ),
        Expanded(
          child: searchQuery.isNotEmpty
              ? _buildSearchResults(context, ctrl, masterDetail: false)
              : _buildCompactHomeBody(
                  context,
                  ctrl: ctrl,
                  vaults: vaults,
                  apple: apple,
                  hasBottomFab: canCreateItem && !apple,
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

  Widget _buildCompactHomeBody(
    BuildContext context, {
    required DernController ctrl,
    required List<VaultSummary> vaults,
    required bool apple,
    required bool hasBottomFab,
  }) {
    final favs = ctrl.favouriteItems;
    final allActive = ctrl.allActiveItems;

    return ListView(
      padding: EdgeInsets.fromLTRB(
        DernSpacing.md,
        DernSpacing.xs,
        DernSpacing.md,
        hasBottomFab ? 88 : DernSpacing.lg,
      ),
      children: <Widget>[
        DernSection(
          key: const Key('home_pinned_favourites_section'),
          title: 'Pinned favourites',
          children: <Widget>[
            if (favs.isEmpty)
              const DernListRow(
                showChevron: false,
                icon: Icons.star_outline_rounded,
                title: Text('No pinned favourites yet'),
                subtitle: Text('Star any item to keep it pinned at the top of Home.'),
              )
            else
              for (final item in favs)
                _buildSearchHitRow(
                  context,
                  ctrl,
                  item,
                  masterDetail: false,
                  apple: apple,
                ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        _buildContactCardSection(
          context,
          ctrl,
          masterDetail: false,
          apple: apple,
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          key: const Key('home_vaults_section'),
          title: 'Vaults',
          trailing: IconButton(
            tooltip: 'Vault actions',
            onPressed: () => _showVaultActionMenu(context, ctrl),
            icon: const Icon(Icons.more_horiz, size: 20),
          ),
          children: <Widget>[
            DernListRow(
              key: const Key('home_all_items_row'),
              icon: Icons.apps_outlined,
              title: const Text('All items'),
              subtitle: Text('${allActive.length} active item(s) across ${vaults.length} vault(s)'),
              showChevron: true,
              onTap: () => _pushVaultItemsScreen(context, ctrl, vault: null),
            ),
            if (vaults.isEmpty)
              DernListRow(
                icon: Icons.folder_off_outlined,
                title: const Text('No vaults yet'),
                subtitle: const Text('Tap to create your first vault.'),
                onTap: () => _showCreateVaultDialog(context, ctrl),
              )
            else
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
                  showChevron: true,
                  trailing: v.safeForTravel
                      ? const DernBadge(
                          label: 'Travel',
                          tone: DernBadgeTone.success,
                        )
                      : null,
                  onTap: () => _pushVaultItemsScreen(context, ctrl, vault: v),
                ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Quick actions',
          children: <Widget>[
            DernListRow(
              key: const Key('home_import_1password_tile'),
              icon: Icons.file_upload_outlined,
              title: const Text('Import from 1Password'),
              subtitle: const Text('Bring vaults, passkeys, and logins from .1pux or .csv'),
              onTap: () => _openImport(context, ctrl),
            ),
            DernListRow(
              icon: Icons.create_new_folder_outlined,
              title: const Text('Create new vault'),
              onTap: () => _showCreateVaultDialog(context, ctrl),
            ),
            DernListRow(
              icon: Icons.group_add_outlined,
              title: const Text('Join shared vault'),
              onTap: () => _showJoinVaultDialog(context, ctrl),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildContactCardSection(
    BuildContext context,
    DernController ctrl, {
    required bool masterDetail,
    required bool apple,
  }) {
    final card = ctrl.defaultContactCard;
    final link = ctrl.contactCardLink;
    final linkedSystemName = link?.systemDisplayName;

    return DernSection(
      key: const Key('home_contact_card_section'),
      title: 'My contact card',
      children: <Widget>[
        if (card == null)
          DernListRow(
            key: const Key('home_link_contact_card_btn'),
            icon: Icons.contact_page_outlined,
            title: const Text('Link system contact card'),
            subtitle: const Text(
              'Save or sync your default identity card from device contacts.',
            ),
            onTap: () => unawaited(_linkOrCreateContactCard(context, ctrl)),
          )
        else
          DernListRow(
            leading: DernItemIcon(
              kind: card.kind,
              name: card.name,
              urls: card.urls,
              showWebsiteIcons: _showWebsiteIcons,
              size: 38,
              borderRadius: DernRadius.sm + 2,
            ),
            title: Text(
              card.name,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            subtitle: Text(
              linkedSystemName != null && linkedSystemName.isNotEmpty
                  ? 'Linked to $linkedSystemName · ${card.vaultName}'
                  : 'Default contact card · ${card.vaultName}',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            showChevron: !masterDetail && apple,
            trailing: IconButton(
              key: const Key('home_sync_contact_card_btn'),
              tooltip: 'Sync from system contact',
              onPressed: () => unawaited(_linkOrCreateContactCard(context, ctrl)),
              icon: const Icon(Icons.sync_outlined, size: 19),
            ),
            onTap: () => _openItem(
              context,
              ctrl,
              card.vault,
              card.itemId,
              masterDetail: masterDetail,
            ),
          ),
      ],
    );
  }

  Widget _buildWideHomeList(
    BuildContext context,
    DernController ctrl, {
    required VaultSummary? selected,
    required bool masterDetail,
    required bool apple,
  }) {
    final favs = ctrl.favouriteItems;
    final favIds = favs.map((i) => i.itemId).toSet();
    final active = ctrl.allActiveItems;
    final otherActive =
        active.where((i) => !favIds.contains(i.itemId)).toList();
    final canCreateItem = selected != null && selected.role != 'reader';

    return ListView(
      padding: DernInsets.pageCompact,
      children: <Widget>[
        if (canCreateItem) ...<Widget>[
          Align(
            alignment: Alignment.centerRight,
            child: FilledButton.icon(
              key: const Key('new_item_btn'),
              onPressed: () => _openNewItem(context, ctrl, selected),
              icon: const Icon(Icons.add, size: 18),
              label: const Text('New item'),
            ),
          ),
          const SizedBox(height: DernSpacing.sm),
        ],
        DernSection(
          key: const Key('home_pinned_favourites_section'),
          title: 'Pinned favourites',
          children: <Widget>[
            if (favs.isEmpty)
              const DernListRow(
                showChevron: false,
                icon: Icons.star_outline_rounded,
                title: Text('No pinned favourites yet'),
                subtitle: Text('Star items to keep them pinned here.'),
              )
            else
              for (final item in favs)
                _buildSearchHitRow(
                  context,
                  ctrl,
                  item,
                  masterDetail: masterDetail,
                  apple: apple,
                ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        _buildContactCardSection(
          context,
          ctrl,
          masterDetail: masterDetail,
          apple: apple,
        ),
        if (active.isEmpty || otherActive.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: favs.isEmpty
                ? 'All items (${active.length})'
                : 'More items (${otherActive.length})',
            children: <Widget>[
              if (active.isEmpty)
                const DernListRow(
                  showChevron: false,
                  icon: Icons.lock_outline,
                  title: Text('No items yet'),
                  subtitle: Text('Create an item or import from 1Password.'),
                )
              else
                for (final item in otherActive)
                  _buildSearchHitRow(
                    context,
                    ctrl,
                    item,
                    masterDetail: masterDetail,
                    apple: apple,
                  ),
            ],
          ),
        ],
      ],
    );
  }

  Widget _buildAllActiveItemsPane(
    BuildContext context,
    DernController ctrl, {
    required bool masterDetail,
    required bool apple,
  }) {
    final items = ctrl.allActiveItems;
    if (items.isEmpty) {
      return const DernEmptyState(
        icon: Icons.lock_outline,
        title: 'No items yet',
        message: 'Create a new item or import from 1Password.',
      );
    }
    return ListView(
      padding: DernInsets.pageCompact,
      children: <Widget>[
        DernSection(
          title: 'All items (${items.length})',
          children: <Widget>[
            for (final item in items)
              _buildSearchHitRow(
                context,
                ctrl,
                item,
                masterDetail: masterDetail,
                apple: apple,
              ),
          ],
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
          ? 'Search items, URLs, tags…'
          : 'Search items, URLs, and tags…',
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

  Widget _buildSidebar(
    BuildContext context,
    DernController ctrl,
    List<VaultSummary> vaults,
    VaultSummary? selected,
  ) {
    final scheme = Theme.of(context).colorScheme;
    return ListView(
      padding: const EdgeInsets.fromLTRB(
        DernSpacing.sm,
        DernSpacing.sm,
        DernSpacing.sm,
        DernSpacing.md,
      ),
      children: <Widget>[
        DernSurfaceGroup(
          children: <Widget>[
            DernListRow(
              key: const Key('sidebar_home_row'),
              icon: Icons.home_outlined,
              title: const Text('Home'),
              subtitle: Text('${ctrl.favouriteItems.length} pinned'),
              selected: _wideShowingHome,
              showChevron: false,
              padding: const EdgeInsets.symmetric(
                horizontal: DernSpacing.sm,
                vertical: 10,
              ),
              onTap: () => setState(() {
                _wideShowingHome = true;
                _wideAllItemsMode = false;
              }),
            ),
            DernListRow(
              icon: Icons.apps_outlined,
              title: const Text('All items'),
              subtitle: Text('${ctrl.allActiveItems.length} item(s)'),
              selected: !_wideShowingHome && _wideAllItemsMode,
              showChevron: false,
              padding: const EdgeInsets.symmetric(
                horizontal: DernSpacing.sm,
                vertical: 10,
              ),
              onTap: () => setState(() {
                _wideShowingHome = false;
                _wideAllItemsMode = true;
              }),
            ),
          ],
        ),
        const SizedBox(height: DernSpacing.md),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: DernSpacing.xs),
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
        if (vaults.isEmpty)
          const DernEmptyState(
            icon: Icons.folder_off_outlined,
            title: 'No vaults yet',
          )
        else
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
                  selected: !_wideShowingHome &&
                      !_wideAllItemsMode &&
                      selected?.reference == v.reference,
                  showChevron: false,
                  padding: const EdgeInsets.symmetric(
                    horizontal: DernSpacing.sm,
                    vertical: 10,
                  ),
                  onTap: () {
                    setState(() {
                      _wideShowingHome = false;
                      _wideAllItemsMode = false;
                    });
                    unawaited(ctrl.selectVault(v));
                  },
                ),
            ],
          ),
        const SizedBox(height: DernSpacing.md),
        DernSurfaceGroup(
          children: <Widget>[
            DernListRow(
              key: const Key('home_import_1password_tile'),
              icon: Icons.file_upload_outlined,
              title: const Text('Import from 1Password'),
              subtitle: const Text('.1pux or .csv'),
              showChevron: false,
              padding: const EdgeInsets.symmetric(
                horizontal: DernSpacing.sm,
                vertical: 10,
              ),
              onTap: () => _openImport(context, ctrl),
            ),
          ],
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
      themeController: widget.themeController,
      generatorSettingsController: widget.generatorSettingsController,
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
              _buildSearchHitRow(
                context,
                ctrl,
                hit,
                masterDetail: masterDetail,
                apple: apple,
              ),
          ],
        ),
      ],
    );
  }

  Widget _buildSearchHitRow(
    BuildContext context,
    DernController ctrl,
    SearchItemSummary hit, {
    required bool masterDetail,
    required bool apple,
  }) {
    return DernListRow(
      leading: DernItemIcon(
        kind: hit.kind,
        name: hit.name,
        urls: hit.urls,
        showWebsiteIcons: _showWebsiteIcons,
        size: 38,
        borderRadius: DernRadius.sm + 2,
      ),
      title: Text(
        hit.name,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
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
    );
  }

  Widget _buildVaultItemPane(
    BuildContext context,
    DernController ctrl,
    VaultSummary? selected, {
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
                child: DernSegmentedControl<ItemListFilter>(
                  selected: ctrl.itemFilter,
                  onChanged: ctrl.setItemFilter,
                  segments: <DernSegment<ItemListFilter>>[
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.active,
                      label: 'Active (${ctrl.items.length})',
                    ),
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.favourites,
                      label: 'Favourites ($favCount)',
                    ),
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.archived,
                      label: 'Archived (${ctrl.archivedItems.length})',
                    ),
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.trash,
                      label: 'Trash (${ctrl.trashedItems.length})',
                    ),
                  ],
                ),
              ),
              if (canCreateItem) ...<Widget>[
                const SizedBox(width: DernSpacing.xs),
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
                  padding: DernInsets.pageCompact,
                  children: <Widget>[
                    DernSurfaceGroup(
                      children: <Widget>[
                        for (final item in list)
                          DernListRow(
                            leading: DernItemIcon(
                              kind: item.kind,
                              name: item.name,
                              urls: ctrl.urlsForItem(item.itemId),
                              showWebsiteIcons: _showWebsiteIcons,
                              size: 38,
                              borderRadius: DernRadius.sm + 2,
                            ),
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
                            trailing: _buildVaultItemTrailing(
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

  Future<void> _pushVaultItemsScreen(
    BuildContext context,
    DernController ctrl, {
    VaultSummary? vault,
  }) async {
    if (vault != null) {
      unawaited(ctrl.selectVault(vault));
    }
    await Navigator.of(context).push(
      dernPageRoute<void>(
        context,
        title: vault?.name ?? 'All items',
        (_) => _VaultItemsScreen(
          controller: ctrl,
          vault: vault,
          themeController: widget.themeController,
          generatorSettingsController: widget.generatorSettingsController,
        ),
      ),
    );
  }

  Future<void> _linkOrCreateContactCard(
    BuildContext context,
    DernController ctrl,
  ) async {
    final contact = await ctrl.pickSystemContact();
    if (!context.mounted) return;
    if (contact != null) {
      await ctrl.createOrSyncContactCardFromSystem(contact);
      return;
    }
    final fallbackVault = ctrl.selectedVault ??
        (ctrl.vaults.isNotEmpty ? ctrl.vaults.first : null);
    if (fallbackVault == null) {
      ctrl.setNotice('Create a vault first to store your contact card.');
      return;
    }
    await Navigator.of(context).push(
      dernPageRoute<void>(
        context,
        title: 'Create Contact Card',
        (_) => ItemEditorScreen(
          controller: ctrl,
          vault: fallbackVault,
          generatorSettingsController: widget.generatorSettingsController,
          initialKind: '#Identity',
          initialName: 'My Contact Card',
          initialTags: const <String>['contact-card'],
          initialFavorite: true,
        ),
      ),
    );
  }

  void _openImport(BuildContext context, DernController ctrl) {
    if (widget.onOpenImport != null) {
      widget.onOpenImport!();
      return;
    }
    unawaited(
      Navigator.of(context).push(
        dernPageRoute<void>(
          context,
          title: 'Import & Backup',
          (_) => Scaffold(
            appBar: AppBar(title: const Text('Import & Backup')),
            body: AnimatedBuilder(
              animation: ctrl,
              builder: (context, _) => ImportExportScreen(controller: ctrl),
            ),
          ),
        ),
      ),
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
        (_) => ItemEditorScreen(
          controller: ctrl,
          vault: selected,
          generatorSettingsController: widget.generatorSettingsController,
        ),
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
          (_) => ItemDetailScreen(
            controller: ctrl,
            themeController: widget.themeController,
            generatorSettingsController: widget.generatorSettingsController,
          ),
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
                key: const Key('join_vault_ref_field'),
                controller: refCtrl,
                keyboardType: TextInputType.url,
                textCapitalization: TextCapitalization.none,
                autocorrect: false,
                enableSuggestions: false,
                smartDashesType: SmartDashesType.disabled,
                smartQuotesType: SmartQuotesType.disabled,
                spellCheckConfiguration:
                    const SpellCheckConfiguration.disabled(),
                decoration: const InputDecoration(
                  labelText: 'Vault reference (at:space/...)',
                ),
              ),
              const SizedBox(height: DernInsets.fieldGap),
              TextField(
                key: const Key('join_vault_fp_field'),
                controller: fpCtrl,
                keyboardType: TextInputType.url,
                textCapitalization: TextCapitalization.none,
                autocorrect: false,
                enableSuggestions: false,
                smartDashesType: SmartDashesType.disabled,
                smartQuotesType: SmartQuotesType.disabled,
                spellCheckConfiguration:
                    const SpellCheckConfiguration.disabled(),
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

class _VaultItemsScreen extends StatelessWidget {
  const _VaultItemsScreen({
    required this.controller,
    required this.vault,
    this.themeController,
    this.generatorSettingsController,
  });

  final DernController controller;
  final VaultSummary? vault;
  final ThemeController? themeController;
  final GeneratorSettingsController? generatorSettingsController;

  @override
  Widget build(BuildContext context) {
    final apple = isApplePlatform(context);
    final showIcons = themeController?.showWebsiteIcons ?? false;

    return AnimatedBuilder(
      animation: controller,
      builder: (context, _) {
        final targetVault = vault;
        if (targetVault == null) {
          final allItems = controller.allActiveItems;
          return Scaffold(
            appBar: AppBar(title: const Text('All items')),
            body: allItems.isEmpty
                ? const DernEmptyState(
                    icon: Icons.lock_outline,
                    title: 'No items yet',
                  )
                : ListView(
                    padding: DernInsets.pageCompact,
                    children: <Widget>[
                      DernSurfaceGroup(
                        children: <Widget>[
                          for (final item in allItems)
                            DernListRow(
                              leading: DernItemIcon(
                                kind: item.kind,
                                name: item.name,
                                urls: item.urls,
                                showWebsiteIcons: showIcons,
                                size: 38,
                                borderRadius: DernRadius.sm + 2,
                              ),
                              title: Text(item.name),
                              subtitle: Text(
                                '${formatKindLabel(item.kind)} · '
                                '${item.vaultName.isEmpty ? item.vault : item.vaultName}',
                              ),
                              showChevron: apple,
                              onTap: () async {
                                await controller.openItem(item.vault, item.itemId);
                                if (context.mounted) {
                                  await Navigator.of(context).push(
                                    dernPageRoute<void>(
                                      context,
                                      title: controller.selectedItem?.name ?? 'Item',
                                      (_) => ItemDetailScreen(
                                        controller: controller,
                                        themeController: themeController,
                                        generatorSettingsController:
                                            generatorSettingsController,
                                      ),
                                    ),
                                  );
                                }
                              },
                            ),
                        ],
                      ),
                    ],
                  ),
          );
        }

        final list = switch (controller.itemFilter) {
          ItemListFilter.active => controller.items,
          ItemListFilter.favourites =>
            controller.items.where((i) => i.favorite).toList(),
          ItemListFilter.archived => controller.archivedItems,
          ItemListFilter.trash => controller.trashedItems,
        };
        final canCreateItem = targetVault.role != 'reader';
        final favCount = controller.items.where((i) => i.favorite).length;

        return Scaffold(
          appBar: AppBar(
            title: Text(targetVault.name),
            actions: <Widget>[
              if (canCreateItem)
                IconButton(
                  key: const Key('vault_items_new_btn'),
                  tooltip: 'New item',
                  onPressed: () async {
                    await Navigator.of(context).push(
                      dernPageRoute<void>(
                        context,
                        title: 'New item',
                        (_) => ItemEditorScreen(
                          controller: controller,
                          vault: targetVault,
                          generatorSettingsController:
                              generatorSettingsController,
                        ),
                      ),
                    );
                  },
                  icon: Icon(apple ? CupertinoIcons.add : Icons.add),
                ),
            ],
          ),
          body: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.fromLTRB(
                  DernSpacing.md,
                  DernSpacing.sm,
                  DernSpacing.md,
                  DernSpacing.xs,
                ),
                child: DernSegmentedControl<ItemListFilter>(
                  selected: controller.itemFilter,
                  onChanged: controller.setItemFilter,
                  segments: <DernSegment<ItemListFilter>>[
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.active,
                      label: 'Active (${controller.items.length})',
                    ),
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.favourites,
                      label: 'Favs ($favCount)',
                    ),
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.archived,
                      label: 'Archive (${controller.archivedItems.length})',
                    ),
                    DernSegment<ItemListFilter>(
                      value: ItemListFilter.trash,
                      label: 'Trash (${controller.trashedItems.length})',
                    ),
                  ],
                ),
              ),
              Expanded(
                child: list.isEmpty
                    ? DernEmptyState(
                        icon: Icons.lock_outline,
                        title: 'No items in ${controller.itemFilter.name}',
                      )
                    : ListView(
                        padding: DernInsets.pageCompact,
                        children: <Widget>[
                          DernSurfaceGroup(
                            children: <Widget>[
                              for (final item in list)
                                DernListRow(
                                  leading: DernItemIcon(
                                    kind: item.kind,
                                    name: item.name,
                                    urls: controller.urlsForItem(item.itemId),
                                    showWebsiteIcons: showIcons,
                                    size: 38,
                                    borderRadius: DernRadius.sm + 2,
                                  ),
                                  title: Text(item.name),
                                  subtitle: Text(
                                    <String>[
                                      formatKindLabel(item.kind),
                                      if (item.tags.isNotEmpty) item.tags.join(', '),
                                      if (item.needsRotation) 'Rotate secret',
                                    ].join(' · '),
                                  ),
                                  showChevron: apple && !item.trashed,
                                  trailing: _buildVaultItemTrailing(
                                    context,
                                    controller,
                                    targetVault,
                                    item,
                                  ),
                                  onTap: () async {
                                    await controller.openItem(
                                      targetVault.reference,
                                      item.itemId,
                                    );
                                    if (context.mounted) {
                                      await Navigator.of(context).push(
                                        dernPageRoute<void>(
                                          context,
                                          title: controller.selectedItem?.name ?? 'Item',
                                          (_) => ItemDetailScreen(
                                            controller: controller,
                                            themeController: themeController,
                                            generatorSettingsController:
                                                generatorSettingsController,
                                          ),
                                        ),
                                      );
                                    }
                                  },
                                ),
                            ],
                          ),
                        ],
                      ),
              ),
            ],
          ),
        );
      },
    );
  }
}

Widget? _buildVaultItemTrailing(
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
        onPressed: () => ctrl.restoreTrashedItem(selected.reference, item.itemId),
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
