import 'dart:convert';
import 'dart:io';

import 'package:dern/security/shamir.dart';
import 'package:flutter_test/flutter_test.dart';

/// Shares split by the Rust core (`dern_core::shamir::split_secret`) and by
/// this app, committed once in `crates/dern-core/tests/fixtures`, where
/// `flutter_fixtures.rs` checks the other direction.
List<Map<String, dynamic>> _fixture(String name) =>
    (jsonDecode(File('../../crates/dern-core/tests/fixtures/$name').readAsStringSync())
            as List<dynamic>)
        .cast<Map<String, dynamic>>();

void main() {
  test('shares split in Rust combine in Dart, and M - 1 of them do not', () {
    final splits = _fixture('rust-shamir.json');
    expect(splits, hasLength(3));
    for (final split in splits) {
      final shares = (split['shares'] as List<dynamic>).cast<String>();
      final threshold = split['threshold'] as int;
      final total = split['total'] as int;
      for (var start = 0; start < total; start++) {
        final picked = <String>[
          for (var i = 0; i < threshold; i++) shares[(start + i) % total],
        ];
        expect(ShamirSharing.combineShares(picked).recoveredSecret, split['secret']);
        expect(
          () => ShamirSharing.combineShares(picked.sublist(0, threshold - 1)),
          throwsFormatException,
        );
      }
    }
  });

  test('shares split in Dart still combine, and never with Rust shares', () {
    final dart = _fixture('flutter-shamir.json').first;
    final rust = _fixture('rust-shamir.json').first;
    final dartShares = (dart['shares'] as List<dynamic>).cast<String>();
    final rustShares = (rust['shares'] as List<dynamic>).cast<String>();
    expect(ShamirSharing.combineShares(dartShares.sublist(0, 2)).recoveredSecret, dart['secret']);
    expect(
      () => ShamirSharing.combineShares(<String>[dartShares[0], rustShares[1]]),
      throwsFormatException,
    );
  });
}
