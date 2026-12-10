import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../bridge/item_templates.dart';
import '../../bridge/models.dart';
import '../semantic_colors.dart';
import '../tokens.dart';
import 'dern_badge.dart';

/// Displays a single item field inside a grouped container with clean human
/// formatting, optional secret masking, reveal toggle, and 1-tap copy feedback.
class DernFieldRow extends StatefulWidget {
  const DernFieldRow({
    super.key,
    required this.field,
    this.labelOverride,
    required this.secret,
    required this.revealed,
    required this.onToggleReveal,
    required this.onCopy,
  });

  final ItemField field;
  final String? labelOverride;
  final bool secret;
  final bool revealed;
  final VoidCallback onToggleReveal;
  final VoidCallback onCopy;

  @override
  State<DernFieldRow> createState() => _DernFieldRowState();
}

class _DernFieldRowState extends State<DernFieldRow> {
  bool _justCopied = false;
  Timer? _copiedReset;

  @override
  void dispose() {
    _copiedReset?.cancel();
    super.dispose();
  }

  void _handleCopy() {
    widget.onCopy();
    _copiedReset?.cancel();
    setState(() => _justCopied = true);
    _copiedReset = Timer(const Duration(milliseconds: 1400), () {
      if (mounted) {
        setState(() => _justCopied = false);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    final label = widget.labelOverride ?? formatFieldLabel(widget.field.key);
    final displayValue =
        widget.secret && !widget.revealed ? '••••••••••••' : widget.field.value;

    return Padding(
      padding: DernInsets.row,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Flexible(
                      child: Text(
                        label,
                        style: Theme.of(context).textTheme.labelMedium?.copyWith(
                              color: scheme.onSurfaceVariant,
                            ),
                      ),
                    ),
                    if (widget.field.derived) ...<Widget>[
                      const SizedBox(width: DernSpacing.xs),
                      const DernBadge(label: 'Derived', tone: DernBadgeTone.info),
                    ],
                  ],
                ),
                const SizedBox(height: DernSpacing.xxs),
                SelectableText(
                  displayValue,
                  style: widget.secret
                      ? DernTypography.monoStyle(context, fontSize: 14)
                      : Theme.of(context).textTheme.bodyMedium?.copyWith(
                            color: scheme.onSurface,
                          ),
                ),
              ],
            ),
          ),
          if (widget.secret)
            IconButton(
              tooltip: widget.revealed ? 'Hide' : 'Reveal',
              onPressed: widget.onToggleReveal,
              icon: Icon(
                widget.revealed ? Icons.visibility_off_outlined : Icons.visibility_outlined,
                size: 20,
              ),
            ),
          IconButton(
            tooltip: _justCopied
                ? 'Copied'
                : (widget.secret ? 'Copy (clears in 60s)' : 'Copy'),
            onPressed: _handleCopy,
            icon: Icon(
              _justCopied ? Icons.check : Icons.copy_outlined,
              size: 20,
              color: _justCopied ? colors.success : null,
            ),
          ),
        ],
      ),
    );
  }
}
