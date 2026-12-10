import 'dart:convert';

import 'package:crypto/crypto.dart';

import 'models.dart';

/// Parsed OPML outline feed entry used by the pure-Dart fallback/test bridge.
class DartOpmlFeed {
  const DartOpmlFeed({
    required this.feedId,
    required this.feedUrl,
    required this.title,
    required this.kind,
    this.siteUrl,
    this.folderNames = const <String>[],
  });

  final String feedId;
  final String feedUrl;
  final String title;
  final FeedKind kind;
  final String? siteUrl;
  final List<String> folderNames;
}

class DartParsedOpml {
  const DartParsedOpml({
    this.title,
    required this.folders,
    required this.feeds,
    required this.warnings,
  });

  final String? title;
  final List<String> folders;
  final List<DartOpmlFeed> feeds;
  final List<String> warnings;
}

String deterministicId(String prefix, String raw) {
  final digest = sha256.convert(utf8.encode(raw)).bytes;
  final buf = StringBuffer(prefix);
  for (var i = 0; i < 8; i++) {
    buf.write(digest[i].toRadixString(16).padLeft(2, '0'));
  }
  return buf.toString();
}

String? canonicalizeFeedUrlDart(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty || trimmed.length > 2048) return null;
  final uri = Uri.tryParse(trimmed);
  if (uri == null) return null;
  final scheme = uri.scheme.toLowerCase();
  if (scheme != 'http' && scheme != 'https') return null;
  if (uri.host.isEmpty || uri.userInfo.isNotEmpty) return null;

  var port = uri.hasPort ? uri.port : null;
  if ((scheme == 'http' && port == 80) || (scheme == 'https' && port == 443)) {
    port = null;
  }
  return Uri(
    scheme: scheme,
    host: uri.host.toLowerCase(),
    port: port,
    path: uri.path,
    query: uri.hasQuery ? uri.query : null,
  ).toString();
}

/// Parses OPML 1.0/2.0 XML into folders and deduplicated feeds.
DartParsedOpml parseOpmlDart(String xml) {
  final trimmed = xml.trim();
  if (trimmed.isEmpty) {
    throw const FormatException('OPML file is empty.');
  }

  final titleMatch = RegExp(
    r'<head[^>]*>.*?<title[^>]*>(.*?)</title>',
    caseSensitive: false,
    dotAll: true,
  ).firstMatch(trimmed);
  final docTitle = titleMatch != null ? _decodeXmlEntities(titleMatch.group(1)!).trim() : null;

  final bodyMatch = RegExp(
    r'<body[^>]*>(.*)</body>',
    caseSensitive: false,
    dotAll: true,
  ).firstMatch(trimmed);
  if (bodyMatch == null && !RegExp(r'<opml\b', caseSensitive: false).hasMatch(trimmed)) {
    throw const FormatException('Missing <opml> root element.');
  }
  final body = bodyMatch?.group(1) ?? trimmed;

  final folders = <String>[];
  final seenFolders = <String>{};
  final feeds = <DartOpmlFeed>[];
  final feedIndex = <String, int>{};
  final warnings = <String>[];
  final stack = <String?>[];

  final tagRegex = RegExp(r'<(/?)outline\b([^>]*)>', caseSensitive: false, dotAll: true);
  for (final m in tagRegex.allMatches(body)) {
    final isClosing = m.group(1) == '/';
    if (isClosing) {
      if (stack.isNotEmpty) stack.removeLast();
      continue;
    }

    final attrRaw = m.group(2) ?? '';
    final selfClosing = attrRaw.trimRight().endsWith('/');
    final attrs = _parseAttributes(attrRaw);
    final rawXmlUrl = attrs['xmlurl'];
    final rawHtmlUrl = attrs['htmlurl'];
    final label = (attrs['title'] ?? attrs['text'] ?? '').trim();
    final outlineType = attrs['type']?.toLowerCase();
    final category = attrs['category'];

    if (rawXmlUrl != null && rawXmlUrl.isNotEmpty) {
      final canonical = canonicalizeFeedUrlDart(rawXmlUrl);
      if (canonical == null) {
        warnings.add("Skipped invalid feed URL '$rawXmlUrl'.");
        if (!selfClosing) stack.add(null);
        continue;
      }
      final feedId = deterministicId('f_', canonical);
      final feedFolders = stack.whereType<String>().toList();
      if (category != null && category.isNotEmpty) {
        for (final part in category.split(',')) {
          final f = part.trim();
          if (f.isNotEmpty && !feedFolders.contains(f)) {
            feedFolders.add(f);
          }
        }
      }
      for (final f in feedFolders) {
        if (seenFolders.add(f.toLowerCase())) {
          folders.add(f);
        }
      }

      final isPodcast = (outlineType != null &&
              (outlineType.contains('podcast') || outlineType.contains('audio'))) ||
          feedFolders.any((f) {
            final l = f.toLowerCase();
            return l.contains('podcast') || l.contains('audio');
          }) ||
          canonical.toLowerCase().contains('podcast');

      final existingIdx = feedIndex[feedId];
      if (existingIdx != null) {
        final prev = feeds[existingIdx];
        final mergedFolders = List<String>.from(prev.folderNames);
        for (final f in feedFolders) {
          if (!mergedFolders.contains(f)) mergedFolders.add(f);
        }
        feeds[existingIdx] = DartOpmlFeed(
          feedId: prev.feedId,
          feedUrl: prev.feedUrl,
          title: prev.title,
          kind: prev.kind == FeedKind.podcast || isPodcast ? FeedKind.podcast : prev.kind,
          siteUrl: prev.siteUrl ?? (rawHtmlUrl != null ? canonicalizeFeedUrlDart(rawHtmlUrl) : null),
          folderNames: mergedFolders,
        );
      } else {
        feedIndex[feedId] = feeds.length;
        feeds.add(
          DartOpmlFeed(
            feedId: feedId,
            feedUrl: canonical,
            title: label.isEmpty ? canonical : label,
            kind: isPodcast ? FeedKind.podcast : FeedKind.article,
            siteUrl: rawHtmlUrl != null ? canonicalizeFeedUrlDart(rawHtmlUrl) : null,
            folderNames: feedFolders,
          ),
        );
      }
      if (!selfClosing) stack.add(null);
      continue;
    }

    if (label.isNotEmpty && seenFolders.add(label.toLowerCase())) {
      folders.add(label);
    }
    if (!selfClosing) {
      stack.add(label.isEmpty ? null : label);
    }
  }

  return DartParsedOpml(
    title: docTitle != null && docTitle.isNotEmpty ? docTitle : null,
    folders: folders,
    feeds: feeds,
    warnings: warnings,
  );
}

OpmlPreview previewOpmlDart(String xml, Set<String> existingFeedIds) {
  final parsed = parseOpmlDart(xml);
  var dupes = 0;
  for (final f in parsed.feeds) {
    if (existingFeedIds.contains(f.feedId)) dupes++;
  }
  return OpmlPreview(
    title: parsed.title,
    totalFeeds: parsed.feeds.length,
    newFeeds: parsed.feeds.length - dupes,
    duplicateFeeds: dupes,
    folders: parsed.folders,
    warnings: parsed.warnings,
  );
}

String exportOpmlDart(
  String title,
  List<SoughFolder> folders,
  List<Subscription> subscriptions,
) {
  final folderNames = <String, String>{
    for (final f in folders) f.id: f.name,
  };
  final grouped = <String, List<Subscription>>{};
  final uncategorised = <Subscription>[];

  for (final sub in subscriptions) {
    var matched = false;
    for (final fid in sub.folderIds) {
      final name = folderNames[fid];
      if (name != null) {
        grouped.putIfAbsent(name, () => <Subscription>[]).add(sub);
        matched = true;
      }
    }
    if (!matched) {
      uncategorised.add(sub);
    }
  }

  final out = StringBuffer()
    ..writeln('<?xml version="1.0" encoding="UTF-8"?>')
    ..writeln('<opml version="2.0">')
    ..writeln('  <head>')
    ..writeln('    <title>${_escapeXml(title)}</title>')
    ..writeln('  </head>')
    ..writeln('  <body>');

  final sortedFolders = grouped.keys.toList()..sort();
  for (final name in sortedFolders) {
    final subs = grouped[name]!
      ..sort((a, b) => a.displayTitle.toLowerCase().compareTo(b.displayTitle.toLowerCase()));
    final escName = _escapeXml(name);
    out.writeln('    <outline text="$escName" title="$escName">');
    for (final sub in subs) {
      _writeOutline(out, sub, '      ');
    }
    out.writeln('    </outline>');
  }

  uncategorised.sort(
    (a, b) => a.displayTitle.toLowerCase().compareTo(b.displayTitle.toLowerCase()),
  );
  for (final sub in uncategorised) {
    _writeOutline(out, sub, '    ');
  }

  out
    ..writeln('  </body>')
    ..writeln('</opml>');
  return out.toString();
}

void _writeOutline(StringBuffer out, Subscription sub, String indent) {
  final type = sub.kind == FeedKind.podcast ? 'podcast' : 'rss';
  final label = _escapeXml(sub.displayTitle);
  final site = sub.siteUrl != null ? ' htmlUrl="${_escapeXml(sub.siteUrl!)}"' : '';
  out.writeln(
    '$indent<outline type="$type" text="$label" title="$label" xmlUrl="${_escapeXml(sub.feedUrl)}"$site />',
  );
}

Map<String, String> _parseAttributes(String raw) {
  final map = <String, String>{};
  final attrRe = RegExp(
    r'''([a-zA-Z_:][\w:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')''',
    dotAll: true,
  );
  for (final m in attrRe.allMatches(raw)) {
    final key = m.group(1)!.toLowerCase();
    final val = _decodeXmlEntities(m.group(2) ?? m.group(3) ?? '');
    map[key] = val;
  }
  return map;
}

String _decodeXmlEntities(String input) {
  return input
      .replaceAll('&amp;', '&')
      .replaceAll('&lt;', '<')
      .replaceAll('&gt;', '>')
      .replaceAll('&quot;', '"')
      .replaceAll('&apos;', "'");
}

String _escapeXml(String s) {
  return s
      .replaceAll('&', '&amp;')
      .replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;')
      .replaceAll('"', '&quot;')
      .replaceAll("'", '&apos;');
}
