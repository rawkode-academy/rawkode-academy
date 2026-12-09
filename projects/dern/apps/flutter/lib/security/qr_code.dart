import 'dart:convert';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

/// Pure-Dart ISO/IEC 18004 QR code generator (Byte mode, Error Correction M,
/// Versions 1 to 12 up to 287 UTF-8 bytes) with zero external dependencies.
class QrMatrix {
  QrMatrix._(this.size, this._modules);

  final int size;
  final List<List<bool>> _modules;

  bool moduleAt(int row, int col) => _modules[row][col];

  /// Encodes [text] as a scannable QR matrix at EC Level M.
  static QrMatrix encode(String text) {
    final payload = Uint8List.fromList(utf8.encode(text));
    final version = _pickVersion(payload.length);
    final spec = _specs[version - 1];
    final size = 17 + version * 4;

    final codewords = _buildCodewords(payload, version, spec);
    final interleaved = _interleaveBlocks(codewords, spec);

    final grid = List<List<bool>>.generate(size, (_) => List<bool>.filled(size, false));
    final isFunc = List<List<bool>>.generate(size, (_) => List<bool>.filled(size, false));

    _placeFinders(grid, isFunc, size);
    _placeTiming(grid, isFunc, size);
    _placeAlignments(grid, isFunc, version);
    _reserveFormatAndVersion(grid, isFunc, version, size);
    _placeDataBits(grid, isFunc, interleaved, size);

    // Evaluate all 8 mask patterns and choose minimum penalty.
    var bestMask = 0;
    var bestPenalty = 1 << 30;
    for (var mask = 0; mask < 8; mask++) {
      final candidate = _cloneGrid(grid);
      _applyMask(candidate, isFunc, mask, size);
      _writeFormatInfo(candidate, mask, size);
      if (version >= 7) _writeVersionInfo(candidate, version, size);
      final p = _penalty(candidate, size);
      if (p < bestPenalty) {
        bestPenalty = p;
        bestMask = mask;
      }
    }

    _applyMask(grid, isFunc, bestMask, size);
    _writeFormatInfo(grid, bestMask, size);
    if (version >= 7) _writeVersionInfo(grid, version, size);
    return QrMatrix._(size, grid);
  }

  static int _pickVersion(int byteLen) {
    for (var i = 0; i < _specs.length; i++) {
      final v = i + 1;
      final headerBits = v < 10 ? 12 : 20; // 4 mode + 8/16 count
      final capacityBytes = (_specs[i].dataCodewords * 8 - headerBits) ~/ 8;
      if (byteLen <= capacityBytes) return v;
    }
    throw ArgumentError('QR payload of $byteLen bytes exceeds Version 12 Level M capacity.');
  }

  static Uint8List _buildCodewords(Uint8List payload, int version, _VersionEcSpec spec) {
    final bits = <bool>[];
    void pushBits(int val, int width) {
      for (var i = width - 1; i >= 0; i--) {
        bits.add(((val >> i) & 1) == 1);
      }
    }

    pushBits(0x4, 4); // Byte mode
    pushBits(payload.length, version < 10 ? 8 : 16);
    for (final b in payload) {
      pushBits(b, 8);
    }

    final capBits = spec.dataCodewords * 8;
    final rem = capBits - bits.length;
    if (rem > 0) {
      final term = rem < 4 ? rem : 4;
      pushBits(0, term);
    }
    while (bits.length % 8 != 0) {
      bits.add(false);
    }

    final bytes = <int>[];
    for (var i = 0; i < bits.length; i += 8) {
      var v = 0;
      for (var b = 0; b < 8; b++) {
        v = (v << 1) | (bits[i + b] ? 1 : 0);
      }
      bytes.add(v);
    }

    const padBytes = <int>[0xec, 0x11];
    var padIdx = 0;
    while (bytes.length < spec.dataCodewords) {
      bytes.add(padBytes[padIdx % 2]);
      padIdx++;
    }
    return Uint8List.fromList(bytes);
  }

  static List<int> _interleaveBlocks(Uint8List data, _VersionEcSpec spec) {
    final dataBlocks = <List<int>>[];
    final ecBlocks = <List<int>>[];
    final gen = _rsGenerator(spec.ecPerBlock);

    var offset = 0;
    for (var i = 0; i < spec.g1Blocks; i++) {
      final block = data.sublist(offset, offset + spec.g1Data);
      offset += spec.g1Data;
      dataBlocks.add(block);
      ecBlocks.add(_rsRemainder(block, gen));
    }
    for (var i = 0; i < spec.g2Blocks; i++) {
      final block = data.sublist(offset, offset + spec.g2Data);
      offset += spec.g2Data;
      dataBlocks.add(block);
      ecBlocks.add(_rsRemainder(block, gen));
    }

    final out = <int>[];
    final maxDataLen = spec.g2Blocks > 0 ? spec.g2Data : spec.g1Data;
    for (var i = 0; i < maxDataLen; i++) {
      for (final block in dataBlocks) {
        if (i < block.length) out.add(block[i]);
      }
    }
    for (var i = 0; i < spec.ecPerBlock; i++) {
      for (final ec in ecBlocks) {
        out.add(ec[i]);
      }
    }
    return out;
  }

  static List<int> _rsGenerator(int degree) {
    var poly = <int>[1];
    var root = 1;
    for (var i = 0; i < degree; i++) {
      final next = List<int>.filled(poly.length + 1, 0);
      for (var j = 0; j < poly.length; j++) {
        next[j] ^= poly[j];
        next[j + 1] ^= _gfMul(poly[j], root);
      }
      poly = next;
      root = _gfMul(root, 2);
    }
    return poly;
  }

  static List<int> _rsRemainder(List<int> data, List<int> gen) {
    final rem = List<int>.filled(gen.length - 1, 0);
    for (final b in data) {
      final factor = b ^ rem[0];
      for (var i = 0; i < rem.length - 1; i++) {
        rem[i] = rem[i + 1];
      }
      rem[rem.length - 1] = 0;
      for (var i = 0; i < rem.length; i++) {
        rem[i] ^= _gfMul(gen[i + 1], factor);
      }
    }
    return rem;
  }

  static int _gfMul(int a, int b) {
    var x = a;
    var y = b;
    var res = 0;
    while (y > 0) {
      if ((y & 1) != 0) res ^= x;
      x <<= 1;
      if ((x & 0x100) != 0) x ^= 0x11d;
      y >>= 1;
    }
    return res;
  }

  static void _placeFinders(List<List<bool>> grid, List<List<bool>> isFunc, int size) {
    void setFinder(int top, int left) {
      for (var r = -1; r <= 7; r++) {
        for (var c = -1; c <= 7; c++) {
          final rr = top + r;
          final cc = left + c;
          if (rr < 0 || rr >= size || cc < 0 || cc >= size) continue;
          final dark = (r >= 0 && r <= 6 && c >= 0 && c <= 6) &&
              (r == 0 || r == 6 || c == 0 || c == 6 || (r >= 2 && r <= 4 && c >= 2 && c <= 4));
          grid[rr][cc] = dark;
          isFunc[rr][cc] = true;
        }
      }
    }

    setFinder(0, 0);
    setFinder(0, size - 7);
    setFinder(size - 7, 0);
  }

  static void _placeTiming(List<List<bool>> grid, List<List<bool>> isFunc, int size) {
    for (var i = 8; i < size - 8; i++) {
      final dark = i.isEven;
      if (!isFunc[6][i]) {
        grid[6][i] = dark;
        isFunc[6][i] = true;
      }
      if (!isFunc[i][6]) {
        grid[i][6] = dark;
        isFunc[i][6] = true;
      }
    }
  }

  static void _placeAlignments(List<List<bool>> grid, List<List<bool>> isFunc, int version) {
    final pos = _alignmentPositions[version - 1];
    if (pos.isEmpty) return;
    for (final rCenter in pos) {
      for (final cCenter in pos) {
        if (isFunc[rCenter][cCenter]) continue;
        for (var dr = -2; dr <= 2; dr++) {
          for (var dc = -2; dc <= 2; dc++) {
            final dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
            grid[rCenter + dr][cCenter + dc] = dark;
            isFunc[rCenter + dr][cCenter + dc] = true;
          }
        }
      }
    }
  }

  static void _reserveFormatAndVersion(
    List<List<bool>> grid,
    List<List<bool>> isFunc,
    int version,
    int size,
  ) {
    for (var i = 0; i < 9; i++) {
      if (i != 6) {
        isFunc[8][i] = true;
        isFunc[i][8] = true;
      }
    }
    for (var i = 0; i < 8; i++) {
      isFunc[8][size - 1 - i] = true;
      isFunc[size - 1 - i][8] = true;
    }
    grid[size - 8][8] = true; // Dark module
    isFunc[size - 8][8] = true;

    if (version >= 7) {
      for (var i = 0; i < 6; i++) {
        for (var j = 0; j < 3; j++) {
          isFunc[size - 11 + j][i] = true;
          isFunc[i][size - 11 + j] = true;
        }
      }
    }
  }

  static void _placeDataBits(
    List<List<bool>> grid,
    List<List<bool>> isFunc,
    List<int> codewords,
    int size,
  ) {
    var bitIdx = 0;
    final totalBits = codewords.length * 8;
    var upward = true;

    for (var right = size - 1; right >= 1; right -= 2) {
      if (right == 6) right = 5;
      for (var step = 0; step < size; step++) {
        final row = upward ? size - 1 - step : step;
        for (var offset = 0; offset < 2; offset++) {
          final col = right - offset;
          if (isFunc[row][col]) continue;
          var bit = false;
          if (bitIdx < totalBits) {
            bit = ((codewords[bitIdx >> 3] >> (7 - (bitIdx & 7))) & 1) == 1;
            bitIdx++;
          }
          grid[row][col] = bit;
        }
      }
      upward = !upward;
    }
  }

  static void _applyMask(List<List<bool>> grid, List<List<bool>> isFunc, int mask, int size) {
    for (var r = 0; r < size; r++) {
      for (var c = 0; c < size; c++) {
        if (isFunc[r][c]) continue;
        final invert = switch (mask) {
          0 => (r + c) % 2 == 0,
          1 => r % 2 == 0,
          2 => c % 3 == 0,
          3 => (r + c) % 3 == 0,
          4 => (r ~/ 2 + c ~/ 3) % 2 == 0,
          5 => (r * c) % 2 + (r * c) % 3 == 0,
          6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
          7 => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
          _ => false,
        };
        if (invert) grid[r][c] = !grid[r][c];
      }
    }
  }

  static void _writeFormatInfo(List<List<bool>> grid, int mask, int size) {
    // Error correction level M = 00 -> 5-bit data = (0 << 3) | mask
    final data = mask & 0x7;
    var rem = data << 10;
    for (var i = 14; i >= 10; i--) {
      if (((rem >> i) & 1) != 0) rem ^= 0x537 << (i - 10);
    }
    final bits = ((data << 10) | rem) ^ 0x5412;

    for (var i = 0; i <= 5; i++) {
      final v = ((bits >> i) & 1) == 1;
      grid[8][i] = v;
    }
    grid[8][7] = ((bits >> 6) & 1) == 1;
    grid[8][8] = ((bits >> 7) & 1) == 1;
    grid[7][8] = ((bits >> 8) & 1) == 1;
    for (var i = 9; i < 15; i++) {
      grid[14 - i][8] = ((bits >> i) & 1) == 1;
    }

    for (var i = 0; i < 8; i++) {
      grid[8][size - 1 - i] = ((bits >> (14 - i)) & 1) == 1;
    }
    for (var i = 0; i < 7; i++) {
      grid[size - 1 - i][8] = ((bits >> i) & 1) == 1;
    }
  }

  static void _writeVersionInfo(List<List<bool>> grid, int version, int size) {
    var rem = version << 12;
    for (var i = 17; i >= 12; i--) {
      if (((rem >> i) & 1) != 0) rem ^= 0x1f25 << (i - 12);
    }
    final bits = (version << 12) | rem;
    for (var i = 0; i < 18; i++) {
      final dark = ((bits >> i) & 1) == 1;
      final a = size - 11 + (i % 3);
      final b = i ~/ 3;
      grid[a][b] = dark;
      grid[b][a] = dark;
    }
  }

  static List<List<bool>> _cloneGrid(List<List<bool>> src) =>
      src.map((r) => List<bool>.from(r)).toList();

  static int _penalty(List<List<bool>> grid, int size) {
    var penalty = 0;
    for (var r = 0; r < size; r++) {
      var runColor = grid[r][0];
      var runLen = 1;
      for (var c = 1; c < size; c++) {
        if (grid[r][c] == runColor) {
          runLen++;
        } else {
          if (runLen >= 5) penalty += 3 + (runLen - 5);
          runColor = grid[r][c];
          runLen = 1;
        }
      }
      if (runLen >= 5) penalty += 3 + (runLen - 5);
    }
    for (var c = 0; c < size; c++) {
      var runColor = grid[0][c];
      var runLen = 1;
      for (var r = 1; r < size; r++) {
        if (grid[r][c] == runColor) {
          runLen++;
        } else {
          if (runLen >= 5) penalty += 3 + (runLen - 5);
          runColor = grid[r][c];
          runLen = 1;
        }
      }
      if (runLen >= 5) penalty += 3 + (runLen - 5);
    }
    for (var r = 0; r < size - 1; r++) {
      for (var c = 0; c < size - 1; c++) {
        final v = grid[r][c];
        if (v == grid[r][c + 1] && v == grid[r + 1][c] && v == grid[r + 1][c + 1]) {
          penalty += 3;
        }
      }
    }
    return penalty;
  }

  static const List<_VersionEcSpec> _specs = <_VersionEcSpec>[
    _VersionEcSpec(16, 10, 1, 16, 0, 0), // V1
    _VersionEcSpec(28, 16, 1, 28, 0, 0), // V2
    _VersionEcSpec(44, 26, 1, 44, 0, 0), // V3
    _VersionEcSpec(64, 18, 2, 32, 0, 0), // V4
    _VersionEcSpec(86, 24, 2, 43, 0, 0), // V5
    _VersionEcSpec(108, 16, 4, 27, 0, 0), // V6
    _VersionEcSpec(124, 18, 4, 31, 0, 0), // V7
    _VersionEcSpec(154, 22, 2, 38, 2, 39), // V8
    _VersionEcSpec(182, 22, 3, 36, 2, 37), // V9
    _VersionEcSpec(216, 26, 4, 43, 1, 44), // V10
    _VersionEcSpec(254, 30, 1, 50, 4, 51), // V11
    _VersionEcSpec(290, 22, 6, 36, 2, 37), // V12
  ];

  static const List<List<int>> _alignmentPositions = <List<int>>[
    <int>[],
    <int>[6, 18],
    <int>[6, 22],
    <int>[6, 26],
    <int>[6, 30],
    <int>[6, 34],
    <int>[6, 22, 38],
    <int>[6, 24, 42],
    <int>[6, 26, 46],
    <int>[6, 28, 50],
    <int>[6, 30, 54],
    <int>[6, 32, 58],
  ];
}

class _VersionEcSpec {
  const _VersionEcSpec(
    this.dataCodewords,
    this.ecPerBlock,
    this.g1Blocks,
    this.g1Data,
    this.g2Blocks,
    this.g2Data,
  );

  final int dataCodewords;
  final int ecPerBlock;
  final int g1Blocks;
  final int g1Data;
  final int g2Blocks;
  final int g2Data;
}

/// Renders a crisp scannable QR code on a quiet-zone white background.
class QrCodeView extends StatelessWidget {
  const QrCodeView({
    super.key,
    required this.data,
    this.size = 188,
  });

  final String data;
  final double size;

  @override
  Widget build(BuildContext context) {
    final matrix = QrMatrix.encode(data);
    return Container(
      width: size,
      height: size,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: Colors.white,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
      ),
      child: CustomPaint(
        painter: _QrPainter(matrix),
        size: Size.square(size - 24),
      ),
    );
  }
}

class _QrPainter extends CustomPainter {
  _QrPainter(this.matrix);
  final QrMatrix matrix;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = Colors.black
      ..style = PaintingStyle.fill;
    final cell = size.width / matrix.size;
    for (var r = 0; r < matrix.size; r++) {
      for (var c = 0; c < matrix.size; c++) {
        if (matrix.moduleAt(r, c)) {
          canvas.drawRect(
            Rect.fromLTWH(c * cell, r * cell, cell + 0.25, cell + 0.25),
            paint,
          );
        }
      }
    }
  }

  @override
  bool shouldRepaint(covariant _QrPainter oldDelegate) =>
      oldDelegate.matrix.size != matrix.size;
}
