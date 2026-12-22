import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/autocomplete.dart';
import 'package:flutter_hbb/common/widgets/login.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/common/widgets/peers_view.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_peer_search.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_peers_subfilters.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_uu_theme.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:window_manager/window_manager.dart';

import 'desktop_peer_card.dart';
import 'desktop_peers_toolbar.dart';
import 'desktop_uu_theme.dart';

/// UU Remote-inspired Desktop device browsing & cross-source global search view.
class DesktopPeersView extends StatefulWidget {
  final String searchQuery;
  final AllPeersLoader allPeersLoader;
  final VoidCallback onClearSearch;
  final ValueChanged<String> onDirectConnectId;
  final void Function(Peer peer, PeerTabIndex tab) onSelectPeer;

  const DesktopPeersView({
    super.key,
    required this.searchQuery,
    required this.allPeersLoader,
    required this.onClearSearch,
    required this.onDirectConnectId,
    required this.onSelectPeer,
  });

  @override
  State<DesktopPeersView> createState() => _DesktopPeersViewState();
}

class _DesktopPeersViewState extends State<DesktopPeersView>
    with WindowListener {
  static const int _maxQueryCount = 3;

  bool _onlineExpanded = true;
  bool _offlineExpanded = true;
  bool _isActive = true;
  bool _disposed = false;
  int _queryCount = 0;
  DateTime _lastQueryTime = DateTime.fromMillisecondsSinceEpoch(0);
  DateTime _lastWindowRestoreTime = DateTime.fromMillisecondsSinceEpoch(0);
  Set<String> _trackedIds = {};
  Duration _queryInterval = const Duration(seconds: 20);
  Timer? _onlineDebounce;
  late final Listenable _peersListenable;

  @override
  void initState() {
    super.initState();
    final idx =
        int.tryParse(bind.getLocalFlutterOption(k: kOptionPeerCardUiType));
    if (idx != null) {
      peerCardUiType.value =
          PeerUiType.values[idx.clamp(0, PeerUiType.values.length - 1)];
    }
    _peersListenable = allPeerModelsListenable();
    _peersListenable.addListener(_refresh);
    if (!isTest) {
      windowManager.addListener(this);
      bind.mainLoadRecentPeers();
      bind.mainLoadFavPeers();
      if (!isWeb) bind.mainLoadLanPeers();
      if (widget.allPeersLoader.needLoad) widget.allPeersLoader.getAllPeers();
      _startOnlineLoop();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _onlineDebounce?.cancel();
    if (!isTest) windowManager.removeListener(this);
    _peersListenable.removeListener(_refresh);
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  void onWindowFocus() {
    _queryCount = 0;
    _isActive = true;
  }

  @override
  void onWindowBlur() {
    if (isWindows &&
        DateTime.now().difference(_lastWindowRestoreTime) <
            const Duration(milliseconds: 300)) {
      return;
    }
    _queryCount = _maxQueryCount;
    _isActive = false;
  }

  @override
  void onWindowRestore() {
    if (!isWindows) return;
    _queryCount = 0;
    _isActive = true;
    _lastWindowRestoreTime = DateTime.now();
  }

  void _startOnlineLoop() {
    () async {
      final isPublic = await bind.mainIsUsingPublicServer();
      if (!isPublic) _queryInterval = const Duration(seconds: 6);
      while (!_disposed) {
        final now = DateTime.now();
        if (_isActive &&
            _trackedIds.isNotEmpty &&
            (_queryCount < _maxQueryCount || !isPublic) &&
            now.difference(_lastQueryTime) >= _queryInterval) {
          bind.queryOnlines(ids: _trackedIds.toList(growable: false));
          _lastQueryTime = now;
          _queryCount += 1;
        }
        await Future.delayed(const Duration(milliseconds: 500));
      }
    }();
  }

  void _scheduleOnlineQuery(Iterable<String> ids) {
    if (isTest) return;
    final next = ids.where((id) => id.isNotEmpty).take(120).toSet();
    if (setEquals(next, _trackedIds)) return;
    _trackedIds = next;
    if (next.isEmpty) return;
    _onlineDebounce?.cancel();
    _onlineDebounce = Timer(const Duration(milliseconds: 250), () {
      if (_disposed || _trackedIds.isEmpty) return;
      bind.queryOnlines(ids: _trackedIds.toList(growable: false));
      _lastQueryTime = DateTime.now();
      _queryCount = 0;
    });
  }

  String _text(String en, String zh) =>
      mobileLocaleText(context, en: en, zh: zh, localeOverride: localeName);

  Future<void> _selectTab(PeerTabModel model, int tabIndex) async {
    if (tabIndex != model.currentTab) {
      model.setCurrentTabCachedPeers([]);
      model.setMultiSelectionMode(false);
    }
    model.setCurrentTab(tabIndex);
    await bind.setLocalFlutterOption(
        k: kOptionPeerTabIndex, v: tabIndex.toString());
    if (!isTest) await mobileRefreshPeerTab(tabIndex, force: false);
  }

  Future<void> _handleRefresh(int tabIndex) async {
    if (isTest) return;
    await mobileRefreshPeerTab(tabIndex, force: true);
    if (_trackedIds.isNotEmpty) {
      bind.queryOnlines(ids: _trackedIds.toList(growable: false));
      _lastQueryTime = DateTime.now();
    }
  }

  Widget _empty(IconData icon, String msg,
      {String? actionLabel, VoidCallback? onAction}) {
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 380),
        child: MobilePeersEmptyCard(
          icon: icon,
          message: msg,
          actionLabel: actionLabel,
          onAction: onAction,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final model = Provider.of<PeerTabModel>(context);
    final colors = DesktopUUColors.of(context);
    final query = widget.searchQuery.trim();
    if (query.isNotEmpty) return _buildSearchBody(colors, model, query);

    final visibleTabs = model.visibleEnabledOrderedIndexs;
    if (visibleTabs.isEmpty) return const SizedBox.shrink();
    if (!visibleTabs.contains(model.currentTab)) {
      Future.delayed(Duration.zero, () {
        if (mounted) model.setCurrentTab(visibleTabs.first);
      });
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        DesktopPeersToolbar(
          model: model,
          onSelectTab: (idx) => _selectTab(model, idx),
          onRefresh: () => _handleRefresh(model.currentTab),
          onSortChanged: _refresh,
          onViewModeChanged: _refresh,
        ),
        Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Obx(() {
            final _ = gFFI.abModel.currentName.value;
            return MobilePeersSubFilters(
              currentTab: model.currentTab,
              onFilterChanged: _refresh,
              abLeading: buildDesktopAbSwitcher(colors, _refresh),
            );
          }),
        ),
        const SizedBox(height: 6),
        Expanded(
          child: Obx(() {
            final _ = peerSort.value;
            final __ = peerCardUiType.value;
            final ___ = gFFI.abModel.selectedTags.length;
            final ____ = gFFI.groupModel.selectedAccessibleItemName.value;
            return _buildTabPeersBody(model);
          }),
        ),
      ],
    );
  }

  Widget _buildSearchBody(
      DesktopUUColors colors, PeerTabModel model, String query) {
    final results = filterMobilePeerItems(
      collectAllTabPeerItems(model, extraPeers: widget.allPeersLoader.peers),
      query,
    );
    _scheduleOnlineQuery(results.map((e) => e.id));
    final showDirect = looksLikeMobileRemoteId(query);
    final normalizedId = normalizeMobileRemoteId(query);

    return Obx(() {
      final isGrid = peerCardUiType.value == PeerUiType.grid;
      return CustomScrollView(
        slivers: [
          if (showDirect)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: MobileQuickConnectBanner(
                  displayId: formatID(normalizedId),
                  titleLabel: _text('Connect directly by ID', '直接发起远程连接'),
                  connectLabel: translate('Connect'),
                  onConnect: () => widget.onDirectConnectId(normalizedId),
                ),
              ),
            ),
          SliverToBoxAdapter(
            child: Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: Row(
                children: [
                  Text(
                    _text('${results.length} matching devices',
                        '找到 ${results.length} 台设备'),
                    style: TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w600,
                      color: colors.textSecondary,
                    ),
                  ),
                  const Spacer(),
                  TextButton(
                    onPressed: widget.onClearSearch,
                    style: TextButton.styleFrom(
                      foregroundColor: DesktopUUColors.accent,
                      minimumSize: const Size(0, 28),
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                    ),
                    child: Text(translate('Clear'),
                        style: const TextStyle(fontSize: 12.5)),
                  ),
                ],
              ),
            ),
          ),
          if (results.isEmpty)
            SliverFillRemaining(
              hasScrollBody: false,
              child: _empty(
                Icons.search_off_rounded,
                _text('No matching devices found', '未找到匹配的设备，可直接输入远程 ID 发起连接'),
              ),
            )
          else
            _itemsSliver(model, results, isGrid, showSourceBadge: true),
          const SliverToBoxAdapter(child: SizedBox(height: 20)),
        ],
      );
    });
  }

  Widget _buildTabPeersBody(PeerTabModel model) {
    final tabIdx = model.currentTab;
    final needsLogin = (tabIdx == PeerTabIndex.ab.index ||
            tabIdx == PeerTabIndex.group.index) &&
        !gFFI.userModel.isLogin;
    if (needsLogin) {
      return _empty(
        Icons.person_outline_rounded,
        _text('Sign in to sync your address book and devices',
            '登录账号后可同步地址簿与分组设备'),
        actionLabel: translate('Login'),
        onAction: loginDialog,
      );
    }

    final peers = mobilePeersForTab(tabIdx, peerSort.value);
    model.setCurrentTabCachedPeers(peers);
    _scheduleOnlineQuery(peers.map((p) => p.id));
    if (peers.isEmpty) {
      const tips = [
        'empty_recent_tip',
        'empty_favorite_tip',
        'empty_lan_tip',
        'empty_address_book_tip',
      ];
      final key = tabIdx >= 0 && tabIdx < tips.length ? tips[tabIdx] : 'Empty';
      return _empty(Icons.devices_other_rounded, translate(key));
    }

    final tabEnum = PeerTabIndex.values[tabIdx.clamp(0, 4)];
    final items = peers
        .map((p) => peerToTaggedSearchItem(p, tabEnum))
        .toList(growable: false);
    final split = splitPeersByOnline(items, (item) => item.online);
    final isGrid = peerCardUiType.value == PeerUiType.grid;

    return CustomScrollView(
      slivers: [
        ..._sectionSlivers(
          model: model,
          items: split.online,
          title: _text('Online devices', '在线设备'),
          expanded: _onlineExpanded,
          isOnline: true,
          isGrid: isGrid,
          onToggle: () => setState(() => _onlineExpanded = !_onlineExpanded),
          trailingGap: 12,
        ),
        ..._sectionSlivers(
          model: model,
          items: split.offline,
          title: _text('Offline devices', '离线设备'),
          expanded: _offlineExpanded,
          isOnline: false,
          isGrid: isGrid,
          onToggle: () => setState(() => _offlineExpanded = !_offlineExpanded),
        ),
        const SliverToBoxAdapter(child: SizedBox(height: 20)),
      ],
    );
  }

  List<Widget> _sectionSlivers({
    required PeerTabModel model,
    required List<MobilePeerSearchItem<(Peer, PeerTabIndex)>> items,
    required String title,
    required bool expanded,
    required bool isOnline,
    required bool isGrid,
    required VoidCallback onToggle,
    double trailingGap = 0,
  }) {
    if (items.isEmpty) return const [];
    return [
      SliverToBoxAdapter(
        child: MobilePeerSectionHeader(
          title: title,
          count: items.length,
          expanded: expanded,
          isOnlineSection: isOnline,
          onToggle: onToggle,
        ),
      ),
      if (expanded) _itemsSliver(model, items, isGrid),
      if (trailingGap > 0)
        SliverToBoxAdapter(child: SizedBox(height: trailingGap)),
    ];
  }

  Widget _itemsSliver(
    PeerTabModel model,
    List<MobilePeerSearchItem<(Peer, PeerTabIndex)>> items,
    bool isGrid, {
    bool showSourceBadge = false,
  }) {
    if (isGrid) {
      return SliverGrid(
        gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
          maxCrossAxisExtent: 264,
          mainAxisExtent: 158,
          crossAxisSpacing: 12,
          mainAxisSpacing: 12,
        ),
        delegate: SliverChildBuilderDelegate(
          (_, i) => _buildItem(model, items[i], true, showSourceBadge),
          childCount: items.length,
        ),
      );
    }
    return SliverList(
      delegate: SliverChildBuilderDelegate(
        (_, i) => Padding(
          padding: const EdgeInsets.only(bottom: 8),
          child: _buildItem(model, items[i], false, showSourceBadge),
        ),
        childCount: items.length,
      ),
    );
  }

  Widget _buildItem(
    PeerTabModel model,
    MobilePeerSearchItem<(Peer, PeerTabIndex)> item,
    bool isGrid,
    bool showSourceBadge,
  ) {
    final (peer, tab) = item.payload;
    void onTap() => model.multiSelectionMode
        ? model.select(peer)
        : widget.onSelectPeer(peer, tab);
    void onDoubleTap() => connectInPeerTab(context, peer, tab);
    void onOpenMenu(Offset pos) => showPeerTabContextMenu(
          context: context,
          position: pos,
          peer: peer,
          tab: tab,
          menuPadding: kDesktopMenuPadding,
        );

    if (!isGrid) {
      return DesktopUUPeerListRow(
        seedId: peer.id,
        title: item.displayTitle,
        subtitle: item.displaySubtitle,
        note: item.note,
        platform: peer.platform,
        online: peer.online,
        connectLabel: _text('Connect', '连接'),
        sourceBadge: showSourceBadge ? item.sourceLabel : null,
        multiSelectMode: model.multiSelectionMode,
        selected: model.isPeerSelected(peer.id),
        onTap: onTap,
        onDoubleTap: onDoubleTap,
        onOpenMenu: onOpenMenu,
      );
    }
    final tagColors = peer.tags
        .take(5)
        .map((e) => gFFI.abModel.getCurrentAbTagColor(e.toString()))
        .toList(growable: false);
    final hasPassword = tab == PeerTabIndex.ab &&
        !gFFI.abModel.current.isPersonal() &&
        peer.password.isNotEmpty;
    return DesktopUUPeerGridCard(
      seedId: peer.id,
      title: item.displayTitle,
      subtitle: item.displaySubtitle,
      platform: peer.platform,
      online: peer.online,
      onlineLabel: _text('Online', '在线'),
      connectLabel: _text('Connect', '连接'),
      sourceBadge: showSourceBadge ? item.sourceLabel : null,
      tagColors: tagColors,
      hasSavedPassword: hasPassword,
      multiSelectMode: model.multiSelectionMode,
      selected: model.isPeerSelected(peer.id),
      onTap: onTap,
      onDoubleTap: onDoubleTap,
      onOpenMenu: onOpenMenu,
    );
  }
}
