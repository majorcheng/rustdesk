import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_uu_theme.dart';

import 'desktop_uu_theme.dart';

Widget _peerTrailingControl({
  required DesktopUUColors colors,
  required bool multiSelectMode,
  required bool selected,
  required ValueChanged<Offset> onOpenMenu,
  double padding = 5,
}) {
  if (multiSelectMode) {
    return Padding(
      padding: EdgeInsets.all(padding),
      child: Icon(
        selected ? Icons.check_circle_rounded : Icons.radio_button_unchecked,
        size: 19,
        color: selected ? DesktopUUColors.accent : colors.textTertiary,
      ),
    );
  }
  return Builder(
    builder: (btnCtx) => InkWell(
      borderRadius: BorderRadius.circular(6),
      onTap: () {
        final box = btnCtx.findRenderObject() as RenderBox?;
        final pos = box != null
            ? box.localToGlobal(box.size.center(Offset.zero))
            : Offset.zero;
        onOpenMenu(pos);
      },
      child: Padding(
        padding: EdgeInsets.all(padding),
        child: Icon(Icons.more_horiz_rounded,
            size: 18, color: colors.textTertiary),
      ),
    ),
  );
}

Widget _sourceBadgeChip(
  DesktopUUColors colors,
  String label, {
  EdgeInsets margin = const EdgeInsets.only(left: 4),
  EdgeInsets padding = const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
  double fontSize = 10,
}) {
  return Container(
    margin: margin,
    padding: padding,
    decoration: BoxDecoration(
      color: colors.pillMuted,
      borderRadius: BorderRadius.circular(5),
    ),
    child: Text(label,
        style: TextStyle(fontSize: fontSize, color: colors.textSecondary)),
  );
}

class _PeerHoverSurface extends StatefulWidget {
  final ValueChanged<Offset> onOpenMenu;
  final Widget Function(BuildContext context, bool hovered) builder;

  const _PeerHoverSurface({required this.onOpenMenu, required this.builder});

  @override
  State<_PeerHoverSurface> createState() => _PeerHoverSurfaceState();
}

class _PeerHoverSurfaceState extends State<_PeerHoverSurface> {
  bool _hovered = false;

  @override
  Widget build(BuildContext context) {
    return MouseRegion(
      cursor: SystemMouseCursors.click,
      onEnter: (_) => setState(() => _hovered = true),
      onExit: (_) => setState(() => _hovered = false),
      child: Listener(
        onPointerDown: (e) {
          if (e.kind == PointerDeviceKind.mouse &&
              e.buttons == kSecondaryMouseButton) {
            widget.onOpenMenu(e.position);
          }
        },
        child: widget.builder(context, _hovered),
      ),
    );
  }
}

/// UU Remote-inspired Desktop grid device card.
class DesktopUUPeerGridCard extends StatelessWidget {
  final String seedId;
  final String title;
  final String subtitle;
  final String platform;
  final bool online;
  final String onlineLabel;
  final String connectLabel;
  final String? sourceBadge;
  final List<Color> tagColors;
  final bool hasSavedPassword;
  final bool multiSelectMode;
  final bool selected;
  final VoidCallback onTap;
  final VoidCallback onDoubleTap;
  final ValueChanged<Offset> onOpenMenu;

  const DesktopUUPeerGridCard({
    super.key,
    required this.seedId,
    required this.title,
    required this.subtitle,
    required this.platform,
    required this.online,
    required this.onlineLabel,
    required this.connectLabel,
    this.sourceBadge,
    this.tagColors = const [],
    this.hasSavedPassword = false,
    this.multiSelectMode = false,
    this.selected = false,
    required this.onTap,
    required this.onDoubleTap,
    required this.onOpenMenu,
  });

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    return _PeerHoverSurface(
      onOpenMenu: onOpenMenu,
      builder: (context, hovered) {
        final borderColor = selected
            ? DesktopUUColors.accent
            : (hovered
                ? DesktopUUColors.accent.withAlpha(170)
                : colors.cardBorder);
        return AnimatedContainer(
          duration: const Duration(milliseconds: 140),
          decoration: BoxDecoration(
            color: colors.cardBg,
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: borderColor,
              width: selected ? 1.8 : 1.0,
            ),
            boxShadow: hovered && !colors.isDark
                ? const [
                    BoxShadow(
                      color: Color(0x140E2244),
                      blurRadius: 14,
                      offset: Offset(0, 4),
                    ),
                  ]
                : null,
          ),
          clipBehavior: Clip.antiAlias,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(child: _buildPreviewArea(hovered)),
              _buildFooter(colors),
            ],
          ),
        );
      },
    );
  }

  Widget _buildPreviewArea(bool hovered) {
    final dots = tagColors.take(5).toList(growable: false);
    return Stack(
      fit: StackFit.expand,
      children: [
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: onTap,
          onDoubleTap: multiSelectMode ? null : onDoubleTap,
          child: Stack(
            fit: StackFit.expand,
            children: [
              MobileDeviceWallpaperPreview(
                seedId: seedId,
                platform: platform,
                online: online,
                onlineLabel: onlineLabel,
              ),
              if (hasSavedPassword)
                const Positioned(
                  top: 8,
                  right: 8,
                  child: Icon(Icons.key_rounded, size: 14, color: Colors.white),
                ),
              if (dots.isNotEmpty)
                Positioned(
                  bottom: 8,
                  right: 8,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: dots
                        .map((c) => Container(
                              width: 7,
                              height: 7,
                              margin: const EdgeInsets.only(left: 3),
                              decoration: BoxDecoration(
                                color: c,
                                shape: BoxShape.circle,
                                border: Border.all(
                                  color: const Color(0x99FFFFFF),
                                  width: 0.8,
                                ),
                              ),
                            ))
                        .toList(growable: false),
                  ),
                ),
            ],
          ),
        ),
        if (hovered && !multiSelectMode)
          Positioned(
            right: 8,
            bottom: dots.isNotEmpty ? 22 : 8,
            child: Material(
              color: DesktopUUColors.accent,
              borderRadius: BorderRadius.circular(14),
              clipBehavior: Clip.antiAlias,
              child: InkWell(
                onTap: onDoubleTap,
                child: Padding(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                  child: Text(
                    connectLabel,
                    style: const TextStyle(
                      color: Colors.white,
                      fontSize: 11.5,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }

  Widget _buildFooter(DesktopUUColors colors) {
    final titleColor =
        online ? colors.textPrimary : colors.textPrimary.withAlpha(140);
    final hasBadge = sourceBadge != null && sourceBadge!.isNotEmpty;
    return Padding(
      padding: const EdgeInsets.fromLTRB(11, 8, 6, 9),
      child: Row(
        children: [
          Expanded(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: onTap,
              onDoubleTap: multiSelectMode ? null : onDoubleTap,
              child: Row(
                children: [
                  MobilePlatformBadge(
                      platform: platform, muted: !online, size: 20),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 13.5,
                            fontWeight: FontWeight.w600,
                            color: titleColor,
                          ),
                        ),
                        if (subtitle.isNotEmpty || hasBadge)
                          Row(
                            children: [
                              if (subtitle.isNotEmpty)
                                Expanded(
                                  child: Text(
                                    subtitle,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 11.5,
                                      color: colors.textSecondary,
                                    ),
                                  ),
                                ),
                              if (hasBadge)
                                _sourceBadgeChip(colors, sourceBadge!),
                            ],
                          ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          _peerTrailingControl(
            colors: colors,
            multiSelectMode: multiSelectMode,
            selected: selected,
            onOpenMenu: onOpenMenu,
          ),
        ],
      ),
    );
  }
}

/// Compact horizontal device row for Desktop list view mode.
class DesktopUUPeerListRow extends StatelessWidget {
  final String seedId;
  final String title;
  final String subtitle;
  final String note;
  final String platform;
  final bool online;
  final String connectLabel;
  final String? sourceBadge;
  final bool multiSelectMode;
  final bool selected;
  final VoidCallback onTap;
  final VoidCallback onDoubleTap;
  final ValueChanged<Offset> onOpenMenu;

  const DesktopUUPeerListRow({
    super.key,
    required this.seedId,
    required this.title,
    required this.subtitle,
    required this.note,
    required this.platform,
    required this.online,
    required this.connectLabel,
    this.sourceBadge,
    this.multiSelectMode = false,
    this.selected = false,
    required this.onTap,
    required this.onDoubleTap,
    required this.onOpenMenu,
  });

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    return _PeerHoverSurface(
      onOpenMenu: onOpenMenu,
      builder: (context, hovered) {
        final borderColor = selected
            ? DesktopUUColors.accent
            : (hovered
                ? DesktopUUColors.accent.withAlpha(150)
                : colors.cardBorder);
        return Container(
          height: 54,
          padding: const EdgeInsets.symmetric(horizontal: 10),
          decoration: BoxDecoration(
            color: colors.cardBg,
            borderRadius: BorderRadius.circular(12),
            border: Border.all(
              color: borderColor,
              width: selected ? 1.6 : 1.0,
            ),
          ),
          child: Row(
            children: [
              Expanded(child: _buildRowContent(colors)),
              if (hovered && !multiSelectMode)
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: SizedBox(
                    height: 28,
                    child: ElevatedButton(
                      onPressed: onDoubleTap,
                      style: ElevatedButton.styleFrom(
                        backgroundColor: DesktopUUColors.accent,
                        foregroundColor: Colors.white,
                        elevation: 0,
                        padding: const EdgeInsets.symmetric(horizontal: 12),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(14),
                        ),
                      ),
                      child: Text(
                        connectLabel,
                        style: const TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ),
                ),
              _peerTrailingControl(
                colors: colors,
                multiSelectMode: multiSelectMode,
                selected: selected,
                onOpenMenu: onOpenMenu,
                padding: 6,
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildRowContent(DesktopUUColors colors) {
    Widget textCol(int flex, String text, double size, Color color,
            {FontWeight? weight}) =>
        Expanded(
          flex: flex,
          child: Text(
            text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(fontSize: size, fontWeight: weight, color: color),
          ),
        );
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      onDoubleTap: multiSelectMode ? null : onDoubleTap,
      child: Row(
        children: [
          ClipRRect(
            borderRadius: BorderRadius.circular(7),
            child: SizedBox(
              width: 62,
              height: 38,
              child: MobileDeviceWallpaperPreview(
                  seedId: seedId, platform: platform, online: online),
            ),
          ),
          const SizedBox(width: 12),
          Container(
            width: 7,
            height: 7,
            decoration: BoxDecoration(
              color: online
                  ? DesktopUUColors.onlineGreen
                  : colors.textTertiary.withAlpha(110),
              shape: BoxShape.circle,
            ),
          ),
          const SizedBox(width: 8),
          MobilePlatformBadge(platform: platform, muted: !online, size: 19),
          const SizedBox(width: 10),
          textCol(
            3,
            title,
            13.5,
            online ? colors.textPrimary : colors.textPrimary.withAlpha(140),
            weight: FontWeight.w600,
          ),
          if (subtitle.isNotEmpty)
            textCol(3, subtitle, 12, colors.textSecondary),
          if (note.isNotEmpty) textCol(2, note, 12, colors.textTertiary),
          if (sourceBadge != null && sourceBadge!.isNotEmpty)
            _sourceBadgeChip(
              colors,
              sourceBadge!,
              margin: const EdgeInsets.only(right: 8),
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
              fontSize: 11,
            ),
        ],
      ),
    );
  }
}
