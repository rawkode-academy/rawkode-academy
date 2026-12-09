import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';

/// Prompts the user for explicit risk acknowledgement and fresh local
/// re-authentication before issuing an [ExportAuthorization] token.
class ReauthExportDialog extends StatefulWidget {
  const ReauthExportDialog({
    super.key,
    required this.format,
    required this.title,
    required this.description,
  });

  final ExportFormatKind format;
  final String title;
  final String description;

  static Future<ExportAuthorization?> prompt(
    BuildContext context, {
    required ExportFormatKind format,
    required String title,
    required String description,
  }) {
    return showDialog<ExportAuthorization>(
      context: context,
      builder: (_) => ReauthExportDialog(
        format: format,
        title: title,
        description: description,
      ),
    );
  }

  @override
  State<ReauthExportDialog> createState() => _ReauthExportDialogState();
}

class _ReauthExportDialogState extends State<ReauthExportDialog> {
  bool _acknowledged = false;
  final TextEditingController _reauthCtrl = TextEditingController();

  @override
  void dispose() {
    _reauthCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final canProceed = _acknowledged && _reauthCtrl.text.trim().isNotEmpty;

    return AlertDialog(
      title: Text(widget.title),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: scheme.errorContainer,
                borderRadius: BorderRadius.circular(10),
              ),
              child: Text(
                widget.description,
                style: TextStyle(color: scheme.onErrorContainer, fontSize: 13),
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              key: const Key('reauth_export_confirm_field'),
              controller: _reauthCtrl,
              obscureText: true,
              decoration: const InputDecoration(
                labelText: 'Re-authenticate locally (passphrase or confirmation)',
                hintText: 'Enter passphrase to authorise export',
              ),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: 10),
            CheckboxListTile(
              key: const Key('reauth_export_ack_checkbox'),
              contentPadding: EdgeInsets.zero,
              value: _acknowledged,
              onChanged: (v) => setState(() => _acknowledged = v ?? false),
              title: const Text(
                'I understand this export writes unencrypted credential material and will delete it safely after use.',
                style: TextStyle(fontSize: 13),
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(null),
          child: const Text('Cancel'),
        ),
        FilledButton(
          key: const Key('reauth_export_confirm_button'),
          style: FilledButton.styleFrom(
            backgroundColor: scheme.error,
            foregroundColor: scheme.onError,
          ),
          onPressed: canProceed
              ? () {
                  final nowSecs = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
                  final auth = ExportAuthorization.issue(
                    format: widget.format,
                    acknowledgedRisk: true,
                    reauthenticatedAt: nowSecs,
                    reauthPassphrase: _reauthCtrl.text,
                  );
                  Navigator.of(context).pop(auth);
                }
              : null,
          child: const Text('Authorise export'),
        ),
      ],
    );
  }
}
