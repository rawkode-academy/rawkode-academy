import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../bridge/opml_dart.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';

typedef _Source = ({String name, String description, String url});

const _catalog = <String, List<_Source>>{
  'Cloud native': [
    (
      name: 'Kubernetes Blog',
      description:
          'Project announcements, release features and technical write-ups.',
      url: 'https://kubernetes.io/feed.xml',
    ),
    (
      name: 'CNCF Blog',
      description:
          'Announcements and engineering stories from the wider ecosystem.',
      url: 'https://www.cncf.io/feed/',
    ),
  ],
  'Linux internals': [
    (
      name: 'LWN.net',
      description: 'Kernel development and Linux systems reporting. Some stories are paywalled.',
      url: 'https://lwn.net/headlines/rss',
    ),
    (
      name: 'Linux kernel releases',
      description: 'New kernel versions direct from kernel.org.',
      url: 'https://www.kernel.org/feeds/kdist.xml',
    ),
  ],
  'Upstream releases': [
    (
      name: 'Kubernetes releases',
      description: 'Upstream release notes, including prereleases.',
      url: 'https://github.com/kubernetes/kubernetes/releases.atom',
    ),
    (
      name: 'Cilium releases',
      description: 'Networking and eBPF release notes, including prereleases.',
      url: 'https://github.com/cilium/cilium/releases.atom',
    ),
    (
      name: 'containerd releases',
      description: 'Container runtime release notes, including prereleases.',
      url: 'https://github.com/containerd/containerd/releases.atom',
    ),
    (
      name: 'runc releases',
      description: 'OCI runtime release notes, including prereleases.',
      url: 'https://github.com/opencontainers/runc/releases.atom',
    ),
  ],
};

bool _isSubscribed(SoughController controller, _Source source) => controller
    .subscriptions
    .any((sub) => canonicalizeFeedUrlDart(sub.feedUrl) == source.url);

/// Suggested RSS and Atom sources. Nothing is fetched until a source is opened.
class DiscoverFeedsScreen extends StatelessWidget {
  const DiscoverFeedsScreen({
    super.key,
    required this.controller,
    required this.onAddFeed,
  });

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('Discover feeds')),
    body: SafeArea(
      child: ListenableBuilder(
        listenable: controller,
        builder: (context, _) => SoughPage(
          children: [
            const Text(
              'Browse a starter list of cloud-native and Linux sources.',
            ),
            Align(
              alignment: Alignment.centerLeft,
              child: TextButton.icon(
                onPressed: onAddFeed,
                icon: const Icon(Icons.add),
                label: const Text('Add a feed by URL'),
              ),
            ),
            for (final category in _catalog.entries) ...[
              const SizedBox(height: SoughSpacing.lg),
              Text(category.key, style: Theme.of(context).textTheme.titleLarge),
              for (final source in category.value)
                ListTile(
                  contentPadding: EdgeInsets.zero,
                  title: Text(source.name),
                  subtitle: Text(source.description),
                  trailing: _isSubscribed(controller, source)
                      ? const Icon(
                          Icons.check_circle_outline,
                          semanticLabel: 'Subscribed',
                        )
                      : const Icon(Icons.chevron_right),
                  onTap: () => Navigator.of(context).push(
                    soughPageRoute<void>(
                      context,
                      (_) => _SourcePreview(
                        controller: controller,
                        source: source,
                      ),
                      title: source.name,
                    ),
                  ),
                ),
            ],
          ],
        ),
      ),
    ),
  );
}

class _SourcePreview extends StatefulWidget {
  const _SourcePreview({required this.controller, required this.source});

  final SoughController controller;
  final _Source source;

  @override
  State<_SourcePreview> createState() => _SourcePreviewState();
}

class _SourcePreviewState extends State<_SourcePreview> {
  List<FeedPreviewStory>? _stories;
  bool _previewFailed = false;
  bool _subscribing = false;
  bool _subscriptionFailed = false;

  @override
  void initState() {
    super.initState();
    unawaited(_loadPreview());
  }

  Future<void> _loadPreview() async {
    setState(() {
      _stories = null;
      _previewFailed = false;
    });
    try {
      final stories = await widget.controller.bridge.previewFeed(
        widget.source.url,
      );
      if (mounted) setState(() => _stories = stories);
    } catch (_) {
      if (mounted) setState(() => _previewFailed = true);
    }
  }

  Future<void> _subscribe() async {
    final controller = widget.controller;
    if (_subscribing || _isSubscribed(controller, widget.source)) return;
    setState(() {
      _subscribing = true;
      _subscriptionFailed = false;
    });
    final result = await controller.subscribeFeed(widget.source.url);
    if (!mounted) return;
    setState(() {
      _subscribing = false;
      _subscriptionFailed = result == null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final stories = _stories;
    final source = widget.source;
    return Scaffold(
      appBar: AppBar(title: Text(source.name)),
      body: SafeArea(
        child: SoughPage(
          children: [
            Text(source.description),
            const SizedBox(height: SoughSpacing.md),
            ListenableBuilder(
              listenable: widget.controller,
              builder: (context, _) {
                if (_isSubscribed(widget.controller, source)) {
                  return const Text('Subscribed');
                }
                return FilledButton.icon(
                  onPressed: stories != null && !_subscribing
                      ? _subscribe
                      : null,
                  icon: const Icon(Icons.add),
                  label: Text(_subscribing ? 'Subscribing…' : 'Subscribe'),
                );
              },
            ),
            if (_subscriptionFailed)
              const Text('Couldn’t subscribe. Try again.'),
            const SizedBox(height: SoughSpacing.lg),
            Text(
              'Recent stories',
              style: Theme.of(context).textTheme.titleLarge,
            ),
            if (_previewFailed) ...[
              const SizedBox(height: SoughSpacing.sm),
              const Text(
                kIsWeb
                    ? 'Couldn’t load this feed. Some publishers only allow previews in the Android app.'
                    : 'Couldn’t load this feed. Check your connection and try again.',
              ),
              if (kIsWeb)
                TextButton(
                  onPressed: () =>
                      widget.controller.bridge.openExternalUrl(source.url),
                  child: const Text('Open feed in browser'),
                ),
              TextButton(
                onPressed: _loadPreview,
                child: const Text('Retry preview'),
              ),
            ] else if (stories == null)
              const Padding(
                padding: EdgeInsets.all(SoughSpacing.md),
                child: Center(
                  child: CircularProgressIndicator(
                    semanticsLabel: 'Loading preview',
                  ),
                ),
              )
            else if (stories.isEmpty)
              const Padding(
                padding: EdgeInsets.only(top: SoughSpacing.sm),
                child: Text('No recent stories were returned.'),
              )
            else
              for (final story in stories)
                _StoryTile(story: story, controller: widget.controller),
          ],
        ),
      ),
    );
  }
}

class _StoryTile extends StatelessWidget {
  const _StoryTile({required this.story, required this.controller});

  final FeedPreviewStory story;
  final SoughController controller;

  @override
  Widget build(BuildContext context) {
    final uri = Uri.tryParse(story.link ?? '');
    final openable =
        uri != null &&
        (uri.scheme == 'https' || uri.scheme == 'http') &&
        uri.host.isNotEmpty &&
        uri.userInfo.isEmpty;
    return ListTile(
      contentPadding: EdgeInsets.zero,
      title: Text(story.title),
      subtitle: story.publishedAt > 0 && story.publishedAt <= 8640000000000
          ? Text(
              MaterialLocalizations.of(context).formatMediumDate(
                DateTime.fromMillisecondsSinceEpoch(story.publishedAt * 1000),
              ),
            )
          : null,
      trailing: openable
          ? const Icon(Icons.open_in_new, semanticLabel: 'Open story')
          : null,
      onTap: openable
          ? () => controller.bridge.openExternalUrl(uri.toString())
          : null,
    );
  }
}
