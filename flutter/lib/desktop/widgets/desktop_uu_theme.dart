import 'package:flutter/material.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_uu_theme.dart';

/// Desktop UU palette extending [MobileUUColors] with desktop-only chrome tokens.
@immutable
class DesktopUUColors {
  final MobileUUColors base;
  final Color shellBg;
  final Color sheetBg;
  final Color sidebarActiveBg;
  final Color sidebarHoverBg;
  final Color cardBorder;

  const DesktopUUColors({
    required this.base,
    required this.shellBg,
    required this.sheetBg,
    required this.sidebarActiveBg,
    required this.sidebarHoverBg,
    required this.cardBorder,
  });

  static const Color accent = MobileUUColors.accent;
  static const Color accentBar = Color(0xFF4577DA);
  static const Color accentSoft = MobileUUColors.accentSoft;
  static const Color onlineGreen = Color(0xFF43DA45);
  static const Color offlineBadge = Color(0xFFA7ACB4);
  static const Color danger = Color(0xFFE54D4D);
  static const Color warningBgLight = Color(0xFFFFF6E5);
  static const Color warningBgDark = Color(0xFF2B251B);
  static const Color warningAccent = Color(0xFFD9820B);

  static const DesktopUUColors light = DesktopUUColors(
    base: MobileUUColors.light,
    shellBg: Color(0xFFEEF2F5),
    sheetBg: Color(0xFFF9FBFC),
    sidebarActiveBg: Color(0xFFE0E5EA),
    sidebarHoverBg: Color(0xFFE7ECF0),
    cardBorder: Color(0xFFE8EDF2),
  );

  static const DesktopUUColors dark = DesktopUUColors(
    base: MobileUUColors.dark,
    shellBg: Color(0xFF14171E),
    sheetBg: Color(0xFF1A1D25),
    sidebarActiveBg: Color(0xFF282E3D),
    sidebarHoverBg: Color(0xFF202532),
    cardBorder: Color(0xFF2D3240),
  );

  bool get isDark => base.isDark;
  Color get cardBg => base.cardBg;
  Color get heroFooterBg => base.heroFooterBg;
  Color get pillMuted => base.pillMuted;
  Color get divider => base.divider;
  Color get textPrimary => base.textPrimary;
  Color get textSecondary => base.textSecondary;
  Color get textTertiary => base.textTertiary;
  Color get inputBg => base.searchBg;

  static DesktopUUColors of(BuildContext context) {
    return Theme.of(context).brightness == Brightness.dark ? dark : light;
  }
}

/// Sidebar selectable row with UU Remote's inset pill and 3px left accent bar.
class DesktopSidebarItem extends StatelessWidget {
  final Widget leading;
  final String label;
  final bool selected;
  final bool muted;
  final VoidCallback onTap;
  final VoidCallback? onDoubleTap;

  const DesktopSidebarItem({
    super.key,
    required this.leading,
    required this.label,
    required this.selected,
    this.muted = false,
    required this.onTap,
    this.onDoubleTap,
  });

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    final fg = muted ? colors.textTertiary : colors.textPrimary;

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 1.5),
      child: Material(
        color: selected ? colors.sidebarActiveBg : Colors.transparent,
        borderRadius: BorderRadius.circular(8),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          onDoubleTap: onDoubleTap,
          hoverColor: colors.sidebarHoverBg,
          child: SizedBox(
            height: 36,
            child: Stack(
              alignment: Alignment.centerLeft,
              children: [
                if (selected)
                  Positioned(
                    left: 0,
                    top: 8,
                    bottom: 8,
                    child: Container(
                      width: 3,
                      decoration: BoxDecoration(
                        color: DesktopUUColors.accentBar,
                        borderRadius: BorderRadius.circular(2),
                      ),
                    ),
                  ),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 10),
                  child: Row(
                    children: [
                      leading,
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 13.5,
                            fontWeight:
                                selected ? FontWeight.w600 : FontWeight.w500,
                            color: fg,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
