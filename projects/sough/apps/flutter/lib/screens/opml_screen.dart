import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';

/// OPML 1.0 / 2.0 import (with live dry-run preview) and OPML 2.0 export screen.
class OpmlScreen extends StatefulWidget {
  const OpmlScreen({
    super.key,
    required this.controller,
  });

  final SoughController controller;

  @override
  State<OpmlScreen> createState() => _OpmlScreenState();
}

class _OpmlScreenState extends State<OpmlScreen> {
  final TextEditingController _xmlCtrl = TextEditingController();
  String? _selectedFilename;
  OpmlPreview? _preview;
  OpmlImportResult? _importResult;
  String? _exportedXml;
  String? _localError;
  bool _refreshAfter = true;
  bool _busy = false;

  @override
  void dispose() {
    _xmlCtrl.dispose();
    super.dispose();
  }

  Future<void> _pickFile() async {
    setState(() {
      _localError = null;
      _importResult = null;
    });
    final picked = await widget.controller.bridge.pickOpmlFile();
    if (!mounted || picked == null) return;
    _selectedFilename = picked.filename;
    _xmlCtrl.text = utf8.decode(picked.bytes, allowMalformed: true);
    await _previewBytes(picked.bytes);
  }

  Future<void> _previewFromInput() async {
    final text = _xmlCtrl.text.trim();
    if (text.isEmpty) {
      setState(() {
        _preview = null;
        _localError = 'Choose an OPML file or paste OPML XML first.';
      });
      return;
    }
    await _previewBytes(utf8.encode(text));
  }

  Future<void> _previewBytes(List<int> bytes) async {
    setState(() {
      _busy = true;
      _localError = null;
      _importResult = null;
    });
    try {
      final preview = await widget.controller.previewOpml(bytes);
      if (!mounted) return;
      setState(() {
        _preview = preview;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _preview = null;
        _localError = e.toString();
      });
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  Future<void> _importNow() async {
    final text = _xmlCtrl.text.trim();
    if (text.isEmpty) {
      setState(() {
        _localError = 'Choose an OPML file or paste OPML XML first.';
      });
      return;
    }
    setState(() {
      _busy = true;
      _localError = null;
    });
    try {
      final bytes = utf8.encode(text);
      _preview ??= await widget.controller.previewOpml(bytes);
      final result = await widget.controller.importOpml(
        bytes,
        refreshAfter: _refreshAfter,
      );
      if (!mounted) return;
      setState(() {
        _importResult = result;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _localError = e.toString();
      });
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  Future<void> _exportNow() async {
    setState(() {
      _busy = true;
      _localError = null;
    });
    try {
      final xml = await widget.controller.exportOpml();
      final saved = await widget.controller.bridge.saveOpmlFile(
        'sough-subscriptions.opml',
        xml,
      );
      if (!mounted) return;
      setState(() {
        _exportedXml = xml;
      });
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            saved
                ? 'OPML export saved.'
                : 'OPML XML generated below (ready to copy).',
          ),
        ),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _localError = e.toString());
    } finally {
      if (mounted) {
        setState(() => _busy = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final preview = _preview;
    final result = _importResult;

    return Scaffold(
      appBar: AppBar(title: const Text('OPML Import & Export')),
      body: SoughPage(
        maxWidth: SoughBreakpoints.detail,
        children: <Widget>[
          if (_localError != null) ...<Widget>[
            SoughCallout.danger(message: _localError!),
            const SizedBox(height: SoughSpacing.md),
          ],
          if (result != null) ...<Widget>[
            SoughCallout.success(
              title: 'OPML import complete',
              message:
                  'Added ${result.addedFeeds} new feed(s), merged ${result.mergedFeeds} existing feed(s), '
                  'created ${result.createdFolders} folder(s).',
            ),
            const SizedBox(height: SoughSpacing.md),
          ],
          SoughSection(
            title: 'Import OPML 1.0 / 2.0',
            footer:
                'Folders, podcast hints, rss/atom xmlUrl feeds, and categories are imported locally immediately and queued for your ATProto space if signed in.',
            groupPadding: SoughInsets.card,
            divideChildren: false,
            children: <Widget>[
              Wrap(
                spacing: SoughSpacing.xs,
                runSpacing: SoughSpacing.xs,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: <Widget>[
                  FilledButton.tonalIcon(
                    onPressed: _busy ? null : _pickFile,
                    icon: const Icon(Icons.folder_open_outlined, size: 18),
                    label: Text(_selectedFilename ?? 'Choose .opml / .xml file'),
                  ),
                  OutlinedButton.icon(
                    key: const Key('opml_preview_button'),
                    onPressed: _busy ? null : _previewFromInput,
                    icon: const Icon(Icons.preview_outlined, size: 18),
                    label: const Text('Preview XML'),
                  ),
                ],
              ),
              const SizedBox(height: SoughSpacing.sm),
              TextField(
                key: const Key('opml_xml_input'),
                controller: _xmlCtrl,
                minLines: 4,
                maxLines: 8,
                decoration: const InputDecoration(
                  labelText: 'OPML XML content',
                  hintText: '<opml version="2.0"><body>...</body></opml>',
                  alignLabelWithHint: true,
                ),
              ),
              const SizedBox(height: SoughSpacing.xs),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('Refresh feeds after import'),
                subtitle: const Text('Fetch latest episodes and articles immediately'),
                value: _refreshAfter,
                onChanged: (v) => setState(() => _refreshAfter = v),
              ),
              if (preview != null) ...<Widget>[
                const SizedBox(height: SoughSpacing.xs),
                SoughCallout.info(
                  title: preview.title ?? 'OPML Preview',
                  message:
                      '${preview.totalFeeds} feed(s) found (${preview.newFeeds} new, '
                      '${preview.duplicateFeeds} existing to merge)'
                      '${preview.folders.isEmpty ? '' : ' · Folders: ${preview.folders.join(', ')}'}.'
                      '${preview.warnings.isEmpty ? '' : '\nWarnings: ${preview.warnings.join(' ')}'}',
                ),
              ],
              const SizedBox(height: SoughSpacing.sm),
              Align(
                alignment: Alignment.centerRight,
                child: FilledButton.icon(
                  key: const Key('opml_import_button'),
                  onPressed: _busy ? null : _importNow,
                  icon: const Icon(Icons.download_done_outlined, size: 18),
                  label: const Text('Import feeds'),
                ),
              ),
            ],
          ),
          const SizedBox(height: SoughInsets.sectionGap),
          SoughSection(
            title: 'Export OPML 2.0',
            groupPadding: SoughInsets.card,
            divideChildren: false,
            children: <Widget>[
              Text(
                'Export your ${widget.controller.subscriptions.length} subscription(s) and '
                '${widget.controller.folders.length} folder(s) as portable OPML 2.0 XML.',
                style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                      color: scheme.onSurfaceVariant,
                    ),
              ),
              const SizedBox(height: SoughSpacing.sm),
              Wrap(
                spacing: SoughSpacing.xs,
                runSpacing: SoughSpacing.xs,
                children: <Widget>[
                  FilledButton.tonalIcon(
                    key: const Key('opml_export_button'),
                    onPressed: _busy ? null : _exportNow,
                    icon: const Icon(Icons.upload_file_outlined, size: 18),
                    label: const Text('Export OPML 2.0'),
                  ),
                  if (_exportedXml != null)
                    OutlinedButton.icon(
                      onPressed: () async {
                        await Clipboard.setData(ClipboardData(text: _exportedXml!));
                        if (!context.mounted) return;
                        ScaffoldMessenger.of(context).showSnackBar(
                          const SnackBar(content: Text('Copied OPML XML to clipboard.')),
                        );
                      },
                      icon: const Icon(Icons.copy, size: 18),
                      label: const Text('Copy XML'),
                    ),
                ],
              ),
              if (_exportedXml != null) ...<Widget>[
                const SizedBox(height: SoughSpacing.sm),
                Container(
                  padding: SoughInsets.callout,
                  decoration: BoxDecoration(
                    color: scheme.surfaceContainerLowest,
                    borderRadius: BorderRadius.circular(SoughRadius.sm),
                    border: Border.all(color: context.soughColors.subtleBorder),
                  ),
                  child: SelectableText(
                    _exportedXml!,
                    style: SoughTypography.monoStyle(context, fontSize: 12),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: SoughSpacing.xxl),
        ],
      ),
    );
  }
}
