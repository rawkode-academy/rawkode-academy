import 'dart:async';
import 'dart:typed_data';

import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:material_ui/material_ui.dart';

import '../bridge/item_templates.dart';
import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../security/totp.dart';
import '../state/dern_controller.dart';
import '../state/generator_settings.dart';
import 'item_editor_screen.dart';

/// Shared icon mapping for CUE item kinds across vaults, detail, and editor views.
IconData iconForItemKind(String kind) => switch (kind) {
      '#Login' => Icons.login_rounded,
      '#Passkey' => Icons.fingerprint,
      '#Database' => Icons.storage_outlined,
      '#SshKey' => Icons.terminal,
      '#CreditCard' => Icons.credit_card_outlined,
      '#Passport' || '#DrivingLicence' => Icons.badge_outlined,
      '#Identity' => Icons.person_outline,
      '#BankAccount' => Icons.account_balance_outlined,
      '#CryptoWallet' => Icons.account_balance_wallet_outlined,
      '#WirelessRouter' => Icons.wifi,
      '#ApiKey' || '#Env' => Icons.code,
      '#SoftwareLicense' => Icons.verified_outlined,
      '#Server' => Icons.dns_outlined,
      '#MedicalRecord' => Icons.medical_services_outlined,
      '#Membership' => Icons.card_membership_outlined,
      '#Document' => Icons.description_outlined,
      '#Note' => Icons.notes_outlined,
      _ => Icons.lock_outline,
    };

enum _ItemMoreAction { history, toggleArchive, attach, trash }

/// The URLs an item's header may look up a website icon for. Only the item's
/// URL bindings are websites, as in the vault lists; fields such as `host` and
/// `adminUrl` name infrastructure and never go to a favicon lookup.
List<String> itemIconUrls(ItemDetail item) => <String>[
      for (final u in item.urls)
        if (u.url.trim().isNotEmpty) u.url.trim(),
    ];

/// Displays one decrypted item inside a pushed route with masked secret reveal,
/// 60s clipboard copy, live RFC 6238 TOTP countdown, CUE tiered progressive
/// disclosure, URL bindings, custom sections, attachments, and version history.
class ItemDetailScreen extends StatelessWidget {
  const ItemDetailScreen({
    super.key,
    required this.controller,
    this.themeController,
    this.generatorSettingsController,
  });

  final DernController controller;
  final ThemeController? themeController;
  final GeneratorSettingsController? generatorSettingsController;

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: controller,
      builder: (context, _) {
        final item = controller.selectedItem;
        if (item == null) {
          return Scaffold(
            appBar: AppBar(title: const Text('Item')),
            body: const DernEmptyState(
              icon: Icons.lock_outline,
              title: 'Item no longer loaded',
              message: 'Select another item from your vault to view its details.',
            ),
          );
        }

        final apple = isApplePlatform(context);
        return Scaffold(
          appBar: AppBar(
            title: Text(item.name, overflow: TextOverflow.ellipsis),
            actions: <Widget>[
              IconButton(
                tooltip: item.favorite ? 'Remove favourite' : 'Add favourite',
                onPressed: () => controller.toggleFavorite(item),
                icon: Icon(
                  item.favorite
                      ? (apple ? CupertinoIcons.star_fill : Icons.star_rounded)
                      : (apple ? CupertinoIcons.star : Icons.star_outline_rounded),
                ),
              ),
              IconButton(
                tooltip: 'Edit item',
                onPressed: () => _openEditor(
                  context,
                  controller,
                  item,
                  generatorSettingsController: generatorSettingsController,
                ),
                icon: Icon(apple ? CupertinoIcons.pencil : Icons.edit_outlined),
              ),
              IconButton(
                tooltip: 'More actions',
                onPressed: () => _handleMoreActions(
                  context,
                  controller,
                  item,
                  onDeleted: () {
                    if (context.mounted) {
                      Navigator.of(context).pop();
                    }
                  },
                ),
                icon: Icon(
                  apple ? CupertinoIcons.ellipsis_circle : Icons.more_vert,
                ),
              ),
            ],
          ),
          body: ItemDetailContent(
            controller: controller,
            item: item,
            themeController: themeController,
            generatorSettingsController: generatorSettingsController,
            embedded: false,
            onDeleted: () {
              if (context.mounted) {
                Navigator.of(context).pop();
              }
            },
          ),
        );
      },
    );
  }
}

/// Reusable item detail content body used both in [ItemDetailScreen] and in
/// the wide master-detail pane of `VaultsScreen`.
class ItemDetailContent extends StatefulWidget {
  const ItemDetailContent({
    super.key,
    required this.controller,
    required this.item,
    this.themeController,
    this.generatorSettingsController,
    this.embedded = false,
    this.onDeleted,
  });

  final DernController controller;
  final ItemDetail item;
  final ThemeController? themeController;
  final GeneratorSettingsController? generatorSettingsController;
  final bool embedded;
  final VoidCallback? onDeleted;

  @override
  State<ItemDetailContent> createState() => _ItemDetailContentState();
}

class _ItemDetailContentState extends State<ItemDetailContent> {
  final Set<String> _revealedKeys = <String>{};
  bool _secondaryExpanded = false;
  bool _tertiaryExpanded = false;
  Timer? _totpTicker;
  int _tick = 0;

  @override
  void initState() {
    super.initState();
    _totpTicker = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted) setState(() => _tick++);
    });
  }

  @override
  void didUpdateWidget(covariant ItemDetailContent oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.item.itemId != widget.item.itemId ||
        oldWidget.item.vault != widget.item.vault) {
      _revealedKeys.clear();
      _secondaryExpanded = false;
      _tertiaryExpanded = false;
    }
  }

  @override
  void dispose() {
    _totpTicker?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final item = widget.item;
    final scheme = Theme.of(context).colorScheme;
    final apple = isApplePlatform(context);

    final typeInfo = resolveItemType(item.kind, ctrl.itemTypes);
    final primaryFields = <ItemField>[];
    final secondaryFields = <ItemField>[];
    final tertiaryFields = <ItemField>[];

    for (final field in item.fields) {
      switch (fieldTierFor(typeInfo, field.key, derived: field.derived)) {
        case FieldTier.primary:
          primaryFields.add(field);
        case FieldTier.secondary:
          secondaryFields.add(field);
        case FieldTier.tertiary:
          tertiaryFields.add(field);
      }
    }

    final totpSecret = item.fieldValue('totp');
    TotpCode? liveTotp;
    if (totpSecret != null && totpSecret.trim().isNotEmpty) {
      try {
        liveTotp = totpNow(totpSecret);
      } catch (_) {
        liveTotp = null;
      }
    }

    final hasBothHiddenTiers =
        secondaryFields.isNotEmpty && tertiaryFields.isNotEmpty;
    final allExtraShown = _secondaryExpanded && _tertiaryExpanded;

    return DernPage(
      maxWidth: DernBreakpoints.detail,
      children: <Widget>[
        _buildHeader(context, ctrl, item, scheme, apple),
        if (item.needsRotation) ...<Widget>[
          const SizedBox(height: DernInsets.groupGap),
          const DernCallout.warning(
            title: 'Rotation recommended',
            message: 'Audit flagged this item for secret rotation.',
          ),
        ],
        if (liveTotp != null) ...<Widget>[
          const SizedBox(height: DernInsets.groupGap),
          _TotpCard(
            key: ValueKey<String>(item.itemId),
            code: liveTotp,
            onCopy: () => ctrl.security.copyToClipboard(
              liveTotp!.code,
              sensitive: true,
            ),
          ),
        ],
        if (item.kind == '#Identity') ...<Widget>[
          const SizedBox(height: DernInsets.groupGap),
          _buildIdentityContactSection(context, ctrl, item),
        ],
        if (primaryFields.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'Details',
            trailing: hasBothHiddenTiers
                ? TextButton(
                    onPressed: () {
                      final next = !allExtraShown;
                      setState(() {
                        _secondaryExpanded = next;
                        _tertiaryExpanded = next;
                      });
                    },
                    child: Text(allExtraShown ? 'Show less' : 'Show all'),
                  )
                : null,
            children: <Widget>[
              for (final field in primaryFields)
                _buildFieldRow(ctrl, item, typeInfo, field),
            ],
          ),
        ],
        if (secondaryFields.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.groupGap),
          DernExpandableGroup(
            headerKey: const Key('item_detail_expand_secondary'),
            title: 'More details',
            count: secondaryFields.length,
            initiallyExpanded: _secondaryExpanded,
            onExpansionChanged: (expanded) => setState(() {
              _secondaryExpanded = expanded;
              if (!expanded) {
                _tertiaryExpanded = false;
              }
            }),
            children: <Widget>[
              for (final field in secondaryFields)
                _buildFieldRow(ctrl, item, typeInfo, field),
            ],
          ),
        ],
        if (tertiaryFields.isNotEmpty &&
            (_secondaryExpanded || secondaryFields.isEmpty)) ...<Widget>[
          const SizedBox(height: DernInsets.groupGap),
          DernExpandableGroup(
            headerKey: const Key('item_detail_expand_tertiary'),
            title: 'Additional details',
            count: tertiaryFields.length,
            initiallyExpanded: _tertiaryExpanded,
            onExpansionChanged: (expanded) =>
                setState(() => _tertiaryExpanded = expanded),
            children: <Widget>[
              for (final field in tertiaryFields)
                _buildFieldRow(ctrl, item, typeInfo, field),
            ],
          ),
        ],
        if (item.urls.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'URL bindings',
            children: <Widget>[
              for (final u in item.urls)
                DernListRow(
                  icon: Icons.link_rounded,
                  title: Text(u.url),
                  subtitle: Text(
                    'Match mode: ${u.mode}${u.label != null ? ' · ${u.label}' : ''}',
                  ),
                  showChevron: false,
                  trailing: IconButton(
                    tooltip: 'Copy URL',
                    onPressed: () =>
                        ctrl.security.copyToClipboard(u.url, sensitive: false),
                    icon: const Icon(Icons.copy_outlined, size: 19),
                  ),
                ),
            ],
          ),
        ],
        if (item.sections.isNotEmpty) ...<Widget>[
          for (final sec in item.sections) ...<Widget>[
            const SizedBox(height: DernInsets.sectionGap),
            DernSection(
              title: sec.title,
              children: <Widget>[
                for (final cf in sec.fields)
                  DernFieldRow(
                    field: ItemField(key: cf.label, value: cf.value),
                    labelOverride: cf.label,
                    secret: cf.kind == 'concealed' || cf.kind == 'totp',
                    revealed: _revealedKeys.contains('${sec.title}:${cf.label}'),
                    onToggleReveal: () {
                      final id = '${sec.title}:${cf.label}';
                      setState(() {
                        if (!_revealedKeys.remove(id)) {
                          _revealedKeys.add(id);
                        }
                      });
                    },
                    onCopy: () => ctrl.security.copyToClipboard(
                      cf.value,
                      sensitive: cf.kind == 'concealed' || cf.kind == 'totp',
                    ),
                  ),
              ],
            ),
          ],
        ],
        if (item.notes != null && item.notes!.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'Notes',
            groupPadding: DernInsets.card,
            child: SelectableText(
              item.notes!,
              style: Theme.of(context).textTheme.bodyMedium,
            ),
          ),
        ],
        if (item.attachments.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'Encrypted attachments (${item.attachments.length})',
            trailing: TextButton.icon(
              onPressed: () => _showAddAttachmentDialog(context, ctrl, item),
              icon: const Icon(Icons.attach_file, size: 18),
              label: const Text('Add'),
            ),
            children: <Widget>[
              for (final att in item.attachments)
                DernListRow(
                  icon: Icons.attach_file_outlined,
                  title: Text(att.filename),
                  subtitle: Text('${att.mimeType} · ${att.sizeBytes} bytes'),
                  showChevron: false,
                  trailing: IconButton(
                    tooltip: 'Delete attachment',
                    onPressed: () async {
                      await ctrl.bridge.deleteAttachment(
                        item.vault,
                        item.itemId,
                        att.blobId,
                      );
                      await ctrl.openItem(item.vault, item.itemId);
                    },
                    icon: const Icon(Icons.delete_outline, size: 20),
                  ),
                ),
            ],
          ),
        ],
      ],
    );
  }

  Widget _buildIdentityContactSection(
    BuildContext context,
    DernController ctrl,
    ItemDetail item,
  ) {
    final link = ctrl.contactCardLink;
    final isDefault = ctrl.defaultContactCard?.itemId == item.itemId ||
        link?.itemId == item.itemId ||
        item.tags.contains('contact-card');
    final linkedSystemName = link?.itemId == item.itemId
        ? link?.systemDisplayName
        : null;

    return DernSection(
      key: const Key('item_detail_contact_card_section'),
      title: 'System contact card',
      footer: isDefault
          ? (linkedSystemName != null && linkedSystemName.isNotEmpty
              ? 'Linked to system contact: $linkedSystemName'
              : 'Pinned as your default contact card on Home.')
          : 'Pin this identity as your default contact card or sync fields from a system contact.',
      groupPadding: DernInsets.card,
      child: Wrap(
        spacing: DernSpacing.xs,
        runSpacing: DernSpacing.xs,
        children: <Widget>[
          FilledButton.tonalIcon(
            key: const Key('item_detail_set_contact_card_btn'),
            onPressed: isDefault ? null : () => unawaited(ctrl.setDefaultContactCard(item)),
            icon: Icon(
              isDefault ? Icons.check_circle_outline : Icons.contact_page_outlined,
              size: 18,
            ),
            label: Text(
              isDefault ? 'Default contact card' : 'Set as default contact card',
            ),
          ),
          OutlinedButton.icon(
            key: const Key('item_detail_sync_contact_btn'),
            onPressed: () async {
              final contact = await ctrl.pickSystemContact();
              if (contact == null) {
                ctrl.setNotice(
                  'No contact selected (or system contact picker unavailable on this platform).',
                );
                return;
              }
              final updated = await ctrl.createOrSyncContactCardFromSystem(
                contact,
                targetVault: item.vault,
              );
              if (updated != null && context.mounted) {
                await ctrl.openItem(updated.vault, updated.itemId);
              }
            },
            icon: const Icon(Icons.sync_outlined, size: 18),
            label: const Text('Sync from system contact'),
          ),
        ],
      ),
    );
  }

  Widget _buildHeader(
    BuildContext context,
    DernController ctrl,
    ItemDetail item,
    ColorScheme scheme,
    bool apple,
  ) {
    final iconUrls = itemIconUrls(item);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          crossAxisAlignment: CrossAxisAlignment.center,
          children: <Widget>[
            DernItemIcon(
              kind: item.kind,
              name: item.name,
              urls: iconUrls,
              showWebsiteIcons: widget.themeController?.showWebsiteIcons ?? false,
              size: 44,
              borderRadius: DernRadius.md,
            ),
            const SizedBox(width: DernSpacing.sm),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    item.name,
                    style: Theme.of(context).textTheme.titleLarge?.copyWith(
                          fontWeight: FontWeight.w600,
                        ),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    '${formatKindLabel(item.kind)} · v${item.version}',
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                ],
              ),
            ),
            if (widget.embedded) ...<Widget>[
              IconButton(
                tooltip: item.favorite ? 'Remove favourite' : 'Add favourite',
                onPressed: () => ctrl.toggleFavorite(item),
                icon: Icon(
                  item.favorite
                      ? (apple ? CupertinoIcons.star_fill : Icons.star_rounded)
                      : (apple ? CupertinoIcons.star : Icons.star_outline_rounded),
                ),
              ),
              IconButton(
                tooltip: 'Edit item',
                onPressed: () => _openEditor(
                  context,
                  ctrl,
                  item,
                  generatorSettingsController: widget.generatorSettingsController,
                ),
                icon: Icon(apple ? CupertinoIcons.pencil : Icons.edit_outlined),
              ),
              IconButton(
                tooltip: 'More actions',
                onPressed: () => _handleMoreActions(
                  context,
                  ctrl,
                  item,
                  onDeleted: widget.onDeleted,
                ),
                icon: Icon(
                  apple ? CupertinoIcons.ellipsis_circle : Icons.more_vert,
                ),
              ),
            ],
          ],
        ),
        if (item.tags.isNotEmpty || item.archived) ...<Widget>[
          const SizedBox(height: DernSpacing.sm),
          Wrap(
            spacing: DernSpacing.xs,
            runSpacing: DernSpacing.xxs,
            children: <Widget>[
              if (item.archived)
                const DernBadge(
                  label: 'Archived',
                  tone: DernBadgeTone.neutral,
                  icon: Icons.archive_outlined,
                ),
              for (final tag in item.tags)
                DernBadge(label: '#$tag', tone: DernBadgeTone.primary),
            ],
          ),
        ],
      ],
    );
  }

  Widget _buildFieldRow(
    DernController ctrl,
    ItemDetail item,
    ItemTypeInfo? typeInfo,
    ItemField field,
  ) {
    final isSecret = field.derived
        ? field.key == 'url' && item.kind == '#Database'
        : isSecretFieldKey(item.kind, field.key, typeInfo);
    return DernFieldRow(
      field: field,
      secret: isSecret,
      revealed: _revealedKeys.contains(field.key),
      onToggleReveal: () {
        setState(() {
          if (!_revealedKeys.remove(field.key)) {
            _revealedKeys.add(field.key);
          }
        });
      },
      onCopy: () => ctrl.security.copyToClipboard(
        field.value,
        sensitive: isSecret,
      ),
    );
  }
}

Future<void> _openEditor(
  BuildContext context,
  DernController ctrl,
  ItemDetail item, {
  GeneratorSettingsController? generatorSettingsController,
}) async {
  final vault = ctrl.vaults.firstWhere(
    (v) => v.reference == item.vault,
    orElse: () => VaultSummary(
      reference: item.vault,
      name: item.vault,
      owner: '',
      itemCount: 1,
      role: 'owner',
    ),
  );
  await Navigator.of(context).push(
    dernPageRoute<void>(
      context,
      title: 'Edit ${item.name}',
      (_) => ItemEditorScreen(
        controller: ctrl,
        vault: vault,
        existing: item,
        generatorSettingsController: generatorSettingsController,
      ),
    ),
  );
}

Future<void> _handleMoreActions(
  BuildContext context,
  DernController ctrl,
  ItemDetail item, {
  VoidCallback? onDeleted,
}) async {
  final chosen = await showDernActionSheet<_ItemMoreAction>(
    context,
    title: item.name,
    actions: <DernSheetAction<_ItemMoreAction>>[
      const DernSheetAction<_ItemMoreAction>(
        label: 'Version history',
        value: _ItemMoreAction.history,
        icon: Icons.history,
      ),
      DernSheetAction<_ItemMoreAction>(
        label: item.archived ? 'Unarchive item' : 'Archive item',
        value: _ItemMoreAction.toggleArchive,
        icon: item.archived ? Icons.unarchive_outlined : Icons.archive_outlined,
      ),
      const DernSheetAction<_ItemMoreAction>(
        label: 'Add encrypted attachment',
        value: _ItemMoreAction.attach,
        icon: Icons.attach_file_outlined,
      ),
      const DernSheetAction<_ItemMoreAction>(
        label: 'Move to Trash',
        value: _ItemMoreAction.trash,
        icon: Icons.delete_outline,
        destructive: true,
      ),
    ],
  );
  if (chosen == null || !context.mounted) return;

  switch (chosen) {
    case _ItemMoreAction.history:
      await _showHistorySheet(context, ctrl, item);
    case _ItemMoreAction.toggleArchive:
      await ctrl.toggleArchived(item);
    case _ItemMoreAction.attach:
      await _showAddAttachmentDialog(context, ctrl, item);
    case _ItemMoreAction.trash:
      final confirmed = await showDernConfirmDialog(
        context,
        title: 'Move to Trash?',
        message: '“${item.name}” will be moved to Trash and excluded from Active items.',
        confirmLabel: 'Move to Trash',
        destructive: true,
      );
      if (confirmed) {
        await ctrl.trashItem(item);
        onDeleted?.call();
      }
  }
}

Future<void> _showAddAttachmentDialog(
  BuildContext context,
  DernController ctrl,
  ItemDetail item,
) async {
  final nameCtrl = TextEditingController(text: 'recovery-notes.txt');
  final bodyCtrl = TextEditingController();
  try {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Upload encrypted attachment'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TextField(
              controller: nameCtrl,
              decoration: const InputDecoration(labelText: 'Filename'),
            ),
            const SizedBox(height: DernInsets.fieldGap),
            TextField(
              controller: bodyCtrl,
              maxLines: 3,
              decoration: const InputDecoration(labelText: 'Contents'),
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
              final bytes = Uint8List.fromList(bodyCtrl.text.codeUnits);
              await ctrl.bridge.uploadAttachment(
                item.vault,
                item.itemId,
                nameCtrl.text.trim(),
                'text/plain',
                bytes,
              );
              await ctrl.openItem(item.vault, item.itemId);
            },
            child: const Text('Encrypt & upload'),
          ),
        ],
      ),
    );
  } finally {
    nameCtrl.dispose();
    bodyCtrl.dispose();
  }
}

Future<void> _showHistorySheet(
  BuildContext context,
  DernController ctrl,
  ItemDetail item,
) async {
  final versions = await ctrl.bridge.itemHistory(item.vault, item.itemId);
  final diffs = versions.length >= 2
      ? await ctrl.bridge.itemVersionDiff(
          item.vault,
          item.itemId,
          versions[1].version,
          versions[0].version,
        )
      : const <ItemVersionDiffEntry>[];

  if (!context.mounted) return;
  await showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (ctx) => Padding(
      padding: DernInsets.sheet,
      child: ListView(
        shrinkWrap: true,
        children: <Widget>[
          Text(
            'Version history · ${item.name}',
            style: Theme.of(ctx).textTheme.titleLarge?.copyWith(
                  fontWeight: FontWeight.w600,
                ),
          ),
          const SizedBox(height: DernSpacing.md),
          if (diffs.isNotEmpty) ...<Widget>[
            DernSection(
              title: 'Changes (v${versions[1].version} → v${versions[0].version})',
              children: <Widget>[
                for (final d in diffs)
                  DernListRow(
                    showChevron: false,
                    title: Text(formatFieldLabel(d.key)),
                    subtitle: Text(
                      d.secret
                          ? '[concealed value changed]'
                          : '${d.oldValue ?? '∅'} → ${d.newValue ?? '∅'}',
                    ),
                    trailing: DernBadge(
                      label: d.change,
                      tone: switch (d.change) {
                        'added' => DernBadgeTone.success,
                        'removed' => DernBadgeTone.danger,
                        _ => DernBadgeTone.warning,
                      },
                    ),
                  ),
              ],
            ),
            const SizedBox(height: DernInsets.sectionGap),
          ],
          DernSection(
            title: 'Snapshots',
            children: <Widget>[
              for (final v in versions)
                DernListRow(
                  showChevron: false,
                  title: Text('Version v${v.version} · ${v.name}'),
                  subtitle: Text(
                    'By ${v.authorDevice} (${v.fields.length} fields)',
                  ),
                  trailing: v.version != item.version
                      ? TextButton(
                          onPressed: () async {
                            Navigator.of(ctx).pop();
                            await ctrl.restoreVersion(
                              item.vault,
                              item.itemId,
                              v.version,
                            );
                          },
                          child: const Text('Restore'),
                        )
                      : const DernBadge(
                          label: 'Current',
                          tone: DernBadgeTone.primary,
                        ),
                ),
            ],
          ),
        ],
      ),
    ),
  );
}

class _TotpCard extends StatefulWidget {
  const _TotpCard({
    super.key,
    required this.code,
    required this.onCopy,
  });

  final TotpCode code;
  final VoidCallback onCopy;

  @override
  State<_TotpCard> createState() => _TotpCardState();
}

class _TotpCardState extends State<_TotpCard> {
  bool _justCopied = false;
  Timer? _copiedReset;

  @override
  void dispose() {
    _copiedReset?.cancel();
    super.dispose();
  }

  void _copy() {
    widget.onCopy();
    _copiedReset?.cancel();
    setState(() => _justCopied = true);
    _copiedReset = Timer(const Duration(milliseconds: 1400), () {
      if (mounted) {
        setState(() => _justCopied = false);
      }
    });
  }

  String _formatCode(String raw) {
    if (raw.length == 6) {
      return '${raw.substring(0, 3)} ${raw.substring(3)}';
    }
    return raw;
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    final progress = (widget.code.remaining / widget.code.period).clamp(0.0, 1.0);
    final expiring = widget.code.remaining <= 5;

    return DernSurfaceGroup(
      backgroundColor: scheme.primaryContainer,
      borderColor: scheme.primary.withValues(alpha: 0.22),
      padding: DernInsets.card,
      child: Row(
        children: <Widget>[
          SizedBox(
            width: 44,
            height: 44,
            child: Stack(
              alignment: Alignment.center,
              children: <Widget>[
                CircularProgressIndicator(
                  value: progress,
                  strokeWidth: 3.5,
                  color: expiring ? colors.warning : scheme.primary,
                  backgroundColor:
                      scheme.onPrimaryContainer.withValues(alpha: 0.14),
                ),
                Text(
                  '${widget.code.remaining}s',
                  style: Theme.of(context).textTheme.labelSmall?.copyWith(
                        fontWeight: FontWeight.w600,
                        color: scheme.onPrimaryContainer,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                ),
              ],
            ),
          ),
          const SizedBox(width: DernSpacing.md),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  'One-Time Code (TOTP)',
                  style: Theme.of(context).textTheme.labelMedium?.copyWith(
                        color: scheme.onPrimaryContainer,
                      ),
                ),
                const SizedBox(height: 2),
                Text(
                  _formatCode(widget.code.code),
                  style: DernTypography.monoStyle(
                    context,
                    fontSize: 26,
                    weight: FontWeight.w700,
                    color: scheme.onPrimaryContainer,
                  ),
                ),
              ],
            ),
          ),
          FilledButton.tonalIcon(
            onPressed: _copy,
            icon: Icon(_justCopied ? Icons.check : Icons.copy, size: 16),
            label: Text(_justCopied ? 'Copied' : 'Copy'),
          ),
        ],
      ),
    );
  }
}
