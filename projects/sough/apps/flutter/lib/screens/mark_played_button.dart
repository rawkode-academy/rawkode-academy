import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';

class MarkPlayedButton extends StatefulWidget {
  const MarkPlayedButton({
    super.key,
    required this.controller,
    this.show,
    this.ageShortcut = false,
  });

  final SoughController controller;
  final Subscription? show;
  final bool ageShortcut;

  @override
  State<MarkPlayedButton> createState() => _MarkPlayedButtonState();
}

class _MarkPlayedButtonState extends State<MarkPlayedButton> {
  bool _checking = false;

  Future<void> _mark(bool byAge) async {
    final controller = widget.controller;
    final show = widget.show;
    int? days;
    if (byAge) {
      days = await showDialog<int>(
        context: context,
        builder: (_) => _AgeDialog(show: show),
      );
      if (!mounted || days == null) return;
    }
    setState(() => _checking = true);
    try {
      final ids = await controller.pendingIds(
        scope: ItemScope.podcasts,
        feedId: show?.id,
        publishedBefore: days == null
            ? null
            : DateTime.now().millisecondsSinceEpoch ~/ 1000 - days * 86400,
      );
      if (!mounted) return;
      if (ids.isEmpty) {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('No matching unplayed episodes.')));
        return;
      }
      final age = days == null ? '' : ' older than $days day${days == 1 ? '' : 's'}';
      final scope = show == null ? 'across all shows' : 'in “${show.displayTitle}”';
      setState(() => _checking = false);
      final confirmed = await showSoughConfirmDialog(
        context,
        title: 'Mark as played?',
        message:
            'This marks ${ids.length} episode${ids.length == 1 ? '' : 's'}'
            '$age $scope as played on this device, including episodes in progress. '
            'Downloads and Up Next stay in place.',
        confirmLabel: 'Mark as played',
      );
      if (confirmed && mounted) {
        await controller.markPending(ids, episodesOnly: true);
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
      }
    } finally {
      if (mounted) setState(() => _checking = false);
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.controller,
    builder: (context, _) => _checking || widget.controller.marking
        ? const Padding(
            padding: EdgeInsets.all(12),
            child: SizedBox.square(dimension: 24, child: CircularProgressIndicator()),
          )
        : widget.ageShortcut
        ? TextButton.icon(
            onPressed: () => _mark(true),
            icon: const Icon(Icons.history, size: 18),
            label: const Text('Mark by age'),
          )
        : PopupMenuButton<bool>(
            tooltip: 'Mark episodes as played',
            icon: const Icon(Icons.done_all),
            onSelected: _mark,
            itemBuilder: (_) => [
              PopupMenuItem(
                value: false,
                child: Text(
                  widget.show == null ? 'Mark all episodes as played' : 'Mark this show as played',
                ),
              ),
              const PopupMenuItem(value: true, child: Text('Mark older episodes as played…')),
            ],
          ),
  );
}

class _AgeDialog extends StatefulWidget {
  const _AgeDialog({this.show});

  final Subscription? show;

  @override
  State<_AgeDialog> createState() => _AgeDialogState();
}

class _AgeDialogState extends State<_AgeDialog> {
  final _days = TextEditingController(text: '30');

  @override
  void dispose() {
    _days.dispose();
    super.dispose();
  }

  int? get _validDays {
    final days = int.tryParse(_days.text.trim(), radix: 10);
    return days != null && days > 0 && days <= 999999 ? days : null;
  }

  void _review() {
    final days = _validDays;
    if (days != null) Navigator.pop(context, days);
  }

  @override
  Widget build(BuildContext context) {
    final days = _validDays;
    final valid = days != null;
    return AlertDialog(
      scrollable: true,
      title: const Text('Mark older episodes as played'),
      content: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(widget.show?.displayTitle ?? 'Across all podcasts'),
          const SizedBox(height: SoughSpacing.sm),
          Wrap(
            spacing: SoughSpacing.xs,
            children: [
              for (final preset in [7, 30, 90])
                ChoiceChip(
                  label: Text('$preset days'),
                  showCheckmark: false,
                  selected: days == preset,
                  onSelected: (_) => setState(() => _days.text = '$preset'),
                ),
            ],
          ),
          const SizedBox(height: SoughSpacing.md),
          TextField(
            controller: _days,
            keyboardType: TextInputType.number,
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _review(),
            decoration: InputDecoration(
              labelText: 'Older than',
              suffixText: 'days',
              errorText: valid ? null : 'Enter 1 to 999999 days',
            ),
          ),
          const SizedBox(height: SoughSpacing.sm),
          Text(
            'Uses publication dates. Undated episodes stay unplayed.',
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          onPressed: valid ? _review : null,
          child: const Text('Review'),
        ),
      ],
    );
  }
}
