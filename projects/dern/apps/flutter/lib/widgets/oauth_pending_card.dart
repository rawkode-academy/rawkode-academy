import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';

/// Material 3 card shown while Dern is waiting on an external browser OAuth
/// authorization redirect to `127.0.0.1`, providing re-open, cancel, and a
/// manual callback URL paste fallback.
class OAuthPendingCard extends StatefulWidget {
  const OAuthPendingCard({
    super.key,
    required this.controller,
  });

  final DernController controller;

  @override
  State<OAuthPendingCard> createState() => _OAuthPendingCardState();
}

class _OAuthPendingCardState extends State<OAuthPendingCard> {
  final TextEditingController _urlCtrl = TextEditingController();
  bool _submitting = false;

  @override
  void dispose() {
    _urlCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    setState(() => _submitting = true);
    try {
      final ok = await widget.controller.submitOAuthCallback(_urlCtrl.text);
      if (ok && mounted) {
        _urlCtrl.clear();
      }
    } finally {
      if (mounted) {
        setState(() => _submitting = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final ctrl = widget.controller;
    final callbackError = ctrl.oauthCallbackError;

    return Card(
      key: const Key('oauth_pending_card'),
      color: scheme.surfaceContainerHigh,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Row(
              children: <Widget>[
                Icon(Icons.open_in_browser, color: scheme.primary),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    'Waiting for browser sign-in',
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              'Dern opened your browser and is listening on 127.0.0.1 for the redirect back.',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
            const SizedBox(height: 12),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: <Widget>[
                OutlinedButton.icon(
                  key: const Key('oauth_reopen_btn'),
                  onPressed: _submitting ? null : () => unawaited(ctrl.reopenPendingSignIn()),
                  icon: const Icon(Icons.refresh, size: 18),
                  label: const Text('Open sign-in page again'),
                ),
                TextButton(
                  key: const Key('oauth_cancel_btn'),
                  onPressed: _submitting ? null : () => unawaited(ctrl.cancelPendingOAuth()),
                  child: const Text('Cancel'),
                ),
              ],
            ),
            const Divider(height: 22),
            Text(
              "Browser couldn't reach 127.0.0.1?",
              style: Theme.of(context).textTheme.titleSmall,
            ),
            const SizedBox(height: 4),
            Text(
              'If your browser failed to load the http://127.0.0.1:.../callback page, '
              'copy the full URL from its address bar and paste it below:',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
            const SizedBox(height: 10),
            TextField(
              key: const Key('oauth_manual_callback_field'),
              controller: _urlCtrl,
              enabled: !_submitting,
              keyboardType: TextInputType.url,
              autocorrect: false,
              style: monoTextStyle(context, fontSize: 13),
              decoration: const InputDecoration(
                labelText: 'Callback URL',
                hintText: 'http://127.0.0.1:.../callback?code=...&state=...',
              ),
              onSubmitted: (_) => unawaited(_submit()),
            ),
            if (callbackError != null) ...<Widget>[
              const SizedBox(height: 8),
              Container(
                key: const Key('oauth_callback_error'),
                padding: const EdgeInsets.all(10),
                decoration: BoxDecoration(
                  color: scheme.errorContainer,
                  borderRadius: BorderRadius.circular(10),
                ),
                child: Text(
                  callbackError,
                  style: TextStyle(color: scheme.onErrorContainer, fontSize: 13),
                ),
              ),
            ],
            const SizedBox(height: 10),
            FilledButton(
              key: const Key('oauth_manual_callback_submit'),
              onPressed: _submitting ? null : () => unawaited(_submit()),
              child: Text(_submitting ? 'Completing sign-in…' : 'Complete sign-in'),
            ),
          ],
        ),
      ),
    );
  }
}
