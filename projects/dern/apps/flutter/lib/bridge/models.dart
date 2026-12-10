import 'dart:typed_data';

/// Where this device is in its setup lifecycle.
enum DeviceStatus { notSetUp, locked, unlocked }

/// How the local keyring is sealed.
enum UnlockMethod { passphrase, deviceKey }

/// Active backend transport driving the Flutter client.
enum BackendMode { nativeMethodChannel, webCompanion, previewSandbox }

/// Filter applied to a vault's item listing.
enum ItemListFilter { active, favourites, archived, trash }

/// Supported migration and backup input formats.
enum ImportSourceFormat {
  onePassword1Pux('1Password (.1pux)', isPlaintext: false),
  onePasswordCsv('1Password CSV', isPlaintext: true),
  bitwardenJson('Bitwarden JSON', isPlaintext: true),
  bitwardenCsv('Bitwarden CSV', isPlaintext: true),
  keePassKdbx('KeePass (.kdbx)', isPlaintext: false),
  applePasswordsCsv('Apple Passwords CSV', isPlaintext: true),
  chromeCsv('Chrome CSV', isPlaintext: true),
  edgeCsv('Edge CSV', isPlaintext: true),
  firefoxCsv('Firefox CSV', isPlaintext: true),
  browserAutoCsv('Browser CSV (auto)', isPlaintext: true),
  dotEnv('.env file', isPlaintext: true),
  jsonSecrets('JSON secrets map', isPlaintext: true),
  fidoCxf('FIDO CXF passkeys', isPlaintext: true),
  dernBackup('Dern Encrypted Backup', isPlaintext: false);

  const ImportSourceFormat(this.label, {required this.isPlaintext});
  final String label;
  final bool isPlaintext;
}

/// Policy applied when an imported item matches an existing vault item.
enum ImportDuplicatePolicy {
  skip('Skip duplicate'),
  merge('Merge fields'),
  createConflictCopy('Create copy'),
  overwrite('Overwrite');

  const ImportDuplicatePolicy(this.label);
  final String label;
}

/// Export payload formats governed by Dern's export authorisation policy.
enum ExportFormatKind {
  plaintextCsv('plaintext-csv', requiresReauth: true),
  plaintextJson('plaintext-json', requiresReauth: true),
  fidoCxf('fido-cxf', requiresReauth: true),
  sshPrivateKey('ssh-private-key', requiresReauth: true),
  encryptedBackup('encrypted-backup', requiresReauth: false);

  const ExportFormatKind(this.wireName, {required this.requiresReauth});
  final String wireName;
  final bool requiresReauth;
}

/// Generator secret categories.
enum GeneratorKind {
  password('password', 'Password'),
  passphrase('passphrase', 'Passphrase'),
  pin('pin', 'PIN'),
  apiToken('apiToken', 'API Token'),
  sshEd25519('sshEd25519', 'SSH Ed25519'),
  sshMldsa44Ed25519('sshMldsa44Ed25519', 'SSH ML-DSA-44 + Ed25519');

  const GeneratorKind(this.wireName, this.label);
  final String wireName;
  final String label;
}

/// Diceware word casing strategy.
enum PassphraseWordCase {
  lower('lower', 'lowercase'),
  title('title', 'Title Case'),
  upper('upper', 'UPPERCASE'),
  randomWord('randomWord', 'Mixed Random');

  const PassphraseWordCase(this.wireName, this.label);
  final String wireName;
  final String label;
}

/// API token encoding format.
enum ApiTokenFormat {
  hex('hex', 'Hex'),
  base64Url('base64Url', 'Base64URL'),
  uuidV4('uuidV4', 'UUID v4');

  const ApiTokenFormat(this.wireName, this.label);
  final String wireName;
  final String label;
}

/// Qualitative secret strength level.
enum StrengthLevel {
  weak('weak', 'Weak'),
  fair('fair', 'Fair'),
  good('good', 'Good'),
  strong('strong', 'Strong');

  const StrengthLevel(this.wireName, this.label);
  final String wireName;
  final String label;

  static StrengthLevel fromBits(double effectiveBits) {
    if (effectiveBits < 40.0) return StrengthLevel.weak;
    if (effectiveBits < 60.0) return StrengthLevel.fair;
    if (effectiveBits < 80.0) return StrengthLevel.good;
    return StrengthLevel.strong;
  }
}

/// Auditable security and administrative action categories.
enum AuditActionKind {
  itemAccessed('itemAccessed', 'Item accessed'),
  itemExported('itemExported', 'Item exported'),
  memberAdded('memberAdded', 'Member added'),
  memberRevoked('memberRevoked', 'Member revoked'),
  keyRotated('keyRotated', 'Key rotated'),
  travelModeChanged('travelModeChanged', 'Travel Mode changed'),
  recoveryShareIssued('recoveryShareIssued', 'Recovery share issued'),
  workloadIssued('workloadIssued', 'Workload issued');

  const AuditActionKind(this.wireName, this.label);
  final String wireName;
  final String label;
}

/// Protection option for sealing this device's keyring.
class KeyringProtection {
  const KeyringProtection.passphrase(this.passphrase)
      : kind = UnlockMethod.passphrase,
        invalidateOnNewBiometric = false;

  const KeyringProtection.deviceKey({this.invalidateOnNewBiometric = false})
      : kind = UnlockMethod.deviceKey,
        passphrase = null;

  final UnlockMethod kind;
  final String? passphrase;
  final bool invalidateOnNewBiometric;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'kind': kind == UnlockMethod.passphrase ? 'passphrase' : 'deviceKey',
        if (passphrase != null) 'passphrase': passphrase,
        'invalidateOnNewBiometric': invalidateOnNewBiometric,
      };
}

/// Account and device identity when unlocked.
class AccountInfo {
  const AccountInfo({
    required this.did,
    required this.deviceId,
    required this.deviceName,
    this.handle,
  });

  final String did;
  final String deviceId;
  final String deviceName;
  final String? handle;

  factory AccountInfo.fromJson(Map<String, dynamic> json) => AccountInfo(
        did: json['did'] as String? ?? '',
        deviceId: json['deviceId'] as String? ?? json['device_id'] as String? ?? '',
        deviceName: json['deviceName'] as String? ?? json['device_name'] as String? ?? '',
        handle: json['handle'] as String?,
      );
}

/// Output of initialising a new Dern account with 2SKD.
class Init2skdResult {
  const Init2skdResult({
    required this.account,
    required this.secretKey,
    required this.emergencyKitPdf,
    required this.trustAnchor,
  });

  final AccountInfo account;
  final String secretKey;
  final Uint8List emergencyKitPdf;
  final String trustAnchor;
}

/// One account profile enrolled in the keyring.
class AccountProfileSummary {
  const AccountProfileSummary({
    required this.label,
    required this.did,
    this.handle,
    this.deviceId,
    this.deviceName,
    required this.active,
  });

  final String label;
  final String did;
  final String? handle;
  final String? deviceId;
  final String? deviceName;
  final bool active;

  factory AccountProfileSummary.fromJson(Map<String, dynamic> json) => AccountProfileSummary(
        label: json['label'] as String? ?? 'Account',
        did: json['did'] as String? ?? '',
        handle: json['handle'] as String?,
        deviceId: json['deviceId'] as String? ?? json['device_id'] as String?,
        deviceName: json['deviceName'] as String? ?? json['device_name'] as String?,
        active: json['active'] as bool? ?? false,
      );
}

/// Non-destructive inventory of Dern records and spaces on a PDS (`#180`).
class PdsPurgePlan {
  const PdsPurgePlan({
    required this.did,
    required this.publicRecords,
    required this.ownedVaultSpaces,
    required this.pairingSpaces,
    required this.sharedVaultSpaces,
    required this.ownSpaceRecordCount,
  });

  final String did;
  final Map<String, int> publicRecords;
  final List<String> ownedVaultSpaces;
  final List<String> pairingSpaces;
  final List<String> sharedVaultSpaces;
  final int ownSpaceRecordCount;

  int get totalPublicRecords =>
      publicRecords.values.fold<int>(0, (sum, count) => sum + count);

  bool get isEmpty =>
      totalPublicRecords == 0 &&
      ownedVaultSpaces.isEmpty &&
      pairingSpaces.isEmpty &&
      sharedVaultSpaces.isEmpty &&
      ownSpaceRecordCount == 0;

  factory PdsPurgePlan.fromJson(Map<String, dynamic> json) {
    final Map<String, int> publicRecords;
    final rawPublic = json['publicRecords'];
    if (rawPublic is Map) {
      publicRecords = rawPublic.map<String, int>(
        (k, v) => MapEntry<String, int>(k.toString(), (v as num).toInt()),
      );
    } else {
      final fallbackCount = (json['publicRecordCount'] as num?)?.toInt() ?? 0;
      publicRecords = fallbackCount > 0
          ? <String, int>{'academy.rawkode.dern.*': fallbackCount}
          : const <String, int>{};
    }
    return PdsPurgePlan(
      did: json['did'] as String? ?? '',
      publicRecords: publicRecords,
      ownedVaultSpaces:
          (json['ownedVaultSpaces'] as List<dynamic>? ?? const <dynamic>[])
              .map((e) => e.toString())
              .toList(),
      pairingSpaces:
          (json['pairingSpaces'] as List<dynamic>? ?? const <dynamic>[])
              .map((e) => e.toString())
              .toList(),
      sharedVaultSpaces:
          (json['sharedVaultSpaces'] as List<dynamic>? ?? const <dynamic>[])
              .map((e) => e.toString())
              .toList(),
      ownSpaceRecordCount: (json['ownSpaceRecordCount'] as num?)?.toInt() ??
          (json['spaceRecordCount'] as num?)?.toInt() ??
          0,
    );
  }
}

/// Summary of a completed PDS purge (and optional local reset).
class PdsPurgeSummary {
  const PdsPurgeSummary({
    required this.did,
    required this.deletedPublicRecords,
    required this.deletedSpaceRecords,
    required this.deletedVaultSpaces,
    required this.deletedPairingSpaces,
    required this.skippedSharedSpaces,
    this.localReset = false,
  });

  final String did;
  final int deletedPublicRecords;
  final int deletedSpaceRecords;
  final List<String> deletedVaultSpaces;
  final List<String> deletedPairingSpaces;
  final List<String> skippedSharedSpaces;
  final bool localReset;

  bool get isEmpty =>
      deletedPublicRecords == 0 &&
      deletedSpaceRecords == 0 &&
      deletedVaultSpaces.isEmpty &&
      deletedPairingSpaces.isEmpty &&
      skippedSharedSpaces.isEmpty;

  factory PdsPurgeSummary.fromJson(Map<String, dynamic> json) {
    final rawPublic = json['publicRecords'];
    final mapPublicTotal = rawPublic is Map
        ? rawPublic.values.whereType<num>().fold<int>(0, (s, n) => s + n.toInt())
        : null;
    final deletedPublic = (json['deletedPublicRecords'] as num?)?.toInt() ??
        (json['publicRecordCount'] as num?)?.toInt() ??
        mapPublicTotal ??
        0;
    final deletedSpace = (json['deletedSpaceRecords'] as num?)?.toInt() ??
        (json['spaceRecordCount'] as num?)?.toInt() ??
        0;
    final rawVaultSpaces =
        json['deletedVaultSpaces'] as List<dynamic>? ??
        json['ownedVaultSpaces'] as List<dynamic>? ??
        const <dynamic>[];
    final rawPairingSpaces =
        json['deletedPairingSpaces'] as List<dynamic>? ??
        json['pairingSpaces'] as List<dynamic>? ??
        const <dynamic>[];
    final rawSharedSpaces =
        json['skippedSharedSpaces'] as List<dynamic>? ??
        json['sharedVaultSpaces'] as List<dynamic>? ??
        const <dynamic>[];
    return PdsPurgeSummary(
      did: json['did'] as String? ?? '',
      deletedPublicRecords: deletedPublic,
      deletedSpaceRecords: deletedSpace,
      deletedVaultSpaces: rawVaultSpaces.map((e) => e.toString()).toList(),
      deletedPairingSpaces: rawPairingSpaces.map((e) => e.toString()).toList(),
      skippedSharedSpaces: rawSharedSpaces.map((e) => e.toString()).toList(),
      localReset: json['localReset'] as bool? ?? false,
    );
  }
}

/// Summary of an accessible Dern vault.
class VaultSummary {
  const VaultSummary({
    required this.reference,
    required this.name,
    required this.owner,
    required this.itemCount,
    this.warnings = const <String>[],
    required this.role,
    this.epoch = 1,
    this.safeForTravel = false,
  });

  final String reference;
  final String name;
  final String owner;
  final int itemCount;
  final List<String> warnings;
  final String role;
  final int epoch;
  final bool safeForTravel;

  VaultSummary copyWith({
    int? itemCount,
    List<String>? warnings,
    String? role,
    int? epoch,
    bool? safeForTravel,
  }) {
    return VaultSummary(
      reference: reference,
      name: name,
      owner: owner,
      itemCount: itemCount ?? this.itemCount,
      warnings: warnings ?? this.warnings,
      role: role ?? this.role,
      epoch: epoch ?? this.epoch,
      safeForTravel: safeForTravel ?? this.safeForTravel,
    );
  }

  factory VaultSummary.fromJson(Map<String, dynamic> json) => VaultSummary(
        reference: json['reference'] as String? ?? json['vault'] as String? ?? '',
        name: json['name'] as String? ?? 'Vault',
        owner: json['owner'] as String? ?? '',
        itemCount: (json['itemCount'] as num?)?.toInt() ?? 0,
        warnings: (json['warnings'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
        role: json['role'] as String? ?? 'owner',
        epoch: (json['epoch'] as num?)?.toInt() ?? 1,
        safeForTravel: json['safeForTravel'] as bool? ?? false,
      );
}

/// Search hit from the encrypted local item index.
class SearchItemSummary {
  const SearchItemSummary({
    required this.vault,
    this.vaultName = '',
    required this.itemId,
    required this.name,
    required this.kind,
    this.tags = const <String>[],
    this.urls = const <String>[],
    this.favorite = false,
    this.archived = false,
    this.trashed = false,
    this.hasTotp = false,
    this.updatedAt = 0,
  });

  final String vault;
  final String vaultName;
  final String itemId;
  final String name;
  final String kind;
  final List<String> tags;
  final List<String> urls;
  final bool favorite;
  final bool archived;
  final bool trashed;
  final bool hasTotp;
  final int updatedAt;

  factory SearchItemSummary.fromJson(Map<String, dynamic> json) => SearchItemSummary(
        vault: json['vault'] as String? ?? '',
        vaultName: json['vaultName'] as String? ?? '',
        itemId: json['itemId'] as String? ?? json['item_id'] as String? ?? '',
        name: json['name'] as String? ?? '',
        kind: json['kind'] as String? ?? '#Secret',
        tags: (json['tags'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
        urls: (json['urls'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
        favorite: json['favorite'] as bool? ?? false,
        archived: json['archived'] as bool? ?? false,
        trashed: json['trashed'] as bool? ?? false,
        hasTotp: json['hasTotp'] as bool? ?? json['has_totp'] as bool? ?? false,
        updatedAt: (json['updatedAt'] as num?)?.toInt() ?? 0,
      );
}

/// Item listing entry within a vault.
class ItemSummary {
  const ItemSummary({
    required this.itemId,
    required this.name,
    required this.kind,
    this.needsRotation = false,
    this.tags = const <String>[],
    this.favorite = false,
    this.archived = false,
    this.trashed = false,
    this.hasTotp = false,
    this.hasPasskey = false,
    this.updatedAt = 0,
    this.deletedAt,
    this.vault = '',
    this.vaultName = '',
  });

  final String itemId;
  final String name;
  final String kind;
  final bool needsRotation;
  final List<String> tags;
  final bool favorite;
  final bool archived;
  final bool trashed;
  final bool hasTotp;
  final bool hasPasskey;
  final int updatedAt;
  final int? deletedAt;
  final String vault;
  final String vaultName;

  factory ItemSummary.fromJson(Map<String, dynamic> json) => ItemSummary(
        itemId: json['itemId'] as String? ?? json['item_id'] as String? ?? '',
        name: json['name'] as String? ?? '',
        kind: json['kind'] as String? ?? '#Secret',
        needsRotation: json['needsRotation'] as bool? ?? false,
        tags: (json['tags'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
        favorite: json['favorite'] as bool? ?? false,
        archived: json['archived'] as bool? ?? false,
        trashed: json['trashed'] as bool? ?? false,
        hasTotp: json['hasTotp'] as bool? ?? false,
        hasPasskey: json['hasPasskey'] as bool? ?? false,
        updatedAt: (json['updatedAt'] as num?)?.toInt() ?? 0,
        deletedAt: (json['deletedAt'] as num?)?.toInt(),
        vault: json['vault'] as String? ?? '',
        vaultName: json['vaultName'] as String? ?? '',
      );
}

/// One named field of an item.
class ItemField {
  const ItemField({
    required this.key,
    required this.value,
    this.derived = false,
  });

  final String key;
  final String value;
  final bool derived;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'key': key,
        'value': value,
        'derived': derived,
      };

  factory ItemField.fromJson(Map<String, dynamic> json) => ItemField(
        key: json['key'] as String? ?? '',
        value: json['value'] as String? ?? '',
        derived: json['derived'] as bool? ?? false,
      );
}

/// Display priority tier for a field within a CUE `#Type` schema.
enum FieldTier {
  primary('primary', 'Primary'),
  secondary('secondary', 'Secondary'),
  tertiary('tertiary', 'Tertiary');

  const FieldTier(this.wireName, this.label);
  final String wireName;
  final String label;

  /// Parses a wire tier string (`primary`, `secondary`, `tertiary`), defaulting to [primary].
  static FieldTier fromWire(String? raw) => switch (raw?.trim().toLowerCase()) {
        'secondary' => FieldTier.secondary,
        'tertiary' => FieldTier.tertiary,
        _ => FieldTier.primary,
      };
}

/// Field specification offered by a CUE item template.
class FieldSpec {
  const FieldSpec({
    required this.key,
    this.required = false,
    this.secret = false,
    this.multiline = false,
    this.hint,
    this.tier = FieldTier.primary,
  });

  final String key;
  final bool required;
  final bool secret;
  final bool multiline;
  final String? hint;
  final FieldTier tier;
}

/// Schema definition of one CUE item template.
class ItemTypeInfo {
  const ItemTypeInfo({
    required this.kind,
    required this.description,
    required this.fields,
    this.open = false,
  });

  final String kind;
  final String description;
  final List<FieldSpec> fields;
  final bool open;
}

/// Website URL or app URI binding on an item.
class UrlBindingEntry {
  const UrlBindingEntry({
    required this.url,
    this.mode = 'domain',
    this.label,
  });

  final String url;
  final String mode;
  final String? label;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'url': url,
        'mode': mode,
        if (label != null) 'label': label,
      };

  factory UrlBindingEntry.fromJson(Map<String, dynamic> json) => UrlBindingEntry(
        url: json['url'] as String? ?? '',
        mode: json['mode'] as String? ?? 'domain',
        label: json['label'] as String?,
      );
}

/// Custom field inside a [CustomSectionEntry].
class CustomFieldEntry {
  const CustomFieldEntry({
    required this.label,
    required this.value,
    this.kind = 'text',
  });

  final String label;
  final String value;
  final String kind;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'label': label,
        'value': value,
        'kind': kind,
      };

  factory CustomFieldEntry.fromJson(Map<String, dynamic> json) => CustomFieldEntry(
        label: json['label'] as String? ?? '',
        value: json['value'] as String? ?? '',
        kind: json['kind'] as String? ?? 'text',
      );
}

/// Titled group of custom fields.
class CustomSectionEntry {
  const CustomSectionEntry({
    required this.title,
    required this.fields,
  });

  final String title;
  final List<CustomFieldEntry> fields;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'title': title,
        'fields': fields.map((f) => f.toJson()).toList(),
      };

  factory CustomSectionEntry.fromJson(Map<String, dynamic> json) => CustomSectionEntry(
        title: json['title'] as String? ?? '',
        fields: (json['fields'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => CustomFieldEntry.fromJson(e as Map<String, dynamic>))
            .toList(),
      );
}

/// Non-secret metadata for an encrypted file attachment.
class AttachmentSummary {
  const AttachmentSummary({
    required this.blobId,
    required this.filename,
    required this.mimeType,
    required this.sizeBytes,
  });

  final String blobId;
  final String filename;
  final String mimeType;
  final int sizeBytes;

  factory AttachmentSummary.fromJson(Map<String, dynamic> json) => AttachmentSummary(
        blobId: json['blobId'] as String? ?? '',
        filename: json['filename'] as String? ?? '',
        mimeType: json['mimeType'] as String? ?? 'application/octet-stream',
        sizeBytes: (json['sizeBytes'] as num?)?.toInt() ?? 0,
      );
}

/// Full decrypted vault item.
class ItemDetail {
  const ItemDetail({
    required this.itemId,
    required this.name,
    required this.kind,
    required this.vault,
    required this.version,
    required this.fields,
    this.notes,
    this.needsRotation = false,
    this.tags = const <String>[],
    this.favorite = false,
    this.archived = false,
    this.trashed = false,
    this.urls = const <UrlBindingEntry>[],
    this.sections = const <CustomSectionEntry>[],
    this.attachments = const <AttachmentSummary>[],
    this.createdAt = 0,
    this.updatedAt = 0,
    this.deletedAt,
  });

  final String itemId;
  final String name;
  final String kind;
  final String vault;
  final int version;
  final List<ItemField> fields;
  final String? notes;
  final bool needsRotation;
  final List<String> tags;
  final bool favorite;
  final bool archived;
  final bool trashed;
  final List<UrlBindingEntry> urls;
  final List<CustomSectionEntry> sections;
  final List<AttachmentSummary> attachments;
  final int createdAt;
  final int updatedAt;
  final int? deletedAt;

  String? fieldValue(String key) {
    for (final f in fields) {
      if (f.key == key) return f.value;
    }
    return null;
  }

  factory ItemDetail.fromJson(Map<String, dynamic> json) => ItemDetail(
        itemId: json['itemId'] as String? ?? json['item_id'] as String? ?? '',
        name: json['name'] as String? ?? '',
        kind: json['kind'] as String? ?? '#Secret',
        vault: json['vault'] as String? ?? '',
        version: (json['version'] as num?)?.toInt() ?? 1,
        fields: (json['fields'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => ItemField.fromJson(e as Map<String, dynamic>))
            .toList(),
        notes: json['notes'] as String?,
        needsRotation: json['needsRotation'] as bool? ?? false,
        tags: (json['tags'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
        favorite: json['favorite'] as bool? ?? false,
        archived: json['archived'] as bool? ?? false,
        trashed: json['trashed'] as bool? ?? false,
        urls: (json['urls'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => UrlBindingEntry.fromJson(e as Map<String, dynamic>))
            .toList(),
        sections: (json['sections'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => CustomSectionEntry.fromJson(e as Map<String, dynamic>))
            .toList(),
        attachments: (json['attachments'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => AttachmentSummary.fromJson(e as Map<String, dynamic>))
            .toList(),
        createdAt: (json['createdAt'] as num?)?.toInt() ?? 0,
        updatedAt: (json['updatedAt'] as num?)?.toInt() ?? 0,
        deletedAt: (json['deletedAt'] as num?)?.toInt(),
      );
}

/// Rich item payload for creating or updating an item.
class RichItemInput {
  const RichItemInput({
    required this.name,
    required this.kind,
    required this.fields,
    this.notes,
    this.tags = const <String>[],
    this.favorite = false,
    this.archived = false,
    this.urls = const <UrlBindingEntry>[],
    this.sections = const <CustomSectionEntry>[],
  });

  final String name;
  final String kind;
  final List<ItemField> fields;
  final String? notes;
  final List<String> tags;
  final bool favorite;
  final bool archived;
  final List<UrlBindingEntry> urls;
  final List<CustomSectionEntry> sections;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'name': name,
        'kind': kind,
        'fields': fields.map((f) => f.toJson()).toList(),
        if (notes != null) 'notes': notes,
        'tags': tags,
        'favorite': favorite,
        'archived': archived,
        'urls': urls.map((u) => u.toJson()).toList(),
        'sections': sections.map((s) => s.toJson()).toList(),
      };
}

/// One historical version of an item.
class ItemHistoryVersion {
  const ItemHistoryVersion({
    required this.version,
    required this.authorDid,
    required this.authorDevice,
    required this.updatedAt,
    required this.name,
    required this.kind,
    required this.fields,
    this.notes,
    this.tags = const <String>[],
    this.favorite = false,
    this.archived = false,
    this.trashed = false,
    this.deleted = false,
    this.urls = const <UrlBindingEntry>[],
    this.sections = const <CustomSectionEntry>[],
    this.attachments = const <AttachmentSummary>[],
  });

  final int version;
  final String authorDid;
  final String authorDevice;
  final int updatedAt;
  final String name;
  final String kind;
  final List<ItemField> fields;
  final String? notes;
  final List<String> tags;
  final bool favorite;
  final bool archived;
  final bool trashed;
  final bool deleted;
  final List<UrlBindingEntry> urls;
  final List<CustomSectionEntry> sections;
  final List<AttachmentSummary> attachments;
}

/// One changed field between two item versions.
class ItemVersionDiffEntry {
  const ItemVersionDiffEntry({
    required this.key,
    required this.change,
    this.oldValue,
    this.newValue,
    this.secret = false,
  });

  final String key;
  final String change; // added, removed, changed
  final String? oldValue;
  final String? newValue;
  final bool secret;
}

/// One queued offline write in the encrypted outbox.
class PendingWriteSummary {
  const PendingWriteSummary({
    required this.id,
    required this.vault,
    required this.vaultName,
    required this.itemId,
    required this.itemName,
    required this.opKind,
    this.baseVersion,
    required this.createdAt,
    this.conflict,
  });

  final String id;
  final String vault;
  final String vaultName;
  final String itemId;
  final String itemName;
  final String opKind;
  final int? baseVersion;
  final int createdAt;
  final String? conflict;
}

/// Outbox conflict entry raised during flush.
class OutboxConflictEntry {
  const OutboxConflictEntry({
    required this.writeId,
    required this.vault,
    required this.itemId,
    required this.itemName,
    required this.reason,
  });

  final String writeId;
  final String vault;
  final String itemId;
  final String itemName;
  final String reason;
}

/// Result of flushing offline outbox writes.
class OutboxFlushSummary {
  const OutboxFlushSummary({
    required this.syncedCount,
    required this.conflictCount,
    required this.deferredCount,
    this.conflicts = const <OutboxConflictEntry>[],
    this.deferredReasons = const <String>[],
  });

  final int syncedCount;
  final int conflictCount;
  final int deferredCount;
  final List<OutboxConflictEntry> conflicts;
  final List<String> deferredReasons;
}

/// Competing concurrent branch of an item.
class ConflictBranch {
  const ConflictBranch({
    required this.digestHex,
    required this.version,
    required this.authorDid,
    required this.authorDevice,
    required this.updatedAt,
    required this.name,
    required this.fields,
    this.notes,
    required this.isWinner,
  });

  final String digestHex;
  final int version;
  final String authorDid;
  final String authorDevice;
  final int updatedAt;
  final String name;
  final List<ItemField> fields;
  final String? notes;
  final bool isWinner;
}

/// Concurrent multi-writer conflict on an item.
class VaultConflictEntry {
  const VaultConflictEntry({
    required this.vault,
    required this.itemId,
    required this.itemName,
    required this.branches,
  });

  final String vault;
  final String itemId;
  final String itemName;
  final List<ConflictBranch> branches;
}

/// Non-secret summary of a stored WebAuthn / FIDO2 passkey.
class PasskeySummary {
  const PasskeySummary({
    required this.vault,
    required this.vaultName,
    required this.itemId,
    required this.itemName,
    required this.rpId,
    this.rpName,
    required this.credentialIdB64,
    required this.userHandleB64,
    required this.userName,
    this.userDisplayName,
    required this.algorithm,
    required this.signCount,
    this.attached = false,
    this.needsRotation = false,
    this.createdAt = 0,
    this.updatedAt = 0,
  });

  final String vault;
  final String vaultName;
  final String itemId;
  final String itemName;
  final String rpId;
  final String? rpName;
  final String credentialIdB64;
  final String userHandleB64;
  final String userName;
  final String? userDisplayName;
  final int algorithm; // -48 ML-DSA-44, -49 ML-DSA-65, -50 ML-DSA-87, -7 ES256, -8 EdDSA, -257 RS256
  final int signCount;
  final bool attached;
  final bool needsRotation;
  final int createdAt;
  final int updatedAt;

  bool get isPostQuantum => algorithm == -48 || algorithm == -49 || algorithm == -50;

  String get algorithmLabel => switch (algorithm) {
        -48 => 'ML-DSA-44 (PQC)',
        -49 => 'ML-DSA-65 (PQC)',
        -50 => 'ML-DSA-87 (PQC)',
        -7 => 'ES256',
        -8 => 'EdDSA',
        -257 => 'RS256',
        _ => 'COSE $algorithm',
      };
}

/// Parameters for creating a new passkey.
class PasskeyCreateParams {
  const PasskeyCreateParams({
    required this.vault,
    required this.rpId,
    this.rpName,
    required this.userName,
    this.userDisplayName,
    this.algorithm = -49,
    this.attachToLogin,
  });

  final String vault;
  final String rpId;
  final String? rpName;
  final String userName;
  final String? userDisplayName;
  final int algorithm;
  final String? attachToLogin;
}

/// Unified export authorisation token mirroring `dern_core::export_auth::ExportAuthorization`.
class ExportAuthorization {
  ExportAuthorization._({
    required this.format,
    required this.acknowledgedRisk,
    required this.reauthenticatedAt,
    this.reauthPassphrase,
  });

  static const int maxAgeSeconds = 300;
  static const int maxFutureSkewSeconds = 60;

  final ExportFormatKind format;
  final bool acknowledgedRisk;
  final int reauthenticatedAt;
  final String? reauthPassphrase;

  /// Constructs and validates an [ExportAuthorization] token against [now].
  static ExportAuthorization issue({
    required ExportFormatKind format,
    required bool acknowledgedRisk,
    required int reauthenticatedAt,
    String? reauthPassphrase,
    DateTime? now,
  }) {
    final nowSecs = (now ?? DateTime.now()).toUtc().millisecondsSinceEpoch ~/ 1000;
    if (!acknowledgedRisk) {
      throw StateError('${format.wireName} export requires explicit risk acknowledgement.');
    }
    if (reauthenticatedAt <= 0) {
      throw StateError('${format.wireName} export requires local re-authentication.');
    }
    if (reauthenticatedAt > nowSecs && (reauthenticatedAt - nowSecs) > maxFutureSkewSeconds) {
      throw StateError('Export re-authentication timestamp exceeds allowed future clock skew.');
    }
    if (nowSecs > reauthenticatedAt && (nowSecs - reauthenticatedAt) > maxAgeSeconds) {
      throw StateError('Export re-authentication expired; re-authenticate again.');
    }
    return ExportAuthorization._(
      format: format,
      acknowledgedRisk: acknowledgedRisk,
      reauthenticatedAt: reauthenticatedAt,
      reauthPassphrase: reauthPassphrase,
    );
  }

  bool isValidFor(ExportFormatKind expectedFormat, {DateTime? now}) {
    if (format != expectedFormat || !acknowledgedRisk || reauthenticatedAt <= 0) {
      return false;
    }
    final nowSecs = (now ?? DateTime.now()).toUtc().millisecondsSinceEpoch ~/ 1000;
    if (reauthenticatedAt - nowSecs > maxFutureSkewSeconds) return false;
    if (nowSecs - reauthenticatedAt > maxAgeSeconds) return false;
    return true;
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
        'format': format.wireName,
        'acknowledgedRisk': acknowledgedRisk,
        'reauthenticatedAt': reauthenticatedAt,
        'reauthPassphrase': ?reauthPassphrase,
      };
}

/// Output of a re-auth-gated plaintext export.
class PlaintextExportResult {
  const PlaintextExportResult({
    required this.format,
    required this.contents,
    required this.securityWarning,
  });

  final String format;
  final String contents;
  final String securityWarning;
}

/// Watchtower security summary and score.
class WatchtowerSummaryInfo {
  const WatchtowerSummaryInfo({
    required this.overallScore,
    required this.totalItemsAudited,
    required this.totalPasswordsAudited,
    required this.breachedPasswords,
    required this.hibpUnavailable,
    required this.weakPasswords,
    required this.reusedPasswords,
    required this.insecureUrls,
    required this.missingTwoFactor,
    required this.passkeyUpgrades,
    required this.needsRotation,
    required this.expiredOrExpiringDocuments,
    required this.expiredVaultGrants,
    required this.revocationAlerts,
    required this.unconfirmedMembers,
    required this.expiringOauthSessions,
    required this.dismissedCount,
  });

  final int overallScore;
  final int totalItemsAudited;
  final int totalPasswordsAudited;
  final int breachedPasswords;
  final bool hibpUnavailable;
  final int weakPasswords;
  final int reusedPasswords;
  final int insecureUrls;
  final int missingTwoFactor;
  final int passkeyUpgrades;
  final int needsRotation;
  final int expiredOrExpiringDocuments;
  final int expiredVaultGrants;
  final int revocationAlerts;
  final int unconfirmedMembers;
  final int expiringOauthSessions;
  final int dismissedCount;
}

/// Related item sharing a reused password.
class WatchtowerRelatedItem {
  const WatchtowerRelatedItem({
    required this.vault,
    required this.vaultName,
    required this.itemId,
    required this.itemName,
  });

  final String vault;
  final String vaultName;
  final String itemId;
  final String itemName;
}

/// Actionable Watchtower finding.
class WatchtowerFindingInfo {
  const WatchtowerFindingInfo({
    required this.dismissalId,
    required this.category,
    required this.severity,
    required this.title,
    required this.detail,
    required this.recommendation,
    this.vault,
    this.vaultName,
    this.itemId,
    this.itemName,
    this.itemKind,
    this.subjectDid,
    this.serviceDomain,
    this.documentationUrl,
    this.breachCount,
    this.expiresAt,
    this.reuseGroup,
    this.relatedItems = const <WatchtowerRelatedItem>[],
  });

  final String dismissalId;
  final String category;
  final String severity; // critical, high, medium, low, info
  final String title;
  final String detail;
  final String recommendation;
  final String? vault;
  final String? vaultName;
  final String? itemId;
  final String? itemName;
  final String? itemKind;
  final String? subjectDid;
  final String? serviceDomain;
  final String? documentationUrl;
  final int? breachCount;
  final int? expiresAt;
  final int? reuseGroup;
  final List<WatchtowerRelatedItem> relatedItems;
}

/// Complete Watchtower report.
class WatchtowerReportInfo {
  const WatchtowerReportInfo({
    required this.auditedAt,
    required this.summary,
    required this.findings,
    required this.dismissedFindings,
    this.warnings = const <String>[],
  });

  final int auditedAt;
  final WatchtowerSummaryInfo summary;
  final List<WatchtowerFindingInfo> findings;
  final List<WatchtowerFindingInfo> dismissedFindings;
  final List<String> warnings;
}

/// Unified secret generator request parameters.
class GeneratorParams {
  const GeneratorParams.password({
    this.length = 20,
    this.uppercase = true,
    this.lowercase = true,
    this.digits = true,
    this.symbols = true,
    this.excludeAmbiguous = true,
    this.customCharset,
  })  : kind = GeneratorKind.password,
        words = 6,
        separator = '-',
        caseStyle = PassphraseWordCase.lower,
        includeNumber = false,
        includeSymbol = false,
        avoidTrivial = true,
        tokenFormat = ApiTokenFormat.base64Url,
        byteLen = 32,
        prefix = null,
        comment = '';

  const GeneratorParams.passphrase({
    this.words = 6,
    this.separator = '-',
    this.caseStyle = PassphraseWordCase.lower,
    this.includeNumber = false,
    this.includeSymbol = false,
  })  : kind = GeneratorKind.passphrase,
        length = 20,
        uppercase = true,
        lowercase = true,
        digits = true,
        symbols = true,
        excludeAmbiguous = true,
        customCharset = null,
        avoidTrivial = true,
        tokenFormat = ApiTokenFormat.base64Url,
        byteLen = 32,
        prefix = null,
        comment = '';

  const GeneratorParams.pin({
    this.length = 6,
    this.avoidTrivial = true,
  })  : kind = GeneratorKind.pin,
        uppercase = false,
        lowercase = false,
        digits = true,
        symbols = false,
        excludeAmbiguous = false,
        customCharset = null,
        words = 6,
        separator = '-',
        caseStyle = PassphraseWordCase.lower,
        includeNumber = false,
        includeSymbol = false,
        tokenFormat = ApiTokenFormat.base64Url,
        byteLen = 32,
        prefix = null,
        comment = '';

  const GeneratorParams.apiToken({
    this.tokenFormat = ApiTokenFormat.base64Url,
    this.byteLen = 32,
    this.prefix,
  })  : kind = GeneratorKind.apiToken,
        length = 32,
        uppercase = true,
        lowercase = true,
        digits = true,
        symbols = false,
        excludeAmbiguous = false,
        customCharset = null,
        words = 6,
        separator = '-',
        caseStyle = PassphraseWordCase.lower,
        includeNumber = false,
        includeSymbol = false,
        avoidTrivial = true,
        comment = '';

  const GeneratorParams.sshEd25519({this.comment = ''})
      : kind = GeneratorKind.sshEd25519,
        length = 32,
        uppercase = true,
        lowercase = true,
        digits = true,
        symbols = false,
        excludeAmbiguous = false,
        customCharset = null,
        words = 6,
        separator = '-',
        caseStyle = PassphraseWordCase.lower,
        includeNumber = false,
        includeSymbol = false,
        avoidTrivial = true,
        tokenFormat = ApiTokenFormat.base64Url,
        byteLen = 32,
        prefix = null;

  const GeneratorParams.sshMldsa44Ed25519({this.comment = ''})
      : kind = GeneratorKind.sshMldsa44Ed25519,
        length = 32,
        uppercase = true,
        lowercase = true,
        digits = true,
        symbols = false,
        excludeAmbiguous = false,
        customCharset = null,
        words = 6,
        separator = '-',
        caseStyle = PassphraseWordCase.lower,
        includeNumber = false,
        includeSymbol = false,
        avoidTrivial = true,
        tokenFormat = ApiTokenFormat.base64Url,
        byteLen = 32,
        prefix = null;

  final GeneratorKind kind;
  final int length;
  final bool uppercase;
  final bool lowercase;
  final bool digits;
  final bool symbols;
  final bool excludeAmbiguous;
  final String? customCharset;
  final int words;
  final String separator;
  final PassphraseWordCase caseStyle;
  final bool includeNumber;
  final bool includeSymbol;
  final bool avoidTrivial;
  final ApiTokenFormat tokenFormat;
  final int byteLen;
  final String? prefix;
  final String comment;

  Map<String, dynamic> toJson() => switch (kind) {
        GeneratorKind.password => <String, dynamic>{
            'kind': kind.wireName,
            'length': length,
            'uppercase': uppercase,
            'lowercase': lowercase,
            'digits': digits,
            'symbols': symbols,
            'excludeAmbiguous': excludeAmbiguous,
            'customCharset': ?customCharset,
          },
        GeneratorKind.passphrase => <String, dynamic>{
            'kind': kind.wireName,
            'words': words,
            'separator': separator,
            'caseStyle': caseStyle.wireName,
            'includeNumber': includeNumber,
            'includeSymbol': includeSymbol,
          },
        GeneratorKind.pin => <String, dynamic>{
            'kind': kind.wireName,
            'length': length,
            'avoidTrivial': avoidTrivial,
          },
        GeneratorKind.apiToken => <String, dynamic>{
            'kind': kind.wireName,
            'tokenFormat': tokenFormat.wireName,
            'format': tokenFormat.wireName,
            'byteLen': byteLen,
            'prefix': ?prefix,
          },
        GeneratorKind.sshEd25519 || GeneratorKind.sshMldsa44Ed25519 => <String, dynamic>{
            'kind': kind.wireName,
            'comment': comment,
          },
      };
}

/// Live entropy and strength metrics.
class GeneratorStrengthInfo {
  const GeneratorStrengthInfo({
    required this.theoreticalBits,
    required this.shannonBits,
    required this.effectiveBits,
    required this.level,
    required this.poolSize,
  });

  final double theoreticalBits;
  final double shannonBits;
  final double effectiveBits;
  final StrengthLevel level;
  final int poolSize;
}

/// Generated secret output and strength breakdown.
class GeneratedSecretInfo {
  const GeneratedSecretInfo({
    required this.kind,
    required this.value,
    this.publicValue,
    this.fingerprint,
    required this.strength,
  });

  final GeneratorKind kind;
  final String value;
  final String? publicValue;
  final String? fingerprint;
  final GeneratorStrengthInfo strength;
}

/// Locally stored generator history entry (pruned after 30 days).
class GeneratorHistoryInfo {
  const GeneratorHistoryInfo({
    required this.id,
    required this.kind,
    required this.value,
    this.domain,
    required this.createdAt,
  });

  final String id;
  final GeneratorKind kind;
  final String value;
  final String? domain;
  final int createdAt;
}

/// Item count by CUE type in an import preview.
class ImportTypeCount {
  const ImportTypeCount({required this.kind, required this.count});
  final String kind;
  final int count;
}

/// Planned destination vault summary in an import preview.
class PlannedImportVaultInfo {
  const PlannedImportVaultInfo({
    required this.name,
    required this.itemCount,
    required this.attachmentCount,
    required this.passkeyCount,
    required this.typeCounts,
  });

  final String name;
  final int itemCount;
  final int attachmentCount;
  final int passkeyCount;
  final List<ImportTypeCount> typeCounts;
}

/// Duplicate conflict discovered during dry-run import preview.
class ImportConflictInfo {
  const ImportConflictInfo({
    required this.vaultName,
    required this.itemIndex,
    required this.importedName,
    required this.importedKind,
    required this.existingItemId,
    required this.existingName,
    required this.reason,
    required this.suggestedPolicy,
  });

  final String vaultName;
  final int itemIndex;
  final String importedName;
  final String importedKind;
  final String existingItemId;
  final String existingName;
  final String reason;
  final ImportDuplicatePolicy suggestedPolicy;
}

/// Warning produced during import parsing or application.
class ImportWarningInfo {
  const ImportWarningInfo({
    this.vaultName,
    this.itemName,
    required this.code,
    required this.message,
  });

  final String? vaultName;
  final String? itemName;
  final String code;
  final String message;
}

/// Dry-run preview of an import payload.
class ImportPreviewInfo {
  const ImportPreviewInfo({
    required this.source,
    required this.sourceLabel,
    required this.isPlaintextSource,
    required this.plannedVaults,
    required this.totalItems,
    required this.totalAttachments,
    required this.totalAttachmentBytes,
    required this.totalPasskeys,
    required this.typeBreakdown,
    required this.conflicts,
    required this.warnings,
    required this.securityReminder,
  });

  final String source;
  final String sourceLabel;
  final bool isPlaintextSource;
  final List<PlannedImportVaultInfo> plannedVaults;
  final int totalItems;
  final int totalAttachments;
  final int totalAttachmentBytes;
  final int totalPasskeys;
  final List<ImportTypeCount> typeBreakdown;
  final List<ImportConflictInfo> conflicts;
  final List<ImportWarningInfo> warnings;
  final String securityReminder;
}

/// Summary of an applied import.
class ImportApplyResult {
  const ImportApplyResult({
    required this.createdVaults,
    required this.writtenItems,
    required this.skippedItems,
    required this.mergedItems,
    required this.uploadedAttachments,
    required this.importedPasskeys,
    required this.warnings,
  });

  final List<String> createdVaults;
  final int writtenItems;
  final int skippedItems;
  final int mergedItems;
  final int uploadedAttachments;
  final int importedPasskeys;
  final List<ImportWarningInfo> warnings;
}

/// Authenticated header of a `.dern-backup` archive.
class DernBackupHeaderInfo {
  const DernBackupHeaderInfo({
    required this.format,
    required this.version,
    required this.createdAt,
    this.accountDid,
    required this.kdf,
    required this.cipher,
  });

  final String format;
  final int version;
  final int createdAt;
  final String? accountDid;
  final String kdf;
  final String cipher;
}

/// Enrolled device of an account, including vouch lineage.
class DeviceSummary {
  const DeviceSummary({
    required this.id,
    required this.name,
    required this.kind,
    required this.thisDevice,
    this.issuerId,
    this.issuerName,
    required this.revoked,
  });

  final String id;
  final String name;
  final String kind;
  final bool thisDevice;
  final String? issuerId;
  final String? issuerName;
  final bool revoked;
}

/// Impact preview before revoking a device.
class RevokePreview {
  const RevokePreview({
    required this.targetId,
    required this.targetName,
    required this.cascadeRevoked,
    required this.wouldRevokeThisDevice,
  });

  final String targetId;
  final String targetName;
  final List<DeviceSummary> cascadeRevoked;
  final bool wouldRevokeThisDevice;
}

/// Outcome of revoking a device and rotating owned vaults.
class RevokeDeviceResult {
  const RevokeDeviceResult({
    required this.rotatedVaults,
    required this.failedVaults,
    required this.cascadeRevokedIds,
  });

  final List<String> rotatedVaults;
  final List<String> failedVaults;
  final List<String> cascadeRevokedIds;
}

/// Vault member summary.
class MemberInfo {
  const MemberInfo({
    required this.did,
    required this.role,
    this.expiresAt,
    required this.expired,
    required this.confirmed,
    required this.me,
  });

  final String did;
  final String role;
  final int? expiresAt;
  final bool expired;
  final bool confirmed;
  final bool me;
}

/// Out-of-band account root fingerprint check.
class AccountCheck {
  const AccountCheck({
    required this.did,
    required this.fingerprint,
    required this.confirmed,
  });

  final String did;
  final String fingerprint;
  final bool confirmed;
}

/// Share invite generated after sharing a vault or item.
class ShareInvite {
  const ShareInvite({required this.reference, required this.anchor});
  final String reference;
  final String anchor;
}

/// Interactive QR pairing session state.
class PairingSessionInfo {
  const PairingSessionInfo({
    required this.ticket,
    required this.sasCode,
    this.peerName,
    this.peerKind,
    this.completed = false,
    this.state = '',
    this.error,
  });

  final String ticket;
  final String sasCode;
  final String? peerName;
  final String? peerKind;
  final bool completed;
  final String state;
  final String? error;
}

/// Per-device Travel Mode state.
class TravelModeState {
  const TravelModeState({
    required this.enabled,
    required this.safeVaults,
    required this.updatedAt,
    this.enabledAt,
  });

  final bool enabled;
  final Set<String> safeVaults;
  final int updatedAt;
  final int? enabledAt;
}

/// Summary of local vault purge when enabling Travel Mode.
class TravelPurgeReport {
  const TravelPurgeReport({
    required this.state,
    required this.purgedVaults,
    required this.retainedVaults,
  });

  final TravelModeState state;
  final List<String> purgedVaults;
  final List<String> retainedVaults;
}

/// Summary of re-syncing vaults when disabling Travel Mode.
class TravelDisableReport {
  const TravelDisableReport({
    required this.state,
    required this.syncedVaults,
    required this.failedVaults,
  });

  final TravelModeState state;
  final List<String> syncedVaults;
  final List<String> failedVaults;
}

/// Signed, hash-chained team audit log entry.
class AuditEntryInfo {
  const AuditEntryInfo({
    required this.vault,
    required this.seq,
    required this.timestamp,
    required this.action,
    required this.actorDid,
    required this.actorDevice,
    this.target,
    this.metadata = const <String, String>{},
    this.prevHash,
    required this.entryHash,
    required this.verified,
  });

  final String vault;
  final int seq;
  final int timestamp;
  final AuditActionKind action;
  final String actorDid;
  final String actorDevice;
  final String? target;
  final Map<String, String> metadata;
  final String? prevHash;
  final String entryHash;
  final bool verified;
}

/// Verified audit chain and SIEM JSONL payload.
class AuditChainInfo {
  const AuditChainInfo({
    required this.vault,
    required this.entries,
    required this.jsonl,
    required this.chainValid,
  });

  final String vault;
  final List<AuditEntryInfo> entries;
  final String jsonl;
  final bool chainValid;
}

/// One Shamir M-of-N recovery share token (`dern-share:...`).
class ShamirShareInfo {
  const ShamirShareInfo({
    required this.index,
    required this.threshold,
    required this.total,
    required this.commitmentHex,
    required this.shareDigestHex,
    required this.encodedToken,
    this.recipientDid,
  });

  final int index;
  final int threshold;
  final int total;
  final String commitmentHex;
  final String shareDigestHex;
  final String encodedToken;
  final String? recipientDid;
}

/// Result of splitting a secret into M-of-N Shamir shares.
class ShamirSplitResult {
  const ShamirSplitResult({
    required this.threshold,
    required this.total,
    required this.commitmentHex,
    required this.shares,
  });

  final int threshold;
  final int total;
  final String commitmentHex;
  final List<ShamirShareInfo> shares;
}

/// Result of reconstructing a secret from >= M Shamir shares.
class ShamirCombineResult {
  const ShamirCombineResult({
    required this.recoveredSecret,
    required this.commitmentVerified,
    required this.sharesUsed,
  });

  final String recoveredSecret;
  final bool commitmentVerified;
  final int sharesUsed;
}

/// In-memory-only Web companion connection status (`127.0.0.1`).
class CompanionHealth {
  const CompanionHealth({
    required this.ok,
    required this.protocol,
    required this.state,
    required this.baseUrl,
  });

  final bool ok;
  final String protocol;
  final String state; // locked, unlocked, unavailable
  final String baseUrl;
}

/// File bytes and filename selected by the user for import.
class PickedImportFile {
  const PickedImportFile({
    required this.filename,
    required this.bytes,
  });

  final String filename;
  final Uint8List bytes;
}

/// Structured contact snapshot returned by the native OS contact picker.
class SystemContactInfo {
  const SystemContactInfo({
    this.contactUri,
    this.lookupKey,
    required this.displayName,
    this.givenName,
    this.familyName,
    this.emails = const <String>[],
    this.phones = const <String>[],
    this.company,
    this.jobTitle,
    this.street,
    this.city,
    this.state,
    this.postalCode,
    this.country,
    this.website,
    this.note,
  });

  final String? contactUri;
  final String? lookupKey;
  final String displayName;
  final String? givenName;
  final String? familyName;
  final List<String> emails;
  final List<String> phones;
  final String? company;
  final String? jobTitle;
  final String? street;
  final String? city;
  final String? state;
  final String? postalCode;
  final String? country;
  final String? website;
  final String? note;

  factory SystemContactInfo.fromJson(Map<String, dynamic> json) {
    List<String> strList(Object? raw) {
      if (raw is! List) return const <String>[];
      return raw
          .map((e) => e?.toString().trim() ?? '')
          .where((s) => s.isNotEmpty)
          .toList();
    }

    String? optStr(String key) {
      final v = json[key]?.toString().trim();
      return (v == null || v.isEmpty) ? null : v;
    }

    final emails = strList(json['emails']);
    final phones = strList(json['phones']);
    final display = optStr('displayName') ??
        (emails.isNotEmpty ? emails.first : null) ??
        (phones.isNotEmpty ? phones.first : null) ??
        'My Contact Card';

    return SystemContactInfo(
      contactUri: optStr('contactUri'),
      lookupKey: optStr('lookupKey'),
      displayName: display,
      givenName: optStr('givenName'),
      familyName: optStr('familyName'),
      emails: emails,
      phones: phones,
      company: optStr('company'),
      jobTitle: optStr('jobTitle'),
      street: optStr('street'),
      city: optStr('city'),
      state: optStr('state'),
      postalCode: optStr('postalCode'),
      country: optStr('country'),
      website: optStr('website'),
      note: optStr('note'),
    );
  }

  /// Maps this system contact into CUE `#Identity` item fields.
  List<ItemField> toIdentityFields() {
    var first = givenName?.trim() ?? '';
    var last = familyName?.trim() ?? '';
    if (first.isEmpty && last.isEmpty) {
      final parts = displayName
          .trim()
          .split(RegExp(r'\s+'))
          .where((s) => s.isNotEmpty)
          .toList();
      if (parts.isNotEmpty) {
        first = parts.first;
        if (parts.length > 1) {
          last = parts.sublist(1).join(' ');
        }
      }
    }
    if (first.isEmpty) first = displayName;
    if (last.isEmpty) last = first;

    final out = <ItemField>[
      ItemField(key: 'firstName', value: first),
      ItemField(key: 'lastName', value: last),
      if (emails.isNotEmpty) ItemField(key: 'email', value: emails.first),
      if (phones.isNotEmpty) ItemField(key: 'phone', value: phones.first),
      if (company != null && company!.isNotEmpty)
        ItemField(key: 'company', value: company!),
      if (jobTitle != null && jobTitle!.isNotEmpty)
        ItemField(key: 'jobTitle', value: jobTitle!),
      if (street != null && street!.isNotEmpty)
        ItemField(key: 'street', value: street!),
      if (city != null && city!.isNotEmpty)
        ItemField(key: 'city', value: city!),
      if (state != null && state!.isNotEmpty)
        ItemField(key: 'region', value: state!),
      if (postalCode != null && postalCode!.isNotEmpty)
        ItemField(key: 'postalCode', value: postalCode!),
      if (country != null && country!.isNotEmpty)
        ItemField(key: 'country', value: country!),
      if (website != null && website!.isNotEmpty)
        ItemField(key: 'website', value: website!),
    ];
    return out;
  }
}

/// Non-secret pointer linking the device's system contact to a Dern `#Identity` card.
class ContactCardLink {
  const ContactCardLink({
    required this.vault,
    required this.itemId,
    this.systemContactUri,
    this.systemLookupKey,
    this.systemDisplayName,
    this.lastSyncedAt,
  });

  final String vault;
  final String itemId;
  final String? systemContactUri;
  final String? systemLookupKey;
  final String? systemDisplayName;
  final int? lastSyncedAt;

  Map<String, dynamic> toJson() => <String, dynamic>{
        'vault': vault,
        'itemId': itemId,
        'systemContactUri': ?systemContactUri,
        'systemLookupKey': ?systemLookupKey,
        'systemDisplayName': ?systemDisplayName,
        'lastSyncedAt': ?lastSyncedAt,
      };

  static ContactCardLink? fromJson(Map<String, dynamic>? json) {
    if (json == null) return null;
    final vault = (json['vault'] as String? ?? '').trim();
    final itemId = (json['itemId'] as String? ?? '').trim();
    if (vault.isEmpty || itemId.isEmpty) return null;
    return ContactCardLink(
      vault: vault,
      itemId: itemId,
      systemContactUri: json['systemContactUri'] as String?,
      systemLookupKey: json['systemLookupKey'] as String?,
      systemDisplayName: json['systemDisplayName'] as String?,
      lastSyncedAt: (json['lastSyncedAt'] as num?)?.toInt(),
    );
  }
}
