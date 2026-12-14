import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';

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
  bool _obscure = true;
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
            DernCallout.danger(message: widget.description),
            const SizedBox(height: DernSpacing.sm),
            TextField(
              key: const Key('reauth_export_confirm_field'),
              controller: _reauthCtrl,
              obscureText: _obscure,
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
              decoration: InputDecoration(
                labelText: 'Re-authenticate locally (passphrase or confirmation)',
                hintText: 'Enter passphrase to authorise export',
                suffixIcon: IconButton(
                  tooltip: _obscure ? 'Show passphrase' : 'Hide passphrase',
                  onPressed: () => setState(() => _obscure = !_obscure),
                  icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                ),
              ),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: DernSpacing.sm),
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
