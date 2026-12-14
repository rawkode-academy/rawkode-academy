import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

/// Extracts a clean public hostname (without `www.`) from [urls], skipping
/// private/loopback/local-network targets so external favicon requests are
/// never issued for private infrastructure.
String? extractPrimaryDomain(Iterable<String> urls) {
  for (final raw in urls) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) continue;

    Uri? uri = Uri.tryParse(trimmed);
    if (uri == null || !uri.hasScheme) {
      if (trimmed.contains('://') || trimmed.contains(' ')) continue;
      uri = Uri.tryParse('https://$trimmed');
    } else {
      final scheme = uri.scheme.toLowerCase();
      if (scheme != 'http' && scheme != 'https') {
        continue;
      }
    }
    if (uri == null) continue;

    var host = uri.host.trim().toLowerCase();
    if (host.isEmpty) continue;
    if (host.startsWith('www.') && host.length > 4) {
      host = host.substring(4);
    }

    if (!_isPublicHostname(host)) continue;
    return host;
  }
  return null;
}

bool _isPublicHostname(String host) {
  if (host == 'localhost' ||
      host.endsWith('.localhost') ||
      host.endsWith('.local') ||
      host.endsWith('.internal') ||
      host.endsWith('.lan') ||
      host.endsWith('.home') ||
      host.endsWith('.arpa') ||
      host.endsWith('.onion')) {
    return false;
  }
  if (host.contains(':') || !host.contains('.')) {
    return false;
  }
  final ipv4 = RegExp(r'^\d{1,3}(\.\d{1,3}){3}$');
  if (ipv4.hasMatch(host)) {
    return false;
  }
  final labels = host.split('.');
  if (labels.length < 2) return false;
  final tld = labels.last;
  if (tld.length < 2 || RegExp(r'^\d+$').hasMatch(tld)) {
    return false;
  }
  final validHost = RegExp(r'^[a-z0-9.-]+$');
  return validHost.hasMatch(host);
}

/// Adaptive rounded item emblem showing a website favicon (on native platforms
/// when enabled), a deterministic brand-tinted domain monogram fallback, or a
/// clean CUE category icon medallion.
class DernItemIcon extends StatelessWidget {
  const DernItemIcon({
    super.key,
    required this.kind,
    required this.name,
    this.urls = const <String>[],
    this.showWebsiteIcons = false,
    this.size = 40,
    this.borderRadius = 10,
    this.disableNetworkForTest,
  });

  final String kind;
  final String name;
  final List<String> urls;
  final bool showWebsiteIcons;
  final double size;
  final double borderRadius;
  final bool? disableNetworkForTest;

  static bool isWidgetTestEnvironment() =>
      WidgetsBinding.instance.runtimeType.toString().contains('Test');

  @override
  Widget build(BuildContext context) {
    final domain = showWebsiteIcons ? extractPrimaryDomain(urls) : null;
    final disableNetwork =
        disableNetworkForTest ?? (kIsWeb || isWidgetTestEnvironment());

    final Widget content;
    if (domain != null && showWebsiteIcons) {
      final monogram = _DomainMonogramBadge(
        domain: domain,
        size: size,
        borderRadius: borderRadius,
      );
      if (disableNetwork) {
        content = monogram;
      } else {
        content = _NetworkFaviconBadge(
          domain: domain,
          size: size,
          borderRadius: borderRadius,
          fallback: monogram,
        );
      }
    } else {
      content = _CategoryMedallion(
        kind: kind,
        size: size,
        borderRadius: borderRadius,
      );
    }

    return Semantics(
      image: true,
      label: domain != null ? '$name ($domain)' : name,
      child: SizedBox(
        width: size,
        height: size,
        child: content,
      ),
    );
  }

  /// Resolves the canonical Material icon for any CUE item type.
  static IconData iconForKind(String kind) => switch (kind) {
        '#Login' => Icons.key_outlined,
        '#Secret' => Icons.lock_outline,
        '#Note' => Icons.sticky_note_2_outlined,
        '#Env' => Icons.terminal_outlined,
        '#ApiKey' => Icons.vpn_key_outlined,
        '#Database' => Icons.storage_outlined,
        '#SshKey' => Icons.code_outlined,
        '#CreditCard' => Icons.credit_card_outlined,
        '#Passport' => Icons.badge_outlined,
        '#DrivingLicence' => Icons.directions_car_outlined,
        '#Passkey' => Icons.fingerprint_outlined,
        '#BankAccount' => Icons.account_balance_outlined,
        '#CryptoWallet' => Icons.account_balance_wallet_outlined,
        '#SoftwareLicense' => Icons.verified_outlined,
        '#Identity' => Icons.contact_page_outlined,
        '#Server' => Icons.dns_outlined,
        '#WirelessRouter' => Icons.wifi_outlined,
        '#MedicalRecord' => Icons.medical_information_outlined,
        '#Membership' => Icons.card_membership_outlined,
        '#Document' => Icons.description_outlined,
        _ => Icons.lock_outline,
      };
}

class _NetworkFaviconBadge extends StatelessWidget {
  const _NetworkFaviconBadge({
    required this.domain,
    required this.size,
    required this.borderRadius,
    required this.fallback,
  });

  final String domain;
  final double size;
  final double borderRadius;
  final Widget fallback;

  @override
  Widget build(BuildContext context) {
    // Only Google's favicon service is contacted, never the item's own host:
    // item URLs can come from other members of a shared vault, and a direct
    // fetch would let them see this device's IP address or point it at hosts
    // on its local network.
    final s2Url =
        'https://www.google.com/s2/favicons?domain=${Uri.encodeQueryComponent(domain)}&sz=128';
    final scheme = Theme.of(context).colorScheme;

    return ClipRRect(
      borderRadius: BorderRadius.circular(borderRadius),
      child: Container(
        width: size,
        height: size,
        decoration: BoxDecoration(
          color: scheme.surfaceContainerHighest.withValues(alpha: 0.45),
          borderRadius: BorderRadius.circular(borderRadius),
          border: Border.all(color: scheme.outlineVariant.withValues(alpha: 0.6)),
        ),
        padding: EdgeInsets.all(size * 0.14),
        child: Image.network(
          s2Url,
          fit: BoxFit.contain,
          filterQuality: FilterQuality.medium,
          errorBuilder: (context, _, _) => fallback,
        ),
      ),
    );
  }
}

class _DomainMonogramBadge extends StatelessWidget {
  const _DomainMonogramBadge({
    required this.domain,
    required this.size,
    required this.borderRadius,
  });

  final String domain;
  final double size;
  final double borderRadius;

  @override
  Widget build(BuildContext context) {
    final hue = (_stableHash(domain) % 360).toDouble();
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = HSLColor.fromAHSL(
      1.0,
      hue,
      isDark ? 0.42 : 0.56,
      isDark ? 0.28 : 0.88,
    ).toColor();
    final fg = HSLColor.fromAHSL(
      1.0,
      hue,
      isDark ? 0.65 : 0.72,
      isDark ? 0.88 : 0.24,
    ).toColor();

    final letter = domain.isNotEmpty ? domain[0].toUpperCase() : '?';

    return DecoratedBox(
      key: ValueKey<String>('dern_domain_monogram_$domain'),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(borderRadius),
        border: Border.all(color: fg.withValues(alpha: 0.22)),
      ),
      child: Center(
        child: Text(
          letter,
          style: TextStyle(
            color: fg,
            fontSize: size * 0.44,
            fontWeight: FontWeight.w700,
            height: 1.0,
          ),
        ),
      ),
    );
  }

  static int _stableHash(String input) {
    var hash = 2166136261;
    for (final code in input.codeUnits) {
      hash ^= code;
      hash = (hash * 16777619) & 0x7FFFFFFF;
    }
    return hash;
  }
}

class _CategoryMedallion extends StatelessWidget {
  const _CategoryMedallion({
    required this.kind,
    required this.size,
    required this.borderRadius,
  });

  final String kind;
  final double size;
  final double borderRadius;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final (bg, fg) = switch (kind) {
      '#Login' || '#Passkey' => (
          scheme.primaryContainer,
          scheme.onPrimaryContainer,
        ),
      '#Identity' => (
          scheme.tertiaryContainer,
          scheme.onTertiaryContainer,
        ),
      '#SshKey' || '#ApiKey' || '#Server' || '#Database' || '#Env' => (
          scheme.secondaryContainer,
          scheme.onSecondaryContainer,
        ),
      '#CreditCard' || '#BankAccount' || '#CryptoWallet' => (
          scheme.primaryContainer.withValues(alpha: 0.78),
          scheme.onPrimaryContainer,
        ),
      _ => (
          scheme.surfaceContainerHighest,
          scheme.onSurfaceVariant,
        ),
    };

    return DecoratedBox(
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(borderRadius),
      ),
      child: Center(
        child: Icon(
          DernItemIcon.iconForKind(kind),
          size: size * 0.52,
          color: fg,
        ),
      ),
    );
  }
}
