import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import '../bridge/method_channel_bridge.dart';
import '../bridge/models.dart';
import '../design_system/theme/theme_storage.dart';

/// Persisted non-secret preferences for the built-in secret and SSH key
/// generator, shared between the standalone Generator tab and inline field
/// generators in the item editor.
@immutable
class GeneratorSettings {
  const GeneratorSettings({
    this.defaultKind = GeneratorKind.password,
    this.passwordLength = 20,
    this.uppercase = true,
    this.lowercase = true,
    this.digits = true,
    this.symbols = true,
    this.excludeAmbiguous = true,
    this.customCharset = '',
    this.passphraseWords = 6,
    this.passphraseSeparator = '-',
    this.passphraseCase = PassphraseWordCase.lower,
    this.passphraseNumber = false,
    this.passphraseSymbol = false,
    this.pinLength = 6,
    this.pinAvoidTrivial = true,
    this.tokenFormat = ApiTokenFormat.base64Url,
    this.tokenByteLen = 32,
    this.tokenPrefix = '',
    this.sshAlgorithm = GeneratorKind.sshEd25519,
    this.sshComment = '',
  });

  final GeneratorKind defaultKind;
  final int passwordLength;
  final bool uppercase;
  final bool lowercase;
  final bool digits;
  final bool symbols;
  final bool excludeAmbiguous;
  final String customCharset;
  final int passphraseWords;
  final String passphraseSeparator;
  final PassphraseWordCase passphraseCase;
  final bool passphraseNumber;
  final bool passphraseSymbol;
  final int pinLength;
  final bool pinAvoidTrivial;
  final ApiTokenFormat tokenFormat;
  final int tokenByteLen;
  final String tokenPrefix;
  final GeneratorKind sshAlgorithm;
  final String sshComment;

  GeneratorParams get defaultParams => paramsFor(defaultKind);

  /// Default parameters for generating a password/secret inline inside an item.
  GeneratorParams get defaultPasswordOrPassphraseParams =>
      defaultKind == GeneratorKind.passphrase
          ? paramsFor(GeneratorKind.passphrase)
          : paramsFor(GeneratorKind.password);

  GeneratorParams paramsFor(GeneratorKind kind) => switch (kind) {
        GeneratorKind.password => GeneratorParams.password(
            length: passwordLength.clamp(8, 128),
            uppercase: uppercase,
            lowercase: lowercase,
            digits: digits,
            symbols: symbols,
            excludeAmbiguous: excludeAmbiguous,
            customCharset: customCharset.trim().isEmpty ? null : customCharset.trim(),
          ),
        GeneratorKind.passphrase => GeneratorParams.passphrase(
            words: passphraseWords.clamp(3, 12),
            separator: passphraseSeparator,
            caseStyle: passphraseCase,
            includeNumber: passphraseNumber,
            includeSymbol: passphraseSymbol,
          ),
        GeneratorKind.pin => GeneratorParams.pin(
            length: pinLength.clamp(4, 16),
            avoidTrivial: pinAvoidTrivial,
          ),
        GeneratorKind.apiToken => GeneratorParams.apiToken(
            tokenFormat: tokenFormat,
            byteLen: tokenByteLen.clamp(16, 64),
            prefix: tokenPrefix.trim().isEmpty ? null : tokenPrefix.trim(),
          ),
        GeneratorKind.sshEd25519 => GeneratorParams.sshEd25519(
            comment: sshComment.trim(),
          ),
        GeneratorKind.sshMldsa44Ed25519 => GeneratorParams.sshMldsa44Ed25519(
            comment: sshComment.trim(),
          ),
      };

  GeneratorSettings copyWith({
    GeneratorKind? defaultKind,
    int? passwordLength,
    bool? uppercase,
    bool? lowercase,
    bool? digits,
    bool? symbols,
    bool? excludeAmbiguous,
    String? customCharset,
    int? passphraseWords,
    String? passphraseSeparator,
    PassphraseWordCase? passphraseCase,
    bool? passphraseNumber,
    bool? passphraseSymbol,
    int? pinLength,
    bool? pinAvoidTrivial,
    ApiTokenFormat? tokenFormat,
    int? tokenByteLen,
    String? tokenPrefix,
    GeneratorKind? sshAlgorithm,
    String? sshComment,
  }) =>
      GeneratorSettings(
        defaultKind: defaultKind ?? this.defaultKind,
        passwordLength: passwordLength ?? this.passwordLength,
        uppercase: uppercase ?? this.uppercase,
        lowercase: lowercase ?? this.lowercase,
        digits: digits ?? this.digits,
        symbols: symbols ?? this.symbols,
        excludeAmbiguous: excludeAmbiguous ?? this.excludeAmbiguous,
        customCharset: customCharset ?? this.customCharset,
        passphraseWords: passphraseWords ?? this.passphraseWords,
        passphraseSeparator: passphraseSeparator ?? this.passphraseSeparator,
        passphraseCase: passphraseCase ?? this.passphraseCase,
        passphraseNumber: passphraseNumber ?? this.passphraseNumber,
        passphraseSymbol: passphraseSymbol ?? this.passphraseSymbol,
        pinLength: pinLength ?? this.pinLength,
        pinAvoidTrivial: pinAvoidTrivial ?? this.pinAvoidTrivial,
        tokenFormat: tokenFormat ?? this.tokenFormat,
        tokenByteLen: tokenByteLen ?? this.tokenByteLen,
        tokenPrefix: tokenPrefix ?? this.tokenPrefix,
        sshAlgorithm: sshAlgorithm ?? this.sshAlgorithm,
        sshComment: sshComment ?? this.sshComment,
      );

  Map<String, dynamic> toJson() => <String, dynamic>{
        'defaultKind': defaultKind.wireName,
        'passwordLength': passwordLength,
        'uppercase': uppercase,
        'lowercase': lowercase,
        'digits': digits,
        'symbols': symbols,
        'excludeAmbiguous': excludeAmbiguous,
        'customCharset': customCharset,
        'passphraseWords': passphraseWords,
        'passphraseSeparator': passphraseSeparator,
        'passphraseCase': passphraseCase.wireName,
        'passphraseNumber': passphraseNumber,
        'passphraseSymbol': passphraseSymbol,
        'pinLength': pinLength,
        'pinAvoidTrivial': pinAvoidTrivial,
        'tokenFormat': tokenFormat.wireName,
        'tokenByteLen': tokenByteLen,
        'tokenPrefix': tokenPrefix,
        'sshAlgorithm': sshAlgorithm.wireName,
        'sshComment': sshComment,
      };

  String toJsonString() => jsonEncode(toJson());

  static GeneratorSettings? tryFromJsonString(String? raw) {
    if (raw == null || raw.trim().isEmpty) return null;
    try {
      final decoded = jsonDecode(raw);
      if (decoded is! Map) return null;
      return GeneratorSettings.fromJson(Map<String, dynamic>.from(decoded));
    } catch (_) {
      return null;
    }
  }

  factory GeneratorSettings.fromJson(Map<String, dynamic> json) {
    GeneratorKind parseKind(String? raw, GeneratorKind fallback) {
      for (final k in GeneratorKind.values) {
        if (k.wireName == raw) return k;
      }
      return fallback;
    }

    PassphraseWordCase parseCase(String? raw) {
      for (final c in PassphraseWordCase.values) {
        if (c.wireName == raw) return c;
      }
      return PassphraseWordCase.lower;
    }

    ApiTokenFormat parseTokenFormat(String? raw) {
      for (final f in ApiTokenFormat.values) {
        if (f.wireName == raw) return f;
      }
      return ApiTokenFormat.base64Url;
    }

    final parsedSsh = parseKind(
      json['sshAlgorithm'] as String?,
      GeneratorKind.sshEd25519,
    );
    final sshAlgo = (parsedSsh == GeneratorKind.sshEd25519 ||
            parsedSsh == GeneratorKind.sshMldsa44Ed25519)
        ? parsedSsh
        : GeneratorKind.sshEd25519;

    final upper = json['uppercase'] as bool? ?? true;
    final lower = json['lowercase'] as bool? ?? true;
    final dig = json['digits'] as bool? ?? true;
    final sym = json['symbols'] as bool? ?? true;
    final custom = (json['customCharset'] as String? ?? '');
    final anyCharClass = upper || lower || dig || sym || custom.trim().isNotEmpty;

    return GeneratorSettings(
      defaultKind: parseKind(json['defaultKind'] as String?, GeneratorKind.password),
      passwordLength:
          ((json['passwordLength'] as num?)?.toInt() ?? 20).clamp(8, 128),
      uppercase: upper,
      lowercase: anyCharClass ? lower : true,
      digits: dig,
      symbols: sym,
      excludeAmbiguous: json['excludeAmbiguous'] as bool? ?? true,
      customCharset: custom,
      passphraseWords:
          ((json['passphraseWords'] as num?)?.toInt() ?? 6).clamp(3, 12),
      passphraseSeparator: json['passphraseSeparator'] as String? ?? '-',
      passphraseCase: parseCase(json['passphraseCase'] as String?),
      passphraseNumber: json['passphraseNumber'] as bool? ?? false,
      passphraseSymbol: json['passphraseSymbol'] as bool? ?? false,
      pinLength: ((json['pinLength'] as num?)?.toInt() ?? 6).clamp(4, 16),
      pinAvoidTrivial: json['pinAvoidTrivial'] as bool? ?? true,
      tokenFormat: parseTokenFormat(json['tokenFormat'] as String?),
      tokenByteLen:
          ((json['tokenByteLen'] as num?)?.toInt() ?? 32).clamp(16, 64),
      tokenPrefix: json['tokenPrefix'] as String? ?? '',
      sshAlgorithm: sshAlgo,
      sshComment: json['sshComment'] as String? ?? '',
    );
  }
}

/// Manages persistence and change notifications for default [GeneratorSettings].
class GeneratorSettingsController extends ChangeNotifier {
  GeneratorSettingsController({
    MethodChannelBridge? nativeBridge,
    GeneratorSettings initialSettings = const GeneratorSettings(),
    this.loadPrefOverride,
    this.savePrefOverride,
  })  : _nativeBridge = nativeBridge ??
            ((kIsWeb || _isWidgetTestBinding())
                ? null
                : MethodChannelBridge()),
        _settings = initialSettings;

  static const String webPrefKey = 'dern.generator.defaultPrefsJson';

  static bool _isWidgetTestBinding() {
    try {
      return WidgetsBinding.instance.runtimeType.toString().contains('Test');
    } catch (_) {
      return false;
    }
  }

  final MethodChannelBridge? _nativeBridge;
  final Future<String?> Function()? loadPrefOverride;
  final Future<void> Function(String?)? savePrefOverride;

  GeneratorSettings _settings;
  bool _initialised = false;

  GeneratorSettings get settings => _settings;
  bool get initialised => _initialised;

  Future<void> initialise() async {
    if (_initialised) return;
    String? raw;
    try {
      if (loadPrefOverride != null) {
        raw = await loadPrefOverride!();
      } else if (kIsWeb) {
        raw = loadWebUiPref(webPrefKey);
      } else {
        raw = await _nativeBridge?.loadGeneratorPrefs();
      }
    } catch (_) {
      raw = null;
    }
    final parsed = GeneratorSettings.tryFromJsonString(raw);
    if (parsed != null) {
      _settings = parsed;
    }
    _initialised = true;
    notifyListeners();
  }

  Future<void> saveDefaults(GeneratorSettings next) async {
    _settings = next;
    _initialised = true;
    notifyListeners();
    final encoded = next.toJsonString();
    try {
      if (savePrefOverride != null) {
        await savePrefOverride!(encoded);
      } else if (kIsWeb) {
        saveWebUiPref(webPrefKey, encoded);
      } else {
        await _nativeBridge?.saveGeneratorPrefs(encoded);
      }
    } catch (_) {
      // Non-fatal in headless test environments.
    }
  }

  Future<void> resetDefaults() async {
    _settings = const GeneratorSettings();
    _initialised = true;
    notifyListeners();
    try {
      if (savePrefOverride != null) {
        await savePrefOverride!(null);
      } else if (kIsWeb) {
        saveWebUiPref(webPrefKey, null);
      } else {
        await _nativeBridge?.saveGeneratorPrefs(null);
      }
    } catch (_) {
      // Non-fatal in headless test environments.
    }
  }
}
