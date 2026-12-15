import 'dart:convert';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../security/generator.dart';
import '../security/security_controller.dart';
import '../security/shamir.dart';
import 'dern_bridge.dart';
import 'item_templates.dart';
import 'models.dart';
import 'web_file_picker.dart';

/// Status of an installed verified Chrome channel for third-party Android Autofill.
class ChromeAutofillChannel {
  const ChromeAutofillChannel({
    required this.packageName,
    required this.displayName,
    required this.mode,
  });

  factory ChromeAutofillChannel.fromMap(Map<dynamic, dynamic> map) =>
      ChromeAutofillChannel(
        packageName: map['packageName'] as String? ?? '',
        displayName: map['displayName'] as String? ?? 'Chrome',
        mode: map['mode'] as String? ?? 'unknown',
      );

  final String packageName;
  final String displayName;
  final String mode;

  bool get isEnabled => mode == 'enabled';
  bool get isDisabled => mode == 'disabled';

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ChromeAutofillChannel &&
          packageName == other.packageName &&
          displayName == other.displayName &&
          mode == other.mode;

  @override
  int get hashCode => Object.hash(packageName, displayName, mode);
}

/// Native Android & iOS [MethodChannel] bridge communicating with
/// `DernBridgePlugin.kt` and `DernBridgePlugin.swift` over
/// `academy.rawkode.dern/bridge`.
class MethodChannelBridge implements DernBridge {
  MethodChannelBridge({
    MethodChannel? channel,
  }) : _channel = channel ?? const MethodChannel(channelName) {
    _channel.setMethodCallHandler(_handleHostCall);
  }

  static const String channelName = 'academy.rawkode.dern/bridge';

  final MethodChannel _channel;
  void Function()? onVaultSync;
  void Function(String? url)? _pendingSignInListener;

  @override
  BackendMode get mode => BackendMode.nativeMethodChannel;

  /// Returns a [ClipboardPort] that delegates sensitive copies to native
  /// `ClipboardHelper` (`EXTRA_IS_SENSITIVE` + alarm) on Android and
  /// `UIPasteboard.withExpiration` (`localOnly: true`) on iOS.
  ClipboardPort get nativeClipboardPort => _NativeClipboardPort(_channel);

  @override
  void setPendingSignInListener(void Function(String? url)? listener) {
    _pendingSignInListener = listener;
  }

  Future<dynamic> _handleHostCall(MethodCall call) async {
    switch (call.method) {
      case 'onVaultSync':
        onVaultSync?.call();
        return null;
      case 'onSignInPending':
        final args = call.arguments;
        if (args is Map<dynamic, dynamic>) {
          final url = args['url'];
          if (url is String && url.isNotEmpty) {
            _pendingSignInListener?.call(url);
          }
        }
        return null;
      case 'onSignInFinished':
        _pendingSignInListener?.call(null);
        return null;
      default:
        return null;
    }
  }

  Future<T> _invoke<T>(String method, [Map<String, dynamic>? args]) async {
    try {
      final result = await _channel.invokeMethod<T>(method, args);
      if (result == null && null is! T) {
        throw DernBridgeException('Null response from native channel for $method.');
      }
      return result as T;
    } on PlatformException catch (e) {
      final msg = e.message ?? e.code;
      final lower = msg.toLowerCase();
      throw DernBridgeException(
        msg,
        code: e.code,
        sessionExpired: e.code == 'SESSION_EXPIRED' || lower.contains('session expired'),
        isOffline: lower.contains('offline') || lower.contains('network'),
        isUnsupportedInMode: e.code == 'UNIMPLEMENTED' || e.code == 'UNSUPPORTED',
      );
    } on MissingPluginException {
      throw const DernBridgeException(
        'Native Dern UniFFI plugin is not registered on this host.',
        code: 'UNIMPLEMENTED',
        isUnsupportedInMode: true,
      );
    }
  }

  Future<Map<String, dynamic>> _invokeMap(String method, [Map<String, dynamic>? args]) async {
    final raw = await _invoke<Map<dynamic, dynamic>>(method, args);
    return _deepCastMap(raw);
  }

  Future<Map<String, dynamic>?> _invokeNullableMap(
    String method, [
    Map<String, dynamic>? args,
  ]) async {
    try {
      final raw = await _channel.invokeMethod<dynamic>(method, args);
      if (raw is Map<dynamic, dynamic>) {
        return _deepCastMap(raw);
      }
      return null;
    } on PlatformException catch (e) {
      final msg = e.message ?? e.code;
      final lower = msg.toLowerCase();
      throw DernBridgeException(
        msg,
        code: e.code,
        sessionExpired: e.code == 'SESSION_EXPIRED' || lower.contains('session expired'),
        isOffline: lower.contains('offline') || lower.contains('network'),
        isUnsupportedInMode: e.code == 'UNIMPLEMENTED' || e.code == 'UNSUPPORTED',
      );
    } on MissingPluginException {
      throw const DernBridgeException(
        'Native Dern UniFFI plugin is not registered on this host.',
        code: 'UNIMPLEMENTED',
        isUnsupportedInMode: true,
      );
    }
  }

  Future<List<Map<String, dynamic>>> _invokeList(String method, [Map<String, dynamic>? args]) async {
    final raw = await _invoke<List<dynamic>>(method, args);
    return raw.map((e) => _deepCastMap(e as Map<dynamic, dynamic>)).toList();
  }

  static Map<String, dynamic> _deepCastMap(Map<dynamic, dynamic> src) {
    return src.map<String, dynamic>(
      (k, v) => MapEntry<String, dynamic>(k.toString(), _deepCastValue(v)),
    );
  }

  static dynamic _deepCastValue(dynamic v) {
    if (v is Map) return _deepCastMap(v);
    if (v is List) return v.map(_deepCastValue).toList();
    return v;
  }

  @override
  Future<DeviceStatus> status() async {
    final raw = await _invoke<String>('status');
    return switch (raw) {
      'unlocked' => DeviceStatus.unlocked,
      'locked' => DeviceStatus.locked,
      _ => DeviceStatus.notSetUp,
    };
  }

  @override
  Future<UnlockMethod?> unlockMethod() async {
    final raw = await _invoke<String?>('unlockMethod');
    return switch (raw) {
      'passphrase' => UnlockMethod.passphrase,
      'deviceKey' => UnlockMethod.deviceKey,
      _ => null,
    };
  }

  @override
  Future<AccountInfo> createWithPasskeys({
    required String handle,
    required int count,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    final m = await _invokeMap('createWithPasskeys', <String, dynamic>{
      'handle': handle,
      'count': count,
      'deviceName': deviceName,
      'protection': protection.toJson(),
    });
    return AccountInfo.fromJson(m);
  }

  @override
  Future<AccountInfo> pair({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
    String? ticket,
  }) async {
    final m = await _invokeMap('pair', <String, dynamic>{
      'handle': handle,
      'deviceName': deviceName,
      'protection': protection.toJson(),
      'ticket': ?ticket,
    });
    return AccountInfo.fromJson(m);
  }

  @override
  Future<AccountInfo> recoverWithPasskey({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    final m = await _invokeMap('recoverWithPasskey', <String, dynamic>{
      'handle': handle,
      'deviceName': deviceName,
      'protection': protection.toJson(),
    });
    return AccountInfo.fromJson(m);
  }

  @override
  Future<AccountInfo> unlock(KeyringProtection protection) async {
    final m = await _invokeMap('unlock', <String, dynamic>{
      'protection': protection.toJson(),
    });
    return AccountInfo.fromJson(m);
  }

  @override
  Future<void> lock() => _invoke<void>('lock');

  @override
  Future<void> changeProtection(KeyringProtection protection, {String? currentPassphrase}) =>
      _invoke<void>('changeProtection', <String, dynamic>{
        'protection': protection.toJson(),
        'current': <String, dynamic>{'reauthPassphrase': ?currentPassphrase},
      });

  @override
  Future<void> reauthorize() => _invoke<void>('reauthorize');

  @override
  Future<void> submitOAuthCallback(String callbackUrl) => _invoke<void>(
        'submitOAuthCallback',
        <String, dynamic>{'url': callbackUrl},
      );

  @override
  Future<void> cancelPendingOAuth() => _invoke<void>('cancelPendingOAuth');

  @override
  Future<void> openSignInUrl(String url) => _invoke<void>(
        'openSignInUrl',
        <String, dynamic>{'url': url},
      );

  @override
  Future<AccountInfo> account() async => AccountInfo.fromJson(await _invokeMap('account'));

  @override
  Future<List<AccountProfileSummary>> listAccounts() async {
    final list = await _invokeList('listAccounts');
    return list.map(AccountProfileSummary.fromJson).toList();
  }

  @override
  Future<AccountInfo> switchAccount(String did) async => AccountInfo.fromJson(
        await _invokeMap('switchAccount', <String, dynamic>{'did': did}),
      );

  @override
  Future<String> trustAnchor() => _invoke<String>('trustAnchor');

  @override
  Future<PdsPurgePlan> previewPurgePds() async =>
      PdsPurgePlan.fromJson(await _invokeMap('previewPurgePds'));

  @override
  Future<PdsPurgeSummary> purgePdsAndReset(String confirmDid, {String? reauthPassphrase}) async =>
      PdsPurgeSummary.fromJson(
        await _invokeMap('purgePdsAndReset', <String, dynamic>{
          'confirmDid': confirmDid,
          'auth': <String, dynamic>{'reauthPassphrase': ?reauthPassphrase},
        }),
      );

  @override
  Future<PdsPurgePlan> previewPurgePdsWithSignIn(String handle) async =>
      PdsPurgePlan.fromJson(
        await _invokeMap('previewPurgePdsWithSignIn', <String, dynamic>{'handle': handle}),
      );

  @override
  Future<PdsPurgeSummary> purgePdsWithSignIn({
    required String handle,
    required String confirmDid,
  }) async =>
      PdsPurgeSummary.fromJson(
        await _invokeMap('purgePdsWithSignIn', <String, dynamic>{
          'handle': handle,
          'confirmDid': confirmDid,
        }),
      );

  @override
  Future<List<VaultSummary>> vaults() async {
    final list = await _invokeList('vaults');
    return list.map(VaultSummary.fromJson).toList();
  }

  @override
  Future<List<VaultSummary>> cachedVaults() async {
    final list = await _invokeList('cachedVaults');
    return list.map(VaultSummary.fromJson).toList();
  }

  @override
  Future<VaultSummary> syncVault(String vault) async => VaultSummary.fromJson(
        await _invokeMap('syncVault', <String, dynamic>{'vault': vault}),
      );

  @override
  Future<VaultSummary> createVault({required String name, required bool personal}) async =>
      VaultSummary.fromJson(
        await _invokeMap('createVault', <String, dynamic>{'name': name, 'personal': personal}),
      );

  @override
  Future<List<ItemSummary>> items(String vault) async {
    final list = await _invokeList('items', <String, dynamic>{'vault': vault});
    return list.map(ItemSummary.fromJson).toList();
  }

  @override
  Future<List<ItemSummary>> archivedItems(String vault) async {
    final list = await _invokeList('archivedItems', <String, dynamic>{'vault': vault});
    return list.map(ItemSummary.fromJson).toList();
  }

  @override
  Future<List<ItemSummary>> trashedItems(String vault) async {
    final list = await _invokeList('trashedItems', <String, dynamic>{'vault': vault});
    return list.map(ItemSummary.fromJson).toList();
  }

  @override
  Future<List<SearchItemSummary>> searchItems(String query) async {
    final list = await _invokeList('searchItems', <String, dynamic>{'query': query});
    return list.map(SearchItemSummary.fromJson).toList();
  }

  @override
  Future<ItemDetail> item(String vault, String nameOrId) async => ItemDetail.fromJson(
        await _invokeMap('item', <String, dynamic>{'vault': vault, 'nameOrId': nameOrId}),
      );

  @override
  Future<List<ItemTypeInfo>> itemTypes(String vault) async {
    final list = await _invokeList('itemTypes', <String, dynamic>{'vault': vault});
    if (list.isEmpty) return coreItemTemplates;
    return list
        .map(
          (m) => ItemTypeInfo(
            kind: m['kind'] as String? ?? '#Secret',
            description: m['description'] as String? ?? '',
            open: m['open'] as bool? ?? false,
            fields: (m['fields'] as List<dynamic>? ?? const <dynamic>[])
                .map(
                  (f) => FieldSpec(
                    key: (f as Map<String, dynamic>)['key'] as String? ?? '',
                    required: f['required'] as bool? ?? false,
                    secret: f['secret'] as bool? ?? false,
                    multiline: f['multiline'] as bool? ?? false,
                    hint: f['hint'] as String?,
                    tier: FieldTier.fromWire(f['tier'] as String?),
                  ),
                )
                .toList(),
          ),
        )
        .toList();
  }

  @override
  Future<ItemDetail> putRichItem(String vault, RichItemInput input) async => ItemDetail.fromJson(
        await _invokeMap('putRichItem', <String, dynamic>{
          'vault': vault,
          'input': input.toJson(),
        }),
      );

  @override
  Future<void> deleteItem(String vault, String name) =>
      _invoke<void>('deleteItem', <String, dynamic>{'vault': vault, 'name': name});

  @override
  Future<void> trashItem(String vault, String nameOrId) =>
      _invoke<void>('trashItem', <String, dynamic>{'vault': vault, 'nameOrId': nameOrId});

  @override
  Future<void> restoreTrashedItem(String vault, String nameOrId) =>
      _invoke<void>('restoreTrashedItem', <String, dynamic>{'vault': vault, 'nameOrId': nameOrId});

  @override
  Future<void> purgeTrashedItem(String vault, String nameOrId) =>
      _invoke<void>('purgeTrashedItem', <String, dynamic>{'vault': vault, 'nameOrId': nameOrId});

  @override
  Future<void> setItemFavorite(String vault, String nameOrId, bool favorite) => _invoke<void>(
        'setItemFavorite',
        <String, dynamic>{'vault': vault, 'nameOrId': nameOrId, 'favorite': favorite},
      );

  @override
  Future<void> setItemArchived(String vault, String nameOrId, bool archived) => _invoke<void>(
        'setItemArchived',
        <String, dynamic>{'vault': vault, 'nameOrId': nameOrId, 'archived': archived},
      );

  @override
  Future<List<ItemHistoryVersion>> itemHistory(String vault, String nameOrId) async {
    final list = await _invokeList('itemHistory', <String, dynamic>{
      'vault': vault,
      'nameOrId': nameOrId,
    });
    return list
        .map(
          (m) => ItemHistoryVersion(
            version: (m['version'] as num?)?.toInt() ?? 1,
            authorDid: m['authorDid'] as String? ?? '',
            authorDevice: m['authorDevice'] as String? ?? '',
            updatedAt: (m['updatedAt'] as num?)?.toInt() ?? 0,
            name: m['name'] as String? ?? '',
            kind: m['kind'] as String? ?? '#Secret',
            fields: (m['fields'] as List<dynamic>? ?? const <dynamic>[])
                .map((e) => ItemField.fromJson(e as Map<String, dynamic>))
                .toList(),
            notes: m['notes'] as String?,
            tags: (m['tags'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
            favorite: m['favorite'] as bool? ?? false,
            archived: m['archived'] as bool? ?? false,
            trashed: m['trashed'] as bool? ?? false,
            deleted: m['deleted'] as bool? ?? false,
          ),
        )
        .toList();
  }

  @override
  Future<List<ItemVersionDiffEntry>> itemVersionDiff(
    String vault,
    String nameOrId,
    int fromVersion,
    int toVersion,
  ) async {
    final list = await _invokeList('itemVersionDiff', <String, dynamic>{
      'vault': vault,
      'nameOrId': nameOrId,
      'fromVersion': fromVersion,
      'toVersion': toVersion,
    });
    return list
        .map(
          (m) => ItemVersionDiffEntry(
            key: m['key'] as String? ?? '',
            change: m['change'] as String? ?? 'changed',
            oldValue: m['oldValue'] as String?,
            newValue: m['newValue'] as String?,
            secret: m['secret'] as bool? ?? false,
          ),
        )
        .toList();
  }

  @override
  Future<ItemDetail> restoreItemVersion(String vault, String nameOrId, int version) async =>
      ItemDetail.fromJson(
        await _invokeMap('restoreItemVersion', <String, dynamic>{
          'vault': vault,
          'nameOrId': nameOrId,
          'version': version,
        }),
      );

  @override
  Future<AttachmentSummary> uploadAttachment(
    String vault,
    String nameOrId,
    String filename,
    String mimeType,
    Uint8List data,
  ) async =>
      AttachmentSummary.fromJson(
        await _invokeMap('uploadAttachment', <String, dynamic>{
          'vault': vault,
          'nameOrId': nameOrId,
          'filename': filename,
          'mimeType': mimeType,
          'data': data,
        }),
      );

  @override
  Future<Uint8List> downloadAttachment(String vault, String nameOrId, String blobId) =>
      _invoke<Uint8List>('downloadAttachment', <String, dynamic>{
        'vault': vault,
        'nameOrId': nameOrId,
        'blobId': blobId,
      });

  @override
  Future<void> deleteAttachment(String vault, String nameOrId, String blobId) =>
      _invoke<void>('deleteAttachment', <String, dynamic>{
        'vault': vault,
        'nameOrId': nameOrId,
        'blobId': blobId,
      });

  @override
  Future<List<PendingWriteSummary>> pendingWrites({String? vault}) async {
    final list = await _invokeList('pendingWrites', <String, dynamic>{
      'vault': ?vault,
    });
    return list
        .map(
          (m) => PendingWriteSummary(
            id: m['id'] as String? ?? '',
            vault: m['vault'] as String? ?? '',
            vaultName: m['vaultName'] as String? ?? '',
            itemId: m['itemId'] as String? ?? '',
            itemName: m['itemName'] as String? ?? '',
            opKind: m['opKind'] as String? ?? 'upsert',
            baseVersion: (m['baseVersion'] as num?)?.toInt(),
            createdAt: (m['createdAt'] as num?)?.toInt() ?? 0,
            conflict: m['conflict'] as String?,
          ),
        )
        .toList();
  }

  @override
  Future<PendingWriteSummary> queueOfflineWrite({
    required String vault,
    String? itemId,
    required String opKind,
    RichItemInput? item,
  }) async {
    final m = await _invokeMap('queueOfflineWrite', <String, dynamic>{
      'vault': vault,
      'itemId': ?itemId,
      'opKind': opKind,
      if (item != null) 'item': item.toJson(),
    });
    return PendingWriteSummary(
      id: m['id'] as String? ?? '',
      vault: m['vault'] as String? ?? vault,
      vaultName: m['vaultName'] as String? ?? vault,
      itemId: m['itemId'] as String? ?? '',
      itemName: m['itemName'] as String? ?? '',
      opKind: m['opKind'] as String? ?? opKind,
      baseVersion: (m['baseVersion'] as num?)?.toInt(),
      createdAt: (m['createdAt'] as num?)?.toInt() ?? 0,
      conflict: m['conflict'] as String?,
    );
  }

  @override
  Future<OutboxFlushSummary> flushOutbox({String? vault}) async {
    final m = await _invokeMap('flushOutbox', <String, dynamic>{
      'vault': ?vault,
    });
    return OutboxFlushSummary(
      syncedCount: (m['syncedCount'] as num?)?.toInt() ?? 0,
      conflictCount: (m['conflictCount'] as num?)?.toInt() ?? 0,
      deferredCount: (m['deferredCount'] as num?)?.toInt() ?? 0,
      deferredReasons:
          (m['deferredReasons'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
    );
  }

  @override
  Future<void> dropPendingWrite(String writeId) =>
      _invoke<void>('dropPendingWrite', <String, dynamic>{'writeId': writeId});

  @override
  Future<void> resolveOutboxConflict(String writeId, bool keepLocal) =>
      _invoke<void>('resolveOutboxConflict', <String, dynamic>{
        'writeId': writeId,
        'keepLocal': keepLocal,
      });

  @override
  Future<List<VaultConflictEntry>> vaultConflicts(String vault) async {
    final list = await _invokeList('vaultConflicts', <String, dynamic>{'vault': vault});
    return list
        .map(
          (m) => VaultConflictEntry(
            vault: m['vault'] as String? ?? vault,
            itemId: m['itemId'] as String? ?? '',
            itemName: m['itemName'] as String? ?? '',
            branches: (m['branches'] as List<dynamic>? ?? const <dynamic>[])
                .map((b) {
                  final bm = b as Map<String, dynamic>;
                  return ConflictBranch(
                    digestHex: bm['digestHex'] as String? ?? '',
                    version: (bm['version'] as num?)?.toInt() ?? 1,
                    authorDid: bm['authorDid'] as String? ?? '',
                    authorDevice: bm['authorDevice'] as String? ?? '',
                    updatedAt: (bm['updatedAt'] as num?)?.toInt() ?? 0,
                    name: bm['name'] as String? ?? '',
                    fields: (bm['fields'] as List<dynamic>? ?? const <dynamic>[])
                        .map((e) => ItemField.fromJson(e as Map<String, dynamic>))
                        .toList(),
                    notes: bm['notes'] as String?,
                    isWinner: bm['isWinner'] as bool? ?? false,
                  );
                })
                .toList(),
          ),
        )
        .toList();
  }

  @override
  Future<void> resolveVaultConflict(String vault, String itemId, String branchDigestHex) =>
      _invoke<void>('resolveVaultConflict', <String, dynamic>{
        'vault': vault,
        'itemId': itemId,
        'branchDigestHex': branchDigestHex,
      });

  @override
  Future<List<PasskeySummary>> listPasskeys({String? vault, String? rpId}) async {
    final list = await _invokeList('listPasskeys', <String, dynamic>{
      'vault': ?vault,
      'rpId': ?rpId,
    });
    return list.map(_parsePasskeySummary).toList();
  }

  @override
  Future<PasskeySummary> createPasskey(PasskeyCreateParams params) async {
    final m = await _invokeMap('createPasskey', <String, dynamic>{
      'vault': params.vault,
      'rpId': params.rpId,
      'rpName': ?params.rpName,
      'userName': params.userName,
      'userDisplayName': ?params.userDisplayName,
      'algorithm': params.algorithm,
      'attachToLogin': ?params.attachToLogin,
    });
    return _parsePasskeySummary(m);
  }

  @override
  Future<void> deletePasskey(String vault, String itemNameOrId, {String? credentialIdB64}) =>
      _invoke<void>('deletePasskey', <String, dynamic>{
        'vault': vault,
        'itemNameOrId': itemNameOrId,
        'credentialIdB64': ?credentialIdB64,
      });

  @override
  Future<String> exportPasskeysCxf({String? vault, required ExportAuthorization auth}) =>
      _invoke<String>('exportPasskeysCxfAuthorized', <String, dynamic>{
        'vault': ?vault,
        'auth': auth.toJson(),
      });

  @override
  Future<List<PasskeySummary>> importPasskeysCxf(String vault, String cxfJson) async {
    final list = await _invokeList('importPasskeysCxf', <String, dynamic>{
      'vault': vault,
      'cxfJson': cxfJson,
    });
    return list.map(_parsePasskeySummary).toList();
  }

  @override
  Future<WatchtowerReportInfo> runWatchtower({
    bool checkBreaches = true,
    bool includeArchived = false,
  }) async {
    final m = await _invokeMap('runWatchtower', <String, dynamic>{
      'checkBreaches': checkBreaches,
      'includeArchived': includeArchived,
    });
    final s = m['summary'] as Map<String, dynamic>? ?? const <String, dynamic>{};
    return WatchtowerReportInfo(
      auditedAt: (m['auditedAt'] as num?)?.toInt() ?? 0,
      summary: WatchtowerSummaryInfo(
        overallScore: (s['overallScore'] as num?)?.toInt() ?? 100,
        totalItemsAudited: (s['totalItemsAudited'] as num?)?.toInt() ?? 0,
        totalPasswordsAudited: (s['totalPasswordsAudited'] as num?)?.toInt() ?? 0,
        breachedPasswords: (s['breachedPasswords'] as num?)?.toInt() ?? 0,
        hibpUnavailable: s['hibpUnavailable'] as bool? ?? false,
        weakPasswords: (s['weakPasswords'] as num?)?.toInt() ?? 0,
        reusedPasswords: (s['reusedPasswords'] as num?)?.toInt() ?? 0,
        insecureUrls: (s['insecureUrls'] as num?)?.toInt() ?? 0,
        missingTwoFactor: (s['missingTwoFactor'] as num?)?.toInt() ?? 0,
        passkeyUpgrades: (s['passkeyUpgrades'] as num?)?.toInt() ?? 0,
        needsRotation: (s['needsRotation'] as num?)?.toInt() ?? 0,
        expiredOrExpiringDocuments: (s['expiredOrExpiringDocuments'] as num?)?.toInt() ?? 0,
        expiredVaultGrants: (s['expiredVaultGrants'] as num?)?.toInt() ?? 0,
        revocationAlerts: (s['revocationAlerts'] as num?)?.toInt() ?? 0,
        unconfirmedMembers: (s['unconfirmedMembers'] as num?)?.toInt() ?? 0,
        expiringOauthSessions: (s['expiringOauthSessions'] as num?)?.toInt() ?? 0,
        dismissedCount: (s['dismissedCount'] as num?)?.toInt() ?? 0,
      ),
      findings: (m['findings'] as List<dynamic>? ?? const <dynamic>[])
          .map((e) => _parseWatchtowerFinding(e as Map<String, dynamic>))
          .toList(),
      dismissedFindings: (m['dismissedFindings'] as List<dynamic>? ?? const <dynamic>[])
          .map((e) => _parseWatchtowerFinding(e as Map<String, dynamic>))
          .toList(),
      warnings: (m['warnings'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
    );
  }

  @override
  Future<void> dismissWatchtowerAlert(String dismissalId, {required bool dismiss}) =>
      _invoke<void>('dismissWatchtowerAlert', <String, dynamic>{
        'dismissalId': dismissalId,
        'dismiss': dismiss,
      });

  @override
  Future<GeneratedSecretInfo> generateSecret(
    GeneratorParams params, {
    String? domain,
    bool recordInHistory = true,
  }) async {
    if (kIsWeb || params.kind == GeneratorKind.sshMldsa44Ed25519) {
      return SecretGenerator.generate(params);
    }
    try {
      final raw = await _invokeMap(
        'generateSecret',
        <String, dynamic>{
          'params': params.toJson(),
          'domain': ?domain,
          'recordInHistory': recordInHistory,
        },
      );
      if (raw['value'] != null) {
        return _parseGeneratedSecret(raw, fallbackKind: params.kind);
      }
    } on DernBridgeException catch (e) {
      if (!e.isUnsupportedInMode) rethrow;
    } on MissingPluginException {
      // Fall back to pure-Dart generator in headless unit tests.
    }
    return SecretGenerator.generate(params);
  }

  @override
  Future<GeneratorStrengthInfo> measureSecretStrength(String secret) async =>
      SecretGenerator.measureStrength(secret);

  @override
  Future<List<GeneratorHistoryInfo>> generatorHistory({int? limit}) async {
    final list = await _invokeList('generatorHistory', <String, dynamic>{
      'limit': ?limit,
    });
    return list
        .map(
          (m) => GeneratorHistoryInfo(
            id: m['id'] as String? ?? '',
            kind: GeneratorKind.values.firstWhere(
              (k) => k.wireName == m['kind'],
              orElse: () => GeneratorKind.password,
            ),
            value: m['value'] as String? ?? '',
            domain: m['domain'] as String?,
            createdAt: (m['createdAt'] as num?)?.toInt() ?? 0,
          ),
        )
        .toList();
  }

  @override
  Future<void> clearGeneratorHistory() => _invoke<void>('clearGeneratorHistory');

  @override
  Future<ImportPreviewInfo> previewImport({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    Uint8List? keyfileBytes,
    String? defaultVaultName,
  }) async {
    final m = await _invokeMap('previewImport', <String, dynamic>{
      'data': data,
      'source': source.name,
      'password': ?password,
      'keyfileBytes': ?keyfileBytes,
      'defaultVaultName': ?defaultVaultName,
    });
    return _parseImportPreview(m);
  }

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
  }) async {
    final m = await _invokeMap('applyImport', <String, dynamic>{
      'data': data,
      'source': source.name,
      'password': ?password,
      'keyfileBytes': ?keyfileBytes,
      'defaultVaultName': ?defaultVaultName,
      'duplicatePolicy': duplicatePolicy.name,
      'sharedNewVaults': sharedNewVaults,
      'continueOnItemError': continueOnItemError,
    });
    return _parseImportApply(m);
  }

  @override
  Future<Uint8List> exportDernBackup(String backupPassword, {String? reauthPassphrase}) =>
      _invoke<Uint8List>('exportDernBackup', <String, dynamic>{
        'backupPassword': backupPassword,
        'auth': <String, dynamic>{'reauthPassphrase': ?reauthPassphrase},
      });

  @override
  Future<DernBackupHeaderInfo> inspectDernBackup(Uint8List backupBytes) async {
    final m = await _invokeMap('inspectDernBackup', <String, dynamic>{
      'backupBytes': backupBytes,
    });
    return DernBackupHeaderInfo(
      format: m['format'] as String? ?? 'dern-backup',
      version: (m['version'] as num?)?.toInt() ?? 1,
      createdAt: (m['createdAt'] as num?)?.toInt() ?? 0,
      accountDid: m['accountDid'] as String?,
      kdf: m['kdf'] as String? ?? 'argon2id-v19',
      cipher: m['cipher'] as String? ?? 'xchacha20-poly1305',
    );
  }

  @override
  Future<ImportApplyResult> restoreDernBackup({
    required Uint8List backupBytes,
    required String backupPassword,
    ImportDuplicatePolicy duplicatePolicy = ImportDuplicatePolicy.createConflictCopy,
    bool sharedNewVaults = false,
  }) async {
    final m = await _invokeMap('restoreDernBackup', <String, dynamic>{
      'backupBytes': backupBytes,
      'backupPassword': backupPassword,
      'duplicatePolicy': duplicatePolicy.name,
      'sharedNewVaults': sharedNewVaults,
    });
    return _parseImportApply(m);
  }

  @override
  Future<PlaintextExportResult> exportPlaintextAuthorized({
    required ExportFormatKind format,
    required ExportAuthorization auth,
    bool exactCsv = false,
  }) async {
    final m = await _invokeMap('exportPlaintextAuthorized', <String, dynamic>{
      'format': format == ExportFormatKind.plaintextJson ? 'json' : 'csv',
      'auth': auth.toJson(),
      'exactCsv': exactCsv,
    });
    return PlaintextExportResult(
      format: m['format'] as String? ?? 'csv',
      contents: m['contents'] as String? ?? '',
      securityWarning: m['securityWarning'] as String? ??
          'WARNING: Unencrypted plaintext export.',
    );
  }

  @override
  Future<List<DeviceSummary>> devices() async {
    final list = await _invokeList('devices');
    return list.map(_parseDeviceSummary).toList();
  }

  @override
  Future<RevokePreview> previewRevokeDevice(String deviceId) async {
    final m = await _invokeMap('previewRevokeDevice', <String, dynamic>{
      'deviceId': deviceId,
    });
    return RevokePreview(
      targetId: m['targetId'] as String? ?? deviceId,
      targetName: m['targetName'] as String? ?? '',
      cascadeRevoked: (m['cascadeRevoked'] as List<dynamic>? ?? const <dynamic>[])
          .map((e) => _parseDeviceSummary(e as Map<String, dynamic>))
          .toList(),
      wouldRevokeThisDevice: m['wouldRevokeThisDevice'] as bool? ?? false,
    );
  }

  @override
  Future<RecoveryPasskeys> recoveryPasskeys() async {
    final data = await _invokeMap('recoveryPasskeys');
    return (
      revision: data['revision'] as String,
      handles: (data['handles'] as List<dynamic>).cast<String>(),
    );
  }

  @override
  Future<RecoveryPasskeyResult> manageRecoveryPasskey(
    RecoveryAction action, String revision, {String? target}
  ) async {
    final m = await _invokeMap('manageRecoveryPasskey', <String, dynamic>{
      'action': action.name, 'revision': revision, 'target': target,
    });
    return (
      handle: m['handle'] as String?,
      failedVaults: (m['failedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
    );
  }

  @override
  Future<List<String>> replacePasskeys(int count) async {
    final m = await _invokeMap('replacePasskeys', <String, dynamic>{'count': count});
    return (m['failedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>();
  }

  @override
  Future<RevokeDeviceResult> revokeDeviceWithPasskey({
    required String deviceId,
  }) async {
    final m = await _invokeMap('revokeDeviceWithPasskey', <String, dynamic>{
      'deviceId': deviceId,
    });
    return RevokeDeviceResult(
      rotatedVaults: (m['rotatedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
      failedVaults: (m['failedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
      cascadeRevokedIds:
          (m['cascadeRevokedIds'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
    );
  }

  PairingSessionInfo _parsePairingSession(Map<String, dynamic> m) => PairingSessionInfo(
        ticket: m['ticket'] as String? ?? '',
        sasCode: m['sasCode'] as String? ?? '',
        peerName: m['peerName'] as String?,
        peerKind: m['peerKind'] as String?,
        completed: m['completed'] as bool? ?? false,
        state: m['state'] as String? ?? '',
        error: m['error'] as String?,
      );

  @override
  Future<PairingSessionInfo> startAddDevice({String? ticket}) async {
    final m = await _invokeMap('startAddDevice', <String, dynamic>{
      'ticket': ?ticket,
    });
    return _parsePairingSession(m);
  }

  @override
  Future<PairingSessionInfo?> pollAddDevice() async {
    final m = await _invokeNullableMap('pollAddDevice');
    return m == null ? null : _parsePairingSession(m);
  }

  @override
  Future<DeviceSummary> approveAddDevice(PairingSessionInfo session, bool approve) async {
    final m = await _invokeMap('approveAddDevice', <String, dynamic>{
      'ticket': session.ticket,
      'approve': approve,
    });
    return _parseDeviceSummary(m);
  }

  @override
  Future<void> cancelAddDevice() async {
    await _invoke<void>('cancelAddDevice');
  }

  @override
  Future<AccountCheck> checkAccount(String handleOrDid) async {
    final m = await _invokeMap('checkAccount', <String, dynamic>{'account': handleOrDid});
    return AccountCheck(
      did: m['did'] as String? ?? '',
      fingerprint: m['fingerprint'] as String? ?? '',
      confirmed: m['confirmed'] as bool? ?? false,
    );
  }

  @override
  Future<AccountCheck> checkVaultOwner(String reference) async {
    final m = await _invokeMap('checkVaultOwner', <String, dynamic>{'reference': reference});
    return AccountCheck(
      did: m['did'] as String? ?? '',
      fingerprint: m['fingerprint'] as String? ?? '',
      confirmed: m['confirmed'] as bool? ?? false,
    );
  }

  @override
  Future<void> confirmAccount(String did, String fingerprint) =>
      _invoke<void>('confirmAccount', <String, dynamic>{
        'did': did,
        'fingerprint': fingerprint,
      });

  @override
  Future<ShareInvite> shareVault({
    required String vault,
    required String did,
    required String role,
    int? expiresInSeconds,
  }) async {
    final m = await _invokeMap('shareVault', <String, dynamic>{
      'vault': vault,
      'did': did,
      'role': role,
      'expiresIn': ?expiresInSeconds,
    });
    return ShareInvite(
      reference: m['reference'] as String? ?? vault,
      anchor: m['anchor'] as String? ?? '',
    );
  }

  @override
  Future<ShareInvite> shareItem({
    required String vault,
    required String name,
    required String did,
    required String role,
    int? expiresInSeconds,
  }) async {
    final m = await _invokeMap('shareItem', <String, dynamic>{
      'vault': vault,
      'name': name,
      'did': did,
      'role': role,
      'expiresIn': ?expiresInSeconds,
    });
    return ShareInvite(
      reference: m['reference'] as String? ?? vault,
      anchor: m['anchor'] as String? ?? '',
    );
  }

  @override
  Future<VaultSummary> joinVault({required String reference, String? fingerprint}) async =>
      VaultSummary.fromJson(
        await _invokeMap('joinVault', <String, dynamic>{
          'reference': reference,
          'fingerprint': ?fingerprint,
        }),
      );

  @override
  Future<List<MemberInfo>> members(String vault) async {
    final list = await _invokeList('members', <String, dynamic>{'vault': vault});
    return list
        .map(
          (m) => MemberInfo(
            did: m['did'] as String? ?? '',
            role: m['role'] as String? ?? 'reader',
            expiresAt: (m['expiresAt'] as num?)?.toInt(),
            expired: m['expired'] as bool? ?? false,
            confirmed: m['confirmed'] as bool? ?? false,
            me: m['me'] as bool? ?? false,
          ),
        )
        .toList();
  }

  @override
  Future<int> unshareVault(String vault, String did) =>
      _invoke<int>('unshareVault', <String, dynamic>{'vault': vault, 'did': did});

  @override
  Future<int> rotateVault(String vault) =>
      _invoke<int>('rotateVault', <String, dynamic>{'vault': vault});

  @override
  Future<List<String>> sweepVault(String vault) async {
    final raw = await _invoke<List<dynamic>>('sweepVault', <String, dynamic>{'vault': vault});
    return raw.cast<String>();
  }

  @override
  Future<TravelModeState> travelModeState() async {
    final m = await _invokeMap('travelModeState');
    return _parseTravelState(m);
  }

  @override
  Future<TravelModeState> setVaultSafeForTravel(String vault, {required bool safe}) async {
    final m = await _invokeMap('setVaultSafeForTravel', <String, dynamic>{
      'vault': vault,
      'safe': safe,
    });
    return _parseTravelState(m);
  }

  @override
  Future<TravelPurgeReport> enableTravelMode() async {
    final m = await _invokeMap('enableTravelMode');
    return TravelPurgeReport(
      state: _parseTravelState(m['state'] as Map<String, dynamic>? ?? const <String, dynamic>{}),
      purgedVaults: (m['purgedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
      retainedVaults: (m['retainedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
    );
  }

  @override
  Future<TravelDisableReport> disableTravelMode() async {
    final m = await _invokeMap('disableTravelMode');
    return TravelDisableReport(
      state: _parseTravelState(m['state'] as Map<String, dynamic>? ?? const <String, dynamic>{}),
      syncedVaults: (m['syncedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
      failedVaults: (m['failedVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
    );
  }

  @override
  Future<AuditChainInfo> auditLog(String vault) async {
    final m = await _invokeMap('auditLog', <String, dynamic>{'vault': vault});
    return AuditChainInfo(
      vault: m['vault'] as String? ?? vault,
      entries: (m['entries'] as List<dynamic>? ?? const <dynamic>[])
          .map((e) => _parseAuditEntry(e as Map<String, dynamic>))
          .toList(),
      jsonl: m['jsonl'] as String? ?? '',
      chainValid: m['chainValid'] as bool? ?? true,
    );
  }

  @override
  Future<AuditEntryInfo> appendAuditEvent({
    required String vault,
    required AuditActionKind action,
    String? target,
    Map<String, String> metadata = const <String, String>{},
  }) async {
    final m = await _invokeMap('appendAuditEvent', <String, dynamic>{
      'vault': vault,
      'action': action.wireName,
      'target': ?target,
      'metadata': metadata,
    });
    return _parseAuditEntry(m);
  }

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

  // ── Android Autofill & Credential Manager ──────────────────────────────────

  Future<String?> localDeviceName() async {
    try {
      return await _channel.invokeMethod<String>('localDeviceName');
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Queries whether Android Autofill is supported on this device and whether
  /// Dern is currently enabled as the system Autofill / Passkey provider.
  Future<Map<String, bool>?> autofillStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('autofillStatus');
      if (raw == null) return null;
      return <String, bool>{
        if (raw.containsKey('screenshotsAllowed'))
          'screenshotsAllowed': raw['screenshotsAllowed'] == true,
        'supported': raw['supported'] == true,
        'enabled': raw['enabled'] == true,
      };
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  Future<bool> setScreenshotsAllowed(bool allowed) async {
    return await _channel.invokeMethod<bool>(
          'setScreenshotsAllowed',
          <String, bool>{'allowed': allowed},
        ) ??
        false;
  }

  /// Launches Android Settings to select Dern as the system Autofill & Passkey
  /// provider. Returns `true` if settings opened cleanly.
  Future<bool> requestSetAutofillService() async {
    try {
      final launched = await _channel.invokeMethod<bool>('requestSetAutofillService');
      return launched ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  /// Launches Android 14+ Credential Provider ("Passwords, passkeys & autofill")
  /// settings, falling back to Autofill / System Settings on older versions.
  Future<bool> requestOpenCredentialProviderSettings() async {
    try {
      final launched =
          await _channel.invokeMethod<bool>('requestOpenCredentialProviderSettings');
      return launched ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  /// Queries installed verified Chrome channels for Chrome 135+ third-party
  /// autofill mode status (`enabled`, `disabled`, or `unknown`).
  Future<List<ChromeAutofillChannel>> chromeAutofillStatus() async {
    try {
      final raw = await _channel.invokeMethod<List<dynamic>>('chromeAutofillStatus');
      if (raw == null) return const <ChromeAutofillChannel>[];
      return raw
          .whereType<Map<dynamic, dynamic>>()
          .map(ChromeAutofillChannel.fromMap)
          .where((ch) => ch.packageName.isNotEmpty)
          .toList();
    } on MissingPluginException {
      return const <ChromeAutofillChannel>[];
    } on PlatformException {
      return const <ChromeAutofillChannel>[];
    }
  }

  /// Deep-links directly to Chrome's Autofill Services settings screen for a
  /// verified installed Chrome channel [packageName].
  Future<bool> openChromeAutofillSettings(String packageName) async {
    try {
      final launched = await _channel.invokeMethod<bool>(
        'openChromeAutofillSettings',
        <String, dynamic>{'packageName': packageName},
      );
      return launched ?? false;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  // ── Material You dynamic palette & appearance persistence ─────────────────

  /// Queries Android 12+ system tonal color groups (`accent1..3`, `neutral1..2`).
  /// Returns `null` on unsupported platforms or when no host plugin is bound.
  Future<Map<String, Map<int, int>>?> getDynamicColorPalette() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('getDynamicColorPalette');
      if (raw == null || raw.isEmpty) return null;
      final out = <String, Map<int, int>>{};
      for (final entry in raw.entries) {
        final groupName = entry.key.toString();
        final tonesRaw = entry.value;
        if (tonesRaw is! Map) continue;
        final tones = <int, int>{};
        for (final toneEntry in tonesRaw.entries) {
          final toneKey = int.tryParse(toneEntry.key.toString());
          final colorVal = toneEntry.value;
          if (toneKey != null && colorVal is int) {
            tones[toneKey] = colorVal;
          }
        }
        if (tones.isNotEmpty) {
          out[groupName] = tones;
        }
      }
      return out.isEmpty ? null : out;
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Loads persisted native appearance preferences (`themePreset`, `darkFlavor`, `themeMode`, `showWebsiteIconsOptIn`).
  Future<Map<String, String>?> loadAppearancePrefs() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('loadAppearancePrefs');
      if (raw == null || raw.isEmpty) return null;
      final out = <String, String>{};
      for (final entry in raw.entries) {
        final val = entry.value;
        if (val is String && val.isNotEmpty) {
          out[entry.key.toString()] = val;
        } else if (val is bool) {
          out[entry.key.toString()] = val ? 'true' : 'false';
        }
      }
      return out.isEmpty ? null : out;
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Persists non-secret appearance preferences to native platform storage.
  Future<void> saveAppearancePrefs({
    required String themePreset,
    required String? darkFlavor,
    required String themeMode,
    bool? showWebsiteIconsOptIn,
  }) async {
    try {
      await _channel.invokeMethod<void>('saveAppearancePrefs', <String, dynamic>{
        'themePreset': themePreset,
        'darkFlavor': ?darkFlavor,
        'themeMode': themeMode,
        'showWebsiteIconsOptIn': ?showWebsiteIconsOptIn,
      });
    } on MissingPluginException {
      // Host without native plugin (tests / web).
    } on PlatformException {
      // Best-effort persistence.
    }
  }

  /// Loads persisted non-secret default generator configuration JSON.
  Future<String?> loadGeneratorPrefs() async {
    try {
      return await _channel.invokeMethod<String>('loadGeneratorPrefs');
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Persists non-secret default generator configuration JSON.
  Future<void> saveGeneratorPrefs(String? json) async {
    try {
      await _channel.invokeMethod<void>('saveGeneratorPrefs', <String, dynamic>{
        'json': ?json,
      });
    } on MissingPluginException {
      // Host without native plugin (tests / web).
    } on PlatformException {
      // Best-effort persistence.
    }
  }

  /// Loads persisted non-secret default contact card link JSON.
  Future<String?> loadContactCardPrefs() async {
    try {
      return await _channel.invokeMethod<String>('loadContactCardPrefs');
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// Persists non-secret default contact card link JSON.
  Future<void> saveContactCardPrefs(String? json) async {
    try {
      await _channel.invokeMethod<void>('saveContactCardPrefs', <String, dynamic>{
        'json': ?json,
      });
    } on MissingPluginException {
      // Host without native plugin (tests / web).
    } on PlatformException {
      // Best-effort persistence.
    }
  }

  /// Opens the native OS (or browser) file picker to read an import file in memory.
  Future<PickedImportFile?> pickImportFile({
    List<String> extensions = const <String>[],
  }) async {
    if (kIsWeb) {
      return pickWebImportFile(extensions: extensions);
    }
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>(
        'pickImportFile',
        <String, dynamic>{'extensions': extensions},
      );
      if (raw == null) return null;
      final bytes = raw['bytes'];
      if (bytes is! Uint8List) return null;
      final filename = (raw['filename'] as String? ?? 'import.bin').trim();
      return PickedImportFile(
        filename: filename.isEmpty ? 'import.bin' : filename,
        bytes: bytes,
      );
    } on MissingPluginException {
      return null;
    } on PlatformException catch (e) {
      throw DernBridgeException(
        e.message ?? 'Failed to open file picker.',
        code: e.code,
      );
    }
  }

  /// Opens the native OS contact picker to read a user-selected contact card.
  Future<SystemContactInfo?> pickSystemContact() async {
    if (kIsWeb) return null;
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('pickSystemContact');
      if (raw == null) return null;
      final map = raw.map<String, dynamic>((k, v) => MapEntry<String, dynamic>(k.toString(), v));
      return SystemContactInfo.fromJson(map);
    } on MissingPluginException {
      return null;
    } on PlatformException catch (e) {
      throw DernBridgeException(
        e.message ?? 'Failed to open contact picker.',
        code: e.code,
      );
    }
  }

  // ── Parsing helpers ────────────────────────────────────────────────────────

  static PasskeySummary _parsePasskeySummary(Map<String, dynamic> m) => PasskeySummary(
        vault: m['vault'] as String? ?? '',
        vaultName: m['vaultName'] as String? ?? '',
        itemId: m['itemId'] as String? ?? '',
        itemName: m['itemName'] as String? ?? '',
        rpId: m['rpId'] as String? ?? '',
        rpName: m['rpName'] as String?,
        credentialIdB64: m['credentialIdB64'] as String? ?? '',
        userHandleB64: m['userHandleB64'] as String? ?? '',
        userName: m['userName'] as String? ?? '',
        userDisplayName: m['userDisplayName'] as String?,
        algorithm: (m['algorithm'] as num?)?.toInt() ?? -7,
        signCount: (m['signCount'] as num?)?.toInt() ?? 0,
        attached: m['attached'] as bool? ?? false,
        needsRotation: m['needsRotation'] as bool? ?? false,
        createdAt: (m['createdAt'] as num?)?.toInt() ?? 0,
        updatedAt: (m['updatedAt'] as num?)?.toInt() ?? 0,
      );

  static DeviceSummary _parseDeviceSummary(Map<String, dynamic> m) => DeviceSummary(
        id: m['id'] as String? ?? '',
        name: m['name'] as String? ?? '',
        kind: m['kind'] as String? ?? 'full',
        thisDevice: m['thisDevice'] as bool? ?? false,
        issuerId: m['issuerId'] as String?,
        issuerName: m['issuerName'] as String?,
        revoked: m['revoked'] as bool? ?? false,
      );

  static WatchtowerFindingInfo _parseWatchtowerFinding(Map<String, dynamic> m) =>
      WatchtowerFindingInfo(
        dismissalId: m['dismissalId'] as String? ?? '',
        category: m['category'] as String? ?? '',
        severity: m['severity'] as String? ?? 'medium',
        title: m['title'] as String? ?? '',
        detail: m['detail'] as String? ?? '',
        recommendation: m['recommendation'] as String? ?? '',
        vault: m['vault'] as String?,
        vaultName: m['vaultName'] as String?,
        itemId: m['itemId'] as String?,
        itemName: m['itemName'] as String?,
        itemKind: m['itemKind'] as String?,
        subjectDid: m['subjectDid'] as String?,
        serviceDomain: m['serviceDomain'] as String?,
        documentationUrl: m['documentationUrl'] as String?,
        breachCount: (m['breachCount'] as num?)?.toInt(),
        expiresAt: (m['expiresAt'] as num?)?.toInt(),
        reuseGroup: (m['reuseGroup'] as num?)?.toInt(),
      );

  static Map<String, dynamic> _coerceMap(Object? raw) {
    if (raw is Map<String, dynamic>) return raw;
    if (raw is Map) {
      return raw.map<String, dynamic>((k, v) => MapEntry<String, dynamic>(k.toString(), v));
    }
    return const <String, dynamic>{};
  }

  static GeneratedSecretInfo _parseGeneratedSecret(
    Map<String, dynamic> m, {
    required GeneratorKind fallbackKind,
  }) {
    final kindRaw = m['kind'] as String?;
    final kind = switch (kindRaw) {
      'password' => GeneratorKind.password,
      'passphrase' => GeneratorKind.passphrase,
      'pin' => GeneratorKind.pin,
      'apiToken' => GeneratorKind.apiToken,
      'sshKey' || 'sshEd25519' => GeneratorKind.sshEd25519,
      'sshMldsa44Ed25519' => GeneratorKind.sshMldsa44Ed25519,
      _ => fallbackKind,
    };
    final s = _coerceMap(m['strength']);
    final levelRaw = s['level'] as String? ?? 'strong';
    final level = StrengthLevel.values.firstWhere(
      (l) => l.name == levelRaw,
      orElse: () => StrengthLevel.strong,
    );
    return GeneratedSecretInfo(
      kind: kind,
      value: m['value'] as String? ?? '',
      publicValue: m['publicValue'] as String?,
      fingerprint: m['fingerprint'] as String?,
      strength: GeneratorStrengthInfo(
        theoreticalBits: (s['theoreticalBits'] as num?)?.toDouble() ?? 0,
        shannonBits: (s['shannonBits'] as num?)?.toDouble() ?? 0,
        effectiveBits: (s['effectiveBits'] as num?)?.toDouble() ?? 0,
        level: level,
        poolSize: (s['poolSize'] as num?)?.toInt() ?? 0,
      ),
    );
  }

  static ImportTypeCount _parseImportTypeCount(Object? raw) {
    final m = _coerceMap(raw);
    return ImportTypeCount(
      kind: m['kind'] as String? ?? '#Login',
      count: (m['count'] as num?)?.toInt() ?? 0,
    );
  }

  static ImportWarningInfo _parseImportWarning(Object? raw) {
    final m = _coerceMap(raw);
    return ImportWarningInfo(
      vaultName: m['vaultName'] as String?,
      itemName: m['itemName'] as String?,
      code: m['code'] as String? ?? 'warning',
      message: m['message'] as String? ?? '',
    );
  }

  static ImportDuplicatePolicy _parseDuplicatePolicy(String? raw) => switch (raw) {
        'skip' => ImportDuplicatePolicy.skip,
        'createConflictCopy' => ImportDuplicatePolicy.createConflictCopy,
        'overwrite' => ImportDuplicatePolicy.overwrite,
        'merge' => ImportDuplicatePolicy.merge,
        _ => ImportDuplicatePolicy.createConflictCopy,
      };

  static ImportPreviewInfo _parseImportPreview(Map<String, dynamic> m) {
    final plannedVaults = (m['plannedVaults'] as List<dynamic>? ?? const <dynamic>[])
        .map((raw) {
          final v = _coerceMap(raw);
          return PlannedImportVaultInfo(
            name: v['name'] as String? ?? 'Personal',
            itemCount: (v['itemCount'] as num?)?.toInt() ?? 0,
            attachmentCount: (v['attachmentCount'] as num?)?.toInt() ?? 0,
            passkeyCount: (v['passkeyCount'] as num?)?.toInt() ?? 0,
            typeCounts: (v['typeCounts'] as List<dynamic>? ?? const <dynamic>[])
                .map(_parseImportTypeCount)
                .toList(),
          );
        })
        .toList();

    final typeBreakdown = (m['typeBreakdown'] as List<dynamic>? ?? const <dynamic>[])
        .map(_parseImportTypeCount)
        .toList();

    final conflicts = (m['conflicts'] as List<dynamic>? ?? const <dynamic>[])
        .map((raw) {
          final c = _coerceMap(raw);
          return ImportConflictInfo(
            vaultName: c['vaultName'] as String? ?? '',
            itemIndex: (c['itemIndex'] as num?)?.toInt() ?? 0,
            importedName: c['importedName'] as String? ?? '',
            importedKind: c['importedKind'] as String? ?? '#Login',
            existingItemId: c['existingItemId'] as String? ?? '',
            existingName: c['existingName'] as String? ?? '',
            reason: c['reason'] as String? ?? 'sameName',
            suggestedPolicy: _parseDuplicatePolicy(c['suggestedPolicy'] as String?),
          );
        })
        .toList();

    final warnings = (m['warnings'] as List<dynamic>? ?? const <dynamic>[])
        .map(_parseImportWarning)
        .toList();

    return ImportPreviewInfo(
      source: m['source'] as String? ?? '',
      sourceLabel: m['sourceLabel'] as String? ?? '',
      isPlaintextSource: m['isPlaintextSource'] as bool? ?? false,
      plannedVaults: plannedVaults,
      totalItems: (m['totalItems'] as num?)?.toInt() ?? 0,
      totalAttachments: (m['totalAttachments'] as num?)?.toInt() ?? 0,
      totalAttachmentBytes: (m['totalAttachmentBytes'] as num?)?.toInt() ?? 0,
      totalPasskeys: (m['totalPasskeys'] as num?)?.toInt() ?? 0,
      typeBreakdown: typeBreakdown,
      conflicts: conflicts,
      warnings: warnings,
      securityReminder: m['securityReminder'] as String? ?? '',
    );
  }

  static ImportApplyResult _parseImportApply(Map<String, dynamic> m) => ImportApplyResult(
        createdVaults: (m['createdVaults'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
        writtenItems: (m['writtenItems'] as num?)?.toInt() ?? 0,
        skippedItems: (m['skippedItems'] as num?)?.toInt() ?? 0,
        mergedItems: (m['mergedItems'] as num?)?.toInt() ?? 0,
        uploadedAttachments: (m['uploadedAttachments'] as num?)?.toInt() ?? 0,
        importedPasskeys: (m['importedPasskeys'] as num?)?.toInt() ?? 0,
        warnings: (m['warnings'] as List<dynamic>? ?? const <dynamic>[])
            .map(_parseImportWarning)
            .toList(),
      );

  static TravelModeState _parseTravelState(Map<String, dynamic> m) => TravelModeState(
        enabled: m['enabled'] as bool? ?? false,
        safeVaults:
            (m['safeVaults'] as List<dynamic>? ?? const <dynamic>[]).cast<String>().toSet(),
        updatedAt: (m['updatedAt'] as num?)?.toInt() ?? 0,
        enabledAt: (m['enabledAt'] as num?)?.toInt(),
      );

  static AuditEntryInfo _parseAuditEntry(Map<String, dynamic> m) => AuditEntryInfo(
        vault: m['vault'] as String? ?? '',
        seq: (m['seq'] as num?)?.toInt() ?? 0,
        timestamp: (m['timestamp'] as num?)?.toInt() ?? 0,
        action: AuditActionKind.values.firstWhere(
          (a) => a.wireName == m['action'],
          orElse: () => AuditActionKind.itemAccessed,
        ),
        actorDid: m['actorDid'] as String? ?? '',
        actorDevice: m['actorDevice'] as String? ?? '',
        target: m['target'] as String?,
        metadata: (m['metadata'] as Map<String, dynamic>? ?? const <String, dynamic>{})
            .map((k, v) => MapEntry(k, v.toString())),
        prevHash: m['prevHash'] as String?,
        entryHash: m['entryHash'] as String? ?? '',
        verified: m['verified'] as bool? ?? true,
      );
}

class _NativeClipboardPort implements ClipboardPort {
  const _NativeClipboardPort(this._channel);
  final MethodChannel _channel;

  @override
  Future<void> copy(String text, {required bool sensitive, required int ttlSeconds}) async {
    try {
      await _channel.invokeMethod<void>('copyToClipboard', <String, dynamic>{
        'text': text,
        'sensitive': sensitive,
        'ttlSeconds': ttlSeconds,
      });
    } on MissingPluginException {
      await Clipboard.setData(ClipboardData(text: text));
    }
  }

  @override
  Future<String?> readPlainText() async {
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    return data?.text;
  }

  @override
  Future<void> clear() async {
    try {
      await _channel.invokeMethod<void>('clearClipboard');
    } on MissingPluginException {
      await Clipboard.setData(const ClipboardData(text: ''));
    }
  }
}

/// Shared base64 helper used by export/import codecs.
String encodeJsonBase64(Map<String, dynamic> value) =>
    base64Encode(utf8.encode(jsonEncode(value)));
