import 'dart:typed_data';
import 'package:crypto/crypto.dart';

/// Hash algorithm supported by RFC 6238 TOTP.
enum TotpAlgorithm { sha1, sha256, sha512 }

/// Validated RFC 6238 TOTP configuration parsed from an `otpauth://totp/...`
/// URI or a bare base32 secret.
class TotpSpec {
  const TotpSpec({
    required this.secret,
    this.algorithm = TotpAlgorithm.sha1,
    this.digits = 6,
    this.period = 30,
  });

  final Uint8List secret;
  final TotpAlgorithm algorithm;
  final int digits;
  final int period;
}

/// Generated one-time code and remaining validity window.
class TotpCode {
  const TotpCode({
    required this.code,
    required this.period,
    required this.remaining,
  });

  final String code;
  final int period;
  final int remaining;
}

/// Parses and validates an `otpauth://totp/...` URI or bare base32 secret,
/// matching `crates/dern-mobile/src/totp.rs` and `dern_core::totp`.
TotpSpec parseTotpSpec(String rawInput) {
  final input = rawInput.trim();
  if (input.isEmpty) {
    throw const FormatException('The TOTP secret is empty.');
  }

  if (!input.toLowerCase().startsWith('otpauth://')) {
    return TotpSpec(secret: decodeBase32(input));
  }

  final uri = Uri.tryParse(input);
  if (uri == null) {
    throw const FormatException('Malformed otpauth URI.');
  }
  if (uri.host.toLowerCase() != 'totp') {
    throw const FormatException('Only time-based (totp) codes are supported.');
  }

  var algorithm = TotpAlgorithm.sha1;
  var digits = 6;
  var period = 30;
  Uint8List? secret;

  for (final entry in uri.queryParameters.entries) {
    switch (entry.key.toLowerCase()) {
      case 'secret':
        secret = decodeBase32(entry.value);
      case 'algorithm':
        final norm = entry.value.trim().replaceAll('-', '').toUpperCase();
        algorithm = switch (norm) {
          'SHA1' => TotpAlgorithm.sha1,
          'SHA256' => TotpAlgorithm.sha256,
          'SHA512' => TotpAlgorithm.sha512,
          _ => throw FormatException('Unknown TOTP algorithm $norm.'),
        };
      case 'digits':
        final parsed = int.tryParse(entry.value.trim());
        if (parsed == null || parsed < 6 || parsed > 8) {
          throw const FormatException('TOTP digits must be 6, 7, or 8.');
        }
        digits = parsed;
      case 'period':
        final parsed = int.tryParse(entry.value.trim());
        if (parsed == null || parsed < 1 || parsed > 3600) {
          throw const FormatException('TOTP period must be between 1 and 3600 seconds.');
        }
        period = parsed;
      default:
        break;
    }
  }

  if (secret == null || secret.isEmpty) {
    throw const FormatException('The otpauth URI has no secret.');
  }

  return TotpSpec(
    secret: secret,
    algorithm: algorithm,
    digits: digits,
    period: period,
  );
}

/// Validates a TOTP secret or `otpauth://` URI and returns the trimmed value.
String validateTotpSecret(String rawInput) {
  final trimmed = rawInput.trim();
  parseTotpSpec(trimmed);
  return trimmed;
}

/// Computes the RFC 6238 TOTP code at Unix timestamp [unixSeconds].
TotpCode totpAt(String rawInput, int unixSeconds) {
  if (unixSeconds < 0) {
    throw ArgumentError.value(unixSeconds, 'unixSeconds', 'must be non-negative');
  }
  final spec = parseTotpSpec(rawInput);
  final counter = unixSeconds ~/ spec.period;
  final msg = Uint8List(8);
  var c = counter;
  for (var i = 7; i >= 0; i--) {
    msg[i] = c & 0xff;
    c >>= 8;
  }

  final hash = switch (spec.algorithm) {
    TotpAlgorithm.sha1 => sha1,
    TotpAlgorithm.sha256 => sha256,
    TotpAlgorithm.sha512 => sha512,
  };
  final hmac = Hmac(hash, spec.secret);
  final digest = hmac.convert(msg).bytes;

  final offset = digest.last & 0x0f;
  final bin = ((digest[offset] & 0x7f) << 24) |
      ((digest[offset + 1] & 0xff) << 16) |
      ((digest[offset + 2] & 0xff) << 8) |
      (digest[offset + 3] & 0xff);

  var modulus = 1;
  for (var i = 0; i < spec.digits; i++) {
    modulus *= 10;
  }
  final otp = (bin % modulus).toString().padLeft(spec.digits, '0');
  final remaining = spec.period - (unixSeconds % spec.period);

  return TotpCode(
    code: otp,
    period: spec.period,
    remaining: remaining,
  );
}

/// Computes the live RFC 6238 TOTP code for the current wall clock.
TotpCode totpNow(String rawInput, {DateTime? now}) {
  final dt = (now ?? DateTime.now()).toUtc();
  final secs = dt.millisecondsSinceEpoch ~/ 1000;
  return totpAt(rawInput, secs);
}

/// Decodes an unpadded or padded RFC 4648 base32 secret, ignoring whitespace
/// and hyphens.
Uint8List decodeBase32(String raw) {
  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
  final clean = raw
      .replaceAll(RegExp(r'[\s=-]'), '')
      .toUpperCase();
  if (clean.isEmpty) {
    throw const FormatException('The TOTP secret is empty.');
  }

  final out = <int>[];
  var buffer = 0;
  var bitsLeft = 0;

  for (var i = 0; i < clean.length; i++) {
    final idx = alphabet.indexOf(clean[i]);
    if (idx < 0) {
      throw const FormatException('The TOTP secret is not valid base32.');
    }
    buffer = (buffer << 5) | idx;
    bitsLeft += 5;
    if (bitsLeft >= 8) {
      bitsLeft -= 8;
      out.add((buffer >> bitsLeft) & 0xff);
    }
  }

  if (out.isEmpty) {
    throw const FormatException('The TOTP secret is empty.');
  }
  return Uint8List.fromList(out);
}
