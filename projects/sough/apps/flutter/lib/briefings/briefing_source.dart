import '../bridge/models.dart';
import '../state/sough_controller.dart';

class BriefingError implements Exception {
  const BriefingError(this.message, {this.carStatus = 'failed'});
  final String carStatus;
  final String message;
}

/// Freeze the actual source material before asking for permission to send it.
/// List rows can contain clipped summaries; fetch the local plain text instead.
class BriefingSource {
  const BriefingSource(this.articles, this.shortened);

  final List<String> articles;
  // Keep the legacy digest input byte-for-byte for car deduplication.
  String get text => "${articles.join('\n\n')}\n\n";
  int get count => articles.length;
  final int shortened;

  static Future<BriefingSource> collect(
    SoughController controller,
    String? folder,
  ) async {
    final ids = await controller.pendingIds(
      scope: ItemScope.articles,
      folderId: folder,
    );
    if (ids.isEmpty) {
      throw const BriefingError(
        'No unread articles in this selection.',
        carStatus: 'empty',
      );
    }

    // A local request budget, not an ElevenLabs guarantee. Share it fairly
    // instead of sending only the first page or dropping the oldest stories.
    const sourceBudget = 100000;
    const minimumPerArticle = 128;
    final perArticle = sourceBudget ~/ ids.length;
    if (perArticle < minimumPerArticle) {
      throw const BriefingError(
        'Too many articles for one briefing. Select a smaller folder.',
        carStatus: 'large',
      );
    }
    final source = <String>[];
    final links = RegExp(r'https?://\S+', caseSensitive: false);
    var shortened = 0;
    for (final id in ids) {
      final detail = await controller.getItemDetail(id);
      final item = detail.summary;
      if (item.isRead || !controller.isArticle(item)) {
        throw const BriefingError(
          'Your unread selection changed. Please try again.',
        );
      }
      final body = detail.contentText.trim();
      final raw = '${item.title}\n${body.isEmpty ? item.summary : body}';
      // Do not forward signed feed or article URLs in the source text.
      final text = raw.replaceAll(links, '[link]').trim();
      if (text.isEmpty) {
        throw const BriefingError(
          'An article has no cached text. Refresh your feeds first.',
        );
      }
      if (text.length > perArticle - 3) {
        shortened++;
        final end = perArticle - 4;
        final cut = text.codeUnitAt(end - 1);
        source.add(
          text.substring(0, cut >= 0xd800 && cut <= 0xdbff ? end - 1 : end),
        );
        source.last += '…';
      } else {
        source.add(text);
      }
    }
    return BriefingSource(List.unmodifiable(source), shortened);
  }
}

enum Hosts { one, two }
