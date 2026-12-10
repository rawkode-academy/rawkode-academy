import 'package:material_ui/material_ui.dart';

import '../platform/adaptive.dart';
import '../semantic_colors.dart';
import '../tokens.dart';

/// Rounded tonal container used for grouped settings, fields, and list items.
class DernSurfaceGroup extends StatelessWidget {
  const DernSurfaceGroup({
    super.key,
    this.children,
    this.child,
    this.backgroundColor,
    this.borderColor,
    this.padding,
    this.divideChildren = true,
    this.dividerIndent = 16,
  }) : assert(children != null || child != null);

  final List<Widget>? children;
  final Widget? child;
  final Color? backgroundColor;
  final Color? borderColor;
  final EdgeInsetsGeometry? padding;
  final bool divideChildren;
  final double dividerIndent;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    final radius = DernRadius.groupRadius(context);

    final Widget content;
    if (child != null) {
      content = padding != null ? Padding(padding: padding!, child: child) : child!;
    } else {
      final list = children!;
      final items = <Widget>[];
      for (var i = 0; i < list.length; i++) {
        items.add(list[i]);
        if (divideChildren && i < list.length - 1) {
          items.add(
            Divider(
              height: 1,
              thickness: 1,
              indent: dividerIndent,
              color: colors.divider,
            ),
          );
        }
      }
      final col = Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: items,
      );
      content = padding != null ? Padding(padding: padding!, child: col) : col;
    }

    return Material(
      color: backgroundColor ?? scheme.surfaceContainerLow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(radius),
        side: BorderSide(color: borderColor ?? colors.subtleBorder),
      ),
      clipBehavior: Clip.antiAlias,
      child: content,
    );
  }
}

/// Clean titled section wrapping grouped content with consistent vertical rhythm.
class DernSection extends StatelessWidget {
  const DernSection({
    super.key,
    this.title,
    this.trailing,
    this.footer,
    this.children,
    this.child,
    this.wrapped = true,
    this.divideChildren = true,
    this.dividerIndent = 16,
    this.groupPadding,
  }) : assert(children != null || child != null);

  final String? title;
  final Widget? trailing;
  final String? footer;
  final List<Widget>? children;
  final Widget? child;
  final bool wrapped;
  final bool divideChildren;
  final double dividerIndent;
  final EdgeInsetsGeometry? groupPadding;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final apple = isApplePlatform(context);
    final titleStyle = apple
        ? Theme.of(context).textTheme.bodySmall?.copyWith(
              color: scheme.onSurfaceVariant,
              fontWeight: FontWeight.w600,
            )
        : Theme.of(context).textTheme.titleSmall?.copyWith(
              color: scheme.onSurface,
              fontWeight: FontWeight.w600,
            );

    final Widget body = wrapped
        ? DernSurfaceGroup(
            divideChildren: divideChildren,
            dividerIndent: dividerIndent,
            padding: groupPadding,
            child: child,
            children: children,
          )
        : (child ??
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: children!,
            ));

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        if (title != null || trailing != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(4, 0, 4, DernSpacing.xs),
            child: Row(
              children: <Widget>[
                if (title != null)
                  Expanded(
                    child: Text(title!, style: titleStyle),
                  )
                else
                  const Spacer(),
                ?trailing,
              ],
            ),
          ),
        body,
        if (footer != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(4, DernSpacing.xs, 4, 0),
            child: Text(
              footer!,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
          ),
      ],
    );
  }
}
