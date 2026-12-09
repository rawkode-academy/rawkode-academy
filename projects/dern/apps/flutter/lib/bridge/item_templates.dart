import 'models.dart';

/// All 20 core CUE item templates matching `crates/dern-mobile/src/items.rs`.
const List<ItemTypeInfo> coreItemTemplates = <ItemTypeInfo>[
  ItemTypeInfo(
    kind: '#Secret',
    description: 'A single secret value.',
    fields: <FieldSpec>[
      FieldSpec(key: 'value', required: true, secret: true),
    ],
  ),
  ItemTypeInfo(
    kind: '#Login',
    description: 'A website or service login.',
    fields: <FieldSpec>[
      FieldSpec(key: 'username'),
      FieldSpec(key: 'password', required: true, secret: true),
      FieldSpec(key: 'url', hint: 'https://…'),
      FieldSpec(key: 'totp', secret: true, hint: 'otpauth:// URI or base32 secret'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Note',
    description: 'Free text.',
    fields: <FieldSpec>[
      FieldSpec(key: 'text', required: true, multiline: true),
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
      FieldSpec(key: 'key', required: true, secret: true),
      FieldSpec(key: 'secret', secret: true),
      FieldSpec(key: 'service'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Database',
    description: 'Database credentials; the URL is derived.',
    fields: <FieldSpec>[
      FieldSpec(key: 'user', required: true),
      FieldSpec(key: 'password', required: true, secret: true),
      FieldSpec(key: 'host', required: true),
      FieldSpec(key: 'port', hint: 'defaults to 5432'),
      FieldSpec(key: 'name', required: true),
      FieldSpec(key: 'scheme', hint: 'postgres (default), mysql or mongodb'),
    ],
  ),
  ItemTypeInfo(
    kind: '#SshKey',
    description: 'An SSH key pair.',
    fields: <FieldSpec>[
      FieldSpec(key: 'privateKey', required: true, secret: true, multiline: true),
      FieldSpec(key: 'publicKey', hint: 'ssh-… or ecdsa-…'),
      FieldSpec(key: 'passphrase', secret: true),
    ],
  ),
  ItemTypeInfo(
    kind: '#CreditCard',
    description: 'A payment card.',
    fields: <FieldSpec>[
      FieldSpec(key: 'holder', required: true),
      FieldSpec(key: 'number', required: true, secret: true),
      FieldSpec(key: 'expiry', required: true, hint: 'MM/YY'),
      FieldSpec(key: 'cvc', required: true, secret: true, hint: '3 or 4 digits'),
      FieldSpec(key: 'pin', secret: true, hint: '4 to 8 digits'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Passport',
    description: 'A passport.',
    fields: <FieldSpec>[
      FieldSpec(key: 'number', required: true, secret: true),
      FieldSpec(key: 'country', required: true, hint: 'ISO 3166-1 alpha-3, such as GBR'),
      FieldSpec(key: 'surname', required: true),
      FieldSpec(key: 'givenNames', required: true),
      FieldSpec(key: 'dateOfBirth', required: true, hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'issued', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'expires', required: true, hint: 'YYYY-MM-DD'),
    ],
  ),
  ItemTypeInfo(
    kind: '#DrivingLicence',
    description: 'A driving licence.',
    fields: <FieldSpec>[
      FieldSpec(key: 'number', required: true, secret: true),
      FieldSpec(key: 'country', required: true, hint: 'such as GB or GBR'),
      FieldSpec(key: 'surname', required: true),
      FieldSpec(key: 'givenNames', required: true),
      FieldSpec(key: 'expires', required: true, hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'categories'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Passkey',
    description: 'A WebAuthn / FIDO2 passkey.',
    fields: <FieldSpec>[
      FieldSpec(key: 'rpId', required: true),
      FieldSpec(key: 'rpName'),
      FieldSpec(key: 'userName', required: true),
      FieldSpec(key: 'userDisplayName'),
      FieldSpec(key: 'userHandle'),
      FieldSpec(key: 'credentialId', required: true),
      FieldSpec(key: 'privateKey', required: true, secret: true),
      FieldSpec(key: 'publicKey'),
      FieldSpec(key: 'signCount'),
    ],
  ),
  ItemTypeInfo(
    kind: '#BankAccount',
    description: 'A bank account.',
    fields: <FieldSpec>[
      FieldSpec(key: 'bankName', required: true),
      FieldSpec(key: 'accountHolder'),
      FieldSpec(key: 'accountType'),
      FieldSpec(key: 'routingNumber'),
      FieldSpec(key: 'accountNumber', required: true, secret: true),
      FieldSpec(key: 'iban', secret: true),
      FieldSpec(key: 'swiftBic'),
      FieldSpec(key: 'sortCode'),
      FieldSpec(key: 'branchPhone'),
      FieldSpec(key: 'pin', secret: true),
    ],
  ),
  ItemTypeInfo(
    kind: '#CryptoWallet',
    description: 'A cryptocurrency wallet.',
    fields: <FieldSpec>[
      FieldSpec(key: 'walletName', required: true),
      FieldSpec(key: 'network'),
      FieldSpec(key: 'address'),
      FieldSpec(key: 'seedPhrase', secret: true, multiline: true),
      FieldSpec(key: 'privateKey', secret: true, multiline: true),
      FieldSpec(key: 'derivationPath'),
      FieldSpec(key: 'pin', secret: true),
    ],
  ),
  ItemTypeInfo(
    kind: '#SoftwareLicense',
    description: 'A software licence key.',
    fields: <FieldSpec>[
      FieldSpec(key: 'product', required: true),
      FieldSpec(key: 'version'),
      FieldSpec(key: 'licenseKey', required: true, secret: true),
      FieldSpec(key: 'registeredTo'),
      FieldSpec(key: 'email'),
      FieldSpec(key: 'company'),
      FieldSpec(key: 'purchaseDate', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'expires', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'publisher'),
      FieldSpec(key: 'website'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Identity',
    description: 'A personal identity and address.',
    fields: <FieldSpec>[
      FieldSpec(key: 'firstName', required: true),
      FieldSpec(key: 'middleName'),
      FieldSpec(key: 'lastName', required: true),
      FieldSpec(key: 'username'),
      FieldSpec(key: 'email'),
      FieldSpec(key: 'phone'),
      FieldSpec(key: 'birthDate', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'company'),
      FieldSpec(key: 'jobTitle'),
      FieldSpec(key: 'street'),
      FieldSpec(key: 'city'),
      FieldSpec(key: 'region'),
      FieldSpec(key: 'postalCode'),
      FieldSpec(key: 'country'),
      FieldSpec(key: 'website'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Server',
    description: 'A remote server and SSH credentials.',
    fields: <FieldSpec>[
      FieldSpec(key: 'host', required: true),
      FieldSpec(key: 'port'),
      FieldSpec(key: 'username', required: true),
      FieldSpec(key: 'password', secret: true),
      FieldSpec(key: 'sshKey', secret: true, multiline: true),
      FieldSpec(key: 'adminUrl'),
      FieldSpec(key: 'hostingProvider'),
    ],
  ),
  ItemTypeInfo(
    kind: '#WirelessRouter',
    description: 'A Wi-Fi network and router admin credentials.',
    fields: <FieldSpec>[
      FieldSpec(key: 'ssid', required: true),
      FieldSpec(key: 'password', required: true, secret: true),
      FieldSpec(key: 'security'),
      FieldSpec(key: 'adminUrl'),
      FieldSpec(key: 'adminUsername'),
      FieldSpec(key: 'adminPassword', secret: true),
      FieldSpec(key: 'macAddress'),
      FieldSpec(key: 'stationName'),
    ],
  ),
  ItemTypeInfo(
    kind: '#MedicalRecord',
    description: 'A medical record.',
    fields: <FieldSpec>[
      FieldSpec(key: 'patientName', required: true),
      FieldSpec(key: 'date', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'provider'),
      FieldSpec(key: 'providerPhone'),
      FieldSpec(key: 'reason'),
      FieldSpec(key: 'medication'),
      FieldSpec(key: 'dosage'),
      FieldSpec(key: 'policyNumber'),
      FieldSpec(key: 'groupNumber'),
      FieldSpec(key: 'bloodType'),
      FieldSpec(key: 'allergies'),
      FieldSpec(key: 'notes', multiline: true),
    ],
  ),
  ItemTypeInfo(
    kind: '#Membership',
    description: 'A club or organisation membership.',
    fields: <FieldSpec>[
      FieldSpec(key: 'organization', required: true),
      FieldSpec(key: 'memberName'),
      FieldSpec(key: 'memberId', required: true),
      FieldSpec(key: 'pin', secret: true),
      FieldSpec(key: 'since', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'expires', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'telephone'),
      FieldSpec(key: 'website'),
    ],
  ),
  ItemTypeInfo(
    kind: '#Document',
    description: 'A document reference.',
    fields: <FieldSpec>[
      FieldSpec(key: 'title', required: true),
      FieldSpec(key: 'description', multiline: true),
      FieldSpec(key: 'category'),
      FieldSpec(key: 'issued', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'expires', hint: 'YYYY-MM-DD'),
      FieldSpec(key: 'issuer'),
      FieldSpec(key: 'reference'),
    ],
  ),
];

/// Finds the template spec for [kind] (with or without leading `#`).
ItemTypeInfo? findTemplateByKind(String kind) {
  final normalized = kind.startsWith('#') ? kind : '#$kind';
  for (final tpl in coreItemTemplates) {
    if (tpl.kind.toLowerCase() == normalized.toLowerCase()) {
      return tpl;
    }
  }
  return null;
}

/// Returns whether [key] inside [kind] should be masked by default.
bool isSecretFieldKey(String kind, String key) {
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
