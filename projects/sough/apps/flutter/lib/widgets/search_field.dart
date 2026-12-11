import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';

/// Rounded inline search field used under large app bars.
class SoughSearchField extends StatelessWidget {
  const SoughSearchField({
    super.key,
    required this.controller,
    required this.onChanged,
    required this.onClose,
    this.hint = 'Search',
  });

  final TextEditingController controller;
  final ValueChanged<String> onChanged;
  final VoidCallback onClose;
  final String hint;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(SoughSpacing.md, 0, SoughSpacing.md, SoughSpacing.xs),
      child: SearchBar(
        controller: controller,
        autoFocus: true,
        hintText: hint,
        elevation: const WidgetStatePropertyAll<double>(0),
        leading: const Icon(Icons.search),
        trailing: <Widget>[
          IconButton(
            tooltip: 'Close search',
            icon: const Icon(Icons.close),
            onPressed: onClose,
          ),
        ],
        onChanged: onChanged,
      ),
    );
  }
}
