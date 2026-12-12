import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';

class MarkPlayedButton extends StatefulWidget {
  const MarkPlayedButton({super.key, required this.controller, this.show});

  final SoughController controller;
  final Subscription? show;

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
      final input = await showSoughPromptDialog(
        context,
        title: 'Mark older episodes as played',
        label: 'Days since publication',
        initialValue: '30',
        confirmLabel: 'Review',
      );
      if (!mounted || input == null) return;
      days = int.tryParse(input.trim());
      if (days == null || days < 1 || days > 999999) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Enter a whole number from 1 to 999999.'),
          ),
        );
        return;
      }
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
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('No matching unplayed episodes.')),
        );
        return;
      }
      final age = days == null
          ? ''
          : ' older than $days day${days == 1 ? '' : 's'}';
      final scope = show == null
          ? 'across all shows'
          : 'in “${show.displayTitle}”';
      setState(() => _checking = false);
      final confirmed = await showSoughConfirmDialog(
        context,
        title: 'Mark as played?',
        message:
            'This marks ${ids.length} episode${ids.length == 1 ? '' : 's'}'
            '$age $scope as played, including episodes in progress. '
            'Downloads and Up Next stay in place.',
        confirmLabel: 'Mark as played',
      );
      if (confirmed && mounted) {
        await controller.markPending(ids, episodesOnly: true);
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('$e')));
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
            child: SizedBox.square(
              dimension: 24,
              child: CircularProgressIndicator(),
            ),
          )
        : PopupMenuButton<bool>(
            tooltip: 'Mark episodes as played',
            icon: const Icon(Icons.done_all),
            onSelected: _mark,
            itemBuilder: (_) => [
              PopupMenuItem(
                value: false,
                child: Text(
                  widget.show == null
                      ? 'Mark all episodes as played'
                      : 'Mark this show as played',
                ),
              ),
              const PopupMenuItem(
                value: true,
                child: Text('Mark older episodes as played…'),
              ),
            ],
          ),
  );
}
