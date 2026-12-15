import 'dart:convert';
import 'dart:typed_data';

import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/design_system/design_system.dart';
import 'package:dern/main.dart';
import 'package:dern/screens/appearance_screen.dart';
import 'package:dern/screens/generator_screen.dart';
import 'package:dern/screens/import_export_screen.dart';
import 'package:dern/screens/item_detail_screen.dart';
import 'package:dern/screens/item_editor_screen.dart';
import 'package:dern/screens/vaults_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:dern/state/generator_settings.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  group('Dern UX Enhancements', () {
    testWidgets(
        'Search-first Home has zero pill rows, shows Pinned Favourites, and drills into VaultItems with single SegmentedControl',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final themeCtrl = ThemeController(
        initialPreset: ThemePresetId.dern,
        initialThemeMode: ThemeMode.light,
      );
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        themeCtrl.dispose();
      });

      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        DernFlutterApp(controller: ctrl, themeController: themeCtrl),
      );
      await tester.pumpAndSettle();

      // Zero horizontal pill rows on Home.
      expect(find.byType(ChoiceChip), findsNothing);
      expect(find.byType(FilterChip), findsNothing);

      // Key Home sections + Pinned Favourite GitHub Primary visible immediately.
      expect(find.byKey(const Key('vaults_quick_search_bar')), findsOneWidget);
      expect(
        find.byKey(const Key('home_pinned_favourites_section')),
        findsOneWidget,
      );
      expect(find.byKey(const Key('home_contact_card_section')), findsOneWidget);
      expect(find.byKey(const Key('home_vaults_section')), findsOneWidget);
      expect(find.text('GitHub Primary'), findsOneWidget);

      // Drill down into Personal vault -> single DernSegmentedControl, no pills.
      await tester.ensureVisible(find.text('Personal'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Personal'));
      await tester.pumpAndSettle();

      expect(find.byType(ChoiceChip), findsNothing);
      expect(find.byType(FilterChip), findsNothing);
      expect(find.byType(DernSegmentedControl<ItemListFilter>), findsOneWidget);

      await tester.pageBack();
      await tester.pumpAndSettle();

      // Quick actions Import from 1Password card shortcut.
      await tester.ensureVisible(
        find.byKey(const Key('home_import_1password_tile')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('home_import_1password_tile')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('import_1password_card')), findsOneWidget);
    });

    testWidgets(
        'ItemEditorScreen generates SSH keypairs (private + public keys) and inline secrets across item types',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final genCtrl = GeneratorSettingsController();
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        genCtrl.dispose();
      });

      final vault = ctrl.vaults.first;

      tester.view.physicalSize = const Size(420, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      // 1. SSH Key generation fills both privateKey and publicKey + fingerprint.
      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            key: const ValueKey('editor_ssh'),
            controller: ctrl,
            vault: vault,
            generatorSettingsController: genCtrl,
            initialKind: '#SshKey',
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('item_editor_ssh_generator_card')),
        findsOneWidget,
      );
      await tester.tap(find.byKey(const Key('item_editor_generate_ssh_btn')));
      await tester.pumpAndSettle();

      final privField = tester.widget<TextField>(
        find.byKey(const Key('item_field_privateKey')),
      );
      final pubField = tester.widget<TextField>(
        find.byKey(const Key('item_field_publicKey')),
      );
      expect(
        privField.controller!.text,
        contains('BEGIN OPENSSH PRIVATE KEY'),
      );
      expect(pubField.controller!.text, startsWith('ssh-ed25519 '));
      expect(find.textContaining('SHA256:'), findsOneWidget);

      // 2. #Secret value inline generate button.
      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            key: const ValueKey('editor_secret'),
            controller: ctrl,
            vault: vault,
            generatorSettingsController: genCtrl,
            initialKind: '#Secret',
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('item_field_generate_value')));
      await tester.pumpAndSettle();
      final secretField = tester.widget<TextField>(
        find.byKey(const Key('item_field_value')),
      );
      expect(secretField.controller!.text.length, greaterThanOrEqualTo(16));

      // 3. #ApiKey key inline generate button.
      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            key: const ValueKey('editor_apikey'),
            controller: ctrl,
            vault: vault,
            generatorSettingsController: genCtrl,
            initialKind: '#ApiKey',
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('item_field_generate_key')));
      await tester.pumpAndSettle();
      final apiKeyField = tester.widget<TextField>(
        find.byKey(const Key('item_field_key')),
      );
      expect(apiKeyField.controller!.text.length, greaterThanOrEqualTo(20));

      // 4. #CreditCard secondary PIN inline generate button generates numeric PIN.
      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            key: const ValueKey('editor_card'),
            controller: ctrl,
            vault: vault,
            generatorSettingsController: genCtrl,
            initialKind: '#CreditCard',
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.ensureVisible(
        find.byKey(const Key('item_editor_expand_secondary')),
      );
      await tester.tap(find.byKey(const Key('item_editor_expand_secondary')));
      await tester.pumpAndSettle();
      await tester.ensureVisible(
        find.byKey(const Key('item_field_generate_pin')),
      );
      await tester.tap(find.byKey(const Key('item_field_generate_pin')));
      await tester.pumpAndSettle();

      final pinField = tester.widget<TextField>(
        find.byKey(const Key('item_field_pin')),
      );
      expect(RegExp(r'^\d{6}$').hasMatch(pinField.controller!.text), isTrue);
    });

    testWidgets(
        'GeneratorScreen saves and resets default generator settings used by ItemEditorScreen',
        (tester) async {
      String? storedPrefsJson;
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final genCtrl = GeneratorSettingsController(
        loadPrefOverride: () async => storedPrefsJson,
        savePrefOverride: (json) async => storedPrefsJson = json,
      );
      await genCtrl.initialise();

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        genCtrl.dispose();
      });

      tester.view.physicalSize = const Size(500, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: GeneratorScreen(
              controller: ctrl,
              settingsController: genCtrl,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Switch to Diceware Passphrase and save defaults.
      await tester.tap(find.byKey(const Key('gen_kind_passphrase')));
      await tester.pumpAndSettle();
      await tester.ensureVisible(
        find.byKey(const Key('generator_save_defaults_btn')),
      );
      await tester.tap(find.byKey(const Key('generator_save_defaults_btn')));
      await tester.pumpAndSettle();

      expect(storedPrefsJson, isNotNull);
      expect(genCtrl.settings.defaultKind, GeneratorKind.passphrase);

      // Re-hydrate in a fresh controller instance from saved storage.
      final reloadedCtrl = GeneratorSettingsController(
        loadPrefOverride: () async => storedPrefsJson,
        savePrefOverride: (json) async => storedPrefsJson = json,
      );
      addTearDown(reloadedCtrl.dispose);
      await reloadedCtrl.initialise();
      expect(reloadedCtrl.settings.defaultKind, GeneratorKind.passphrase);

      // ItemEditorScreen inline password generator picks up saved Passphrase preset.
      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            controller: ctrl,
            vault: ctrl.vaults.first,
            generatorSettingsController: reloadedCtrl,
            initialKind: '#Login',
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('item_field_generate_password')));
      await tester.pumpAndSettle();
      final pwField = tester.widget<TextField>(
        find.byKey(const Key('item_field_password')),
      );
      // 6 hyphenated words => 5 separators.
      expect('-'.allMatches(pwField.controller!.text).length, 5);

      // Reset defaults restores password default and clears stored JSON.
      await genCtrl.resetDefaults();
      expect(genCtrl.settings.defaultKind, GeneratorKind.password);
      expect(storedPrefsJson, isNull);
    });

    testWidgets(
        'extractPrimaryDomain, DernItemIcon monogram fallback, and AppearanceScreen favicon toggle',
        (tester) async {
      expect(
        extractPrimaryDomain(<String>['https://www.github.com/login']),
        'github.com',
      );
      expect(
        extractPrimaryDomain(<String>['https://accounts.google.com:8443/o']),
        'accounts.google.com',
      );
      expect(extractPrimaryDomain(<String>['http://localhost:3000']), isNull);
      expect(extractPrimaryDomain(<String>['https://192.168.1.1']), isNull);
      expect(extractPrimaryDomain(<String>['vault.internal']), isNull);
      expect(extractPrimaryDomain(<String>['ssh://10.0.0.5']), isNull);

      final themeCtrl = ThemeController(
        initialPreset: ThemePresetId.dern,
        initialThemeMode: ThemeMode.light,
      );
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        themeCtrl.dispose();
      });

      await tester.pumpWidget(
        AnimatedBuilder(
          animation: themeCtrl,
          builder: (context, _) => MaterialApp(
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  DernItemIcon(
                    kind: '#Login',
                    name: 'Example Portal',
                    urls: const <String>['https://example.org'],
                    showWebsiteIcons: themeCtrl.showWebsiteIcons,
                  ),
                  Expanded(
                    child: AppearanceScreen(themeController: themeCtrl),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Off by default: no domain leaves the device until the user opts in.
      expect(themeCtrl.showWebsiteIcons, isFalse);
      expect(
        find.byKey(const Key('dern_domain_monogram_example.org')),
        findsNothing,
      );

      // Toggle on website favicons in AppearanceScreen.
      await tester.ensureVisible(
        find.byKey(const Key('appearance_website_icons_switch')),
      );
      await tester.tap(find.byKey(const Key('appearance_website_icons_switch')));
      await tester.pumpAndSettle();

      // Enabled: shows deterministic domain monogram badge in tests (0 network I/O).
      expect(themeCtrl.showWebsiteIcons, isTrue);
      expect(
        find.byKey(const Key('dern_domain_monogram_example.org')),
        findsOneWidget,
      );

      // Toggle off website favicons in AppearanceScreen.
      await tester.ensureVisible(
        find.byKey(const Key('appearance_website_icons_switch')),
      );
      await tester.tap(find.byKey(const Key('appearance_website_icons_switch')));
      await tester.pumpAndSettle();

      expect(themeCtrl.showWebsiteIcons, isFalse);
      expect(
        find.byKey(const Key('dern_domain_monogram_example.org')),
        findsNothing,
      );
      expect(
        find.byKey(const Key('dern_domain_monogram_github.com')),
        findsNothing,
      );
    });

    testWidgets(
        'System contact card linking creates #Identity card on Home and supports re-sync from ItemDetailScreen',
        (tester) async {
      String? storedLinkJson;
      var syncCount = 0;

      final ctrl = DernController(
        bridge: PreviewBridge(),
        loadContactCardPrefOverride: () async => storedLinkJson,
        saveContactCardPrefOverride: (json) async => storedLinkJson = json,
        systemContactPicker: () async {
          syncCount++;
          return SystemContactInfo(
            contactUri: 'content://com.android.contacts/contacts/lookup/1',
            lookupKey: 'lookup_1',
            displayName: syncCount == 1 ? 'Jane Doe' : 'Jane Doe-Updated',
            givenName: 'Jane',
            familyName: syncCount == 1 ? 'Doe' : 'Doe-Updated',
            emails: <String>[
              syncCount == 1 ? 'jane@example.com' : 'jane.new@example.com',
            ],
            phones: const <String>['+447700900123'],
            company: 'Acme Corp',
            city: 'London',
            country: 'UK',
            website: 'https://janedoe.dev',
          );
        },
      );
      await ctrl.enterPreviewSandbox(unlockImmediately: true);

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: VaultsScreen(controller: ctrl)),
        ),
      );
      await tester.pumpAndSettle();

      await tester.ensureVisible(
        find.byKey(const Key('home_link_contact_card_btn')),
      );
      await tester.tap(find.byKey(const Key('home_link_contact_card_btn')));
      await tester.pumpAndSettle();

      expect(ctrl.defaultContactCard, isNotNull);
      expect(ctrl.defaultContactCard!.name, 'Jane Doe');
      expect(storedLinkJson, isNotNull);
      expect(find.text('Jane Doe'), findsWidgets);

      // Open the linked contact card to ItemDetailScreen and sync updates.
      await ctrl.openItem(
        ctrl.defaultContactCard!.vault,
        ctrl.defaultContactCard!.itemId,
      );
      await tester.pumpWidget(
        MaterialApp(home: ItemDetailScreen(controller: ctrl)),
      );
      await tester.pumpAndSettle();

      expect(find.text('jane@example.com'), findsOneWidget);
      await tester.tap(find.byKey(const Key('item_detail_sync_contact_btn')));
      await tester.pumpAndSettle();

      expect(ctrl.defaultContactCard!.name, 'Jane Doe-Updated');
      expect(find.text('jane.new@example.com'), findsOneWidget);
    });

    testWidgets(
        'ImportExportScreen prominent 1Password card previews and imports picked CSV file into vaults',
        (tester) async {
      const sampleCsv =
          'Title,URL,Username,Password,Notes,OTPAuth,Vault\n'
          'GitLab Work,https://gitlab.com,alice,S3cr3t!Pass99,, ,Engineering\n';

      final ctrl = DernController(
        bridge: PreviewBridge(),
        importFilePicker: ({extensions = const <String>[]}) async =>
            PickedImportFile(
          filename: '1password-export.csv',
          bytes: Uint8List.fromList(utf8.encode(sampleCsv)),
        ),
      );
      await ctrl.enterPreviewSandbox(unlockImmediately: true);

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: ImportExportScreen(controller: ctrl)),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('import_1password_card')), findsOneWidget);
      await tester.tap(find.byKey(const Key('import_pick_1password_btn')));
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('import_preview_card')), findsOneWidget);
      expect(find.textContaining('1 item(s)'), findsWidgets);
      expect(find.textContaining('Engineering'), findsOneWidget);

      await tester.ensureVisible(find.byKey(const Key('import_apply_btn')));
      await tester.tap(find.byKey(const Key('import_apply_btn')));
      await tester.pumpAndSettle();

      expect(
        ctrl.allActiveItems.any((i) => i.name == 'GitLab Work'),
        isTrue,
      );
    });

    testWidgets('ImportExportScreen shows an error instead of throwing for a .dern-backup in the Preview Sandbox',
        (tester) async {
      final ctrl = DernController(
        bridge: PreviewBridge(),
        importFilePicker: ({extensions = const <String>[]}) async => PickedImportFile(
          filename: 'vault.dern-backup',
          bytes: Uint8List.fromList(utf8.encode('{"format":"dern-backup"}')),
        ),
      );
      await ctrl.enterPreviewSandbox(unlockImmediately: true);

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: ImportExportScreen(controller: ctrl)),
        ),
      );
      await tester.pumpAndSettle();

      await tester.ensureVisible(find.byKey(const Key('import_pick_any_file_btn')));
      await tester.tap(find.byKey(const Key('import_pick_any_file_btn')));
      await tester.pumpAndSettle();

      await tester.ensureVisible(find.text('Preview dry-run'));
      await tester.tap(find.text('Preview dry-run'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(ctrl.error, contains('.dern-backup'));
      expect(find.byKey(const Key('import_preview_card')), findsNothing);

      ctrl.dismissError();
      await tester.ensureVisible(find.byKey(const Key('import_apply_btn')));
      await tester.tap(find.byKey(const Key('import_apply_btn')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(ctrl.error, contains('.dern-backup'));
    });

    test('item header icons use only URL bindings, never host or adminUrl fields', () {
      const item = ItemDetail(
        itemId: 'item_database',
        name: 'Production database',
        kind: '#Database',
        vault: 'vault',
        version: 1,
        fields: <ItemField>[
          ItemField(key: 'host', value: 'prod-db.corp.example.com'),
          ItemField(key: 'adminUrl', value: 'https://admin.corp.example.com'),
          ItemField(key: 'url', value: 'https://internal.example.com'),
        ],
        urls: <UrlBindingEntry>[UrlBindingEntry(url: 'https://example.org/login')],
      );
      expect(itemIconUrls(item), <String>['https://example.org/login']);
    });

    testWidgets('website icons never fetch from the item host directly', (tester) async {
      List<String> requestedUrls() => tester
          .widgetList<Image>(find.byType(Image))
          .map((image) => image.image)
          .whereType<NetworkImage>()
          .map((image) => image.url)
          .toList();

      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: DernItemIcon(
              kind: '#Login',
              name: 'Shared login',
              urls: <String>['https://10.0.0.1.nip.io/login'],
              showWebsiteIcons: true,
              disableNetworkForTest: false,
            ),
          ),
        ),
      );
      expect(requestedUrls(), isNotEmpty);

      // The test HTTP client fails every request, so the favicon service
      // errors and the icon falls back without a direct fetch.
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 200)));
      await tester.pump();

      for (final url in requestedUrls()) {
        expect(url, startsWith('https://www.google.com/s2/favicons?'));
      }
      expect(
        requestedUrls().where((url) => Uri.parse(url).host == '10.0.0.1.nip.io'),
        isEmpty,
      );
    });
  });
}
