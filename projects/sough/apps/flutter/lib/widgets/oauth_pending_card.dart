import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';

/// Card surfaced while awaiting ATProto OAuth completion in the system browser.
class OAuthPendingCard extends StatefulWidget {
  const OAuthPendingCard({
    super.key,
    required this.authUrl,
    required this.onReopenBrowser,
    required this.onSubmitCallbackUrl,
    required this.onCancel,
  });

  final String authUrl;
  final VoidCallback onReopenBrowser;
  final Future<void> Function(String callbackUrl) onSubmitCallbackUrl;
  final VoidCallback onCancel;

  @override
  State<OAuthPendingCard> createState() => _OAuthPendingCardState();
}

class _OAuthPendingCardState extends State<OAuthPendingCard> {
  final TextEditingController _callbackCtrl = TextEditingController();
  bool _showManualEntry = false;
  bool _submitting = false;

  @override
  void dispose() {
    _callbackCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final url = _callbackCtrl.text.trim();
    if (url.isEmpty) return;
    setState(() => _submitting = true);
    try {
      await widget.onSubmitCallbackUrl(url);
    } finally {
      if (mounted) {
        setState(() => _submitting = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.soughColors;
    final scheme = Theme.of(context).colorScheme;
    return Card(
      color: colors.infoContainer,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(SoughRadius.md),
        side: BorderSide(color: colors.info.withValues(alpha: 0.4)),
      ),
      child: Padding(
        padding: SoughInsets.callout,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                SizedBox(
                  width: 18,
                  height: 18,
                  child: CircularProgressIndicator(strokeWidth: 2, color: colors.info),
                ),
                const SizedBox(width: SoughSpacing.sm),
                Expanded(
                  child: Text(
                    'Waiting for ATProto browser sign-in',
                    style: Theme.of(context).textTheme.titleSmall?.copyWith(
                          color: colors.onInfoContainer,
                          fontWeight: FontWeight.w600,
                        ),
                  ),
                ),
                TextButton(
                  onPressed: widget.onCancel,
                  child: const Text('Cancel'),
                ),
              ],
            ),
            const SizedBox(height: SoughSpacing.xs),
            Text(
              'Approve access in your browser tab. If redirect does not return automatically, '
              'paste the callback URL below.',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: colors.onInfoContainer,
                  ),
            ),
            const SizedBox(height: SoughSpacing.sm),
            Wrap(
              spacing: SoughSpacing.xs,
              runSpacing: SoughSpacing.xs,
              children: <Widget>[
                FilledButton.tonalIcon(
                  onPressed: widget.onReopenBrowser,
                  icon: const Icon(Icons.open_in_browser, size: 18),
                  label: const Text('Reopen browser'),
                ),
                OutlinedButton(
                  onPressed: () => setState(() => _showManualEntry = !_showManualEntry),
                  child: Text(_showManualEntry ? 'Hide manual paste' : 'Paste callback URL'),
                ),
              ],
            ),
            if (_showManualEntry) ...<Widget>[
              const SizedBox(height: SoughSpacing.sm),
              TextField(
                controller: _callbackCtrl,
                decoration: InputDecoration(
                  labelText: 'Callback URL',
                  hintText: 'http://127.0.0.1:.../callback?state=...',
                  filled: true,
                  fillColor: scheme.surface,
                ),
                onSubmitted: (_) => unawaited(_submit()),
              ),
              const SizedBox(height: SoughSpacing.xs),
              Align(
                alignment: Alignment.centerRight,
                child: FilledButton(
                  onPressed: _submitting ? null : () => unawaited(_submit()),
                  child: const Text('Complete sign-in'),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

void unawaited(Future<void> future) {}
