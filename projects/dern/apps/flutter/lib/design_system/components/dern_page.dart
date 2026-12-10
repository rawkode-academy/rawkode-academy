import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Standardized responsive page container enforcing consistent horizontal
/// margins, vertical rhythm, and maximum readable content width.
class DernPage extends StatelessWidget {
  const DernPage({
    super.key,
    this.children = const <Widget>[],
    this.child,
    this.maxWidth = DernBreakpoints.detail,
    this.scrollable = true,
    this.padding,
    this.crossAxisAlignment = CrossAxisAlignment.stretch,
  });

  final List<Widget> children;
  final Widget? child;
  final double maxWidth;
  final bool scrollable;
  final EdgeInsetsGeometry? padding;
  final CrossAxisAlignment crossAxisAlignment;

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final effectivePadding =
            padding ?? DernInsets.pageForWidth(constraints.maxWidth);

        if (!scrollable && child != null) {
          return Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: BoxConstraints(maxWidth: maxWidth),
              child: Padding(
                padding: effectivePadding,
                child: child,
              ),
            ),
          );
        }

        final contentChildren = child != null ? <Widget>[child!] : children;
        return Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: BoxConstraints(maxWidth: maxWidth),
            child: SingleChildScrollView(
              padding: effectivePadding,
              child: Column(
                crossAxisAlignment: crossAxisAlignment,
                children: contentChildren,
              ),
            ),
          ),
        );
      },
    );
  }
}
