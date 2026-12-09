import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

/// Cryptographically secure randomness helpers backed exclusively by
/// [Random.secure]. Never uses unseeded [Random].
class Csprng {
  Csprng._();

  static final Random _secure = Random.secure();

  /// Returns [length] cryptographically random bytes.
  static Uint8List bytes(int length) {
    if (length < 0) {
      throw ArgumentError.value(length, 'length', 'must be non-negative');
    }
    final out = Uint8List(length);
    for (var i = 0; i < length; i++) {
      out[i] = _secure.nextInt(256);
    }
    return out;
  }

  /// Unbiased uniform integer in `0 ..< upper` using [Random.secure].
  static int nextInt(int upper) {
    if (upper <= 0) {
      throw ArgumentError.value(upper, 'upper', 'must be positive');
    }
    return _secure.nextInt(upper);
  }

  /// Lowercase hexadecimal string of [byteLength] random bytes.
  static String hex(int byteLength) {
    final raw = bytes(byteLength);
    final buf = StringBuffer();
    for (final b in raw) {
      buf.write(b.toRadixString(16).padLeft(2, '0'));
    }
    zeroize(raw);
    return buf.toString();
  }

  /// Unpadded base64url string of [byteLength] random bytes.
  static String base64Url(int byteLength) {
    final raw = bytes(byteLength);
    final encoded = base64UrlEncode(raw).replaceAll('=', '');
    zeroize(raw);
    return encoded;
  }

  /// Generates an RFC 4122 version 4 UUID using [Random.secure].
  static String uuidV4() {
    final raw = bytes(16);
    raw[6] = (raw[6] & 0x0f) | 0x40;
    raw[8] = (raw[8] & 0x3f) | 0x80;
    final buf = StringBuffer();
    for (final b in raw) {
      buf.write(b.toRadixString(16).padLeft(2, '0'));
    }
    zeroize(raw);
    final h = buf.toString();
    return '${h.substring(0, 8)}-${h.substring(8, 12)}-'
        '${h.substring(12, 16)}-${h.substring(16, 20)}-${h.substring(20, 32)}';
  }

  /// Overwrites a byte buffer with zeroes in place.
  static void zeroize(Uint8List buffer) {
    buffer.fillRange(0, buffer.length, 0);
  }
}
