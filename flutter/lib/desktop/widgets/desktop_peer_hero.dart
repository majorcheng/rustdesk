import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_peers_subfilters.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_uu_theme.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

import 'desktop_uu_theme.dart';

/// UU Remote Desktop Hero Detail pane with panoramic preview, quick actions,
/// and device metadata card.
class DesktopPeerHeroPane extends StatefulWidget {
  final Peer peer;
  final PeerTabIndex tab;
  final VoidCallback onBackToAll;
  final VoidCallback? onPeerMutated;

  const DesktopPeerHeroPane({
    super.key,
    required this.peer,
    required this.tab,
    required this.onBackToAll,
    this.onPeerMutated,
  });

  @override
  State<DesktopPeerHeroPane> createState() => _DesktopPeerHeroPaneState();
}

class _DesktopPeerHeroPaneState extends State<DesktopPeerHeroPane> {
  late String _alias;
  bool _isFav = false;

  Peer get _peer => widget.peer;

  @override
  void initState() {
    super.initState();
    _alias = _peer.alias;
    _loadFav();
  }

  @override
  void didUpdateWidget(covariant DesktopPeerHeroPane oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.peer.id != widget.peer.id ||
        oldWidget.peer.alias != widget.peer.alias) {
      _alias = widget.peer.alias;
      _loadFav();
    }
  }

  Future<void> _loadFav() async {
    try {
      final favs = await bind.mainGetFav();
      if (mounted) setState(() => _isFav = favs.contains(_peer.id));
    } catch (_) {}
  }

  String _text(String en, String zh) =>
      mobileLocaleText(context, en: en, zh: zh, localeOverride: localeName);

  String get _title {
    if (_alias.trim().isNotEmpty) return _alias.trim();
    if (_peer.hostname.trim().isNotEmpty) return _peer.hostname.trim();
    return formatID(_peer.id);
  }

  String get _hostLine => _peer.username.isNotEmpty && _peer.hostname.isNotEmpty
      ? '${_peer.username}@${_peer.hostname}'
      : (_peer.hostname.isNotEmpty ? _peer.hostname : _peer.username);

  void _connect({
    bool isFileTransfer = false,
    bool isTerminal = false,
    bool isTerminalAdmin = false,
    bool isViewCamera = false,
    bool isTcpTunneling = false,
    bool isRDP = false,
    String loginMethod = '',
  }) {
    if (isTerminalAdmin) setEnvTerminalAdmin();
    connectInPeerTab(
      context,
      _peer,
      widget.tab,
      isFileTransfer: isFileTransfer,
      isTerminal: isTerminal || isTerminalAdmin,
      isViewCamera: isViewCamera,
      isTcpTunneling: isTcpTunneling,
      isRDP: isRDP,
      loginMethod: loginMethod,
    );
  }

  Future<void> _toggleFav() async {
    final nowFav = await togglePeerFavorite(_peer.id);
    if (!mounted) return;
    setState(() => _isFav = nowFav);
    widget.onPeerMutated?.call();
  }

  Future<void> _renamePeer() => renamePeerWithDialog(_peer, widget.tab, (name) {
        if (!mounted) return;
        setState(() => _alias = name);
        widget.onPeerMutated?.call();
      });

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    return Align(
      alignment: Alignment.topLeft,
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(4, 4, 4, 24),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              _buildHeader(colors),
              const SizedBox(height: 14),
              _buildHeroCard(colors),
              const SizedBox(height: 22),
              _buildQuickLaunchSection(colors),
              const SizedBox(height: 20),
              _buildMetadataCard(colors),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildHeader(DesktopUUColors colors) {
    Widget pill({
      required VoidCallback onTap,
      required Color bg,
      BoxBorder? border,
      required List<Widget> children,
    }) =>
        InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(15),
          child: Container(
            height: 30,
            padding: const EdgeInsets.symmetric(horizontal: 10),
            decoration: BoxDecoration(
              color: bg,
              borderRadius: BorderRadius.circular(15),
              border: border,
            ),
            child: Row(mainAxisSize: MainAxisSize.min, children: children),
          ),
        );

    return Row(
      children: [
        pill(
          onTap: widget.onBackToAll,
          bg: colors.pillMuted,
          children: [
            Icon(Icons.arrow_back_rounded, size: 15, color: colors.textPrimary),
            const SizedBox(width: 4),
            Text(_text('All Devices', '全部设备'),
                style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w500,
                    color: colors.textPrimary)),
          ],
        ),
        const SizedBox(width: 12),
        if (_peer.online) ...[
          MobileOnlinePill(label: _text('Online', '在线'), solid: true),
          const SizedBox(width: 8),
        ],
        Expanded(
          child: Text(
            _title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
                fontSize: 19,
                fontWeight: FontWeight.w700,
                color: colors.textPrimary),
          ),
        ),
        const SizedBox(width: 8),
        pill(
          onTap: () {
            Clipboard.setData(ClipboardData(text: _peer.id));
            showToast(translate('Copied'));
          },
          bg: colors.cardBg,
          border: Border.all(color: colors.cardBorder),
          children: [
            Text(formatID(_peer.id),
                style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w600,
                    color: colors.textSecondary)),
            const SizedBox(width: 5),
            const Icon(Icons.copy_rounded,
                size: 13, color: DesktopUUColors.accent),
          ],
        ),
      ],
    );
  }

  Widget _buildHeroCard(DesktopUUColors colors) {
    Widget footerBtn(IconData icon, String label, VoidCallback onTap) =>
        InkWell(
          onTap: onTap,
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 19, color: colors.textPrimary),
              const SizedBox(width: 7),
              Text(
                label,
                style: TextStyle(
                  fontSize: 14,
                  fontWeight: FontWeight.w600,
                  color: colors.textPrimary,
                ),
              ),
            ],
          ),
        );

    return Container(
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: colors.cardBorder),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        children: [
          AspectRatio(
            aspectRatio: 2.45,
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
                  heroSubtitle:
                      _hostLine.isNotEmpty ? _hostLine : formatID(_peer.id),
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
                  child: footerBtn(
                    Icons.folder_copy_outlined,
                    translate('Transfer file'),
                    () => _connect(isFileTransfer: true),
                  ),
                ),
                Container(width: 1, height: 22, color: colors.divider),
                Expanded(
                  child: Builder(
                    builder: (btnCtx) => footerBtn(
                      Icons.more_horiz_rounded,
                      translate('More'),
                      () async {
                        final box = btnCtx.findRenderObject() as RenderBox?;
                        final pos = box != null
                            ? box.localToGlobal(box.size.center(Offset.zero))
                            : Offset.zero;
                        await showPeerTabContextMenu(
                          context: context,
                          position: pos,
                          peer: _peer,
                          tab: widget.tab,
                          menuPadding: kDesktopMenuPadding,
                        );
                        _loadFav();
                        widget.onPeerMutated?.call();
                      },
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  List<(IconData, String, Color, VoidCallback)> _quickActions() {
    final isWinPeer = _peer.platform == kPeerPlatformWindows;
    final list = <(IconData, String, Color, VoidCallback)>[];
    void add(IconData i, String l, int hex, VoidCallback fn) =>
        list.add((i, l, Color(hex), fn));
    void fire(VoidCallback fn) {
      fn();
      showToast(translate('Successful'));
    }

    add(Icons.desktop_windows_rounded, _text('Desktop', '远程桌面'), 0xFF3587FE,
        _connect);
    add(Icons.folder_open_rounded, translate('Transfer file'), 0xFF22A06B,
        () => _connect(isFileTransfer: true));
    if (!isTerminalMenuHidden()) {
      add(Icons.terminal_rounded, translate('Terminal'), 0xFF5B6CE2,
          () => _connect(isTerminal: true));
      if (isWinPeer) {
        add(Icons.admin_panel_settings_outlined, _text('Admin Term', '管理员终端'),
            0xFF4F46E5, () => _connect(isTerminalAdmin: true));
      }
    }
    if (!isViewCameraMenuHidden()) {
      add(Icons.videocam_outlined, translate('View camera'), 0xFFE07A2F,
          () => _connect(isViewCamera: true));
    }
    if (!isTcpTunnelingMenuHidden()) {
      if (isDesktop && _peer.platform != kPeerPlatformAndroid) {
        add(Icons.lan_outlined, translate('TCP tunneling'), 0xFF0EA5E9,
            () => _connect(isTcpTunneling: true));
      }
      if (isWindows && isWinPeer) {
        add(Icons.cast_connected_rounded, translate('RDP'), 0xFF2563EB,
            () => _connect(isRDP: true));
      }
    }
    if (widget.tab == PeerTabIndex.recent || widget.tab == PeerTabIndex.ab) {
      add(Icons.power_settings_new_rounded, _text('Wake (WOL)', '远程唤醒'),
          0xFF0096C7, () => fire(() => bind.mainWol(id: _peer.id)));
    }
    add(
        _isFav ? Icons.star_rounded : Icons.star_outline_rounded,
        _isFav ? _text('Favorited', '已收藏') : translate('Favorites'),
        0xFFE5A00D,
        _toggleFav);
    if (widget.tab != PeerTabIndex.group) {
      add(Icons.edit_outlined, translate('Rename'), 0xFF64748B, _renamePeer);
    }
    add(Icons.verified_user_outlined, translate('Request approval'), 0xFF8B5CF6,
        () => _connect(loginMethod: 'request-approval'));
    if (isWindows) {
      add(Icons.add_to_home_screen_rounded, _text('Shortcut', '桌面快捷方式'),
          0xFF0D9488, () => fire(() => bind.mainCreateShortcut(id: _peer.id)));
    }
    return list;
  }

  Widget _buildQuickLaunchSection(DesktopUUColors colors) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          _text('Quick actions', '快速启动'),
          style: TextStyle(
            fontSize: 15,
            fontWeight: FontWeight.w700,
            color: colors.textPrimary,
          ),
        ),
        const SizedBox(height: 12),
        Wrap(
          spacing: 14,
          runSpacing: 14,
          children: _quickActions().map((item) {
            final (icon, label, tint, onTap) = item;
            return SizedBox(
              width: 96,
              child: InkWell(
                onTap: onTap,
                borderRadius: BorderRadius.circular(12),
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 8),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Container(
                        width: 48,
                        height: 48,
                        decoration: BoxDecoration(
                          color: colors.cardBg,
                          borderRadius: BorderRadius.circular(13),
                          border: Border.all(color: colors.cardBorder),
                        ),
                        child: Icon(icon, color: tint, size: 23),
                      ),
                      const SizedBox(height: 7),
                      Text(
                        label,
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
                ),
              ),
            );
          }).toList(growable: false),
        ),
      ],
    );
  }

  Widget _buildMetadataCard(DesktopUUColors colors) {
    final rows = <(String, String)>[
      (_text('System', '系统'), mobilePeerOsShortLabel(_peer.platform)),
      if (_hostLine.isNotEmpty) (_text('Host', '主机'), _hostLine),
      if (_peer.note.isNotEmpty) (_text('Note', '备注'), _peer.note),
    ];
    final children = <Widget>[];
    for (var i = 0; i < rows.length; i++) {
      if (i > 0) children.add(Divider(height: 16, color: colors.divider));
      children.add(Row(
        children: [
          Text(rows[i].$1,
              style: TextStyle(fontSize: 12.5, color: colors.textSecondary)),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              rows[i].$2,
              textAlign: TextAlign.end,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w500,
                color: colors.textPrimary,
              ),
            ),
          ),
        ],
      ));
    }
    if (_peer.tags.isNotEmpty) {
      children.add(Divider(height: 16, color: colors.divider));
      children.add(Row(
        children: [
          Text(translate('Tags'),
              style: TextStyle(fontSize: 12.5, color: colors.textSecondary)),
          const SizedBox(width: 12),
          Expanded(
            child: Wrap(
              alignment: WrapAlignment.end,
              spacing: 6,
              runSpacing: 6,
              children: _peer.tags.map((t) {
                final c = gFFI.abModel.getCurrentAbTagColor(t.toString());
                return Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                  decoration: BoxDecoration(
                    color: c.withAlpha(32),
                    borderRadius: BorderRadius.circular(8),
                    border: Border.all(color: c.withAlpha(110)),
                  ),
                  child: Text(t.toString(),
                      style:
                          TextStyle(fontSize: 11.5, color: colors.textPrimary)),
                );
              }).toList(growable: false),
            ),
          ),
        ],
      ));
    }
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: colors.cardBorder),
      ),
      child: Column(children: children),
    );
  }
}
