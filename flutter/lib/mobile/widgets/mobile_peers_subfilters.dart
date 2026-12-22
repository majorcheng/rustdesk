import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/dialog.dart';
import 'package:flutter_hbb/common/widgets/peers_view.dart';
import 'package:flutter_hbb/models/ab_model.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';

import 'mobile_peer_search.dart';
import 'mobile_uu_theme.dart';

/// Merged [Listenable] covering all 5 peer source models.
Listenable allPeerModelsListenable() => Listenable.merge([
      gFFI.recentPeersModel,
      gFFI.favoritePeersModel,
      gFFI.lanPeersModel,
      gFFI.abModel.peersModel,
      gFFI.groupModel.peersModel,
    ]);

/// Converts a [Peer] to a [MobilePeerSearchItem] preserving tab provenance.
MobilePeerSearchItem<(Peer, PeerTabIndex)> peerToTaggedSearchItem(
  Peer peer,
  PeerTabIndex tab, {
  String? sourceLabel,
}) {
  return MobilePeerSearchItem<(Peer, PeerTabIndex)>(
    payload: (peer, tab),
    id: peer.id,
    formattedId: formatID(peer.id),
    alias: peer.alias,
    hostname: peer.hostname,
    username: peer.username,
    platform: peer.platform,
    note: peerTabShowNote(tab) ? peer.note : '',
    tags: peer.tags.map((e) => e.toString()).toList(growable: false),
    online: peer.online,
    sourceLabel: sourceLabel,
  );
}

/// Aggregates and deduplicates devices across all enabled peer tabs.
List<MobilePeerSearchItem<(Peer, PeerTabIndex)>> collectAllTabPeerItems(
  PeerTabModel model, {
  Iterable<Peer> extraPeers = const [],
}) {
  final all = <MobilePeerSearchItem<(Peer, PeerTabIndex)>>[];
  void addAll(List<Peer> list, PeerTabIndex tab) {
    if (!model.isEnabled[tab.index]) return;
    final label = model.tabTooltip(tab.index);
    for (final p in list) {
      all.add(peerToTaggedSearchItem(p, tab, sourceLabel: label));
    }
  }

  addAll(gFFI.favoritePeersModel.peers, PeerTabIndex.fav);
  addAll(gFFI.recentPeersModel.peers, PeerTabIndex.recent);
  addAll(gFFI.lanPeersModel.peers, PeerTabIndex.lan);
  addAll(gFFI.abModel.allPeers(), PeerTabIndex.ab);
  addAll(gFFI.groupModel.peers, PeerTabIndex.group);
  for (final p in extraPeers) {
    all.add(peerToTaggedSearchItem(p, PeerTabIndex.recent));
  }
  return mergeUniqueMobilePeerItems(all);
}

/// Toggles favorite status for [peerId] and returns the new favorite state.
Future<bool> togglePeerFavorite(String peerId) async {
  final favs = (await bind.mainGetFav()).toList();
  final nowFav = !favs.contains(peerId);
  if (nowFav) {
    favs.add(peerId);
  } else {
    favs.remove(peerId);
  }
  await bind.mainStoreFav(favs: favs);
  bind.mainLoadFavPeers();
  showToast(translate('Successful'));
  return nowFav;
}

/// Opens the rename dialog for [peer] and persists the alias across models.
Future<void> renamePeerWithDialog(
  Peer peer,
  PeerTabIndex tab,
  ValueChanged<String> onRenamed,
) async {
  final oldName = await bind.mainGetPeerOption(id: peer.id, key: 'alias');
  renameDialog(
    oldName: oldName,
    onSubmit: (newName) async {
      if (newName == oldName) return;
      if (tab == PeerTabIndex.ab) {
        await gFFI.abModel.changeAlias(id: peer.id, alias: newName);
      }
      await bind.mainSetPeerAlias(id: peer.id, alias: newName);
      if (tab != PeerTabIndex.ab) {
        bind.mainLoadRecentPeers();
        bind.mainLoadFavPeers();
        bind.mainLoadLanPeers();
        showToast(translate('Successful'));
      }
      peer.alias = newName;
      onRenamed(newName);
    },
  );
}

/// Refreshes backend data for the selected mobile category tab.
Future<void> mobileRefreshPeerTab(int tabIndex, {required bool force}) async {
  switch (tabIndex) {
    case 0:
      bind.mainLoadRecentPeers();
      break;
    case 1:
      bind.mainLoadFavPeers();
      break;
    case 2:
      bind.mainLoadLanPeers();
      bind.mainDiscover();
      break;
    case 3:
      await gFFI.abModel.pullAb(
        force: force ? ForcePullAb.listAndCurrent : null,
        quiet: false,
      );
      break;
    case 4:
      await gFFI.groupModel.pull(force: force);
      break;
  }
}

/// Loads and sorts peers for a given mobile category tab, honoring Address Book
/// tag filters and Accessible Group filters.
List<Peer> mobilePeersForTab(int tabIndex, String sortedBy) {
  List<Peer> raw;
  switch (tabIndex) {
    case 0:
      raw = List<Peer>.of(gFFI.recentPeersModel.peers);
      break;
    case 1:
      raw = List<Peer>.of(gFFI.favoritePeersModel.peers);
      break;
    case 2:
      raw = List<Peer>.of(gFFI.lanPeersModel.peers);
      break;
    case 3:
      raw = gFFI.abModel.peersModel.peers
          .where(_matchesAbTags)
          .toList(growable: true);
      break;
    case 4:
      raw = gFFI.groupModel.peersModel.peers
          .where(MyGroupPeerView.filter)
          .toList(growable: true);
      break;
    default:
      raw = [];
  }
  if (tabIndex != PeerTabIndex.recent.index) {
    _sortMobilePeers(raw, sortedBy);
  }
  return raw;
}

bool _matchesAbTags(Peer peer) {
  final selected = gFFI.abModel.selectedTags;
  if (selected.isEmpty) return true;
  final normal = selected.where((t) => t != kUntagged).toList();
  if (selected.contains(kUntagged)) {
    if (peer.tags.isEmpty) return true;
    if (normal.isEmpty) return false;
  }
  return gFFI.abModel.filterByIntersection.value
      ? normal.every((t) => peer.tags.contains(t))
      : normal.any((t) => peer.tags.contains(t));
}

void _sortMobilePeers(List<Peer> peers, String sortedBy) {
  switch (sortedBy) {
    case PeerSortType.remoteHost:
      peers.sort((a, b) =>
          a.hostname.toLowerCase().compareTo(b.hostname.toLowerCase()));
      break;
    case PeerSortType.username:
      peers.sort((a, b) =>
          a.username.toLowerCase().compareTo(b.username.toLowerCase()));
      break;
    case PeerSortType.status:
      peers.sort((a, b) => a.online == b.online ? 0 : (a.online ? -1 : 1));
      break;
    case PeerSortType.remoteId:
    default:
      peers.sort((a, b) => a.getId().compareTo(b.getId()));
      break;
  }
}

/// Compact Address Book tags & Accessible Group filter strip.
class MobilePeersSubFilters extends StatelessWidget {
  final int currentTab;
  final VoidCallback onFilterChanged;
  final Widget? abLeading;

  const MobilePeersSubFilters({
    super.key,
    required this.currentTab,
    required this.onFilterChanged,
    this.abLeading,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    if (currentTab == PeerTabIndex.ab.index) {
      return _buildAbTags(colors);
    }
    if (currentTab == PeerTabIndex.group.index) {
      return _buildGroupChips(context, colors);
    }
    return const SizedBox.shrink();
  }

  Widget _buildAbTags(MobileUUColors colors) {
    return Obx(() {
      if (!gFFI.userModel.isLogin) return const SizedBox.shrink();
      final tags = gFFI.abModel.currentAbTags;
      final selected = gFFI.abModel.selectedTags;
      if (abLeading == null && tags.isEmpty) return const SizedBox.shrink();
      return Padding(
        padding: const EdgeInsets.only(bottom: 6),
        child: SizedBox(
          height: 30,
          child: ListView(
            scrollDirection: Axis.horizontal,
            children: [
              if (abLeading != null) ...[
                abLeading!,
                if (tags.isNotEmpty) const SizedBox(width: 8),
              ],
              ...tags.map((tag) {
                final active = selected.contains(tag);
                final dotColor = gFFI.abModel.getCurrentAbTagColor(tag);
                return Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: _filterChip(
                    colors: colors,
                    label: tag,
                    active: active,
                    dotColor: dotColor,
                    onTap: () {
                      if (active) {
                        selected.remove(tag);
                      } else {
                        selected.add(tag);
                      }
                      onFilterChanged();
                    },
                  ),
                );
              }),
            ],
          ),
        ),
      );
    });
  }

  Widget _buildGroupChips(BuildContext context, MobileUUColors colors) {
    return Obx(() {
      if (!gFFI.userModel.isLogin) return const SizedBox.shrink();
      final groups = gFFI.groupModel.deviceGroups;
      if (groups.isEmpty) return const SizedBox.shrink();
      final current = gFFI.groupModel.selectedAccessibleItemName.value;
      return Padding(
        padding: const EdgeInsets.only(bottom: 6),
        child: SizedBox(
          height: 30,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            itemCount: groups.length + 1,
            separatorBuilder: (_, __) => const SizedBox(width: 6),
            itemBuilder: (context, index) {
              final isAll = index == 0;
              final name = isAll ? '' : groups[index - 1].name;
              final label = isAll
                  ? mobileLocaleText(
                      context,
                      en: 'All',
                      zh: '全部',
                      localeOverride: localeName,
                    )
                  : name;
              final active = isAll
                  ? current.isEmpty
                  : (gFFI.groupModel.isSelectedDeviceGroup.value &&
                      current == name);
              return _filterChip(
                colors: colors,
                label: label,
                active: active,
                onTap: () {
                  gFFI.groupModel.isSelectedDeviceGroup.value = !isAll;
                  gFFI.groupModel.selectedAccessibleItemName.value = name;
                  onFilterChanged();
                },
              );
            },
          ),
        ),
      );
    });
  }

  Widget _filterChip({
    required MobileUUColors colors,
    required String label,
    required bool active,
    Color? dotColor,
    required VoidCallback onTap,
  }) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(14),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: active ? MobileUUColors.accentSoft : colors.cardBg,
          borderRadius: BorderRadius.circular(14),
          border: Border.all(
            color: active ? MobileUUColors.accent : colors.divider,
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (dotColor != null) ...[
              Container(
                width: 6,
                height: 6,
                decoration: BoxDecoration(
                  color: dotColor,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 5),
            ],
            Text(
              label,
              style: TextStyle(
                fontSize: 12,
                color: active ? MobileUUColors.accent : colors.textPrimary,
                fontWeight: active ? FontWeight.w600 : FontWeight.w400,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Clean UU-style empty / login prompt card.
class MobilePeersEmptyCard extends StatelessWidget {
  final IconData icon;
  final String message;
  final String? actionLabel;
  final VoidCallback? onAction;

  const MobilePeersEmptyCard({
    super.key,
    required this.icon,
    required this.message,
    this.actionLabel,
    this.onAction,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 28),
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(16),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 38, color: colors.textTertiary),
          const SizedBox(height: 10),
          Text(
            message,
            textAlign: TextAlign.center,
            style: TextStyle(
              fontSize: 13.5,
              color: colors.textSecondary,
              height: 1.4,
            ),
          ),
          if (actionLabel != null && onAction != null) ...[
            const SizedBox(height: 16),
            ElevatedButton(
              onPressed: onAction,
              style: ElevatedButton.styleFrom(
                backgroundColor: MobileUUColors.accent,
                foregroundColor: Colors.white,
                elevation: 0,
                padding:
                    const EdgeInsets.symmetric(horizontal: 20, vertical: 10),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(20),
                ),
              ),
              child: Text(
                actionLabel!,
                style: const TextStyle(
                  fontSize: 13.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}
