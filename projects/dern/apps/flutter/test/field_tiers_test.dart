import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/item_detail_screen.dart';
import 'package:dern/screens/item_editor_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

class _CustomTierBridge extends PreviewBridge {
  _CustomTierBridge(this._customTypes);

  final List<ItemTypeInfo> _customTypes;

  @override
  Future<List<ItemTypeInfo>> itemTypes(String vault) async => _customTypes;
}

void main() {
  group('CUE Field Priority Tiers (Primary / Secondary / Tertiary)', () {
    testWidgets(
        'ItemDetailScreen on #Identity shows primary fields first and reveals secondary then tertiary progressively',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final vaultRef = ctrl.vaults.first.reference;
      await ctrl.openItem(vaultRef, 'item_identity');

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(500, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(home: ItemDetailScreen(controller: ctrl)),
      );
      await tester.pumpAndSettle();

      // Primary fields visible immediately.
      expect(find.text('Alice'), findsOneWidget);
      expect(find.text('Example'), findsOneWidget);
      expect(find.text('alice@rawkode.academy'), findsOneWidget);
      expect(find.text('+44 20 7946 0958'), findsOneWidget);

      // Secondary and tertiary fields are hidden until expanded.
      expect(find.text('221B Baker Street'), findsNothing);
      expect(find.text('London'), findsNothing);
      expect(find.text('Rawkode Academy'), findsNothing);
      expect(find.text('Principal Engineer'), findsNothing);
      expect(find.byKey(const Key('item_detail_expand_secondary')), findsOneWidget);
      expect(find.byKey(const Key('item_detail_expand_tertiary')), findsNothing);

      // Expand secondary -> secondary visible + tertiary header revealed (collapsed).
      await tester.ensureVisible(
        find.byKey(const Key('item_detail_expand_secondary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_detail_expand_secondary')));
      await tester.pumpAndSettle();

      expect(find.text('221B Baker Street'), findsOneWidget);
      expect(find.text('London'), findsOneWidget);
      expect(find.byKey(const Key('item_detail_expand_tertiary')), findsOneWidget);
      expect(find.text('Rawkode Academy'), findsNothing);

      // Expand tertiary -> tertiary fields visible.
      await tester.ensureVisible(
        find.byKey(const Key('item_detail_expand_tertiary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_detail_expand_tertiary')));
      await tester.pumpAndSettle();

      expect(find.text('Rawkode Academy'), findsOneWidget);
      expect(find.text('Principal Engineer'), findsOneWidget);

      // Collapsing secondary hides both secondary and tertiary cleanly.
      await tester.ensureVisible(
        find.byKey(const Key('item_detail_expand_secondary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_detail_expand_secondary')));
      await tester.pumpAndSettle();

      expect(find.text('221B Baker Street'), findsNothing);
      expect(find.text('Rawkode Academy'), findsNothing);
      expect(find.byKey(const Key('item_detail_expand_tertiary')), findsNothing);
    });

    testWidgets(
        'ItemDetailScreen on #Passport tiers primary, secondary, and tertiary correctly',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final vaultRef = ctrl.vaults.first.reference;
      await ctrl.openItem(vaultRef, 'item_passport');

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(home: ItemDetailScreen(controller: ctrl)),
      );
      await tester.pumpAndSettle();

      // Primary (#Passport): number (secret masked), givenNames, surname, expires.
      expect(find.text('Number'), findsOneWidget);
      expect(find.text('Alice'), findsOneWidget);
      expect(find.text('Example'), findsOneWidget);
      expect(find.text('2026-12-20'), findsOneWidget);

      // Secondary (#Passport): country, dateOfBirth.
      expect(find.text('GBR'), findsNothing);
      expect(find.text('1992-04-12'), findsNothing);
      // Tertiary (#Passport): issued.
      expect(find.text('2016-12-20'), findsNothing);

      await tester.ensureVisible(
        find.byKey(const Key('item_detail_expand_secondary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_detail_expand_secondary')));
      await tester.pumpAndSettle();
      expect(find.text('GBR'), findsOneWidget);
      expect(find.text('1992-04-12'), findsOneWidget);
      expect(find.text('2016-12-20'), findsNothing);

      await tester.ensureVisible(
        find.byKey(const Key('item_detail_expand_tertiary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_detail_expand_tertiary')));
      await tester.pumpAndSettle();
      expect(find.text('2016-12-20'), findsOneWidget);
    });

    testWidgets(
        'ItemEditorScreen on new #Identity collapses optional secondary and tertiary fields',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final vault = ctrl.vaults.first;

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(600, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(controller: ctrl, vault: vault),
        ),
      );
      await tester.pumpAndSettle();

      // Switch kind to #Identity.
      await tester.tap(find.byKey(const Key('item_editor_kind_dropdown')));
      await tester.pumpAndSettle();
      final identityOption = find.textContaining('Identity ·').last;
      await tester.scrollUntilVisible(
        identityOption,
        200,
        scrollable: find.byType(Scrollable).last,
      );
      await tester.pumpAndSettle();
      await tester.tap(identityOption);
      await tester.pumpAndSettle();

      // Primary fields visible immediately.
      expect(find.byKey(const Key('item_field_firstName')), findsOneWidget);
      expect(find.byKey(const Key('item_field_email')), findsOneWidget);
      // Secondary & tertiary hidden initially.
      expect(find.byKey(const Key('item_field_city')), findsNothing);
      expect(find.byKey(const Key('item_field_company')), findsNothing);
      expect(find.byKey(const Key('item_editor_expand_secondary')), findsOneWidget);
      expect(find.byKey(const Key('item_editor_expand_tertiary')), findsNothing);

      // Expand secondary.
      await tester.ensureVisible(
        find.byKey(const Key('item_editor_expand_secondary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_editor_expand_secondary')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('item_field_city')), findsOneWidget);
      expect(find.byKey(const Key('item_field_company')), findsNothing);
      expect(find.byKey(const Key('item_editor_expand_tertiary')), findsOneWidget);

      // Expand tertiary.
      await tester.ensureVisible(
        find.byKey(const Key('item_editor_expand_tertiary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_editor_expand_tertiary')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('item_field_company')), findsOneWidget);
    });

    testWidgets(
        'Custom vault CUE ItemTypeInfo tier overrides take precedence in ItemDetailScreen and ItemEditorScreen',
        (tester) async {
      // Custom vault overrides #Login so username is secondary, url is primary,
      // and adds a custom tertiary field `recoveryHint`.
      final bridge = _CustomTierBridge(const <ItemTypeInfo>[
        ItemTypeInfo(
          kind: '#Login',
          description: 'Custom vault login override',
          fields: <FieldSpec>[
            FieldSpec(
              key: 'password',
              required: true,
              secret: true,
              tier: FieldTier.primary,
            ),
            FieldSpec(
              key: 'username',
              tier: FieldTier.secondary,
            ),
            FieldSpec(
              key: 'url',
              tier: FieldTier.primary,
            ),
            FieldSpec(
              key: 'totp',
              secret: true,
              tier: FieldTier.tertiary,
            ),
            FieldSpec(
              key: 'recoveryHint',
              tier: FieldTier.tertiary,
            ),
          ],
        ),
      ]);

      final ctrl = DernController(bridge: bridge);
      await ctrl.unlock(const KeyringProtection.passphrase('preview-passphrase'));
      final vault = ctrl.vaults.first;
      await ctrl.openItem(vault.reference, 'item_gh');

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      // 1. ItemDetailScreen honours vault override: url is primary, username is hidden in secondary.
      await tester.pumpWidget(
        MaterialApp(home: ItemDetailScreen(controller: ctrl)),
      );
      await tester.pumpAndSettle();

      expect(find.text('https://github.com/login'), findsOneWidget);
      expect(find.text('alice@rawkode.academy'), findsNothing);

      await tester.ensureVisible(
        find.byKey(const Key('item_detail_expand_secondary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_detail_expand_secondary')));
      await tester.pumpAndSettle();
      expect(find.text('alice@rawkode.academy'), findsOneWidget);

      // 2. ItemEditorScreen uses resolveItemType & renders custom `recoveryHint` field in tertiary.
      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(controller: ctrl, vault: vault),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('item_field_url')), findsOneWidget);
      expect(find.byKey(const Key('item_field_username')), findsNothing);
      expect(find.byKey(const Key('item_field_recoveryHint')), findsNothing);

      await tester.ensureVisible(
        find.byKey(const Key('item_editor_expand_secondary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_editor_expand_secondary')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('item_field_username')), findsOneWidget);

      await tester.ensureVisible(
        find.byKey(const Key('item_editor_expand_tertiary')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('item_editor_expand_tertiary')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('item_field_recoveryHint')), findsOneWidget);
    });
  });
}
