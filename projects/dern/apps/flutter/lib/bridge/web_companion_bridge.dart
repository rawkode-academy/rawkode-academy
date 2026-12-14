import 'dart:convert';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:cryptography/cryptography.dart' as aead;
import 'package:http/http.dart' as http;

import '../security/csprng.dart';
import '../security/generator.dart';
import '../security/shamir.dart';
import 'dern_bridge.dart';
import 'item_templates.dart';
import 'models.dart';

/// Pure-Dart HTTP/1.1 client for `dern-agent start --web-bridge`.
///
/// Enforces:
/// - Strict loopback-only base URL validation (`http://127.0.0.1:<port>`,
///   `http://localhost:<port>`, or `http://[::1]:<port>`). `localhost` is
///   pinned to `127.0.0.1`, so requests always target one exact IP address
///   and never whichever loopback family the browser resolves first.
/// - In-memory-only bearer token (`Authorization: Bearer <token>`), NEVER written
///   to `localStorage`, `sessionStorage`, `IndexedDB`, or cookies.
/// - `Cache-Control: no-store` on requests.
/// - Server proof before the token: before `connect` sends the bearer token,
///   the companion must answer a fresh nonce with
///   `HMAC-SHA256(token, context || listener || "\n" || nonce)`, where
///   `listener` is the socket address it bound. The client checks it against
///   the exact `ip:port` it targets, so a process that took over the port, or
///   one relaying from the other loopback family, never sees the token.
/// - Sealed RPC bodies: every `POST /v1/rpc` body (and so every passphrase or
///   secret) is XChaCha20-Poly1305 sealed under a key derived from the token
///   and bound to the listener, and the reply must be sealed by the companion
///   and bound to that request. A process that takes the port after the
///   agent exits gets only ciphertext under a dead token and cannot forge a
///   reply, so no extra proof round trip is needed per call.
class WebCompanionBridge implements DernBridge {
  WebCompanionBridge({
    http.Client? httpClient,
  }) : _http = httpClient ?? http.Client();

  static const String expectedProtocol = 'dern-companion-v1';

  /// Domain-separation context of the companion's server proof; matches
  /// `COMPANION_PROOF_CONTEXT` in `dern-agent`.
  static const String serverProofContext = 'dern-companion-proof-v2';

  /// The proof a companion holding [bearerToken] and listening on [listener]
  /// (`127.0.0.1:<port>` or `[::1]:<port>`) gives for [nonce]: unpadded
  /// base64url of
  /// `HMAC-SHA256(key = token, serverProofContext || listener || "\n" || nonce)`.
  static String expectedServerProof(
    String bearerToken,
    String listener,
    List<int> nonce,
  ) {
    final mac = Hmac(sha256, utf8.encode(bearerToken)).convert(<int>[
      ...utf8.encode(serverProofContext),
      ...utf8.encode(listener),
      0x0a,
      ...nonce,
    ]);
    return _unpaddedBase64Url(mac.bytes);
  }

  /// HKDF-SHA256 `info` of the RPC body sealing key; matches
  /// `COMPANION_SEAL_KEY_INFO` in `dern-agent`.
  static const String sealKeyInfo = 'dern-companion-seal-v1';
  static const String _requestAadContext = 'dern-companion-request-v1';
  static const String _responseAadContext = 'dern-companion-response-v1';

  /// XChaCha20-Poly1305 nonce length of a sealed body.
  static const int sealNonceBytes = 24;
  static const int _sealTagBytes = 16;

  static final aead.Cipher _sealCipher = aead.Xchacha20.poly1305Aead();

  /// The RPC body sealing key for [bearerToken]:
  /// `HKDF-SHA256(salt = none, ikm = token, info = sealKeyInfo)`, 32 bytes.
  static Uint8List sealKey(String bearerToken) {
    final pseudorandomKey =
        Hmac(sha256, Uint8List(32)).convert(utf8.encode(bearerToken)).bytes;
    final outputKey = Hmac(sha256, pseudorandomKey)
        .convert(<int>[...utf8.encode(sealKeyInfo), 1]).bytes;
    return Uint8List.fromList(outputKey);
  }

  /// Associated data of a request sealed for the companion on [listener].
  static List<int> requestAad(String listener) => <int>[
        ...utf8.encode(_requestAadContext),
        0x0a,
        ...utf8.encode(listener),
      ];

  /// Associated data of the reply from [listener] to the request sealed
  /// with [requestNonce].
  static List<int> responseAad(String listener, List<int> requestNonce) => <int>[
        ...utf8.encode(_responseAadContext),
        0x0a,
        ...utf8.encode(listener),
        0x0a,
        ...requestNonce,
      ];

  /// Seals [plaintext] under [bearerToken]'s key as the JSON body
  /// `{"sealed": base64url(nonce || ciphertext || tag)}`.
  static Future<String> sealBody({
    required String bearerToken,
    required List<int> aad,
    required List<int> plaintext,
    required List<int> nonce,
  }) async {
    final box = await _sealCipher.encrypt(
      plaintext,
      secretKey: aead.SecretKey(sealKey(bearerToken)),
      nonce: nonce,
      aad: aad,
    );
    return jsonEncode(<String, String>{
      'sealed': _unpaddedBase64Url(<int>[...nonce, ...box.cipherText, ...box.mac.bytes]),
    });
  }

  /// Opens a body from [sealBody], or returns null when it is malformed or
  /// was not sealed under [bearerToken]'s key with [aad].
  static Future<({List<int> nonce, List<int> plaintext})?> openBody({
    required String bearerToken,
    required String body,
    required List<int> aad,
  }) async {
    try {
      final envelope = jsonDecode(body);
      if (envelope is! Map<String, dynamic> || envelope.length != 1) return null;
      final sealed = envelope['sealed'];
      if (sealed is! String) return null;
      final framed = base64Url.decode(base64Url.normalize(sealed));
      if (framed.length < sealNonceBytes + _sealTagBytes) return null;
      final nonce = framed.sublist(0, sealNonceBytes);
      final cipherText = framed.sublist(sealNonceBytes, framed.length - _sealTagBytes);
      final tag = framed.sublist(framed.length - _sealTagBytes);
      final plaintext = await _sealCipher.decrypt(
        aead.SecretBox(cipherText, nonce: nonce, mac: aead.Mac(tag)),
        secretKey: aead.SecretKey(sealKey(bearerToken)),
        aad: aad,
      );
      return (nonce: nonce, plaintext: plaintext);
    } on FormatException {
      return null;
    } on aead.SecretBoxAuthenticationError {
      return null;
    }
  }

  /// The `ip:port` a canonical base URL from [validateLoopbackBaseUrl]
  /// targets, written as the companion writes its bound socket address.
  static String listenerOf(String canonicalBaseUrl) =>
      canonicalBaseUrl.substring('http://'.length);

  static String _unpaddedBase64Url(List<int> bytes) =>
      base64Url.encode(bytes).replaceAll('=', '');

  static bool _constantTimeEquals(List<int> a, List<int> b) {
    if (a.length != b.length) return false;
    var diff = 0;
    for (var i = 0; i < a.length; i++) {
      diff |= a[i] ^ b[i];
    }
    return diff == 0;
  }

  final http.Client _http;
  String? _baseUrl;
  String? _bearerToken;
  String? _activeDid;
  String? _activeLabel;
  bool _unlocked = false;

  @override
  BackendMode get mode => BackendMode.webCompanion;

  bool get isConnected => _baseUrl != null && _bearerToken != null;
  String? get baseUrl => _baseUrl;

  /// Validates that [rawUrl] is an explicit loopback HTTP URL with a valid port
  /// (`1..65535`), no userinfo, no query, and no fragment, returning the canonical
  /// base URL (`http://<ip>:<port>`). `localhost` becomes `127.0.0.1`: the
  /// client must target one exact address, because another local user can
  /// listen on the same port of the loopback family the companion did not bind.
  static String validateLoopbackBaseUrl(String rawUrl) {
    final trimmed = rawUrl.trim();
    if (trimmed.isEmpty ||
        trimmed.contains(RegExp(r'\s')) ||
        trimmed.contains('@') ||
        trimmed.contains('?') ||
        trimmed.contains('#')) {
      throw const DernBridgeException(
        'Companion bridge URL must be an explicit loopback HTTP origin (e.g. http://127.0.0.1:4100).',
        code: 'invalidRequest',
      );
    }
    final uri = Uri.tryParse(trimmed);
    if (uri == null || uri.scheme != 'http' || !uri.hasPort || uri.userInfo.isNotEmpty) {
      throw const DernBridgeException(
        'Companion bridge URL must use http:// with an explicit loopback port.',
        code: 'invalidRequest',
      );
    }
    if (uri.path.isNotEmpty && uri.path != '/') {
      throw const DernBridgeException(
        'Companion bridge URL must not include a path.',
        code: 'invalidRequest',
      );
    }
    final host = uri.host.toLowerCase();
    final isLoopback = host == '127.0.0.1' || host == 'localhost' || host == '::1';
    if (!isLoopback) {
      throw DernBridgeException(
        'Refusing non-loopback companion host "$host". Only 127.0.0.1, localhost, or [::1] are permitted.',
        code: 'unauthorized',
      );
    }
    if (uri.port <= 0 || uri.port > 65535) {
      throw const DernBridgeException(
        'Companion bridge port must be between 1 and 65535.',
        code: 'invalidRequest',
      );
    }
    final formattedHost = switch (host) {
      '::1' => '[::1]',
      'localhost' => '127.0.0.1',
      _ => host,
    };
    return 'http://$formattedHost:${uri.port}';
  }

  /// Queries `GET /v1/health` without persisting any secrets.
  Future<CompanionHealth> checkHealth(String rawBaseUrl) async {
    final base = validateLoopbackBaseUrl(rawBaseUrl);
    final body = await _getHealth(Uri.parse('$base/v1/health'));
    return _healthFromBody(body, base);
  }

  /// Makes the companion at [base] prove it holds [bearerToken] for a fresh
  /// random nonce, before the token or any passphrase is sent to it.
  Future<CompanionHealth> _verifyServer(String base, String bearerToken) async {
    final nonce = Csprng.bytes(32);
    final body = await _getHealth(
      Uri.parse('$base/v1/health?nonce=${_unpaddedBase64Url(nonce)}'),
    );
    final proof = body['proof'];
    final expected = expectedServerProof(bearerToken, listenerOf(base), nonce);
    if (proof is! String ||
        !_constantTimeEquals(utf8.encode(proof), utf8.encode(expected))) {
      throw const DernBridgeException(
        'The local companion could not prove it holds the bearer token, so nothing was sent to it. Restart dern-agent and use the token it prints.',
        code: 'unauthorized',
      );
    }
    return _healthFromBody(body, base);
  }

  Future<Map<String, dynamic>> _getHealth(Uri url) async {
    final resp = await _http.get(
      url,
      headers: const <String, String>{
        'Accept': 'application/json',
        'Cache-Control': 'no-store',
      },
    );
    if (resp.statusCode != 200) {
      throw DernBridgeException(
        'Companion health check failed (HTTP ${resp.statusCode}).',
        code: 'unavailable',
      );
    }
    return jsonDecode(resp.body) as Map<String, dynamic>;
  }

  CompanionHealth _healthFromBody(Map<String, dynamic> body, String base) {
    final protocol = body['protocol'] as String? ?? '';
    if (protocol != expectedProtocol) {
      throw DernBridgeException(
        'Unexpected companion protocol "$protocol"; expected $expectedProtocol.',
        code: 'protocol',
      );
    }
    return CompanionHealth(
      ok: body['ok'] as bool? ?? false,
      protocol: protocol,
      state: body['state'] as String? ?? 'unavailable',
      baseUrl: base,
    );
  }

  /// Stores the validated loopback URL and ephemeral bearer token strictly in
  /// memory, verifying `GET /v1/health` and `POST /v1/rpc` (`status`).
  Future<CompanionHealth> connect({
    required String baseUrl,
    required String bearerToken,
  }) async {
    final canonical = validateLoopbackBaseUrl(baseUrl);
    final cleanToken = bearerToken.trim();
    if (cleanToken.isEmpty) {
      throw const DernBridgeException(
        'Enter the ephemeral bearer token printed by `dern-agent start --web-bridge`.',
        code: 'unauthorized',
      );
    }

    final health = await _verifyServer(canonical, cleanToken);
    _baseUrl = canonical;
    _bearerToken = cleanToken;

    try {
      final st = await _rpc(<String, dynamic>{'op': 'status'});
      _unlocked = st['unlocked'] as bool? ?? false;
      _activeDid = st['activeDid'] as String?;
      _activeLabel = st['activeLabel'] as String?;
      return health;
    } catch (e) {
      disconnect();
      rethrow;
    }
  }

  /// Wipes the in-memory bearer token and connection state.
  void disconnect() {
    _baseUrl = null;
    _bearerToken = null;
    _activeDid = null;
    _activeLabel = null;
    _unlocked = false;
  }

  Future<Map<String, dynamic>> _rpc(Map<String, dynamic> request) async {
    final base = _baseUrl;
    final token = _bearerToken;
    if (base == null || token == null) {
      throw const DernBridgeException(
        'Not connected to a local dern-agent companion bridge.',
        code: 'unauthorized',
      );
    }

    // The port may change hands after connect(): seal the request so only the
    // companion holding the token can read it, and accept only its reply.
    final listener = listenerOf(base);
    final requestNonce = Csprng.bytes(sealNonceBytes);
    final sealedRequest = await sealBody(
      bearerToken: token,
      aad: requestAad(listener),
      plaintext: utf8.encode(jsonEncode(request)),
      nonce: requestNonce,
    );

    final resp = await _http.post(
      Uri.parse('$base/v1/rpc'),
      headers: <String, String>{
        'Authorization': 'Bearer $token',
        'Content-Type': 'application/json',
        'Accept': 'application/json',
        'Cache-Control': 'no-store',
      },
      body: sealedRequest,
    );

    if (resp.statusCode == 401) {
      throw const DernBridgeException(
        'Companion bearer token rejected (HTTP 401). Check the token from dern-agent.',
        code: 'unauthorized',
      );
    }
    if (resp.statusCode == 403) {
      throw const DernBridgeException(
        'Companion rejected origin or host header (HTTP 403).',
        code: 'unauthorized',
      );
    }
    if (resp.statusCode >= 400) {
      throw DernBridgeException(
        'Companion HTTP ${resp.statusCode}: ${resp.body}',
        code: 'protocol',
      );
    }

    final reply = await openBody(
      bearerToken: token,
      body: resp.body,
      aad: responseAad(listener, requestNonce),
    );
    if (reply == null) {
      throw const DernBridgeException(
        'The local companion reply did not come from the agent holding the bearer token, so it was ignored. Restart dern-agent and reconnect.',
        code: 'unauthorized',
      );
    }
    final json = jsonDecode(utf8.decode(reply.plaintext)) as Map<String, dynamic>;
    final statusTag = json['status'] as String?;
    if (statusTag == 'error') {
      final code = json['code'] as String? ?? 'internal';
      final msg = json['message'] as String? ?? 'Companion RPC error.';
      throw DernBridgeException(
        msg,
        code: code,
        sessionExpired: msg.toLowerCase().contains('session expired'),
      );
    }
    return json;
  }

  DernBridgeException _unsupported(String feature) => DernBridgeException(
        '$feature is only available via the native Dern app or CLI.',
        code: 'unsupported',
        isUnsupportedInMode: true,
      );

  @override
  Future<DeviceStatus> status() async {
    if (!isConnected) return DeviceStatus.notSetUp;
    final st = await _rpc(<String, dynamic>{'op': 'status'});
    _unlocked = st['unlocked'] as bool? ?? false;
    _activeDid = st['activeDid'] as String?;
    _activeLabel = st['activeLabel'] as String?;
    return _unlocked ? DeviceStatus.unlocked : DeviceStatus.locked;
  }

  @override
  Future<UnlockMethod?> unlockMethod() async => UnlockMethod.passphrase;

  @override
  Future<AccountInfo> unlock(KeyringProtection protection) async {
    final methodPayload = protection.kind == UnlockMethod.passphrase
        ? <String, dynamic>{'kind': 'passphrase', 'passphrase': protection.passphrase ?? ''}
        : <String, dynamic>{'kind': 'systemProtector'};
    final st = await _rpc(<String, dynamic>{
      'op': 'unlock',
      'method': methodPayload,
    });
    _unlocked = st['unlocked'] as bool? ?? true;
    _activeDid = st['activeDid'] as String?;
    _activeLabel = st['activeLabel'] as String?;
    return AccountInfo(
      did: _activeDid ?? '',
      deviceId: 'companion',
      deviceName: _activeLabel ?? 'Web Companion',
    );
  }

  @override
  Future<void> lock() async {
    if (isConnected) {
      await _rpc(<String, dynamic>{'op': 'lock'});
    }
    _unlocked = false;
  }

  @override
  Future<AccountInfo> account() async {
    final st = await _rpc(<String, dynamic>{'op': 'status'});
    _activeDid = st['activeDid'] as String?;
    _activeLabel = st['activeLabel'] as String?;
    return AccountInfo(
      did: _activeDid ?? '',
      deviceId: 'companion',
      deviceName: _activeLabel ?? 'Web Companion',
    );
  }

  @override
  Future<List<AccountProfileSummary>> listAccounts() async {
    final res = await _rpc(<String, dynamic>{'op': 'listProfiles'});
    final list = res['profiles'] as List<dynamic>? ?? const <dynamic>[];
    return list
        .map((e) => AccountProfileSummary.fromJson(e as Map<String, dynamic>))
        .toList();
  }

  @override
  Future<AccountInfo> switchAccount(String did) async {
    await _rpc(<String, dynamic>{'op': 'switchProfile', 'did': did});
    return account();
  }

  @override
  Future<List<VaultSummary>> vaults() async {
    final res = await _rpc(<String, dynamic>{'op': 'listVaults'});
    final raw = res['vaults'] as List<dynamic>? ?? const <dynamic>[];
    return raw.map((e) {
      final m = e as Map<String, dynamic>;
      final ref = m['vault'] as String? ?? '';
      return VaultSummary(
        reference: ref,
        name: m['name'] as String? ?? 'Vault',
        owner: _ownerFromVaultRef(ref),
        itemCount: (m['itemCount'] as num?)?.toInt() ?? 0,
        role: m['role'] as String? ?? 'owner',
        epoch: (m['epoch'] as num?)?.toInt() ?? 1,
      );
    }).toList();
  }

  @override
  Future<List<VaultSummary>> cachedVaults() => vaults();

  @override
  Future<VaultSummary> syncVault(String vault) async {
    final all = await vaults();
    return all.firstWhere(
      (v) => v.reference == vault,
      orElse: () => VaultSummary(
        reference: vault,
        name: vault,
        owner: _ownerFromVaultRef(vault),
        itemCount: 0,
        role: 'owner',
      ),
    );
  }

  @override
  Future<List<SearchItemSummary>> searchItems(String query) async {
    final res = await _rpc(<String, dynamic>{
      'op': 'searchItems',
      'query': query,
      'include_archived': false,
      'include_trashed': false,
    });
    final list = res['items'] as List<dynamic>? ?? const <dynamic>[];
    return list
        .map((e) => SearchItemSummary.fromJson(e as Map<String, dynamic>))
        .toList();
  }

  @override
  Future<List<ItemSummary>> items(String vault) async {
    final res = await _rpc(<String, dynamic>{
      'op': 'searchItems',
      'vault': vault,
      'query': '',
      'include_archived': false,
      'include_trashed': false,
    });
    final list = res['items'] as List<dynamic>? ?? const <dynamic>[];
    return list
        .map((e) => ItemSummary.fromJson(e as Map<String, dynamic>))
        .toList();
  }

  @override
  Future<List<ItemSummary>> archivedItems(String vault) async {
    final res = await _rpc(<String, dynamic>{
      'op': 'searchItems',
      'vault': vault,
      'query': '',
      'include_archived': true,
      'include_trashed': false,
    });
    final list = res['items'] as List<dynamic>? ?? const <dynamic>[];
    return list
        .map((e) => ItemSummary.fromJson(e as Map<String, dynamic>))
        .where((i) => i.archived && !i.trashed)
        .toList();
  }

  @override
  Future<List<ItemSummary>> trashedItems(String vault) async {
    final res = await _rpc(<String, dynamic>{
      'op': 'searchItems',
      'vault': vault,
      'query': '',
      'include_archived': true,
      'include_trashed': true,
    });
    final list = res['items'] as List<dynamic>? ?? const <dynamic>[];
    return list
        .map((e) => ItemSummary.fromJson(e as Map<String, dynamic>))
        .where((i) => i.trashed)
        .toList();
  }

  @override
  Future<ItemDetail> item(String vault, String nameOrId) async {
    final res = await _rpc(<String, dynamic>{
      'op': 'getItem',
      'vault': vault,
      'name_or_id': nameOrId,
    });
    final storedMap = (res['fields'] as Map<String, dynamic>? ?? const <String, dynamic>{});
    final evalMap = (res['evaluated'] as Map<String, dynamic>? ?? const <String, dynamic>{});
    final fields = <ItemField>[
      for (final e in storedMap.entries)
        ItemField(key: e.key, value: e.value.toString(), derived: false),
      for (final e in evalMap.entries)
        if (!storedMap.containsKey(e.key))
          ItemField(key: e.key, value: e.value.toString(), derived: true),
    ];
    return ItemDetail(
      itemId: res['itemId'] as String? ?? '',
      name: res['name'] as String? ?? nameOrId,
      kind: res['kind'] as String? ?? '#Secret',
      vault: res['vault'] as String? ?? vault,
      version: (res['version'] as num?)?.toInt() ?? 1,
      fields: fields,
      notes: res['notes'] as String?,
      needsRotation: res['needsRotation'] as bool? ?? false,
      tags: (res['tags'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
      favorite: res['favorite'] as bool? ?? false,
      archived: res['archived'] as bool? ?? false,
      urls: (res['urls'] as List<dynamic>? ?? const <dynamic>[])
          .map((u) => UrlBindingEntry.fromJson(u as Map<String, dynamic>))
          .toList(),
      sections: (res['sections'] as List<dynamic>? ?? const <dynamic>[])
          .map((s) => CustomSectionEntry.fromJson(s as Map<String, dynamic>))
          .toList(),
    );
  }

  @override
  Future<List<ItemTypeInfo>> itemTypes(String vault) async => coreItemTemplates;

  @override
  Future<ItemDetail> putRichItem(String vault, RichItemInput input) async {
    final fieldsMap = <String, String>{
      for (final f in input.fields)
        if (!f.derived && f.value.isNotEmpty) f.key: f.value,
    };
    final res = await _rpc(<String, dynamic>{
      'op': 'putItem',
      'vault': vault,
      'item': <String, dynamic>{
        'name': input.name,
        'kind': input.kind,
        'fields': fieldsMap,
        if (input.notes != null) 'notes': input.notes,
        'tags': input.tags,
        'favorite': input.favorite,
        'archived': input.archived,
        'urls': input.urls.map((u) => u.toJson()).toList(),
        'sections': input.sections.map((s) => s.toJson()).toList(),
      },
    });
    final savedId = res['item_id'] as String? ?? input.name;
    return item(vault, savedId);
  }

  @override
  Future<List<PasskeySummary>> listPasskeys({String? vault, String? rpId}) async {
    final hits = await searchItems('');
    return hits
        .where((h) => h.kind == '#Passkey')
        .map(
          (h) => PasskeySummary(
            vault: h.vault,
            vaultName: h.vaultName,
            itemId: h.itemId,
            itemName: h.name,
            rpId: h.urls.isNotEmpty ? h.urls.first : 'passkey.local',
            credentialIdB64: h.itemId,
            userHandleB64: '',
            userName: h.name,
            algorithm: -7,
            signCount: 0,
          ),
        )
        .toList();
  }

  @override
  Future<PasskeySummary> createPasskey(PasskeyCreateParams params) async {
    final res = await _rpc(<String, dynamic>{
      'op': 'createPasskey',
      'vault': params.vault,
      'request': <String, dynamic>{
        'rpId': params.rpId,
        if (params.rpName != null) 'rpName': params.rpName,
        'userName': params.userName,
        if (params.userDisplayName != null) 'userDisplayName': params.userDisplayName,
        'userHandleB64': Csprng.base64Url(16),
        'challengeB64': Csprng.base64Url(32),
        'origin': 'https://${params.rpId}',
        'alg': params.algorithm,
        if (params.attachToLogin != null) 'targetLoginName': params.attachToLogin,
      },
    });
    return PasskeySummary(
      vault: res['vault'] as String? ?? params.vault,
      vaultName: params.vault,
      itemId: res['itemId'] as String? ?? '',
      itemName: params.rpId,
      rpId: res['rpId'] as String? ?? params.rpId,
      rpName: params.rpName,
      credentialIdB64: res['credentialIdB64'] as String? ?? '',
      userHandleB64: '',
      userName: params.userName,
      userDisplayName: params.userDisplayName,
      algorithm: (res['alg'] as num?)?.toInt() ?? params.algorithm,
      signCount: 0,
    );
  }

  @override
  Future<GeneratedSecretInfo> generateSecret(
    GeneratorParams params, {
    String? domain,
    bool recordInHistory = true,
  }) async =>
      SecretGenerator.generate(params);

  @override
  Future<GeneratorStrengthInfo> measureSecretStrength(String secret) async =>
      SecretGenerator.measureStrength(secret);

  @override
  Future<ShamirSplitResult> splitShamirShares({
    required String secret,
    required int threshold,
    required int total,
    List<String> recipientDids = const <String>[],
  }) async =>
      ShamirSharing.splitSecret(
        secret: secret,
        threshold: threshold,
        total: total,
        recipientDids: recipientDids,
      );

  @override
  Future<ShamirCombineResult> combineShamirShares(List<String> encodedShares) async =>
      ShamirSharing.combineShares(encodedShares);

  // Operations delegated to native mobile FFI or CLI when running in Web Companion mode.
  @override
  Future<AccountInfo> createWithPasskeys({
    required String handle,
    required int count,
    required String deviceName,
    required KeyringProtection protection,
  }) async =>
      throw _unsupported('Passkey enrolment');
  @override
  Future<AccountInfo> pair({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
    String? ticket,
  }) async =>
      throw _unsupported('Device pairing');

  @override
  Future<AccountInfo> recoverWithPasskey({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
  }) async =>
      throw _unsupported('Account recovery');
  @override
  Future<void> changeProtection(KeyringProtection protection, {String? currentPassphrase}) async =>
      throw _unsupported('Changing keyring protection');

  void Function(String? url)? _pendingSignInListener;

  @override
  void setPendingSignInListener(void Function(String? url)? listener) {
    _pendingSignInListener = listener;
  }

  @override
  Future<void> submitOAuthCallback(String callbackUrl) async {
    throw const DernBridgeException('No browser OAuth sign-in is waiting for a callback.');
  }

  @override
  Future<void> cancelPendingOAuth() async {
    _pendingSignInListener?.call(null);
  }

  @override
  Future<void> openSignInUrl(String url) async {}

  @override
  Future<void> reauthorize() async => throw _unsupported('OAuth re-authorisation');

  @override
  Future<String> trustAnchor() async => _activeDid ?? '';

  @override
  Future<PdsPurgePlan> previewPurgePds() async => throw _unsupported('PDS purge');

  @override
  Future<PdsPurgeSummary> purgePdsAndReset(String confirmDid, {String? reauthPassphrase}) async =>
      throw _unsupported('PDS purge');

  @override
  Future<PdsPurgePlan> previewPurgePdsWithSignIn(String handle) async =>
      throw _unsupported('PDS purge');

  @override
  Future<PdsPurgeSummary> purgePdsWithSignIn({
    required String handle,
    required String confirmDid,
  }) async =>
      throw _unsupported('PDS purge');

  @override
  Future<VaultSummary> createVault({required String name, required bool personal}) async =>
      throw _unsupported('Creating vaults');

  @override
  Future<void> deleteItem(String vault, String name) async =>
      throw _unsupported('Deleting items');

  @override
  Future<void> trashItem(String vault, String nameOrId) async =>
      throw _unsupported('Trashing items');

  @override
  Future<void> restoreTrashedItem(String vault, String nameOrId) async =>
      throw _unsupported('Restoring trashed items');

  @override
  Future<void> purgeTrashedItem(String vault, String nameOrId) async =>
      throw _unsupported('Purging trashed items');

  @override
  Future<void> setItemFavorite(String vault, String nameOrId, bool favorite) async =>
      throw _unsupported('Updating favourite state');

  @override
  Future<void> setItemArchived(String vault, String nameOrId, bool archived) async =>
      throw _unsupported('Updating archived state');

  @override
  Future<List<ItemHistoryVersion>> itemHistory(String vault, String nameOrId) async =>
      const <ItemHistoryVersion>[];

  @override
  Future<List<ItemVersionDiffEntry>> itemVersionDiff(
    String vault,
    String nameOrId,
    int fromVersion,
    int toVersion,
  ) async =>
      const <ItemVersionDiffEntry>[];

  @override
  Future<ItemDetail> restoreItemVersion(String vault, String nameOrId, int version) async =>
      throw _unsupported('Restoring item versions');

  @override
  Future<AttachmentSummary> uploadAttachment(
    String vault,
    String nameOrId,
    String filename,
    String mimeType,
    Uint8List data,
  ) async =>
      throw _unsupported('Uploading attachments');

  @override
  Future<Uint8List> downloadAttachment(String vault, String nameOrId, String blobId) async =>
      throw _unsupported('Downloading attachments');

  @override
  Future<void> deleteAttachment(String vault, String nameOrId, String blobId) async =>
      throw _unsupported('Deleting attachments');

  @override
  Future<List<PendingWriteSummary>> pendingWrites({String? vault}) async =>
      const <PendingWriteSummary>[];

  @override
  Future<PendingWriteSummary> queueOfflineWrite({
    required String vault,
    String? itemId,
    required String opKind,
    RichItemInput? item,
  }) async =>
      throw _unsupported('Offline write queuing');

  @override
  Future<OutboxFlushSummary> flushOutbox({String? vault}) async =>
      const OutboxFlushSummary(syncedCount: 0, conflictCount: 0, deferredCount: 0);

  @override
  Future<void> dropPendingWrite(String writeId) async {}

  @override
  Future<void> resolveOutboxConflict(String writeId, bool keepLocal) async {}

  @override
  Future<List<VaultConflictEntry>> vaultConflicts(String vault) async =>
      const <VaultConflictEntry>[];

  @override
  Future<void> resolveVaultConflict(String vault, String itemId, String branchDigestHex) async {}

  @override
  Future<void> deletePasskey(String vault, String itemNameOrId, {String? credentialIdB64}) async =>
      throw _unsupported('Deleting passkeys');

  @override
  Future<String> exportPasskeysCxf({String? vault, required ExportAuthorization auth}) async =>
      throw _unsupported('CXF passkey export');

  @override
  Future<List<PasskeySummary>> importPasskeysCxf(String vault, String cxfJson) async =>
      throw _unsupported('CXF passkey import');

  @override
  Future<WatchtowerReportInfo> runWatchtower({
    bool checkBreaches = true,
    bool includeArchived = false,
  }) async =>
      throw _unsupported('Watchtower audit');

  @override
  Future<void> dismissWatchtowerAlert(String dismissalId, {required bool dismiss}) async {}

  @override
  Future<List<GeneratorHistoryInfo>> generatorHistory({int? limit}) async =>
      const <GeneratorHistoryInfo>[];

  @override
  Future<void> clearGeneratorHistory() async {}

  @override
  Future<ImportPreviewInfo> previewImport({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    Uint8List? keyfileBytes,
    String? defaultVaultName,
  }) async =>
      throw _unsupported('Migration import');

  @override
  Future<ImportApplyResult> applyImport({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    Uint8List? keyfileBytes,
    String? defaultVaultName,
    ImportDuplicatePolicy duplicatePolicy = ImportDuplicatePolicy.createConflictCopy,
    bool sharedNewVaults = false,
    bool continueOnItemError = true,
  }) async =>
      throw _unsupported('Migration import');

  @override
  Future<Uint8List> exportDernBackup(String backupPassword, {String? reauthPassphrase}) async =>
      throw _unsupported('Encrypted backup export');

  @override
  Future<DernBackupHeaderInfo> inspectDernBackup(Uint8List backupBytes) async =>
      throw _unsupported('Encrypted backup inspection');

  @override
  Future<ImportApplyResult> restoreDernBackup({
    required Uint8List backupBytes,
    required String backupPassword,
    ImportDuplicatePolicy duplicatePolicy = ImportDuplicatePolicy.createConflictCopy,
    bool sharedNewVaults = false,
  }) async =>
      throw _unsupported('Encrypted backup restore');

  @override
  Future<PlaintextExportResult> exportPlaintextAuthorized({
    required ExportFormatKind format,
    required ExportAuthorization auth,
    bool exactCsv = false,
  }) async =>
      throw _unsupported('Plaintext export');

  @override
  Future<List<DeviceSummary>> devices() async => const <DeviceSummary>[];

  @override
  Future<RevokePreview> previewRevokeDevice(String deviceId) async =>
      throw _unsupported('Device revocation');

  @override
  Future<RecoveryPasskeys> recoveryPasskeys() async =>
      throw UnsupportedError('Use a native device for account recovery.');

  @override
  Future<RecoveryPasskeyResult> manageRecoveryPasskey(
    RecoveryAction action, String revision, {String? target}
  ) async => throw UnsupportedError('Use a native device for account recovery.');

  @override
  Future<List<String>> replacePasskeys(int count) async {
    throw UnsupportedError('Use a native device for account recovery.');
  }

  @override
  Future<RevokeDeviceResult> revokeDeviceWithPasskey({
    required String deviceId,
  }) async =>
      throw _unsupported('Device revocation');

  @override
  Future<PairingSessionInfo> startAddDevice({String? ticket}) async =>
      throw _unsupported('Device pairing');

  @override
  Future<PairingSessionInfo?> pollAddDevice() async =>
      throw _unsupported('Device pairing');

  @override
  Future<DeviceSummary> approveAddDevice(PairingSessionInfo session, bool approve) async =>
      throw _unsupported('Device pairing');

  @override
  Future<void> cancelAddDevice() async {}

  @override
  Future<AccountCheck> checkAccount(String handleOrDid) async =>
      throw _unsupported('Account anchor check');

  @override
  Future<AccountCheck> checkVaultOwner(String reference) async =>
      throw _unsupported('Account anchor check');

  @override
  Future<void> confirmAccount(String did, String fingerprint) async =>
      throw _unsupported('Account anchor confirmation');

  @override
  Future<ShareInvite> shareVault({
    required String vault,
    required String did,
    required String role,
    int? expiresInSeconds,
  }) async =>
      throw _unsupported('Vault sharing');

  @override
  Future<ShareInvite> shareItem({
    required String vault,
    required String name,
    required String did,
    required String role,
    int? expiresInSeconds,
  }) async =>
      throw _unsupported('Item sharing');

  @override
  Future<VaultSummary> joinVault({required String reference, String? fingerprint}) async =>
      throw _unsupported('Joining shared vaults');

  @override
  Future<List<MemberInfo>> members(String vault) async => const <MemberInfo>[];

  @override
  Future<int> unshareVault(String vault, String did) async =>
      throw _unsupported('Unsharing vaults');

  @override
  Future<int> rotateVault(String vault) async =>
      throw _unsupported('Rotating vault keys');

  @override
  Future<List<String>> sweepVault(String vault) async =>
      throw _unsupported('Sweeping expired vault grants');

  @override
  Future<TravelModeState> travelModeState() async =>
      const TravelModeState(enabled: false, safeVaults: <String>{}, updatedAt: 0);

  @override
  Future<TravelModeState> setVaultSafeForTravel(String vault, {required bool safe}) async =>
      throw _unsupported('Travel Mode');

  @override
  Future<TravelPurgeReport> enableTravelMode() async =>
      throw _unsupported('Travel Mode');

  @override
  Future<TravelDisableReport> disableTravelMode() async =>
      throw _unsupported('Travel Mode');

  @override
  Future<AuditChainInfo> auditLog(String vault) async =>
      throw _unsupported('Team audit log');

  @override
  Future<AuditEntryInfo> appendAuditEvent({
    required String vault,
    required AuditActionKind action,
    String? target,
    Map<String, String> metadata = const <String, String>{},
  }) async =>
      throw _unsupported('Team audit log');

  static String _ownerFromVaultRef(String ref) {
    final parts = ref.split('/');
    return parts.length >= 2 ? parts[1] : '';
  }
}
