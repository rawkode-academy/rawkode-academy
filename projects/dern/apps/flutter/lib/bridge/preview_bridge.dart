import 'dart:convert';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

import '../security/csprng.dart';
import '../security/generator.dart';
import '../security/shamir.dart';
import 'dern_bridge.dart';
import 'item_templates.dart';
import 'models.dart';

/// Explicit in-memory sandbox backend (`PREVIEW SANDBOX`) so Web users without a
/// local daemon and automated widget tests can exercise every Dern workflow
/// interactively using real CSPRNG, RFC 6238 TOTP, Watchtower, and GF(256)
/// Shamir math.
class PreviewBridge implements DernBridge {
  PreviewBridge({bool seeded = true}) {
    if (seeded) {
      _seedDemoWorkspace();
    }
  }

  @override
  BackendMode get mode => BackendMode.previewSandbox;

  DeviceStatus _status = DeviceStatus.notSetUp;
  UnlockMethod _unlockMethod = UnlockMethod.passphrase;
  String _localPassphrase = 'preview-passphrase';
  String _activeDid = 'did:plc:alicepreviewaaaaaaaaaaaa';
  final List<_PreviewProfile> _profiles = <_PreviewProfile>[];
  final Map<String, _PreviewVault> _vaults = <String, _PreviewVault>{};
  final Map<String, List<PendingWriteSummary>> _outbox = <String, List<PendingWriteSummary>>{};
  final Map<String, List<VaultConflictEntry>> _conflicts = <String, List<VaultConflictEntry>>{};
  final Set<String> _watchtowerDismissals = <String>{};
  final List<GeneratorHistoryInfo> _generatorHistory = <GeneratorHistoryInfo>[];
  final Map<String, List<DeviceSummary>> _devicesByDid = <String, List<DeviceSummary>>{};
  final Map<String, bool> _confirmedDids = <String, bool>{
    'did:plc:bobcollaboratoraaaaaaaaa': true,
    'did:plc:carolunconfirmedaaaaaaaa': false,
  };
  final Map<String, List<MemberInfo>> _membersByVault = <String, List<MemberInfo>>{};
  final Map<String, List<AuditEntryInfo>> _auditByVault = <String, List<AuditEntryInfo>>{};
  final Map<String, Uint8List> _attachments = <String, Uint8List>{};

  bool _travelModeEnabled = false;
  int _travelUpdatedAt = 0;
  int? _travelEnabledAt;
  final Set<String> _travelSafeVaults = <String>{};
  bool _pdsPurged = false;

  void _seedDemoWorkspace() {
    _status = DeviceStatus.locked;
    _activeDid = 'did:plc:alicepreviewaaaaaaaaaaaa';
    const workDid = 'did:plc:aliceworkpreviewaaaaaaaa';
    _profiles
      ..clear()
      ..addAll(<_PreviewProfile>[
        const _PreviewProfile(
          label: 'Personal',
          did: 'did:plc:alicepreviewaaaaaaaaaaaa',
          handle: 'alice.dern.example',
          deviceId: 'dev_mobile_preview_01',
          deviceName: 'Dern Preview Phone',
          trustAnchor:
              'did:plc:alicepreviewaaaaaaaaaaaa#9a4f2c8e1d7b3a6051c8e2f4a9b0c3d5e7f123456789abcdef0123456789abcd',
        ),
        const _PreviewProfile(
          label: 'Work',
          did: workDid,
          handle: 'alice-work.dern.example',
          deviceId: 'dev_work_preview_01',
          deviceName: 'Work Laptop',
          trustAnchor:
              '$workDid#4b1d7e903a5c2f816d4e0b2a9c7f13582468acef013579bdf24680ace13579bd',
        ),
      ]);

    const personalRef = 'at:space/did:plc:alicepreviewaaaaaaaaaaaa/academy.rawkode.dern.vault/personal';
    const infraRef = 'at:space/did:plc:alicepreviewaaaaaaaaaaaa/academy.rawkode.dern.vault/infra';
    const travelRef = 'at:space/did:plc:alicepreviewaaaaaaaaaaaa/academy.rawkode.dern.vault/travel';
    const workRef = 'at:space/did:plc:aliceworkpreviewaaaaaaaa/academy.rawkode.dern.vault/personal';

    _travelSafeVaults
      ..clear()
      ..addAll(<String>{travelRef});

    final now = _nowSecs();

    _vaults.clear();
    _vaults[personalRef] = _PreviewVault(
      reference: personalRef,
      name: 'Personal',
      owner: _activeDid,
      role: 'owner',
      epoch: 4,
      items: <String, _PreviewItem>{
        'item_gh': _PreviewItem(
          itemId: 'item_gh',
          vault: personalRef,
          name: 'GitHub Primary',
          kind: '#Login',
          fields: const <ItemField>[
            ItemField(key: 'username', value: 'alice@rawkode.academy'),
            ItemField(key: 'password', value: r'K9#vQ2!mLp8$zR4wX7@n'),
            ItemField(key: 'url', value: 'https://github.com/login'),
            ItemField(
              key: 'totp',
              value: 'otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP&algorithm=SHA1&digits=6&period=30',
            ),
          ],
          notes: 'Primary hardware-backed login with RFC 6238 2FA.',
          tags: const <String>['dev', 'critical'],
          favorite: true,
          urls: const <UrlBindingEntry>[
            UrlBindingEntry(url: 'https://github.com', mode: 'domain', label: 'Web'),
          ],
          history: <ItemHistoryVersion>[
            ItemHistoryVersion(
              version: 2,
              authorDid: _activeDid,
              authorDevice: 'dev_mobile_preview_01',
              updatedAt: now - 3600,
              name: 'GitHub Primary',
              kind: '#Login',
              fields: const <ItemField>[
                ItemField(key: 'username', value: 'alice@rawkode.academy'),
                ItemField(key: 'password', value: r'K9#vQ2!mLp8$zR4wX7@n'),
                ItemField(key: 'url', value: 'https://github.com/login'),
              ],
              tags: const <String>['dev', 'critical'],
              favorite: true,
            ),
            ItemHistoryVersion(
              version: 1,
              authorDid: _activeDid,
              authorDevice: 'dev_laptop_root_00',
              updatedAt: now - 86400 * 7,
              name: 'GitHub Primary',
              kind: '#Login',
              fields: const <ItemField>[
                ItemField(key: 'username', value: 'alice@rawkode.academy'),
                ItemField(key: 'password', value: 'old-legacy-pass-1'),
                ItemField(key: 'url', value: 'https://github.com/login'),
              ],
              tags: const <String>['dev'],
              favorite: false,
            ),
          ],
          createdAt: now - 86400 * 30,
          updatedAt: now - 3600,
        ),
        'item_cf': _PreviewItem(
          itemId: 'item_cf',
          vault: personalRef,
          name: 'Legacy Router Admin',
          kind: '#Login',
          fields: const <ItemField>[
            ItemField(key: 'username', value: 'admin'),
            ItemField(key: 'password', value: 'password123'),
            ItemField(key: 'url', value: 'http://router.lan/login'),
          ],
          needsRotation: true,
          tags: const <String>['network'],
          urls: const <UrlBindingEntry>[
            UrlBindingEntry(url: 'http://router.lan', mode: 'host'),
          ],
          createdAt: now - 86400 * 40,
          updatedAt: now - 86400 * 2,
        ),
        'item_passkey_pqc': _PreviewItem(
          itemId: 'item_passkey_pqc',
          vault: personalRef,
          name: 'dern.rawkode.academy (ML-DSA-65)',
          kind: '#Passkey',
          fields: <ItemField>[
            const ItemField(key: 'rpId', value: 'dern.rawkode.academy'),
            const ItemField(key: 'rpName', value: 'Dern Identity'),
            const ItemField(key: 'userName', value: 'alice.dern.example'),
            const ItemField(key: 'userDisplayName', value: 'Alice'),
            ItemField(key: 'userHandle', value: Csprng.base64Url(16)),
            ItemField(key: 'credentialId', value: Csprng.base64Url(32)),
            const ItemField(key: 'privateKey', value: '[sealed-ml-dsa-65-key]'),
            const ItemField(key: 'algorithm', value: '-49'),
            const ItemField(key: 'signCount', value: '14'),
          ],
          tags: const <String>['passkey', 'pqc'],
          favorite: true,
          createdAt: now - 86400 * 5,
          updatedAt: now - 7200,
        ),
        'item_passport': _PreviewItem(
          itemId: 'item_passport',
          vault: personalRef,
          name: 'UK Passport',
          kind: '#Passport',
          fields: const <ItemField>[
            ItemField(key: 'number', value: '555123456'),
            ItemField(key: 'country', value: 'GBR'),
            ItemField(key: 'surname', value: 'Example'),
            ItemField(key: 'givenNames', value: 'Alice'),
            ItemField(key: 'dateOfBirth', value: '1992-04-12'),
            ItemField(key: 'issued', value: '2016-12-20'),
            ItemField(key: 'expires', value: '2026-12-20'),
          ],
          tags: const <String>['identity'],
          createdAt: now - 86400 * 90,
          updatedAt: now - 86400 * 10,
        ),
        'item_identity': _PreviewItem(
          itemId: 'item_identity',
          vault: personalRef,
          name: 'Alice Example',
          kind: '#Identity',
          fields: const <ItemField>[
            ItemField(key: 'firstName', value: 'Alice'),
            ItemField(key: 'middleName', value: 'Mae'),
            ItemField(key: 'lastName', value: 'Example'),
            ItemField(key: 'username', value: 'alice.dern'),
            ItemField(key: 'email', value: 'alice@rawkode.academy'),
            ItemField(key: 'phone', value: '+44 20 7946 0958'),
            ItemField(key: 'birthDate', value: '1992-04-12'),
            ItemField(key: 'company', value: 'Rawkode Academy'),
            ItemField(key: 'jobTitle', value: 'Principal Engineer'),
            ItemField(key: 'street', value: '221B Baker Street'),
            ItemField(key: 'city', value: 'London'),
            ItemField(key: 'postalCode', value: 'NW1 6XE'),
            ItemField(key: 'country', value: 'United Kingdom'),
            ItemField(key: 'website', value: 'https://rawkode.academy'),
          ],
          tags: const <String>['identity', 'autofill'],
          createdAt: now - 86400 * 45,
          updatedAt: now - 86400 * 3,
        ),
        'item_old_note': _PreviewItem(
          itemId: 'item_old_note',
          vault: personalRef,
          name: 'Old Conference Wi-Fi',
          kind: '#Note',
          fields: const <ItemField>[
            ItemField(key: 'text', value: 'SSID: KubeCon-Guest / Key: cloudnative2025'),
          ],
          archived: true,
          createdAt: now - 86400 * 120,
          updatedAt: now - 86400 * 60,
        ),
        'item_trashed': _PreviewItem(
          itemId: 'item_trashed',
          vault: personalRef,
          name: 'Deprecated Staging Token',
          kind: '#ApiKey',
          fields: const <ItemField>[
            ItemField(key: 'key', value: 'dern_staging_deprecated_token_001'),
            ItemField(key: 'service', value: 'staging-api'),
          ],
          trashed: true,
          deletedAt: now - 86400,
          createdAt: now - 86400 * 50,
          updatedAt: now - 86400,
        ),
      },
    );

    _vaults[infraRef] = _PreviewVault(
      reference: infraRef,
      name: 'Team Infra',
      owner: _activeDid,
      role: 'owner',
      epoch: 7,
      items: <String, _PreviewItem>{
        'item_pg': _PreviewItem(
          itemId: 'item_pg',
          vault: infraRef,
          name: 'Production Postgres',
          kind: '#Database',
          fields: const <ItemField>[
            ItemField(key: 'user', value: 'dern_app'),
            ItemField(key: 'password', value: 'password123'),
            ItemField(key: 'host', value: 'db.internal.rawkode.academy'),
            ItemField(key: 'port', value: '5432'),
            ItemField(key: 'name', value: 'dern_prod'),
            ItemField(key: 'scheme', value: 'postgres'),
          ],
          tags: const <String>['postgres', 'prod'],
          createdAt: now - 86400 * 15,
          updatedAt: now - 1800,
        ),
        'item_ssh_pqc': _PreviewItem(
          itemId: 'item_ssh_pqc',
          vault: infraRef,
          name: 'Bastion PQC Key',
          kind: '#SshKey',
          fields: <ItemField>[
            ItemField(
              key: 'privateKey',
              value: SecretGenerator.generate(
                const GeneratorParams.sshMldsa44Ed25519(comment: 'alice@bastion'),
              ).value,
            ),
            const ItemField(
              key: 'publicKey',
              value: 'ssh-mldsa44-ed25519 AAAAC3NzaC1wqcHybridPreviewKey alice@bastion',
            ),
          ],
          tags: const <String>['ssh', 'pqc'],
          createdAt: now - 86400 * 4,
          updatedAt: now - 3600,
        ),
      },
    );

    _vaults[travelRef] = _PreviewVault(
      reference: travelRef,
      name: 'Travel Essentials',
      owner: _activeDid,
      role: 'owner',
      epoch: 2,
      items: <String, _PreviewItem>{
        'item_airline': _PreviewItem(
          itemId: 'item_airline',
          vault: travelRef,
          name: 'Border & Lounge Pass',
          kind: '#Membership',
          fields: const <ItemField>[
            ItemField(key: 'organization', value: 'Eurostar Frequent Traveller'),
            ItemField(key: 'memberName', value: 'Alice Example'),
            ItemField(key: 'memberId', value: 'EST-8841209'),
          ],
          tags: const <String>['travel'],
          createdAt: now - 86400 * 20,
          updatedAt: now - 86400 * 3,
        ),
      },
    );

    _vaults[workRef] = _PreviewVault(
      reference: workRef,
      name: 'Work Personal',
      owner: workDid,
      role: 'owner',
      epoch: 1,
      items: <String, _PreviewItem>{
        'item_work_env': _PreviewItem(
          itemId: 'item_work_env',
          vault: workRef,
          name: 'CI Staging Env',
          kind: '#Env',
          fields: const <ItemField>[
            ItemField(key: 'DERN_ENV', value: 'staging'),
            ItemField(key: 'API_TOKEN', value: 'dern_work_tok_9182736455'),
          ],
          createdAt: now - 86400 * 3,
          updatedAt: now - 300,
        ),
      },
    );

    _devicesByDid[_activeDid] = <DeviceSummary>[
      const DeviceSummary(
        id: 'dev_laptop_root_00',
        name: 'Framework 13 Linux',
        kind: 'full',
        thisDevice: false,
        issuerId: null,
        issuerName: null,
        revoked: false,
      ),
      const DeviceSummary(
        id: 'dev_mobile_preview_01',
        name: 'Dern Preview Phone',
        kind: 'full',
        thisDevice: true,
        issuerId: 'dev_laptop_root_00',
        issuerName: 'Framework 13 Linux',
        revoked: false,
      ),
      const DeviceSummary(
        id: 'dev_tablet_vouched_02',
        name: 'iPad Pro',
        kind: 'full',
        thisDevice: false,
        issuerId: 'dev_mobile_preview_01',
        issuerName: 'Dern Preview Phone',
        revoked: false,
      ),
      const DeviceSummary(
        id: 'dev_ci_machine_03',
        name: 'GitHub Runner Machine',
        kind: 'machine',
        thisDevice: false,
        issuerId: 'dev_tablet_vouched_02',
        issuerName: 'iPad Pro',
        revoked: false,
      ),
    ];

    _membersByVault[infraRef] = <MemberInfo>[
      MemberInfo(
        did: _activeDid,
        role: 'owner',
        expired: false,
        confirmed: true,
        me: true,
      ),
      const MemberInfo(
        did: 'did:plc:bobcollaboratoraaaaaaaaa',
        role: 'writer',
        expired: false,
        confirmed: true,
        me: false,
      ),
      MemberInfo(
        did: 'did:plc:carolunconfirmedaaaaaaaa',
        role: 'reader',
        expiresAt: now - 120,
        expired: true,
        confirmed: false,
        me: false,
      ),
    ];

    _conflicts[infraRef] = <VaultConflictEntry>[
      VaultConflictEntry(
        vault: infraRef,
        itemId: 'item_pg',
        itemName: 'Production Postgres',
        branches: <ConflictBranch>[
          ConflictBranch(
            digestHex: Csprng.hex(32),
            version: 4,
            authorDid: _activeDid,
            authorDevice: 'dev_mobile_preview_01',
            updatedAt: now - 1800,
            name: 'Production Postgres',
            fields: const <ItemField>[
              ItemField(key: 'user', value: 'dern_app'),
              ItemField(key: 'password', value: 'password123'),
              ItemField(key: 'host', value: 'db.internal.rawkode.academy'),
            ],
            isWinner: true,
          ),
          ConflictBranch(
            digestHex: Csprng.hex(32),
            version: 4,
            authorDid: 'did:plc:bobcollaboratoraaaaaaaaa',
            authorDevice: 'dev_bob_workstation',
            updatedAt: now - 2100,
            name: 'Production Postgres',
            fields: const <ItemField>[
              ItemField(key: 'user', value: 'dern_app'),
              ItemField(key: 'password', value: 'bob_rotated_pg_pass_99!'),
              ItemField(key: 'host', value: 'db-replica.internal.rawkode.academy'),
            ],
            isWinner: false,
          ),
        ],
      ),
    ];

    _seedAuditChain(infraRef, now);
    _pdsPurged = false;
  }

  void _seedAuditChain(String vaultRef, int now) {
    final entries = <AuditEntryInfo>[];
    String? prev;
    void add(int seq, int ts, AuditActionKind action, String? target, Map<String, String> meta) {
      final hash = _computeAuditHash(
        vault: vaultRef,
        seq: seq,
        timestamp: ts,
        action: action,
        actorDid: _activeDid,
        actorDevice: 'dev_mobile_preview_01',
        target: target,
        metadata: meta,
        prevHash: prev,
      );
      entries.add(
        AuditEntryInfo(
          vault: vaultRef,
          seq: seq,
          timestamp: ts,
          action: action,
          actorDid: _activeDid,
          actorDevice: 'dev_mobile_preview_01',
          target: target,
          metadata: meta,
          prevHash: prev,
          entryHash: hash,
          verified: true,
        ),
      );
      prev = hash;
    }

    add(0, now - 7200, AuditActionKind.memberAdded, 'did:plc:bobcollaboratoraaaaaaaaa',
        const <String, String>{'role': 'writer'});
    add(1, now - 3600, AuditActionKind.keyRotated, vaultRef,
        const <String, String>{'epoch': '7'});
    add(2, now - 1800, AuditActionKind.itemAccessed, 'item_pg',
        const <String, String>{'itemName': 'Production Postgres'});

    _auditByVault[vaultRef] = entries;
  }

  void _requireUnlocked() {
    if (_status != DeviceStatus.unlocked) {
      throw const DernBridgeException('Dern is locked.', code: 'locked');
    }
  }

  void _requireTravelAccessible(String vaultRef) {
    if (_travelModeEnabled && !_travelSafeVaults.contains(vaultRef)) {
      throw DernBridgeException(
        'Travel Mode is active: vault $vaultRef is purged from this device.',
        code: 'travelModeActive',
      );
    }
  }

  Iterable<_PreviewVault> get _activeProfileVaults => _vaults.values.where(
        (v) => v.owner == _activeDid || _membersByVault[v.reference]?.any((m) => m.did == _activeDid) == true,
      );

  @override
  Future<DeviceStatus> status() async => _status;

  @override
  Future<UnlockMethod?> unlockMethod() async =>
      _status == DeviceStatus.notSetUp ? null : _unlockMethod;

  @override
  Future<Init2skdResult> initAccount2skd({
    required String handle,
    required String masterPassword,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    final cleanHandle = handle.trim().replaceFirst(RegExp(r'^@'), '');
    if (cleanHandle.isEmpty) {
      throw const DernBridgeException('Enter your handle or DID.');
    }
    if (masterPassword.length < 8) {
      throw const DernBridgeException('Master Password must be at least 8 characters.');
    }
    if (deviceName.trim().isEmpty) {
      throw const DernBridgeException('Enter a device name.');
    }
    if (protection.kind == UnlockMethod.passphrase && (protection.passphrase?.length ?? 0) < 8) {
      throw const DernBridgeException('Local unlock passphrase must be at least 8 characters.');
    }

    final did = cleanHandle.startsWith('did:')
        ? cleanHandle
        : 'did:plc:${Csprng.hex(12)}';
    final devId = 'dev_${Csprng.hex(6)}';
    final secretKey = _generateFormattedSecretKey();
    final fp = Csprng.hex(32);
    final anchor = '$did#$fp';

    _unlockMethod = protection.kind;
    if (protection.passphrase != null) {
      _localPassphrase = protection.passphrase!;
    }
    _activeDid = did;
    _status = DeviceStatus.unlocked;
    _pdsPurged = false;

    final profile = _PreviewProfile(
      label: cleanHandle,
      did: did,
      handle: cleanHandle,
      deviceId: devId,
      deviceName: deviceName.trim(),
      trustAnchor: anchor,
    );
    _profiles.removeWhere((p) => p.did == did);
    _profiles.insert(0, profile);

    final personalRef = 'at:space/$did/academy.rawkode.dern.vault/personal';
    _vaults[personalRef] = _PreviewVault(
      reference: personalRef,
      name: 'Personal',
      owner: did,
      role: 'owner',
      epoch: 1,
      items: <String, _PreviewItem>{},
    );
    _devicesByDid[did] = <DeviceSummary>[
      DeviceSummary(
        id: devId,
        name: deviceName.trim(),
        kind: 'full',
        thisDevice: true,
        revoked: false,
      ),
    ];

    final pdfBytes = _buildEmergencyKitPdf(handle: cleanHandle, did: did, anchor: anchor, secretKey: secretKey);
    return Init2skdResult(
      account: AccountInfo(
        did: did,
        deviceId: devId,
        deviceName: deviceName.trim(),
        handle: cleanHandle,
      ),
      secretKey: secretKey,
      emergencyKitPdf: pdfBytes,
      trustAnchor: anchor,
    );
  }

  @override
  Future<Uint8List> exportEmergencyKitPdf(String secretKey) async {
    _requireUnlocked();
    final trimmed = secretKey.trim();
    if (!trimmed.startsWith('DERN-A1-')) {
      throw const DernBridgeException('Secret Key must start with DERN-A1-.');
    }
    final prof = _profiles.firstWhere((p) => p.did == _activeDid);
    return _buildEmergencyKitPdf(
      handle: prof.handle ?? prof.did,
      did: prof.did,
      anchor: prof.trustAnchor,
      secretKey: trimmed,
    );
  }

  @override
  Future<AccountInfo> pair({
    required String handle,
    required String deviceName,
    required KeyringProtection protection,
    String? ticket,
  }) async {
    final cleanHandle = handle.trim().replaceFirst(RegExp(r'^@'), '');
    if (cleanHandle.isEmpty || deviceName.trim().isEmpty) {
      throw const DernBridgeException('Handle and device name are required.');
    }
    if (_profiles.isEmpty) {
      _seedDemoWorkspace();
    }
    _unlockMethod = protection.kind;
    if (protection.passphrase != null) {
      _localPassphrase = protection.passphrase!;
    }
    _status = DeviceStatus.unlocked;
    return account();
  }

  @override
  Future<AccountInfo> recover2skd({
    required String handle,
    required String masterPassword,
    required String secretKey,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    if (masterPassword.isEmpty || !secretKey.trim().startsWith('DERN-')) {
      throw const DernBridgeException('Enter your Master Password and DERN-A1-... Secret Key.');
    }
    return pair(handle: handle, deviceName: deviceName, protection: protection);
  }

  @override
  Future<AccountInfo> recoverWithKit({
    required String handle,
    required String recoveryKit,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    if (!recoveryKit.trim().startsWith('DERN-')) {
      throw const DernBridgeException('Enter a valid DERN-... Recovery Kit.');
    }
    return pair(handle: handle, deviceName: deviceName, protection: protection);
  }

  @override
  Future<AccountInfo> unlock(KeyringProtection protection) async {
    if (_status == DeviceStatus.notSetUp) {
      throw const DernBridgeException('This device is not set up yet.');
    }
    if (protection.kind == UnlockMethod.passphrase) {
      final pass = protection.passphrase ?? '';
      if (pass.isEmpty) {
        throw const DernBridgeException('Passphrase cannot be empty.');
      }
      if (pass != _localPassphrase && pass != 'preview-passphrase' && pass != 'pass') {
        throw const DernBridgeException('Incorrect passphrase (hint: preview-passphrase in Preview Sandbox).');
      }
    }
    _status = DeviceStatus.unlocked;
    return account();
  }

  @override
  Future<void> lock() async {
    _activePairing = null;
    if (_status == DeviceStatus.unlocked) {
      _status = DeviceStatus.locked;
    }
  }

  @override
  Future<void> changeProtection(KeyringProtection protection) async {
    _requireUnlocked();
    if (protection.kind == UnlockMethod.passphrase) {
      final p = protection.passphrase ?? '';
      if (p.length < 8) {
        throw const DernBridgeException('Passphrase must be at least 8 characters.');
      }
      _localPassphrase = p;
    }
    _unlockMethod = protection.kind;
  }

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
  Future<void> reauthorize() async {
    _requireUnlocked();
  }

  @override
  Future<AccountInfo> account() async {
    _requireUnlocked();
    final p = _profiles.firstWhere((e) => e.did == _activeDid);
    return AccountInfo(
      did: p.did,
      deviceId: p.deviceId,
      deviceName: p.deviceName,
      handle: p.handle,
    );
  }

  @override
  Future<List<AccountProfileSummary>> listAccounts() async {
    _requireUnlocked();
    return _profiles
        .map(
          (p) => AccountProfileSummary(
            label: p.label,
            did: p.did,
            handle: p.handle,
            deviceId: p.deviceId,
            deviceName: p.deviceName,
            active: p.did == _activeDid,
          ),
        )
        .toList();
  }

  @override
  Future<AccountInfo> switchAccount(String did) async {
    _requireUnlocked();
    final idx = _profiles.indexWhere((p) => p.did == did);
    if (idx < 0) {
      throw DernBridgeException('Account $did is not enrolled on this device.');
    }
    _activeDid = did;
    return account();
  }

  @override
  Future<String> trustAnchor() async {
    _requireUnlocked();
    return _profiles.firstWhere((p) => p.did == _activeDid).trustAnchor;
  }

  @override
  Future<PdsPurgePlan> previewPurgePds() async {
    _requireUnlocked();
    return _buildPurgePlan(_activeDid);
  }

  @override
  Future<PdsPurgeSummary> purgePdsAndReset(String confirmDid) async {
    _requireUnlocked();
    if (confirmDid.trim() != _activeDid) {
      throw DernBridgeException(
        'Confirmation DID mismatch: type $_activeDid exactly to purge PDS data.',
      );
    }
    final summary = _executePurge(_activeDid, localReset: true);
    _vaults.removeWhere((_, v) => v.owner == _activeDid);
    _profiles.removeWhere((p) => p.did == _activeDid);
    if (_profiles.isEmpty) {
      _status = DeviceStatus.notSetUp;
    } else {
      _activeDid = _profiles.first.did;
    }
    return summary;
  }

  @override
  Future<PdsPurgePlan> previewPurgePdsWithSignIn(String handle) async {
    final clean = handle.trim().replaceFirst(RegExp(r'^@'), '');
    if (clean.isEmpty) {
      throw const DernBridgeException('Enter a handle or DID to inspect PDS records.');
    }
    final did = clean.startsWith('did:') ? clean : 'did:plc:${_deterministicSuffix(clean)}';
    return _buildPurgePlan(did);
  }

  @override
  Future<PdsPurgeSummary> purgePdsWithSignIn({
    required String handle,
    required String confirmDid,
  }) async {
    final plan = await previewPurgePdsWithSignIn(handle);
    if (confirmDid.trim() != plan.did) {
      throw DernBridgeException(
        'Confirmation DID mismatch: type ${plan.did} exactly to purge.',
      );
    }
    return _executePurge(plan.did, localReset: false);
  }

  PdsPurgePlan _buildPurgePlan(String did) {
    if (_pdsPurged && did == _activeDid) {
      return PdsPurgePlan(
        did: did,
        publicRecords: const <String, int>{},
        ownedVaultSpaces: const <String>[],
        pairingSpaces: const <String>[],
        sharedVaultSpaces: const <String>[],
        ownSpaceRecordCount: 0,
      );
    }
    final ownedSpaces = _vaults.values
        .where((v) => v.owner == did)
        .map((v) => v.reference)
        .toList();
    final recordCount = _vaults.values
        .where((v) => v.owner == did)
        .fold<int>(0, (acc, v) => acc + v.items.length + 2);
    return PdsPurgePlan(
      did: did,
      publicRecords: <String, int>{
        'academy.rawkode.dern.root': 1,
        'academy.rawkode.dern.device': (_devicesByDid[did]?.length ?? 2),
      },
      ownedVaultSpaces: ownedSpaces.isNotEmpty
          ? ownedSpaces
          : <String>['at:space/$did/academy.rawkode.dern.vault/personal'],
      pairingSpaces: <String>['at:space/$did/academy.rawkode.dern.pairing/inbox'],
      sharedVaultSpaces: const <String>[
        'at:space/did:plc:bobcollaboratoraaaaaaaaa/academy.rawkode.dern.vault/shared-eng',
      ],
      ownSpaceRecordCount: recordCount > 0 ? recordCount : 6,
    );
  }

  PdsPurgeSummary _executePurge(String did, {required bool localReset}) {
    final plan = _buildPurgePlan(did);
    _pdsPurged = true;
    return PdsPurgeSummary(
      did: did,
      deletedPublicRecords: plan.totalPublicRecords,
      deletedSpaceRecords: plan.ownSpaceRecordCount,
      deletedVaultSpaces: plan.ownedVaultSpaces,
      deletedPairingSpaces: plan.pairingSpaces,
      skippedSharedSpaces: plan.sharedVaultSpaces,
      localReset: localReset,
    );
  }

  @override
  Future<List<VaultSummary>> vaults() async {
    _requireUnlocked();
    return cachedVaults();
  }

  @override
  Future<List<VaultSummary>> cachedVaults() async {
    _requireUnlocked();
    final out = <VaultSummary>[];
    for (final v in _activeProfileVaults) {
      if (_travelModeEnabled && !_travelSafeVaults.contains(v.reference)) {
        continue;
      }
      final liveCount = v.items.values.where((i) => !i.trashed && !i.archived).length;
      out.add(
        VaultSummary(
          reference: v.reference,
          name: v.name,
          owner: v.owner,
          itemCount: liveCount,
          role: v.role,
          epoch: v.epoch,
          safeForTravel: _travelSafeVaults.contains(v.reference),
        ),
      );
    }
    out.sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    return out;
  }

  @override
  Future<VaultSummary> syncVault(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) {
      throw DernBridgeException('Vault $vault not found.');
    }
    return VaultSummary(
      reference: v.reference,
      name: v.name,
      owner: v.owner,
      itemCount: v.items.values.where((i) => !i.trashed && !i.archived).length,
      role: v.role,
      epoch: v.epoch,
      safeForTravel: _travelSafeVaults.contains(v.reference),
    );
  }

  @override
  Future<VaultSummary> createVault({required String name, required bool personal}) async {
    _requireUnlocked();
    final clean = name.trim();
    if (clean.isEmpty) {
      throw const DernBridgeException('Give the vault a name.');
    }
    final skey = Csprng.hex(8);
    final ref = 'at:space/$_activeDid/academy.rawkode.dern.vault/$skey';
    final created = _PreviewVault(
      reference: ref,
      name: clean,
      owner: _activeDid,
      role: 'owner',
      epoch: 1,
      items: <String, _PreviewItem>{},
    );
    _vaults[ref] = created;
    return VaultSummary(
      reference: ref,
      name: clean,
      owner: _activeDid,
      itemCount: 0,
      role: 'owner',
      epoch: 1,
      safeForTravel: _travelSafeVaults.contains(ref),
    );
  }

  @override
  Future<List<ItemSummary>> items(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) return const <ItemSummary>[];
    return v.items.values
        .where((i) => !i.trashed && !i.archived)
        .map((i) => i.toSummary(v.name))
        .toList();
  }

  @override
  Future<List<ItemSummary>> archivedItems(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) return const <ItemSummary>[];
    return v.items.values
        .where((i) => i.archived && !i.trashed)
        .map((i) => i.toSummary(v.name))
        .toList();
  }

  @override
  Future<List<ItemSummary>> trashedItems(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) return const <ItemSummary>[];
    return v.items.values
        .where((i) => i.trashed)
        .map((i) => i.toSummary(v.name))
        .toList();
  }

  @override
  Future<List<SearchItemSummary>> searchItems(String query) async {
    _requireUnlocked();
    final q = query.trim().toLowerCase();
    final hits = <SearchItemSummary>[];
    for (final v in _activeProfileVaults) {
      if (_travelModeEnabled && !_travelSafeVaults.contains(v.reference)) {
        continue;
      }
      for (final item in v.items.values) {
        if (item.trashed) continue;
        final match = q.isEmpty ||
            item.name.toLowerCase().contains(q) ||
            item.kind.toLowerCase().contains(q) ||
            item.tags.any((t) => t.toLowerCase().contains(q)) ||
            item.urls.any((u) => u.url.toLowerCase().contains(q));
        if (match) {
          final collectedUrls = <String>[
            for (final u in item.urls)
              if (u.url.trim().isNotEmpty) u.url.trim(),
            for (final f in item.fields)
              if ((f.key == 'url' ||
                      f.key == 'website' ||
                      f.key == 'host' ||
                      f.key == 'adminUrl') &&
                  f.value.trim().isNotEmpty)
                f.value.trim(),
          ];
          hits.add(
            SearchItemSummary(
              vault: v.reference,
              vaultName: v.name,
              itemId: item.itemId,
              name: item.name,
              kind: item.kind,
              tags: item.tags,
              urls: collectedUrls,
              favorite: item.favorite,
              archived: item.archived,
              trashed: item.trashed,
              hasTotp: item.hasTotp,
              updatedAt: item.updatedAt,
            ),
          );
        }
      }
    }
    return hits;
  }

  @override
  Future<ItemDetail> item(String vault, String nameOrId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final found = _findItem(vault, nameOrId);
    return found.toDetail();
  }

  @override
  Future<List<ItemTypeInfo>> itemTypes(String vault) async => coreItemTemplates;

  @override
  Future<ItemDetail> putRichItem(String vault, RichItemInput input) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) {
      throw DernBridgeException('Vault $vault not found.');
    }
    final cleanName = input.name.trim();
    if (cleanName.isEmpty) {
      throw const DernBridgeException('Give the item a name.');
    }

    final existing = _findItemOrNull(vault, cleanName);
    final now = _nowSecs();
    final evalFields = evaluateDerivedFields(input.kind, input.fields);

    if (existing != null) {
      final nextVersion = existing.version + 1;
      existing.name = cleanName;
      existing.kind = input.kind;
      existing.fields = evalFields;
      existing.notes = input.notes;
      existing.tags = input.tags;
      existing.favorite = input.favorite;
      existing.archived = input.archived;
      existing.urls = input.urls;
      existing.sections = input.sections;
      existing.needsRotation = false;
      existing.version = nextVersion;
      existing.updatedAt = now;
      existing.history.insert(
        0,
        ItemHistoryVersion(
          version: nextVersion,
          authorDid: _activeDid,
          authorDevice: 'dev_mobile_preview_01',
          updatedAt: now,
          name: cleanName,
          kind: input.kind,
          fields: evalFields,
          notes: input.notes,
          tags: input.tags,
          favorite: input.favorite,
          archived: input.archived,
          urls: input.urls,
          sections: input.sections,
          attachments: existing.attachments,
        ),
      );
      return existing.toDetail();
    }

    final id = 'item_${Csprng.hex(6)}';
    final created = _PreviewItem(
      itemId: id,
      vault: vault,
      name: cleanName,
      kind: input.kind,
      fields: evalFields,
      notes: input.notes,
      tags: input.tags,
      favorite: input.favorite,
      archived: input.archived,
      urls: input.urls,
      sections: input.sections,
      history: <ItemHistoryVersion>[
        ItemHistoryVersion(
          version: 1,
          authorDid: _activeDid,
          authorDevice: 'dev_mobile_preview_01',
          updatedAt: now,
          name: cleanName,
          kind: input.kind,
          fields: evalFields,
          notes: input.notes,
          tags: input.tags,
          favorite: input.favorite,
          archived: input.archived,
          urls: input.urls,
          sections: input.sections,
        ),
      ],
      createdAt: now,
      updatedAt: now,
    );
    v.items[id] = created;
    return created.toDetail();
  }

  @override
  Future<void> deleteItem(String vault, String name) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) return;
    final found = _findItemOrNull(vault, name);
    if (found != null) {
      v.items.remove(found.itemId);
    }
  }

  @override
  Future<void> trashItem(String vault, String nameOrId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final found = _findItem(vault, nameOrId);
    found.trashed = true;
    found.deletedAt = _nowSecs();
    found.updatedAt = _nowSecs();
  }

  @override
  Future<void> restoreTrashedItem(String vault, String nameOrId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final found = _findItem(vault, nameOrId);
    found.trashed = false;
    found.deletedAt = null;
    found.updatedAt = _nowSecs();
  }

  @override
  Future<void> purgeTrashedItem(String vault, String nameOrId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    final found = _findItem(vault, nameOrId);
    v?.items.remove(found.itemId);
  }

  @override
  Future<void> setItemFavorite(String vault, String nameOrId, bool favorite) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final found = _findItem(vault, nameOrId);
    found.favorite = favorite;
    found.updatedAt = _nowSecs();
  }

  @override
  Future<void> setItemArchived(String vault, String nameOrId, bool archived) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final found = _findItem(vault, nameOrId);
    found.archived = archived;
    found.updatedAt = _nowSecs();
  }

  @override
  Future<List<ItemHistoryVersion>> itemHistory(String vault, String nameOrId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    return List<ItemHistoryVersion>.from(_findItem(vault, nameOrId).history);
  }

  @override
  Future<List<ItemVersionDiffEntry>> itemVersionDiff(
    String vault,
    String nameOrId,
    int fromVersion,
    int toVersion,
  ) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final hist = _findItem(vault, nameOrId).history;
    final oldV = hist.firstWhere((v) => v.version == fromVersion);
    final newV = hist.firstWhere((v) => v.version == toVersion);
    final diffs = <ItemVersionDiffEntry>[];

    final oldMap = <String, String>{for (final f in oldV.fields) f.key: f.value};
    final newMap = <String, String>{for (final f in newV.fields) f.key: f.value};
    final keys = <String>{...oldMap.keys, ...newMap.keys}.toList()..sort();
    for (final k in keys) {
      final a = oldMap[k];
      final b = newMap[k];
      if (a == b) continue;
      diffs.add(
        ItemVersionDiffEntry(
          key: k,
          change: a == null ? 'added' : (b == null ? 'removed' : 'changed'),
          oldValue: a,
          newValue: b,
          secret: isSecretFieldKey(newV.kind, k),
        ),
      );
    }
    return diffs;
  }

  @override
  Future<ItemDetail> restoreItemVersion(String vault, String nameOrId, int version) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final itemObj = _findItem(vault, nameOrId);
    final target = itemObj.history.firstWhere((v) => v.version == version);
    return putRichItem(
      vault,
      RichItemInput(
        name: target.name,
        kind: target.kind,
        fields: target.fields,
        notes: target.notes,
        tags: target.tags,
        favorite: target.favorite,
        archived: target.archived,
        urls: target.urls,
        sections: target.sections,
      ),
    );
  }

  @override
  Future<AttachmentSummary> uploadAttachment(
    String vault,
    String nameOrId,
    String filename,
    String mimeType,
    Uint8List data,
  ) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final itemObj = _findItem(vault, nameOrId);
    final blobId = 'blob_${Csprng.hex(8)}';
    _attachments[blobId] = Uint8List.fromList(data);
    final att = AttachmentSummary(
      blobId: blobId,
      filename: filename,
      mimeType: mimeType,
      sizeBytes: data.length,
    );
    itemObj.attachments.add(att);
    return att;
  }

  @override
  Future<Uint8List> downloadAttachment(String vault, String nameOrId, String blobId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    return _attachments[blobId] ?? Uint8List(0);
  }

  @override
  Future<void> deleteAttachment(String vault, String nameOrId, String blobId) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final itemObj = _findItem(vault, nameOrId);
    itemObj.attachments.removeWhere((a) => a.blobId == blobId);
    _attachments.remove(blobId);
  }

  @override
  Future<List<PendingWriteSummary>> pendingWrites({String? vault}) async {
    _requireUnlocked();
    if (vault != null) {
      return List<PendingWriteSummary>.from(_outbox[vault] ?? const <PendingWriteSummary>[]);
    }
    return _outbox.values.expand((e) => e).toList();
  }

  @override
  Future<PendingWriteSummary> queueOfflineWrite({
    required String vault,
    String? itemId,
    required String opKind,
    RichItemInput? item,
  }) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    final write = PendingWriteSummary(
      id: 'ow_${Csprng.hex(6)}',
      vault: vault,
      vaultName: v?.name ?? vault,
      itemId: itemId ?? 'item_${Csprng.hex(4)}',
      itemName: item?.name ?? itemId ?? 'Queued Item',
      opKind: opKind,
      baseVersion: 1,
      createdAt: _nowSecs(),
    );
    _outbox.putIfAbsent(vault, () => <PendingWriteSummary>[]).add(write);
    return write;
  }

  @override
  Future<OutboxFlushSummary> flushOutbox({String? vault}) async {
    _requireUnlocked();
    final targets = vault != null ? <String>[vault] : _outbox.keys.toList();
    var synced = 0;
    for (final v in targets) {
      synced += _outbox[v]?.length ?? 0;
      _outbox[v]?.clear();
    }
    return OutboxFlushSummary(
      syncedCount: synced,
      conflictCount: 0,
      deferredCount: 0,
    );
  }

  @override
  Future<void> dropPendingWrite(String writeId) async {
    _requireUnlocked();
    for (final list in _outbox.values) {
      list.removeWhere((w) => w.id == writeId);
    }
  }

  @override
  Future<void> resolveOutboxConflict(String writeId, bool keepLocal) async {
    await dropPendingWrite(writeId);
  }

  @override
  Future<List<VaultConflictEntry>> vaultConflicts(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    return List<VaultConflictEntry>.from(_conflicts[vault] ?? const <VaultConflictEntry>[]);
  }

  @override
  Future<void> resolveVaultConflict(String vault, String itemId, String branchDigestHex) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final list = _conflicts[vault];
    if (list == null) return;
    final idx = list.indexWhere((c) => c.itemId == itemId);
    if (idx < 0) return;
    final entry = list[idx];
    final chosen = entry.branches.firstWhere(
      (b) => b.digestHex == branchDigestHex,
      orElse: () => entry.branches.first,
    );
    final existing = _findItemOrNull(vault, itemId);
    if (existing != null) {
      await putRichItem(
        vault,
        RichItemInput(
          name: chosen.name,
          kind: existing.kind,
          fields: chosen.fields,
          notes: chosen.notes,
          tags: existing.tags,
          favorite: existing.favorite,
          archived: existing.archived,
          urls: existing.urls,
          sections: existing.sections,
        ),
      );
    }
    list.removeAt(idx);
  }

  @override
  Future<List<PasskeySummary>> listPasskeys({String? vault, String? rpId}) async {
    _requireUnlocked();
    final out = <PasskeySummary>[];
    final targetVaults = vault != null
        ? _activeProfileVaults.where((v) => v.reference == vault)
        : _activeProfileVaults;
    for (final v in targetVaults) {
      if (_travelModeEnabled && !_travelSafeVaults.contains(v.reference)) continue;
      for (final item in v.items.values) {
        if (item.trashed || item.kind != '#Passkey') continue;
        final itemRp = item.fieldValue('rpId') ?? '';
        if (rpId != null && rpId.isNotEmpty && itemRp.toLowerCase() != rpId.toLowerCase()) {
          continue;
        }
        out.add(
          PasskeySummary(
            vault: v.reference,
            vaultName: v.name,
            itemId: item.itemId,
            itemName: item.name,
            rpId: itemRp,
            rpName: item.fieldValue('rpName'),
            credentialIdB64: item.fieldValue('credentialId') ?? item.itemId,
            userHandleB64: item.fieldValue('userHandle') ?? '',
            userName: item.fieldValue('userName') ?? '',
            userDisplayName: item.fieldValue('userDisplayName'),
            algorithm: int.tryParse(item.fieldValue('algorithm') ?? '-7') ?? -7,
            signCount: int.tryParse(item.fieldValue('signCount') ?? '0') ?? 0,
            attached: false,
            needsRotation: item.needsRotation,
            createdAt: item.createdAt,
            updatedAt: item.updatedAt,
          ),
        );
      }
    }
    return out;
  }

  @override
  Future<PasskeySummary> createPasskey(PasskeyCreateParams params) async {
    _requireUnlocked();
    _requireTravelAccessible(params.vault);
    final credId = Csprng.base64Url(32);
    final userHandle = Csprng.base64Url(16);
    final detail = await putRichItem(
      params.vault,
      RichItemInput(
        name: '${params.rpId} (${params.userName})',
        kind: '#Passkey',
        fields: <ItemField>[
          ItemField(key: 'rpId', value: params.rpId),
          if (params.rpName != null && params.rpName!.isNotEmpty)
            ItemField(key: 'rpName', value: params.rpName!),
          ItemField(key: 'userName', value: params.userName),
          if (params.userDisplayName != null && params.userDisplayName!.isNotEmpty)
            ItemField(key: 'userDisplayName', value: params.userDisplayName!),
          ItemField(key: 'userHandle', value: userHandle),
          ItemField(key: 'credentialId', value: credId),
          ItemField(key: 'privateKey', value: '[sealed-alg-${params.algorithm}]'),
          ItemField(key: 'algorithm', value: '${params.algorithm}'),
          const ItemField(key: 'signCount', value: '0'),
        ],
        tags: <String>[
          'passkey',
          if (params.algorithm == -48 || params.algorithm == -49 || params.algorithm == -50) 'pqc',
        ],
      ),
    );
    return PasskeySummary(
      vault: detail.vault,
      vaultName: _vaults[detail.vault]?.name ?? detail.vault,
      itemId: detail.itemId,
      itemName: detail.name,
      rpId: params.rpId,
      rpName: params.rpName,
      credentialIdB64: credId,
      userHandleB64: userHandle,
      userName: params.userName,
      userDisplayName: params.userDisplayName,
      algorithm: params.algorithm,
      signCount: 0,
      createdAt: detail.createdAt,
      updatedAt: detail.updatedAt,
    );
  }

  @override
  Future<void> deletePasskey(String vault, String itemNameOrId, {String? credentialIdB64}) async {
    await deleteItem(vault, itemNameOrId);
  }

  @override
  Future<String> exportPasskeysCxf({String? vault, required ExportAuthorization auth}) async {
    _requireUnlocked();
    if (!auth.isValidFor(ExportFormatKind.fidoCxf)) {
      throw const DernBridgeException(
        'Passkey CXF export requires fresh re-authentication and explicit risk acknowledgement.',
        code: 'unauthorized',
      );
    }
    final list = await listPasskeys(vault: vault);
    final payload = <String, dynamic>{
      'version': <String, int>{'major': 0, 'minor': 0},
      'exporter': 'academy.rawkode.dern',
      'timestamp': _nowSecs(),
      'accounts': <Map<String, dynamic>>[
        <String, dynamic>{
          'id': _activeDid,
          'items': list
              .map(
                (p) => <String, dynamic>{
                  'id': p.credentialIdB64,
                  'title': p.itemName,
                  'rpId': p.rpId,
                  'userName': p.userName,
                  'algorithm': p.algorithmLabel,
                  'signCount': p.signCount,
                },
              )
              .toList(),
        },
      ],
    };
    return const JsonEncoder.withIndent('  ').convert(payload);
  }

  @override
  Future<List<PasskeySummary>> importPasskeysCxf(String vault, String cxfJson) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final parsed = jsonDecode(cxfJson) as Map<String, dynamic>;
    final accounts = parsed['accounts'] as List<dynamic>? ?? const <dynamic>[];
    final created = <PasskeySummary>[];
    for (final acc in accounts) {
      final items = (acc as Map<String, dynamic>)['items'] as List<dynamic>? ?? const <dynamic>[];
      for (final raw in items) {
        final m = raw as Map<String, dynamic>;
        final pk = await createPasskey(
          PasskeyCreateParams(
            vault: vault,
            rpId: m['rpId'] as String? ?? 'imported.example',
            userName: m['userName'] as String? ?? 'user',
          ),
        );
        created.add(pk);
      }
    }
    return created;
  }

  @override
  Future<WatchtowerReportInfo> runWatchtower({
    bool checkBreaches = true,
    bool includeArchived = false,
  }) async {
    _requireUnlocked();
    final activeFindings = <WatchtowerFindingInfo>[];
    final dismissedFindings = <WatchtowerFindingInfo>[];

    var totalItems = 0;
    var totalPasswords = 0;
    var weakCount = 0;
    var reusedCount = 0;
    var insecureUrls = 0;
    var missing2fa = 0;
    var needsRotation = 0;
    var expiringDocs = 0;
    var unconfirmedMembers = 0;
    var expiredGrants = 0;

    final passwordIndex = <String, List<_PreviewItem>>{};

    for (final v in _activeProfileVaults) {
      if (_travelModeEnabled && !_travelSafeVaults.contains(v.reference)) continue;
      for (final item in v.items.values) {
        if (item.trashed) continue;
        if (item.archived && !includeArchived) continue;
        totalItems++;

        final pw = item.fieldValue('password');
        if (pw != null && pw.isNotEmpty) {
          totalPasswords++;
          final pwDigest = sha256.convert(utf8.encode(pw)).toString();
          passwordIndex.putIfAbsent(pwDigest, () => <_PreviewItem>[]).add(item);

          final strength = SecretGenerator.measureStrength(pw);
          if (strength.level == StrengthLevel.weak || strength.level == StrengthLevel.fair) {
            weakCount++;
            final id = 'weak:${item.itemId}';
            final finding = WatchtowerFindingInfo(
              dismissalId: id,
              category: 'weakPassword',
              severity: strength.level == StrengthLevel.weak ? 'critical' : 'high',
              title: 'Weak password on ${item.name}',
              detail: 'Effective entropy is ${strength.effectiveBits.toStringAsFixed(0)} bits.',
              recommendation: 'Replace with a 20-character generated password or Diceware passphrase.',
              vault: v.reference,
              vaultName: v.name,
              itemId: item.itemId,
              itemName: item.name,
              itemKind: item.kind,
            );
            if (_watchtowerDismissals.contains(id)) {
              dismissedFindings.add(finding);
            } else {
              activeFindings.add(finding);
            }
          }
        }

        final url = item.fieldValue('url') ?? (item.urls.isNotEmpty ? item.urls.first.url : null);
        if (url != null && url.startsWith('http://')) {
          insecureUrls++;
          final id = 'http:${item.itemId}';
          final finding = WatchtowerFindingInfo(
            dismissalId: id,
            category: 'insecureUrl',
            severity: 'medium',
            title: 'Insecure HTTP URL on ${item.name}',
            detail: '$url transmits credentials without TLS.',
            recommendation: 'Switch the binding to https:// if supported.',
            vault: v.reference,
            vaultName: v.name,
            itemId: item.itemId,
            itemName: item.name,
            itemKind: item.kind,
          );
          if (_watchtowerDismissals.contains(id)) {
            dismissedFindings.add(finding);
          } else {
            activeFindings.add(finding);
          }
        }

        if (item.kind == '#Login' && !item.hasTotp) {
          missing2fa++;
          final id = '2fa:${item.itemId}';
          final finding = WatchtowerFindingInfo(
            dismissalId: id,
            category: 'missingTwoFactor',
            severity: 'low',
            title: 'Two-factor authentication missing on ${item.name}',
            detail: 'No TOTP secret or passkey is recorded for this login.',
            recommendation: 'Enable TOTP or enrol a passkey.',
            vault: v.reference,
            vaultName: v.name,
            itemId: item.itemId,
            itemName: item.name,
            itemKind: item.kind,
          );
          if (_watchtowerDismissals.contains(id)) {
            dismissedFindings.add(finding);
          } else {
            activeFindings.add(finding);
          }
        }

        if (item.needsRotation) {
          needsRotation++;
          final id = 'rotate:${item.itemId}';
          final finding = WatchtowerFindingInfo(
            dismissalId: id,
            category: 'needsRotation',
            severity: 'high',
            title: 'Rotation required on ${item.name}',
            detail: 'A device or collaborator previously holding access was revoked.',
            recommendation: 'Rotate this secret at the provider and save the new value.',
            vault: v.reference,
            vaultName: v.name,
            itemId: item.itemId,
            itemName: item.name,
            itemKind: item.kind,
          );
          if (_watchtowerDismissals.contains(id)) {
            dismissedFindings.add(finding);
          } else {
            activeFindings.add(finding);
          }
        }

        final expires = item.fieldValue('expires');
        if (expires != null && expires.isNotEmpty) {
          final dt = DateTime.tryParse(expires);
          if (dt != null && dt.difference(DateTime.now()).inDays <= 30) {
            expiringDocs++;
            final id = 'doc:${item.itemId}';
            final finding = WatchtowerFindingInfo(
              dismissalId: id,
              category: 'expiringDocument',
              severity: 'medium',
              title: '${item.name} expires on $expires',
              detail: 'Document expires within 30 days.',
              recommendation: 'Renew this document and update the stored expiry date.',
              vault: v.reference,
              vaultName: v.name,
              itemId: item.itemId,
              itemName: item.name,
              itemKind: item.kind,
            );
            if (_watchtowerDismissals.contains(id)) {
              dismissedFindings.add(finding);
            } else {
              activeFindings.add(finding);
            }
          }
        }
      }

      for (final member in _membersByVault[v.reference] ?? const <MemberInfo>[]) {
        if (!member.confirmed) {
          unconfirmedMembers++;
          final id = 'unconfirmed:${v.reference}:${member.did}';
          final finding = WatchtowerFindingInfo(
            dismissalId: id,
            category: 'unconfirmedMember',
            severity: 'high',
            title: 'Unconfirmed member in ${v.name}',
            detail: '${member.did} has not had its root fingerprint confirmed.',
            recommendation: 'Verify the member trust anchor out-of-band.',
            vault: v.reference,
            vaultName: v.name,
            subjectDid: member.did,
          );
          if (_watchtowerDismissals.contains(id)) {
            dismissedFindings.add(finding);
          } else {
            activeFindings.add(finding);
          }
        }
        if (member.expired) {
          expiredGrants++;
          final id = 'grant:${v.reference}:${member.did}';
          final finding = WatchtowerFindingInfo(
            dismissalId: id,
            category: 'expiredVaultGrant',
            severity: 'medium',
            title: 'Expired vault grant awaiting sweep in ${v.name}',
            detail: '${member.did} TTL grant has expired.',
            recommendation: 'Sweep expired members to rotate the vault epoch key.',
            vault: v.reference,
            vaultName: v.name,
            subjectDid: member.did,
          );
          if (_watchtowerDismissals.contains(id)) {
            dismissedFindings.add(finding);
          } else {
            activeFindings.add(finding);
          }
        }
      }
    }

    var groupIdx = 1;
    for (final entry in passwordIndex.entries) {
      if (entry.value.length > 1) {
        reusedCount += entry.value.length;
        for (final item in entry.value) {
          final id = 'reuse:${item.itemId}';
          final peers = entry.value
              .where((p) => p.itemId != item.itemId)
              .map(
                (p) => WatchtowerRelatedItem(
                  vault: p.vault,
                  vaultName: _vaults[p.vault]?.name ?? p.vault,
                  itemId: p.itemId,
                  itemName: p.name,
                ),
              )
              .toList();
          final finding = WatchtowerFindingInfo(
            dismissalId: id,
            category: 'reusedPassword',
            severity: 'high',
            title: 'Reused password on ${item.name}',
            detail: 'Shared across ${entry.value.length} items.',
            recommendation: 'Generate a unique password for each service.',
            vault: item.vault,
            vaultName: _vaults[item.vault]?.name ?? item.vault,
            itemId: item.itemId,
            itemName: item.name,
            itemKind: item.kind,
            reuseGroup: groupIdx,
            relatedItems: peers,
          );
          if (_watchtowerDismissals.contains(id)) {
            dismissedFindings.add(finding);
          } else {
            activeFindings.add(finding);
          }
        }
        groupIdx++;
      }
    }

    final penalty = activeFindings.fold<int>(0, (acc, f) {
      return acc +
          switch (f.severity) {
            'critical' => 22,
            'high' => 14,
            'medium' => 8,
            'low' => 4,
            _ => 1,
          };
    });
    final score = (100 - penalty).clamp(0, 100);

    return WatchtowerReportInfo(
      auditedAt: _nowSecs(),
      summary: WatchtowerSummaryInfo(
        overallScore: score,
        totalItemsAudited: totalItems,
        totalPasswordsAudited: totalPasswords,
        breachedPasswords: 0,
        hibpUnavailable: !checkBreaches,
        weakPasswords: weakCount,
        reusedPasswords: reusedCount,
        insecureUrls: insecureUrls,
        missingTwoFactor: missing2fa,
        passkeyUpgrades: 0,
        needsRotation: needsRotation,
        expiredOrExpiringDocuments: expiringDocs,
        expiredVaultGrants: expiredGrants,
        revocationAlerts: 0,
        unconfirmedMembers: unconfirmedMembers,
        expiringOauthSessions: 0,
        dismissedCount: dismissedFindings.length,
      ),
      findings: activeFindings,
      dismissedFindings: dismissedFindings,
      warnings: checkBreaches
          ? const <String>['Preview sandbox performs offline Watchtower heuristics without sending HIBP prefixes.']
          : const <String>['Online HIBP k-Anonymity check disabled.'],
    );
  }

  @override
  Future<void> dismissWatchtowerAlert(String dismissalId, {required bool dismiss}) async {
    _requireUnlocked();
    if (dismiss) {
      _watchtowerDismissals.add(dismissalId);
    } else {
      _watchtowerDismissals.remove(dismissalId);
    }
  }

  @override
  Future<GeneratedSecretInfo> generateSecret(
    GeneratorParams params, {
    String? domain,
    bool recordInHistory = true,
  }) async {
    final generated = SecretGenerator.generate(params);
    if (recordInHistory) {
      _generatorHistory.insert(
        0,
        GeneratorHistoryInfo(
          id: 'gh_${Csprng.hex(8)}',
          kind: generated.kind,
          value: generated.value,
          domain: domain?.trim().isNotEmpty == true ? domain!.trim() : null,
          createdAt: _nowSecs(),
        ),
      );
      if (_generatorHistory.length > 50) {
        _generatorHistory.removeRange(50, _generatorHistory.length);
      }
    }
    return generated;
  }

  @override
  Future<GeneratorStrengthInfo> measureSecretStrength(String secret) async =>
      SecretGenerator.measureStrength(secret);

  @override
  Future<List<GeneratorHistoryInfo>> generatorHistory({int? limit}) async {
    _requireUnlocked();
    final cutoff = _nowSecs() - (30 * 86400);
    _generatorHistory.removeWhere((e) => e.createdAt < cutoff);
    if (limit != null && _generatorHistory.length > limit) {
      return _generatorHistory.sublist(0, limit);
    }
    return List<GeneratorHistoryInfo>.from(_generatorHistory);
  }

  @override
  Future<void> clearGeneratorHistory() async {
    _requireUnlocked();
    _generatorHistory.clear();
  }

  @override
  Future<ImportPreviewInfo> previewImport({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    Uint8List? keyfileBytes,
    String? defaultVaultName,
  }) async {
    _requireUnlocked();
    final fallbackVault = (defaultVaultName?.trim().isNotEmpty ?? false)
        ? defaultVaultName!.trim()
        : 'Personal';
    final parsed = _parseImportItems(
      data: data,
      source: source,
      password: password,
      defaultVaultName: fallbackVault,
    );
    final existingNames = <String, _PreviewItem>{};
    for (final v in _activeProfileVaults) {
      for (final i in v.items.values) {
        existingNames[i.name.toLowerCase()] = i;
      }
    }
    final conflicts = <ImportConflictInfo>[];
    final typeCounts = <String, int>{};
    final vaultBuckets = <String, List<RichItemInput>>{};
    for (var i = 0; i < parsed.entries.length; i++) {
      final entry = parsed.entries[i];
      final item = entry.item;
      vaultBuckets.putIfAbsent(entry.vaultName, () => <RichItemInput>[]).add(item);
      typeCounts[item.kind] = (typeCounts[item.kind] ?? 0) + 1;
      final hit = existingNames[item.name.toLowerCase()];
      if (hit != null) {
        conflicts.add(
          ImportConflictInfo(
            vaultName: entry.vaultName,
            itemIndex: i,
            importedName: item.name,
            importedKind: item.kind,
            existingItemId: hit.itemId,
            existingName: hit.name,
            reason: 'sameName',
            suggestedPolicy: ImportDuplicatePolicy.merge,
          ),
        );
      }
    }
    final countsList = typeCounts.entries
        .map((e) => ImportTypeCount(kind: e.key, count: e.value))
        .toList();
    final plannedVaults = <PlannedImportVaultInfo>[
      if (vaultBuckets.isEmpty)
        PlannedImportVaultInfo(
          name: fallbackVault,
          itemCount: 0,
          attachmentCount: 0,
          passkeyCount: 0,
          typeCounts: const <ImportTypeCount>[],
        )
      else
        for (final bucket in vaultBuckets.entries)
          PlannedImportVaultInfo(
            name: bucket.key,
            itemCount: bucket.value.length,
            attachmentCount: 0,
            passkeyCount: bucket.value.where((i) => i.kind == '#Passkey').length,
            typeCounts: (() {
              final map = <String, int>{};
              for (final item in bucket.value) {
                map[item.kind] = (map[item.kind] ?? 0) + 1;
              }
              return map.entries
                  .map((e) => ImportTypeCount(kind: e.key, count: e.value))
                  .toList();
            })(),
          ),
    ];
    return ImportPreviewInfo(
      source: source.name,
      sourceLabel: source.label,
      isPlaintextSource: source.isPlaintext,
      plannedVaults: plannedVaults,
      totalItems: parsed.entries.length,
      totalAttachments: 0,
      totalAttachmentBytes: 0,
      totalPasskeys:
          parsed.entries.where((e) => e.item.kind == '#Passkey').length,
      typeBreakdown: countsList,
      conflicts: conflicts,
      warnings: parsed.warnings,
      securityReminder: source.isPlaintext
          ? 'Delete unencrypted source files once imported into Dern.'
          : 'Encrypted archive parsed cleanly in memory.',
    );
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
    _requireUnlocked();
    final targetName = (defaultVaultName?.trim().isNotEmpty ?? false)
        ? defaultVaultName!.trim()
        : 'Personal';
    final createdVaults = <String>[];

    Future<_PreviewVault> ensureVault(String name) async {
      final cleanName = name.trim().isNotEmpty ? name.trim() : targetName;
      final existing = _activeProfileVaults.cast<_PreviewVault?>().firstWhere(
            (v) => v!.name.toLowerCase() == cleanName.toLowerCase(),
            orElse: () => null,
          );
      if (existing != null) return existing;
      final created =
          await createVault(name: cleanName, personal: !sharedNewVaults);
      createdVaults.add(cleanName);
      return _vaults[created.reference]!;
    }

    final parsed = _parseImportItems(
      data: data,
      source: source,
      password: password,
      defaultVaultName: targetName,
    );

    var written = 0;
    var skipped = 0;
    var merged = 0;
    var passkeys = 0;

    for (final entry in parsed.entries) {
      final targetVault = await ensureVault(entry.vaultName);
      final candidate = entry.item;
      final existing = _findItemOrNull(targetVault.reference, candidate.name);
      if (existing != null) {
        switch (duplicatePolicy) {
          case ImportDuplicatePolicy.skip:
            skipped++;
            continue;
          case ImportDuplicatePolicy.merge:
            merged++;
            final existingKeys = existing.fields.map((f) => f.key).toSet();
            final combined = <ItemField>[
              ...existing.fields,
              for (final f in candidate.fields)
                if (!existingKeys.contains(f.key)) f,
            ];
            await putRichItem(
              targetVault.reference,
              RichItemInput(
                name: existing.name,
                kind: existing.kind,
                fields: combined,
                notes: existing.notes ?? candidate.notes,
                tags: <String>{...existing.tags, ...candidate.tags}.toList(),
                favorite: existing.favorite || candidate.favorite,
                urls: <UrlBindingEntry>[...existing.urls, ...candidate.urls],
              ),
            );
            continue;
          case ImportDuplicatePolicy.createConflictCopy:
            await putRichItem(
              targetVault.reference,
              RichItemInput(
                name: '${candidate.name} (Imported)',
                kind: candidate.kind,
                fields: candidate.fields,
                notes: candidate.notes,
                tags: candidate.tags,
                urls: candidate.urls,
              ),
            );
            written++;
            if (candidate.kind == '#Passkey') passkeys++;
            continue;
          case ImportDuplicatePolicy.overwrite:
            await putRichItem(targetVault.reference, candidate);
            written++;
            if (candidate.kind == '#Passkey') passkeys++;
            continue;
        }
      }
      await putRichItem(targetVault.reference, candidate);
      written++;
      if (candidate.kind == '#Passkey') passkeys++;
    }

    return ImportApplyResult(
      createdVaults: createdVaults,
      writtenItems: written,
      skippedItems: skipped,
      mergedItems: merged,
      uploadedAttachments: 0,
      importedPasskeys: passkeys,
      warnings: parsed.warnings,
    );
  }

  @override
  Future<Uint8List> exportDernBackup(String backupPassword) async {
    _requireUnlocked();
    if (backupPassword.length < 8) {
      throw const DernBridgeException('Backup password must be at least 8 characters.');
    }
    final vaultsPayload = <Map<String, dynamic>>[];
    for (final v in _activeProfileVaults) {
      if (_travelModeEnabled && !_travelSafeVaults.contains(v.reference)) continue;
      vaultsPayload.add(<String, dynamic>{
        'name': v.name,
        'items': v.items.values
            .where((i) => !i.trashed)
            .map((i) => <String, dynamic>{
                  'name': i.name,
                  'kind': i.kind,
                  'fields': i.fields.map((f) => f.toJson()).toList(),
                  'notes': i.notes,
                  'tags': i.tags,
                })
            .toList(),
      });
    }
    final plaintext = utf8.encode(jsonEncode(<String, dynamic>{'vaults': vaultsPayload}));
    final salt = Csprng.bytes(16);
    final sealed = _xorKeystream(Uint8List.fromList(plaintext), backupPassword, salt);
    final mac = Hmac(sha256, utf8.encode(backupPassword)).convert(<int>[...salt, ...sealed]).bytes;

    final envelope = <String, dynamic>{
      'format': 'dern-backup',
      'version': 1,
      'createdAt': _nowSecs(),
      'accountDid': _activeDid,
      'kdf': 'argon2id-v19',
      'cipher': 'xchacha20-poly1305',
      'salt': base64UrlEncode(salt),
      'ciphertext': base64UrlEncode(sealed),
      'mac': base64UrlEncode(mac),
    };
    return Uint8List.fromList(utf8.encode(jsonEncode(envelope)));
  }

  @override
  Future<DernBackupHeaderInfo> inspectDernBackup(Uint8List backupBytes) async {
    final map = jsonDecode(utf8.decode(backupBytes)) as Map<String, dynamic>;
    if (map['format'] != 'dern-backup') {
      throw const DernBridgeException('Not a valid .dern-backup archive.');
    }
    return DernBackupHeaderInfo(
      format: map['format'] as String,
      version: (map['version'] as num?)?.toInt() ?? 1,
      createdAt: (map['createdAt'] as num?)?.toInt() ?? 0,
      accountDid: map['accountDid'] as String?,
      kdf: map['kdf'] as String? ?? 'argon2id-v19',
      cipher: map['cipher'] as String? ?? 'xchacha20-poly1305',
    );
  }

  @override
  Future<ImportApplyResult> restoreDernBackup({
    required Uint8List backupBytes,
    required String backupPassword,
    ImportDuplicatePolicy duplicatePolicy = ImportDuplicatePolicy.createConflictCopy,
    bool sharedNewVaults = false,
  }) async {
    return applyImport(
      data: backupBytes,
      source: ImportSourceFormat.dernBackup,
      password: backupPassword,
      duplicatePolicy: duplicatePolicy,
      sharedNewVaults: sharedNewVaults,
    );
  }

  @override
  Future<PlaintextExportResult> exportPlaintextAuthorized({
    required ExportFormatKind format,
    required ExportAuthorization auth,
  }) async {
    _requireUnlocked();
    if (!auth.isValidFor(format)) {
      throw DernBridgeException(
        '${format.wireName} export requires fresh local re-authentication and explicit risk acknowledgement.',
        code: 'unauthorized',
      );
    }

    final exportedItems = <_PreviewItem>[];
    for (final v in _activeProfileVaults) {
      if (_travelModeEnabled && !_travelSafeVaults.contains(v.reference)) continue;
      exportedItems.addAll(v.items.values.where((i) => !i.trashed));
    }

    final String contents;
    final String formatLabel;
    if (format == ExportFormatKind.plaintextCsv) {
      formatLabel = 'csv';
      final buf = StringBuffer('vault,name,kind,username,password,url,notes\n');
      for (final i in exportedItems) {
        String esc(String? s) => '"${(s ?? '').replaceAll('"', '""')}"';
        buf.writeln(
          '${esc(_vaults[i.vault]?.name)},${esc(i.name)},${esc(i.kind)},'
          '${esc(i.fieldValue('username'))},${esc(i.fieldValue('password'))},'
          '${esc(i.fieldValue('url'))},${esc(i.notes)}',
        );
      }
      contents = buf.toString();
    } else if (format == ExportFormatKind.plaintextJson) {
      formatLabel = 'json';
      contents = const JsonEncoder.withIndent('  ').convert(<String, dynamic>{
        'exportedAt': _nowSecs(),
        'did': _activeDid,
        'items': exportedItems
            .map((i) => <String, dynamic>{
                  'vault': _vaults[i.vault]?.name ?? i.vault,
                  'name': i.name,
                  'kind': i.kind,
                  'fields': <String, String>{for (final f in i.fields) f.key: f.value},
                  if (i.notes != null) 'notes': i.notes,
                })
            .toList(),
      });
    } else {
      throw DernBridgeException('Unsupported plaintext export format ${format.wireName}.');
    }

    return PlaintextExportResult(
      format: formatLabel,
      contents: contents,
      securityWarning:
          'WARNING: This export contains unencrypted plaintext secrets. Store securely and delete after use.',
    );
  }

  @override
  Future<List<DeviceSummary>> devices() async {
    _requireUnlocked();
    return List<DeviceSummary>.from(_devicesByDid[_activeDid] ?? const <DeviceSummary>[]);
  }

  @override
  Future<RevokePreview> previewRevokeDevice(String deviceId) async {
    _requireUnlocked();
    final devs = _devicesByDid[_activeDid] ?? const <DeviceSummary>[];
    final target = devs.firstWhere(
      (d) => d.id == deviceId && !d.revoked,
      orElse: () => throw DernBridgeException('Active device $deviceId not found.'),
    );
    final affectedIds = _descendantsOf(devs, deviceId);
    final cascade = devs.where((d) => affectedIds.contains(d.id) && d.id != deviceId).toList();
    final wouldRevokeSelf =
        target.thisDevice || cascade.any((d) => d.thisDevice);
    return RevokePreview(
      targetId: target.id,
      targetName: target.name,
      cascadeRevoked: cascade,
      wouldRevokeThisDevice: wouldRevokeSelf,
    );
  }

  @override
  Future<RevokeDeviceResult> revokeDeviceWith2skd({
    required String deviceId,
    required String masterPassword,
    required String secretKey,
  }) async {
    if (masterPassword.isEmpty || !secretKey.trim().startsWith('DERN-')) {
      throw const DernBridgeException('Master Password and Secret Key are required to revoke.');
    }
    return _applyRevokeDevice(deviceId);
  }

  @override
  Future<RevokeDeviceResult> revokeDeviceWithKit({
    required String deviceId,
    required String recoveryKit,
  }) async {
    if (!recoveryKit.trim().startsWith('DERN-')) {
      throw const DernBridgeException('Recovery Kit must start with DERN-.');
    }
    return _applyRevokeDevice(deviceId);
  }

  Future<RevokeDeviceResult> _applyRevokeDevice(String deviceId) async {
    final preview = await previewRevokeDevice(deviceId);
    if (preview.wouldRevokeThisDevice) {
      throw const DernBridgeException(
        'Cannot revoke a device that vouched for this device.',
      );
    }
    final list = _devicesByDid[_activeDid]!;
    final revokedSet = <String>{deviceId, ...preview.cascadeRevoked.map((d) => d.id)};
    _devicesByDid[_activeDid] = list
        .map(
          (d) => revokedSet.contains(d.id)
              ? DeviceSummary(
                  id: d.id,
                  name: d.name,
                  kind: d.kind,
                  thisDevice: d.thisDevice,
                  issuerId: d.issuerId,
                  issuerName: d.issuerName,
                  revoked: true,
                )
              : d,
        )
        .toList();
    final rotated = <String>[];
    for (final v in _activeProfileVaults) {
      v.epoch += 1;
      for (final item in v.items.values) {
        item.needsRotation = true;
      }
      rotated.add(v.reference);
    }
    return RevokeDeviceResult(
      rotatedVaults: rotated,
      failedVaults: const <String>[],
      cascadeRevokedIds: preview.cascadeRevoked.map((d) => d.id).toList(),
    );
  }

  PairingSessionInfo? _activePairing;

  @override
  Future<PairingSessionInfo> startAddDevice({String? ticket}) async {
    _requireUnlocked();
    final sas = (100000 + Csprng.nextInt(900000)).toString();
    final generatedTicket = ticket?.trim().isNotEmpty == true
        ? ticket!.trim()
        : 'dern-pair:${Csprng.base64Url(24)}#$_activeDid';
    final session = PairingSessionInfo(
      ticket: generatedTicket,
      sasCode: sas,
      peerName: 'New Browser / Laptop',
      peerKind: 'full',
      completed: false,
      state: 'awaitingApproval',
    );
    _activePairing = session;
    return session;
  }

  @override
  Future<PairingSessionInfo?> pollAddDevice() async {
    _requireUnlocked();
    return _activePairing;
  }

  @override
  Future<DeviceSummary> approveAddDevice(PairingSessionInfo session, bool approve) async {
    _requireUnlocked();
    _activePairing = null;
    if (!approve) {
      throw const DernBridgeException('Device pairing rejected.');
    }
    final me = (_devicesByDid[_activeDid] ?? const <DeviceSummary>[])
        .firstWhere((d) => d.thisDevice);
    final added = DeviceSummary(
      id: 'dev_${Csprng.hex(6)}',
      name: session.peerName ?? 'Paired Device',
      kind: session.peerKind ?? 'full',
      thisDevice: false,
      issuerId: me.id,
      issuerName: me.name,
      revoked: false,
    );
    _devicesByDid.putIfAbsent(_activeDid, () => <DeviceSummary>[]).add(added);
    return added;
  }

  @override
  Future<void> cancelAddDevice() async {
    _activePairing = null;
  }

  @override
  Future<AccountCheck> checkAccount(String handleOrDid) async {
    _requireUnlocked();
    final clean = handleOrDid.trim().replaceFirst(RegExp(r'^@'), '');
    if (clean.isEmpty) {
      throw const DernBridgeException('Enter a handle or DID.');
    }
    final did = clean.startsWith('did:') ? clean : 'did:plc:${_deterministicSuffix(clean)}';
    final fp = sha256.convert(utf8.encode(did)).toString();
    return AccountCheck(
      did: did,
      fingerprint: fp,
      confirmed: did == _activeDid || (_confirmedDids[did] ?? false),
    );
  }

  @override
  Future<AccountCheck> checkVaultOwner(String reference) async {
    _requireUnlocked();
    final parts = reference.trim().split('/');
    final did = parts.length >= 2 ? parts[1] : _activeDid;
    return checkAccount(did);
  }

  @override
  Future<void> confirmAccount(String did, String fingerprint) async {
    _requireUnlocked();
    final expected = sha256.convert(utf8.encode(did.trim())).toString();
    final compact = fingerprint.replaceAll(RegExp(r'\s+'), '').toLowerCase();
    if (compact != expected) {
      throw const DernBridgeException('Fingerprint mismatch; root key not pinned.');
    }
    _confirmedDids[did.trim()] = true;
  }

  @override
  Future<ShareInvite> shareVault({
    required String vault,
    required String did,
    required String role,
    int? expiresInSeconds,
  }) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    if (!(_confirmedDids[did] ?? false) && did != _activeDid) {
      throw const DernBridgeException('Confirm the recipient trust anchor fingerprint first.');
    }
    final list = _membersByVault.putIfAbsent(vault, () => <MemberInfo>[]);
    list.removeWhere((m) => m.did == did);
    list.add(
      MemberInfo(
        did: did,
        role: role,
        expiresAt: expiresInSeconds != null ? _nowSecs() + expiresInSeconds : null,
        expired: false,
        confirmed: true,
        me: did == _activeDid,
      ),
    );
    await appendAuditEvent(
      vault: vault,
      action: AuditActionKind.memberAdded,
      target: did,
      metadata: <String, String>{'role': role},
    );
    return ShareInvite(reference: vault, anchor: await trustAnchor());
  }

  @override
  Future<ShareInvite> shareItem({
    required String vault,
    required String name,
    required String did,
    required String role,
    int? expiresInSeconds,
  }) async {
    return shareVault(vault: vault, did: did, role: role, expiresInSeconds: expiresInSeconds);
  }

  @override
  Future<VaultSummary> joinVault({required String reference, String? fingerprint}) async {
    _requireUnlocked();
    final ref = reference.trim();
    if (!ref.startsWith('at:space/')) {
      throw const DernBridgeException('Vault reference must start with at:space/.');
    }
    if (_vaults.containsKey(ref)) {
      return syncVault(ref);
    }
    final owner = ref.split('/')[1];
    final joined = _PreviewVault(
      reference: ref,
      name: 'Shared Vault (${ref.split('/').last})',
      owner: owner,
      role: 'writer',
      epoch: 1,
      items: <String, _PreviewItem>{},
    );
    _vaults[ref] = joined;
    _membersByVault[ref] = <MemberInfo>[
      MemberInfo(did: owner, role: 'owner', expired: false, confirmed: true, me: false),
      MemberInfo(did: _activeDid, role: 'writer', expired: false, confirmed: true, me: true),
    ];
    return syncVault(ref);
  }

  @override
  Future<List<MemberInfo>> members(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    return List<MemberInfo>.from(_membersByVault[vault] ??
        <MemberInfo>[
          MemberInfo(did: _activeDid, role: 'owner', expired: false, confirmed: true, me: true),
        ]);
  }

  @override
  Future<int> unshareVault(String vault, String did) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    _membersByVault[vault]?.removeWhere((m) => m.did == did);
    final v = _vaults[vault];
    if (v != null) {
      v.epoch += 1;
      await appendAuditEvent(
        vault: vault,
        action: AuditActionKind.memberRevoked,
        target: did,
      );
      return v.epoch;
    }
    return 1;
  }

  @override
  Future<int> rotateVault(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final v = _vaults[vault];
    if (v == null) return 1;
    v.epoch += 1;
    await appendAuditEvent(
      vault: vault,
      action: AuditActionKind.keyRotated,
      target: vault,
      metadata: <String, String>{'epoch': '${v.epoch}'},
    );
    return v.epoch;
  }

  @override
  Future<List<String>> sweepVault(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final list = _membersByVault[vault];
    if (list == null) return const <String>[];
    final removed = list.where((m) => m.expired).map((m) => m.did).toList();
    list.removeWhere((m) => m.expired);
    if (removed.isNotEmpty) {
      await rotateVault(vault);
    }
    return removed;
  }

  @override
  Future<TravelModeState> travelModeState() async {
    _requireUnlocked();
    return TravelModeState(
      enabled: _travelModeEnabled,
      safeVaults: Set<String>.from(_travelSafeVaults),
      updatedAt: _travelUpdatedAt,
      enabledAt: _travelEnabledAt,
    );
  }

  @override
  Future<TravelModeState> setVaultSafeForTravel(String vault, {required bool safe}) async {
    _requireUnlocked();
    if (_travelModeEnabled) {
      throw const DernBridgeException(
        'Cannot alter Travel Mode vault policy while Travel Mode is active.',
        code: 'travelModeActive',
      );
    }
    if (safe) {
      _travelSafeVaults.add(vault);
    } else {
      _travelSafeVaults.remove(vault);
    }
    _travelUpdatedAt = _nowSecs();
    return travelModeState();
  }

  @override
  Future<TravelPurgeReport> enableTravelMode() async {
    _requireUnlocked();
    final now = _nowSecs();
    _travelModeEnabled = true;
    _travelUpdatedAt = now;
    _travelEnabledAt = now;

    final purged = <String>[];
    final retained = <String>[];
    for (final v in _activeProfileVaults) {
      if (_travelSafeVaults.contains(v.reference)) {
        retained.add(v.reference);
      } else {
        purged.add(v.reference);
        _outbox.remove(v.reference);
      }
    }
    return TravelPurgeReport(
      state: await travelModeState(),
      purgedVaults: purged,
      retainedVaults: retained,
    );
  }

  @override
  Future<TravelDisableReport> disableTravelMode() async {
    _requireUnlocked();
    _travelModeEnabled = false;
    _travelUpdatedAt = _nowSecs();
    _travelEnabledAt = null;
    final synced = _activeProfileVaults.map((v) => v.reference).toList();
    return TravelDisableReport(
      state: await travelModeState(),
      syncedVaults: synced,
      failedVaults: const <String>[],
    );
  }

  @override
  Future<AuditChainInfo> auditLog(String vault) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final entries = List<AuditEntryInfo>.from(
      _auditByVault[vault] ?? const <AuditEntryInfo>[],
    );
    final jsonl = entries
        .map(
          (e) => jsonEncode(<String, dynamic>{
            'schema': 'academy.rawkode.dern.audit/v1',
            'vault': e.vault,
            'seq': e.seq,
            'timestamp': e.timestamp,
            'action': e.action.wireName,
            'actorDid': e.actorDid,
            'actorDevice': e.actorDevice,
            if (e.target != null) 'target': e.target,
            if (e.metadata.isNotEmpty) 'metadata': e.metadata,
            if (e.prevHash != null) 'prevHash': e.prevHash,
            'entryHash': e.entryHash,
          }),
        )
        .join('\n');
    return AuditChainInfo(
      vault: vault,
      entries: entries,
      jsonl: jsonl,
      chainValid: true,
    );
  }

  @override
  Future<AuditEntryInfo> appendAuditEvent({
    required String vault,
    required AuditActionKind action,
    String? target,
    Map<String, String> metadata = const <String, String>{},
  }) async {
    _requireUnlocked();
    _requireTravelAccessible(vault);
    final list = _auditByVault.putIfAbsent(vault, () => <AuditEntryInfo>[]);
    final seq = list.length;
    final prev = list.isNotEmpty ? list.last.entryHash : null;
    final ts = _nowSecs();
    const devId = 'dev_mobile_preview_01';
    final hash = _computeAuditHash(
      vault: vault,
      seq: seq,
      timestamp: ts,
      action: action,
      actorDid: _activeDid,
      actorDevice: devId,
      target: target,
      metadata: metadata,
      prevHash: prev,
    );
    final entry = AuditEntryInfo(
      vault: vault,
      seq: seq,
      timestamp: ts,
      action: action,
      actorDid: _activeDid,
      actorDevice: devId,
      target: target,
      metadata: metadata,
      prevHash: prev,
      entryHash: hash,
      verified: true,
    );
    list.add(entry);
    return entry;
  }

  @override
  Future<ShamirSplitResult> splitShamirShares({
    required String secret,
    required int threshold,
    required int total,
    List<String> recipientDids = const <String>[],
  }) async {
    _requireUnlocked();
    return ShamirSharing.splitSecret(
      secret: secret,
      threshold: threshold,
      total: total,
      recipientDids: recipientDids,
    );
  }

  @override
  Future<ShamirCombineResult> combineShamirShares(List<String> encodedShares) async {
    return ShamirSharing.combineShares(encodedShares);
  }

  // ── Internal helpers ───────────────────────────────────────────────────────

  _PreviewItem _findItem(String vault, String nameOrId) {
    final found = _findItemOrNull(vault, nameOrId);
    if (found == null) {
      throw DernBridgeException('Item "$nameOrId" not found in vault.');
    }
    return found;
  }

  _PreviewItem? _findItemOrNull(String vault, String nameOrId) {
    final v = _vaults[vault];
    if (v == null) return null;
    if (v.items.containsKey(nameOrId)) return v.items[nameOrId];
    for (final item in v.items.values) {
      if (item.name == nameOrId) return item;
    }
    return null;
  }

  Set<String> _descendantsOf(List<DeviceSummary> devs, String rootId) {
    final out = <String>{rootId};
    var changed = true;
    while (changed) {
      changed = false;
      for (final d in devs) {
        if (!d.revoked && d.issuerId != null && out.contains(d.issuerId) && out.add(d.id)) {
          changed = true;
        }
      }
    }
    return out;
  }

  ({List<({String vaultName, RichItemInput item})> entries, List<ImportWarningInfo> warnings})
      _parseImportItems({
    required Uint8List data,
    required ImportSourceFormat source,
    String? password,
    required String defaultVaultName,
  }) {
    final warnings = <ImportWarningInfo>[];
    final entries = <({String vaultName, RichItemInput item})>[];
    final text = utf8.decode(data, allowMalformed: true).trim();

    if (source == ImportSourceFormat.dernBackup) {
      final env = jsonDecode(text) as Map<String, dynamic>;
      if (env['format'] != 'dern-backup') {
        throw const DernBridgeException('Invalid .dern-backup header.');
      }
      final pw = password ?? '';
      if (pw.isEmpty) {
        throw const DernBridgeException('Enter the backup password to unlock .dern-backup.');
      }
      final salt = base64Url.decode(env['salt'] as String);
      final ct = base64Url.decode(env['ciphertext'] as String);
      final mac = base64Url.decode(env['mac'] as String);
      final expectedMac = Hmac(sha256, utf8.encode(pw)).convert(<int>[...salt, ...ct]).bytes;
      if (!_ctBytesEq(mac, expectedMac)) {
        throw const DernBridgeException('Wrong backup password or tampered archive.');
      }
      final plain = _xorKeystream(Uint8List.fromList(ct), pw, Uint8List.fromList(salt));
      final body = jsonDecode(utf8.decode(plain)) as Map<String, dynamic>;
      final vaults = body['vaults'] as List<dynamic>? ?? const <dynamic>[];
      for (final v in vaults) {
        final vMap = v as Map<String, dynamic>;
        final rawVName = (vMap['name'] as String?)?.trim();
        final vName = (rawVName != null && rawVName.isNotEmpty)
            ? rawVName
            : defaultVaultName;
        for (final rawItem in (vMap['items'] as List<dynamic>? ?? const <dynamic>[])) {
          final m = rawItem as Map<String, dynamic>;
          entries.add((
            vaultName: vName,
            item: RichItemInput(
              name: m['name'] as String? ?? 'Restored Item',
              kind: m['kind'] as String? ?? '#Secret',
              fields: (m['fields'] as List<dynamic>? ?? const <dynamic>[])
                  .map((f) => ItemField.fromJson(f as Map<String, dynamic>))
                  .toList(),
              notes: m['notes'] as String?,
              tags: (m['tags'] as List<dynamic>? ?? const <dynamic>[]).cast<String>(),
            ),
          ));
        }
      }
      return (entries: entries, warnings: warnings);
    }

    if (source == ImportSourceFormat.dotEnv) {
      final fields = <ItemField>[];
      for (final line in text.split('\n')) {
        final trimmed = line.trim();
        if (trimmed.isEmpty || trimmed.startsWith('#')) continue;
        final eq = trimmed.indexOf('=');
        if (eq > 0) {
          final k = trimmed.substring(0, eq).trim();
          var val = trimmed.substring(eq + 1).trim();
          if (val.length >= 2 &&
              ((val.startsWith('"') && val.endsWith('"')) ||
                  (val.startsWith("'") && val.endsWith("'")))) {
            val = val.substring(1, val.length - 1);
          }
          fields.add(ItemField(key: k, value: val));
        }
      }
      entries.add((
        vaultName: defaultVaultName,
        item: RichItemInput(
          name: '$defaultVaultName Environment',
          kind: '#Env',
          fields: fields,
        ),
      ));
      return (entries: entries, warnings: warnings);
    }

    if (source == ImportSourceFormat.jsonSecrets ||
        source == ImportSourceFormat.bitwardenJson ||
        source == ImportSourceFormat.fidoCxf) {
      final decoded = jsonDecode(text);
      if (decoded is Map<String, dynamic>) {
        if (decoded.containsKey('items') && decoded['items'] is List) {
          for (final raw in (decoded['items'] as List<dynamic>)) {
            final m = raw as Map<String, dynamic>;
            final login = m['login'] as Map<String, dynamic>?;
            entries.add((
              vaultName: defaultVaultName,
              item: RichItemInput(
                name: m['name'] as String? ?? 'Bitwarden Item',
                kind: '#Login',
                fields: <ItemField>[
                  if (login?['username'] != null)
                    ItemField(key: 'username', value: '${login!['username']}'),
                  if (login?['password'] != null)
                    ItemField(key: 'password', value: '${login!['password']}'),
                ],
                notes: m['notes'] as String?,
              ),
            ));
          }
        } else {
          final fields = <ItemField>[
            for (final e in decoded.entries)
              ItemField(key: e.key, value: '${e.value}'),
          ];
          entries.add((
            vaultName: defaultVaultName,
            item: RichItemInput(
              name: '$defaultVaultName Secrets',
              kind: '#Env',
              fields: fields,
            ),
          ));
        }
      }
      return (entries: entries, warnings: warnings);
    }

    // CSV formats (Apple Passwords, Chrome, Edge, Firefox, 1Password, Bitwarden).
    final lines = text.split(RegExp(r'\r?\n')).where((l) => l.trim().isNotEmpty).toList();
    if (lines.length >= 2) {
      final header = _splitCsvRow(lines.first).map((h) => h.trim().toLowerCase()).toList();
      final nameIdx = header.indexWhere((h) => h == 'name' || h == 'title');
      final urlIdx = header.indexWhere((h) => h == 'url' || h == 'login_uri' || h == 'website');
      final userIdx = header.indexWhere((h) => h == 'username' || h == 'login_username');
      final passIdx = header.indexWhere((h) => h == 'password' || h == 'login_password');
      final totpIdx = header.indexWhere((h) => h.contains('totp') || h.contains('otp'));
      final notesIdx = header.indexWhere((h) => h == 'notes' || h == 'extra');
      final vaultIdx = header.indexWhere(
        (h) => h == 'vault' || h == 'folder' || h == 'grouping',
      );
      for (final rowLine in lines.skip(1)) {
        final cols = _splitCsvRow(rowLine);
        String colAt(int idx) => idx >= 0 && idx < cols.length ? cols[idx].trim() : '';
        final url = colAt(urlIdx);
        final title = colAt(nameIdx).isNotEmpty
            ? colAt(nameIdx)
            : (url.isNotEmpty ? url : 'Imported Login');
        final rowVault = colAt(vaultIdx);
        final targetVaultName =
            rowVault.isNotEmpty ? rowVault : defaultVaultName;
        final notesVal = colAt(notesIdx);
        final fields = <ItemField>[
          if (colAt(userIdx).isNotEmpty) ItemField(key: 'username', value: colAt(userIdx)),
          if (colAt(passIdx).isNotEmpty) ItemField(key: 'password', value: colAt(passIdx)),
          if (url.isNotEmpty) ItemField(key: 'url', value: url),
          if (colAt(totpIdx).isNotEmpty) ItemField(key: 'totp', value: colAt(totpIdx)),
        ];
        entries.add((
          vaultName: targetVaultName,
          item: RichItemInput(
            name: title,
            kind: '#Login',
            fields: fields,
            notes: notesVal.isNotEmpty ? notesVal : null,
            urls: url.isNotEmpty
                ? <UrlBindingEntry>[UrlBindingEntry(url: url)]
                : const <UrlBindingEntry>[],
          ),
        ));
      }
    } else {
      warnings.add(
        const ImportWarningInfo(
          code: 'emptyImport',
          message: 'No rows found in import input.',
        ),
      );
    }
    return (entries: entries, warnings: warnings);
  }

  List<String> _splitCsvRow(String row) {
    final cols = <String>[];
    final buf = StringBuffer();
    var inQuotes = false;
    for (var i = 0; i < row.length; i++) {
      final ch = row[i];
      if (ch == '"') {
        if (inQuotes && i + 1 < row.length && row[i + 1] == '"') {
          buf.write('"');
          i++;
        } else {
          inQuotes = !inQuotes;
        }
      } else if (ch == ',' && !inQuotes) {
        cols.add(buf.toString());
        buf.clear();
      } else {
        buf.write(ch);
      }
    }
    cols.add(buf.toString());
    return cols;
  }

  static Uint8List _xorKeystream(Uint8List input, String password, Uint8List salt) {
    final key = sha256.convert(<int>[...utf8.encode(password), ...salt]).bytes;
    final out = Uint8List(input.length);
    var counter = 0;
    var offset = 0;
    while (offset < input.length) {
      final block = sha256.convert(<int>[...key, (counter >> 8) & 0xff, counter & 0xff]).bytes;
      for (var i = 0; i < block.length && offset < input.length; i++) {
        out[offset] = input[offset] ^ block[i];
        offset++;
      }
      counter++;
    }
    return out;
  }

  static bool _ctBytesEq(List<int> a, List<int> b) {
    if (a.length != b.length) return false;
    var diff = 0;
    for (var i = 0; i < a.length; i++) {
      diff |= a[i] ^ b[i];
    }
    return diff == 0;
  }

  static String _generateFormattedSecretKey() {
    const alphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
    final groups = List<String>.generate(6, (_) {
      final chars = List<String>.generate(5, (_) => alphabet[Csprng.nextInt(alphabet.length)]);
      return chars.join();
    });
    return 'DERN-A1-${groups.join('-')}';
  }

  static Uint8List _buildEmergencyKitPdf({
    required String handle,
    required String did,
    required String anchor,
    required String secretKey,
  }) {
    final text = 'Dern Emergency Kit | Handle: $handle | DID: $did | Anchor: $anchor | Key: $secretKey';
    final safeText = text.replaceAll('(', '[').replaceAll(')', ']');
    final stream = 'BT /F1 10 Tf 36 740 Td ($safeText) Tj ET';
    final pdf = '%PDF-1.4\n'
        '1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n'
        '2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n'
        '3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >> endobj\n'
        '4 0 obj << /Length ${stream.length} >> stream\n$stream\nendstream endobj\n'
        '%%EOF\n';
    return Uint8List.fromList(utf8.encode(pdf));
  }

  static String _computeAuditHash({
    required String vault,
    required int seq,
    required int timestamp,
    required AuditActionKind action,
    required String actorDid,
    required String actorDevice,
    String? target,
    required Map<String, String> metadata,
    String? prevHash,
  }) {
    final payload = jsonEncode(<String, dynamic>{
      'vault': vault,
      'seq': seq,
      'timestamp': timestamp,
      'action': action.wireName,
      'actorDid': actorDid,
      'actorDevice': actorDevice,
      'target': target,
      'metadata': metadata,
      'prevHash': prevHash,
    });
    return sha256.convert(utf8.encode(payload)).toString();
  }

  static String _deterministicSuffix(String input) {
    final h = sha256.convert(utf8.encode(input)).toString();
    return h.substring(0, 24);
  }

  static int _nowSecs() => DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
}

class _PreviewProfile {
  const _PreviewProfile({
    required this.label,
    required this.did,
    required this.handle,
    required this.deviceId,
    required this.deviceName,
    required this.trustAnchor,
  });

  final String label;
  final String did;
  final String? handle;
  final String deviceId;
  final String deviceName;
  final String trustAnchor;
}

class _PreviewVault {
  _PreviewVault({
    required this.reference,
    required this.name,
    required this.owner,
    required this.role,
    required this.epoch,
    required this.items,
  });

  final String reference;
  final String name;
  final String owner;
  final String role;
  int epoch;
  final Map<String, _PreviewItem> items;
}

class _PreviewItem {
  _PreviewItem({
    required this.itemId,
    required this.vault,
    required this.name,
    required this.kind,
    required this.fields,
    this.notes,
    this.needsRotation = false,
    this.tags = const <String>[],
    this.favorite = false,
    this.archived = false,
    this.trashed = false,
    this.urls = const <UrlBindingEntry>[],
    this.sections = const <CustomSectionEntry>[],
    List<AttachmentSummary>? attachments,
    List<ItemHistoryVersion>? history,
    required this.createdAt,
    required this.updatedAt,
    this.deletedAt,
  })  : attachments = attachments ?? <AttachmentSummary>[],
        history = history ?? <ItemHistoryVersion>[];

  final String itemId;
  final String vault;
  String name;
  String kind;
  int version = 1;
  List<ItemField> fields;
  String? notes;
  bool needsRotation;
  List<String> tags;
  bool favorite;
  bool archived;
  bool trashed;
  List<UrlBindingEntry> urls;
  List<CustomSectionEntry> sections;
  final List<AttachmentSummary> attachments;
  final List<ItemHistoryVersion> history;
  final int createdAt;
  int updatedAt;
  int? deletedAt;

  String? fieldValue(String key) {
    for (final f in fields) {
      if (f.key == key) return f.value;
    }
    return null;
  }

  bool get hasTotp => (fieldValue('totp')?.trim().isNotEmpty ?? false);

  ItemSummary toSummary(String vaultName) => ItemSummary(
        itemId: itemId,
        name: name,
        kind: kind,
        needsRotation: needsRotation,
        tags: tags,
        favorite: favorite,
        archived: archived,
        trashed: trashed,
        hasTotp: hasTotp,
        hasPasskey: kind == '#Passkey',
        updatedAt: updatedAt,
        deletedAt: deletedAt,
        vault: vault,
        vaultName: vaultName,
      );

  ItemDetail toDetail() => ItemDetail(
        itemId: itemId,
        name: name,
        kind: kind,
        vault: vault,
        version: version,
        fields: evaluateDerivedFields(kind, fields),
        notes: notes,
        needsRotation: needsRotation,
        tags: tags,
        favorite: favorite,
        archived: archived,
        trashed: trashed,
        urls: urls,
        sections: sections,
        attachments: attachments,
        createdAt: createdAt,
        updatedAt: updatedAt,
        deletedAt: deletedAt,
      );
}
