import 'package:bot_toast/bot_toast.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/dialog.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

import '../widgets/mobile_peer_detail_sheets.dart';
import '../widgets/mobile_uu_theme.dart';

/// UU Remote-inspired Device Detail Hero page:
/// - Compact top bar with back arrow, dark online pill, and device title
/// - 16:10 hero wallpaper card with centered "Enter desktop >" CTA
/// - Soft frosted split action bar ("Transfer file" | "More")
/// - 4-column quick-launch grid mapped to real RustDesk peer actions
/// - Clean device metadata card
class MobilePeerDetailPage extends StatefulWidget {
  final Peer peer;
  final PeerTabIndex tab;
  final VoidCallback? onPeerMutated;

  const MobilePeerDetailPage({
    super.key,
    required this.peer,
    required this.tab,
    this.onPeerMutated,
  });

  @override
  State<MobilePeerDetailPage> createState() => _MobilePeerDetailPageState();
}

class _MobilePeerDetailPageState extends State<MobilePeerDetailPage> {
  late String _alias;
  bool _isFav = false;
  bool _forceAlwaysRelay = false;

  Peer get _peer => widget.peer;

  @override
  void initState() {
    super.initState();
    _alias = _peer.alias;
    _loadPeerFlags();
  }

  Future<void> _loadPeerFlags() async {
    try {
      final favs = await bind.mainGetFav();
      final relayRaw = await bind.mainGetPeerOption(
        id: _peer.id,
        key: kOptionForceAlwaysRelay,
      );
      if (!mounted) return;
      setState(() {
        _isFav = favs.contains(_peer.id);
        _forceAlwaysRelay = option2bool(kOptionForceAlwaysRelay, relayRaw);
      });
    } catch (_) {}
  }

  String _text(String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  String get _displayTitle {
    if (_alias.trim().isNotEmpty) return _alias.trim();
    if (_peer.hostname.trim().isNotEmpty) return _peer.hostname.trim();
    return formatID(_peer.id);
  }

  String get _displayHost {
    if (_peer.username.isNotEmpty && _peer.hostname.isNotEmpty) {
      return '${_peer.username}@${_peer.hostname}';
    }
    return _peer.hostname.isNotEmpty ? _peer.hostname : _peer.username;
  }

  void _connect({
    bool isFileTransfer = false,
    bool isTerminal = false,
    bool isViewCamera = false,
    String loginMethod = '',
  }) {
    connectInPeerTab(
      context,
      _peer,
      widget.tab,
      isFileTransfer: isFileTransfer,
      isTerminal: isTerminal,
      isViewCamera: isViewCamera,
      loginMethod: loginMethod,
    );
  }

  Future<void> _toggleFavorite() async {
    final favs = (await bind.mainGetFav()).toList();
    final nowFav = !favs.contains(_peer.id);
    if (nowFav) {
      favs.add(_peer.id);
    } else {
      favs.remove(_peer.id);
    }
    await bind.mainStoreFav(favs: favs);
    bind.mainLoadFavPeers();
    if (!mounted) return;
    setState(() => _isFav = nowFav);
    widget.onPeerMutated?.call();
    showToast(translate('Successful'));
  }

  Future<void> _renamePeer() async {
    final oldName = await bind.mainGetPeerOption(id: _peer.id, key: 'alias');
    renameDialog(
      oldName: oldName,
      onSubmit: (String newName) async {
        if (newName == oldName) return;
        if (widget.tab == PeerTabIndex.ab) {
          await gFFI.abModel.changeAlias(id: _peer.id, alias: newName);
          await bind.mainSetPeerAlias(id: _peer.id, alias: newName);
        } else {
          await bind.mainSetPeerAlias(id: _peer.id, alias: newName);
          bind.mainLoadRecentPeers();
          bind.mainLoadFavPeers();
          bind.mainLoadLanPeers();
          showToast(translate('Successful'));
        }
        if (!mounted) return;
        setState(() {
          _alias = newName;
          _peer.alias = newName;
        });
        widget.onPeerMutated?.call();
      },
    );
  }

  Future<void> _toggleForceRelay(bool nextValue) async {
    await bind.mainSetPeerOption(
      id: _peer.id,
      key: kOptionForceAlwaysRelay,
      value: bool2option(kOptionForceAlwaysRelay, nextValue),
    );
    if (!mounted) return;
    setState(() => _forceAlwaysRelay = nextValue);
    showToast(translate('Successful'));
  }

  Future<void> _forgetPassword() async {
    final ok = await gFFI.abModel.changePersonalHashPassword(_peer.id, '');
    await bind.mainForgetPassword(id: _peer.id);
    if (ok) {
      showToast(translate('Successful'));
    } else if (widget.tab == PeerTabIndex.ab) {
      BotToast.showText(contentColor: Colors.red, text: translate('Failed'));
    }
  }

  void _confirmDelete() {
    onSubmit() async {
      switch (widget.tab) {
        case PeerTabIndex.recent:
          await bind.mainRemovePeer(id: _peer.id);
          bind.mainLoadRecentPeers();
          break;
        case PeerTabIndex.fav:
          final favs = (await bind.mainGetFav()).toList();
          if (favs.remove(_peer.id)) {
            await bind.mainStoreFav(favs: favs);
            bind.mainLoadFavPeers();
          }
          break;
        case PeerTabIndex.lan:
          await bind.mainRemoveDiscovered(id: _peer.id);
          bind.mainLoadLanPeers();
          break;
        case PeerTabIndex.ab:
          await gFFI.abModel.deletePeers([_peer.id]);
          break;
        case PeerTabIndex.group:
          return;
      }
      widget.onPeerMutated?.call();
      if (widget.tab != PeerTabIndex.ab) showToast(translate('Successful'));
      if (mounted && Navigator.of(context).canPop()) {
        Navigator.of(context).pop();
      }
    }

    deleteConfirmDialog(onSubmit, '${translate('Delete')} "$_displayTitle"?');
  }

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    return Scaffold(
      backgroundColor: colors.scaffoldBg,
      body: SafeArea(
        child: CustomScrollView(
          slivers: [
            SliverToBoxAdapter(child: _buildHeader(colors)),
            SliverPadding(
              padding: const EdgeInsets.fromLTRB(16, 6, 16, 24),
              sliver: SliverList(
                delegate: SliverChildListDelegate([
                  _buildHeroCard(colors),
                  const SizedBox(height: 22),
                  _buildQuickActionsSection(colors),
                  const SizedBox(height: 20),
                  MobilePeerInfoCard(peer: _peer, displayHost: _displayHost),
                ]),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildHeader(MobileUUColors colors) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(6, 6, 16, 8),
      child: Row(
        children: [
          IconButton(
            onPressed: () => Navigator.of(context).maybePop(),
            icon: Icon(
              Icons.arrow_back_ios_new_rounded,
              size: 20,
              color: colors.textPrimary,
            ),
          ),
          if (_peer.online) ...[
            MobileOnlinePill(label: _text('Online', '在线'), solid: true),
            const SizedBox(width: 8),
          ],
          Expanded(
            child: Text(
              _displayTitle,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 18,
                fontWeight: FontWeight.w700,
                color: colors.textPrimary,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildHeroCard(MobileUUColors colors) {
    return ClipRRect(
      borderRadius: BorderRadius.circular(18),
      child: Container(
        color: colors.cardBg,
        child: Column(
          children: [
            AspectRatio(
              aspectRatio: 16 / 10,
              child: Material(
                color: Colors.transparent,
                child: InkWell(
                  onTap: () => _connect(),
                  child: MobileDeviceWallpaperPreview(
                    seedId: _peer.id,
                    platform: _peer.platform,
                    online: _peer.online,
                    isHero: true,
                    heroCtaLabel: _text('Enter desktop', '进入桌面'),
                    heroSubtitle: _displayHost.isNotEmpty
                        ? _displayHost
                        : formatID(_peer.id),
                  ),
                ),
              ),
            ),
            Container(
              height: 54,
              color: colors.heroFooterBg,
              child: Row(
                children: [
                  Expanded(
                    child: InkWell(
                      onTap: () => _connect(isFileTransfer: true),
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          Icon(
                            Icons.folder_copy_outlined,
                            size: 19,
                            color: colors.textPrimary,
                          ),
                          const SizedBox(width: 7),
                          Text(
                            translate('Transfer file'),
                            style: TextStyle(
                              fontSize: 14,
                              fontWeight: FontWeight.w600,
                              color: colors.textPrimary,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                  Container(width: 1, height: 22, color: colors.divider),
                  Expanded(
                    child: InkWell(
                      onTap: () => showMobilePeerMoreSheet(
                        context: context,
                        peer: _peer,
                        tab: widget.tab,
                        forceAlwaysRelay: _forceAlwaysRelay,
                        onToggleForceRelay: _toggleForceRelay,
                        onRequestApproval: () =>
                            _connect(loginMethod: 'request-approval'),
                        onForgetPassword: _forgetPassword,
                        onConfirmDelete: _confirmDelete,
                      ),
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          Icon(
                            Icons.more_horiz_rounded,
                            size: 20,
                            color: colors.textPrimary,
                          ),
                          const SizedBox(width: 6),
                          Text(
                            translate('More'),
                            style: TextStyle(
                              fontSize: 14,
                              fontWeight: FontWeight.w600,
                              color: colors.textPrimary,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildQuickActionsSection(MobileUUColors colors) {
    final actions = <_QuickActionSpec>[
      _QuickActionSpec(
        icon: Icons.desktop_windows_rounded,
        label: _text('Desktop', '远程桌面'),
        tint: MobileUUColors.accent,
        onTap: () => _connect(),
      ),
      _QuickActionSpec(
        icon: Icons.folder_open_rounded,
        label: translate('Transfer file'),
        tint: const Color(0xFF22A06B),
        onTap: () => _connect(isFileTransfer: true),
      ),
      if (!isTerminalMenuHidden())
        _QuickActionSpec(
          icon: Icons.terminal_rounded,
          label: translate('Terminal'),
          tint: const Color(0xFF5B6CE2),
          onTap: () => _connect(isTerminal: true),
        ),
      if (!isViewCameraMenuHidden())
        _QuickActionSpec(
          icon: Icons.videocam_outlined,
          label: translate('View camera'),
          tint: const Color(0xFFE07A2F),
          onTap: () => _connect(isViewCamera: true),
        ),
      if (widget.tab == PeerTabIndex.recent || widget.tab == PeerTabIndex.ab)
        _QuickActionSpec(
          icon: Icons.power_settings_new_rounded,
          label: _text('Wake (WOL)', '远程唤醒'),
          tint: const Color(0xFF0096C7),
          onTap: () {
            bind.mainWol(id: _peer.id);
            showToast(translate('Successful'));
          },
        ),
      _QuickActionSpec(
        icon: _isFav ? Icons.star_rounded : Icons.star_outline_rounded,
        label: _isFav ? _text('Favorited', '已收藏') : translate('Favorites'),
        tint: const Color(0xFFE5A00D),
        onTap: _toggleFavorite,
      ),
      if (widget.tab != PeerTabIndex.group)
        _QuickActionSpec(
          icon: Icons.edit_outlined,
          label: translate('Rename'),
          tint: const Color(0xFF64748B),
          onTap: _renamePeer,
        ),
      _QuickActionSpec(
        icon: Icons.verified_user_outlined,
        label: translate('Request approval'),
        tint: const Color(0xFF8B5CF6),
        onTap: () => _connect(loginMethod: 'request-approval'),
      ),
    ];

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          _text('Quick actions', '快速启动'),
          style: TextStyle(
            fontSize: 16,
            fontWeight: FontWeight.w700,
            color: colors.textPrimary,
          ),
        ),
        const SizedBox(height: 12),
        GridView.builder(
          shrinkWrap: true,
          physics: const NeverScrollableScrollPhysics(),
          itemCount: actions.length,
          gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: 4,
            mainAxisSpacing: 14,
            crossAxisSpacing: 8,
            childAspectRatio: 0.88,
          ),
          itemBuilder: (context, index) {
            final item = actions[index];
            return InkWell(
              onTap: item.onTap,
              borderRadius: BorderRadius.circular(14),
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Container(
                    width: 48,
                    height: 48,
                    decoration: BoxDecoration(
                      color: colors.cardBg,
                      borderRadius: BorderRadius.circular(14),
                    ),
                    child: Icon(item.icon, color: item.tint, size: 24),
                  ),
                  const SizedBox(height: 6),
                  Text(
                    item.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    textAlign: TextAlign.center,
                    style: TextStyle(
                      fontSize: 12,
                      color: colors.textPrimary,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ],
              ),
            );
          },
        ),
      ],
    );
  }
}

class _QuickActionSpec {
  final IconData icon;
  final String label;
  final Color tint;
  final VoidCallback onTap;

  const _QuickActionSpec({
    required this.icon,
    required this.label,
    required this.tint,
    required this.onTap,
  });
}
