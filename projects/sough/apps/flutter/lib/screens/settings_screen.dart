import 'package:material_ui/material_ui.dart';

import '../bridge/sough_bridge.dart';
import '../briefings/briefing_widgets.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/article_priority.dart';
import '../widgets/formatters.dart';
import '../widgets/oauth_pending_card.dart';
import 'appearance_screen.dart';
import 'background_feed_refresh_settings.dart';
import 'opml_screen.dart';

/// Settings screen covering optional ATProto personal space sync, OPML tools,
/// playback defaults, Material You appearance, and Android Auto info.
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({
    super.key,
    required this.controller,
    required this.themeController,
  });

  final SoughController controller;
  final ThemeController themeController;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  final TextEditingController _handleCtrl = TextEditingController();

  Future<void> _confirmRecovery({required bool rebuild}) async {
    final ctrl = widget.controller;
    final account = ctrl.accountStatus;
    final did = account.did;
    if (did == null) return;
    final name = account.handle ?? did;
    final confirmed = await showSoughConfirmDialog(
      context,
      title: rebuild ? 'Rebuild from this device?' : 'Clear remote Sough records?',
      message: rebuild
          ? 'Upload the feeds, folders, saves, Up Next, playback settings and catch-up time on this device to $name. Sync resumes after verification.'
          : 'Delete all Sough records on the PDS for $name, including old activity and any saves found only there. This cannot be undone.\n\n'
            'This device keeps its library, downloads, progress and pending changes. Sync pauses here. Keep other devices offline until you rebuild.',
      confirmLabel: rebuild ? 'Rebuild and resume' : 'Delete remote records',
      destructive: !rebuild,
    );
    if (confirmed && mounted) await ctrl.recoverRemote(did, rebuild: rebuild);
  }

  @override
  void dispose() {
    _handleCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable>[widget.controller, widget.themeController]),
      builder: (context, _) {
        final ctrl = widget.controller;
        final status = ctrl.accountStatus;
        final backend = ctrl.bridge;
        final prefs = ctrl.preferences;
        final scheme = Theme.of(context).colorScheme;

        return SoughPage(
          maxWidth: SoughBreakpoints.detail,
          children: <Widget>[
            if (backend is BackgroundFeedRefreshBridge)
              BackgroundFeedRefreshSettings(bridge: backend),
            SoughSection(
              title: 'ATProto personal space',
              footer:
                  'Sough syncs your feeds, folders, saved items, Up Next, catch-up time and playback settings. Reading and playback progress stay on this device.',
              groupPadding: SoughInsets.card,
              divideChildren: false,
              children: <Widget>[
                if (ctrl.pendingSignInUrl != null)
                  OAuthPendingCard(
                    authUrl: ctrl.pendingSignInUrl!,
                    onReopenBrowser: ctrl.reopenSignInUrl,
                    onSubmitCallbackUrl: ctrl.submitOAuthCallback,
                    onCancel: ctrl.cancelSignIn,
                  )
                else if (status.signedIn) ...<Widget>[
                  Wrap(
                    spacing: SoughSpacing.xs,
                    runSpacing: SoughSpacing.xs,
                    children: <Widget>[
                      SoughBadge(
                        label: status.handle ?? status.did ?? 'Connected',
                        tone: SoughBadgeTone.success,
                        icon: Icons.cloud_done_outlined,
                      ),
                      SoughBadge(
                        label: '${status.pendingMutations} pending',
                        tone: status.pendingMutations > 0
                            ? SoughBadgeTone.warning
                            : SoughBadgeTone.neutral,
                      ),
                    ],
                  ),
                  const SizedBox(height: SoughSpacing.sm),
                  if (status.did != null)
                    Text(
                      'DID: ${status.did}',
                      style: SoughTypography.monoStyle(
                        context,
                        fontSize: 12,
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                  if (status.spaceUri != null) ...<Widget>[
                    const SizedBox(height: 4),
                    Text(
                      'Space: ${status.spaceUri}',
                      style: SoughTypography.monoStyle(
                        context,
                        fontSize: 12,
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                  ],
                  if (status.lastSyncAt != null) ...<Widget>[
                    const SizedBox(height: 4),
                    Text(
                      'Last synced: ${formatRelativeUnixSeconds(status.lastSyncAt!)}',
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                    ),
                  ],
                  if (status.syncPaused || ctrl.recovering) ...[
                    const SizedBox(height: SoughSpacing.sm),
                    Text(
                      ctrl.recovering
                          ? 'Updating remote records… Your library stays on this device.'
                          : switch (status.remoteResetState) {
                              'cleared' => 'Sync paused. Remote records cleared. Rebuild from this device when ready.',
                              'rebuilding' => 'Sync paused. Rebuild incomplete. Retry to verify the upload.',
                              _ => 'Sync paused. Clearing is incomplete. Retry to finish.',
                            },
                      style: Theme.of(context).textTheme.bodyMedium,
                    ),
                  ],
                  const SizedBox(height: SoughSpacing.md),
                  Wrap(
                    spacing: SoughSpacing.xs,
                    runSpacing: SoughSpacing.xs,
                    children: <Widget>[
                      if (!status.syncPaused)
                        FilledButton.icon(
                          onPressed: ctrl.syncing ? null : ctrl.syncNow,
                          icon: const Icon(Icons.sync, size: 18),
                          label: Text(ctrl.syncing ? 'Syncing…' : 'Sync now'),
                        )
                      else if (status.remoteResetState == 'cleared' || status.remoteResetState == 'rebuilding')
                        FilledButton.icon(
                          onPressed: ctrl.syncing ? null : () => _confirmRecovery(rebuild: true),
                          icon: const Icon(Icons.cloud_upload_outlined, size: 18),
                          label: const Text('Rebuild from this device'),
                        ),
                      OutlinedButton.icon(
                        onPressed: ctrl.syncing ? null : ctrl.signOut,
                        icon: const Icon(Icons.logout, size: 18),
                        label: const Text('Sign out'),
                      ),
                      if (status.did != null)
                        TextButton.icon(
                          onPressed: ctrl.recovering ? null : () => _confirmRecovery(rebuild: false),
                          style: TextButton.styleFrom(foregroundColor: scheme.error),
                          icon: const Icon(Icons.delete_outline, size: 18),
                          label: Text(status.remoteResetState == 'clearing'
                              ? 'Retry clearing remote records'
                              : 'Clear remote records'),
                        ),
                    ],
                  ),
                ] else ...<Widget>[
                  Row(
                    children: <Widget>[
                      const SoughBadge(
                        label: 'Local-first active',
                        tone: SoughBadgeTone.info,
                        icon: Icons.offline_pin_outlined,
                      ),
                      const SizedBox(width: SoughSpacing.xs),
                      Expanded(
                        child: Text(
                          'All feeds work locally right away.',
                          style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: SoughSpacing.sm),
                  TextField(
                    key: const Key('atproto_handle_input'),
                    controller: _handleCtrl,
                    decoration: const InputDecoration(
                      labelText: 'ATProto handle or DID (optional)',
                      hintText: 'you.bsky.social',
                      prefixIcon: Icon(Icons.alternate_email),
                    ),
                    onSubmitted: (v) {
                      if (v.trim().isNotEmpty) {
                        ctrl.signIn(v.trim());
                      }
                    },
                  ),
                  const SizedBox(height: SoughSpacing.sm),
                  Align(
                    alignment: Alignment.centerRight,
                    child: FilledButton.tonalIcon(
                      key: const Key('atproto_sign_in_button'),
                      onPressed: ctrl.syncing
                          ? null
                          : () {
                              final handle = _handleCtrl.text.trim();
                              if (handle.isNotEmpty) {
                                ctrl.signIn(handle);
                              }
                            },
                      icon: const Icon(Icons.login, size: 18),
                      label: const Text('Connect ATProto space'),
                    ),
                  ),
                ],
              ],
            ),
            const SizedBox(height: SoughInsets.sectionGap),
            SoughSection(
              title: 'Portability & appearance',
              children: <Widget>[
                ListTile(
                  key: const Key('settings_opml_tile'),
                  leading: const Icon(Icons.import_export),
                  title: const Text('OPML Import & Export'),
                  subtitle: const Text('Bring existing RSS & podcast subscriptions via OPML 1.0/2.0'),
                  trailing: const Icon(Icons.chevron_right),
                  onTap: () => Navigator.of(context).push(
                    soughPageRoute<void>(
                      context,
                      (_) => OpmlScreen(controller: ctrl),
                      title: 'OPML Import & Export',
                    ),
                  ),
                ),
                ListTile(
                  key: const Key('settings_appearance_tile'),
                  leading: const Icon(Icons.palette_outlined),
                  title: const Text('Appearance & Material You'),
                  subtitle: Text(
                    '${widget.themeController.preset.label} · ${widget.themeController.themeMode.name}',
                  ),
                  trailing: const Icon(Icons.chevron_right),
                  onTap: () => Navigator.of(context).push(
                    soughPageRoute<void>(
                      context,
                      (_) => AppearanceScreen(themeController: widget.themeController),
                      title: 'Appearance',
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: SoughInsets.sectionGap),
            if (ctrl.bridge.mode == SoughBackendMode.nativeAndroid) ...[
              const PrioritySettings(),
              const SizedBox(height: SoughInsets.sectionGap),
              briefingSettings(),
              const SizedBox(height: SoughInsets.sectionGap),
            ],
            SoughSection(
              title: 'Podcast playback defaults',
              groupPadding: SoughInsets.card,
              divideChildren: false,
              children: <Widget>[
                Text(
                  'Default playback speed',
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: SoughSpacing.xs),
                Wrap(
                  spacing: SoughSpacing.xs,
                  children: <Widget>[
                    for (final millis in const <int>[800, 1000, 1200, 1500, 1800, 2000])
                      ChoiceChip(
                        label: Text(formatSpeedLabel(millis / 1000.0)),
                        selected: prefs.defaultPlaybackSpeedMillis == millis,
                        onSelected: (_) => ctrl.updatePreferences(
                          defaultPlaybackSpeedMillis: millis,
                          skipForwardSeconds: prefs.skipForwardSeconds,
                          skipBackSeconds: prefs.skipBackSeconds,
                        ),
                      ),
                  ],
                ),
                const SizedBox(height: SoughSpacing.md),
                Text(
                  'Skip back / forward intervals',
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: SoughSpacing.xs),
                Wrap(
                  spacing: SoughSpacing.xs,
                  runSpacing: SoughSpacing.xs,
                  children: <Widget>[
                    for (final secs in const <int>[10, 15, 30])
                      ChoiceChip(
                        label: Text('Back ${secs}s'),
                        selected: prefs.skipBackSeconds == secs,
                        onSelected: (_) => ctrl.updatePreferences(
                          defaultPlaybackSpeedMillis: prefs.defaultPlaybackSpeedMillis,
                          skipForwardSeconds: prefs.skipForwardSeconds,
                          skipBackSeconds: secs,
                        ),
                      ),
                    for (final secs in const <int>[15, 30, 45, 60])
                      ChoiceChip(
                        label: Text('Fwd ${secs}s'),
                        selected: prefs.skipForwardSeconds == secs,
                        onSelected: (_) => ctrl.updatePreferences(
                          defaultPlaybackSpeedMillis: prefs.defaultPlaybackSpeedMillis,
                          skipForwardSeconds: secs,
                          skipBackSeconds: prefs.skipBackSeconds,
                        ),
                      ),
                  ],
                ),
              ],
            ),
            const SizedBox(height: SoughInsets.sectionGap),
            SoughSection(
              title: 'Android Auto',
              groupPadding: SoughInsets.card,
              divideChildren: false,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Icon(Icons.directions_car_outlined, color: scheme.primary),
                    const SizedBox(width: SoughSpacing.sm),
                    Expanded(
                      child: Text(
                        'MediaLibraryService active on Android',
                        style: Theme.of(context).textTheme.titleSmall?.copyWith(
                              fontWeight: FontWeight.w600,
                            ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: SoughSpacing.xs),
                Text(
                  'Your Up Next queue, Downloaded episodes, Latest Episodes, and Podcast shows '
                  'are automatically exposed to Android Auto with playback resumption and voice search.',
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(
                        color: scheme.onSurfaceVariant,
                      ),
                ),
              ],
            ),
            const SizedBox(height: SoughSpacing.xxl),
          ],
        );
      },
    );
  }
}
