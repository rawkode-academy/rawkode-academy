import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';

/// Distraction-free RSS/Atom article reading view styled with Material You typography.
class ArticleReaderScreen extends StatefulWidget {
  const ArticleReaderScreen({
    super.key,
    required this.controller,
    required this.initialItem,
    this.followInbox = false,
  });

  final SoughController controller;
  final FeedItem initialItem;
  final bool followInbox;

  @override
  State<ArticleReaderScreen> createState() => _ArticleReaderScreenState();
}

class _ArticleReaderScreenState extends State<ArticleReaderScreen> {
  late FeedItem _item;
  FeedItemDetail? _detail;
  bool _loading = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    _item = widget.initialItem;
    _load();
  }

  Future<void> _load() async {
    try {
      final detail = await widget.controller.getItemDetail(_item.id);
      if (!mounted) return;
      setState(() {
        _detail = detail;
        _item = detail.summary;
        _loading = false;
      });
      if (!_item.isRead) {
        await widget.controller.markItemRead(_item.id, true);
        if (mounted) {
          setState(() {
            _item = _item.copyWith(isRead: true);
          });
        }
      }
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _error = e.toString();
        _loading = false;
      });
    }
  }

  Future<void> _toggleBookmark() async {
    final next = !_item.isBookmarked;
    await widget.controller.toggleBookmark(_item.id, next);
    if (!mounted) return;
    setState(() {
      _item = _item.copyWith(isBookmarked: next);
    });
  }

  Future<void> _toggleRead() async {
    final next = !_item.isRead;
    await widget.controller.markItemRead(_item.id, next);
    if (!mounted) return;
    setState(() {
      _item = _item.copyWith(isRead: next);
    });
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    final detail = _detail;
    final paragraphs = detail == null
        ? <String>[_item.summary]
        : splitReadableParagraphs(
            contentHtml: detail.contentHtml,
            contentText: detail.contentText,
            fallbackSummary: _item.summary,
          );

    return Scaffold(
      appBar: AppBar(
        title: Text(_item.feedTitle, maxLines: 1, overflow: TextOverflow.ellipsis),
        actions: <Widget>[
          ListenableBuilder(
            listenable: widget.controller,
            builder: (context, _) {
              final later = widget.controller.isLater(_item.id);
              return IconButton(
                tooltip: later ? 'Remove from Read Later' : 'Read Later',
                icon: Icon(later ? Icons.watch_later : Icons.watch_later_outlined),
                onPressed: () => widget.controller.readLater(_item.id, !later),
              );
            },
          ),
          IconButton(
            tooltip: _item.isBookmarked ? 'Remove bookmark' : 'Bookmark',
            onPressed: _toggleBookmark,
            icon: Icon(_item.isBookmarked ? Icons.bookmark : Icons.bookmark_border),
          ),
          IconButton(
            tooltip: _item.isRead ? 'Mark unread' : 'Mark read',
            onPressed: _toggleRead,
            icon: Icon(_item.isRead ? Icons.mark_email_unread_outlined : Icons.done),
          ),
          if (_item.link != null)
            IconButton(
              tooltip: 'Open original in browser',
              onPressed: () => widget.controller.bridge.openExternalUrl(_item.link!),
              icon: const Icon(Icons.open_in_new),
            ),
        ],
      ),
      bottomNavigationBar: widget.followInbox
          ? ListenableBuilder(
              listenable: widget.controller.articles,
              builder: (context, _) {
                final next = widget.controller.articles.items
                    .where((i) => i.id != _item.id && !i.isRead)
                    .firstOrNull;
                if (next == null || _loading || _error != null) return const SizedBox.shrink();
                return SafeArea(
                  child: ListTile(
                    title: const Text('Next unread'),
                    subtitle: Text(next.title, maxLines: 1, overflow: TextOverflow.ellipsis),
                    trailing: const Icon(Icons.arrow_forward),
                    onTap: () => Navigator.of(context).pushReplacement(
                      soughPageRoute<void>(
                        context,
                        (_) => ArticleReaderScreen(
                          controller: widget.controller,
                          initialItem: next,
                          followInbox: true,
                        ),
                        title: next.feedTitle,
                      ),
                    ),
                  ),
                );
              },
            )
          : null,
      body: SoughPage(
        maxWidth: SoughBreakpoints.detail,
        children: <Widget>[
          Wrap(
            spacing: SoughSpacing.xs,
            runSpacing: SoughSpacing.xs,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              SoughBadge(label: _item.feedTitle, tone: SoughBadgeTone.primary),
              Text(
                formatRelativeUnixSeconds(_item.publishedAt),
                style: textTheme.labelMedium?.copyWith(color: scheme.onSurfaceVariant),
              ),
              if (_item.author != null && _item.author!.isNotEmpty)
                Text(
                  '· ${_item.author}',
                  style: textTheme.labelMedium?.copyWith(color: scheme.onSurfaceVariant),
                ),
            ],
          ),
          const SizedBox(height: SoughSpacing.sm),
          SelectableText(
            _item.title,
            style: textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w700, height: 1.25),
          ),
          const SizedBox(height: SoughSpacing.md),
          Divider(color: context.soughColors.divider),
          const SizedBox(height: SoughSpacing.md),
          if (_loading)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: SoughSpacing.xl),
              child: Center(child: CircularProgressIndicator()),
            )
          else if (_error != null)
            SoughCallout.danger(message: _error!)
          else
            for (var i = 0; i < paragraphs.length; i++) ...<Widget>[
              SelectableText(
                paragraphs[i],
                style: textTheme.bodyLarge?.copyWith(
                  height: 1.65,
                  fontSize: 17,
                  color: scheme.onSurface,
                ),
              ),
              if (i < paragraphs.length - 1) const SizedBox(height: SoughSpacing.md),
            ],
          if (_item.link != null) ...<Widget>[
            const SizedBox(height: SoughSpacing.xl),
            OutlinedButton.icon(
              onPressed: () => widget.controller.bridge.openExternalUrl(_item.link!),
              icon: const Icon(Icons.open_in_new, size: 18),
              label: const Text('Read original webpage'),
            ),
          ],
          const SizedBox(height: SoughSpacing.xxl),
        ],
      ),
    );
  }
}
