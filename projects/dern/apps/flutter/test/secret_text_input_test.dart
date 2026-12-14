import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/lock_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void expectNoTextAssist(WidgetTester tester, Finder finder) {
  expect(finder, findsOneWidget);
  final field = tester.widget<TextField>(finder);
  expect(field.autocorrect, isFalse);
  expect(field.enableSuggestions, isFalse);
  expect(field.enableIMEPersonalizedLearning, isFalse);
  expect(field.smartDashesType, SmartDashesType.disabled);
  expect(field.smartQuotesType, SmartQuotesType.disabled);
  expect(field.spellCheckConfiguration, const SpellCheckConfiguration.disabled());
}

void main() {
  group('Secret text input keeps the keyboard from learning', () {
    testWidgets('lock screen passphrase, also once revealed', (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.initialise();
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: LockScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();

      final field = find.byKey(const Key('lock_passphrase_field'));
      expectNoTextAssist(tester, field);
      expect(tester.widget<TextField>(field).obscureText, isTrue);

      await tester.tap(find.byTooltip('Show passphrase'));
      await tester.pump();
      expect(tester.widget<TextField>(field).obscureText, isFalse);
      expectNoTextAssist(tester, field);
    });
  });
}
