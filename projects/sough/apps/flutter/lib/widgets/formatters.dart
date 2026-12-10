/// Formatting helpers for Sough timestamps, durations, and HTML article text.
String formatClockMs(int ms) {
  final totalSeconds = (ms / 1000).floor().clamp(0, 359999);
  final hours = totalSeconds ~/ 3600;
  final minutes = (totalSeconds % 3600) ~/ 60;
  final seconds = totalSeconds % 60;
  final mm = minutes.toString().padLeft(hours > 0 ? 2 : 1, '0');
  final ss = seconds.toString().padLeft(2, '0');
  if (hours > 0) {
    return '$hours:$mm:$ss';
  }
  return '$mm:$ss';
}

String formatDurationSummary(int? durationMs, {int positionMs = 0}) {
  if (durationMs == null || durationMs <= 0) {
    if (positionMs > 0) {
      return '${(positionMs ~/ 60000).clamp(1, 999)}m played';
    }
    return 'Audio';
  }
  if (positionMs > 10000 && positionMs < durationMs) {
    final leftMin = ((durationMs - positionMs) / 60000).ceil().clamp(1, 999);
    return '${leftMin}m left';
  }
  final totalMin = (durationMs / 60000).round();
  if (totalMin < 60) {
    return '${totalMin.clamp(1, 59)}m';
  }
  final hrs = totalMin ~/ 60;
  final mins = totalMin % 60;
  return mins == 0 ? '${hrs}h' : '${hrs}h ${mins}m';
}

String formatRelativeUnixSeconds(int unixSeconds) {
  if (unixSeconds <= 0) return 'Recently';
  final dt = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
  final now = DateTime.now();
  final diff = now.difference(dt);
  if (diff.inMinutes < 1) return 'Just now';
  if (diff.inHours < 1) return '${diff.inMinutes}m ago';
  if (diff.inDays < 1) return '${diff.inHours}h ago';
  if (diff.inDays < 7) return '${diff.inDays}d ago';
  const months = <String>[
    'Jan',
    'Feb',
    'Mar',
    'Apr',
    'May',
    'Jun',
    'Jul',
    'Aug',
    'Sep',
    'Oct',
    'Nov',
    'Dec',
  ];
  return '${dt.day} ${months[dt.month - 1]} ${dt.year}';
}

String formatSpeedLabel(double speed) {
  final rounded = (speed * 10).round() / 10.0;
  if ((speed * 100).round() % 10 == 5) {
    return '${speed.toStringAsFixed(2)}x';
  }
  return '${rounded.toStringAsFixed(1)}x';
}

/// Converts sanitised feed HTML into clean reading paragraphs when plain text
/// doesn't preserve block spacing.
List<String> splitReadableParagraphs({
  required String contentHtml,
  required String contentText,
  required String fallbackSummary,
}) {
  final source = contentHtml.trim().isNotEmpty
      ? contentHtml
          .replaceAll(RegExp(r'<br\s*/?>', caseSensitive: false), '\n')
          .replaceAll(RegExp(r'</(p|div|li|h[1-6]|blockquote)>', caseSensitive: false), '\n\n')
          .replaceAll(RegExp(r'<li\b[^>]*>', caseSensitive: false), '• ')
          .replaceAll(RegExp(r'<[^>]+>'), '')
          .replaceAll('&nbsp;', ' ')
          .replaceAll('&amp;', '&')
          .replaceAll('&lt;', '<')
          .replaceAll('&gt;', '>')
          .replaceAll('&quot;', '"')
          .replaceAll('&#39;', "'")
          .replaceAll('&apos;', "'")
      : (contentText.trim().isNotEmpty ? contentText : fallbackSummary);

  final paragraphs = source
      .split(RegExp(r'\n{2,}'))
      .map((p) => p.replaceAll(RegExp(r'\s+'), ' ').trim())
      .where((p) => p.isNotEmpty)
      .toList();

  if (paragraphs.isEmpty && fallbackSummary.trim().isNotEmpty) {
    return <String>[fallbackSummary.trim()];
  }
  return paragraphs;
}
