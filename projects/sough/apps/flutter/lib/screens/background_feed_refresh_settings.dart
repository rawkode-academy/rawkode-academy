import 'package:material_ui/material_ui.dart';

import '../bridge/sough_bridge.dart';
import '../design_system/design_system.dart';

/// The schedule belongs to this Android device and does not sync to the PDS.
class BackgroundFeedRefreshSettings extends StatefulWidget {
  const BackgroundFeedRefreshSettings({super.key, required this.bridge});

  final BackgroundFeedRefreshBridge bridge;

  @override
  State<BackgroundFeedRefreshSettings> createState() => _BackgroundFeedRefreshSettingsState();
}

class _BackgroundFeedRefreshSettingsState extends State<BackgroundFeedRefreshSettings> {
  static const intervals = <int, String>{
    0: 'Off',
    60: 'Every hour',
    360: 'Every 6 hours',
    1440: 'Every day',
  };

  int? _minutes;
  bool _saving = false;
  bool _loadFailed = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final value = await widget.bridge.backgroundFeedRefreshMinutes();
      if (!mounted) return;
      setState(() {
        _minutes = intervals.containsKey(value) ? value : null;
        _loadFailed = _minutes == null;
      });
    } catch (_) {
      if (mounted) setState(() => _loadFailed = true);
    }
  }

  Future<void> _save(int? value) async {
    if (value == null || value == _minutes || _saving) return;
    setState(() => _saving = true);
    try {
      await widget.bridge.setBackgroundFeedRefreshMinutes(value);
      if (mounted) setState(() => _minutes = value);
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Could not change the background refresh schedule.')),
        );
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) => SoughSection(
        title: 'Background feed refresh',
        footer: 'Android may delay refreshes if the device is offline, idle or low on battery. '
            'This refreshes feed items, not episode audio.',
        groupPadding: SoughInsets.card,
        children: <Widget>[
          if (_loadFailed)
            TextButton(onPressed: _load, child: const Text('Retry loading schedule'))
          else
            DropdownButton<int>(
              key: const Key('background_feed_refresh_schedule'),
              value: _minutes,
              hint: const Text('Loading schedule…'),
              isExpanded: true,
              items: [
                for (final option in intervals.entries)
                  DropdownMenuItem(value: option.key, child: Text(option.value)),
              ],
              onChanged: _saving || _minutes == null ? null : _save,
            ),
        ],
      );
}
