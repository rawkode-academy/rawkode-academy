import 'models.dart';

/// All 20 core CUE item templates matching `crates/dern-mobile/src/items.rs`.
const List<ItemTypeInfo> coreItemTemplates = <ItemTypeInfo>[
  ItemTypeInfo(
    kind: '#Secret',
    description: 'A single secret value.',
    fields: <FieldSpec>[
      FieldSpec(key: 'value', required: true, secret: true, tier: FieldTier.primary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Login',
    description: 'A website or service login.',
    fields: <FieldSpec>[
      FieldSpec(key: 'username', tier: FieldTier.primary),
      FieldSpec(key: 'password', required: true, secret: true, tier: FieldTier.primary),
      FieldSpec(key: 'url', hint: 'https://…', tier: FieldTier.secondary),
      FieldSpec(
        key: 'totp',
        secret: true,
        hint: 'otpauth:// URI or base32 secret',
        tier: FieldTier.primary,
      ),
    ],
  ),
  ItemTypeInfo(
    kind: '#Note',
    description: 'Free text.',
    fields: <FieldSpec>[
      FieldSpec(key: 'text', required: true, multiline: true, tier: FieldTier.primary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Env',
    description: 'Environment variables, one per field.',
    fields: <FieldSpec>[],
    open: true,
  ),
  ItemTypeInfo(
    kind: '#ApiKey',
    description: 'An API key, optionally with its service and secret half.',
    fields: <FieldSpec>[
      FieldSpec(key: 'key', required: true, secret: true, tier: FieldTier.primary),
      FieldSpec(key: 'secret', secret: true, tier: FieldTier.primary),
      FieldSpec(key: 'service', tier: FieldTier.secondary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Database',
    description: 'Database credentials; the URL is derived.',
    fields: <FieldSpec>[
      FieldSpec(key: 'user', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'password', required: true, secret: true, tier: FieldTier.primary),
      FieldSpec(key: 'host', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'port', hint: 'defaults to 5432', tier: FieldTier.secondary),
      FieldSpec(key: 'name', required: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'scheme',
        hint: 'postgres (default), mysql or mongodb',
        tier: FieldTier.secondary,
      ),
    ],
  ),
  ItemTypeInfo(
    kind: '#SshKey',
    description: 'An SSH key pair.',
    fields: <FieldSpec>[
      FieldSpec(
        key: 'privateKey',
        required: true,
        secret: true,
        multiline: true,
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'publicKey', hint: 'ssh-… or ecdsa-…', tier: FieldTier.primary),
      FieldSpec(key: 'passphrase', secret: true, tier: FieldTier.secondary),
    ],
  ),
  ItemTypeInfo(
    kind: '#CreditCard',
    description: 'A payment card.',
    fields: <FieldSpec>[
      FieldSpec(key: 'holder', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'number', required: true, secret: true, tier: FieldTier.primary),
      FieldSpec(key: 'expiry', required: true, hint: 'MM/YY', tier: FieldTier.primary),
      FieldSpec(
        key: 'cvc',
        required: true,
        secret: true,
        hint: '3 or 4 digits',
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'pin', secret: true, hint: '4 to 8 digits', tier: FieldTier.secondary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Passport',
    description: 'A passport.',
    fields: <FieldSpec>[
      FieldSpec(key: 'number', required: true, secret: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'country',
        required: true,
        hint: 'ISO 3166-1 alpha-3, such as GBR',
        tier: FieldTier.secondary,
      ),
      FieldSpec(key: 'surname', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'givenNames', required: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'dateOfBirth',
        required: true,
        hint: 'YYYY-MM-DD',
        tier: FieldTier.secondary,
      ),
      FieldSpec(key: 'issued', hint: 'YYYY-MM-DD', tier: FieldTier.tertiary),
      FieldSpec(
        key: 'expires',
        required: true,
        hint: 'YYYY-MM-DD',
        tier: FieldTier.primary,
      ),
    ],
  ),
  ItemTypeInfo(
    kind: '#DrivingLicence',
    description: 'A driving licence.',
    fields: <FieldSpec>[
      FieldSpec(key: 'number', required: true, secret: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'country',
        required: true,
        hint: 'such as GB or GBR',
        tier: FieldTier.secondary,
      ),
      FieldSpec(key: 'surname', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'givenNames', required: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'expires',
        required: true,
        hint: 'YYYY-MM-DD',
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'categories', tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Passkey',
    description: 'A WebAuthn / FIDO2 passkey.',
    fields: <FieldSpec>[
      FieldSpec(key: 'rpId', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'rpName', tier: FieldTier.primary),
      FieldSpec(key: 'userName', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'userDisplayName', tier: FieldTier.secondary),
      FieldSpec(key: 'userHandle', tier: FieldTier.tertiary),
      FieldSpec(key: 'credentialId', required: true, tier: FieldTier.secondary),
      FieldSpec(
        key: 'privateKey',
        required: true,
        secret: true,
        tier: FieldTier.tertiary,
      ),
      FieldSpec(key: 'publicKey', tier: FieldTier.tertiary),
      FieldSpec(key: 'signCount', tier: FieldTier.secondary),
    ],
  ),
  ItemTypeInfo(
    kind: '#BankAccount',
    description: 'A bank account.',
    fields: <FieldSpec>[
      FieldSpec(key: 'bankName', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'accountHolder', tier: FieldTier.secondary),
      FieldSpec(key: 'accountType', tier: FieldTier.secondary),
      FieldSpec(key: 'routingNumber', tier: FieldTier.primary),
      FieldSpec(
        key: 'accountNumber',
        required: true,
        secret: true,
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'iban', secret: true, tier: FieldTier.secondary),
      FieldSpec(key: 'swiftBic', tier: FieldTier.secondary),
      FieldSpec(key: 'sortCode', tier: FieldTier.primary),
      FieldSpec(key: 'branchPhone', tier: FieldTier.tertiary),
      FieldSpec(key: 'pin', secret: true, tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#CryptoWallet',
    description: 'A cryptocurrency wallet.',
    fields: <FieldSpec>[
      FieldSpec(key: 'walletName', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'network', tier: FieldTier.secondary),
      FieldSpec(key: 'address', tier: FieldTier.primary),
      FieldSpec(
        key: 'seedPhrase',
        secret: true,
        multiline: true,
        tier: FieldTier.primary,
      ),
      FieldSpec(
        key: 'privateKey',
        secret: true,
        multiline: true,
        tier: FieldTier.secondary,
      ),
      FieldSpec(key: 'derivationPath', tier: FieldTier.tertiary),
      FieldSpec(key: 'pin', secret: true, tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#SoftwareLicense',
    description: 'A software licence key.',
    fields: <FieldSpec>[
      FieldSpec(key: 'product', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'version', tier: FieldTier.secondary),
      FieldSpec(
        key: 'licenseKey',
        required: true,
        secret: true,
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'registeredTo', tier: FieldTier.secondary),
      FieldSpec(key: 'email', tier: FieldTier.secondary),
      FieldSpec(key: 'company', tier: FieldTier.tertiary),
      FieldSpec(key: 'purchaseDate', hint: 'YYYY-MM-DD', tier: FieldTier.tertiary),
      FieldSpec(key: 'expires', hint: 'YYYY-MM-DD', tier: FieldTier.secondary),
      FieldSpec(key: 'publisher', tier: FieldTier.tertiary),
      FieldSpec(key: 'website', tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Identity',
    description: 'A personal identity and address.',
    fields: <FieldSpec>[
      FieldSpec(key: 'firstName', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'middleName', tier: FieldTier.tertiary),
      FieldSpec(key: 'lastName', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'username', tier: FieldTier.secondary),
      FieldSpec(key: 'email', tier: FieldTier.primary),
      FieldSpec(key: 'phone', tier: FieldTier.primary),
      FieldSpec(key: 'birthDate', hint: 'YYYY-MM-DD', tier: FieldTier.tertiary),
      FieldSpec(key: 'company', tier: FieldTier.tertiary),
      FieldSpec(key: 'jobTitle', tier: FieldTier.tertiary),
      FieldSpec(key: 'street', tier: FieldTier.secondary),
      FieldSpec(key: 'city', tier: FieldTier.secondary),
      FieldSpec(key: 'region', tier: FieldTier.secondary),
      FieldSpec(key: 'postalCode', tier: FieldTier.secondary),
      FieldSpec(key: 'country', tier: FieldTier.secondary),
      FieldSpec(key: 'website', tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Server',
    description: 'A remote server and SSH credentials.',
    fields: <FieldSpec>[
      FieldSpec(key: 'host', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'port', tier: FieldTier.secondary),
      FieldSpec(key: 'username', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'password', secret: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'sshKey',
        secret: true,
        multiline: true,
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'adminUrl', tier: FieldTier.secondary),
      FieldSpec(key: 'hostingProvider', tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#WirelessRouter',
    description: 'A Wi-Fi network and router admin credentials.',
    fields: <FieldSpec>[
      FieldSpec(key: 'ssid', required: true, tier: FieldTier.primary),
      FieldSpec(
        key: 'password',
        required: true,
        secret: true,
        tier: FieldTier.primary,
      ),
      FieldSpec(key: 'security', tier: FieldTier.secondary),
      FieldSpec(key: 'adminUrl', tier: FieldTier.secondary),
      FieldSpec(key: 'adminUsername', tier: FieldTier.secondary),
      FieldSpec(key: 'adminPassword', secret: true, tier: FieldTier.secondary),
      FieldSpec(key: 'macAddress', tier: FieldTier.tertiary),
      FieldSpec(key: 'stationName', tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#MedicalRecord',
    description: 'A medical record.',
    fields: <FieldSpec>[
      FieldSpec(key: 'patientName', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'date', hint: 'YYYY-MM-DD', tier: FieldTier.tertiary),
      FieldSpec(key: 'provider', tier: FieldTier.primary),
      FieldSpec(key: 'providerPhone', tier: FieldTier.secondary),
      FieldSpec(key: 'reason', tier: FieldTier.tertiary),
      FieldSpec(key: 'medication', tier: FieldTier.secondary),
      FieldSpec(key: 'dosage', tier: FieldTier.secondary),
      FieldSpec(key: 'policyNumber', tier: FieldTier.secondary),
      FieldSpec(key: 'groupNumber', tier: FieldTier.secondary),
      FieldSpec(key: 'bloodType', tier: FieldTier.primary),
      FieldSpec(key: 'allergies', tier: FieldTier.primary),
      FieldSpec(key: 'notes', multiline: true, tier: FieldTier.tertiary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Membership',
    description: 'A club or organisation membership.',
    fields: <FieldSpec>[
      FieldSpec(key: 'organization', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'memberName', tier: FieldTier.primary),
      FieldSpec(key: 'memberId', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'pin', secret: true, tier: FieldTier.secondary),
      FieldSpec(key: 'since', hint: 'YYYY-MM-DD', tier: FieldTier.tertiary),
      FieldSpec(key: 'expires', hint: 'YYYY-MM-DD', tier: FieldTier.secondary),
      FieldSpec(key: 'telephone', tier: FieldTier.tertiary),
      FieldSpec(key: 'website', tier: FieldTier.secondary),
    ],
  ),
  ItemTypeInfo(
    kind: '#Document',
    description: 'A document reference.',
    fields: <FieldSpec>[
      FieldSpec(key: 'title', required: true, tier: FieldTier.primary),
      FieldSpec(key: 'description', multiline: true, tier: FieldTier.secondary),
      FieldSpec(key: 'category', tier: FieldTier.secondary),
      FieldSpec(key: 'issued', hint: 'YYYY-MM-DD', tier: FieldTier.tertiary),
      FieldSpec(key: 'expires', hint: 'YYYY-MM-DD', tier: FieldTier.primary),
      FieldSpec(key: 'issuer', tier: FieldTier.secondary),
      FieldSpec(key: 'reference', tier: FieldTier.primary),
    ],
  ),
];

/// Finds the built-in template spec for [kind] (with or without leading `#`).
ItemTypeInfo? findTemplateByKind(String kind) {
  final normalized = kind.startsWith('#') ? kind : '#$kind';
  for (final tpl in coreItemTemplates) {
    if (tpl.kind.toLowerCase() == normalized.toLowerCase()) {
      return tpl;
    }
  }
  return null;
}

/// Resolves the active [ItemTypeInfo] for [kind], checking vault-supplied CUE
/// schemas in [vaultTypes] first before falling back to [coreItemTemplates].
ItemTypeInfo? resolveItemType(String kind, List<ItemTypeInfo> vaultTypes) {
  final normalized = kind.startsWith('#') ? kind : '#$kind';
  for (final t in vaultTypes) {
    if (t.kind.toLowerCase() == normalized.toLowerCase()) {
      return t;
    }
  }
  return findTemplateByKind(normalized);
}

/// Resolves the [FieldTier] of [key] for [typeInfo], defaulting derived fields
/// and unannotated custom fields to [FieldTier.primary].
FieldTier fieldTierFor(
  ItemTypeInfo? typeInfo,
  String key, {
  bool derived = false,
}) {
  if (typeInfo != null) {
    for (final spec in typeInfo.fields) {
      if (spec.key == key) return spec.tier;
    }
  }
  if (derived) return FieldTier.primary;
  return FieldTier.primary;
}

/// Formats a CUE type name (e.g. `#CreditCard` -> `Credit Card`).
String formatKindLabel(String kind) {
  final raw = kind.startsWith('#') ? kind.substring(1) : kind;
  if (raw.isEmpty) return 'Item';
  final spaced = raw.replaceAllMapped(
    RegExp(r'([a-z0-9])([A-Z])'),
    (m) => '${m[1]} ${m[2]}',
  );
  return switch (raw) {
    'ApiKey' => 'API Key',
    'SshKey' => 'SSH Key',
    'Env' => 'Environment Variables',
    _ => spaced,
  };
}

const Map<String, String> _fieldLabelOverrides = <String, String>{
  'totp': 'One-time code',
  'url': 'Website URL',
  'rpId': 'Relying party ID',
  'rpName': 'Service name',
  'userName': 'Username',
  'userDisplayName': 'Display name',
  'userHandle': 'User handle',
  'credentialId': 'Credential ID',
  'signCount': 'Sign count',
  'cvc': 'CVC',
  'pin': 'PIN',
  'iban': 'IBAN',
  'swiftBic': 'SWIFT / BIC',
  'ssid': 'Wi-Fi network (SSID)',
  'sshKey': 'SSH key',
  'privateKey': 'Private key',
  'publicKey': 'Public key',
  'adminUrl': 'Admin URL',
  'adminUsername': 'Admin username',
  'adminPassword': 'Admin password',
  'macAddress': 'MAC address',
  'givenNames': 'Given names',
  'dateOfBirth': 'Date of birth',
  'birthDate': 'Birth date',
  'memberId': 'Member ID',
};

/// Formats a camelCase / acronym CUE field key into a clean human label.
String formatFieldLabel(String key) {
  final override = _fieldLabelOverrides[key];
  if (override != null) return override;
  if (key.isEmpty) return key;
  final words = key
      .replaceAll('_', ' ')
      .replaceAllMapped(
        RegExp(r'([a-z0-9])([A-Z])'),
        (m) => '${m[1]} ${m[2]}',
      )
      .trim()
      .split(RegExp(r'\s+'));
  if (words.isEmpty) return key;
  final formatted = <String>[
    for (var i = 0; i < words.length; i++)
      if (i == 0)
        words[i][0].toUpperCase() + words[i].substring(1)
      else
        words[i].toLowerCase(),
  ];
  return formatted.join(' ');
}

/// Returns whether [key] inside [kind] should be masked by default.
bool isSecretFieldKey(String kind, String key, [ItemTypeInfo? typeInfo]) {
  if (typeInfo != null) {
    for (final spec in typeInfo.fields) {
      if (spec.key == key) return spec.secret;
    }
  }
  final tpl = findTemplateByKind(kind);
  if (tpl != null) {
    for (final spec in tpl.fields) {
      if (spec.key == key) return spec.secret;
    }
  }
  final lower = key.toLowerCase();
  const nonSecret = <String>{
    'username',
    'email',
    'user',
    'url',
    'website',
    'host',
    'hostname',
    'port',
    'database',
    'name',
    'tags',
    'favorite',
    'archived',
    'kind',
    'holder',
    'expiry',
    'rpid',
    'rpname',
    'publickey',
    'ssid',
    'title',
  };
  if (kind == '#Env') return true;
  return !nonSecret.contains(lower);
}

/// Evaluates CUE-derived fields (such as `#Database.url`) in memory.
List<ItemField> evaluateDerivedFields(String kind, List<ItemField> storedFields) {
  final nonDerived = storedFields.where((f) => !f.derived).toList();
  final byKey = <String, String>{for (final f in nonDerived) f.key: f.value};

  if (kind == '#Database') {
    final user = byKey['user'] ?? '';
    final password = byKey['password'] ?? '';
    final host = byKey['host'] ?? '';
    final name = byKey['name'] ?? '';
    final scheme = (byKey['scheme']?.trim().isNotEmpty ?? false)
        ? byKey['scheme']!.trim()
        : 'postgres';
    final port = (byKey['port']?.trim().isNotEmpty ?? false)
        ? byKey['port']!.trim()
        : switch (scheme) {
            'mysql' => '3306',
            'mongodb' => '27017',
            _ => '5432',
          };
    if (user.isNotEmpty && host.isNotEmpty && name.isNotEmpty) {
      final auth = password.isNotEmpty ? '$user:$password@' : '$user@';
      final derivedUrl = '$scheme://$auth$host:$port/$name';
      return <ItemField>[
        ...nonDerived,
        ItemField(key: 'url', value: derivedUrl, derived: true),
      ];
    }
  }
  return nonDerived;
}
