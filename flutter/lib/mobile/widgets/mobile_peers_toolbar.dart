import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/dialog.dart';
import 'package:flutter_hbb/common/widgets/peers_view.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:url_launcher/url_launcher.dart';

import 'mobile_uu_theme.dart';

export 'mobile_peers_subfilters.dart';

/// Top header & update notice for the mobile Devices / Connection page.
class MobileConnectionHeader extends StatelessWidget {
  final String title;
  final String remoteIdLabel;
  final bool showScanButton;
  final VoidCallback onOpenRemoteId;
  final VoidCallback onOpenScan;

  const MobileConnectionHeader({
    super.key,
    required this.title,
    required this.remoteIdLabel,
    required this.showScanButton,
    required this.onOpenRemoteId,
    required this.onOpenScan,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    return Row(
      children: [
        Expanded(
          child: Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontSize: 24,
              fontWeight: FontWeight.w700,
              letterSpacing: -0.3,
              color: colors.textPrimary,
            ),
          ),
        ),
        InkWell(
          onTap: onOpenRemoteId,
          borderRadius: BorderRadius.circular(18),
          child: Container(
            height: 34,
            padding: const EdgeInsets.symmetric(horizontal: 12),
            decoration: BoxDecoration(
              color: colors.pillMuted,
              borderRadius: BorderRadius.circular(18),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  Icons.add_link_rounded,
                  size: 16,
                  color: colors.textPrimary,
                ),
                const SizedBox(width: 5),
                Text(
                  remoteIdLabel,
                  style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w600,
                    color: colors.textPrimary,
                  ),
                ),
              ],
            ),
          ),
        ),
        if (showScanButton) ...[
          const SizedBox(width: 8),
          InkWell(
            onTap: onOpenScan,
            borderRadius: BorderRadius.circular(18),
            child: Container(
              width: 34,
              height: 34,
              decoration: BoxDecoration(
                color: colors.pillMuted,
                shape: BoxShape.circle,
              ),
              child: Icon(
                Icons.qr_code_scanner_rounded,
                size: 18,
                color: colors.textPrimary,
              ),
            ),
          ),
        ],
      ],
    );
  }
}

class MobileUpdateNoticeBanner extends StatelessWidget {
  final String updateUrl;

  const MobileUpdateNoticeBanner({super.key, required this.updateUrl});

  @override
  Widget build(BuildContext context) {
    if (updateUrl.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(top: 10),
      child: Material(
        color: MobileUUColors.accentSoft,
        borderRadius: BorderRadius.circular(12),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () => launchUrl(Uri.parse('https://rustdesk.com/download')),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
            child: Row(
              children: [
                const Icon(
                  Icons.system_update_rounded,
                  size: 18,
                  color: MobileUUColors.accent,
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    translate('Download new version'),
                    style: const TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w600,
                      color: MobileUUColors.accent,
                    ),
                  ),
                ),
                const Icon(
                  Icons.chevron_right_rounded,
                  size: 18,
                  color: MobileUUColors.accent,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Horizontal category pill bar + Sort / Refresh / Multi-Selection controls.
class MobilePeersToolbar extends StatelessWidget {
  final PeerTabModel model;
  final ValueChanged<int> onSelectTab;
  final VoidCallback onRefresh;
  final VoidCallback onSortChanged;

  const MobilePeersToolbar({
    super.key,
    required this.model,
    required this.onSelectTab,
    required this.onRefresh,
    required this.onSortChanged,
  });

  String _shortTabLabel(BuildContext context, int idx) {
    switch (idx) {
      case 0:
        return mobileLocaleText(
          context,
          en: 'Recent',
          zh: '最近',
          localeOverride: localeName,
        );
      case 1:
        return translate('Favorites');
      case 2:
        return mobileLocaleText(
          context,
          en: 'LAN',
          zh: '局域网',
          localeOverride: localeName,
        );
      case 3:
        return translate('Address book');
      case 4:
        return mobileLocaleText(
          context,
          en: 'Groups',
          zh: '分组',
          localeOverride: localeName,
        );
      default:
        return model.tabTooltip(idx);
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    if (model.multiSelectionMode) {
      return _buildSelectionBar(colors);
    }

    final visible = model.visibleEnabledOrderedIndexs;
    return Padding(
      padding: const EdgeInsets.only(top: 10, bottom: 6),
      child: Row(
        children: [
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: visible.map((idx) {
                  final selected = model.currentTab == idx;
                  return Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: InkWell(
                      onTap: () => onSelectTab(idx),
                      borderRadius: BorderRadius.circular(18),
                      child: AnimatedContainer(
                        duration: const Duration(milliseconds: 160),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 12,
                          vertical: 6,
                        ),
                        decoration: BoxDecoration(
                          color: selected
                              ? MobileUUColors.accent
                              : colors.pillMuted,
                          borderRadius: BorderRadius.circular(18),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              model.tabIcon(idx),
                              size: 14,
                              color: selected
                                  ? Colors.white
                                  : colors.textSecondary,
                            ),
                            const SizedBox(width: 5),
                            Text(
                              _shortTabLabel(context, idx),
                              style: TextStyle(
                                fontSize: 12.5,
                                fontWeight: selected
                                    ? FontWeight.w600
                                    : FontWeight.w500,
                                color: selected
                                    ? Colors.white
                                    : colors.textPrimary,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  );
                }).toList(growable: false),
              ),
            ),
          ),
          if (model.currentTab != PeerTabIndex.recent.index)
            _buildSortMenu(colors),
          _circleAction(
            colors: colors,
            icon: Icons.refresh_rounded,
            tooltip: translate('Refresh'),
            onTap: onRefresh,
          ),
        ],
      ),
    );
  }

  Widget _buildSortMenu(MobileUUColors colors) {
    return PopupMenuButton<String>(
      tooltip: translate('Sort by'),
      onSelected: (v) async {
        peerSort.value = v;
        await bind.setLocalFlutterOption(k: kOptionPeerSorting, v: v);
        onSortChanged();
      },
      itemBuilder: (context) => PeerSortType.values
          .map(
            (type) => PopupMenuItem<String>(
              value: type,
              child: Row(
                children: [
                  Icon(
                    peerSort.value == type
                        ? Icons.radio_button_checked
                        : Icons.radio_button_off,
                    size: 18,
                    color: MobileUUColors.accent,
                  ),
                  const SizedBox(width: 8),
                  Text(translate(type)),
                ],
              ),
            ),
          )
          .toList(growable: false),
      child: Padding(
        padding: const EdgeInsets.only(left: 6),
        child: Container(
          width: 30,
          height: 30,
          decoration: BoxDecoration(
            color: colors.pillMuted,
            shape: BoxShape.circle,
          ),
          child: Icon(
            Icons.swap_vert_rounded,
            size: 17,
            color: colors.textSecondary,
          ),
        ),
      ),
    );
  }

  Widget _circleAction({
    required MobileUUColors colors,
    required IconData icon,
    required String tooltip,
    required VoidCallback onTap,
  }) {
    return Padding(
      padding: const EdgeInsets.only(left: 6),
      child: Tooltip(
        message: tooltip,
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(15),
          child: Container(
            width: 30,
            height: 30,
            decoration: BoxDecoration(
              color: colors.pillMuted,
              shape: BoxShape.circle,
            ),
            child: Icon(icon, size: 17, color: colors.textSecondary),
          ),
        ),
      ),
    );
  }

  Widget _buildSelectionBar(MobileUUColors colors) {
    return Container(
      margin: const EdgeInsets.only(top: 10, bottom: 8),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Text(
            '${model.selectedPeers.length} ${translate('Selected')}',
            style: TextStyle(
              fontSize: 13.5,
              fontWeight: FontWeight.w600,
              color: colors.textPrimary,
            ),
          ),
          const Spacer(),
          if (model.selectedPeers.isNotEmpty &&
              model.currentTab != PeerTabIndex.group.index)
            IconButton(
              visualDensity: VisualDensity.compact,
              tooltip: translate('Delete'),
              icon: const Icon(
                Icons.delete_outline_rounded,
                color: MobileUUColors.danger,
                size: 20,
              ),
              onPressed: _deleteSelected,
            ),
          if (model.selectedPeers.length < model.currentTabCachedPeers.length)
            IconButton(
              visualDensity: VisualDensity.compact,
              tooltip: translate('Select All'),
              icon: Icon(
                Icons.select_all_rounded,
                color: colors.textPrimary,
                size: 20,
              ),
              onPressed: model.selectAll,
            ),
          IconButton(
            visualDensity: VisualDensity.compact,
            tooltip: translate('Close'),
            icon: Icon(
              Icons.close_rounded,
              color: colors.textSecondary,
              size: 20,
            ),
            onPressed: () => model.setMultiSelectionMode(false),
          ),
        ],
      ),
    );
  }

  void _deleteSelected() {
    deleteConfirmDialog(() async {
      final peers = List<Peer>.of(model.selectedPeers);
      switch (model.currentTab) {
        case 0:
          for (final p in peers) {
            await bind.mainRemovePeer(id: p.id);
          }
          bind.mainLoadRecentPeers();
          break;
        case 1:
          final favs = (await bind.mainGetFav()).toList();
          for (final p in peers) {
            favs.remove(p.id);
          }
          await bind.mainStoreFav(favs: favs);
          bind.mainLoadFavPeers();
          break;
        case 2:
          for (final p in peers) {
            await bind.mainRemoveDiscovered(id: p.id);
          }
          bind.mainLoadLanPeers();
          break;
        case 3:
          await gFFI.abModel.deletePeers(peers.map((p) => p.id).toList());
          break;
      }
      model.setMultiSelectionMode(false);
      if (model.currentTab != 3) showToast(translate('Successful'));
    }, translate('Delete'));
  }
}
