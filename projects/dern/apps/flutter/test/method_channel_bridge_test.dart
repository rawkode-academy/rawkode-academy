import 'package:dern/bridge/dern_bridge.dart';
import 'package:dern/bridge/method_channel_bridge.dart';
import 'package:dern/bridge/models.dart';
import 'package:dern/screens/account_security_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(MethodChannelBridge.channelName);

  tearDown(() {
    debugDefaultTargetPlatformOverride = null;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  test('Android device name is read from the native bridge and bounded for Dern', () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    var name = '  My Pixel  ';
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'localDeviceName') return name;
      return null;
    });
    final ctrl = DernController(bridge: MethodChannelBridge(channel: channel));
    addTearDown(ctrl.dispose);
    expect(await ctrl.suggestedDeviceName(), 'My Pixel');
    name = '📱' * 130;
    expect(await ctrl.suggestedDeviceName(), '📱' * 128);
    name = ' ';
    expect(await ctrl.suggestedDeviceName(), 'Device');
  });

  test('changeProtection sends the current secret for Rust to check', () async {
    final calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      calls.add(call);
      return null;
    });
    final bridge = MethodChannelBridge(channel: channel);
    await bridge.changeProtection(
      const KeyringProtection.deviceKey(),
      currentPassphrase: 'current passphrase',
    );
    expect(calls.single.method, 'changeProtection');
    expect(calls.single.arguments, <String, dynamic>{
      'protection': const KeyringProtection.deviceKey().toJson(),
      'current': <String, dynamic>{'reauthPassphrase': 'current passphrase'},
    });
  });

  test('exportDernBackup sends the current secret for Rust to check', () async {
    final calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      calls.add(call);
      return Uint8List(0);
    });
    final bridge = MethodChannelBridge(channel: channel);
    await bridge.exportDernBackup('backup password', reauthPassphrase: 'current passphrase');
    expect(calls.single.method, 'exportDernBackup');
    expect(calls.single.arguments, <String, dynamic>{
      'backupPassword': 'backup password',
      'auth': <String, dynamic>{'reauthPassphrase': 'current passphrase'},
    });
  });

  test('exportPlaintextAuthorized asks for a spreadsheet-safe CSV unless exact is requested',
      () async {
    final calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      calls.add(call);
      return <String, dynamic>{'format': 'csv', 'contents': '', 'securityWarning': 'WARNING'};
    });
    final bridge = MethodChannelBridge(channel: channel);
    final auth = ExportAuthorization.issue(
      format: ExportFormatKind.plaintextCsv,
      acknowledgedRisk: true,
      reauthenticatedAt: DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000,
    );
    await bridge.exportPlaintextAuthorized(format: ExportFormatKind.plaintextCsv, auth: auth);
    await bridge.exportPlaintextAuthorized(
      format: ExportFormatKind.plaintextCsv,
      auth: auth,
      exactCsv: true,
    );
    expect(calls.map((c) => (c.arguments as Map)['exactCsv']).toList(), <bool>[false, true]);
  });

  group('MethodChannelBridge PDS purge and error round-trips', () {
    test('round-trips canonical UniffiDernDispatcher previewPurgePds and purgePdsAndReset shapes',
        () async {
      final calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return switch (call.method) {
          'previewPurgePds' => <String, dynamic>{
              'did': 'did:plc:alice1234567890abcdef',
              'publicRecords': <String, int>{'academy.rawkode.dern.*': 4},
              'ownedVaultSpaces': <String>[
                'at:space/did:plc:alice1234567890abcdef/academy.rawkode.dern.vault/personal',
              ],
              'pairingSpaces': <String>[
                'at:space/did:plc:alice1234567890abcdef/academy.rawkode.dern.pairing/p1',
              ],
              'sharedVaultSpaces': <String>[
                'at:space/did:plc:bob9876543210fedcba/academy.rawkode.dern.vault/team',
              ],
              'ownSpaceRecordCount': 12,
            },
          'purgePdsAndReset' => <String, dynamic>{
              'did': 'did:plc:alice1234567890abcdef',
              'deletedPublicRecords': 4,
              'deletedSpaceRecords': 12,
              'deletedVaultSpaces': <String>[
                'at:space/did:plc:alice1234567890abcdef/academy.rawkode.dern.vault/personal',
              ],
              'deletedPairingSpaces': <String>[
                'at:space/did:plc:alice1234567890abcdef/academy.rawkode.dern.pairing/p1',
              ],
              'skippedSharedSpaces': <String>[
                'at:space/did:plc:bob9876543210fedcba/academy.rawkode.dern.vault/team',
              ],
              'localReset': true,
            },
          _ => null,
        };
      });

      final bridge = MethodChannelBridge(channel: channel);
      final plan = await bridge.previewPurgePds();
      expect(plan.did, 'did:plc:alice1234567890abcdef');
      expect(plan.publicRecords, <String, int>{'academy.rawkode.dern.*': 4});
      expect(plan.totalPublicRecords, 4);
      expect(plan.ownedVaultSpaces.length, 1);
      expect(plan.pairingSpaces.length, 1);
      expect(plan.sharedVaultSpaces.length, 1);
      expect(plan.ownSpaceRecordCount, 12);
      expect(plan.isEmpty, isFalse);

      final summary = await bridge.purgePdsAndReset(
        'did:plc:alice1234567890abcdef',
        reauthPassphrase: 'current passphrase',
      );
      expect(summary.did, 'did:plc:alice1234567890abcdef');
      expect(summary.deletedPublicRecords, 4);
      expect(summary.deletedSpaceRecords, 12);
      expect(summary.deletedVaultSpaces.length, 1);
      expect(summary.deletedPairingSpaces.length, 1);
      expect(summary.skippedSharedSpaces.length, 1);
      expect(summary.localReset, isTrue);
      expect(summary.isEmpty, isFalse);

      expect(calls.map((c) => c.method).toList(), <String>[
        'previewPurgePds',
        'purgePdsAndReset',
      ]);
      expect(calls.last.arguments, <String, dynamic>{
        'confirmDid': 'did:plc:alice1234567890abcdef',
        'auth': <String, dynamic>{'reauthPassphrase': 'current passphrase'},
      });
    });

    test('accepts legacy publicRecordCount / spaceRecordCount fallback shapes on MethodChannelBridge',
        () async {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        return switch (call.method) {
          'previewPurgePds' => <String, dynamic>{
              'did': 'did:plc:fallbackalice',
              'publicRecordCount': 3,
              'ownedVaultSpaces': <String>['at:space/did:plc:fallbackalice/v/1'],
              'pairingSpaces': <String>[],
              'sharedVaultSpaces': <String>['at:space/did:plc:other/v/2'],
              'spaceRecordCount': 7,
            },
          'purgePdsAndReset' => <String, dynamic>{
              'did': 'did:plc:fallbackalice',
              'publicRecordCount': 3,
              'ownedVaultSpaces': <String>['at:space/did:plc:fallbackalice/v/1'],
              'pairingSpaces': <String>[],
              'sharedVaultSpaces': <String>['at:space/did:plc:other/v/2'],
              'spaceRecordCount': 7,
            },
          _ => null,
        };
      });

      final bridge = MethodChannelBridge(channel: channel);
      final plan = await bridge.previewPurgePds();
      expect(plan.did, 'did:plc:fallbackalice');
      expect(plan.totalPublicRecords, 3);
      expect(plan.publicRecords, <String, int>{'academy.rawkode.dern.*': 3});
      expect(plan.ownSpaceRecordCount, 7);

      final summary = await bridge.purgePdsAndReset('did:plc:fallbackalice');
      expect(summary.did, 'did:plc:fallbackalice');
      expect(summary.deletedPublicRecords, 3);
      expect(summary.deletedSpaceRecords, 7);
      expect(summary.deletedVaultSpaces, <String>['at:space/did:plc:fallbackalice/v/1']);
      expect(summary.skippedSharedSpaces, <String>['at:space/did:plc:other/v/2']);
      expect(summary.localReset, isFalse);

      // Zero publicRecordCount produces an empty publicRecords map.
      final zeroPlan = PdsPurgePlan.fromJson(<String, dynamic>{
        'did': 'did:plc:empty',
        'publicRecordCount': 0,
        'ownedVaultSpaces': const <String>[],
        'pairingSpaces': const <String>[],
        'sharedVaultSpaces': const <String>[],
        'spaceRecordCount': 0,
      });
      expect(zeroPlan.publicRecords, isEmpty);
      expect(zeroPlan.isEmpty, isTrue);
    });

    test('maps SESSION_EXPIRED and UNIMPLEMENTED PlatformExceptions cleanly', () async {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        if (call.method == 'vaults') {
          throw PlatformException(
            code: 'SESSION_EXPIRED',
            message: 'Your sign-in session expired. Sign in again to sync.',
          );
        }
        if (call.method == 'travelModeState') {
          throw PlatformException(
            code: 'UNIMPLEMENTED',
            message: 'Method not yet available in dern-mobile UniFFI: travelModeState',
          );
        }
        return null;
      });

      final bridge = MethodChannelBridge(channel: channel);

      await expectLater(
        bridge.vaults(),
        throwsA(
          isA<DernBridgeException>()
              .having((e) => e.sessionExpired, 'sessionExpired', isTrue)
              .having((e) => e.code, 'code', 'SESSION_EXPIRED'),
        ),
      );

      await expectLater(
        bridge.travelModeState(),
        throwsA(
          isA<DernBridgeException>()
              .having((e) => e.isUnsupportedInMode, 'isUnsupportedInMode', isTrue)
              .having((e) => e.code, 'code', 'UNIMPLEMENTED'),
        ),
      );
    });
  });

  group('Android Autofill & Credential Manager bridge and AccountSecurityScreen', () {
    test('screenshot access is explicitly enabled and revoked', () async {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        expect(call.method, 'setScreenshotsAllowed');
        return (call.arguments as Map<dynamic, dynamic>)['allowed'];
      });
      final bridge = MethodChannelBridge(channel: channel);
      expect(await bridge.setScreenshotsAllowed(true), isTrue);
      expect(await bridge.setScreenshotsAllowed(false), isFalse);
    });

    test(
        'autofillStatus, requestSetAutofillService, and requestOpenCredentialProviderSettings invoke expected channel methods',
        () async {
      final calls = <MethodCall>[];
      var enabled = false;
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return switch (call.method) {
          'autofillStatus' => <String, bool>{
              'supported': true,
              'enabled': enabled,
            },
          'requestSetAutofillService' => () {
              enabled = true;
              return true;
            }(),
          'requestOpenCredentialProviderSettings' => true,
          _ => null,
        };
      });

      final bridge = MethodChannelBridge(channel: channel);
      final before = await bridge.autofillStatus();
      expect(before, <String, bool>{'supported': true, 'enabled': false});

      final launched = await bridge.requestSetAutofillService();
      expect(launched, isTrue);

      final openedCredSettings = await bridge.requestOpenCredentialProviderSettings();
      expect(openedCredSettings, isTrue);

      final after = await bridge.autofillStatus();
      expect(after, <String, bool>{'supported': true, 'enabled': true});

      expect(calls.map((c) => c.method).toList(), <String>[
        'autofillStatus',
        'requestSetAutofillService',
        'requestOpenCredentialProviderSettings',
        'autofillStatus',
      ]);

      // Missing plugin returns null / false safely.
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
      expect(await bridge.autofillStatus(), isNull);
      expect(await bridge.requestSetAutofillService(), isFalse);
      expect(await bridge.requestOpenCredentialProviderSettings(), isFalse);
    });

    test('chromeAutofillStatus and openChromeAutofillSettings handle typed payloads and missing plugin', () async {
      const channel = MethodChannel(MethodChannelBridge.channelName);
      final calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        if (call.method == 'chromeAutofillStatus') {
          return <Map<String, dynamic>>[
            <String, dynamic>{
              'packageName': 'com.android.chrome',
              'displayName': 'Chrome',
              'mode': 'disabled',
            },
            <String, dynamic>{
              'packageName': 'com.chrome.beta',
              'displayName': 'Chrome Beta',
              'mode': 'enabled',
            },
          ];
        }
        if (call.method == 'openChromeAutofillSettings') {
          final args = call.arguments as Map<dynamic, dynamic>?;
          return args?['packageName'] == 'com.android.chrome';
        }
        return null;
      });
      addTearDown(
        () => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
            .setMockMethodCallHandler(channel, null),
      );

      final bridge = MethodChannelBridge(channel: channel);
      final channels = await bridge.chromeAutofillStatus();
      expect(channels, const <ChromeAutofillChannel>[
        ChromeAutofillChannel(
          packageName: 'com.android.chrome',
          displayName: 'Chrome',
          mode: 'disabled',
        ),
        ChromeAutofillChannel(
          packageName: 'com.chrome.beta',
          displayName: 'Chrome Beta',
          mode: 'enabled',
        ),
      ]);
      expect(channels.first.isDisabled, isTrue);
      expect(channels.last.isEnabled, isTrue);
      expect(await bridge.openChromeAutofillSettings('com.android.chrome'), isTrue);
      expect(await bridge.openChromeAutofillSettings('com.evil.browser'), isFalse);
      expect(calls.map((c) => c.method).toList(), <String>[
        'chromeAutofillStatus',
        'openChromeAutofillSettings',
        'openChromeAutofillSettings',
      ]);

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
      expect(await bridge.chromeAutofillStatus(), isEmpty);
      expect(await bridge.openChromeAutofillSettings('com.android.chrome'), isFalse);
    });

    testWidgets(
        'AccountSecurityScreen renders Android Autofill card and refreshes status on resume',
        (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.android;
      var enabled = false;
      final calls = <String>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call.method);
        return switch (call.method) {
          'autofillStatus' => <String, bool>{
              'supported': true,
              'enabled': enabled,
            },
          'requestSetAutofillService' => true,
          'requestOpenCredentialProviderSettings' => true,
          _ => null,
        };
      });

      final bridge = MethodChannelBridge(channel: channel);
      final ctrl = DernController(bridge: bridge);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        debugDefaultTargetPlatformOverride = null;
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: AccountSecurityScreen(controller: ctrl),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('System Autofill & Passkeys'), findsOneWidget);
      expect(find.text('Not enabled'), findsOneWidget);
      expect(find.text('Set as Android Autofill Provider'), findsOneWidget);
      expect(find.text('Passwords & Passkeys Settings'), findsOneWidget);
      expect(
        find.text(
          'Using Chrome? Enable Chrome → Settings → Autofill services → Autofill using another service so passkeys route to Dern.',
        ),
        findsOneWidget,
      );

      await tester.tap(find.byKey(const Key('account_set_autofill_provider_btn')));
      await tester.pumpAndSettle();
      expect(calls, contains('requestSetAutofillService'));

      await tester.tap(find.byKey(const Key('account_open_credential_provider_settings_btn')));
      await tester.pumpAndSettle();
      expect(calls, contains('requestOpenCredentialProviderSettings'));

      // Returning from Android Settings triggers AppLifecycleState.resumed and refreshes.
      enabled = true;
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pumpAndSettle();
      expect(find.text('Enabled'), findsOneWidget);
    });

    testWidgets(
        'AccountSecurityScreen shows Enable in Chrome button, updates on resume, and displays Gboard strip hint',
        (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.android;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);

      const channel = MethodChannel(MethodChannelBridge.channelName);
      var chromeMode = 'disabled';
      final openedPackages = <String>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        switch (call.method) {
          case 'autofillStatus':
            return <String, bool>{'supported': true, 'enabled': true};
          case 'chromeAutofillStatus':
            return <Map<String, String>>[
              <String, String>{
                'packageName': 'com.android.chrome',
                'displayName': 'Chrome',
                'mode': chromeMode,
              },
            ];
          case 'openChromeAutofillSettings':
            final args = call.arguments as Map<dynamic, dynamic>?;
            final pkg = args?['packageName'] as String?;
            if (pkg != null) {
              openedPackages.add(pkg);
            }
            return true;
          default:
            return null;
        }
      });
      addTearDown(
        () => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
            .setMockMethodCallHandler(channel, null),
      );

      final controller = DernController(
        bridge: MethodChannelBridge(channel: channel),
      );
      addTearDown(controller.dispose);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: AccountSecurityScreen(controller: controller),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('gboard_strip_hint_text')),
        findsOneWidget,
      );
      expect(
        find.text(
          'Not seeing keyboard chips in Gboard? Check Gboard → Text correction → Show suggestion strip.',
        ),
        findsOneWidget,
      );

      final enableChromeBtn = find.byKey(
        const Key('account_enable_chrome_autofill_btn_com.android.chrome'),
      );
      expect(enableChromeBtn, findsOneWidget);
      expect(find.text('Enable in Chrome'), findsOneWidget);

      await tester.ensureVisible(enableChromeBtn);
      await tester.tap(enableChromeBtn);
      await tester.pumpAndSettle();
      expect(openedPackages, <String>['com.android.chrome']);

      chromeMode = 'enabled';
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('account_enable_chrome_autofill_btn_com.android.chrome')),
        findsNothing,
      );
      expect(
        find.text('Chrome third-party autofill is enabled.'),
        findsOneWidget,
      );
    });
  });

  group('MethodChannelBridge OAuth pending/fallback callbacks', () {
    test('invokes submitOAuthCallback, cancelPendingOAuth, openSignInUrl and forwards host events',
        () async {
      final calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return null;
      });

      final bridge = MethodChannelBridge(channel: channel);
      final events = <String?>[];
      bridge.setPendingSignInListener(events.add);

      const pendingUrl = 'https://pds.example/oauth/authorize?request_uri=urn:req-1';
      final pendingMsg = const StandardMethodCodec().encodeMethodCall(
        const MethodCall('onSignInPending', <String, dynamic>{'url': pendingUrl}),
      );
      await TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .handlePlatformMessage(MethodChannelBridge.channelName, pendingMsg, (_) {});

      await bridge.openSignInUrl(pendingUrl);
      await bridge.submitOAuthCallback('http://127.0.0.1:4321/callback?code=abc&state=xyz');
      await bridge.cancelPendingOAuth();

      final finishedMsg = const StandardMethodCodec().encodeMethodCall(
        const MethodCall('onSignInFinished'),
      );
      await TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .handlePlatformMessage(MethodChannelBridge.channelName, finishedMsg, (_) {});

      expect(events, <String?>[pendingUrl, null]);
      expect(calls.map((c) => c.method).toList(), <String>[
        'openSignInUrl',
        'submitOAuthCallback',
        'cancelPendingOAuth',
      ]);
      expect(calls[0].arguments, <String, dynamic>{'url': pendingUrl});
      expect(calls[1].arguments, <String, dynamic>{
        'url': 'http://127.0.0.1:4321/callback?code=abc&state=xyz',
      });
      expect(calls[2].arguments, isNull);
    });
  });

  group('MethodChannelBridge CUE field tiers and Material You / appearance persistence',
      () {
    test('itemTypes parses primary, secondary, and tertiary tiers and defaults unknown to primary',
        () async {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        if (call.method == 'itemTypes') {
          return <Map<String, dynamic>>[
            <String, dynamic>{
              'kind': '#EmployeeBadge',
              'description': 'Custom badge schema',
              'open': false,
              'fields': <Map<String, dynamic>>[
                <String, dynamic>{
                  'key': 'badgeNumber',
                  'required': true,
                  'secret': false,
                  'multiline': false,
                  'tier': 'primary',
                },
                <String, dynamic>{
                  'key': 'building',
                  'required': false,
                  'secret': false,
                  'multiline': false,
                  'tier': 'secondary',
                },
                <String, dynamic>{
                  'key': 'deskCode',
                  'required': false,
                  'secret': false,
                  'multiline': false,
                  'tier': 'tertiary',
                },
                <String, dynamic>{
                  'key': 'legacyNote',
                  'required': false,
                  'secret': false,
                  'multiline': true,
                  'tier': 'unrecognised',
                },
              ],
            },
          ];
        }
        return null;
      });

      final bridge = MethodChannelBridge(channel: channel);
      final types = await bridge.itemTypes('at:space/did:plc:alice/v/1');
      expect(types, hasLength(1));
      expect(types.single.kind, '#EmployeeBadge');
      expect(types.single.fields[0].tier, FieldTier.primary);
      expect(types.single.fields[1].tier, FieldTier.secondary);
      expect(types.single.fields[2].tier, FieldTier.tertiary);
      expect(types.single.fields[3].tier, FieldTier.primary);
    });

    test('getDynamicColorPalette, loadAppearancePrefs, and saveAppearancePrefs round-trip and tolerate missing plugin',
        () async {
      final calls = <MethodCall>[];
      var saved = <String, String>{};
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return switch (call.method) {
          'getDynamicColorPalette' => <String, dynamic>{
              'accent1': <String, int>{'100': 0xFFA0F2D6, '600': 0xFF006B56},
              'accent2': <String, int>{'100': 0xFFCDE8DD, '600': 0xFF4B635B},
              'accent3': <String, int>{'100': 0xFFC5E7FF, '600': 0xFF416277},
              'neutral1': <String, int>{'10': 0xFFFCFCFC, '900': 0xFF191C1B},
              'neutral2': <String, int>{'200': 0xFFBFC9C4, '700': 0xFF404945},
            },
          'saveAppearancePrefs' => () {
              final args = (call.arguments as Map<dynamic, dynamic>);
              saved = <String, String>{
                'themePreset': args['themePreset'] as String,
                if (args['darkFlavor'] is String)
                  'darkFlavor': args['darkFlavor'] as String,
                'themeMode': args['themeMode'] as String,
              };
              return null;
            }(),
          'loadAppearancePrefs' => saved,
          _ => null,
        };
      });

      final bridge = MethodChannelBridge(channel: channel);
      final palette = await bridge.getDynamicColorPalette();
      expect(palette, isNotNull);
      expect(palette!['accent1']![600], 0xFF006B56);

      await bridge.saveAppearancePrefs(
        themePreset: 'catppuccin',
        darkFlavor: 'macchiato',
        themeMode: 'dark',
        showWebsiteIconsOptIn: false,
      );
      final loaded = await bridge.loadAppearancePrefs();
      expect(loaded, <String, String>{
        'themePreset': 'catppuccin',
        'darkFlavor': 'macchiato',
        'themeMode': 'dark',
      });

      // Missing plugin returns null cleanly without throwing.
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
      expect(await bridge.getDynamicColorPalette(), isNull);
      expect(await bridge.loadAppearancePrefs(), isNull);
      await bridge.saveAppearancePrefs(
        themePreset: 'dern',
        darkFlavor: 'default',
        themeMode: 'system',
        showWebsiteIconsOptIn: true,
      );
    });

    test('generateSecret routes native kinds over MethodChannel and runs PQC SSH in Dart',
        () async {
      final calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        if (call.method == 'generateSecret') {
          return <String, dynamic>{
            'kind': 'sshKey',
            'value': '-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----',
            'publicValue': 'ssh-ed25519 AAAA... alice@phone',
            'fingerprint': 'SHA256:nativefp',
            'strength': <String, dynamic>{
              'theoreticalBits': 256.0,
              'shannonBits': 128.0,
              'effectiveBits': 256.0,
              'level': 'strong',
              'poolSize': 64,
            },
          };
        }
        return null;
      });

      final bridge = MethodChannelBridge(channel: channel);
      final nativeSsh = await bridge.generateSecret(
        const GeneratorParams.sshEd25519(comment: 'alice@phone'),
      );
      expect(nativeSsh.kind, GeneratorKind.sshEd25519);
      expect(nativeSsh.publicValue, 'ssh-ed25519 AAAA... alice@phone');
      expect(nativeSsh.fingerprint, 'SHA256:nativefp');
      expect(calls.single.method, 'generateSecret');

      // ML-DSA-44 + Ed25519 hybrid stays pure-Dart without breaking native channel.
      final pqcSsh = await bridge.generateSecret(
        const GeneratorParams.sshMldsa44Ed25519(comment: 'pq@phone'),
      );
      expect(pqcSsh.kind, GeneratorKind.sshMldsa44Ed25519);
      expect(pqcSsh.value, contains('BEGIN OPENSSH PRIVATE KEY'));
      expect(pqcSsh.publicValue, startsWith('ssh-mldsa44-ed25519'));
      expect(calls, hasLength(1));
    });

    test('previewImport, applyImport, pickImportFile, pickSystemContact, and prefs round-trip cleanly',
        () async {
      String? genPrefs;
      String? contactPrefs;
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        return switch (call.method) {
          'previewImport' => <String, dynamic>{
              'source': 'onePassword1Pux',
              'sourceLabel': '1Password (.1pux)',
              'isPlaintextSource': false,
              'plannedVaults': <Map<String, dynamic>>[
                <String, dynamic>{
                  'name': 'Engineering',
                  'itemCount': 2,
                  'attachmentCount': 1,
                  'passkeyCount': 1,
                  'typeCounts': <Map<String, dynamic>>[
                    <String, dynamic>{'kind': '#Login', 'count': 2},
                  ],
                },
              ],
              'totalItems': 2,
              'totalAttachments': 1,
              'totalAttachmentBytes': 128,
              'totalPasskeys': 1,
              'typeBreakdown': <Map<String, dynamic>>[
                <String, dynamic>{'kind': '#Login', 'count': 2},
              ],
              'conflicts': <Map<String, dynamic>>[
                <String, dynamic>{
                  'vaultName': 'Engineering',
                  'itemIndex': 0,
                  'importedName': 'GitHub',
                  'importedKind': '#Login',
                  'existingItemId': 'item_1',
                  'existingName': 'GitHub',
                  'reason': 'sameName',
                  'suggestedPolicy': 'merge',
                },
              ],
              'warnings': <Map<String, dynamic>>[
                <String, dynamic>{
                  'vaultName': 'Engineering',
                  'itemName': 'GitHub',
                  'code': 'legacyNote',
                  'message': 'Converted extra section.',
                },
              ],
              'securityReminder': 'Archive contains plaintext items.',
            },
          'applyImport' => <String, dynamic>{
              'createdVaults': <String>['Engineering'],
              'writtenItems': 1,
              'skippedItems': 0,
              'mergedItems': 1,
              'uploadedAttachments': 1,
              'importedPasskeys': 1,
              'warnings': <Map<String, dynamic>>[],
            },
          'pickImportFile' => <String, dynamic>{
              'filename': 'export.1pux',
              'bytes': Uint8List.fromList(<int>[0x50, 0x4B, 0x03, 0x04]),
            },
          'pickSystemContact' => <String, dynamic>{
              'contactUri': 'content://contacts/lookup/1',
              'displayName': 'Alice Mercer',
              'givenName': 'Alice',
              'familyName': 'Mercer',
              'emails': <String>['alice@example.com'],
              'phones': <String>['+447700900111'],
              'company': 'Dern Labs',
            },
          'saveGeneratorPrefs' => () {
              genPrefs = (call.arguments as Map<dynamic, dynamic>)['json'] as String?;
              return null;
            }(),
          'loadGeneratorPrefs' => genPrefs,
          'saveContactCardPrefs' => () {
              contactPrefs = (call.arguments as Map<dynamic, dynamic>)['json'] as String?;
              return null;
            }(),
          'loadContactCardPrefs' => contactPrefs,
          _ => null,
        };
      });

      final bridge = MethodChannelBridge(channel: channel);
      final preview = await bridge.previewImport(
        data: Uint8List.fromList(<int>[1, 2, 3]),
        source: ImportSourceFormat.onePassword1Pux,
      );
      expect(preview.plannedVaults.single.name, 'Engineering');
      expect(preview.typeBreakdown.single.count, 2);
      expect(preview.conflicts.single.suggestedPolicy, ImportDuplicatePolicy.merge);
      expect(preview.warnings.single.code, 'legacyNote');

      final applied = await bridge.applyImport(
        data: Uint8List.fromList(<int>[1, 2, 3]),
        source: ImportSourceFormat.onePassword1Pux,
      );
      expect(applied.createdVaults, <String>['Engineering']);
      expect(applied.mergedItems, 1);

      final pickedFile = await bridge.pickImportFile(extensions: <String>['1pux']);
      expect(pickedFile?.filename, 'export.1pux');
      expect(pickedFile?.bytes, <int>[0x50, 0x4B, 0x03, 0x04]);

      final pickedContact = await bridge.pickSystemContact();
      expect(pickedContact?.displayName, 'Alice Mercer');
      expect(pickedContact?.emails, <String>['alice@example.com']);

      await bridge.saveGeneratorPrefs('{"passwordLength":24}');
      expect(await bridge.loadGeneratorPrefs(), '{"passwordLength":24}');

      await bridge.saveContactCardPrefs('{"vault":"v1","itemId":"i1"}');
      expect(await bridge.loadContactCardPrefs(), '{"vault":"v1","itemId":"i1"}');
    });

    test('startAddDevice, pollAddDevice, approveAddDevice, and cancelAddDevice round-trip over MethodChannel', () async {
      const channel = MethodChannel('academy.rawkode.dern/bridge-add-device-test');
      var pollCount = 0;
      var cancelled = false;
      String? lastTicketArg;
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
        channel,
        (call) async {
          switch (call.method) {
            case 'startAddDevice':
              lastTicketArg = (call.arguments as Map<dynamic, dynamic>?)?['ticket'] as String?;
              return <String, dynamic>{
                'ticket': lastTicketArg ?? 'dernpair:generated-123',
                'sasCode': '',
                'completed': false,
                'state': 'waitingForPeer',
              };
            case 'pollAddDevice':
              pollCount += 1;
              if (pollCount == 1) {
                return <String, dynamic>{
                  'ticket': lastTicketArg ?? 'dernpair:generated-123',
                  'sasCode': '1234 5678',
                  'peerName': 'Desktop Linux',
                  'peerKind': 'full',
                  'completed': false,
                  'state': 'awaitingApproval',
                };
              }
              return null;
            case 'approveAddDevice':
              return <String, dynamic>{
                'id': 'dev_new_99',
                'name': 'Desktop Linux',
                'kind': 'full',
                'thisDevice': false,
                'issuerId': 'dev_phone_1',
                'issuerName': 'Pixel Phone',
                'revoked': false,
              };
            case 'cancelAddDevice':
              cancelled = true;
              return null;
            default:
              return null;
          }
        },
      );

      final bridge = MethodChannelBridge(channel: channel);
      final started = await bridge.startAddDevice();
      expect(started.ticket, 'dernpair:generated-123');
      expect(started.sasCode, isEmpty);
      expect(started.state, 'waitingForPeer');

      final polled = await bridge.pollAddDevice();
      expect(polled, isNotNull);
      expect(polled!.sasCode, '1234 5678');
      expect(polled.peerName, 'Desktop Linux');
      expect(polled.state, 'awaitingApproval');

      final added = await bridge.approveAddDevice(polled, true);
      expect(added.id, 'dev_new_99');
      expect(added.name, 'Desktop Linux');

      final emptyPoll = await bridge.pollAddDevice();
      expect(emptyPoll, isNull);

      final withTicket = await bridge.startAddDevice(ticket: 'dernpair:pasted-456');
      expect(withTicket.ticket, 'dernpair:pasted-456');
      await bridge.cancelAddDevice();
      expect(cancelled, isTrue);
    });
  });
}
