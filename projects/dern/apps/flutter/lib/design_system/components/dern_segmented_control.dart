import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:material_ui/material_ui.dart';

import '../platform/adaptive.dart';
import '../tokens.dart';

/// Option descriptor for [DernSegmentedControl].
class DernSegment<T extends Object> {
  const DernSegment({
    required this.value,
    required this.label,
    this.segmentKey,
  });

  final T value;
  final String label;
  final Key? segmentKey;
}

/// Platform-native segmented control (`CupertinoSlidingSegmentedControl` on
/// Apple, Material 3 `SegmentedButton` on Android and Web).
class DernSegmentedControl<T extends Object> extends StatelessWidget {
  const DernSegmentedControl({
    super.key,
    required this.segments,
    required this.selected,
    required this.onChanged,
  });

  final List<DernSegment<T>> segments;
  final T selected;
  final ValueChanged<T> onChanged;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    if (isApplePlatform(context)) {
      return SizedBox(
        width: double.infinity,
        child: CupertinoSlidingSegmentedControl<T>(
          groupValue: selected,
          backgroundColor: scheme.surfaceContainerHigh,
          thumbColor: scheme.surfaceContainerLowest,
          onValueChanged: (val) {
            if (val != null) onChanged(val);
          },
          children: <T, Widget>{
            for (final seg in segments)
              seg.value: Padding(
                key: seg.segmentKey,
                padding: const EdgeInsets.symmetric(
                  horizontal: DernSpacing.sm,
                  vertical: 6,
                ),
                child: Text(
                  seg.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.labelMedium?.copyWith(
                        fontWeight: seg.value == selected
                            ? FontWeight.w600
                            : FontWeight.w500,
                        color: scheme.onSurface,
                      ),
                ),
              ),
          },
        ),
      );
    }

    return SegmentedButton<T>(
      showSelectedIcon: false,
      segments: <ButtonSegment<T>>[
        for (final seg in segments)
          ButtonSegment<T>(
            value: seg.value,
            label: Text(
              seg.label,
              key: seg.segmentKey,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
      ],
      selected: <T>{selected},
      onSelectionChanged: (next) {
        if (next.isNotEmpty) onChanged(next.first);
      },
    );
  }
}
