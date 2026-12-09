import 'package:dern/bridge/item_templates.dart';
import 'package:dern/bridge/models.dart';
import 'package:dern/security/eff_wordlist.dart';
import 'package:dern/security/generator.dart';
import 'package:dern/security/qr_code.dart';
import 'package:dern/security/shamir.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('CSPRNG SecretGenerator & Strength Scorer', () {
    test('EFF wordlist has 4,096 distinct lowercase words', () {
      expect(effWordlist.length, 4096);
      expect(effWordlist.toSet().length, 4096);
    });

    test('generates password honouring character classes and excluding ambiguous chars', () {
      final res = SecretGenerator.generate(
        const GeneratorParams.password(
          length: 24,
          uppercase: true,
          lowercase: true,
          digits: true,
          symbols: true,
          excludeAmbiguous: true,
        ),
      );
      expect(res.value.length, 24);
      expect(res.value, isNot(matches(RegExp('[0O1lI]'))));
      expect(res.value, matches(RegExp('[A-Z]')));
      expect(res.value, matches(RegExp('[a-z]')));
      expect(res.value, matches(RegExp('[0-9]')));
      expect(res.strength.level, StrengthLevel.strong);
    });

    test('generates EFF Diceware passphrase with random number and symbol', () {
      final res = SecretGenerator.generate(
        const GeneratorParams.passphrase(
          words: 6,
          separator: '-',
          caseStyle: PassphraseWordCase.title,
          includeNumber: true,
          includeSymbol: true,
        ),
      );
      final parts = res.value.split('-');
      expect(parts.length, 6);
      expect(res.value, matches(RegExp('[0-9]')));
      expect(res.strength.effectiveBits, greaterThanOrEqualTo(72));
    });

    test('generates non-trivial numeric PIN', () {
      for (var i = 0; i < 15; i++) {
        final res = SecretGenerator.generate(const GeneratorParams.pin(length: 6, avoidTrivial: true));
        expect(res.value.length, 6);
        expect(res.value, isNot('000000'));
        expect(res.value, isNot('123456'));
      }
    });

    test('generates API tokens and SSH Ed25519 / ML-DSA-44 + Ed25519 keys', () {
      final tok = SecretGenerator.generate(
        const GeneratorParams.apiToken(
          tokenFormat: ApiTokenFormat.uuidV4,
          prefix: 'dern_',
        ),
      );
      expect(tok.value, startsWith('dern_'));

      final ed = SecretGenerator.generate(const GeneratorParams.sshEd25519(comment: 'alice@test'));
      expect(ed.value, contains('BEGIN OPENSSH PRIVATE KEY'));
      expect(ed.publicValue, startsWith('ssh-ed25519 '));
      expect(ed.fingerprint, startsWith('SHA256:'));

      final pqc = SecretGenerator.generate(
        const GeneratorParams.sshMldsa44Ed25519(comment: 'alice@pqc'),
      );
      expect(pqc.value, contains('BEGIN OPENSSH PRIVATE KEY'));
      expect(pqc.publicValue, startsWith('ssh-mldsa44-ed25519 '));
      expect(pqc.fingerprint, startsWith('SHA256:'));
    });

    test('penalises keyboard walks in strength scorer', () {
      final walk = SecretGenerator.measureStrength('qwertyuiop1234');
      final strong = SecretGenerator.measureStrength('xK8!pV4@mQ9#rZ2%wL7^');
      expect(walk.effectiveBits, lessThan(strong.effectiveBits));
      expect(strong.level, StrengthLevel.strong);
    });
  });

  group('Shamir GF(256) M-of-N Secret Sharing', () {
    test('splits 3-of-5 and reconstructs secret from any 3 shares', () {
      const secret = 'DERN-A1-ABCDE-FGHIJ-KLMNP-QRSTU-VWXYZ-23456';
      final split = ShamirSharing.splitSecret(secret: secret, threshold: 3, total: 5);
      expect(split.shares.length, 5);
      for (final s in split.shares) {
        expect(s.encodedToken, startsWith('dern-share:'));
      }

      final recovered = ShamirSharing.combineShares(<String>[
        split.shares[0].encodedToken,
        split.shares[2].encodedToken,
        split.shares[4].encodedToken,
      ]);
      expect(recovered.commitmentVerified, isTrue);
      expect(recovered.recoveredSecret, secret);
    });

    test('rejects fewer than M shares and tampered share bytes', () {
      final split = ShamirSharing.splitSecret(secret: 'top-secret-muk', threshold: 3, total: 5);
      expect(
        () => ShamirSharing.combineShares(<String>[
          split.shares[0].encodedToken,
          split.shares[1].encodedToken,
        ]),
        throwsFormatException,
      );

      final tampered = '${split.shares[2].encodedToken.substring(0, 20)}ZZZZ'
          '${split.shares[2].encodedToken.substring(24)}';
      expect(
        () => ShamirSharing.combineShares(<String>[
          split.shares[0].encodedToken,
          split.shares[1].encodedToken,
          tampered,
        ]),
        throwsFormatException,
      );
    });
  });

  group('Pure-Dart QR Encoder & 20 CUE Item Templates', () {
    test('encodes DERN-A1 secret key and pairing ticket with 7x7 corner finders', () {
      final m = QrMatrix.encode('DERN-A1-ABCDE-FGHIJ-KLMNP-QRSTU-VWXYZ-23456');
      expect(m.size, greaterThanOrEqualTo(21));
      // Top-left 7x7 finder corners must be dark modules.
      expect(m.moduleAt(0, 0), isTrue);
      expect(m.moduleAt(0, 6), isTrue);
      expect(m.moduleAt(6, 0), isTrue);
      expect(m.moduleAt(3, 3), isTrue);
      // White inner ring.
      expect(m.moduleAt(1, 1), isFalse);
      // Dark module at (size - 8, 8).
      expect(m.moduleAt(m.size - 8, 8), isTrue);
    });

    test('contains all 20 core item templates and evaluates #Database derived URL', () {
      expect(coreItemTemplates.length, 20);
      final evaluated = evaluateDerivedFields(
        '#Database',
        const <ItemField>[
          ItemField(key: 'user', value: 'dern'),
          ItemField(key: 'password', value: 'pw'),
          ItemField(key: 'host', value: 'db.local'),
          ItemField(key: 'name', value: 'prod'),
        ],
      );
      final derived = evaluated.firstWhere((f) => f.key == 'url');
      expect(derived.derived, isTrue);
      expect(derived.value, 'postgres://dern:pw@db.local:5432/prod');
    });
  });
}
