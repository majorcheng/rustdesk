import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/dialog.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/common/widgets/peer_tab_page.dart';
import 'package:flutter_hbb/common/widgets/peers_view.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/desktop/widgets/material_mod_popup_menu.dart'
    as mod_menu;
import 'package:flutter_hbb/desktop/widgets/popup_menu.dart';
import 'package:flutter_hbb/desktop/widgets/tabbar_widget.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';
import 'package:url_launcher/url_launcher_string.dart';

import 'desktop_uu_theme.dart';

/// Category tabs, view/sort/refresh controls, multi-selection bar, and
/// address book selector for the desktop UU device browser.
class DesktopPeersToolbar extends StatelessWidget {
  final PeerTabModel model;
  final ValueChanged<int> onSelectTab;
  final VoidCallback onRefresh;
  final VoidCallback onSortChanged;
  final VoidCallback onViewModeChanged;

  const DesktopPeersToolbar({
    super.key,
    required this.model,
    required this.onSelectTab,
    required this.onRefresh,
    required this.onSortChanged,
    required this.onViewModeChanged,
  });

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    if (model.multiSelectionMode) {
      return _buildMultiSelectionBar(colors);
    }

    final visibleTabs = model.visibleEnabledOrderedIndexs;
    final showWebConsole = model.currentTab == PeerTabIndex.ab.index &&
        gFFI.userModel.isLogin &&
        !gFFI.abModel.legacyMode.value &&
        gFFI.abModel.current.canWrite();

    return SizedBox(
      height: 36,
      child: Row(
        children: [
          Expanded(
            child: Listener(
              onPointerDown: (e) {
                if (e.kind == ui.PointerDeviceKind.mouse && e.buttons == 2) {
                  showRightMenu((_) => _buildVisibilityMenu(context),
                      target: e.position);
                }
              },
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: visibleTabs.length,
                separatorBuilder: (_, __) => const SizedBox(width: 6),
                itemBuilder: (context, idx) {
                  final tabIdx = visibleTabs[idx];
                  return _buildCategoryPill(
                    colors,
                    model.tabIcon(tabIdx),
                    model.tabTooltip(tabIdx),
                    model.currentTab == tabIdx,
                    isOptionFixed(kOptionPeerTabIndex)
                        ? null
                        : () => onSelectTab(tabIdx),
                  );
                },
              ),
            ),
          ),
          const SizedBox(width: 8),
          _buildRefreshButton(colors),
          if (model.currentTabCachedPeers.isNotEmpty) ...[
            const SizedBox(width: 4),
            _iconBtn(colors, translate('Select'), Icons.checklist_rounded,
                () => model.setMultiSelectionMode(true)),
          ],
          if (model.currentTab != PeerTabIndex.recent.index) ...[
            const SizedBox(width: 4),
            _buildSortButton(colors),
          ],
          if (showWebConsole) ...[
            const SizedBox(width: 4),
            _iconBtn(colors, translate('ab_web_console_tip'),
                Icons.open_in_new_rounded, _openWebConsole),
          ],
          const SizedBox(width: 8),
          _buildViewToggle(colors),
        ],
      ),
    );
  }

  Widget _buildCategoryPill(
    DesktopUUColors colors,
    IconData icon,
    String label,
    bool selected,
    VoidCallback? onTap,
  ) {
    final fg = selected ? DesktopUUColors.accent : colors.textSecondary;
    return Material(
      color: selected ? DesktopUUColors.accentSoft : Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(8),
        side: selected
            ? BorderSide(color: DesktopUUColors.accent.withAlpha(70))
            : BorderSide.none,
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        hoverColor: selected ? null : colors.pillMuted,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 11),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 15, color: fg),
              const SizedBox(width: 5),
              Text(
                label,
                style: TextStyle(
                  fontSize: 13,
                  fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
                  color: fg,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _iconBtn(
    DesktopUUColors colors,
    String tooltip,
    IconData icon,
    VoidCallback onTap, {
    Color? color,
  }) {
    return Tooltip(
      message: tooltip,
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          hoverColor: colors.pillMuted,
          child: SizedBox(
            width: 28,
            height: 28,
            child: Icon(icon, size: 17, color: color ?? colors.textSecondary),
          ),
        ),
      ),
    );
  }

  Widget _buildRefreshButton(DesktopUUColors colors) {
    final loading = model.currentTab == PeerTabIndex.ab.index
        ? gFFI.abModel.currentAbLoading
        : model.currentTab == PeerTabIndex.group.index
            ? gFFI.groupModel.groupLoading
            : null;
    if (loading == null) {
      return _iconBtn(
          colors, translate('Refresh'), Icons.refresh_rounded, onRefresh);
    }
    return Tooltip(
      message: translate('Refresh'),
      child: RefreshWidget(
        onPressed: onRefresh,
        spinning: loading,
        child: SizedBox(
          width: 28,
          height: 28,
          child: Icon(Icons.refresh_rounded,
              size: 17, color: colors.textSecondary),
        ),
      ),
    );
  }

  Widget _buildViewToggle(DesktopUUColors colors) {
    Future<void> setType(PeerUiType type) async {
      if (isOptionFixed(kOptionPeerCardUiType) ||
          peerCardUiType.value == type) {
        return;
      }
      peerCardUiType.value = type;
      await bind.setLocalFlutterOption(
          k: kOptionPeerCardUiType, v: type.index.toString());
      onViewModeChanged();
    }

    Widget seg(String tip, IconData icon, bool active, PeerUiType target) =>
        Tooltip(
          message: tip,
          child: InkWell(
            onTap: () => setType(target),
            borderRadius: BorderRadius.circular(5),
            child: Container(
              width: 26,
              height: 24,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: active ? colors.cardBg : Colors.transparent,
                borderRadius: BorderRadius.circular(5),
              ),
              child: Icon(
                icon,
                size: 15,
                color: active ? DesktopUUColors.accent : colors.textTertiary,
              ),
            ),
          ),
        );

    return Obx(() {
      final isGrid = peerCardUiType.value == PeerUiType.grid;
      return Container(
        height: 28,
        padding: const EdgeInsets.all(2),
        decoration: BoxDecoration(
          color: colors.pillMuted,
          borderRadius: BorderRadius.circular(7),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            seg(translate('Big tiles'), Icons.grid_view_rounded, isGrid,
                PeerUiType.grid),
            seg(translate('List'), Icons.view_list_rounded, !isGrid,
                PeerUiType.list),
          ],
        ),
      );
    });
  }

  Widget _buildSortButton(DesktopUUColors colors) {
    return PopupMenuButton<String>(
      tooltip: translate('Sort by'),
      padding: EdgeInsets.zero,
      onSelected: (value) async {
        peerSort.value = value;
        await bind.setLocalFlutterOption(k: kOptionPeerSorting, v: value);
        onSortChanged();
      },
      itemBuilder: (_) => PeerSortType.values
          .map((e) => PopupMenuItem<String>(
                value: e,
                height: 36,
                child: Row(
                  children: [
                    Icon(
                      peerSort.value == e
                          ? Icons.radio_button_checked_rounded
                          : Icons.radio_button_unchecked_rounded,
                      size: 16,
                      color: peerSort.value == e
                          ? DesktopUUColors.accent
                          : colors.textTertiary,
                    ),
                    const SizedBox(width: 8),
                    Text(translate(e), style: const TextStyle(fontSize: 13)),
                  ],
                ),
              ))
          .toList(),
      child: SizedBox(
        width: 28,
        height: 28,
        child: Icon(Icons.sort_rounded, size: 17, color: colors.textSecondary),
      ),
    );
  }

  Widget _buildVisibilityMenu(BuildContext context) {
    final fixed = isOptionFixed(kOptionPeerTabVisible);
    const cfg = MenuConfig(
      commonColor: DesktopUUColors.accent,
      height: 20.0,
      dividerHeight: 12.0,
    );
    final entries = model.orders
        .where(
            (i) => i >= 0 && i < PeerTabModel.maxTabCount && model.isEnabled[i])
        .map((i) => MenuEntrySwitchSync(
              switchType: SwitchType.scheckbox,
              text: model.tabTooltip(i),
              currentValue: model.isVisibleEnabled[i],
              setter: (show) async => model.setTabVisible(i, show),
              enabled: (!fixed).obs,
            ))
        .expand((e) => e.build(context, cfg))
        .toList();
    return mod_menu.PopupMenu(items: entries);
  }

  Future<void> _openWebConsole() async {
    final url = await bind.mainGetApiServer();
    if (await canLaunchUrlString(url)) await launchUrlString(url);
  }

  Widget _buildMultiSelectionBar(DesktopUUColors colors) {
    final selected = model.selectedPeers;
    final canWriteAbs = gFFI.abModel.addressBooksCanWrite();
    if (model.currentTab == PeerTabIndex.ab.index) {
      canWriteAbs.remove(gFFI.abModel.currentName.value);
    }
    return Container(
      height: 36,
      padding: const EdgeInsets.symmetric(horizontal: 10),
      decoration: BoxDecoration(
        color: DesktopUUColors.accentSoft,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Row(
        children: [
          Text(
            '${selected.length} ${translate('Selected')}',
            style: const TextStyle(
              fontSize: 13,
              fontWeight: FontWeight.w600,
              color: DesktopUUColors.accent,
            ),
          ),
          const SizedBox(width: 12),
          if (selected.isNotEmpty) ...[
            if (model.currentTab != PeerTabIndex.group.index)
              _iconBtn(colors, translate('Delete'),
                  Icons.delete_outline_rounded, _confirmDelete,
                  color: DesktopUUColors.danger),
            if (model.currentTab == PeerTabIndex.recent.index)
              _iconBtn(colors, translate('Add to Favorites'),
                  Icons.star_outline_rounded, _addToFav),
            if (gFFI.userModel.isLogin && canWriteAbs.isNotEmpty)
              _iconBtn(
                  colors, translate('Add to address book'), Icons.book_outlined,
                  () {
                addPeersToAbDialog(
                    selected.map((e) => Peer.copy(e)).toList(growable: false));
                model.setMultiSelectionMode(false);
              }),
            if (gFFI.userModel.isLogin &&
                model.currentTab == PeerTabIndex.ab.index &&
                gFFI.abModel.currentAbTags.isNotEmpty)
              _iconBtn(
                  colors, translate('Edit Tag'), Icons.label_outline_rounded,
                  () {
                editAbTagDialog(List.empty(), (tags) async {
                  await gFFI.abModel.changeTagForPeers(
                      selected.map((p) => p.id).toList(), tags);
                  model.setMultiSelectionMode(false);
                  showToast(translate('Successful'));
                });
              }),
          ],
          const Spacer(),
          if (selected.length < model.currentTabCachedPeers.length)
            TextButton(
              onPressed: model.selectAll,
              style: TextButton.styleFrom(
                foregroundColor: DesktopUUColors.accent,
                padding: const EdgeInsets.symmetric(horizontal: 8),
                minimumSize: const Size(0, 28),
              ),
              child: Text(translate('Select All'),
                  style: const TextStyle(fontSize: 12.5)),
            ),
          _iconBtn(colors, translate('Close'), Icons.close_rounded,
              () => model.setMultiSelectionMode(false)),
        ],
      ),
    );
  }

  void _confirmDelete() {
    deleteConfirmDialog(() async {
      final peers = model.selectedPeers;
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

  Future<void> _addToFav() async {
    final favs = (await bind.mainGetFav()).toList();
    for (final p in model.selectedPeers) {
      if (!favs.contains(p.id)) favs.add(p.id);
    }
    await bind.mainStoreFav(favs: favs);
    model.setMultiSelectionMode(false);
    showToast(translate('Successful'));
  }
}

/// Optional Address Book dropdown chip placed ahead of tag filters on desktop.
Widget? buildDesktopAbSwitcher(
  DesktopUUColors colors,
  VoidCallback onChanged,
) {
  final abs = gFFI.abModel.addressBookNames();
  if (abs.length <= 1) return null;
  final currentAb = gFFI.abModel.currentName.value;
  return PopupMenuButton<String>(
    padding: EdgeInsets.zero,
    onSelected: (name) async {
      await gFFI.abModel.setCurrentName(name);
      onChanged();
    },
    itemBuilder: (_) => abs
        .map((name) => PopupMenuItem<String>(
              value: name,
              height: 34,
              child: Text(
                name,
                style: TextStyle(
                  fontSize: 13,
                  fontWeight:
                      name == currentAb ? FontWeight.w600 : FontWeight.w400,
                  color: name == currentAb ? DesktopUUColors.accent : null,
                ),
              ),
            ))
        .toList(),
    child: Container(
      padding: const EdgeInsets.symmetric(horizontal: 10),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: colors.cardBorder),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(Icons.book_outlined, size: 14, color: colors.textSecondary),
          const SizedBox(width: 5),
          Text(
            currentAb,
            style: TextStyle(
              fontSize: 12,
              fontWeight: FontWeight.w600,
              color: colors.textPrimary,
            ),
          ),
          const SizedBox(width: 2),
          Icon(Icons.arrow_drop_down_rounded,
              size: 17, color: colors.textTertiary),
        ],
      ),
    ),
  );
}
