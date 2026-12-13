import 'dart:async';

import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import 'briefing_files.dart';
import 'briefing_job.dart';
import 'genfm.dart';

Widget briefingAction(SoughController controller) => Builder(
  builder: (context) => IconButton(
    tooltip: 'Audio briefings',
    icon: const Icon(Icons.record_voice_over_outlined),
    onPressed: () => Navigator.of(context).push(
      soughPageRoute<void>(
        context,
        (_) => BriefingScreen(controller: controller),
        title: 'Audio briefings',
      ),
    ),
  ),
);

Widget briefingSettings() => const _BriefingSettings();

class _BriefingSettings extends StatefulWidget {
  const _BriefingSettings();
  @override
  State<_BriefingSettings> createState() => _BriefingSettingsState();
}

class _BriefingSettingsState extends State<_BriefingSettings> {
  bool _hasKey = false;
  bool _enabled = false;
  bool _checking = false;
  String? _checkResult;

  Future<void> _checkKey() async {
    if (_checking) return;
    setState(() => _checking = true);
    final client = http.Client();
    String result;
    try {
      final key = await BriefingFiles.readKey();
      await GenFm(client, key).checkKey();
      result = 'Studio read access works. This does not test podcast creation or credits.';
    } on BriefingError catch (error) {
      result = error.message;
    } catch (_) {
      result =
          'Could not check Studio access. Check your connection and saved key.';
    } finally {
      client.close();
    }
    if (mounted) {
      setState(() {
        _checking = false;
        _checkResult = result;
      });
    }
  }

  @override
  void initState() {
    super.initState();
    unawaited(_reloadSettings());
  }

  Future<void> _reloadSettings() async {
    try {
      final hasKey = await BriefingFiles.hasKey();
      final enabled = hasKey && await BriefingFiles.autoEnabled();
      if (mounted) {
        setState(() {
          _hasKey = hasKey;
          _enabled = enabled;
        });
      }
    } catch (_) {
      if (mounted) {
        setState(() {
          _enabled = false;
          _hasKey = false;
        });
      }
    }
  }

  Future<void> _toggle(bool enabled) async {
    if (enabled) {
      final ok = await showSoughConfirmDialog(
        context,
        title: 'Allow paid Android Auto briefings?',
        message: 'Set up while parked. Each Generate tap sends all unread article titles and cached text, including private content, to ElevenLabs for a one-host briefing. It uses paid credits. Studio retains a project even if you delete the local MP3. Zero retention is not available. Nothing runs on a schedule.',
        confirmLabel: 'Allow paid generation',
      );
      if (!ok || !mounted) return;
    }
    try {
      await BriefingFiles.setAutoEnabled(enabled);
      await _reloadSettings();
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Check your ElevenLabs key and try again.'),
          ),
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) => SoughSection(
    title: 'Audio briefings',
    children: [
      ListTile(
        leading: const Icon(Icons.key_outlined),
        title: const Text('ElevenLabs API key'),
        subtitle: Text(
          _hasKey
              ? 'Saved securely on this device'
              : 'Encrypted on this device only',
        ),
        onTap: _checking
            ? null
            : () async {
                _checkResult = null;
                await _editKey(context);
                await _reloadSettings();
              },
      ),
      if (_hasKey)
        ListTile(
          title: Text(_checking ? 'Checking Studio access…' : 'Test saved key'),
          subtitle: Text(
            _checkResult ??
                'Read-only Studio check · no articles sent or credits used',
          ),
          onTap: _checking ? null : _checkKey,
        ),
      SwitchListTile(
        title: const Text('Generate from Android Auto'),
        subtitle: const Text(
          'Up Next → Audio briefings · all unread · uses credits',
        ),
        value: _enabled,
        onChanged: _hasKey ? _toggle : null,
      ),
    ],
  );
}

Future<void> _editKey(BuildContext context) =>
    showDialog<void>(context: context, builder: (_) => const _KeyDialog());

class _KeyDialog extends StatefulWidget {
  const _KeyDialog();
  @override
  State<_KeyDialog> createState() => _KeyDialogState();
}

class _KeyDialogState extends State<_KeyDialog> {
  final _input = TextEditingController();
  bool _saving = false;
  String? _error;

  @override
  void dispose() {
    _input.dispose();
    super.dispose();
  }

  Future<void> _save(String? key) async {
    if (_saving) return;
    if (key != null && !RegExp(r'^[!-~]{1,512}$').hasMatch(key)) {
      setState(() => _error = 'Enter an API key without spaces.');
      return;
    }
    setState(() => _saving = true);
    try {
      await BriefingFiles.setKey(key);
      if (mounted) Navigator.pop(context);
    } catch (_) {
      if (mounted) {
        setState(() {
          _saving = false;
          _error = 'Cannot update the Android Keystore. Please try again.';
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('ElevenLabs API key'),
    scrollable: true,
    content: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        const Text(
          'Use a key with Studio access. Saving replaces any existing key. Generate from Articles → Audio briefings.',
        ),
        TextField(
          controller: _input,
          enabled: !_saving,
          obscureText: true,
          enableSuggestions: false,
          autocorrect: false,
          enableIMEPersonalizedLearning: false,
          autofillHints: null,
          decoration: InputDecoration(labelText: 'API key', errorText: _error),
        ),
      ],
    ),
    actions: [
      TextButton(
        onPressed: _saving ? null : () => _save(null),
        child: const Text('Remove key'),
      ),
      TextButton(
        onPressed: _saving ? null : () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: _saving ? null : () => _save(_input.text.trim()),
        child: const Text('Save key'),
      ),
    ],
  );
}

class BriefingScreen extends StatefulWidget {
  const BriefingScreen({
    super.key,
    required this.controller,
    this.clientFactory,
    this.openFiles = BriefingFiles.open,
  });
  final SoughController controller;
  final http.Client Function()? clientFactory;
  final Future<BriefingFiles> Function() openFiles;

  @override
  State<BriefingScreen> createState() => _BriefingScreenState();
}

class _BriefingScreenState extends State<BriefingScreen> {
  final _instructions = TextEditingController();
  late final _files = widget.openFiles();
  String? _folder;
  Hosts _hosts = Hosts.one;
  bool _hasKey = false;
  String? _pending;
  List<FeedItem> _episodes = const [];
  String? _progress;
  String? _error;
  bool _submitting = false;
  http.Client? _client;

  @override
  void initState() {
    super.initState();
    final selected = widget.controller.selectedFolderId;
    if (widget.controller.folders.any((f) => f.id == selected)) {
      _folder = selected;
    }
    unawaited(_reload());
  }

  @override
  void dispose() {
    _client?.close();
    _instructions.dispose();
    super.dispose();
  }

  Future<void> _reload() async {
    try {
      final files = await _files;
      final pending = await files.pending();
      final episodes = await files.episodes();
      final hasKey = await BriefingFiles.hasKey();
      if (mounted) {
        setState(() {
          _pending = pending;
          _episodes = episodes;
          _hasKey = hasKey;
        });
      }
    } catch (_) {
      if (mounted) {
        setState(
          () => _error = 'Cannot read private storage. Reopen Audio briefings.',
        );
      }
    }
  }

  Future<bool> _confirm(BriefingSource source) async {
    final clipped = source.shortened == 0
        ? ''
        : ' ${source.shortened} shortened to fit.';
    return showSoughConfirmDialog(
      context,
      title:
          'Send ${source.count} unread article${source.count == 1 ? '' : 's'}?',
      message:
          'ElevenLabs will receive cached titles, text and any instructions, including private content.$clipped '
          'This creates a project in Studio and uses paid credits. Your articles will stay unread.',
      confirmLabel: 'Send and generate',
    );
  }

  Future<void> _generate() async {
    if (_progress != null) return;
    setState(() {
      _error = null;
      _progress = 'Checking unread articles…';
    });
    var acquired = false;
    try {
      acquired = await BriefingFiles.acquire();
      if (!acquired) {
        throw const BriefingError(
          'A briefing is already in progress. Check back shortly.',
        );
      }
      final files = await _files;
      final project = await files.pending();
      if (!mounted) return;
      BriefingSource? source;
      if (project == null) {
        if (_pending != null) {
          await _reload();
          return;
        }
        source = await BriefingSource.collect(widget.controller, _folder);
        if (!mounted || !await _confirm(source) || !mounted) return;
      }
      final key = await BriefingFiles.readKey();
      if (!mounted) return;
      final client = _client = widget.clientFactory?.call() ?? http.Client();
      await runBriefingJob(
        files: files,
        api: GenFm(client, key),
        pending: project,
        source: source,
        hosts: _hosts,
        instructions: _instructions.text,
        fromCar: false,
        cancelled: () => !mounted,
        progress: (phase) {
          if (!mounted) return;
          setState(() {
            _submitting = phase == BriefingPhase.creating;
            _progress = switch (phase) {
              BriefingPhase.creating => 'Creating a Studio project…',
              BriefingPhase.generating =>
                'Generating audio. You can come back and resume.',
              BriefingPhase.downloading => 'Downloading the episode…',
            };
          });
        },
      );
    } catch (e) {
      if (mounted) {
        setState(() {
          _error = e is BriefingError ? e.message : 'Could not finish. Check Studio before trying again to avoid a second charge.';
        });
      }
    } finally {
      _client?.close();
      _client = null;
      if (acquired) await BriefingFiles.release();
      if (mounted) await _reload();
      if (mounted) {
        setState(() {
          _progress = null;
          _submitting = false;
        });
      }
    }
  }

  Future<void> _forget() async {
    final ok = await showSoughConfirmDialog(
      context,
      title: 'Forget this pending project?',
      message: 'This removes the local reference only. It cannot cancel work or charges in Studio.',
      confirmLabel: 'Forget project',
      destructive: true,
    );
    if (!ok || !mounted) return;
    try {
      if (!await BriefingFiles.acquire()) throw const BriefingError('Busy');
      try {
        final files = await _files;
        if (await files.pending() == _pending) await files.forget();
      } finally {
        await BriefingFiles.release();
      }
      if (mounted) setState(() => _error = null);
      await _reload();
    } catch (_) {
      if (mounted) {
        setState(() => _error = 'Cannot remove the pending project.');
      }
    }
  }

  Future<void> _play(FeedItem item) async {
    try {
      await widget.controller.playEpisode(item);
      if (mounted) Navigator.pop(context);
    } catch (_) {
      if (mounted) setState(() => _error = 'Could not play this briefing.');
    }
  }

  Future<void> _remove(FeedItem item) async {
    if (!await showSoughConfirmDialog(
      context,
      title: 'Delete this episode?',
      message: 'The project in ElevenLabs Studio is unaffected.',
      confirmLabel: 'Delete from device',
      destructive: true,
    )) {
      return;
    }
    try {
      await (await _files).remove(item);
      await _reload();
    } catch (_) {
      if (mounted) setState(() => _error = 'Could not delete this briefing.');
    }
  }

  @override
  Widget build(BuildContext context) {
    final busy = _progress != null;
    return PopScope(
      canPop: !_submitting,
      child: Scaffold(
        appBar: AppBar(title: const Text('Audio briefings')),
        body: SoughPage(
          children: [
            if (!_hasKey)
              OutlinedButton.icon(
                onPressed: () async {
                  await _editKey(context);
                  await _reload();
                },
                icon: const Icon(Icons.key),
                label: const Text('Add ElevenLabs API key'),
              ),
            if (_pending == null) ...[
              DropdownButtonFormField<String>(
                initialValue: _folder ?? '',
                isExpanded: true,
                decoration: const InputDecoration(labelText: 'Unread articles'),
                items: [
                  const DropdownMenuItem(value: '', child: Text('All folders')),
                  for (final folder in widget.controller.folders)
                    DropdownMenuItem(
                      value: folder.id,
                      child: Text(folder.name, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: busy
                    ? null
                    : (v) => setState(() => _folder = v == '' ? null : v),
              ),
              const SizedBox(height: SoughSpacing.md),
              SegmentedButton<Hosts>(
                segments: const [
                  ButtonSegment(value: Hosts.one, label: Text('One host')),
                  ButtonSegment(value: Hosts.two, label: Text('Two hosts')),
                ],
                selected: {_hosts},
                onSelectionChanged: busy
                    ? null
                    : (s) => setState(() => _hosts = s.single),
              ),
              const SizedBox(height: SoughSpacing.md),
              TextField(
                controller: _instructions,
                enabled: !busy,
                minLines: 2,
                maxLines: 5,
                maxLength: GenFm.maxInstructions,
                decoration: const InputDecoration(
                  labelText: 'Custom instructions (optional)',
                  hintText: 'Lead with breaking changes and skip tutorials.',
                ),
              ),
            ],
            if (_progress case final progress?) ...[
              const LinearProgressIndicator(),
              const SizedBox(height: SoughSpacing.sm),
              Text(progress),
            ] else ...[
              if (_error case final error?)
                Text(
                  error,
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              FilledButton.icon(
                onPressed: _hasKey ? _generate : null,
                icon: const Icon(Icons.podcasts),
                label: Text(
                  _pending == null
                      ? 'Review before generating'
                      : 'Resume existing project',
                ),
              ),
              if (_pending != null)
                TextButton(
                  onPressed: _forget,
                  child: const Text('Forget pending project'),
                ),
            ],
            if (_episodes.isNotEmpty) ...[
              const SizedBox(height: SoughInsets.sectionGap),
              SoughSection(
                title: 'On this device',
                children: [
                  for (final item in _episodes)
                    ListTile(
                      leading: const Icon(Icons.play_circle_outline),
                      title: Text(item.title),
                      onTap: _submitting ? null : () => _play(item),
                      trailing: IconButton(
                        tooltip: 'Delete briefing',
                        icon: const Icon(Icons.delete_outline),
                        onPressed: () => _remove(item),
                      ),
                    ),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }
}
