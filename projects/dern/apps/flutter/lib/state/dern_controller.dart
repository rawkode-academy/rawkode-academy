import 'package:flutter/foundation.dart';

import '../bridge/dern_bridge.dart';
import '../bridge/method_channel_bridge.dart';
import '../bridge/models.dart';
import '../bridge/preview_bridge.dart';
import '../bridge/web_companion_bridge.dart';
import '../security/security_controller.dart';

/// Primary application state coordinator wrapping the active [DernBridge]
/// (`MethodChannelBridge`, `WebCompanionBridge`, or `PreviewBridge`) and
/// [SecurityController].
class DernController extends ChangeNotifier {
  DernController({
    DernBridge? bridge,
    SecurityController? security,
  })  : _bridge = bridge ?? _defaultBridge(),
        security = security ?? SecurityController() {
    _bridge.setPendingSignInListener(_onPendingSignInChanged);
    if (_bridge case final MethodChannelBridge nativeBridge) {
      this.security.attachClipboardPort(nativeBridge.nativeClipboardPort);
    }
    this.security.onAutoLockTriggered = () {
      _wipeDecryptedState();
      _status = DeviceStatus.locked;
      notifyListeners();
    };
  }

  static DernBridge _defaultBridge() {
    if (kIsWeb) {
      return PreviewBridge();
    }
    return MethodChannelBridge();
  }

  DernBridge _bridge;
  final SecurityController security;

  DernBridge get bridge => _bridge;
  BackendMode get backendMode => _bridge.mode;
  bool get isPreviewSandbox => _bridge.mode == BackendMode.previewSandbox;
  bool get isWebCompanion => _bridge.mode == BackendMode.webCompanion;

  DeviceStatus _status = DeviceStatus.notSetUp;
  UnlockMethod? _unlockMethod;
  bool _busy = false;
  String? _error;
  String? _notice;
  String? _pendingSignInUrl;
  String? _oauthCallbackError;

  AccountInfo? _account;
  List<AccountProfileSummary> _profiles = <AccountProfileSummary>[];
  String? _trustAnchor;
  Init2skdResult? _pendingEmergencyKit;

  List<VaultSummary> _vaults = <VaultSummary>[];
  VaultSummary? _selectedVault;
  List<ItemSummary> _items = <ItemSummary>[];
  List<ItemSummary> _archivedItems = <ItemSummary>[];
  List<ItemSummary> _trashedItems = <ItemSummary>[];
  ItemListFilter _itemFilter = ItemListFilter.active;
  ItemDetail? _selectedItem;
  List<ItemTypeInfo> _itemTypes = <ItemTypeInfo>[];
  List<SearchItemSummary> _allSearchableItems = <SearchItemSummary>[];
  List<SearchItemSummary> _searchHits = <SearchItemSummary>[];
  String _searchQuery = '';

  List<PasskeySummary> _passkeys = <PasskeySummary>[];
  WatchtowerReportInfo? _watchtowerReport;
  List<GeneratorHistoryInfo> _generatorHistory = <GeneratorHistoryInfo>[];
  List<DeviceSummary> _devices = <DeviceSummary>[];
  List<PendingWriteSummary> _pendingWrites = <PendingWriteSummary>[];
  List<VaultConflictEntry> _conflicts = <VaultConflictEntry>[];
  TravelModeState _travelMode = const TravelModeState(
    enabled: false,
    safeVaults: <String>{},
    updatedAt: 0,
  );
  AuditChainInfo? _auditChain;

  PdsPurgePlan? _pdsPurgePlan;
  PdsPurgeSummary? _lastPdsPurge;
  CompanionHealth? _companionHealth;

  DeviceStatus get status => _status;
  UnlockMethod? get unlockMethod => _unlockMethod;
  bool get busy => _busy;
  String? get error => _error;
  String? get notice => _notice;
  String? get pendingSignInUrl => _pendingSignInUrl;
  String? get oauthCallbackError => _oauthCallbackError;
  AccountInfo? get account => _account;
  List<AccountProfileSummary> get profiles => _profiles;
  String? get trustAnchor => _trustAnchor;
  Init2skdResult? get pendingEmergencyKit => _pendingEmergencyKit;
  List<VaultSummary> get vaults => _vaults;
  VaultSummary? get selectedVault => _selectedVault;
  List<ItemSummary> get items => _items;
  List<ItemSummary> get archivedItems => _archivedItems;
  List<ItemSummary> get trashedItems => _trashedItems;
  ItemListFilter get itemFilter => _itemFilter;
  ItemDetail? get selectedItem => _selectedItem;
  List<ItemTypeInfo> get itemTypes => _itemTypes;
  List<SearchItemSummary> get searchHits => _searchHits;
  String get searchQuery => _searchQuery;
  List<PasskeySummary> get passkeys => _passkeys;
  WatchtowerReportInfo? get watchtowerReport => _watchtowerReport;
  List<GeneratorHistoryInfo> get generatorHistory => _generatorHistory;
  List<DeviceSummary> get devices => _devices;
  List<PendingWriteSummary> get pendingWrites => _pendingWrites;
  List<VaultConflictEntry> get conflicts => _conflicts;
  TravelModeState get travelMode => _travelMode;
  AuditChainInfo? get auditChain => _auditChain;
  PdsPurgePlan? get pdsPurgePlan => _pdsPurgePlan;
  PdsPurgeSummary? get lastPdsPurge => _lastPdsPurge;
  CompanionHealth? get companionHealth => _companionHealth;

  void _onPendingSignInChanged(String? url) {
    final clean = url?.trim();
    _pendingSignInUrl = (clean != null && clean.isNotEmpty) ? clean : null;
    if (_pendingSignInUrl == null) {
      _oauthCallbackError = null;
    }
    notifyListeners();
  }

  void dismissError() {
    _error = null;
    notifyListeners();
  }

  void dismissNotice() {
    _notice = null;
    notifyListeners();
  }

  void setNotice(String message) {
    _notice = message;
    notifyListeners();
  }

  void setError(String message) {
    _error = message;
    notifyListeners();
  }

  Future<void> reopenPendingSignIn() async {
    final url = _pendingSignInUrl;
    if (url == null || url.isEmpty) return;
    _oauthCallbackError = null;
    notifyListeners();
    try {
      await _bridge.openSignInUrl(url);
    } on DernBridgeException catch (e) {
      _oauthCallbackError = e.message;
      notifyListeners();
    } catch (e) {
      _oauthCallbackError = e.toString();
      notifyListeners();
    }
  }

  Future<bool> submitOAuthCallback(String callbackUrl) async {
    _oauthCallbackError = null;
    notifyListeners();
    try {
      await _bridge.submitOAuthCallback(callbackUrl.trim());
      return true;
    } on DernBridgeException catch (e) {
      _oauthCallbackError = e.message;
      notifyListeners();
      return false;
    } catch (e) {
      _oauthCallbackError = e.toString();
      notifyListeners();
      return false;
    }
  }

  Future<void> cancelPendingOAuth() async {
    try {
      await _bridge.cancelPendingOAuth();
    } on DernBridgeException {
      // Best-effort cancellation on the host bridge.
    } finally {
      _pendingSignInUrl = null;
      _oauthCallbackError = null;
      notifyListeners();
    }
  }

  Future<void> initialise() async {
    await _runGuarded(() async {
      try {
        _status = await _bridge.status();
        _unlockMethod = await _bridge.unlockMethod();
      } on DernBridgeException catch (e) {
        if (e.isUnsupportedInMode && !kIsWeb) {
          // If native MethodChannel has no plugin attached yet (e.g. host test harness),
          // stay cleanly on PreviewBridge fallback only when explicitly switched.
          _status = DeviceStatus.notSetUp;
        } else {
          rethrow;
        }
      }
      if (_status == DeviceStatus.unlocked) {
        security.markUnlocked();
        await _loadUnlockedState();
      }
    });
  }

  /// Switches to the explicit interactive Preview Sandbox backend.
  Future<void> enterPreviewSandbox({bool unlockImmediately = false}) async {
    _wipeDecryptedState();
    _bridge.setPendingSignInListener(null);
    final preview = PreviewBridge();
    preview.setPendingSignInListener(_onPendingSignInChanged);
    _bridge = preview;
    _companionHealth = null;
    _status = await preview.status();
    _unlockMethod = await preview.unlockMethod();
    if (unlockImmediately) {
      await unlock(const KeyringProtection.passphrase('preview-passphrase'));
      return;
    }
    _notice = 'Preview Sandbox enabled — data stays strictly in memory.';
    notifyListeners();
  }

  /// Connects Web or desktop UI to a local `dern-agent start --web-bridge`
  /// loopback HTTP daemon without persisting bearer tokens to storage.
  Future<bool> connectWebCompanion({
    required String baseUrl,
    required String bearerToken,
    WebCompanionBridge? customBridge,
  }) async {
    var ok = false;
    await _runGuarded(() async {
      final companion = customBridge ?? WebCompanionBridge();
      final health = await companion.connect(baseUrl: baseUrl, bearerToken: bearerToken);
      _wipeDecryptedState();
      _bridge.setPendingSignInListener(null);
      companion.setPendingSignInListener(_onPendingSignInChanged);
      _bridge = companion;
      _companionHealth = health;
      _status = await companion.status();
      _unlockMethod = await companion.unlockMethod();
      if (_status == DeviceStatus.unlocked) {
        security.markUnlocked();
        await _loadUnlockedState();
      }
      _notice = 'Connected to local companion bridge (${health.baseUrl}).';
      ok = true;
    });
    return ok;
  }

  void disconnectWebCompanion() {
    _bridge.setPendingSignInListener(null);
    if (_bridge case final WebCompanionBridge companion) {
      companion.disconnect();
    }
    _companionHealth = null;
    _wipeDecryptedState();
    final preview = PreviewBridge();
    preview.setPendingSignInListener(_onPendingSignInChanged);
    _bridge = preview;
    _status = DeviceStatus.notSetUp;
    _notice = 'Disconnected from companion bridge; bearer token cleared from memory.';
    notifyListeners();
  }

  Future<void> initAccount2skd({
    required String handle,
    required String masterPassword,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    await _runGuarded(() async {
      final res = await _bridge.initAccount2skd(
        handle: handle,
        masterPassword: masterPassword,
        deviceName: deviceName,
        protection: protection,
      );
      _pendingEmergencyKit = res;
      _account = res.account;
      _trustAnchor = res.trustAnchor;
      _status = DeviceStatus.unlocked;
      _unlockMethod = protection.kind;
      security.markUnlocked();
      await _loadUnlockedState();
    });
  }

  Future<void> completeEmergencyKitOnboarding() async {
    _pendingEmergencyKit = null;
    await _loadUnlockedState();
    notifyListeners();
  }

  Future<void> pair({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
    String? ticket,
  }) async {
    await _runGuarded(() async {
      _account = await _bridge.pair(
        handle: handle,
        deviceName: deviceName,
        protection: protection,
        ticket: ticket,
      );
      _status = DeviceStatus.unlocked;
      _unlockMethod = protection.kind;
      security.markUnlocked();
      await _loadUnlockedState();
    });
  }

  Future<void> recover2skd({
    required String handle,
    required String masterPassword,
    required String secretKey,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    await _runGuarded(() async {
      _account = await _bridge.recover2skd(
        handle: handle,
        masterPassword: masterPassword,
        secretKey: secretKey,
        deviceName: deviceName,
        protection: protection,
      );
      _status = DeviceStatus.unlocked;
      _unlockMethod = protection.kind;
      security.markUnlocked();
      await _loadUnlockedState();
    });
  }

  Future<void> recoverWithKit({
    required String handle,
    required String recoveryKit,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    await _runGuarded(() async {
      _account = await _bridge.recoverWithKit(
        handle: handle,
        recoveryKit: recoveryKit,
        deviceName: deviceName,
        protection: protection,
      );
      _status = DeviceStatus.unlocked;
      _unlockMethod = protection.kind;
      security.markUnlocked();
      await _loadUnlockedState();
    });
  }

  Future<void> unlock(KeyringProtection protection) async {
    await _runGuarded(() async {
      _account = await _bridge.unlock(protection);
      _status = DeviceStatus.unlocked;
      security.markUnlocked();
      await _loadUnlockedState();
    });
  }

  Future<void> lock() async {
    await _bridge.lock();
    await security.markLocked();
    _wipeDecryptedState();
    _status = DeviceStatus.locked;
    notifyListeners();
  }

  /// Syncs Flutter state when native Android auto-lock (e.g. screen-off or
  /// background alarm) locked the shared native `DernClient` while paused.
  Future<void> syncNativeLockState() async {
    if (_bridge.mode != BackendMode.nativeMethodChannel ||
        _status != DeviceStatus.unlocked) {
      return;
    }
    try {
      final live = await _bridge.status();
      if (live != DeviceStatus.unlocked) {
        await security.markLocked();
        _wipeDecryptedState();
        _status = live;
        notifyListeners();
      }
    } on DernBridgeException {
      // Ignore transient bridge errors on lifecycle resume.
    }
  }

  Future<void> switchAccount(String did) async {
    await _runGuarded(() async {
      _account = await _bridge.switchAccount(did);
      _selectedVault = null;
      _selectedItem = null;
      await _loadUnlockedState();
      _notice = 'Switched active profile to ${_account?.handle ?? did}.';
    });
  }

  Future<void> changeProtection(KeyringProtection protection) async {
    await _runGuarded(() async {
      await _bridge.changeProtection(protection);
      _unlockMethod = protection.kind;
      _notice = protection.kind == UnlockMethod.deviceKey
          ? 'Device biometric protection enabled.'
          : 'Local passphrase protection enabled.';
    });
  }

  Future<void> reauthorize() async {
    await _runGuarded(() async {
      await _bridge.reauthorize();
      if (_status == DeviceStatus.unlocked) {
        await _loadUnlockedState();
      }
      _notice = 'PDS sign-in refreshed.';
    });
  }

  // ── Vaults, search (<10ms local filter), & items ─────────────────────────

  Future<void> refreshVaults() async {
    await _runGuarded(() async {
      _vaults = await _bridge.vaults();
      if (_selectedVault == null && _vaults.isNotEmpty) {
        _selectedVault = _vaults.first;
      } else if (_selectedVault != null) {
        _selectedVault = _vaults.cast<VaultSummary?>().firstWhere(
              (v) => v?.reference == _selectedVault?.reference,
              orElse: () => _vaults.isNotEmpty ? _vaults.first : null,
            );
      }
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      if (_selectedVault != null) {
        await _loadVaultItems(_selectedVault!.reference);
      }
    });
  }

  Future<void> createVault({required String name, required bool personal}) async {
    await _runGuarded(() async {
      final created = await _bridge.createVault(name: name, personal: personal);
      await refreshVaults();
      _selectedVault = created;
      await _loadVaultItems(created.reference);
      _notice = 'Created vault "${created.name}".';
    });
  }

  Future<void> selectVault(VaultSummary vault) async {
    _selectedVault = vault;
    _selectedItem = null;
    _itemFilter = ItemListFilter.active;
    notifyListeners();
    await _runGuarded(() async {
      await _loadVaultItems(vault.reference);
    });
  }

  void setItemFilter(ItemListFilter filter) {
    _itemFilter = filter;
    notifyListeners();
  }

  /// Instant `< 10ms` local index filter across cached searchable items, falling
  /// back to backend index refresh when needed.
  void updateSearchQuery(String query) {
    _searchQuery = query;
    _applyLocalSearchFilter();
    notifyListeners();
  }

  void _applyLocalSearchFilter() {
    final q = _searchQuery.trim().toLowerCase();
    if (q.isEmpty) {
      _searchHits = const <SearchItemSummary>[];
      return;
    }
    _searchHits = _allSearchableItems.where((item) {
      return item.name.toLowerCase().contains(q) ||
          item.kind.toLowerCase().contains(q) ||
          item.tags.any((t) => t.toLowerCase().contains(q)) ||
          item.urls.any((u) => u.toLowerCase().contains(q));
    }).toList();
  }

  Future<void> openItem(String vaultRef, String nameOrId) async {
    await _runGuarded(() async {
      _selectedItem = await _bridge.item(vaultRef, nameOrId);
      _itemTypes = await _bridge.itemTypes(vaultRef);
      security.recordActivity();
    });
  }

  Future<ItemDetail?> saveItem(String vaultRef, RichItemInput input) async {
    ItemDetail? saved;
    await _runGuarded(() async {
      saved = await _bridge.putRichItem(vaultRef, input);
      _selectedItem = saved;
      await _loadVaultItems(vaultRef);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      _vaults = await _bridge.vaults();
      _notice = 'Saved "${saved!.name}".';
    });
    return saved;
  }

  Future<void> toggleFavorite(ItemDetail detail) async {
    await _runGuarded(() async {
      await _bridge.setItemFavorite(detail.vault, detail.itemId, !detail.favorite);
      _selectedItem = await _bridge.item(detail.vault, detail.itemId);
      await _loadVaultItems(detail.vault);
    });
  }

  Future<void> toggleArchived(ItemDetail detail) async {
    await _runGuarded(() async {
      await _bridge.setItemArchived(detail.vault, detail.itemId, !detail.archived);
      _selectedItem = await _bridge.item(detail.vault, detail.itemId);
      await _loadVaultItems(detail.vault);
      _notice = !detail.archived ? 'Moved to Archive.' : 'Restored from Archive.';
    });
  }

  Future<void> trashItem(ItemDetail detail) async {
    await _runGuarded(() async {
      await _bridge.trashItem(detail.vault, detail.itemId);
      _selectedItem = null;
      await _loadVaultItems(detail.vault);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      _notice = 'Moved "${detail.name}" to Trash.';
    });
  }

  Future<void> restoreTrashedItem(String vaultRef, String itemId) async {
    await _runGuarded(() async {
      await _bridge.restoreTrashedItem(vaultRef, itemId);
      await _loadVaultItems(vaultRef);
      _allSearchableItems = await _bridge.searchItems('');
      _notice = 'Restored from Trash.';
    });
  }

  Future<void> purgeTrashedItem(String vaultRef, String itemId) async {
    await _runGuarded(() async {
      await _bridge.purgeTrashedItem(vaultRef, itemId);
      await _loadVaultItems(vaultRef);
      _allSearchableItems = await _bridge.searchItems('');
      _notice = 'Permanently purged.';
    });
  }

  Future<void> restoreVersion(String vaultRef, String nameOrId, int version) async {
    await _runGuarded(() async {
      _selectedItem = await _bridge.restoreItemVersion(vaultRef, nameOrId, version);
      await _loadVaultItems(vaultRef);
      _notice = 'Restored version v$version.';
    });
  }

  // ── Watchtower & Generator ───────────────────────────────────────────────

  Future<void> runWatchtower({bool checkBreaches = true, bool includeArchived = false}) async {
    await _runGuarded(() async {
      _watchtowerReport = await _bridge.runWatchtower(
        checkBreaches: checkBreaches,
        includeArchived: includeArchived,
      );
    });
  }

  Future<void> dismissWatchtowerAlert(
    String dismissalId, {
    required bool dismiss,
    bool checkBreaches = true,
    bool includeArchived = false,
  }) async {
    await _runGuarded(() async {
      await _bridge.dismissWatchtowerAlert(dismissalId, dismiss: dismiss);
      _watchtowerReport = await _bridge.runWatchtower(
        checkBreaches: checkBreaches,
        includeArchived: includeArchived,
      );
    });
  }

  Future<GeneratedSecretInfo?> generateSecret(
    GeneratorParams params, {
    String? domain,
    bool recordInHistory = true,
  }) async {
    GeneratedSecretInfo? out;
    await _runGuarded(() async {
      out = await _bridge.generateSecret(
        params,
        domain: domain,
        recordInHistory: recordInHistory,
      );
      if (recordInHistory && _status == DeviceStatus.unlocked) {
        _generatorHistory = await _bridge.generatorHistory(limit: 30);
      }
    });
    return out;
  }

  Future<void> clearGeneratorHistory() async {
    await _runGuarded(() async {
      await _bridge.clearGeneratorHistory();
      _generatorHistory = <GeneratorHistoryInfo>[];
      _notice = 'Generator history cleared.';
    });
  }

  // ── Passkeys & PDS Purge ─────────────────────────────────────────────────

  Future<void> refreshPasskeys({String? vault, String? rpId}) async {
    await _runGuarded(() async {
      _passkeys = await _bridge.listPasskeys(vault: vault, rpId: rpId);
    });
  }

  Future<PasskeySummary?> createPasskey(PasskeyCreateParams params) async {
    PasskeySummary? created;
    await _runGuarded(() async {
      created = await _bridge.createPasskey(params);
      _passkeys = await _bridge.listPasskeys();
      await _loadVaultItems(params.vault);
      _notice = 'Created ${created!.algorithmLabel} passkey for ${created!.rpId}.';
    });
    return created;
  }

  Future<void> previewPurgePds() async {
    await _runGuarded(() async {
      _lastPdsPurge = null;
      _pdsPurgePlan = await _bridge.previewPurgePds();
    });
  }

  Future<void> purgePdsAndReset(String confirmDid) async {
    await _runGuarded(() async {
      final summary = await _bridge.purgePdsAndReset(confirmDid);
      _lastPdsPurge = summary;
      _pdsPurgePlan = null;
      _status = await _bridge.status();
      if (_status != DeviceStatus.unlocked) {
        await security.markLocked();
        _wipeDecryptedState(keepPurgeSummary: true);
      } else {
        await _loadUnlockedState();
      }
      _notice = 'Purged ${summary.deletedPublicRecords} public and '
          '${summary.deletedSpaceRecords} space records from PDS.';
    });
  }

  Future<void> previewPurgePdsWithSignIn(String handle) async {
    await _runGuarded(() async {
      _lastPdsPurge = null;
      _pdsPurgePlan = await _bridge.previewPurgePdsWithSignIn(handle);
    });
  }

  Future<void> purgePdsWithSignIn({
    required String handle,
    required String confirmDid,
  }) async {
    await _runGuarded(() async {
      final summary = await _bridge.purgePdsWithSignIn(
        handle: handle,
        confirmDid: confirmDid,
      );
      _lastPdsPurge = summary;
      _pdsPurgePlan = null;
      _notice = 'Purged ${summary.deletedPublicRecords} public and '
          '${summary.deletedSpaceRecords} space records for ${summary.did}.';
    });
  }

  // ── Devices, Outbox, Travel Mode, Audit Log ──────────────────────────────

  Future<void> refreshDevices() async {
    await _runGuarded(() async {
      _devices = await _bridge.devices();
    });
  }

  Future<void> refreshOutbox() async {
    await _runGuarded(() async {
      _pendingWrites = await _bridge.pendingWrites();
      final list = <VaultConflictEntry>[];
      for (final v in _vaults) {
        list.addAll(await _bridge.vaultConflicts(v.reference));
      }
      _conflicts = list;
    });
  }

  Future<void> flushOutbox() async {
    await _runGuarded(() async {
      final res = await _bridge.flushOutbox();
      await refreshOutbox();
      await refreshVaults();
      _notice = 'Outbox flushed: ${res.syncedCount} synced, '
          '${res.conflictCount} conflicts, ${res.deferredCount} deferred.';
    });
  }

  Future<void> setVaultSafeForTravel(String vaultRef, {required bool safe}) async {
    await _runGuarded(() async {
      _travelMode = await _bridge.setVaultSafeForTravel(vaultRef, safe: safe);
      await refreshVaults();
    });
  }

  Future<TravelPurgeReport?> enableTravelMode() async {
    TravelPurgeReport? report;
    await _runGuarded(() async {
      report = await _bridge.enableTravelMode();
      _travelMode = report!.state;
      await refreshVaults();
      _notice = 'Travel Mode enabled: purged ${report!.purgedVaults.length} vault(s) locally.';
    });
    return report;
  }

  Future<TravelDisableReport?> disableTravelMode() async {
    TravelDisableReport? report;
    await _runGuarded(() async {
      report = await _bridge.disableTravelMode();
      _travelMode = report!.state;
      await refreshVaults();
      _notice = 'Travel Mode disabled: synced ${report!.syncedVaults.length} vault(s).';
    });
    return report;
  }

  Future<void> loadAuditLog(String vaultRef) async {
    await _runGuarded(() async {
      _auditChain = await _bridge.auditLog(vaultRef);
    });
  }

  // ── Internal helpers ───────────────────────────────────────────────────────

  Future<void> _loadUnlockedState() async {
    _account = await _bridge.account();
    _profiles = await _bridge.listAccounts();
    _trustAnchor = await _bridge.trustAnchor();
    _vaults = await _bridge.vaults();
    _selectedVault = _vaults.isNotEmpty ? _vaults.first : null;
    if (_selectedVault != null) {
      await _loadVaultItems(_selectedVault!.reference);
    }
    _allSearchableItems = await _bridge.searchItems('');
    _passkeys = await _bridge.listPasskeys();
    _devices = await _bridge.devices();
    try {
      _travelMode = await _bridge.travelModeState();
    } on DernBridgeException catch (e) {
      if (!e.isUnsupportedInMode) rethrow;
    }
    _generatorHistory = await _bridge.generatorHistory(limit: 30);
    _pendingWrites = await _bridge.pendingWrites();
    if (_vaults.isNotEmpty) {
      try {
        _auditChain = await _bridge.auditLog(_vaults.first.reference);
      } on DernBridgeException catch (e) {
        if (!e.isUnsupportedInMode) rethrow;
      }
    }
  }

  Future<void> _loadVaultItems(String vaultRef) async {
    _items = await _bridge.items(vaultRef);
    _archivedItems = await _bridge.archivedItems(vaultRef);
    _trashedItems = await _bridge.trashedItems(vaultRef);
    _itemTypes = await _bridge.itemTypes(vaultRef);
  }

  Future<void> _runGuarded(Future<void> Function() action) async {
    _busy = true;
    _error = null;
    _pendingSignInUrl = null;
    _oauthCallbackError = null;
    notifyListeners();
    try {
      await action();
    } on DernBridgeException catch (e) {
      _error = e.message;
    } catch (e) {
      _error = e.toString();
    } finally {
      _busy = false;
      _pendingSignInUrl = null;
      _oauthCallbackError = null;
      notifyListeners();
    }
  }

  void _wipeDecryptedState({bool keepPurgeSummary = false}) {
    _pendingSignInUrl = null;
    _oauthCallbackError = null;
    _account = null;
    _profiles = <AccountProfileSummary>[];
    _trustAnchor = null;
    _pendingEmergencyKit = null;
    _vaults = <VaultSummary>[];
    _selectedVault = null;
    _items = <ItemSummary>[];
    _archivedItems = <ItemSummary>[];
    _trashedItems = <ItemSummary>[];
    _selectedItem = null;
    _itemTypes = <ItemTypeInfo>[];
    _allSearchableItems = <SearchItemSummary>[];
    _searchHits = <SearchItemSummary>[];
    _searchQuery = '';
    _passkeys = <PasskeySummary>[];
    _watchtowerReport = null;
    _generatorHistory = <GeneratorHistoryInfo>[];
    _devices = <DeviceSummary>[];
    _pendingWrites = <PendingWriteSummary>[];
    _conflicts = <VaultConflictEntry>[];
    _auditChain = null;
    _pdsPurgePlan = null;
    if (!keepPurgeSummary) {
      _lastPdsPurge = null;
    }
  }

  @override
  void dispose() {
    _bridge.setPendingSignInListener(null);
    security.dispose();
    super.dispose();
  }
}
