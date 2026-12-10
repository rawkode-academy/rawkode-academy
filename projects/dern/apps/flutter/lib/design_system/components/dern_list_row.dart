import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:material_ui/material_ui.dart';

import '../platform/adaptive.dart';
import '../tokens.dart';

/// Unified list row for settings items, vault items, devices, and actions.
class DernListRow extends StatelessWidget {
  const DernListRow({
    super.key,
    required this.title,
    this.subtitle,
    this.leading,
    this.icon,
    this.iconColor,
    this.iconBackgroundColor,
    this.trailing,
    this.onTap,
    this.showChevron = true,
    this.selected = false,
    this.destructive = false,
    this.padding = DernInsets.row,
    this.maxSubtitleLines = 2,
  });

  final Widget title;
  final Widget? subtitle;
  final Widget? leading;
  final IconData? icon;
  final Color? iconColor;
  final Color? iconBackgroundColor;
  final Widget? trailing;
  final VoidCallback? onTap;
  final bool showChevron;
  final bool selected;
  final bool destructive;
  final EdgeInsetsGeometry padding;
  final int maxSubtitleLines;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final apple = isApplePlatform(context);

    Widget? effectiveLeading = leading;
    if (effectiveLeading == null && icon != null) {
      final fg = iconColor ?? (destructive ? scheme.error : scheme.primary);
      final bg = iconBackgroundColor ??
          Color.alphaBlend(
            fg.withValues(alpha: 0.14),
            scheme.surfaceContainerLow,
          );
      effectiveLeading = Container(
        width: 36,
        height: 36,
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(DernRadius.sm + 2),
        ),
        child: Icon(icon, size: 19, color: fg),
      );
    }

    final Widget? chevron = (onTap != null && showChevron && trailing == null)
        ? Icon(
            apple ? CupertinoIcons.chevron_right : Icons.chevron_right,
            size: apple ? 16 : 20,
            color: scheme.onSurfaceVariant,
          )
        : null;

    final effectiveTrailing = trailing != null && onTap != null && showChevron && apple
        ? Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              trailing!,
              const SizedBox(width: DernSpacing.xs),
              Icon(
                CupertinoIcons.chevron_right,
                size: 16,
                color: scheme.onSurfaceVariant,
              ),
            ],
          )
        : (trailing ?? chevron);

    return Material(
      color: selected ? scheme.primaryContainer.withValues(alpha: 0.45) : Colors.transparent,
      child: InkWell(
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 52),
          child: Padding(
            padding: padding,
            child: Row(
              children: <Widget>[
                if (effectiveLeading != null) ...<Widget>[
                  effectiveLeading,
                  const SizedBox(width: DernSpacing.sm),
                ],
                Expanded(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      DefaultTextStyle.merge(
                        style: Theme.of(context).textTheme.bodyLarge?.copyWith(
                              fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
                              color: destructive ? scheme.error : scheme.onSurface,
                            ),
                        child: title,
                      ),
                      if (subtitle != null) ...<Widget>[
                        const SizedBox(height: 2),
                        DefaultTextStyle.merge(
                          maxLines: maxSubtitleLines,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                          child: subtitle!,
                        ),
                      ],
                    ],
                  ),
                ),
                if (effectiveTrailing != null) ...<Widget>[
                  const SizedBox(width: DernSpacing.sm),
                  effectiveTrailing,
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
