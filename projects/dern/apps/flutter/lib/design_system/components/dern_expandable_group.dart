import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import '../tokens.dart';
import 'dern_badge.dart';
import 'dern_section.dart';

/// Progressive disclosure container for secondary/tertiary CUE fields and
/// optional configuration panels.
class DernExpandableGroup extends StatefulWidget {
  const DernExpandableGroup({
    super.key,
    required this.title,
    this.subtitle,
    this.count,
    this.initiallyExpanded = false,
    this.onExpansionChanged,
    this.headerKey,
    this.child,
    this.children,
    this.divideChildren = true,
    this.contentPadding,
  }) : assert(child != null || children != null);

  final String title;
  final String? subtitle;
  final int? count;
  final bool initiallyExpanded;
  final ValueChanged<bool>? onExpansionChanged;
  final Key? headerKey;
  final Widget? child;
  final List<Widget>? children;
  final bool divideChildren;
  final EdgeInsetsGeometry? contentPadding;

  @override
  State<DernExpandableGroup> createState() => _DernExpandableGroupState();
}

class _DernExpandableGroupState extends State<DernExpandableGroup> {
  late bool _expanded;

  @override
  void initState() {
    super.initState();
    _expanded = widget.initiallyExpanded;
  }

  @override
  void didUpdateWidget(covariant DernExpandableGroup oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initiallyExpanded != widget.initiallyExpanded) {
      _expanded = widget.initiallyExpanded;
    }
  }

  void _toggle() {
    setState(() => _expanded = !_expanded);
    widget.onExpansionChanged?.call(_expanded);
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;

    final Widget innerContent;
    if (widget.child != null) {
      innerContent = widget.contentPadding != null
          ? Padding(padding: widget.contentPadding!, child: widget.child)
          : widget.child!;
    } else {
      final list = widget.children!;
      final items = <Widget>[];
      for (var i = 0; i < list.length; i++) {
        items.add(list[i]);
        if (widget.divideChildren && i < list.length - 1) {
          items.add(Divider(height: 1, thickness: 1, indent: 16, color: colors.divider));
        }
      }
      final col = Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: items,
      );
      innerContent = widget.contentPadding != null
          ? Padding(padding: widget.contentPadding!, child: col)
          : col;
    }

    return DernSurfaceGroup(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          InkWell(
            key: widget.headerKey,
            onTap: _toggle,
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 48),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: DernSpacing.md,
                  vertical: DernSpacing.sm,
                ),
                child: Row(
                  children: <Widget>[
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Text(
                            widget.title,
                            style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                                  fontWeight: FontWeight.w600,
                                  color: scheme.onSurface,
                                ),
                          ),
                          if (widget.subtitle != null) ...<Widget>[
                            const SizedBox(height: 2),
                            Text(
                              widget.subtitle!,
                              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                            ),
                          ],
                        ],
                      ),
                    ),
                    if (widget.count != null) ...<Widget>[
                      DernBadge(label: '${widget.count}'),
                      const SizedBox(width: DernSpacing.xs),
                    ],
                    AnimatedRotation(
                      turns: _expanded ? 0.5 : 0.0,
                      duration: DernDurations.normal,
                      child: Icon(
                        Icons.expand_more,
                        size: 20,
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          AnimatedSize(
            duration: DernDurations.normal,
            curve: Curves.easeInOut,
            alignment: Alignment.topCenter,
            child: _expanded
                ? Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      Divider(height: 1, thickness: 1, color: colors.divider),
                      innerContent,
                    ],
                  )
                : const SizedBox(width: double.infinity, height: 0),
          ),
        ],
      ),
    );
  }
}
