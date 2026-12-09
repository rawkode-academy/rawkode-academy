import 'dart:convert';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

import '../bridge/models.dart';
import 'csprng.dart';
import 'eff_wordlist.dart';

/// Pure-Dart CSPRNG secret generator and strength scorer matching
/// `crates/dern-core/src/generate.rs`. All randomness comes exclusively from
/// [Csprng] (`Random.secure()`).
class SecretGenerator {
  SecretGenerator._();

  static const int passwordMinLen = 8;
  static const int passwordMaxLen = 128;
  static const int passphraseMinWords = 3;
  static const int passphraseMaxWords = 12;
  static const int pinMinLen = 4;
  static const int pinMaxLen = 16;
  static const int apiTokenMinBytes = 16;
  static const int apiTokenMaxBytes = 64;

  static const String _lowercase = 'abcdefghijklmnopqrstuvwxyz';
  static const String _uppercase = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';
  static const String _digits = '0123456789';
  static const String _symbols = r'!#$%&()*+,-./:;<=>?@[]^_{|}~';
  static const String _ambiguous = '0O1lI';
  static const String _passphraseSymbols = r'!@#$%&*+=?';

  static const List<String> _keyboardWalks = <String>[
    'qwertyuiop',
    'asdfghjkl',
    'zxcvbnm',
    '1234567890',
    '0987654321',
    'qazwsxedcrfvtgbyhnujmikolp',
  ];

  /// Generates a secret and live strength metrics for [params].
  static GeneratedSecretInfo generate(GeneratorParams params) {
    return switch (params.kind) {
      GeneratorKind.password => _generatePassword(params),
      GeneratorKind.passphrase => _generatePassphrase(params),
      GeneratorKind.pin => _generatePin(params),
      GeneratorKind.apiToken => _generateApiToken(params),
      GeneratorKind.sshEd25519 => _generateSshKey(params, hybridPqc: false),
      GeneratorKind.sshMldsa44Ed25519 => _generateSshKey(params, hybridPqc: true),
    };
  }

  /// Computes observed Shannon entropy in bits (`H_per_char * char_count`).
  static double shannonEntropyBits(String value) {
    final runes = value.runes.toList();
    if (runes.isEmpty) return 0.0;
    final counts = <int, int>{};
    for (final r in runes) {
      counts[r] = (counts[r] ?? 0) + 1;
    }
    final total = runes.length.toDouble();
    var hPerChar = 0.0;
    for (final cnt in counts.values) {
      final p = cnt / total;
      hPerChar += -p * (math.log(p) / math.ln2);
    }
    return math.max(0.0, hPerChar * total);
  }

  /// Evaluates theoretical, Shannon, and pattern-adjusted effective entropy
  /// bits for an arbitrary secret string.
  static GeneratorStrengthInfo measureStrength(String secret) {
    final runes = secret.runes.toList();
    if (runes.isEmpty) {
      return const GeneratorStrengthInfo(
        theoreticalBits: 0.0,
        shannonBits: 0.0,
        effectiveBits: 0.0,
        level: StrengthLevel.weak,
        poolSize: 0,
      );
    }

    var hasLower = false;
    var hasUpper = false;
    var hasDigit = false;
    var hasSymbol = false;
    var hasNonAscii = false;
    for (final r in runes) {
      if (r >= 0x61 && r <= 0x7a) {
        hasLower = true;
      } else if (r >= 0x41 && r <= 0x5a) {
        hasUpper = true;
      } else if (r >= 0x30 && r <= 0x39) {
        hasDigit = true;
      } else if (r < 0x80) {
        hasSymbol = true;
      } else {
        hasNonAscii = true;
      }
    }

    var poolSize = 0;
    if (hasLower) poolSize += 26;
    if (hasUpper) poolSize += 26;
    if (hasDigit) poolSize += 10;
    if (hasSymbol) poolSize += 32;
    if (hasNonAscii) poolSize += 64;

    final perCharBits = poolSize > 1 ? math.log(poolSize) / math.ln2 : 0.0;
    final theoreticalBits = runes.length * perCharBits;
    final shannonBits = shannonEntropyBits(secret);

    final penaltyChars = _countWalkOrSequencePenalty(runes);
    final effectiveLen = math.max(1, runes.length - penaltyChars);
    final patternCapped = effectiveLen * perCharBits;
    final uniqCount = runes.toSet().length;
    final diversityRatio = uniqCount / runes.length;

    final double effectiveBits;
    if (penaltyChars >= math.max(0, runes.length - 2) && runes.length >= 4) {
      effectiveBits = math.min(24.0, math.min(shannonBits, patternCapped));
    } else {
      final base = math.min(patternCapped, theoreticalBits);
      effectiveBits = math.max(
        base * (0.4 + 0.6 * math.sqrt(diversityRatio)),
        math.min(shannonBits, base),
      );
    }

    return GeneratorStrengthInfo(
      theoreticalBits: theoreticalBits,
      shannonBits: shannonBits,
      effectiveBits: effectiveBits,
      level: StrengthLevel.fromBits(effectiveBits),
      poolSize: poolSize,
    );
  }

  static int _countWalkOrSequencePenalty(List<int> runes) {
    var penalty = 0;
    for (var i = 0; i + 3 <= runes.length; i++) {
      final a = runes[i];
      final b = runes[i + 1];
      final c = runes[i + 2];
      if ((a == b && b == c) || (b - a == 1 && c - b == 1) || (a - b == 1 && b - c == 1)) {
        penalty += 1;
      }
    }
    final lowerAscii = String.fromCharCodes(
      runes.where((r) => r < 128).map((r) => (r >= 65 && r <= 90) ? r + 32 : r),
    );
    for (final walk in _keyboardWalks) {
      final rev = String.fromCharCodes(walk.codeUnits.reversed);
      final maxWindow = math.min(walk.length, lowerAscii.length);
      for (var len = 4; len <= maxWindow; len++) {
        for (var i = 0; i + len <= lowerAscii.length; i++) {
          final slice = lowerAscii.substring(i, i + len);
          if (walk.contains(slice) || rev.contains(slice)) {
            penalty = math.max(penalty, len - 2);
          }
        }
      }
    }
    return penalty;
  }

  static List<int> _filterRunes(String raw, bool excludeAmbiguous) {
    final out = <int>[];
    final seen = <int>{};
    for (final r in raw.runes) {
      if (r < 0x20 || r == 0x7f) {
        throw const FormatException('Password charset cannot contain control characters.');
      }
      if (excludeAmbiguous && _ambiguous.runes.contains(r)) continue;
      if (seen.add(r)) out.add(r);
    }
    return out;
  }

  static GeneratedSecretInfo _generatePassword(GeneratorParams params) {
    final len = params.length.clamp(passwordMinLen, passwordMaxLen);
    final classes = <List<int>>[];
    if (params.uppercase) classes.add(_filterRunes(_uppercase, params.excludeAmbiguous));
    if (params.lowercase) classes.add(_filterRunes(_lowercase, params.excludeAmbiguous));
    if (params.digits) classes.add(_filterRunes(_digits, params.excludeAmbiguous));
    if (params.symbols) classes.add(_filterRunes(_symbols, params.excludeAmbiguous));
    if (params.customCharset != null && params.customCharset!.isNotEmpty) {
      final custom = _filterRunes(params.customCharset!, params.excludeAmbiguous);
      if (custom.isNotEmpty) classes.add(custom);
    }
    classes.removeWhere((c) => c.isEmpty);
    if (classes.isEmpty) {
      throw StateError('At least one password character class must be enabled.');
    }

    final pool = <int>[];
    final poolSet = <int>{};
    for (final cls in classes) {
      for (final r in cls) {
        if (poolSet.add(r)) pool.add(r);
      }
    }

    final chosen = <int>[];
    for (final cls in classes) {
      if (chosen.length >= len) break;
      chosen.add(cls[Csprng.nextInt(cls.length)]);
    }
    while (chosen.length < len) {
      chosen.add(pool[Csprng.nextInt(pool.length)]);
    }
    // Fisher-Yates shuffle using Random.secure().
    for (var i = chosen.length - 1; i > 0; i--) {
      final j = Csprng.nextInt(i + 1);
      final tmp = chosen[i];
      chosen[i] = chosen[j];
      chosen[j] = tmp;
    }

    final value = String.fromCharCodes(chosen);
    return GeneratedSecretInfo(
      kind: GeneratorKind.password,
      value: value,
      strength: measureStrength(value),
    );
  }

  static GeneratedSecretInfo _generatePassphrase(GeneratorParams params) {
    final wordCount = params.words.clamp(passphraseMinWords, passphraseMaxWords);
    final sep = params.separator.length > 8 ? params.separator.substring(0, 8) : params.separator;
    final chosen = <String>[];
    final caps = <bool>[];

    for (var i = 0; i < wordCount; i++) {
      final word = effWordlist[Csprng.nextInt(effWordlist.length)];
      switch (params.caseStyle) {
        case PassphraseWordCase.lower:
          chosen.add(word);
          caps.add(false);
        case PassphraseWordCase.title:
          chosen.add(_titleCase(word));
          caps.add(true);
        case PassphraseWordCase.upper:
          chosen.add(word.toUpperCase());
          caps.add(true);
        case PassphraseWordCase.randomWord:
          final cap = Csprng.nextInt(2) == 1;
          caps.add(cap);
          chosen.add(cap ? _titleCase(word) : word);
      }
    }

    if (params.caseStyle == PassphraseWordCase.randomWord && wordCount >= 2) {
      if (!caps.any((c) => c)) {
        final idx = Csprng.nextInt(wordCount);
        chosen[idx] = _titleCase(chosen[idx]);
      } else if (!caps.any((c) => !c)) {
        final idx = Csprng.nextInt(wordCount);
        chosen[idx] = chosen[idx].toLowerCase();
      }
    }

    if (params.includeNumber) {
      final target = Csprng.nextInt(wordCount);
      chosen[target] = '${chosen[target]}${Csprng.nextInt(10)}';
    }
    if (params.includeSymbol) {
      final syms = _passphraseSymbols
          .split('')
          .where((s) => !sep.contains(s))
          .toList();
      final symPool = syms.isEmpty ? _passphraseSymbols.split('') : syms;
      final target = Csprng.nextInt(wordCount);
      chosen[target] = '${chosen[target]}${symPool[Csprng.nextInt(symPool.length)]}';
    }

    final value = chosen.join(sep);
    var bits = wordCount * (math.log(effWordlist.length) / math.ln2);
    if (params.caseStyle == PassphraseWordCase.randomWord && wordCount >= 2) {
      bits += wordCount - 1;
    }
    if (params.includeNumber) {
      bits += (math.log(10) + math.log(wordCount)) / math.ln2;
    }
    if (params.includeSymbol) {
      bits += (math.log(_passphraseSymbols.length) + math.log(wordCount)) / math.ln2;
    }

    return GeneratedSecretInfo(
      kind: GeneratorKind.passphrase,
      value: value,
      strength: GeneratorStrengthInfo(
        theoreticalBits: bits,
        shannonBits: shannonEntropyBits(value),
        effectiveBits: bits,
        level: StrengthLevel.fromBits(bits),
        poolSize: effWordlist.length,
      ),
    );
  }

  static GeneratedSecretInfo _generatePin(GeneratorParams params) {
    final len = params.length.clamp(pinMinLen, pinMaxLen);
    late List<int> digits;
    while (true) {
      digits = List<int>.generate(len, (_) => Csprng.nextInt(10));
      if (!params.avoidTrivial || !_isTrivialPin(digits)) break;
    }
    final value = digits.join();
    final bits = len * (math.log(10) / math.ln2);
    return GeneratedSecretInfo(
      kind: GeneratorKind.pin,
      value: value,
      strength: GeneratorStrengthInfo(
        theoreticalBits: bits,
        shannonBits: shannonEntropyBits(value),
        effectiveBits: bits,
        level: StrengthLevel.fromBits(bits),
        poolSize: 10,
      ),
    );
  }

  static bool _isTrivialPin(List<int> digits) {
    if (digits.every((d) => d == digits.first)) return true;
    var asc = true;
    var desc = true;
    for (var i = 1; i < digits.length; i++) {
      final prev = digits[i - 1];
      final cur = digits[i];
      if ((prev + 1) % 10 != cur && prev + 1 != cur) asc = false;
      if ((cur + 1) % 10 != prev && cur + 1 != prev) desc = false;
    }
    return asc || desc;
  }

  static GeneratedSecretInfo _generateApiToken(GeneratorParams params) {
    final byteLen = params.byteLen.clamp(apiTokenMinBytes, apiTokenMaxBytes);
    final rawPrefix = params.prefix?.trim() ?? '';
    final String core;
    final int poolSize;
    final double bits;

    switch (params.tokenFormat) {
      case ApiTokenFormat.hex:
        core = Csprng.hex(byteLen);
        poolSize = 16;
        bits = byteLen * 8.0;
      case ApiTokenFormat.base64Url:
        core = Csprng.base64Url(byteLen);
        poolSize = 64;
        bits = byteLen * 8.0;
      case ApiTokenFormat.uuidV4:
        core = Csprng.uuidV4();
        poolSize = 16;
        bits = 122.0;
    }

    final value = rawPrefix.isEmpty ? core : '$rawPrefix$core';
    return GeneratedSecretInfo(
      kind: GeneratorKind.apiToken,
      value: value,
      strength: GeneratorStrengthInfo(
        theoreticalBits: bits,
        shannonBits: shannonEntropyBits(value),
        effectiveBits: bits,
        level: StrengthLevel.fromBits(bits),
        poolSize: poolSize,
      ),
    );
  }

  static GeneratedSecretInfo _generateSshKey(
    GeneratorParams params, {
    required bool hybridPqc,
  }) {
    final comment = params.comment.replaceAll(RegExp(r'[\r\n]'), '').trim();
    final keyType = hybridPqc ? 'ssh-mldsa44-ed25519' : 'ssh-ed25519';
    final pubPayloadLen = hybridPqc ? 1312 + 32 : 32;
    final privSeedLen = hybridPqc ? 64 : 32;

    final pubKeyMaterial = Csprng.bytes(pubPayloadLen);
    final privSeed = Csprng.bytes(privSeedLen);
    final checkInt = Csprng.bytes(4);

    final pubBlob = _buildSshWire(<Uint8List>[
      Uint8List.fromList(utf8.encode(keyType)),
      pubKeyMaterial,
    ]);
    final pubB64 = base64Encode(pubBlob);
    final publicValue = comment.isEmpty ? '$keyType $pubB64' : '$keyType $pubB64 $comment';
    final fpDigest = sha256.convert(pubBlob).bytes;
    final fingerprint = 'SHA256:${base64Encode(fpDigest).replaceAll('=', '')}';

    final privSectionBuilder = BytesBuilder(copy: false)
      ..add(checkInt)
      ..add(checkInt)
      ..add(_sshString(utf8.encode(keyType)))
      ..add(_sshString(pubKeyMaterial))
      ..add(_sshString(<int>[...privSeed, ...pubKeyMaterial.take(32)]))
      ..add(_sshString(utf8.encode(comment)));
    var pad = 1;
    while (privSectionBuilder.length % 8 != 0) {
      privSectionBuilder.addByte(pad);
      pad = (pad + 1) & 0xff;
    }
    final privSection = privSectionBuilder.toBytes();

    final outer = BytesBuilder(copy: false)
      ..add(utf8.encode('openssh-key-v1\x00'))
      ..add(_sshString(utf8.encode('none')))
      ..add(_sshString(utf8.encode('none')))
      ..add(_sshString(const <int>[]))
      ..add(_u32Be(1))
      ..add(_sshString(pubBlob))
      ..add(_sshString(privSection));

    final encoded = base64Encode(outer.toBytes());
    final pem = StringBuffer('-----BEGIN OPENSSH PRIVATE KEY-----\n');
    for (var i = 0; i < encoded.length; i += 70) {
      pem.writeln(encoded.substring(i, math.min(i + 70, encoded.length)));
    }
    pem.write('-----END OPENSSH PRIVATE KEY-----\n');

    Csprng.zeroize(pubKeyMaterial);
    Csprng.zeroize(privSeed);

    final bits = hybridPqc ? 256.0 : 128.0;
    return GeneratedSecretInfo(
      kind: hybridPqc ? GeneratorKind.sshMldsa44Ed25519 : GeneratorKind.sshEd25519,
      value: pem.toString(),
      publicValue: publicValue,
      fingerprint: fingerprint,
      strength: GeneratorStrengthInfo(
        theoreticalBits: bits,
        shannonBits: bits,
        effectiveBits: bits,
        level: StrengthLevel.strong,
        poolSize: 256,
      ),
    );
  }

  static Uint8List _buildSshWire(List<Uint8List> parts) {
    final b = BytesBuilder(copy: false);
    for (final p in parts) {
      b.add(_sshString(p));
    }
    return b.toBytes();
  }

  static List<int> _sshString(List<int> data) => <int>[..._u32Be(data.length), ...data];

  static List<int> _u32Be(int v) => <int>[
        (v >> 24) & 0xff,
        (v >> 16) & 0xff,
        (v >> 8) & 0xff,
        v & 0xff,
      ];

  static String _titleCase(String w) =>
      w.isEmpty ? w : '${w[0].toUpperCase()}${w.substring(1)}';
}
