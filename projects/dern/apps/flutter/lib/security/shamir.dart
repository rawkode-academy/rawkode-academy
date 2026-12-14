import 'dart:convert';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

import '../bridge/models.dart';
import 'csprng.dart';

/// Pure-Dart M-of-N Shamir secret sharing over GF(256) with AES irreducible
/// polynomial `0x11b` and salted SHA-256 integrity commitments, mirroring
/// `crates/dern-core/src/shamir.rs`.
///
/// [combineShares] also accepts shares split by the Rust core, which hashes
/// the commitment and the share digest as length-prefixed transcripts
/// (`dern_core::encoding::Transcript`); the shares of one split must all be
/// in one form.
class ShamirSharing {
  ShamirSharing._();

  static const int minThreshold = 2;
  static const int maxShares = 16;
  static const String sharePrefix = 'dern-share:';

  /// Splits [secret] into [total] shares requiring [threshold] to reconstruct.
  static ShamirSplitResult splitSecret({
    required String secret,
    required int threshold,
    required int total,
    List<String> recipientDids = const <String>[],
  }) {
    if (secret.isEmpty) {
      throw ArgumentError('Secret to split must not be empty.');
    }
    if (threshold < minThreshold || total > maxShares || threshold > total) {
      throw ArgumentError('Invalid Shamir parameters: need 2 <= M <= N <= 16.');
    }

    final secretBytes = Uint8List.fromList(utf8.encode(secret));
    final salt = Csprng.bytes(16);
    final commitment = _commitmentDigest(salt, secretBytes);
    final commitmentHex = _toHex(commitment);

    final dataShares = List<Uint8List>.generate(total, (_) => Uint8List(secretBytes.length));
    final saltShares = List<Uint8List>.generate(total, (_) => Uint8List(salt.length));

    for (var byteIdx = 0; byteIdx < secretBytes.length; byteIdx++) {
      final coeffs = Uint8List(threshold);
      coeffs[0] = secretBytes[byteIdx];
      for (var k = 1; k < threshold; k++) {
        coeffs[k] = Csprng.nextInt(256);
      }
      for (var shareIdx = 0; shareIdx < total; shareIdx++) {
        dataShares[shareIdx][byteIdx] = _evalPoly(coeffs, shareIdx + 1);
      }
      Csprng.zeroize(coeffs);
    }

    for (var byteIdx = 0; byteIdx < salt.length; byteIdx++) {
      final coeffs = Uint8List(threshold);
      coeffs[0] = salt[byteIdx];
      for (var k = 1; k < threshold; k++) {
        coeffs[k] = Csprng.nextInt(256);
      }
      for (var shareIdx = 0; shareIdx < total; shareIdx++) {
        saltShares[shareIdx][byteIdx] = _evalPoly(coeffs, shareIdx + 1);
      }
      Csprng.zeroize(coeffs);
    }

    final shares = <ShamirShareInfo>[];
    for (var i = 0; i < total; i++) {
      final index = i + 1;
      final digest = _shareDigest(
        index: index,
        threshold: threshold,
        total: total,
        commitment: commitment,
        saltShare: saltShares[i],
        data: dataShares[i],
      );
      final payload = <String, dynamic>{
        'index': index,
        'threshold': threshold,
        'total': total,
        'data': _b64Url(dataShares[i]),
        'saltShare': _b64Url(saltShares[i]),
        'commitment': _b64Url(commitment),
        'shareDigest': _b64Url(digest),
      };
      final token = '$sharePrefix${_b64Url(utf8.encode(jsonEncode(payload)))}';
      shares.add(
        ShamirShareInfo(
          index: index,
          threshold: threshold,
          total: total,
          commitmentHex: commitmentHex,
          shareDigestHex: _toHex(digest),
          encodedToken: token,
          recipientDid: i < recipientDids.length && recipientDids[i].trim().isNotEmpty
              ? recipientDids[i].trim()
              : null,
        ),
      );
      Csprng.zeroize(dataShares[i]);
      Csprng.zeroize(saltShares[i]);
    }

    Csprng.zeroize(secretBytes);
    Csprng.zeroize(salt);

    return ShamirSplitResult(
      threshold: threshold,
      total: total,
      commitmentHex: commitmentHex,
      shares: shares,
    );
  }

  /// Decodes, verifies, and combines at least `M` Shamir shares.
  static ShamirCombineResult combineShares(List<String> encodedShares) {
    if (encodedShares.isEmpty) {
      throw const FormatException('Provide at least two Shamir shares.');
    }
    if (encodedShares.length < 2) {
      throw const FormatException('Provide at least two Shamir shares.');
    }

    final parsed = <_DecodedShare>[];
    final seenIndices = <int>{};
    for (final raw in encodedShares) {
      final share = _decodeAndVerify(raw);
      if (!seenIndices.add(share.index)) {
        throw FormatException('Duplicate Shamir share index ${share.index}.');
      }
      parsed.add(share);
    }

    final first = parsed.first;
    for (final s in parsed.skip(1)) {
      if (s.transcriptForm != first.transcriptForm) {
        throw const FormatException('Shamir shares mix the Flutter and the Rust formats.');
      }
      if (s.threshold != first.threshold || s.total != first.total) {
        throw const FormatException('Shamir shares have mismatched threshold or total count.');
      }
      if (s.data.length != first.data.length) {
        throw const FormatException('Shamir shares have mismatched lengths.');
      }
      if (!_ctEq(s.commitment, first.commitment)) {
        throw const FormatException('Shamir shares belong to different secret splits.');
      }
    }

    if (parsed.length < first.threshold) {
      throw FormatException(
        'Insufficient Shamir shares: got ${parsed.length}, need ${first.threshold}.',
      );
    }

    final subset = parsed.take(first.threshold).toList();
    final secretBytes = Uint8List(first.data.length);
    final saltBytes = Uint8List(16);

    for (var i = 0; i < secretBytes.length; i++) {
      secretBytes[i] = _lagrangeAtZero(
        subset.map((s) => s.index).toList(),
        subset.map((s) => s.data[i]).toList(),
      );
    }
    for (var i = 0; i < saltBytes.length; i++) {
      saltBytes[i] = _lagrangeAtZero(
        subset.map((s) => s.index).toList(),
        subset.map((s) => s.saltShare[i]).toList(),
      );
    }

    final expectedCommitment = first.transcriptForm
        ? _transcriptCommitmentDigest(saltBytes, secretBytes)
        : _commitmentDigest(saltBytes, secretBytes);
    final verified = _ctEq(expectedCommitment, first.commitment);
    if (!verified) {
      Csprng.zeroize(secretBytes);
      Csprng.zeroize(saltBytes);
      throw const FormatException('Shamir secret commitment mismatch.');
    }

    final secret = utf8.decode(secretBytes);
    Csprng.zeroize(secretBytes);
    Csprng.zeroize(saltBytes);
    return ShamirCombineResult(
      recoveredSecret: secret,
      commitmentVerified: verified,
      sharesUsed: subset.length,
    );
  }

  static _DecodedShare _decodeAndVerify(String raw) {
    final trimmed = raw.trim();
    if (!trimmed.startsWith(sharePrefix)) {
      throw const FormatException('Share must start with $sharePrefix');
    }
    final body = trimmed.substring(sharePrefix.length);
    final jsonMap = jsonDecode(utf8.decode(_unb64Url(body))) as Map<String, dynamic>;
    final index = (jsonMap['index'] as num).toInt();
    final threshold = (jsonMap['threshold'] as num).toInt();
    final total = (jsonMap['total'] as num).toInt();
    final data = _unb64Url(jsonMap['data'] as String);
    final saltShare = _unb64Url(jsonMap['saltShare'] as String);
    final commitment = _unb64Url(jsonMap['commitment'] as String);
    final digest = _unb64Url(jsonMap['shareDigest'] as String);

    if (threshold < minThreshold || total > maxShares || threshold > total || index <= 0 || index > total) {
      throw const FormatException('Invalid Shamir share parameters.');
    }
    if (saltShare.length != 16 || commitment.length != 32 || digest.length != 32 || data.isEmpty) {
      throw const FormatException('Invalid Shamir share lengths.');
    }
    final expected = _shareDigest(
      index: index,
      threshold: threshold,
      total: total,
      commitment: commitment,
      saltShare: saltShare,
      data: data,
    );
    final transcriptForm = !_ctEq(expected, digest);
    if (transcriptForm) {
      final rustExpected = _transcriptShareDigest(
        index: index,
        threshold: threshold,
        total: total,
        commitment: commitment,
        saltShare: saltShare,
        data: data,
      );
      if (!_ctEq(rustExpected, digest)) {
        throw const FormatException('Shamir share integrity digest mismatch.');
      }
    }
    return _DecodedShare(
      index: index,
      threshold: threshold,
      total: total,
      data: data,
      saltShare: saltShare,
      commitment: commitment,
      transcriptForm: transcriptForm,
    );
  }

  static int _evalPoly(Uint8List coeffs, int x) {
    var y = 0;
    for (var i = coeffs.length - 1; i >= 0; i--) {
      y = _gfMul(y, x) ^ coeffs[i];
    }
    return y;
  }

  static int _lagrangeAtZero(List<int> xs, List<int> ys) {
    var result = 0;
    for (var i = 0; i < xs.length; i++) {
      var num = 1;
      var den = 1;
      for (var j = 0; j < xs.length; j++) {
        if (i == j) continue;
        num = _gfMul(num, xs[j]); // 0 ^ xs[j] == xs[j]
        den = _gfMul(den, xs[i] ^ xs[j]);
      }
      final li = _gfMul(num, _gfInv(den));
      result ^= _gfMul(ys[i], li);
    }
    return result;
  }

  static int _gfMul(int a, int b) {
    var x = a & 0xff;
    var y = b & 0xff;
    var res = 0;
    while (y > 0) {
      if ((y & 1) != 0) res ^= x;
      x <<= 1;
      if ((x & 0x100) != 0) x ^= 0x11b;
      y >>= 1;
    }
    return res & 0xff;
  }

  static int _gfInv(int a) {
    if (a == 0) throw StateError('Division by zero in GF(256).');
    // a^254 in GF(256)
    var res = 1;
    var base = a & 0xff;
    var exp = 254;
    while (exp > 0) {
      if ((exp & 1) != 0) res = _gfMul(res, base);
      base = _gfMul(base, base);
      exp >>= 1;
    }
    return res;
  }

  static Uint8List _commitmentDigest(Uint8List salt, Uint8List secret) {
    final b = BytesBuilder(copy: false)
      ..add(utf8.encode('dern/v2/shamir-commit:'))
      ..add(salt)
      ..addByte((secret.length >> 8) & 0xff)
      ..addByte(secret.length & 0xff)
      ..add(secret);
    return Uint8List.fromList(sha256.convert(b.toBytes()).bytes);
  }

  static Uint8List _shareDigest({
    required int index,
    required int threshold,
    required int total,
    required Uint8List commitment,
    required Uint8List saltShare,
    required Uint8List data,
  }) {
    final b = BytesBuilder(copy: false)
      ..add(utf8.encode('dern/v2/shamir-share:'))
      ..addByte(index)
      ..addByte(threshold)
      ..addByte(total)
      ..add(commitment)
      ..add(saltShare)
      ..add(data);
    return Uint8List.fromList(sha256.convert(b.toBytes()).bytes);
  }

  /// `Transcript::new(domain)` followed by `fields`, as in
  /// `crates/dern-core/src/encoding.rs`: every label and value is prefixed
  /// with its length as four big-endian bytes.
  static Uint8List _transcriptDigest(String domain, List<(String, List<int>)> fields) {
    final b = BytesBuilder(copy: false);
    void append(List<int> part) {
      b
        ..add(_u32Be(part.length))
        ..add(part);
    }

    for (final (label, value) in <(String, List<int>)>[
      ('domain', utf8.encode(domain)),
      ...fields,
    ]) {
      append(utf8.encode(label));
      append(value);
    }
    final bytes = b.toBytes();
    final digest = Uint8List.fromList(sha256.convert(bytes).bytes);
    Csprng.zeroize(bytes);
    return digest;
  }

  static Uint8List _transcriptCommitmentDigest(Uint8List salt, Uint8List secret) =>
      _transcriptDigest('dern/v2/shamir-commit', <(String, List<int>)>[
        ('salt', salt),
        ('secretLen', _u64Be(secret.length)),
        ('secret', secret),
      ]);

  static Uint8List _transcriptShareDigest({
    required int index,
    required int threshold,
    required int total,
    required Uint8List commitment,
    required Uint8List saltShare,
    required Uint8List data,
  }) =>
      _transcriptDigest('dern/v2/shamir-share', <(String, List<int>)>[
        ('index', _u64Be(index)),
        ('threshold', _u64Be(threshold)),
        ('total', _u64Be(total)),
        ('commitment', commitment),
        ('saltShare', saltShare),
        ('data', data),
      ]);

  static List<int> _u32Be(int v) => <int>[
        (v >> 24) & 0xff,
        (v >> 16) & 0xff,
        (v >> 8) & 0xff,
        v & 0xff,
      ];

  static List<int> _u64Be(int v) => <int>[0, 0, 0, 0, ..._u32Be(v)];

  static bool _ctEq(Uint8List a, Uint8List b) {
    if (a.length != b.length) return false;
    var diff = 0;
    for (var i = 0; i < a.length; i++) {
      diff |= a[i] ^ b[i];
    }
    return diff == 0;
  }

  static String _b64Url(List<int> bytes) => base64UrlEncode(bytes).replaceAll('=', '');

  static Uint8List _unb64Url(String raw) {
    final rem = raw.length % 4;
    final padded = rem == 0 ? raw : raw + ('=' * (4 - rem));
    return Uint8List.fromList(base64Url.decode(padded));
  }

  static String _toHex(Uint8List bytes) =>
      bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
}

class _DecodedShare {
  const _DecodedShare({
    required this.index,
    required this.threshold,
    required this.total,
    required this.data,
    required this.saltShare,
    required this.commitment,
    required this.transcriptForm,
  });

  final int index;
  final int threshold;
  final int total;
  final Uint8List data;
  final Uint8List saltShare;
  final Uint8List commitment;

  /// Whether the share was split by the Rust core (transcript digests)
  /// rather than by [ShamirSharing.splitSecret].
  final bool transcriptForm;
}
