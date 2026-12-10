import 'dart:convert';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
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

    return DernPage(
      maxWidth: 740,
      children: <Widget>[
        DernSection(
          title: 'Import credentials & archives',
          groupPadding: DernInsets.card,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              DropdownButtonFormField<ImportSourceFormat>(
                initialValue: _format,
                isExpanded: true,
                decoration: const InputDecoration(labelText: 'Source format'),
                items: ImportSourceFormat.values
                    .map(
                      (f) => DropdownMenuItem<ImportSourceFormat>(
                        value: f,
                        child: Text(
                          f.label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    )
                    .toList(),
                onChanged: (v) => setState(
                  () => _format = v ?? ImportSourceFormat.applePasswordsCsv,
                ),
              ),
              const SizedBox(height: DernInsets.fieldGap),
              TextField(
                controller: _importPayloadCtrl,
                maxLines: 5,
                onChanged: (_) => setState(() {}),
                decoration: const InputDecoration(
                  labelText: 'Paste CSV, JSON, .env, or .dern-backup contents',
                  hintText: 'Title,URL,Username,Password,Notes,OTPAuth',
                ),
              ),
              if (_format == ImportSourceFormat.keePassKdbx ||
                  _format == ImportSourceFormat.dernBackup) ...<Widget>[
                const SizedBox(height: DernInsets.fieldGap),
                TextField(
                  controller: _importPasswordCtrl,
                  obscureText: true,
                  decoration: const InputDecoration(
                    labelText: 'Archive / database password',
                  ),
                ),
              ],
              const SizedBox(height: DernInsets.fieldGap),
              DropdownButtonFormField<ImportDuplicatePolicy>(
                initialValue: _policy,
                isExpanded: true,
                decoration: const InputDecoration(labelText: 'Duplicate policy'),
                items: ImportDuplicatePolicy.values
                    .map(
                      (p) => DropdownMenuItem<ImportDuplicatePolicy>(
                        value: p,
                        child: Text(
                          p.label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    )
                    .toList(),
                onChanged: (v) =>
                    setState(() => _policy = v ?? ImportDuplicatePolicy.merge),
              ),
              const SizedBox(height: DernSpacing.md),
              Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
                children: <Widget>[
                  FilledButton.tonalIcon(
                    onPressed: _importPayloadCtrl.text.trim().isEmpty
                        ? null
                        : () async {
                            final bytes = Uint8List.fromList(
                              utf8.encode(_importPayloadCtrl.text),
                            );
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
                    icon: const Icon(Icons.preview_outlined),
                    label: const Text('Preview dry-run'),
                  ),
                  FilledButton.icon(
                    onPressed: _importPayloadCtrl.text.trim().isEmpty
                        ? null
                        : () async {
                            final bytes = Uint8List.fromList(
                              utf8.encode(_importPayloadCtrl.text),
                            );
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
                const SizedBox(height: DernSpacing.md),
                DernCallout.info(
                  title:
                      'Preview: ${_preview!.totalItems} item(s), ${_preview!.conflicts.length} conflict(s)',
                  message: _preview!.securityReminder,
                ),
              ],
              if (_applyResult != null) ...<Widget>[
                const SizedBox(height: DernSpacing.md),
                DernCallout.success(
                  message:
                      'Imported ${_applyResult!.writtenItems} written, '
                      '${_applyResult!.mergedItems} merged, ${_applyResult!.skippedItems} skipped.',
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Encrypted .dern-backup',
          footer:
              'Password-encrypted backup sealed locally with Argon2id + XChaCha20-Poly1305.',
          groupPadding: DernInsets.card,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              TextField(
                controller: _backupPassCtrl,
                obscureText: true,
                onChanged: (_) => setState(() {}),
                decoration: const InputDecoration(
                  labelText: 'Backup password (min 8 chars)',
                ),
              ),
              const SizedBox(height: DernSpacing.sm),
              Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
                children: <Widget>[
                  FilledButton.icon(
                    onPressed: _backupPassCtrl.text.length < 8
                        ? null
                        : () async {
                            final bytes = await ctrl.bridge.exportDernBackup(
                              _backupPassCtrl.text,
                            );
                            final hdr = await ctrl.bridge.inspectDernBackup(
                              bytes,
                            );
                            setState(() {
                              _lastBackupBytes = bytes;
                              _backupHeader = hdr;
                            });
                          },
                    icon: const Icon(Icons.archive_outlined),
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
                const SizedBox(height: DernSpacing.sm),
                Text(
                  'Archive ready: ${_lastBackupBytes!.length} bytes · ${_backupHeader!.kdf} / ${_backupHeader!.cipher}',
                  style: DernTypography.monoStyle(context, fontSize: 12),
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Plaintext export (Re-authentication required)',
          footer:
              'Unencrypted CSV or JSON exports require fresh local re-authentication and explicit risk acknowledgement.',
          groupPadding: DernInsets.card,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
                children: <Widget>[
                  OutlinedButton.icon(
                    key: const Key('export_plaintext_csv_btn'),
                    onPressed: () => _exportPlaintext(
                      context,
                      ctrl,
                      ExportFormatKind.plaintextCsv,
                    ),
                    icon: const Icon(Icons.table_chart_outlined),
                    label: const Text('Export CSV'),
                  ),
                  OutlinedButton.icon(
                    key: const Key('export_plaintext_json_btn'),
                    onPressed: () => _exportPlaintext(
                      context,
                      ctrl,
                      ExportFormatKind.plaintextJson,
                    ),
                    icon: const Icon(Icons.data_object),
                    label: const Text('Export JSON'),
                  ),
                ],
              ),
              if (_plaintextExport != null) ...<Widget>[
                const SizedBox(height: DernSpacing.md),
                DernCallout.danger(
                  message: _plaintextExport!.securityWarning,
                ),
                const SizedBox(height: DernSpacing.sm),
                SelectableText(
                  _plaintextExport!.contents,
                  style: DernTypography.monoStyle(context, fontSize: 12),
                ),
              ],
            ],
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
      title:
          'Authorise unencrypted ${format == ExportFormatKind.plaintextCsv ? 'CSV' : 'JSON'} export',
      description:
          'WARNING: Exporting vaults as plaintext exposes passwords, notes, and TOTP seeds without encryption.',
    );
    if (auth == null || !context.mounted) return;
    final res = await ctrl.bridge.exportPlaintextAuthorized(
      format: format,
      auth: auth,
    );
    if (mounted) setState(() => _plaintextExport = res);
  }
}
