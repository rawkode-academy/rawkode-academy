import 'dart:async';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

import '../bridge/item_templates.dart';
import '../bridge/models.dart';
import '../security/totp.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import 'item_editor_screen.dart';

/// Displays one decrypted item with masked secret reveal, 60s clipboard copy,
/// live RFC 6238 TOTP countdown, derived fields, URL bindings, custom sections,
/// attachments, and version history diff/restore.
class ItemDetailScreen extends StatefulWidget {
  const ItemDetailScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<ItemDetailScreen> createState() => _ItemDetailScreenState();
}

class _ItemDetailScreenState extends State<ItemDetailScreen> {
  final Set<String> _revealedKeys = <String>{};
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
  void dispose() {
    _totpTicker?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.controller,
      builder: (context, _) {
        final ctrl = widget.controller;
        final item = ctrl.selectedItem;
        if (item == null) {
          return Scaffold(
            appBar: AppBar(title: const Text('Item')),
            body: const Center(child: Text('Item no longer loaded.')),
          );
        }

        final scheme = Theme.of(context).colorScheme;
        final totpSecret = item.fieldValue('totp');
        TotpCode? liveTotp;
        if (totpSecret != null && totpSecret.trim().isNotEmpty) {
          try {
            liveTotp = totpNow(totpSecret);
          } catch (_) {
            liveTotp = null;
          }
        }

        return Scaffold(
          appBar: AppBar(
            title: Text(item.name),
            actions: <Widget>[
              IconButton(
                tooltip: item.favorite ? 'Remove favourite' : 'Add favourite',
                onPressed: () => ctrl.toggleFavorite(item),
                icon: Icon(item.favorite ? Icons.star : Icons.star_border),
              ),
              IconButton(
                tooltip: item.archived ? 'Unarchive' : 'Archive',
                onPressed: () => ctrl.toggleArchived(item),
                icon: Icon(item.archived ? Icons.unarchive : Icons.archive_outlined),
              ),
              IconButton(
                tooltip: 'Version history',
                onPressed: () => _showHistorySheet(context, ctrl, item),
                icon: const Icon(Icons.history),
              ),
              IconButton(
                tooltip: 'Edit',
                onPressed: () async {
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
                    MaterialPageRoute<void>(
                      builder: (_) => ItemEditorScreen(
                        controller: ctrl,
                        vault: vault,
                        existing: item,
                      ),
                    ),
                  );
                },
                icon: const Icon(Icons.edit_outlined),
              ),
              IconButton(
                tooltip: 'Move to Trash',
                onPressed: () async {
                  await ctrl.trashItem(item);
                  if (context.mounted) Navigator.of(context).pop();
                },
                icon: const Icon(Icons.delete_outline),
              ),
            ],
          ),
          body: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 760),
              child: ListView(
                padding: const EdgeInsets.all(20),
                children: <Widget>[
                  Wrap(
                    spacing: 8,
                    runSpacing: 6,
                    children: <Widget>[
                      Chip(label: Text(item.kind)),
                      Chip(label: Text('v${item.version}')),
                      for (final tag in item.tags) Chip(label: Text('#$tag')),
                      if (item.needsRotation)
                        Chip(
                          avatar: Icon(Icons.warning_amber, size: 16, color: scheme.onErrorContainer),
                          label: const Text('Needs rotation'),
                          backgroundColor: scheme.errorContainer,
                        ),
                    ],
                  ),
                  if (liveTotp != null) ...<Widget>[
                    const SizedBox(height: 14),
                    _TotpCard(
                      key: ValueKey<int>(_tick),
                      code: liveTotp,
                      onCopy: () => ctrl.security.copyToClipboard(liveTotp!.code, sensitive: true),
                    ),
                  ],
                  const SizedBox(height: 14),
                  Card(
                    child: Padding(
                      padding: const EdgeInsets.all(14),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Text('Fields', style: Theme.of(context).textTheme.titleMedium),
                          const Divider(),
                          for (final field in item.fields)
                            _FieldRow(
                              field: field,
                              secret: field.derived
                                  ? field.key == 'url' && item.kind == '#Database'
                                  : isSecretFieldKey(item.kind, field.key),
                              revealed: _revealedKeys.contains(field.key),
                              onToggleReveal: () {
                                setState(() {
                                  if (_revealedKeys.contains(field.key)) {
                                    _revealedKeys.remove(field.key);
                                  } else {
                                    _revealedKeys.add(field.key);
                                  }
                                });
                              },
                              onCopy: () => ctrl.security.copyToClipboard(
                                field.value,
                                sensitive: isSecretFieldKey(item.kind, field.key),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                  if (item.urls.isNotEmpty) ...<Widget>[
                    const SizedBox(height: 12),
                    Card(
                      child: Padding(
                        padding: const EdgeInsets.all(14),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Text('URL bindings', style: Theme.of(context).textTheme.titleMedium),
                            const Divider(),
                            for (final u in item.urls)
                              ListTile(
                                dense: true,
                                contentPadding: EdgeInsets.zero,
                                title: Text(u.url),
                                subtitle: Text('Match mode: ${u.mode}${u.label != null ? ' · ${u.label}' : ''}'),
                              ),
                          ],
                        ),
                      ),
                    ),
                  ],
                  if (item.sections.isNotEmpty) ...<Widget>[
                    const SizedBox(height: 12),
                    for (final sec in item.sections)
                      Card(
                        child: Padding(
                          padding: const EdgeInsets.all(14),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              Text(sec.title, style: Theme.of(context).textTheme.titleMedium),
                              const Divider(),
                              for (final cf in sec.fields)
                                _FieldRow(
                                  field: ItemField(key: cf.label, value: cf.value),
                                  secret: cf.kind == 'concealed' || cf.kind == 'totp',
                                  revealed: _revealedKeys.contains('${sec.title}:${cf.label}'),
                                  onToggleReveal: () {
                                    final id = '${sec.title}:${cf.label}';
                                    setState(() {
                                      if (_revealedKeys.contains(id)) {
                                        _revealedKeys.remove(id);
                                      } else {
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
                        ),
                      ),
                  ],
                  if (item.notes != null && item.notes!.isNotEmpty) ...<Widget>[
                    const SizedBox(height: 12),
                    Card(
                      child: Padding(
                        padding: const EdgeInsets.all(14),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Text('Notes', style: Theme.of(context).textTheme.titleMedium),
                            const SizedBox(height: 8),
                            SelectableText(item.notes!),
                          ],
                        ),
                      ),
                    ),
                  ],
                  const SizedBox(height: 12),
                  Card(
                    child: Padding(
                      padding: const EdgeInsets.all(14),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Row(
                            children: <Widget>[
                              Expanded(
                                child: Text(
                                  'Encrypted attachments (${item.attachments.length})',
                                  style: Theme.of(context).textTheme.titleMedium,
                                ),
                              ),
                              TextButton.icon(
                                onPressed: () => _addSampleAttachment(ctrl, item),
                                icon: const Icon(Icons.attach_file, size: 18),
                                label: const Text('Attach note'),
                              ),
                            ],
                          ),
                          if (item.attachments.isEmpty)
                            const Text('No encrypted attachments stored on this item.')
                          else
                            for (final att in item.attachments)
                              ListTile(
                                dense: true,
                                contentPadding: EdgeInsets.zero,
                                title: Text(att.filename),
                                subtitle: Text('${att.mimeType} · ${att.sizeBytes} bytes'),
                                trailing: IconButton(
                                  onPressed: () async {
                                    await ctrl.bridge.deleteAttachment(
                                      item.vault,
                                      item.itemId,
                                      att.blobId,
                                    );
                                    await ctrl.openItem(item.vault, item.itemId);
                                  },
                                  icon: const Icon(Icons.delete_outline),
                                ),
                              ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Future<void> _addSampleAttachment(DernController ctrl, ItemDetail item) async {
    final nameCtrl = TextEditingController(text: 'recovery-notes.txt');
    final bodyCtrl = TextEditingController();
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Upload encrypted attachment'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TextField(controller: nameCtrl, decoration: const InputDecoration(labelText: 'Filename')),
            const SizedBox(height: 10),
            TextField(
              controller: bodyCtrl,
              maxLines: 3,
              decoration: const InputDecoration(labelText: 'Contents'),
            ),
          ],
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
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
      isScrollControlled: true,
      useSafeArea: true,
      builder: (ctx) => Padding(
        padding: const EdgeInsets.all(20),
        child: ListView(
          shrinkWrap: true,
          children: <Widget>[
            Text('Version history · ${item.name}', style: Theme.of(ctx).textTheme.titleLarge),
            const SizedBox(height: 12),
            if (diffs.isNotEmpty) ...<Widget>[
              Text(
                'Diff (v${versions[1].version} → v${versions[0].version})',
                style: Theme.of(ctx).textTheme.titleSmall,
              ),
              const SizedBox(height: 6),
              for (final d in diffs)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: Text('${d.key} (${d.change})'),
                  subtitle: Text(
                    d.secret
                        ? '[concealed value changed]'
                        : '${d.oldValue ?? '∅'} → ${d.newValue ?? '∅'}',
                  ),
                ),
              const Divider(height: 24),
            ],
            for (final v in versions)
              Card(
                child: ListTile(
                  title: Text('Version v${v.version} · ${v.name}'),
                  subtitle: Text('By ${v.authorDevice} (${v.fields.length} fields)'),
                  trailing: v.version != item.version
                      ? TextButton(
                          onPressed: () async {
                            Navigator.of(ctx).pop();
                            await ctrl.restoreVersion(item.vault, item.itemId, v.version);
                          },
                          child: const Text('Restore'),
                        )
                      : const Chip(label: Text('Current')),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _TotpCard extends StatelessWidget {
  const _TotpCard({
    super.key,
    required this.code,
    required this.onCopy,
  });

  final TotpCode code;
  final VoidCallback onCopy;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final progress = code.remaining / code.period;
    return Card(
      color: scheme.primaryContainer,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Row(
          children: <Widget>[
            SizedBox(
              width: 44,
              height: 44,
              child: Stack(
                alignment: Alignment.center,
                children: <Widget>[
                  CircularProgressIndicator(
                    value: progress.clamp(0.0, 1.0),
                    strokeWidth: 4,
                  ),
                  Text('${code.remaining}s', style: Theme.of(context).textTheme.labelSmall),
                ],
              ),
            ),
            const SizedBox(width: 16),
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
                  Text(
                    code.code,
                    style: monoTextStyle(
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
              onPressed: onCopy,
              icon: const Icon(Icons.copy, size: 16),
              label: const Text('Copy'),
            ),
          ],
        ),
      ),
    );
  }
}

class _FieldRow extends StatelessWidget {
  const _FieldRow({
    required this.field,
    required this.secret,
    required this.revealed,
    required this.onToggleReveal,
    required this.onCopy,
  });

  final ItemField field;
  final bool secret;
  final bool revealed;
  final VoidCallback onToggleReveal;
  final VoidCallback onCopy;

  @override
  Widget build(BuildContext context) {
    final displayValue = secret && !revealed ? '••••••••••••' : field.value;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Text(
                      field.key,
                      style: Theme.of(context).textTheme.labelMedium?.copyWith(
                            color: Theme.of(context).colorScheme.onSurfaceVariant,
                          ),
                    ),
                    if (field.derived) ...<Widget>[
                      const SizedBox(width: 6),
                      const Text(
                        '(derived)',
                        style: TextStyle(fontSize: 11, fontStyle: FontStyle.italic),
                      ),
                    ],
                  ],
                ),
                const SizedBox(height: 2),
                SelectableText(
                  displayValue,
                  style: secret
                      ? monoTextStyle(context)
                      : Theme.of(context).textTheme.bodyMedium,
                ),
              ],
            ),
          ),
          if (secret)
            IconButton(
              tooltip: revealed ? 'Hide' : 'Reveal',
              onPressed: onToggleReveal,
              icon: Icon(revealed ? Icons.visibility_off : Icons.visibility, size: 20),
            ),
          IconButton(
            tooltip: secret ? 'Copy (clears in 60s)' : 'Copy',
            onPressed: onCopy,
            icon: const Icon(Icons.copy, size: 20),
          ),
        ],
      ),
    );
  }
}
