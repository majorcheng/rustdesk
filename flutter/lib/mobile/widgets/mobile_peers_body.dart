import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/autocomplete.dart';
import 'package:flutter_hbb/common/widgets/login.dart';
import 'package:flutter_hbb/common/widgets/peers_view.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/pages/mobile_peer_detail_page.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/state_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

import 'mobile_peer_card.dart';
import 'mobile_peer_search.dart';
import 'mobile_peers_toolbar.dart';
import 'mobile_uu_theme.dart';

/// UU Remote-inspired mobile device browsing & cross-source search body.
class MobilePeersBody extends StatefulWidget {
  final String searchQuery;
  final AllPeersLoader allPeersLoader;
  final VoidCallback onClearSearch;
  final VoidCallback onOpenRemoteIdSheet;
  final ValueChanged<String> onDirectConnectId;

  const MobilePeersBody({
    super.key,
    required this.searchQuery,
    required this.allPeersLoader,
    required this.onClearSearch,
    required this.onOpenRemoteIdSheet,
    required this.onDirectConnectId,
  });

  @override
  State<MobilePeersBody> createState() => _MobilePeersBodyState();
}

class _MobilePeersBodyState extends State<MobilePeersBody>
    with WidgetsBindingObserver {
  bool _onlineExpanded = true;
  bool _offlineExpanded = true;
  bool _isActive = true;
  bool _disposed = false;
  int _queryCount = 0;
  DateTime _lastQueryTime = DateTime.fromMillisecondsSinceEpoch(0);
  Set<String> _trackedIds = {};
  Duration _queryInterval = const Duration(seconds: 20);
  Timer? _searchOnlineDebounce;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _attachModelListeners();
    _loadInitialPeers();
    _startOnlineLoop();
  }

  @override
  void dispose() {
    _disposed = true;
    _searchOnlineDebounce?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    _detachModelListeners();
    super.dispose();
  }

  void _attachModelListeners() {
    gFFI.recentPeersModel.addListener(_onPeersUpdated);
    gFFI.favoritePeersModel.addListener(_onPeersUpdated);
    gFFI.lanPeersModel.addListener(_onPeersUpdated);
    gFFI.abModel.peersModel.addListener(_onPeersUpdated);
    gFFI.groupModel.peersModel.addListener(_onPeersUpdated);
  }

  void _detachModelListeners() {
    gFFI.recentPeersModel.removeListener(_onPeersUpdated);
    gFFI.favoritePeersModel.removeListener(_onPeersUpdated);
    gFFI.lanPeersModel.removeListener(_onPeersUpdated);
    gFFI.abModel.peersModel.removeListener(_onPeersUpdated);
    gFFI.groupModel.peersModel.removeListener(_onPeersUpdated);
  }

  void _onPeersUpdated() {
    if (mounted) setState(() {});
  }

  void _loadInitialPeers() {
    bind.mainLoadRecentPeers();
    bind.mainLoadFavPeers();
    if (!isWeb) bind.mainLoadLanPeers();
    if (widget.allPeersLoader.needLoad) {
      widget.allPeersLoader.getAllPeers();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      _isActive = true;
      _queryCount = 0;
    } else if (state == AppLifecycleState.inactive) {
      _isActive = false;
    }
  }

  void _startOnlineLoop() {
    () async {
      final isPublic = await bind.mainIsUsingPublicServer();
      if (!isPublic) _queryInterval = const Duration(seconds: 6);
      while (!_disposed) {
        final now = DateTime.now();
        final shouldSkip = !_isActive || !stateGlobal.isInMainPage;
        if (!shouldSkip &&
            _trackedIds.isNotEmpty &&
            (_queryCount < 3 || !isPublic) &&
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
    final next = ids.where((id) => id.isNotEmpty).take(80).toSet();
    if (setEquals(next, _trackedIds)) return;
    _trackedIds = next;
    if (next.isEmpty) return;
    _searchOnlineDebounce?.cancel();
    _searchOnlineDebounce = Timer(const Duration(milliseconds: 250), () {
      if (_disposed || _trackedIds.isEmpty) return;
      bind.queryOnlines(ids: _trackedIds.toList(growable: false));
      _lastQueryTime = DateTime.now();
      _queryCount = 0;
    });
  }

  String _text(String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  Future<void> _handleRefresh(int tabIndex) async {
    await mobileRefreshPeerTab(tabIndex, force: true);
    if (_trackedIds.isNotEmpty) {
      bind.queryOnlines(ids: _trackedIds.toList(growable: false));
      _lastQueryTime = DateTime.now();
    }
  }

  Future<void> _selectTab(PeerTabModel model, int tabIndex) async {
    if (isOptionFixed(kOptionPeerTabIndex)) return;
    if (tabIndex != model.currentTab) {
      model.setCurrentTabCachedPeers([]);
      model.setMultiSelectionMode(false);
    }
    model.setCurrentTab(tabIndex);
    await bind.setLocalFlutterOption(
      k: kOptionPeerTabIndex,
      v: tabIndex.toString(),
    );
    await mobileRefreshPeerTab(tabIndex, force: false);
  }

  MobilePeerSearchItem<_TaggedPeer> _toSearchItem(
    Peer peer,
    PeerTabIndex tab, {
    String? sourceLabel,
  }) {
    return MobilePeerSearchItem<_TaggedPeer>(
      payload: _TaggedPeer(peer: peer, tab: tab),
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

  List<MobilePeerSearchItem<_TaggedPeer>> _buildGlobalSearchResults(
    PeerTabModel model,
    String query,
  ) {
    final all = <MobilePeerSearchItem<_TaggedPeer>>[];
    void addAll(List<Peer> list, PeerTabIndex tab) {
      if (!model.isEnabled[tab.index]) return;
      final label = model.tabTooltip(tab.index);
      for (final p in list) {
        all.add(_toSearchItem(p, tab, sourceLabel: label));
      }
    }

    addAll(gFFI.favoritePeersModel.peers, PeerTabIndex.fav);
    addAll(gFFI.recentPeersModel.peers, PeerTabIndex.recent);
    addAll(gFFI.lanPeersModel.peers, PeerTabIndex.lan);
    addAll(gFFI.abModel.allPeers(), PeerTabIndex.ab);
    addAll(gFFI.groupModel.peers, PeerTabIndex.group);
    for (final p in widget.allPeersLoader.peers) {
      all.add(_toSearchItem(p, PeerTabIndex.recent));
    }

    return filterMobilePeerItems(mergeUniqueMobilePeerItems(all), query);
  }

  void _openDetail(Peer peer, PeerTabIndex tab) {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => MobilePeerDetailPage(
          peer: peer,
          tab: tab,
          onPeerMutated: () {
            if (mounted) setState(() {});
          },
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final model = Provider.of<PeerTabModel>(context);
    final colors = MobileUUColors.of(context);
    final query = widget.searchQuery.trim();

    if (query.isNotEmpty) {
      return _buildSearchBody(colors, model, query);
    }

    return Column(
      children: [
        MobilePeersToolbar(
          model: model,
          onSelectTab: (idx) => _selectTab(model, idx),
          onRefresh: () => _handleRefresh(model.currentTab),
          onSortChanged: () {
            if (mounted) setState(() {});
          },
        ),
        MobilePeersSubFilters(
          currentTab: model.currentTab,
          onFilterChanged: () {
            if (mounted) setState(() {});
          },
        ),
        Expanded(
          child: Obx(() {
            final _ = peerSort.value;
            final __ = gFFI.abModel.selectedTags.length;
            final ___ = gFFI.groupModel.selectedAccessibleItemName.value;
            return _buildTabPeersBody(model);
          }),
        ),
      ],
    );
  }

  Widget _buildSearchBody(
    MobileUUColors colors,
    PeerTabModel model,
    String query,
  ) {
    final results = _buildGlobalSearchResults(model, query);
    _scheduleOnlineQuery(results.map((e) => e.id));
    final showDirectConnect = looksLikeMobileRemoteId(query);
    final normalizedId = normalizeMobileRemoteId(query);

    return ListView(
      padding: const EdgeInsets.fromLTRB(0, 6, 0, 24),
      children: [
        if (showDirectConnect) ...[
          MobileQuickConnectBanner(
            displayId: formatID(normalizedId),
            titleLabel: _text('Connect directly by ID', '直接发起远程连接'),
            connectLabel: translate('Connect'),
            onConnect: () => widget.onDirectConnectId(normalizedId),
          ),
          const SizedBox(height: 12),
        ],
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 4),
          child: Row(
            children: [
              Text(
                _text(
                  '${results.length} matching devices',
                  '找到 ${results.length} 台设备',
                ),
                style: TextStyle(
                  fontSize: 12.5,
                  fontWeight: FontWeight.w600,
                  color: colors.textSecondary,
                ),
              ),
              const Spacer(),
              GestureDetector(
                onTap: widget.onClearSearch,
                child: Text(
                  translate('Clear'),
                  style: const TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w500,
                    color: MobileUUColors.accent,
                  ),
                ),
              ),
            ],
          ),
        ),
        const SizedBox(height: 4),
        if (results.isEmpty)
          MobilePeersEmptyCard(
            icon: Icons.search_off_rounded,
            message: _text(
              'No matching devices found',
              '未找到匹配的设备，可直接输入远程 ID 连接',
            ),
          )
        else
          ...results.map((item) => Padding(
                padding: const EdgeInsets.only(bottom: 10),
                child: _buildPeerCard(model, item, showSourceBadge: true),
              )),
      ],
    );
  }

  Widget _buildTabPeersBody(PeerTabModel model) {
    final tabIdx = model.currentTab;
    final needsLogin = (tabIdx == PeerTabIndex.ab.index ||
            tabIdx == PeerTabIndex.group.index) &&
        !gFFI.userModel.isLogin;
    if (needsLogin) {
      return Center(
        child: MobilePeersEmptyCard(
          icon: Icons.person_outline_rounded,
          message: _text(
            'Sign in to sync your address book and devices',
            '登录账号后可同步地址簿与分组设备',
          ),
          actionLabel: translate('Login'),
          onAction: loginDialog,
        ),
      );
    }

    final peers = mobilePeersForTab(tabIdx, peerSort.value);
    model.setCurrentTabCachedPeers(peers);
    _scheduleOnlineQuery(peers.map((p) => p.id));

    if (peers.isEmpty) {
      return RefreshIndicator(
        color: MobileUUColors.accent,
        onRefresh: () => _handleRefresh(tabIdx),
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          padding: const EdgeInsets.only(top: 32),
          children: [
            MobilePeersEmptyCard(
              icon: Icons.devices_other_rounded,
              message: _emptyMessageForTab(tabIdx),
              actionLabel: _text('Connect by ID', '输入远程 ID 连接'),
              onAction: widget.onOpenRemoteIdSheet,
            ),
          ],
        ),
      );
    }

    final tabEnum = PeerTabIndex.values[tabIdx.clamp(0, 4)];
    final items =
        peers.map((p) => _toSearchItem(p, tabEnum)).toList(growable: false);
    final split = splitPeersByOnline(items, (item) => item.online);

    return RefreshIndicator(
      color: MobileUUColors.accent,
      onRefresh: () => _handleRefresh(tabIdx),
      child: ListView(
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.only(bottom: 24),
        children: [
          if (split.online.isNotEmpty) ...[
            MobilePeerSectionHeader(
              title: _text('Online devices', '在线设备'),
              count: split.online.length,
              expanded: _onlineExpanded,
              isOnlineSection: true,
              onToggle: () =>
                  setState(() => _onlineExpanded = !_onlineExpanded),
            ),
            if (_onlineExpanded)
              ...split.online.map((item) => Padding(
                    padding: const EdgeInsets.only(bottom: 10),
                    child: _buildPeerCard(model, item),
                  )),
          ],
          if (split.offline.isNotEmpty) ...[
            MobilePeerSectionHeader(
              title: _text('Offline devices', '离线设备'),
              count: split.offline.length,
              expanded: _offlineExpanded,
              isOnlineSection: false,
              onToggle: () =>
                  setState(() => _offlineExpanded = !_offlineExpanded),
            ),
            if (_offlineExpanded)
              ...split.offline.map((item) => Padding(
                    padding: const EdgeInsets.only(bottom: 10),
                    child: _buildPeerCard(model, item),
                  )),
          ],
        ],
      ),
    );
  }

  Widget _buildPeerCard(
    PeerTabModel model,
    MobilePeerSearchItem<_TaggedPeer> item, {
    bool showSourceBadge = false,
  }) {
    final peer = item.payload.peer;
    final tab = item.payload.tab;
    final tagColors = peer.tags
        .take(5)
        .map((e) => gFFI.abModel.getCurrentAbTagColor(e.toString()))
        .toList(growable: false);
    final hasPassword = tab == PeerTabIndex.ab &&
        !gFFI.abModel.current.isPersonal() &&
        peer.password.isNotEmpty;

    return MobileUUPeerCard(
      seedId: peer.id,
      title: item.displayTitle,
      subtitle: item.displaySubtitle,
      platform: peer.platform,
      online: peer.online,
      onlineLabel: _text('Online', '在线'),
      sourceBadge: showSourceBadge ? item.sourceLabel : null,
      tagColors: tagColors,
      hasSavedPassword: hasPassword,
      multiSelectMode: model.multiSelectionMode,
      selected: model.isPeerSelected(peer.id),
      onTap: () {
        if (model.multiSelectionMode) {
          model.select(peer);
        } else {
          _openDetail(peer, tab);
        }
      },
      onLongPress: showSourceBadge ? null : () => model.select(peer),
    );
  }

  String _emptyMessageForTab(int tabIndex) {
    switch (tabIndex) {
      case 0:
        return translate('empty_recent_tip');
      case 1:
        return translate('empty_favorite_tip');
      case 2:
        return translate('empty_lan_tip');
      case 3:
        return translate('empty_address_book_tip');
      default:
        return translate('Empty');
    }
  }
}

class _TaggedPeer {
  final Peer peer;
  final PeerTabIndex tab;
  const _TaggedPeer({required this.peer, required this.tab});
}
