import 'package:flutter/material.dart';

import 'mobile_uu_theme.dart';

/// UU Remote-inspired horizontal device card for mobile device lists & search.
class MobileUUPeerCard extends StatelessWidget {
  final String seedId;
  final String title;
  final String subtitle;
  final String platform;
  final bool online;
  final String onlineLabel;
  final String? sourceBadge;
  final List<Color> tagColors;
  final bool hasSavedPassword;
  final bool multiSelectMode;
  final bool selected;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  const MobileUUPeerCard({
    super.key,
    required this.seedId,
    required this.title,
    required this.subtitle,
    required this.platform,
    required this.online,
    required this.onlineLabel,
    this.sourceBadge,
    this.tagColors = const [],
    this.hasSavedPassword = false,
    this.multiSelectMode = false,
    this.selected = false,
    required this.onTap,
    this.onLongPress,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    final titleColor =
        online ? colors.textPrimary : colors.textPrimary.withAlpha(140);
    final subtitleColor =
        online ? colors.textSecondary : colors.textSecondary.withAlpha(128);

    return Material(
      color: colors.cardBg,
      borderRadius: BorderRadius.circular(14),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        onLongPress: onLongPress,
        child: Container(
          height: 82,
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: selected
                ? Border.all(color: MobileUUColors.accent, width: 1.8)
                : null,
          ),
          child: Row(
            children: [
              SizedBox(
                width: 118,
                height: double.infinity,
                child: MobileDeviceWallpaperPreview(
                  seedId: seedId,
                  platform: platform,
                  online: online,
                  onlineLabel: onlineLabel,
                ),
              ),
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(12, 10, 6, 10),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 15.5,
                          fontWeight: FontWeight.w600,
                          color: titleColor,
                          height: 1.2,
                        ),
                      ),
                      if (subtitle.isNotEmpty) ...[
                        const SizedBox(height: 3),
                        Text(
                          subtitle,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 12,
                            color: subtitleColor,
                            height: 1.2,
                          ),
                        ),
                      ],
                      const SizedBox(height: 7),
                      _buildMetaRow(colors),
                    ],
                  ),
                ),
              ),
              Padding(
                padding: const EdgeInsets.only(right: 10),
                child: _buildTrailing(colors),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildMetaRow(MobileUUColors colors) {
    final visibleDots = tagColors.take(5).toList(growable: false);
    return Row(
      children: [
        MobilePlatformBadge(platform: platform, muted: !online),
        if (hasSavedPassword) ...[
          const SizedBox(width: 6),
          Icon(
            Icons.key_rounded,
            size: 13,
            color: colors.textTertiary,
          ),
        ],
        if (sourceBadge != null && sourceBadge!.isNotEmpty) ...[
          const SizedBox(width: 6),
          Flexible(
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1.5),
              decoration: BoxDecoration(
                color: colors.pillMuted,
                borderRadius: BorderRadius.circular(6),
              ),
              child: Text(
                sourceBadge!,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 10.5,
                  fontWeight: FontWeight.w500,
                  color: colors.textSecondary,
                ),
              ),
            ),
          ),
        ],
        if (visibleDots.isNotEmpty) ...[
          const SizedBox(width: 6),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: visibleDots
                .map(
                  (c) => Container(
                    width: 6,
                    height: 6,
                    margin: const EdgeInsets.only(right: 3),
                    decoration: BoxDecoration(
                      color: c,
                      shape: BoxShape.circle,
                    ),
                  ),
                )
                .toList(growable: false),
          ),
        ],
      ],
    );
  }

  Widget _buildTrailing(MobileUUColors colors) {
    if (multiSelectMode) {
      return Icon(
        selected ? Icons.check_circle_rounded : Icons.radio_button_unchecked,
        size: 22,
        color: selected ? MobileUUColors.accent : colors.textTertiary,
      );
    }
    return Icon(
      Icons.chevron_right_rounded,
      size: 20,
      color: colors.textTertiary,
    );
  }
}
