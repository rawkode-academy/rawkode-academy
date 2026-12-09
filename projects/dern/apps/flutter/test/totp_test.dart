import 'package:dern/security/totp.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  // RFC 6238 Appendix B seeds (ASCII "12345678901234567890..." as base32).
  const sha1Seed = 'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ';
  const sha256Seed = 'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA';
  const sha512Seed =
      'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA';

  group('RFC 6238 TOTP', () {
    test('matches RFC 6238 Appendix B test vectors for SHA1, SHA256, and SHA512', () {
      const cases = <(int, String, String, String)>[
        (59, '94287082', '46119246', '90693936'),
        (1111111109, '07081804', '68084774', '25091201'),
        (1234567890, '89005924', '91819424', '93441116'),
        (20000000000, '65353130', '77737706', '47863826'),
      ];

      for (final (t, expectedSha1, expectedSha256, expectedSha512) in cases) {
        String uri(String alg, String seed) =>
            'otpauth://totp/x?secret=$seed&digits=8&algorithm=$alg';
        expect(totpAt(uri('SHA1', sha1Seed), t).code, expectedSha1);
        expect(totpAt(uri('SHA256', sha256Seed), t).code, expectedSha256);
        expect(totpAt(uri('SHA512', sha512Seed), t).code, expectedSha512);
      }
    });

    test('accepts case-insensitive URIs and hyphenated algorithm names', () {
      expect(
        totpAt(
          'OTPAUTH://TOTP/GitHub:alice?SECRET=$sha1Seed&DIGITS=8&ALGORITHM=sha-1',
          59,
        ).code,
        '94287082',
      );
      expect(
        totpAt(
          'OtpAuth://Totp/x?secret=$sha256Seed&digits=8&algorithm=SHA-256',
          59,
        ).code,
        '46119246',
      );
      expect(
        totpAt(
          'otpauth://TOTP/x?secret=$sha512Seed&digits=8&algorithm=sha-512',
          59,
        ).code,
        '90693936',
      );
    });

    test('supports bare base32 secrets with whitespace and hyphens', () {
      final code = totpAt('gezd gnbv-gy3t qojq gezd gnbv gy3t qojq', 59);
      expect(code.code, '287082');
      expect(code.period, 30);
      expect(code.remaining, 1);
    });

    test('rejects invalid inputs cleanly', () {
      expect(() => parseTotpSpec(''), throwsFormatException);
      expect(() => parseTotpSpec('not base32!'), throwsFormatException);
      expect(() => parseTotpSpec('otpauth://hotp/x?secret=GEZDGNBV'), throwsFormatException);
      expect(() => parseTotpSpec('otpauth://totp/x'), throwsFormatException);
      expect(
        () => parseTotpSpec('otpauth://totp/x?secret=GEZDGNBV&digits=12'),
        throwsFormatException,
      );
      expect(
        () => parseTotpSpec('otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5'),
        throwsFormatException,
      );
      expect(
        () => parseTotpSpec('otpauth://totp/x?secret=GEZDGNBV&period=0'),
        throwsFormatException,
      );
    });
  });
}
