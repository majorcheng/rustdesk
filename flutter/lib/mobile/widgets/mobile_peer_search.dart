import 'package:flutter/material.dart';

import 'mobile_uu_theme.dart';

/// Lightweight searchable representation of a device across all RustDesk tabs.
@immutable
class MobilePeerSearchItem<T> {
  final T payload;
  final String id;
  final String formattedId;
  final String alias;
  final String hostname;
  final String username;
  final String platform;
  final String note;
  final List<String> tags;
  final bool online;
  final String? sourceLabel;

  const MobilePeerSearchItem({
    required this.payload,
    required this.id,
    required this.formattedId,
    required this.alias,
    required this.hostname,
    required this.username,
    required this.platform,
    required this.note,
    required this.tags,
    required this.online,
    this.sourceLabel,
  });

  String get displayTitle {
    if (alias.trim().isNotEmpty) return alias.trim();
    if (hostname.trim().isNotEmpty) return hostname.trim();
    return formattedId.isNotEmpty ? formattedId : id;
  }

  String get displaySubtitle {
    final userHost = username.isNotEmpty && hostname.isNotEmpty
        ? '$username@$hostname'
        : hostname.isNotEmpty
            ? hostname
            : username;
    if (alias.trim().isEmpty &&
        hostname.trim().isNotEmpty &&
        userHost == hostname) {
      return formattedId.isNotEmpty ? formattedId : id;
    }
    if (userHost.isNotEmpty) {
      return userHost;
    }
    if (displayTitle != formattedId && formattedId.isNotEmpty) {
      return formattedId;
    }
    return '';
  }
}

/// Online / offline partition used to mirror UU Remote's collapsible groups.
@immutable
class MobilePeerOnlineSplit<T> {
  final List<T> online;
  final List<T> offline;

  const MobilePeerOnlineSplit({
    required this.online,
    required this.offline,
  });
}

String normalizeMobileRemoteId(String raw) {
  return raw.replaceAll(RegExp(r'\s+'), '').trim();
}

/// Returns true when [raw] looks like a connectable RustDesk ID, IP, or host
/// (not an arbitrary Chinese/text name search).
bool looksLikeMobileRemoteId(String raw) {
  final compact = normalizeMobileRemoteId(raw);
  if (compact.length < 5) return false;
  // Standard numeric IDs (with optional relay suffix 'r') or direct host/IP.
  return RegExp(r'^[A-Za-z0-9._:\-]+$').hasMatch(compact);
}

/// Filters and ranks [items] against [rawQuery] across ID, alias, hostname,
/// username, note, and tags.
List<MobilePeerSearchItem<T>> filterMobilePeerItems<T>(
  List<MobilePeerSearchItem<T>> items,
  String rawQuery,
) {
  final trimmed = rawQuery.trim().toLowerCase();
  if (trimmed.isEmpty) {
    return List<MobilePeerSearchItem<T>>.of(items);
  }
  final compactQuery = trimmed.replaceAll(RegExp(r'\s+'), '');

  final scored = <_ScoredItem<T>>[];
  for (final item in items) {
    final score = _matchScore(item, trimmed, compactQuery);
    if (score > 0) {
      scored.add(_ScoredItem(item, score));
    }
  }
  scored.sort((a, b) {
    if (a.item.online != b.item.online) {
      return a.item.online ? -1 : 1;
    }
    if (a.score != b.score) {
      return b.score.compareTo(a.score);
    }
    return a.item.displayTitle
        .toLowerCase()
        .compareTo(b.item.displayTitle.toLowerCase());
  });
  return scored.map((e) => e.item).toList(growable: false);
}

int _matchScore<T>(
  MobilePeerSearchItem<T> item,
  String query,
  String compactQuery,
) {
  final compactId = item.id.replaceAll(RegExp(r'\s+'), '').toLowerCase();
  final alias = item.alias.toLowerCase();
  final hostname = item.hostname.toLowerCase();
  final username = item.username.toLowerCase();
  final note = item.note.toLowerCase();

  if (compactId == compactQuery) return 100;
  if (alias == query || hostname == query) return 95;
  if (compactId.startsWith(compactQuery)) return 85;
  if (alias.startsWith(query) || hostname.startsWith(query)) return 80;
  if (compactId.contains(compactQuery)) return 70;
  if (alias.contains(query)) return 65;
  if (hostname.contains(query) || username.contains(query)) return 55;
  if (item.tags.any((t) => t.toLowerCase().contains(query))) return 45;
  if (note.contains(query)) return 35;
  return 0;
}

class _ScoredItem<T> {
  final MobilePeerSearchItem<T> item;
  final int score;
  const _ScoredItem(this.item, this.score);
}

/// Deduplicates peers across multiple tabs, preferring richer metadata and
/// preserving online status if any source reports the peer online.
List<MobilePeerSearchItem<T>> mergeUniqueMobilePeerItems<T>(
  Iterable<MobilePeerSearchItem<T>> items,
) {
  final byId = <String, MobilePeerSearchItem<T>>{};
  for (final item in items) {
    if (item.id.isEmpty) continue;
    final existing = byId[item.id];
    if (existing == null) {
      byId[item.id] = item;
    } else {
      final preferIncoming = existing.alias.isEmpty && item.alias.isNotEmpty ||
          existing.platform.isEmpty && item.platform.isNotEmpty;
      final mergedOnline = existing.online || item.online;
      if (preferIncoming) {
        byId[item.id] = MobilePeerSearchItem<T>(
          payload: item.payload,
          id: item.id,
          formattedId: item.formattedId.isNotEmpty
              ? item.formattedId
              : existing.formattedId,
          alias: item.alias.isNotEmpty ? item.alias : existing.alias,
          hostname:
              item.hostname.isNotEmpty ? item.hostname : existing.hostname,
          username:
              item.username.isNotEmpty ? item.username : existing.username,
          platform:
              item.platform.isNotEmpty ? item.platform : existing.platform,
          note: item.note.isNotEmpty ? item.note : existing.note,
          tags: item.tags.isNotEmpty ? item.tags : existing.tags,
          online: mergedOnline,
          sourceLabel: existing.sourceLabel ?? item.sourceLabel,
        );
      } else if (mergedOnline != existing.online) {
        byId[item.id] = MobilePeerSearchItem<T>(
          payload: existing.payload,
          id: existing.id,
          formattedId: existing.formattedId,
          alias: existing.alias,
          hostname: existing.hostname,
          username: existing.username,
          platform: existing.platform,
          note: existing.note,
          tags: existing.tags,
          online: true,
          sourceLabel: existing.sourceLabel,
        );
      }
    }
  }
  return byId.values.toList(growable: false);
}

MobilePeerOnlineSplit<T> splitPeersByOnline<T>(
  List<T> items,
  bool Function(T item) isOnline,
) {
  final online = <T>[];
  final offline = <T>[];
  for (final item in items) {
    if (isOnline(item)) {
      online.add(item);
    } else {
      offline.add(item);
    }
  }
  return MobilePeerOnlineSplit<T>(online: online, offline: offline);
}

/// Prominent UU-styled rounded pill search bar for mobile device search + ID entry.
class MobileUUSearchBar extends StatelessWidget {
  final TextEditingController controller;
  final FocusNode focusNode;
  final String hintText;
  final ValueChanged<String> onChanged;
  final ValueChanged<String>? onSubmitted;
  final VoidCallback onClear;
  final bool hasText;

  const MobileUUSearchBar({
    super.key,
    required this.controller,
    required this.focusNode,
    required this.hintText,
    required this.onChanged,
    this.onSubmitted,
    required this.onClear,
    required this.hasText,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    return Container(
      height: 44,
      decoration: BoxDecoration(
        color: colors.searchBg,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: focusNode.hasFocus ? MobileUUColors.accent : colors.divider,
          width: focusNode.hasFocus ? 1.4 : 0.8,
        ),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: Row(
        children: [
          Icon(
            Icons.search_rounded,
            size: 20,
            color: focusNode.hasFocus
                ? MobileUUColors.accent
                : colors.textTertiary,
          ),
          const SizedBox(width: 8),
          Expanded(
            child: TextField(
              controller: controller,
              focusNode: focusNode,
              onChanged: onChanged,
              onSubmitted: onSubmitted,
              textInputAction: TextInputAction.search,
              style: TextStyle(
                fontSize: 14.5,
                color: colors.textPrimary,
              ),
              decoration: InputDecoration(
                isDense: true,
                border: InputBorder.none,
                hintText: hintText,
                hintStyle: TextStyle(
                  fontSize: 14,
                  color: colors.textTertiary,
                ),
                contentPadding: const EdgeInsets.symmetric(vertical: 10),
              ),
            ),
          ),
          if (hasText)
            GestureDetector(
              onTap: onClear,
              behavior: HitTestBehavior.opaque,
              child: Padding(
                padding: const EdgeInsets.only(left: 6),
                child: Icon(
                  Icons.cancel_rounded,
                  size: 18,
                  color: colors.textTertiary,
                ),
              ),
            ),
        ],
      ),
    );
  }
}

/// Quick-connect card shown inside search results when the query looks like an ID.
class MobileQuickConnectBanner extends StatelessWidget {
  final String displayId;
  final String titleLabel;
  final String connectLabel;
  final VoidCallback onConnect;

  const MobileQuickConnectBanner({
    super.key,
    required this.displayId,
    required this.titleLabel,
    required this.connectLabel,
    required this.onConnect,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    return Material(
      color: colors.cardBg,
      borderRadius: BorderRadius.circular(14),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onConnect,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: MobileUUColors.accent.withAlpha(76),
              width: 1,
            ),
          ),
          child: Row(
            children: [
              Container(
                width: 38,
                height: 38,
                decoration: BoxDecoration(
                  color: MobileUUColors.accentSoft,
                  borderRadius: BorderRadius.circular(10),
                ),
                child: const Icon(
                  Icons.bolt_rounded,
                  color: MobileUUColors.accent,
                  size: 22,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      titleLabel,
                      style: TextStyle(
                        fontSize: 12,
                        color: colors.textSecondary,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      displayId,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 15.5,
                        fontWeight: FontWeight.w600,
                        color: colors.textPrimary,
                      ),
                    ),
                  ],
                ),
              ),
              Container(
                padding:
                    const EdgeInsets.symmetric(horizontal: 14, vertical: 7),
                decoration: BoxDecoration(
                  color: MobileUUColors.accent,
                  borderRadius: BorderRadius.circular(18),
                ),
                child: Text(
                  connectLabel,
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 13,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Collapsible section header mirroring UU Remote's "在线设备 3 ^" / "离线设备 2 ^".
class MobilePeerSectionHeader extends StatelessWidget {
  final String title;
  final int count;
  final bool expanded;
  final bool isOnlineSection;
  final VoidCallback onToggle;

  const MobilePeerSectionHeader({
    super.key,
    required this.title,
    required this.count,
    required this.expanded,
    required this.isOnlineSection,
    required this.onToggle,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    return InkWell(
      onTap: onToggle,
      borderRadius: BorderRadius.circular(8),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 8, horizontal: 2),
        child: Row(
          children: [
            if (isOnlineSection) ...[
              Container(
                width: 7,
                height: 7,
                decoration: const BoxDecoration(
                  color: MobileUUColors.onlineGreen,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 6),
            ],
            Text(
              '$title $count',
              style: TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w600,
                color: colors.textSecondary,
              ),
            ),
            const SizedBox(width: 4),
            AnimatedRotation(
              turns: expanded ? 0.0 : 0.5,
              duration: const Duration(milliseconds: 160),
              child: Icon(
                Icons.keyboard_arrow_up_rounded,
                size: 18,
                color: colors.textTertiary,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
