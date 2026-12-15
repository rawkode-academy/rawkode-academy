import 'dart:typed_data';
import 'models.dart';

/// Verified account recovery metadata. Never contains raw credential IDs.
typedef RecoveryPasskeys = ({String revision, List<String> handles});

/// What a recovery passkey change did: the verified handle for a test, and
/// the owned vaults (`vault: reason`) a change that took effect could not
/// rotate.
typedef RecoveryPasskeyResult = ({String? handle, List<String> failedVaults});

enum RecoveryAction { test, add, replace, remove }

/// Error raised by any [DernBridge] backend.
class DernBridgeException implements Exception {
  const DernBridgeException(
    this.message, {
    this.code = 'failed',
    this.sessionExpired = false,
    this.isOffline = false,
    this.isUnsupportedInMode = false,
  });

  final String message;
  final String code;
  final bool sessionExpired;
  final bool isOffline;
  final bool isUnsupportedInMode;

  @override
  String toString() => message;
}

/// Unified asynchronous backend interface covering every Dern capability across
/// native Android/iOS UniFFI (`MethodChannelBridge`), local companion HTTP
/// (`WebCompanionBridge`), and the interactive in-memory `PreviewBridge`.
abstract class DernBridge {
  BackendMode get mode;

  // ── Lifecycle, onboarding, recovery, and accounts ─────────────────────────────
  Future<DeviceStatus> status();
  Future<UnlockMethod?> unlockMethod();
  Future<AccountInfo> createWithPasskeys({
    required String handle,
    required int count,
    required String deviceName,
    required KeyringProtection protection,
  });
  Future<AccountInfo> pair({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
    String? ticket,
  });
  Future<AccountInfo> recoverWithPasskey({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
  });
  Future<AccountInfo> unlock(KeyringProtection protection);
  Future<void> lock();
  /// Reseals the keyring with [protection]. The current secret must open the
  /// keyring first: [currentPassphrase] when it is passphrase-sealed, or a
  /// biometric unwrap of the stored device key otherwise.
  Future<void> changeProtection(KeyringProtection protection, {String? currentPassphrase});
  Future<void> reauthorize();
  void setPendingSignInListener(void Function(String? url)? listener);
  Future<void> submitOAuthCallback(String callbackUrl);
  Future<void> cancelPendingOAuth();
  Future<void> openSignInUrl(String url);
  Future<AccountInfo> account();
  Future<List<AccountProfileSummary>> listAccounts();
  Future<AccountInfo> switchAccount(String did);
  Future<String> trustAnchor();

  // ── PDS purge (danger zone & onboarding reset) ────────────────────────────
  Future<PdsPurgePlan> previewPurgePds();
  /// Purges the active account's Dern data from its PDS and resets this
  /// device. The current unlock secret must open the keyring first:
  /// [reauthPassphrase] for a passphrase-sealed keyring, or a biometric
  /// unwrap of the device key.
  Future<PdsPurgeSummary> purgePdsAndReset(String confirmDid, {String? reauthPassphrase});
  Future<PdsPurgePlan> previewPurgePdsWithSignIn(String handle);
  Future<PdsPurgeSummary> purgePdsWithSignIn({
    required String handle,
    required String confirmDid,
  });

  // ── Vaults, items, search, history, attachments, trash/archive, outbox ────
  Future<List<VaultSummary>> vaults();
  Future<List<VaultSummary>> cachedVaults();
  Future<VaultSummary> syncVault(String vault);
  Future<VaultSummary> createVault({required String name, required bool personal});
  Future<List<ItemSummary>> items(String vault);
  Future<List<ItemSummary>> archivedItems(String vault);
  Future<List<ItemSummary>> trashedItems(String vault);
  Future<List<SearchItemSummary>> searchItems(String query);
  Future<ItemDetail> item(String vault, String nameOrId);
  Future<List<ItemTypeInfo>> itemTypes(String vault);
  Future<ItemDetail> putRichItem(String vault, RichItemInput input);
  Future<void> deleteItem(String vault, String name);
  Future<void> trashItem(String vault, String nameOrId);
  Future<void> restoreTrashedItem(String vault, String nameOrId);
  Future<void> purgeTrashedItem(String vault, String nameOrId);
  Future<void> setItemFavorite(String vault, String nameOrId, bool favorite);
  Future<void> setItemArchived(String vault, String nameOrId, bool archived);
  Future<List<ItemHistoryVersion>> itemHistory(String vault, String nameOrId);
  Future<List<ItemVersionDiffEntry>> itemVersionDiff(
    String vault,
    String nameOrId,
    int fromVersion,
    int toVersion,
  );
  Future<ItemDetail> restoreItemVersion(String vault, String nameOrId, int version);
  Future<AttachmentSummary> uploadAttachment(
    String vault,
    String nameOrId,
    String filename,
    String mimeType,
    Uint8List data,
  );
  Future<Uint8List> downloadAttachment(String vault, String nameOrId, String blobId);
  Future<void> deleteAttachment(String vault, String nameOrId, String blobId);
  Future<List<PendingWriteSummary>> pendingWrites({String? vault});
  Future<PendingWriteSummary> queueOfflineWrite({
    required String vault,
    String? itemId,
    required String opKind,
    RichItemInput? item,
  });
  Future<OutboxFlushSummary> flushOutbox({String? vault});
  Future<void> dropPendingWrite(String writeId);
  Future<void> resolveOutboxConflict(String writeId, bool keepLocal);
  Future<List<VaultConflictEntry>> vaultConflicts(String vault);
  Future<void> resolveVaultConflict(String vault, String itemId, String branchDigestHex);

  // ── Passkeys (including PQC ML-DSA) & re-auth export ──────────────────────
  Future<List<PasskeySummary>> listPasskeys({String? vault, String? rpId});
  Future<PasskeySummary> createPasskey(PasskeyCreateParams params);
  Future<void> deletePasskey(String vault, String itemNameOrId, {String? credentialIdB64});
  Future<String> exportPasskeysCxf({String? vault, required ExportAuthorization auth});
  Future<List<PasskeySummary>> importPasskeysCxf(String vault, String cxfJson);

  // ── Watchtower & unified generator ────────────────────────────────────────
  Future<WatchtowerReportInfo> runWatchtower({
    bool checkBreaches = true,
    bool includeArchived = false,
  });
  Future<void> dismissWatchtowerAlert(String dismissalId, {required bool dismiss});
  Future<GeneratedSecretInfo> generateSecret(
    GeneratorParams params, {
    String? domain,
    bool recordInHistory = true,
  });
  Future<GeneratorStrengthInfo> measureSecretStrength(String secret);
  Future<List<GeneratorHistoryInfo>> generatorHistory({int? limit});
  Future<void> clearGeneratorHistory();

  // ── Importers, .dern-backup, & re-auth-gated plaintext export ─────────────
  Future<ImportPreviewInfo> previewImport({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    Uint8List? keyfileBytes,
    String? defaultVaultName,
  });
  Future<ImportApplyResult> applyImport({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    Uint8List? keyfileBytes,
    String? defaultVaultName,
    ImportDuplicatePolicy duplicatePolicy = ImportDuplicatePolicy.createConflictCopy,
    bool sharedNewVaults = false,
    bool continueOnItemError = true,
  });
  /// Seals every readable vault under [backupPassword]. The current unlock
  /// secret must open the keyring first: [reauthPassphrase] for a
  /// passphrase-sealed keyring, or a biometric unwrap of the device key.
  Future<Uint8List> exportDernBackup(String backupPassword, {String? reauthPassphrase});
  Future<DernBackupHeaderInfo> inspectDernBackup(Uint8List backupBytes);
  Future<ImportApplyResult> restoreDernBackup({
    required Uint8List backupBytes,
    required String backupPassword,
    ImportDuplicatePolicy duplicatePolicy = ImportDuplicatePolicy.createConflictCopy,
    bool sharedNewVaults = false,
  });
  /// A CSV export neutralises spreadsheet formulas unless [exactCsv] is set,
  /// which only a migration to another password manager should ask for.
  Future<PlaintextExportResult> exportPlaintextAuthorized({
    required ExportFormatKind format,
    required ExportAuthorization auth,
    bool exactCsv = false,
  });

  // ── Devices, vouch cascade, QR pairing, & vault sharing ───────────────────
  Future<List<DeviceSummary>> devices();
  Future<RevokePreview> previewRevokeDevice(String deviceId);
  Future<RecoveryPasskeys> recoveryPasskeys();
  Future<RecoveryPasskeyResult> manageRecoveryPasskey(
    RecoveryAction action, String revision, {String? target}
  );

  /// Returns the owned vaults (`vault: reason`) that could not be rotated;
  /// the replacement has taken effect either way.
  Future<List<String>> replacePasskeys(int count);
  Future<RevokeDeviceResult> revokeDeviceWithPasskey({
    required String deviceId,
  });
  Future<PairingSessionInfo> startAddDevice({String? ticket});
  Future<PairingSessionInfo?> pollAddDevice();
  Future<DeviceSummary> approveAddDevice(PairingSessionInfo session, bool approve);
  Future<void> cancelAddDevice();
  Future<AccountCheck> checkAccount(String handleOrDid);
  Future<AccountCheck> checkVaultOwner(String reference);
  Future<void> confirmAccount(String did, String fingerprint);
  Future<ShareInvite> shareVault({
    required String vault,
    required String did,
    required String role,
    int? expiresInSeconds,
  });
  Future<ShareInvite> shareItem({
    required String vault,
    required String name,
    required String did,
    required String role,
    int? expiresInSeconds,
  });
  Future<VaultSummary> joinVault({required String reference, String? fingerprint});
  Future<List<MemberInfo>> members(String vault);
  Future<int> unshareVault(String vault, String did);
  Future<int> rotateVault(String vault);
  Future<List<String>> sweepVault(String vault);

  // ── Enterprise: Travel Mode, Audit Log, & Shamir M-of-N ───────────────────
  Future<TravelModeState> travelModeState();
  Future<TravelModeState> setVaultSafeForTravel(String vault, {required bool safe});
  Future<TravelPurgeReport> enableTravelMode();
  Future<TravelDisableReport> disableTravelMode();
  Future<AuditChainInfo> auditLog(String vault);
  Future<AuditEntryInfo> appendAuditEvent({
    required String vault,
    required AuditActionKind action,
    String? target,
    Map<String, String> metadata = const <String, String>{},
  });
  Future<ShamirSplitResult> splitShamirShares({
    required String secret,
    required int threshold,
    required int total,
    List<String> recipientDids = const <String>[],
  });
  Future<ShamirCombineResult> combineShamirShares(List<String> encodedShares);
}
