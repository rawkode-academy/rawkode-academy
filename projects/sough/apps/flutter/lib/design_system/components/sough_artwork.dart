import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Rounded podcast / feed artwork tile with deterministic tonal monogram fallback
/// so offline or artwork-free feeds still render crisply under Material You.
class SoughArtwork extends StatelessWidget {
  const SoughArtwork({
    super.key,
    required this.title,
    this.imageUrl,
    this.size = 56,
    this.radius = SoughRadius.md,
    this.isPodcast = true,
  });

  final String title;
  final String? imageUrl;
  final double size;
  final double radius;
  final bool isPodcast;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final hash = title.codeUnits.fold<int>(0, (acc, c) => (acc * 31 + c) & 0x7fffffff);
    final (Color bg, Color fg) = switch (hash % 3) {
      0 => (scheme.primaryContainer, scheme.onPrimaryContainer),
      1 => (scheme.secondaryContainer, scheme.onSecondaryContainer),
      _ => (scheme.tertiaryContainer, scheme.onTertiaryContainer),
    };

    Widget fallback() {
      final words = title.trim().split(RegExp(r'\s+')).where((w) => w.isNotEmpty).toList();
      final initials = words.isEmpty
          ? (isPodcast ? 'P' : 'R')
          : words.take(2).map((w) => w.substring(0, 1).toUpperCase()).join();
      return Container(
        width: size,
        height: size,
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(radius),
        ),
        alignment: Alignment.center,
        child: size >= 44
            ? Text(
                initials,
                style: Theme.of(context).textTheme.titleMedium?.copyWith(
                      color: fg,
                      fontWeight: FontWeight.w700,
                    ),
              )
            : Icon(
                isPodcast ? Icons.podcasts : Icons.rss_feed,
                size: size * 0.5,
                color: fg,
              ),
      );
    }

    final url = imageUrl?.trim();
    if (url == null || url.isEmpty || (!url.startsWith('https://') && !url.startsWith('http://'))) {
      return fallback();
    }

    return ClipRRect(
      borderRadius: BorderRadius.circular(radius),
      child: Image.network(
        url,
        width: size,
        height: size,
        // Decode at display size; full-resolution podcast art (3000px) is the
        // biggest cost when scrolling long lists.
        cacheWidth: (size * MediaQuery.devicePixelRatioOf(context)).round(),
        gaplessPlayback: true,
        filterQuality: FilterQuality.medium,
        fit: BoxFit.cover,
        errorBuilder: (_, _, _) => fallback(),
      ),
    );
  }
}
