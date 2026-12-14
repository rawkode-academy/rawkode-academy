import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../bridge/dern_bridge.dart';
import '../bridge/method_channel_bridge.dart';
import '../bridge/models.dart';
import '../bridge/preview_bridge.dart';
import '../bridge/web_companion_bridge.dart';
import '../bridge/web_file_picker.dart';
import '../design_system/theme/theme_storage.dart';
import '../security/security_controller.dart';

/// Primary application state coordinator wrapping the active [DernBridge]
/// (`MethodChannelBridge`, `WebCompanionBridge`, or `PreviewBridge`) and
/// [SecurityController].
class DernController extends ChangeNotifier {
  DernController({
    DernBridge? bridge,
    SecurityController? security,
    this.importFilePicker,
    this.systemContactPicker,
    this.loadContactCardPrefOverride,
    this.saveContactCardPrefOverride,
  })  : _bridge = bridge ?? _defaultBridge(),
        security = security ?? SecurityController() {
    _bridge.setPendingSignInListener(_onPendingSignInChanged);
    if (_bridge case final MethodChannelBridge nativeBridge) {
      this.security.attachClipboardPort(nativeBridge.nativeClipboardPort);
      nativeBridge.onVaultSync = () {
        if (_localFirst && _status == DeviceStatus.unlocked && !_busy) {
          unawaited(_reloadLocalChanges(_session));
        }
      };
    }
    this.security.onAutoLockTriggered = () {
      // Lock the backend too: the native or companion client is shared with
      // autofill and the credential provider, and a relaunch reads its status.
      final backendLock = _bridge.lock();
      _wipeDecryptedState();
      _status = DeviceStatus.locked;
      notifyListeners();
      unawaited(_awaitAutoLockOfBackend(backendLock));
    };
  }

  Future<void> _awaitAutoLockOfBackend(Future<void> backendLock) async {
    final session = _session;
    try {
      await backendLock;
    } on DernBridgeException catch (e) {
      if (session != _session) return;
      _error = 'Dern locked here, but the backend could not be locked: ${e.message}';
      notifyListeners();
    }
  }

  static DernBridge _defaultBridge() {
    if (kIsWeb) {
      return PreviewBridge();
    }
    return MethodChannelBridge();
  }

  static const String _contactCardPrefKey = 'dern.contactCard.linkJson';

  DernBridge _bridge;
  final SecurityController security;
  final Future<PickedImportFile?> Function({List<String> extensions})? importFilePicker;
  final Future<SystemContactInfo?> Function()? systemContactPicker;
  final Future<String?> Function()? loadContactCardPrefOverride;
  final Future<void> Function(String?)? saveContactCardPrefOverride;

  MethodChannelBridge get _nativeChannel => switch (_bridge) {
        final MethodChannelBridge m => m,
        _ => MethodChannelBridge(),
      };

  DernBridge get bridge => _bridge;

  Future<String> suggestedDeviceName() async {
    if (_bridge case final MethodChannelBridge native) {
      if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
        final name = (await native.localDeviceName())?.trim();
        if (name != null && name.isNotEmpty) {
          return String.fromCharCodes(name.runes.take(128));
        }
      }
    }
    return 'Device';
  }
  BackendMode get backendMode => _bridge.mode;
  bool get isPreviewSandbox => _bridge.mode == BackendMode.previewSandbox;
  bool get isWebCompanion => _bridge.mode == BackendMode.webCompanion;

  DeviceStatus _status = DeviceStatus.notSetUp;
  UnlockMethod? _unlockMethod;
  int _session = 0;
  int _refresh = 0;
  bool _syncing = false;
  bool get syncing => _syncing;
  bool get _localFirst => _bridge.mode == BackendMode.nativeMethodChannel &&
      !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

  bool _busy = false;
  String? _error;
  String? _notice;
  String? _pendingSignInUrl;
  String? _oauthCallbackError;

  AccountInfo? _account;
  List<AccountProfileSummary> _profiles = <AccountProfileSummary>[];
  String? _trustAnchor;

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
  ContactCardLink? _contactCardLink;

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
  List<VaultSummary> get vaults => _vaults;
  VaultSummary? get selectedVault => _selectedVault;
  List<ItemSummary> get items => _items;
  List<ItemSummary> get archivedItems => _archivedItems;
  List<ItemSummary> get trashedItems => _trashedItems;
  ItemListFilter get itemFilter => _itemFilter;
  ItemDetail? get selectedItem => _selectedItem;
  List<ItemTypeInfo> get itemTypes => _itemTypes;
  List<SearchItemSummary> get allActiveItems => _allSearchableItems
      .where((i) => !i.archived && !i.trashed)
      .toList();
  List<SearchItemSummary> get favouriteItems => _allSearchableItems
      .where((i) => i.favorite && !i.archived && !i.trashed)
      .toList();
  List<SearchItemSummary> get searchHits => _searchHits;
  String get searchQuery => _searchQuery;
  ContactCardLink? get contactCardLink => _contactCardLink;

  SearchItemSummary? get defaultContactCard {
    final active = allActiveItems;
    final linked = _contactCardLink;
    if (linked != null) {
      for (final item in active) {
        if (item.itemId == linked.itemId && item.vault == linked.vault) {
          return item;
        }
      }
      for (final item in active) {
        if (item.itemId == linked.itemId && item.kind == '#Identity') {
          return item;
        }
      }
    }
    for (final item in active) {
      if (item.kind == '#Identity' && item.tags.contains('contact-card')) {
        return item;
      }
    }
    for (final item in active) {
      if (item.kind == '#Identity' &&
          item.name.trim().toLowerCase() == 'my contact card') {
        return item;
      }
    }
    return null;
  }

  List<String> urlsForItem(String itemId) {
    for (final s in _allSearchableItems) {
      if (s.itemId == itemId) return s.urls;
    }
    return const <String>[];
  }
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

  /// Best-effort cancellation of a browser OAuth sign-in that the backend is
  /// still waiting on. It runs once the caller has finished updating state,
  /// so a bridge that reports the cleared sign-in synchronously does not
  /// notify listeners halfway through a lock.
  void _cancelBackendSignIn(DernBridge bridge) {
    unawaited(Future<void>.microtask(() async {
      try {
        await bridge.cancelPendingOAuth();
      } on DernBridgeException {
        // Best-effort cancellation on the host bridge.
      }
    }));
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

  Future<void> createWithPasskeys({
    required String handle,
    required int count,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    await _runGuarded(() async {
      final res = await _bridge.createWithPasskeys(
        handle: handle,
        count: count,
        deviceName: deviceName,
        protection: protection,
      );
      _account = res;
      _status = DeviceStatus.unlocked;
      _unlockMethod = protection.kind;
      security.markUnlocked();
      await _loadUnlockedState();
    });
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

  Future<void> recoverWithPasskey({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    await _runGuarded(() async {
      _account = await _bridge.recoverWithPasskey(
        handle: handle,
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
      } else if (_localFirst && !_busy) {
        unawaited(_reloadLocalChanges(_session));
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

  Future<void> changeProtection(KeyringProtection protection, {String? currentPassphrase}) async {
    await _runGuarded(() async {
      await _bridge.changeProtection(protection, currentPassphrase: currentPassphrase);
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

  Future<void> syncNow() async {
    if (!_localFirst) return refreshVaults();
    if (_syncing || _status != DeviceStatus.unlocked) return;
    final session = _session;
    _syncing = true;
    notifyListeners();
    try {
      if (_pendingWrites.isNotEmpty) await _bridge.flushOutbox();
      if (session != _session) return;
      final verified = await _bridge.vaults();
      if (session != _session) return;
      await _reloadLocalChanges(session, verified: verified);
    } on DernBridgeException catch (e) {
      if (session == _session) _error = e.message;
    } finally {
      if (session == _session) {
        _syncing = false;
        notifyListeners();
      }
    }
  }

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
      // Saving does not change trash or type definitions. Avoid opening
      // every remote vault just to refresh one item count.
      final active = await _bridge.items(vaultRef);
      if (_selectedVault?.reference == vaultRef) {
        _items = active;
        _archivedItems = await _bridge.archivedItems(vaultRef);
        _selectedVault = _selectedVault?.copyWith(itemCount: active.length);
      }
      _vaults = [
        for (final vault in _vaults)
          if (vault.reference == vaultRef)
            vault.copyWith(itemCount: active.length)
          else
            vault,
      ];
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      if (_localFirst) {
        _pendingWrites = await _bridge.pendingWrites();
        _notice = 'Saved "${saved!.name}" on this device. Sync pending.';
      } else {
        _notice = 'Saved "${saved!.name}".';
      }
    });
    return saved;
  }

  Future<void> toggleFavorite(ItemDetail detail) async {
    await _runGuarded(() async {
      await _bridge.setItemFavorite(detail.vault, detail.itemId, !detail.favorite);
      _selectedItem = await _bridge.item(detail.vault, detail.itemId);
      await _loadVaultItems(detail.vault);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
    });
  }

  Future<void> toggleArchived(ItemDetail detail) async {
    await _runGuarded(() async {
      await _bridge.setItemArchived(detail.vault, detail.itemId, !detail.archived);
      _selectedItem = await _bridge.item(detail.vault, detail.itemId);
      await _loadVaultItems(detail.vault);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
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
      _applyLocalSearchFilter();
      _notice = 'Restored from Trash.';
    });
  }

  Future<void> purgeTrashedItem(String vaultRef, String itemId) async {
    await _runGuarded(() async {
      await _bridge.purgeTrashedItem(vaultRef, itemId);
      await _loadVaultItems(vaultRef);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      _notice = 'Permanently purged.';
    });
  }

  Future<void> restoreVersion(String vaultRef, String nameOrId, int version) async {
    await _runGuarded(() async {
      _selectedItem = await _bridge.restoreItemVersion(vaultRef, nameOrId, version);
      await _loadVaultItems(vaultRef);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      _notice = 'Restored version v$version.';
    });
  }

  // ── Contact Card & Native File / Contact Pickers ──────────────────────────

  Future<PickedImportFile?> pickImportFile({
    List<String> extensions = const <String>[],
  }) async {
    final override = importFilePicker;
    if (override != null) {
      return override(extensions: extensions);
    }
    if (kIsWeb) {
      return pickWebImportFile(extensions: extensions);
    }
    return _nativeChannel.pickImportFile(extensions: extensions);
  }

  Future<SystemContactInfo?> pickSystemContact() async {
    final override = systemContactPicker;
    if (override != null) {
      return override();
    }
    if (kIsWeb) return null;
    return _nativeChannel.pickSystemContact();
  }

  Future<void> loadContactCardLink({bool notify = true}) async {
    String? raw;
    try {
      if (loadContactCardPrefOverride != null) {
        raw = await loadContactCardPrefOverride!();
      } else if (kIsWeb) {
        raw = loadWebUiPref(_contactCardPrefKey);
      } else if (_bridge case final MethodChannelBridge native) {
        raw = await native.loadContactCardPrefs();
      }
    } catch (_) {
      raw = null;
    }
    if (raw != null && raw.trim().isNotEmpty) {
      try {
        final decoded = jsonDecode(raw);
        if (decoded is Map) {
          _contactCardLink = ContactCardLink.fromJson(
            Map<String, dynamic>.from(decoded),
          );
        }
      } catch (_) {
        _contactCardLink = null;
      }
    } else {
      _contactCardLink = null;
    }
    if (notify) notifyListeners();
  }

  Future<void> _persistContactCardLink(ContactCardLink? link) async {
    _contactCardLink = link;
    final encoded = link == null ? null : jsonEncode(link.toJson());
    try {
      if (saveContactCardPrefOverride != null) {
        await saveContactCardPrefOverride!(encoded);
      } else if (kIsWeb) {
        saveWebUiPref(_contactCardPrefKey, encoded);
      } else if (_bridge case final MethodChannelBridge native) {
        await native.saveContactCardPrefs(encoded);
      }
    } catch (_) {
      // Best-effort non-secret preference persistence.
    }
  }

  /// Creates (or updates & syncs) the default `#Identity` contact card from
  /// a system contact picked by the user and persists the non-secret link.
  Future<ItemDetail?> createOrSyncContactCardFromSystem(
    SystemContactInfo contact, {
    String? targetVault,
  }) async {
    ItemDetail? saved;
    await _runGuarded(() async {
      final existingCard = defaultContactCard;
      final fallbackVault = targetVault ??
          _selectedVault?.reference ??
          (_vaults.isNotEmpty ? _vaults.first.reference : null);
      if (existingCard == null && fallbackVault == null) {
        throw const DernBridgeException('Create or unlock a vault before saving a contact card.');
      }

      final contactFields = contact.toIdentityFields();
      final vaultRef = existingCard?.vault ?? fallbackVault!;
      var tags = <String>['contact-card'];
      var urls = <UrlBindingEntry>[
        if (contact.website != null && contact.website!.trim().isNotEmpty)
          UrlBindingEntry(url: contact.website!.trim()),
      ];
      var mergedFields = List<ItemField>.from(contactFields);
      String? notes = contact.note;
      var favorite = true;

      if (existingCard != null) {
        final current = await _bridge.item(existingCard.vault, existingCard.itemId);
        tags = <String>{...current.tags, 'contact-card'}.toList();
        favorite = current.favorite || true;
        if (current.notes != null && current.notes!.trim().isNotEmpty) {
          notes = current.notes;
        }
        final urlMap = <String, UrlBindingEntry>{
          for (final u in current.urls) u.url.toLowerCase(): u,
        };
        if (contact.website != null && contact.website!.trim().isNotEmpty) {
          final w = contact.website!.trim();
          urlMap.putIfAbsent(w.toLowerCase(), () => UrlBindingEntry(url: w));
        }
        urls = urlMap.values.toList();

        final fieldByKey = <String, ItemField>{
          for (final f in current.fields) f.key: f,
        };
        for (final f in contactFields) {
          fieldByKey[f.key] = f;
        }
        mergedFields = fieldByKey.values.toList();
      }

      saved = await _bridge.putRichItem(
        vaultRef,
        RichItemInput(
          name: contact.displayName,
          kind: '#Identity',
          fields: mergedFields,
          notes: notes,
          tags: tags,
          favorite: favorite,
          urls: urls,
        ),
      );
      _selectedItem = saved;
      await _loadVaultItems(vaultRef);
      _allSearchableItems = await _bridge.searchItems('');
      _applyLocalSearchFilter();
      _vaults = await _bridge.vaults();

      await _persistContactCardLink(
        ContactCardLink(
          vault: vaultRef,
          itemId: saved!.itemId,
          systemContactUri: contact.contactUri,
          systemLookupKey: contact.lookupKey,
          systemDisplayName: contact.displayName,
          lastSyncedAt: DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000,
        ),
      );
      _notice = 'Synced contact card "${saved!.name}".';
    });
    return saved;
  }

  /// Pins an existing `#Identity` item as the default Contact Card.
  Future<void> setDefaultContactCard(ItemDetail detail) async {
    await _runGuarded(() async {
      var updated = detail;
      if (!detail.tags.contains('contact-card') || !detail.favorite) {
        final nextTags = <String>{...detail.tags, 'contact-card'}.toList();
        updated = await _bridge.putRichItem(
          detail.vault,
          RichItemInput(
            name: detail.name,
            kind: detail.kind,
            fields: detail.fields,
            notes: detail.notes,
            tags: nextTags,
            favorite: true,
            archived: detail.archived,
            urls: detail.urls,
            sections: detail.sections,
          ),
        );
        _selectedItem = updated;
        await _loadVaultItems(detail.vault);
        _allSearchableItems = await _bridge.searchItems('');
        _applyLocalSearchFilter();
      }
      await _persistContactCardLink(
        ContactCardLink(
          vault: updated.vault,
          itemId: updated.itemId,
          systemContactUri: _contactCardLink?.systemContactUri,
          systemLookupKey: _contactCardLink?.systemLookupKey,
          systemDisplayName: _contactCardLink?.systemDisplayName ?? updated.name,
          lastSyncedAt: _contactCardLink?.lastSyncedAt,
        ),
      );
      _notice = 'Set "${updated.name}" as your default contact card.';
    });
  }

  Future<void> unlinkContactCard() async {
    await _runGuarded(() async {
      await _persistContactCardLink(null);
      _notice = 'Unlinked default system contact card.';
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

  Future<void> purgePdsAndReset(String confirmDid, {String? reauthPassphrase}) async {
    await _runGuarded(() async {
      final summary = await _bridge.purgePdsAndReset(confirmDid, reauthPassphrase: reauthPassphrase);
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

  /// Root publication may succeed before a later vault rotation fails.
  /// Never leave the old fingerprint on screen after an uncertain result.
  Future<T> withRecoveryRotation<T>(Future<T> Function() rotate) async {
    final account = _account;
    late final T result;
    try {
      result = await rotate();
    } finally {
      if (account != null && identical(account, _account)) {
        _trustAnchor = null;
        notifyListeners();
        try {
          final anchor = await _bridge.trustAnchor();
          if (identical(account, _account)) {
            _trustAnchor = anchor;
            notifyListeners();
          }
        } catch (_) {
          // Preserve the original rotation error and hide the old fingerprint.
        }
      }
    }
    if (!identical(account, _account) || _trustAnchor == null) {
      throw StateError('Could not confirm the updated account');
    }
    await refreshDevices();
    await refreshVaults();
    return result;
  }

  Future<void> refreshDevices() async {
    await _runGuarded(() async {
      _devices = await _bridge.devices();
    });
  }

  Future<void> discardPending(PendingWriteSummary draft) async {
    final session = _session;
    await _runGuarded(() async {
      await _bridge.dropPendingWrite(draft.id);
      if (session != _session) return;
      if (_selectedItem?.itemId == draft.itemId) _selectedItem = null;
      _pendingWrites = await _bridge.pendingWrites();
    });
    if (session == _session && _localFirst) await _reloadLocalChanges(session);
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

  // Apply background results only to the session and selection that
  // requested them. Never let an older refresh overwrite an editor save.
  Future<void> _reloadLocalChanges(int session, {List<VaultSummary>? verified}) async {
    final refresh = ++_refresh;
    final ref = _selectedVault?.reference;
    try {
      final pending = await _bridge.pendingWrites();
      final vaults = verified ?? await _bridge.cachedVaults();
      final allowed = vaults.map((v) => v.reference).toSet();
      final selected = ref != null && allowed.contains(ref);
      final active = selected ? await _bridge.items(ref) : <ItemSummary>[];
      final archived = selected ? await _bridge.archivedItems(ref) : <ItemSummary>[];
      final trash = selected ? await _bridge.trashedItems(ref) : <ItemSummary>[];
      final types = selected ? await _bridge.itemTypes(ref) : <ItemTypeInfo>[];
      final search = await _bridge.searchItems('');
      if (session != _session || refresh != _refresh || _busy ||
          _status != DeviceStatus.unlocked || ref != _selectedVault?.reference) {
        return;
      }
      _pendingWrites = pending;
      _vaults = [
        for (final v in vaults)
          if (v.reference == ref) v.copyWith(itemCount: active.length) else v,
      ];
      _selectedVault = _vaults.where((v) => v.reference == ref).firstOrNull;
      _items = active;
      _archivedItems = archived;
      _trashedItems = trash;
      _itemTypes = types;
      if (!selected) _selectedItem = null;
      _allSearchableItems = search.where((i) => allowed.contains(i.vault)).toList();
      _applyLocalSearchFilter();
      notifyListeners();
    } on DernBridgeException {
      // Lock or account reset can cancel a native refresh.
    }
  }

  Future<void> _syncAfterUnlock(int session, {required bool fromCache}) async {
    try {
      if (fromCache && _pendingWrites.isEmpty) {
        final verified = await _bridge.vaults();
        if (session != _session) return;
        await _reloadLocalChanges(session, verified: verified);
      }
      if (session != _session) return;
      final anchor = await _bridge.trustAnchor();
      if (session != _session) return;
      final devices = await _bridge.devices();
      if (session != _session) return;
      _trustAnchor = anchor;
      _devices = devices;
      notifyListeners();
    } on DernBridgeException catch (e) {
      if (session != _session || e.isUnsupportedInMode) return;
      _notice = 'Showing local data. Could not finish syncing.';
      notifyListeners();
    }
  }

  Future<void> _loadUnlockedState() async {
    _syncing = false;
    final session = ++_session;
    var fromCache = false;
    _account = await _bridge.account();
    _profiles = await _bridge.listAccounts();
    if (_localFirst) {
      _trustAnchor = null;
      _devices = [];
      _auditChain = null;
      _vaults = await _bridge.cachedVaults();
      fromCache = _vaults.isNotEmpty;
      if (!fromCache) _vaults = await _bridge.vaults();
    } else {
      _trustAnchor = await _bridge.trustAnchor();
      _vaults = await _bridge.vaults();
    }
    _selectedVault = _vaults.isNotEmpty ? _vaults.first : null;
    if (_selectedVault != null) {
      await _loadVaultItems(_selectedVault!.reference);
    }
    _allSearchableItems = await _bridge.searchItems('');
    _passkeys = await _bridge.listPasskeys();
    if (!_localFirst) _devices = await _bridge.devices();
    try {
      _travelMode = await _bridge.travelModeState();
    } on DernBridgeException catch (e) {
      if (!e.isUnsupportedInMode) rethrow;
    }
    _generatorHistory = await _bridge.generatorHistory(limit: 30);
    _pendingWrites = await _bridge.pendingWrites();
    if (_localFirst && _selectedVault != null && _pendingWrites.isNotEmpty) {
      final selected = _selectedVault!.copyWith(itemCount: _items.length);
      _selectedVault = selected;
      _vaults = [
        for (final vault in _vaults)
          if (vault.reference == selected.reference) selected else vault,
      ];
    }
    if (_localFirst) {
      unawaited(_syncAfterUnlock(session, fromCache: fromCache));
    } else if (_vaults.isNotEmpty) {
      try {
        _auditChain = await _bridge.auditLog(_vaults.first.reference);
      } on DernBridgeException catch (e) {
        if (!e.isUnsupportedInMode) rethrow;
      }
    }
    await loadContactCardLink(notify: false);
  }

  Future<void> _loadVaultItems(String vaultRef) async {
    _items = await _bridge.items(vaultRef);
    _archivedItems = await _bridge.archivedItems(vaultRef);
    _trashedItems = await _bridge.trashedItems(vaultRef);
    _itemTypes = await _bridge.itemTypes(vaultRef);
  }

  Future<void> _runGuarded(Future<void> Function() action) async {
    _refresh++;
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
    _session++;
    if (_pendingSignInUrl != null) {
      // Screens that would cancel the sign-in when popped are removed on
      // lock without running their pop handlers, so cancel it here.
      _cancelBackendSignIn(_bridge);
    }
    _pendingSignInUrl = null;
    _oauthCallbackError = null;
    _account = null;
    _profiles = <AccountProfileSummary>[];
    _trustAnchor = null;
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
    _contactCardLink = null;
    if (!keepPurgeSummary) {
      _lastPdsPurge = null;
    }
  }

  @override
  void dispose() {
    _session++;
    if (_bridge case final MethodChannelBridge native) {
      native.onVaultSync = null;
    }
    _bridge.setPendingSignInListener(null);
    security.dispose();
    super.dispose();
  }
}
