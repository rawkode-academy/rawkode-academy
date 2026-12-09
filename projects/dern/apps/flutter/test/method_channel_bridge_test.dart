import 'package:dern/bridge/dern_bridge.dart';
import 'package:dern/bridge/method_channel_bridge.dart';
import 'package:dern/bridge/models.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(MethodChannelBridge.channelName);

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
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

      final summary = await bridge.purgePdsAndReset('did:plc:alice1234567890abcdef');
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
}
