import 'package:flutter/material.dart';

export 'mobile_wallpaper_preview.dart';

/// Design tokens calibrated to NetEase UU Remote's mobile visual language:
/// cool light slate-white shell for device browsing, pure white flat cards,
/// vivid cobalt accents, and a dark frosted overlay during remote sessions.
@immutable
class MobileUUColors {
  final Brightness brightness;
  final Color scaffoldBg;
  final Color cardBg;
  final Color heroFooterBg;
  final Color pillMuted;
  final Color navBarBg;
  final Color divider;
  final Color textPrimary;
  final Color textSecondary;
  final Color textTertiary;
  final Color searchBg;
  final Color offlineVeil;

  const MobileUUColors({
    required this.brightness,
    required this.scaffoldBg,
    required this.cardBg,
    required this.heroFooterBg,
    required this.pillMuted,
    required this.navBarBg,
    required this.divider,
    required this.textPrimary,
    required this.textSecondary,
    required this.textTertiary,
    required this.searchBg,
    required this.offlineVeil,
  });

  static const Color accent = Color(0xFF3587FE);
  static const Color accentSoft = Color(0x1A3587FE);
  static const Color accentRemote = Color(0xFF3A7BFC);
  static const Color onlineGreen = Color(0xFF32DC36);
  static const Color onlinePillBg = Color(0xB818181A);
  static const Color onlinePillSolid = Color(0xFF18181A);
  static const Color danger = Color(0xFFF05252);
  static const Color dangerSoft = Color(0x26F05252);

  // Situational dark frosted palette used in remote control sessions.
  static const Color remoteDockBg = Color(0xFF000000);
  static const Color remoteDrawerBg = Color(0xE8252932);
  static const Color remoteCardBg = Color(0xDE353944);
  static const Color remoteTileBg = Color(0xD94B4F5A);
  static const Color remoteSegmentTrack = Color(0xFF23262E);
  static const Color remoteBorder = Color(0x24FFFFFF);
  static const Color remoteTextMuted = Color(0xFFA7ACB8);
  static const Color remoteKeyBarBg = Color(0xEB23262E);
  static const Color remoteKeyBg = Color(0xFF3A3F4B);

  static const MobileUUColors light = MobileUUColors(
    brightness: Brightness.light,
    scaffoldBg: Color(0xFFF1F5F8),
    cardBg: Color(0xFFFFFFFF),
    heroFooterBg: Color(0xFFF3F6FB),
    pillMuted: Color(0xFFE5EAEE),
    navBarBg: Color(0xFFF6F9FB),
    divider: Color(0xFFE4E9EE),
    textPrimary: Color(0xFF18181A),
    textSecondary: Color(0xFF60646C),
    textTertiary: Color(0xFF8D9195),
    searchBg: Color(0xFFFFFFFF),
    offlineVeil: Color(0x8CF4F6F9),
  );

  static const MobileUUColors dark = MobileUUColors(
    brightness: Brightness.dark,
    scaffoldBg: Color(0xFF12141A),
    cardBg: Color(0xFF1C1F27),
    heroFooterBg: Color(0xFF232732),
    pillMuted: Color(0xFF272B36),
    navBarBg: Color(0xFF161820),
    divider: Color(0xFF262A35),
    textPrimary: Color(0xFFF2F4F8),
    textSecondary: Color(0xFF9BA1AE),
    textTertiary: Color(0xFF707785),
    searchBg: Color(0xFF1C1F27),
    offlineVeil: Color(0x8812141A),
  );

  bool get isDark => brightness == Brightness.dark;

  static MobileUUColors of(BuildContext context) {
    return Theme.of(context).brightness == Brightness.dark ? dark : light;
  }
}

/// Returns Chinese or English copy for mobile-specific UI labels that do not
/// have dedicated entries in `src/lang/template.rs`.
String mobileLocaleText(
  BuildContext context, {
  required String en,
  required String zh,
  String? localeOverride,
}) {
  final code = (localeOverride ??
          Localizations.maybeLocaleOf(context)?.languageCode ??
          WidgetsBinding.instance.platformDispatcher.locale.languageCode)
      .toLowerCase();
  if (code.startsWith('zh') || code.startsWith('cn')) {
    return zh;
  }
  return en;
}

/// Normalized OS kind used for visual accents and wallpaper presets.
enum MobilePeerOs { windows, macos, linux, android, unknown }

MobilePeerOs mobileDetectPeerOs(String platform) {
  final p = platform.trim().toLowerCase();
  if (p.contains('win')) return MobilePeerOs.windows;
  if (p.contains('mac') || p.contains('darwin')) return MobilePeerOs.macos;
  if (p.contains('linux') || p.contains('ubuntu') || p.contains('debian')) {
    return MobilePeerOs.linux;
  }
  if (p.contains('android')) return MobilePeerOs.android;
  return MobilePeerOs.unknown;
}

IconData mobilePeerOsIcon(String platform) {
  switch (mobileDetectPeerOs(platform)) {
    case MobilePeerOs.windows:
      return Icons.window_rounded;
    case MobilePeerOs.macos:
      return Icons.laptop_mac_rounded;
    case MobilePeerOs.linux:
      return Icons.terminal_rounded;
    case MobilePeerOs.android:
      return Icons.phone_android_rounded;
    case MobilePeerOs.unknown:
      return Icons.desktop_windows_rounded;
  }
}

String mobilePeerOsShortLabel(String platform) {
  switch (mobileDetectPeerOs(platform)) {
    case MobilePeerOs.windows:
      return 'Windows';
    case MobilePeerOs.macos:
      return 'macOS';
    case MobilePeerOs.linux:
      return 'Linux';
    case MobilePeerOs.android:
      return 'Android';
    case MobilePeerOs.unknown:
      return platform.isEmpty ? 'Desktop' : platform;
  }
}

/// Compact dark pill with a vivid green dot, matching UU Remote's online badge.
class MobileOnlinePill extends StatelessWidget {
  final String label;
  final bool solid;

  const MobileOnlinePill({
    super.key,
    required this.label,
    this.solid = false,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
      decoration: BoxDecoration(
        color: solid
            ? MobileUUColors.onlinePillSolid
            : MobileUUColors.onlinePillBg,
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            width: 6,
            height: 6,
            decoration: const BoxDecoration(
              color: MobileUUColors.onlineGreen,
              shape: BoxShape.circle,
            ),
          ),
          const SizedBox(width: 4),
          Text(
            label,
            style: const TextStyle(
              color: Colors.white,
              fontSize: 11,
              fontWeight: FontWeight.w600,
              height: 1.1,
            ),
          ),
        ],
      ),
    );
  }
}

/// Signature blue rounded square OS badge used inside device cards.
class MobilePlatformBadge extends StatelessWidget {
  final String platform;
  final bool muted;
  final double size;

  const MobilePlatformBadge({
    super.key,
    required this.platform,
    this.muted = false,
    this.size = 18,
  });

  @override
  Widget build(BuildContext context) {
    final bg = muted ? const Color(0x663587FE) : MobileUUColors.accent;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(size * 0.28),
      ),
      alignment: Alignment.center,
      child: Icon(
        mobilePeerOsIcon(platform),
        size: size * 0.68,
        color: Colors.white,
      ),
    );
  }
}

/// Lightweight 2-option segmented switch replacing `toggle_switch` for
/// Flutter 3.50+ compatibility without external dependency breakage.
class MobileSegmentedSwitch extends StatelessWidget {
  final int selectedIndex;
  final List<String> labels;
  final List<IconData> icons;
  final Color activeBgColor;
  final Color activeFgColor;
  final Color inactiveBgColor;
  final Color inactiveFgColor;
  final double minWidth;
  final double fontSize;
  final double iconSize;
  final ValueChanged<int> onToggle;

  const MobileSegmentedSwitch({
    super.key,
    required this.selectedIndex,
    required this.labels,
    required this.icons,
    required this.activeBgColor,
    this.activeFgColor = Colors.white,
    required this.inactiveBgColor,
    required this.inactiveFgColor,
    this.minWidth = 100,
    this.fontSize = 15,
    this.iconSize = 18,
    required this.onToggle,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      decoration: BoxDecoration(
        color: inactiveBgColor,
        borderRadius: BorderRadius.circular(8),
      ),
      clipBehavior: Clip.antiAlias,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: List.generate(labels.length, (i) {
          final active = i == selectedIndex;
          final fg = active ? activeFgColor : inactiveFgColor;
          return Material(
            color: active ? activeBgColor : Colors.transparent,
            child: InkWell(
              onTap: () => onToggle(i),
              child: ConstrainedBox(
                constraints: BoxConstraints(minWidth: minWidth, minHeight: 38),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 10),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      if (i < icons.length) ...[
                        Icon(icons[i], size: iconSize, color: fg),
                        const SizedBox(width: 6),
                      ],
                      Text(
                        labels[i],
                        style: TextStyle(
                          color: fg,
                          fontSize: fontSize,
                          fontWeight:
                              active ? FontWeight.w600 : FontWeight.w500,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
        }),
      ),
    );
  }
}
