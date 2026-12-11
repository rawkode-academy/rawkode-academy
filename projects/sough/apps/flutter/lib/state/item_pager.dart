import 'package:flutter/foundation.dart';

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';

/// Lazily loaded, paged view over `SoughBridge.listItems`.
///
/// Screens only ever hold the pages the user scrolled through, and mutations
/// (read, bookmark, played, download) patch rows in place instead of
/// re-querying the whole library.
class ItemPager extends ChangeNotifier {
  ItemPager({
    required this.bridge,
    required this._scope,
    this.pageSize = 40,
    this._unreadOnly = false,
  });

  final SoughBridge bridge;
  final int pageSize;

  ItemScope _scope;
  bool _unreadOnly;
  String? _feedId;
  String? _folderId;
  String _query = '';

  List<FeedItem> _items = const <FeedItem>[];
  bool _hasMore = true;
  bool _loading = false;
  bool _initialised = false;
  int _generation = 0;
  Object? _error;

  List<FeedItem> get items => _items;
  bool get hasMore => _hasMore;
  bool get loading => _loading;
  bool get initialised => _initialised;
  Object? get error => _error;
  ItemScope get scope => _scope;
  bool get unreadOnly => _unreadOnly;
  String? get feedId => _feedId;
  String? get folderId => _folderId;
  String get query => _query;

  /// Updates the query parameters and reloads when something changed.
  Future<void> configure({
    ItemScope? scope,
    bool? unreadOnly,
    String? feedId,
    bool clearFeed = false,
    String? folderId,
    bool clearFolder = false,
    String? query,
  }) {
    var changed = false;
    if (scope != null && scope != _scope) {
      _scope = scope;
      changed = true;
    }
    if (unreadOnly != null && unreadOnly != _unreadOnly) {
      _unreadOnly = unreadOnly;
      changed = true;
    }
    final nextFeed = clearFeed ? null : (feedId ?? _feedId);
    if (nextFeed != _feedId) {
      _feedId = nextFeed;
      changed = true;
    }
    final nextFolder = clearFolder ? null : (folderId ?? _folderId);
    if (nextFolder != _folderId) {
      _folderId = nextFolder;
      changed = true;
    }
    if (query != null && query != _query) {
      _query = query;
      changed = true;
    }
    if (!changed && _initialised) return Future<void>.value();
    return reload();
  }

  /// Loads the first page if nothing has been loaded yet.
  Future<void> ensureLoaded() => _initialised ? Future<void>.value() : reload();

  /// Discards loaded pages and fetches the first page again.
  Future<void> reload() async {
    final generation = ++_generation;
    _loading = true;
    _error = null;
    notifyListeners();
    try {
      final page = await _fetch(0);
      if (generation != _generation) return;
      _items = page;
      _hasMore = page.length >= pageSize;
      _initialised = true;
    } catch (e) {
      if (generation != _generation) return;
      _error = e;
      _initialised = true;
    } finally {
      if (generation == _generation) {
        _loading = false;
        notifyListeners();
      }
    }
  }

  /// Fetches the next page when more rows exist.
  Future<void> loadMore() async {
    if (_loading || !_hasMore || !_initialised) return;
    final generation = _generation;
    _loading = true;
    notifyListeners();
    try {
      final page = await _fetch(_items.length);
      if (generation != _generation) return;
      _items = <FeedItem>[..._items, ...page];
      _hasMore = page.length >= pageSize;
    } catch (e) {
      if (generation != _generation) return;
      _error = e;
      _hasMore = false;
    } finally {
      if (generation == _generation) {
        _loading = false;
        notifyListeners();
      }
    }
  }

  /// Applies [update] to the loaded row with [id] without re-querying.
  void patch(String id, FeedItem Function(FeedItem item) update) {
    final index = _items.indexWhere((e) => e.id == id);
    if (index < 0) return;
    final next = List<FeedItem>.of(_items);
    next[index] = update(next[index]);
    _items = next;
    notifyListeners();
  }

  /// Drops the loaded row with [id] (for example when un-bookmarking in Saved).
  void remove(String id) {
    if (!_items.any((e) => e.id == id)) return;
    _items = _items.where((e) => e.id != id).toList(growable: false);
    notifyListeners();
  }

  Future<List<FeedItem>> _fetch(int offset) => bridge.listItems(
        scope: _scope,
        feedId: _feedId,
        folderId: _folderId,
        query: _query.trim().isEmpty ? null : _query.trim(),
        unreadOnly: _unreadOnly,
        limit: pageSize,
        offset: offset,
      );
}
