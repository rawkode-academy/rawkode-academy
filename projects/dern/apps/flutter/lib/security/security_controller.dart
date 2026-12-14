import 'dart:async';
import 'dart:convert';

import 'package:crypto/crypto.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// Abstraction over platform clipboard so tests and native platforms can plug in
/// hardware/OS-level sensitive flags (`EXTRA_IS_SENSITIVE`, `UIPasteboard.localOnly`).
abstract class ClipboardPort {
  Future<void> copy(String text, {required bool sensitive, required int ttlSeconds});
  Future<String?> readPlainText();
  Future<void> clear();
}

/// Default Flutter [Clipboard] implementation (falls back cleanly when no native
/// bridge override is attached).
class FlutterClipboardPort implements ClipboardPort {
  const FlutterClipboardPort();

  @override
  Future<void> copy(String text, {required bool sensitive, required int ttlSeconds}) async {
    await Clipboard.setData(ClipboardData(text: text));
  }

  @override
  Future<String?> readPlainText() async {
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    return data?.text;
  }

  @override
  Future<void> clear() async {
    await Clipboard.setData(const ClipboardData(text: ''));
  }
}

/// Controls privacy shield obscuring, configurable idle auto-lock, and
/// 60-second automatic clipboard clearing.
class SecurityController extends ChangeNotifier {
  SecurityController({
    ClipboardPort? clipboard,
    DateTime Function()? clock,
    int? idleTtlSeconds,
    int? clipboardClearSeconds,
  })  : _clipboard = clipboard ?? const FlutterClipboardPort(),
        _clock = clock ?? DateTime.now,
        _idleTtlSeconds = idleTtlSeconds ?? 300,
        _clipboardClearSeconds = clipboardClearSeconds ?? 60;

  ClipboardPort _clipboard;
  final DateTime Function() _clock;
  final int _clipboardClearSeconds;

  int _idleTtlSeconds;
  bool _isUnlocked = false;
  bool _isObscured = false;
  DateTime? _lastActivityAt;
  DateTime? _backgroundedAt;

  List<int>? _sensitiveClipboardDigest;
  DateTime? _clipboardClearDeadline;
  Timer? _idleTimer;
  Timer? _clipboardTimer;
  VoidCallback? onAutoLockTriggered;

  bool get isUnlocked => _isUnlocked;
  bool get isObscured => _isObscured && _isUnlocked;
  int get idleTtlSeconds => _idleTtlSeconds;
  int get clipboardClearSeconds => _clipboardClearSeconds;

  bool get hasPendingClipboardSecret => _sensitiveClipboardDigest != null;

  int get clipboardRemainingSeconds {
    final deadline = _clipboardClearDeadline;
    if (deadline == null) return 0;
    final diff = deadline.difference(_clock()).inSeconds;
    return diff > 0 ? diff : 0;
  }

  void attachClipboardPort(ClipboardPort port) {
    _clipboard = port;
  }

  void setIdleTtlSeconds(int seconds) {
    _idleTtlSeconds = seconds.clamp(30, 3600);
    if (_isUnlocked) {
      _resetIdleTimer();
    }
    notifyListeners();
  }

  void markUnlocked() {
    _isUnlocked = true;
    _lastActivityAt = _clock();
    _backgroundedAt = null;
    _resetIdleTimer();
    notifyListeners();
  }

  void recordActivity() {
    if (!_isUnlocked) return;
    _lastActivityAt = _clock();
    _resetIdleTimer();
  }

  Future<void> markLocked() async {
    _isUnlocked = false;
    _isObscured = false;
    _lastActivityAt = null;
    _backgroundedAt = null;
    _idleTimer?.cancel();
    _idleTimer = null;
    await clearClipboardIfSensitive();
    notifyListeners();
  }

  /// Handles Flutter [AppLifecycleState] transitions: immediately obscures
  /// visible secrets when leaving foreground and enforces idle/background timeout.
  Future<void> handleLifecycleChange(AppLifecycleState state) async {
    switch (state) {
      case AppLifecycleState.inactive:
      case AppLifecycleState.paused:
      case AppLifecycleState.hidden:
      case AppLifecycleState.detached:
        _isObscured = true;
        _backgroundedAt ??= _clock();
        notifyListeners();
      case AppLifecycleState.resumed:
        _isObscured = false;
        await checkTimers();
        notifyListeners();
    }
  }

  /// Evaluates both idle auto-lock and 60s clipboard deadline (useful on resume
  /// or deterministic clock-injected unit tests).
  Future<void> checkTimers() async {
    final now = _clock();
    if (_clipboardClearDeadline != null && !now.isBefore(_clipboardClearDeadline!)) {
      await clearClipboardIfSensitive();
    }
    if (_isUnlocked) {
      // Idle time runs from the last user activity, which is never later than
      // the moment the app was backgrounded; time spent idle before leaving
      // the foreground counts towards the deadline.
      final reference = _earlierOf(_lastActivityAt, _backgroundedAt);
      _backgroundedAt = null;
      if (reference == null) {
        _resetIdleTimer();
        return;
      }
      final idle = now.difference(reference);
      final ttl = Duration(seconds: _idleTtlSeconds);
      if (idle >= ttl) {
        await markLocked();
        onAutoLockTriggered?.call();
        return;
      }
      // Keep the original deadline instead of granting a fresh full TTL.
      _resetIdleTimer(idle.isNegative ? ttl : ttl - idle);
    }
  }

  static DateTime? _earlierOf(DateTime? first, DateTime? second) {
    if (first == null) return second;
    if (second == null) return first;
    return first.isBefore(second) ? first : second;
  }

  /// Copies [value] to the clipboard; when [sensitive] is true, schedules
  /// automatic wipe after [_clipboardClearSeconds] (60s) and tracks its SHA-256
  /// digest so non-Dern clipboard changes are respected.
  Future<void> copyToClipboard(String value, {required bool sensitive}) async {
    await _clipboard.copy(
      value,
      sensitive: sensitive,
      ttlSeconds: _clipboardClearSeconds,
    );
    if (!sensitive) return;

    _sensitiveClipboardDigest = sha256.convert(utf8.encode(value)).bytes;
    _clipboardClearDeadline = _clock().add(Duration(seconds: _clipboardClearSeconds));
    _clipboardTimer?.cancel();
    _clipboardTimer = Timer(Duration(seconds: _clipboardClearSeconds), () {
      unawaited(clearClipboardIfSensitive());
    });
    notifyListeners();
  }

  /// Immediately clears the clipboard if Dern placed a pending sensitive secret.
  Future<void> clearClipboardIfSensitive() async {
    final expected = _sensitiveClipboardDigest;
    if (expected == null) return;

    _sensitiveClipboardDigest = null;
    _clipboardClearDeadline = null;
    _clipboardTimer?.cancel();
    _clipboardTimer = null;

    final current = await _clipboard.readPlainText();
    if (current == null || _constantTimeEquals(sha256.convert(utf8.encode(current)).bytes, expected)) {
      await _clipboard.clear();
    }
    notifyListeners();
  }

  void _resetIdleTimer([Duration? remaining]) {
    _idleTimer?.cancel();
    _idleTimer = Timer(remaining ?? Duration(seconds: _idleTtlSeconds), () async {
      await markLocked();
      onAutoLockTriggered?.call();
    });
  }

  static bool _constantTimeEquals(List<int> a, List<int> b) {
    if (a.length != b.length) return false;
    var diff = 0;
    for (var i = 0; i < a.length; i++) {
      diff |= a[i] ^ b[i];
    }
    return diff == 0;
  }

  @override
  void dispose() {
    _idleTimer?.cancel();
    _clipboardTimer?.cancel();
    super.dispose();
  }
}
