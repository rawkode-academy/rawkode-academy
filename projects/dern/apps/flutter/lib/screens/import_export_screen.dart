import 'dart:convert';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

import '../bridge/dern_bridge.dart';
import '../bridge/item_templates.dart';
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
  ImportSourceFormat _format = ImportSourceFormat.onePassword1Pux;
  ImportDuplicatePolicy _policy = ImportDuplicatePolicy.createConflictCopy;
  final TextEditingController _importPayloadCtrl = TextEditingController();
  final TextEditingController _importPasswordCtrl = TextEditingController();
  final TextEditingController _backupPassCtrl = TextEditingController();
  final TextEditingController _backupReauthCtrl = TextEditingController();

  PickedImportFile? _pickedFile;
  ImportPreviewInfo? _preview;
  ImportApplyResult? _applyResult;
  Uint8List? _lastBackupBytes;
  DernBackupHeaderInfo? _backupHeader;
  PlaintextExportResult? _plaintextExport;

  /// Off by default so a CSV export neutralises spreadsheet formulas.
  bool _exactCsvExport = false;

  @override
  void dispose() {
    _importPayloadCtrl.dispose();
    _importPasswordCtrl.dispose();
    _backupPassCtrl.dispose();
    _backupReauthCtrl.dispose();
    super.dispose();
  }

  Uint8List? get _activeImportBytes {
    if (_pickedFile != null) return _pickedFile!.bytes;
    if (_importPayloadCtrl.text.trim().isNotEmpty) {
      return Uint8List.fromList(utf8.encode(_importPayloadCtrl.text));
    }
    return null;
  }

  static ImportSourceFormat _detectSourceFormat(
    String filename,
    Uint8List bytes, {
    bool prefer1Password = false,
  }) {
    final lower = filename.trim().toLowerCase();
    if (lower.endsWith('.1pux')) {
      return ImportSourceFormat.onePassword1Pux;
    }
    if (lower.endsWith('.kdbx')) {
      return ImportSourceFormat.keePassKdbx;
    }
    if (lower.endsWith('.dern-backup')) {
      return ImportSourceFormat.dernBackup;
    }
    if (lower.endsWith('.env') || lower == '.env') {
      return ImportSourceFormat.dotEnv;
    }
    if (lower.endsWith('.json')) {
      return ImportSourceFormat.bitwardenJson;
    }
    if (lower.endsWith('.csv')) {
      if (prefer1Password) return ImportSourceFormat.onePasswordCsv;
      final head = utf8.decode(
        bytes.take(512).toList(),
        allowMalformed: true,
      ).toLowerCase();
      if (head.contains('otpsecret') || head.contains('vault')) {
        return ImportSourceFormat.onePasswordCsv;
      }
      if (head.contains('grouping') || head.contains('extra')) {
        return ImportSourceFormat.browserAutoCsv;
      }
      return ImportSourceFormat.applePasswordsCsv;
    }
    // ZIP magic bytes (`PK`) indicate a `.1pux` archive even if renamed.
    if (bytes.length >= 2 && bytes[0] == 0x50 && bytes[1] == 0x4B) {
      return ImportSourceFormat.onePassword1Pux;
    }
    return prefer1Password
        ? ImportSourceFormat.onePassword1Pux
        : ImportSourceFormat.applePasswordsCsv;
  }

  Future<void> _pickImportFile(
    DernController ctrl, {
    required List<String> extensions,
    bool prefer1Password = false,
  }) async {
    final picked = await ctrl.pickImportFile(extensions: extensions);
    if (picked == null || !mounted) return;
    final detected = _detectSourceFormat(
      picked.filename,
      picked.bytes,
      prefer1Password: prefer1Password,
    );
    setState(() {
      _pickedFile = picked;
      _format = detected;
      _preview = null;
      _applyResult = null;
    });

    final needsPassword = detected == ImportSourceFormat.keePassKdbx ||
        detected == ImportSourceFormat.dernBackup;
    if (!needsPassword || _importPasswordCtrl.text.isNotEmpty) {
      await _runPreview(ctrl);
    }
  }

  Future<void> _runPreview(DernController ctrl) async {
    final bytes = _activeImportBytes;
    if (bytes == null) return;
    final ImportPreviewInfo preview;
    try {
      preview = await ctrl.bridge.previewImport(
        data: bytes,
        source: _format,
        password: _importPasswordCtrl.text.isEmpty ? null : _importPasswordCtrl.text,
      );
    } on DernBridgeException catch (e) {
      ctrl.setError(e.message);
      return;
    }
    if (mounted) {
      setState(() {
        _preview = preview;
        _applyResult = null;
      });
    }
  }

  Future<void> _applyImport(DernController ctrl) async {
    final bytes = _activeImportBytes;
    if (bytes == null) return;
    final ImportApplyResult res;
    try {
      res = await ctrl.bridge.applyImport(
        data: bytes,
        source: _format,
        password: _importPasswordCtrl.text.isEmpty ? null : _importPasswordCtrl.text,
        duplicatePolicy: _policy,
      );
    } on DernBridgeException catch (e) {
      ctrl.setError(e.message);
      return;
    }
    await ctrl.refreshVaults();
    ctrl.setNotice(
      'Imported ${res.writtenItems} written, ${res.mergedItems} merged, ${res.skippedItems} skipped.',
    );
    if (mounted) {
      setState(() {
        _applyResult = res;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    // The backup's password is chosen here, so creating one needs the
    // current unlock secret: the passphrase, or a biometric prompt.
    final backupNeedsPassphrase = ctrl.unlockMethod != UnlockMethod.deviceKey;
    final scheme = Theme.of(context).colorScheme;
    final canPreviewOrImport = _activeImportBytes != null;

    return DernPage(
      maxWidth: 740,
      children: <Widget>[
        DernSection(
          key: const Key('import_1password_card'),
          title: 'Import from 1Password',
          footer:
              'Choose a 1Password .1pux archive (preserves vaults, passkeys, custom sections, and attachments) or a 1Password .csv export.',
          groupPadding: DernInsets.card,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
                children: <Widget>[
                  FilledButton.icon(
                    key: const Key('import_pick_1password_btn'),
                    onPressed: ctrl.busy
                        ? null
                        : () => _pickImportFile(
                              ctrl,
                              extensions: const <String>['1pux', 'csv'],
                              prefer1Password: true,
                            ),
                    icon: const Icon(Icons.file_upload_outlined),
                    label: const Text('Choose 1Password file (.1pux / .csv)'),
                  ),
                  OutlinedButton.icon(
                    key: const Key('import_pick_any_file_btn'),
                    onPressed: ctrl.busy
                        ? null
                        : () => _pickImportFile(
                              ctrl,
                              extensions: const <String>[
                                '1pux',
                                'csv',
                                'json',
                                'kdbx',
                                'env',
                                'dern-backup',
                              ],
                            ),
                    icon: const Icon(Icons.folder_open_outlined),
                    label: const Text('Other file format…'),
                  ),
                ],
              ),
              if (_pickedFile != null) ...<Widget>[
                const SizedBox(height: DernSpacing.sm),
                Row(
                  children: <Widget>[
                    Icon(Icons.insert_drive_file_outlined, size: 18, color: scheme.primary),
                    const SizedBox(width: DernSpacing.xs),
                    Expanded(
                      child: Text(
                        '${_pickedFile!.filename} · ${_pickedFile!.bytes.length} bytes (${_format.label})',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                              fontWeight: FontWeight.w500,
                            ),
                      ),
                    ),
                    IconButton(
                      tooltip: 'Clear selected file',
                      onPressed: () => setState(() {
                        _pickedFile = null;
                        _preview = null;
                        _applyResult = null;
                      }),
                      icon: const Icon(Icons.close, size: 18),
                    ),
                  ],
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Import options & pasted data',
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
                  () => _format = v ?? ImportSourceFormat.onePassword1Pux,
                ),
              ),
              const SizedBox(height: DernInsets.fieldGap),
              TextField(
                controller: _importPayloadCtrl,
                maxLines: 4,
                onChanged: (_) => setState(() {
                  if (_importPayloadCtrl.text.trim().isNotEmpty) {
                    _pickedFile = null;
                  }
                }),
                decoration: const InputDecoration(
                  labelText: 'Or paste CSV, JSON, or .env contents',
                  hintText: 'Title,URL,Username,Password,Notes,OTPAuth',
                ),
              ),
              if (_format == ImportSourceFormat.keePassKdbx ||
                  _format == ImportSourceFormat.dernBackup) ...<Widget>[
                const SizedBox(height: DernInsets.fieldGap),
                TextField(
                  controller: _importPasswordCtrl,
                  obscureText: true,
                  // Secrets must never reach keyboard learning or suggestions,
                  // even while they are shown.
                  keyboardType: TextInputType.visiblePassword,
                  textCapitalization: TextCapitalization.none,
                  autocorrect: false,
                  enableSuggestions: false,
                  enableIMEPersonalizedLearning: false,
                  smartDashesType: SmartDashesType.disabled,
                  smartQuotesType: SmartQuotesType.disabled,
                  spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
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
                    setState(() => _policy = v ?? ImportDuplicatePolicy.createConflictCopy),
              ),
              const SizedBox(height: DernSpacing.md),
              Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
                children: <Widget>[
                  FilledButton.tonalIcon(
                    onPressed: !canPreviewOrImport ? null : () => _runPreview(ctrl),
                    icon: const Icon(Icons.preview_outlined),
                    label: const Text('Preview dry-run'),
                  ),
                  FilledButton.icon(
                    key: const Key('import_apply_btn'),
                    onPressed: !canPreviewOrImport ? null : () => _applyImport(ctrl),
                    icon: const Icon(Icons.file_download_done),
                    label: Text(
                      _preview != null
                          ? 'Import ${_preview!.totalItems} item(s)'
                          : 'Apply import',
                    ),
                  ),
                ],
              ),
              if (_preview != null) ...<Widget>[
                const SizedBox(height: DernSpacing.md),
                DernSurfaceGroup(
                  key: const Key('import_preview_card'),
                  backgroundColor: scheme.surfaceContainerHigh,
                  padding: DernInsets.card,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      DernCallout.info(
                        title:
                            '${_preview!.sourceLabel}: ${_preview!.totalItems} item(s), '
                            '${_preview!.totalPasskeys} passkey(s), '
                            '${_preview!.totalAttachments} attachment(s), '
                            '${_preview!.conflicts.length} conflict(s)',
                        message: _preview!.securityReminder,
                      ),
                      if (_preview!.plannedVaults.isNotEmpty) ...<Widget>[
                        const SizedBox(height: DernSpacing.sm),
                        Text(
                          'Planned vaults',
                          style: Theme.of(context).textTheme.labelMedium,
                        ),
                        const SizedBox(height: DernSpacing.xxs),
                        for (final pv in _preview!.plannedVaults)
                          Padding(
                            padding: const EdgeInsets.only(bottom: 4),
                            child: Text(
                              '• ${pv.name}: ${pv.itemCount} item(s)'
                              '${pv.passkeyCount > 0 ? ', ${pv.passkeyCount} passkey(s)' : ''}'
                              '${pv.attachmentCount > 0 ? ', ${pv.attachmentCount} attachment(s)' : ''}',
                              style: Theme.of(context).textTheme.bodySmall,
                            ),
                          ),
                      ],
                      if (_preview!.typeBreakdown.isNotEmpty) ...<Widget>[
                        const SizedBox(height: DernSpacing.sm),
                        Wrap(
                          spacing: DernSpacing.xs,
                          runSpacing: DernSpacing.xxs,
                          children: <Widget>[
                            for (final tc in _preview!.typeBreakdown)
                              DernBadge(
                                label: '${formatKindLabel(tc.kind)}: ${tc.count}',
                                tone: DernBadgeTone.primary,
                              ),
                          ],
                        ),
                      ],
                      if (_preview!.conflicts.isNotEmpty) ...<Widget>[
                        const SizedBox(height: DernSpacing.sm),
                        Text(
                          'Detected conflicts (${_preview!.conflicts.length})',
                          style: Theme.of(context).textTheme.labelMedium,
                        ),
                        const SizedBox(height: DernSpacing.xxs),
                        for (final c in _preview!.conflicts.take(5))
                          Text(
                            '• ${c.importedName} matches "${c.existingName}" (${c.reason})',
                            style: Theme.of(context).textTheme.bodySmall,
                          ),
                      ],
                      if (_preview!.warnings.isNotEmpty) ...<Widget>[
                        const SizedBox(height: DernSpacing.sm),
                        for (final w in _preview!.warnings.take(5))
                          Padding(
                            padding: const EdgeInsets.only(bottom: 4),
                            child: DernCallout.warning(message: w.message),
                          ),
                      ],
                    ],
                  ),
                ),
              ],
              if (_applyResult != null) ...<Widget>[
                const SizedBox(height: DernSpacing.md),
                DernCallout.success(
                  message:
                      'Imported ${_applyResult!.writtenItems} written, '
                      '${_applyResult!.mergedItems} merged, ${_applyResult!.skippedItems} skipped'
                      '${_applyResult!.createdVaults.isNotEmpty ? ' across ${_applyResult!.createdVaults.join(', ')}' : ''}.',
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
                // Secrets must never reach keyboard learning or suggestions,
                // even while they are shown.
                keyboardType: TextInputType.visiblePassword,
                textCapitalization: TextCapitalization.none,
                autocorrect: false,
                enableSuggestions: false,
                enableIMEPersonalizedLearning: false,
                smartDashesType: SmartDashesType.disabled,
                smartQuotesType: SmartQuotesType.disabled,
                spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
                onChanged: (_) => setState(() {}),
                decoration: const InputDecoration(
                  labelText: 'Backup password (min 8 chars)',
                ),
              ),
              if (backupNeedsPassphrase) ...<Widget>[
                const SizedBox(height: DernSpacing.sm),
                TextField(
                  key: const Key('backup_reauth_field'),
                  controller: _backupReauthCtrl,
                  obscureText: true,
                  onChanged: (_) => setState(() {}),
                  decoration: const InputDecoration(
                    labelText: 'Current local passphrase',
                  ),
                ),
              ],
              const SizedBox(height: DernSpacing.sm),
              Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
                children: <Widget>[
                  FilledButton.icon(
                    onPressed: _backupPassCtrl.text.length < 8 ||
                            (backupNeedsPassphrase && _backupReauthCtrl.text.isEmpty)
                        ? null
                        : () async {
                            final reauth = backupNeedsPassphrase ? _backupReauthCtrl.text : null;
                            _backupReauthCtrl.clear();
                            try {
                              final bytes = await ctrl.bridge.exportDernBackup(
                                _backupPassCtrl.text,
                                reauthPassphrase: reauth,
                              );
                              final hdr = await ctrl.bridge.inspectDernBackup(
                                bytes,
                              );
                              setState(() {
                                _lastBackupBytes = bytes;
                                _backupHeader = hdr;
                              });
                            } on DernBridgeException catch (e) {
                              ctrl.setError(e.message);
                            }
                          },
                    icon: const Icon(Icons.archive_outlined),
                    label: const Text('Create .dern-backup'),
                  ),
                  if (_lastBackupBytes != null)
                    OutlinedButton.icon(
                      onPressed: () async {
                        final ImportApplyResult res;
                        try {
                          res = await ctrl.bridge.restoreDernBackup(
                            backupBytes: _lastBackupBytes!,
                            backupPassword: _backupPassCtrl.text,
                            duplicatePolicy: _policy,
                          );
                        } on DernBridgeException catch (e) {
                          ctrl.setError(e.message);
                          return;
                        }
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
              SwitchListTile.adaptive(
                key: const Key('export_plaintext_csv_exact_switch'),
                contentPadding: EdgeInsets.zero,
                value: _exactCsvExport,
                onChanged: (v) => setState(() => _exactCsvExport = v),
                title: const Text('Exact CSV values for another password manager'),
                subtitle: const Text(
                  'Off: cells that a spreadsheet would run as a formula start with a single quote. '
                  'On: never open the CSV in a spreadsheet.',
                ),
              ),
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
      exactCsv: format == ExportFormatKind.plaintextCsv && _exactCsvExport,
    );
    if (mounted) setState(() => _plaintextExport = res);
  }
}
