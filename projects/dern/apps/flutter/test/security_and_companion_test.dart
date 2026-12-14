import 'dart:convert';
import 'dart:typed_data';
import 'dart:ui';

import 'package:dern/bridge/dern_bridge.dart';
import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/bridge/web_companion_bridge.dart';
import 'package:dern/security/security_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

/// Answers `GET /v1/health` as a companion holding [token] and bound to
/// [listener] (default: the address the request targeted) would, or with no
/// proof when [token] is null (a process squatting the loopback port).
http.Response _companionHealth(
  http.Request req, {
  required String? token,
  String? listener,
}) {
  final body = <String, dynamic>{
    'ok': true,
    'protocol': 'dern-companion-v1',
    'state': 'unlocked',
  };
  final nonce = req.url.queryParameters['nonce'];
  if (token != null && nonce != null) {
    body['proof'] = WebCompanionBridge.expectedServerProof(
      token,
      listener ??
          (req.url.host.contains(':')
              ? '[${req.url.host}]:${req.url.port}'
              : '${req.url.host}:${req.url.port}'),
      base64Url.decode(base64Url.normalize(nonce)),
    );
  }
  return http.Response(jsonEncode(body), 200);
}

class _FakeClipboard implements ClipboardPort {
  String? currentText;
  bool? lastSensitive;
  int? lastTtl;
  int clearCalls = 0;

  @override
  Future<void> copy(String text, {required bool sensitive, required int ttlSeconds}) async {
    currentText = text;
    lastSensitive = sensitive;
    lastTtl = ttlSeconds;
  }

  @override
  Future<String?> readPlainText() async => currentText;

  @override
  Future<void> clear() async {
    clearCalls++;
    currentText = null;
  }
}

void main() {
  group('SecurityController lifecycle, auto-lock, and 60s clipboard expiry', () {
    test('obscures while inactive/paused when unlocked and wipes clipboard after 60s', () async {
      var now = DateTime.utc(2026, 12, 9, 10, 0, 0);
      final clip = _FakeClipboard();
      var autoLocked = false;

      final sec = SecurityController(
        clipboard: clip,
        clock: () => now,
        idleTtlSeconds: 120,
        clipboardClearSeconds: 60,
      );
      sec.onAutoLockTriggered = () => autoLocked = true;

      // Before unlock, lifecycle inactive does not activate privacy shield.
      await sec.handleLifecycleChange(AppLifecycleState.inactive);
      expect(sec.isObscured, isFalse);

      sec.markUnlocked();
      expect(sec.isUnlocked, isTrue);

      await sec.copyToClipboard('super-secret-password', sensitive: true);
      expect(clip.currentText, 'super-secret-password');
      expect(clip.lastSensitive, isTrue);
      expect(clip.lastTtl, 60);

      // Backgrounding hides content immediately.
      await sec.handleLifecycleChange(AppLifecycleState.paused);
      expect(sec.isObscured, isTrue);

      // 65s elapsed: clipboard clears automatically on resume, still before 120s idle TTL.
      now = now.add(const Duration(seconds: 65));
      await sec.handleLifecycleChange(AppLifecycleState.resumed);
      expect(sec.isObscured, isFalse);
      expect(clip.currentText, isNull);
      expect(clip.clearCalls, 1);
      expect(autoLocked, isFalse);

      // If another app replaced the clipboard, clearIfSensitive preserves it.
      await sec.copyToClipboard('another-secret', sensitive: true);
      clip.currentText = 'external-paste-value';
      await sec.clearClipboardIfSensitive();
      expect(clip.currentText, 'external-paste-value');

      // Idle timeout >= 120s auto-locks cleanly.
      now = now.add(const Duration(seconds: 121));
      await sec.checkTimers();
      expect(sec.isUnlocked, isFalse);
      expect(autoLocked, isTrue);

      sec.dispose();
    });
  });

  group('WebCompanionBridge loopback validation and RPC protocol', () {
    test('rejects non-loopback hosts, https, userinfo, and paths', () {
      expect(
        () => WebCompanionBridge.validateLoopbackBaseUrl('https://127.0.0.1:4100'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(
        () => WebCompanionBridge.validateLoopbackBaseUrl('http://evil.example:4100'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(
        () => WebCompanionBridge.validateLoopbackBaseUrl('http://192.168.1.50:4100'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(
        () => WebCompanionBridge.validateLoopbackBaseUrl('http://user@127.0.0.1:4100'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(
        () => WebCompanionBridge.validateLoopbackBaseUrl('http://127.0.0.1:4100/v1/rpc'),
        throwsA(isA<DernBridgeException>()),
      );

      expect(
        WebCompanionBridge.validateLoopbackBaseUrl('http://127.0.0.1:4100/'),
        'http://127.0.0.1:4100',
      );
      expect(
        WebCompanionBridge.validateLoopbackBaseUrl('http://localhost:4123'),
        'http://127.0.0.1:4123',
      );
    });

    test('connects via /v1/health and sends bearer RPC calls with Cache-Control: no-store', () async {
      final recordedOps = <String>[];
      final mockClient = MockClient((req) async {
        expect(req.headers['Cache-Control'], 'no-store');
        if (req.url.path == '/v1/health') {
          return _companionHealth(req, token: 'test-ephemeral-token');
        }
        expect(req.url.path, '/v1/rpc');
        expect(req.headers['Authorization'], 'Bearer test-ephemeral-token');
        final payload = jsonDecode(req.body) as Map<String, dynamic>;
        final op = payload['op'] as String;
        recordedOps.add(op);
        return switch (op) {
          'status' => http.Response(
              jsonEncode(<String, dynamic>{
                'status': 'status',
                'unlocked': true,
                'activeDid': 'did:plc:alicecompanion',
                'activeLabel': 'Personal',
                'profileCount': 1,
                'idleTtlSecs': 300,
              }),
              200,
            ),
          'listVaults' => http.Response(
              jsonEncode(<String, dynamic>{
                'status': 'vaults',
                'vaults': <Map<String, dynamic>>[
                  <String, dynamic>{
                    'vault': 'at:space/did:plc:alicecompanion/academy.rawkode.dern.vault/personal',
                    'name': 'Personal',
                    'epoch': 2,
                    'role': 'owner',
                    'itemCount': 3,
                  },
                ],
              }),
              200,
            ),
          'searchItems' => http.Response(
              jsonEncode(<String, dynamic>{
                'status': 'searchResults',
                'items': <Map<String, dynamic>>[],
              }),
              200,
            ),
          _ => http.Response(jsonEncode(<String, dynamic>{'status': 'ok'}), 200),
        };
      });

      final bridge = WebCompanionBridge(httpClient: mockClient);
      final health = await bridge.connect(
        baseUrl: 'http://127.0.0.1:4100',
        bearerToken: 'test-ephemeral-token',
      );
      expect(health.ok, isTrue);
      expect(bridge.isConnected, isTrue);

      final vaults = await bridge.vaults();
      expect(vaults.single.name, 'Personal');
      expect(vaults.single.itemCount, 3);
      expect(recordedOps, containsAll(<String>['status', 'listVaults']));

      bridge.disconnect();
      expect(bridge.isConnected, isFalse);
      expect(() => bridge.vaults(), throwsA(isA<DernBridgeException>()));
    });

    test('server proof matches dern-agent', () {
      // Same vectors as `server_proof_binds_token_listener_and_nonce` in dern-agent.
      expect(
        WebCompanionBridge.expectedServerProof(
          'token-a',
          '127.0.0.1:4100',
          List<int>.filled(32, 7),
        ),
        'Ny8YY7lqdCPSEZeJ4uttZx7yPb8JpKKBrmNgMYq4Bvk',
      );
      expect(
        WebCompanionBridge.expectedServerProof(
          'token-a',
          '[::1]:4100',
          List<int>.filled(32, 7),
        ),
        'wa6FSON81rbtPgVaYgeULi88EgtNjJxyg9E8H3IVqrg',
      );
    });

    test('pins localhost to 127.0.0.1 and refuses a proof for another listener', () async {
      expect(
        WebCompanionBridge.validateLoopbackBaseUrl('http://localhost:4100'),
        'http://127.0.0.1:4100',
      );
      expect(
        WebCompanionBridge.validateLoopbackBaseUrl('http://[::1]:4100'),
        'http://[::1]:4100',
      );

      // A process on [::1]:4100 relays the nonce to the real companion on
      // 127.0.0.1:4100 and returns its genuine proof: it names the wrong listener.
      final requestedHosts = <String>[];
      var rpcCalls = 0;
      final relay = MockClient((req) async {
        requestedHosts.add(req.url.host);
        if (req.url.path == '/v1/health') {
          return _companionHealth(req, token: 'real-token', listener: '127.0.0.1:4100');
        }
        rpcCalls++;
        return http.Response(jsonEncode(<String, dynamic>{'status': 'ok'}), 200);
      });
      final bridge = WebCompanionBridge(httpClient: relay);
      await expectLater(
        bridge.connect(baseUrl: 'http://[::1]:4100', bearerToken: 'real-token'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(rpcCalls, 0);
      expect(bridge.isConnected, isFalse);

      // localhost is sent to 127.0.0.1, where the proof matches.
      await bridge.connect(baseUrl: 'http://localhost:4100', bearerToken: 'real-token');
      expect(requestedHosts.last, '127.0.0.1');
    });

    test('never sends the token or passphrase to a listener that cannot prove the token', () async {
      String? healthToken = 'real-token';
      final rpcBodies = <String>[];
      final mockClient = MockClient((req) async {
        if (req.url.path == '/v1/health') {
          return _companionHealth(req, token: healthToken);
        }
        rpcBodies.add(req.body);
        return http.Response(
          jsonEncode(<String, dynamic>{'status': 'status', 'unlocked': false}),
          200,
        );
      });

      // A squatter that does not know the token gets nothing at connect.
      healthToken = null;
      final bridge = WebCompanionBridge(httpClient: mockClient);
      await expectLater(
        bridge.connect(baseUrl: 'http://127.0.0.1:4100', bearerToken: 'real-token'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(bridge.isConnected, isFalse);
      expect(rpcBodies, isEmpty);

      // A listener proving a different token is refused too.
      healthToken = 'other-token';
      await expectLater(
        bridge.connect(baseUrl: 'http://127.0.0.1:4100', bearerToken: 'real-token'),
        throwsA(isA<DernBridgeException>()),
      );
      expect(rpcBodies, isEmpty);

      // The real companion connects; then the port changes hands before unlock.
      healthToken = 'real-token';
      await bridge.connect(baseUrl: 'http://127.0.0.1:4100', bearerToken: 'real-token');
      expect(rpcBodies, hasLength(1));
      healthToken = null;
      await expectLater(
        bridge.unlock(const KeyringProtection.passphrase('keyring-passphrase')),
        throwsA(isA<DernBridgeException>()),
      );
      expect(rpcBodies, hasLength(1));
      expect(rpcBodies.any((body) => body.contains('keyring-passphrase')), isFalse);
    });
  });

  group('ExportAuthorization policy invariants', () {
    test('rejects unacknowledged risk, expired reauth, future skew, and wrong format', () {
      final now = DateTime.fromMillisecondsSinceEpoch(1700000000 * 1000, isUtc: true);
      const t = 1700000000;

      expect(
        () => ExportAuthorization.issue(
          format: ExportFormatKind.plaintextCsv,
          acknowledgedRisk: false,
          reauthenticatedAt: t,
          now: now,
        ),
        throwsStateError,
      );
      expect(
        () => ExportAuthorization.issue(
          format: ExportFormatKind.plaintextJson,
          acknowledgedRisk: true,
          reauthenticatedAt: t - 301,
          now: now,
        ),
        throwsStateError,
      );
      expect(
        () => ExportAuthorization.issue(
          format: ExportFormatKind.fidoCxf,
          acknowledgedRisk: true,
          reauthenticatedAt: t + 61,
          now: now,
        ),
        throwsStateError,
      );

      final auth = ExportAuthorization.issue(
        format: ExportFormatKind.plaintextCsv,
        acknowledgedRisk: true,
        reauthenticatedAt: t,
        now: now,
      );
      expect(auth.isValidFor(ExportFormatKind.plaintextCsv, now: now), isTrue);
      expect(auth.isValidFor(ExportFormatKind.plaintextJson, now: now), isFalse);
    });
  });

  group('PreviewBridge encrypted backups', () {
    test('refuses to write or read a .dern-backup without real argon2id and AEAD', () async {
      final bridge = PreviewBridge();
      await bridge.unlock(const KeyringProtection.passphrase('preview-passphrase'));

      await expectLater(
        bridge.exportDernBackup('correct horse battery staple'),
        throwsA(
          isA<DernBridgeException>()
              .having((e) => e.isUnsupportedInMode, 'isUnsupportedInMode', isTrue),
        ),
      );
      await expectLater(
        bridge.restoreDernBackup(
          backupBytes: Uint8List.fromList(utf8.encode('{"format":"dern-backup"}')),
          backupPassword: 'correct horse battery staple',
        ),
        throwsA(isA<DernBridgeException>()),
      );
    });
  });
}
