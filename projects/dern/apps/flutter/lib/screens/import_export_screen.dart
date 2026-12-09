import 'dart:convert';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import '../widgets/reauth_export_dialog.dart';

/// Migration importer (1Password, Bitwarden, KeePass, browser CSV, .env, CXF),
/// encrypted `.dern-backup` archive manager, and re-auth-gated plaintext export.
class ImportExportScreen extends StatefulWidget {
  const ImportExportScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<ImportExportScreen> createState() => _ImportExportScreenState();
}

class _ImportExportScreenState extends State<ImportExportScreen> {
  ImportSourceFormat _format = ImportSourceFormat.applePasswordsCsv;
  ImportDuplicatePolicy _policy = ImportDuplicatePolicy.merge;
  final TextEditingController _importPayloadCtrl = TextEditingController();
  final TextEditingController _importPasswordCtrl = TextEditingController();
  final TextEditingController _backupPassCtrl = TextEditingController();

  ImportPreviewInfo? _preview;
  ImportApplyResult? _applyResult;
  Uint8List? _lastBackupBytes;
  DernBackupHeaderInfo? _backupHeader;
  PlaintextExportResult? _plaintextExport;

  @override
  void dispose() {
    _importPayloadCtrl.dispose();
    _importPasswordCtrl.dispose();
    _backupPassCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final scheme = Theme.of(context).colorScheme;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text('Import credentials & archives', style: Theme.of(context).textTheme.titleMedium),
                const SizedBox(height: 10),
                DropdownButtonFormField<ImportSourceFormat>(
                  initialValue: _format,
                  decoration: const InputDecoration(labelText: 'Source format'),
                  items: ImportSourceFormat.values
                      .map((f) => DropdownMenuItem<ImportSourceFormat>(value: f, child: Text(f.label)))
                      .toList(),
                  onChanged: (v) => setState(() => _format = v ?? ImportSourceFormat.applePasswordsCsv),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: _importPayloadCtrl,
                  maxLines: 5,
                  decoration: const InputDecoration(
                    labelText: 'Paste CSV, JSON, .env, or .dern-backup contents',
                    hintText: 'Title,URL,Username,Password,Notes,OTPAuth',
                  ),
                ),
                if (_format == ImportSourceFormat.keePassKdbx ||
                    _format == ImportSourceFormat.dernBackup) ...<Widget>[
                  const SizedBox(height: 10),
                  TextField(
                    controller: _importPasswordCtrl,
                    obscureText: true,
                    decoration: const InputDecoration(labelText: 'Archive / database password'),
                  ),
                ],
                const SizedBox(height: 10),
                DropdownButtonFormField<ImportDuplicatePolicy>(
                  initialValue: _policy,
                  decoration: const InputDecoration(labelText: 'Duplicate policy'),
                  items: ImportDuplicatePolicy.values
                      .map((p) => DropdownMenuItem<ImportDuplicatePolicy>(value: p, child: Text(p.label)))
                      .toList(),
                  onChanged: (v) => setState(() => _policy = v ?? ImportDuplicatePolicy.merge),
                ),
                const SizedBox(height: 12),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: <Widget>[
                    FilledButton.tonalIcon(
                      onPressed: _importPayloadCtrl.text.trim().isEmpty
                          ? null
                          : () async {
                              final bytes = Uint8List.fromList(utf8.encode(_importPayloadCtrl.text));
                              final p = await ctrl.bridge.previewImport(
                                data: bytes,
                                source: _format,
                                password: _importPasswordCtrl.text.isEmpty
                                    ? null
                                    : _importPasswordCtrl.text,
                              );
                              setState(() {
                                _preview = p;
                                _applyResult = null;
                              });
                            },
                      icon: const Icon(Icons.preview),
                      label: const Text('Preview dry-run'),
                    ),
                    FilledButton.icon(
                      onPressed: _importPayloadCtrl.text.trim().isEmpty
                          ? null
                          : () async {
                              final bytes = Uint8List.fromList(utf8.encode(_importPayloadCtrl.text));
                              final res = await ctrl.bridge.applyImport(
                                data: bytes,
                                source: _format,
                                password: _importPasswordCtrl.text.isEmpty
                                    ? null
                                    : _importPasswordCtrl.text,
                                duplicatePolicy: _policy,
                              );
                              await ctrl.refreshVaults();
                              setState(() => _applyResult = res);
                            },
                      icon: const Icon(Icons.file_download_done),
                      label: const Text('Apply import'),
                    ),
                  ],
                ),
                if (_preview != null) ...<Widget>[
                  const Divider(height: 22),
                  Text(
                    'Preview: ${_preview!.totalItems} item(s), ${_preview!.conflicts.length} conflict(s)',
                    style: const TextStyle(fontWeight: FontWeight.w600),
                  ),
                  Text(_preview!.securityReminder, style: Theme.of(context).textTheme.bodySmall),
                ],
                if (_applyResult != null) ...<Widget>[
                  const Divider(height: 22),
                  Text(
                    'Imported ${_applyResult!.writtenItems} written, '
                    '${_applyResult!.mergedItems} merged, ${_applyResult!.skippedItems} skipped.',
                    style: TextStyle(color: scheme.primary, fontWeight: FontWeight.w600),
                  ),
                ],
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text('Encrypted .dern-backup', style: Theme.of(context).textTheme.titleMedium),
                const SizedBox(height: 6),
                Text(
                  'Password-encrypted backup sealed with Argon2id + XChaCha20-Poly1305.',
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: _backupPassCtrl,
                  obscureText: true,
                  decoration: const InputDecoration(labelText: 'Backup password (min 8 chars)'),
                ),
                const SizedBox(height: 10),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: <Widget>[
                    FilledButton.icon(
                      onPressed: _backupPassCtrl.text.length < 8
                          ? null
                          : () async {
                              final bytes = await ctrl.bridge.exportDernBackup(_backupPassCtrl.text);
                              final hdr = await ctrl.bridge.inspectDernBackup(bytes);
                              setState(() {
                                _lastBackupBytes = bytes;
                                _backupHeader = hdr;
                              });
                            },
                      icon: const Icon(Icons.archive),
                      label: const Text('Create .dern-backup'),
                    ),
                    if (_lastBackupBytes != null)
                      OutlinedButton.icon(
                        onPressed: () async {
                          final res = await ctrl.bridge.restoreDernBackup(
                            backupBytes: _lastBackupBytes!,
                            backupPassword: _backupPassCtrl.text,
                            duplicatePolicy: _policy,
                          );
                          await ctrl.refreshVaults();
                          ctrl.setNotice(
                            'Restored .dern-backup (${res.writtenItems} written, ${res.mergedItems} merged).',
                          );
                        },
                        icon: const Icon(Icons.restore),
                        label: const Text('Verify & restore backup'),
                      ),
                  ],
                ),
                if (_backupHeader != null && _lastBackupBytes != null) ...<Widget>[
                  const SizedBox(height: 10),
                  Text(
                    'Archive ready: ${_lastBackupBytes!.length} bytes · ${_backupHeader!.kdf} / ${_backupHeader!.cipher}',
                    style: monoTextStyle(context, fontSize: 12),
                  ),
                ],
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  'Plaintext export (Re-authentication required)',
                  style: Theme.of(context).textTheme.titleMedium,
                ),
                const SizedBox(height: 6),
                Text(
                  'Unencrypted CSV or JSON exports require fresh local re-authentication and '
                  'explicit risk acknowledgement.',
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
                const SizedBox(height: 12),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: <Widget>[
                    OutlinedButton.icon(
                      key: const Key('export_plaintext_csv_btn'),
                      onPressed: () => _exportPlaintext(context, ctrl, ExportFormatKind.plaintextCsv),
                      icon: const Icon(Icons.table_chart_outlined),
                      label: const Text('Export CSV'),
                    ),
                    OutlinedButton.icon(
                      key: const Key('export_plaintext_json_btn'),
                      onPressed: () => _exportPlaintext(context, ctrl, ExportFormatKind.plaintextJson),
                      icon: const Icon(Icons.data_object),
                      label: const Text('Export JSON'),
                    ),
                  ],
                ),
                if (_plaintextExport != null) ...<Widget>[
                  const SizedBox(height: 12),
                  Container(
                    padding: const EdgeInsets.all(10),
                    decoration: BoxDecoration(
                      color: scheme.errorContainer,
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Text(
                      _plaintextExport!.securityWarning,
                      style: TextStyle(color: scheme.onErrorContainer, fontSize: 12),
                    ),
                  ),
                  const SizedBox(height: 8),
                  SelectableText(
                    _plaintextExport!.contents,
                    style: monoTextStyle(context, fontSize: 12),
                  ),
                ],
              ],
            ),
          ),
        ),
      ],
    );
  }

  Future<void> _exportPlaintext(
    BuildContext context,
    DernController ctrl,
    ExportFormatKind format,
  ) async {
    final auth = await ReauthExportDialog.prompt(
      context,
      format: format,
      title: 'Authorise unencrypted ${format == ExportFormatKind.plaintextCsv ? 'CSV' : 'JSON'} export',
      description:
          'WARNING: Exporting vaults as plaintext exposes passwords, notes, and TOTP seeds without encryption.',
    );
    if (auth == null || !context.mounted) return;
    final res = await ctrl.bridge.exportPlaintextAuthorized(format: format, auth: auth);
    if (mounted) setState(() => _plaintextExport = res);
  }
}
