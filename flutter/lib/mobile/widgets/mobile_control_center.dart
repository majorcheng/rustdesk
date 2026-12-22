import 'dart:ui';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/toolbar.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:provider/provider.dart';

import 'mobile_control_interaction.dart';
import 'mobile_control_panels.dart';
import 'mobile_control_quick_tiles.dart';
import 'mobile_uu_theme.dart';

enum _ControlSubPage { main, display, actions, gestures }

/// UU Remote-inspired in-session mobile control overlay:
/// - Collapsed: draggable translucent edge handle (low visual intrusion)
/// - Expanded (landscape): right pure-black 4-action dock + frosted dark drawer
/// - Expanded (portrait): bottom frosted dark drawer + pure-black quick dock
class MobileControlCenterOverlay extends StatefulWidget {
  final String peerId;
  final bool keyboardVisible;
  final bool isLandscapeLocked;
  final List<TTextMenu> mobilePeerActions;
  final VoidCallback onDisconnect;
  final VoidCallback onToggleOrientation;
  final VoidCallback onToggleKeyboard;
  final VoidCallback onOpenChat;

  const MobileControlCenterOverlay({
    super.key,
    required this.peerId,
    required this.keyboardVisible,
    required this.isLandscapeLocked,
    required this.mobilePeerActions,
    required this.onDisconnect,
    required this.onToggleOrientation,
    required this.onToggleKeyboard,
    required this.onOpenChat,
  });

  @override
  State<MobileControlCenterOverlay> createState() =>
      _MobileControlCenterOverlayState();
}

class _MobileControlCenterOverlayState
    extends State<MobileControlCenterOverlay> {
  bool _expanded = false;
  _ControlSubPage _subPage = _ControlSubPage.main;
  bool _handleOnRight = true;
  double _handleYFraction = 0.42;

  String _text(String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  void _openDrawer() {
    setState(() {
      _expanded = true;
      _subPage = _ControlSubPage.main;
    });
  }

  void _closeDrawer() {
    if (!mounted) return;
    setState(() {
      _expanded = false;
      _subPage = _ControlSubPage.main;
    });
  }

  void _toggleAudio() {
    bind.sessionToggleOption(
      sessionId: gFFI.sessionId,
      value: 'disable-audio',
    );
    setState(() {});
  }

  Future<void> _toggleViewOnly() async {
    final next = !gFFI.ffiModel.viewOnly;
    await bind.sessionToggleOption(
      sessionId: gFFI.sessionId,
      value: kOptionToggleViewOnly,
    );
    gFFI.ffiModel.setViewOnly(widget.peerId, next);
    if (mounted) setState(() {});
  }

  void _sendShowDesktop() {
    final isMac = gFFI.ffiModel.pi.platform == kPeerPlatformMacOS;
    final input = gFFI.inputModel;
    final prevCmd = input.command;
    input.command = true;
    input.inputKey(isMac ? 'VK_F3' : 'VK_D');
    input.command = prevCmd;
    _closeDrawer();
  }

  @override
  Widget build(BuildContext context) {
    final ffiModel = Provider.of<FfiModel>(context);
    final canvasModel = Provider.of<CanvasModel>(context);

    if (ffiModel.pi.displays.isEmpty) {
      return const SizedBox.shrink();
    }

    if (!_expanded) {
      if (widget.keyboardVisible) return const SizedBox.shrink();
      return _buildEdgeHandle(context);
    }

    final size = MediaQuery.of(context).size;
    final isLandscape = size.width > size.height;

    return Stack(
      children: [
        Positioned.fill(
          child: GestureDetector(
            onTap: _closeDrawer,
            behavior: HitTestBehavior.opaque,
            child: const ColoredBox(color: Color(0x47000000)),
          ),
        ),
        if (isLandscape)
          Positioned(
            top: 0,
            bottom: 0,
            right: 0,
            child: _buildLandscapePanel(size, ffiModel, canvasModel),
          )
        else
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            child: _buildPortraitPanel(size, ffiModel, canvasModel),
          ),
      ],
    );
  }

  Widget _buildEdgeHandle(BuildContext context) {
    final size = MediaQuery.of(context).size;
    final safe = MediaQuery.of(context).padding;
    final minY = safe.top + 48.0;
    final maxY = (size.height - safe.bottom - 96.0).clamp(minY, size.height);
    final top = (minY + (maxY - minY) * _handleYFraction).clamp(minY, maxY);

    return Positioned(
      top: top,
      right: _handleOnRight ? 0 : null,
      left: _handleOnRight ? null : 0,
      child: GestureDetector(
        onTap: _openDrawer,
        onPanUpdate: (details) {
          final span = (maxY - minY).clamp(1.0, double.infinity);
          final nextY = (top + details.delta.dy - minY) / span;
          setState(() => _handleYFraction = nextY.clamp(0.0, 1.0));
        },
        onPanEnd: (details) {
          final dx = details.velocity.pixelsPerSecond.dx;
          if (dx.abs() > 160) {
            setState(() => _handleOnRight = dx > 0);
          }
        },
        child: Container(
          width: 32,
          height: 50,
          decoration: BoxDecoration(
            color: const Color(0x99181B22),
            borderRadius: _handleOnRight
                ? const BorderRadius.horizontal(left: Radius.circular(14))
                : const BorderRadius.horizontal(right: Radius.circular(14)),
            border: Border.all(color: const Color(0x3DFFFFFF), width: 0.9),
          ),
          child: const Center(
            child: Icon(Icons.tune_rounded, color: Color(0xE6FFFFFF), size: 18),
          ),
        ),
      ),
    );
  }

  Widget _buildLandscapePanel(
    Size size,
    FfiModel ffiModel,
    CanvasModel canvasModel,
  ) {
    final drawerWidth = (size.width * 0.42).clamp(260.0, 328.0);
    return SafeArea(
      left: false,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          ClipRRect(
            borderRadius:
                const BorderRadius.horizontal(left: Radius.circular(18)),
            child: BackdropFilter(
              filter: ImageFilter.blur(sigmaX: 16, sigmaY: 16),
              child: Container(
                width: drawerWidth,
                height: double.infinity,
                color: MobileUUColors.remoteDrawerBg,
                child: _buildDrawerBody(ffiModel, canvasModel),
              ),
            ),
          ),
          Container(
            width: 58,
            height: double.infinity,
            color: MobileUUColors.remoteDockBg,
            child: MobileControlQuickDock(
              isVertical: true,
              ffiModel: ffiModel,
              isOnMainPanel: _subPage == _ControlSubPage.main,
              keyboardVisible: widget.keyboardVisible,
              onSelectControls: () =>
                  setState(() => _subPage = _ControlSubPage.main),
              onToggleKeyboard: () {
                _closeDrawer();
                widget.onToggleKeyboard();
              },
              onShowDesktop: _sendShowDesktop,
              onHide: _closeDrawer,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildPortraitPanel(
    Size size,
    FfiModel ffiModel,
    CanvasModel canvasModel,
  ) {
    final maxHeight = (size.height * 0.62).clamp(320.0, 520.0);
    return SafeArea(
      top: false,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ClipRRect(
            borderRadius: const BorderRadius.vertical(top: Radius.circular(20)),
            child: BackdropFilter(
              filter: ImageFilter.blur(sigmaX: 16, sigmaY: 16),
              child: ConstrainedBox(
                constraints: BoxConstraints(maxHeight: maxHeight),
                child: Container(
                  width: double.infinity,
                  color: MobileUUColors.remoteDrawerBg,
                  child: _buildDrawerBody(ffiModel, canvasModel),
                ),
              ),
            ),
          ),
          Container(
            height: 58,
            width: double.infinity,
            color: MobileUUColors.remoteDockBg,
            child: MobileControlQuickDock(
              isVertical: false,
              ffiModel: ffiModel,
              isOnMainPanel: _subPage == _ControlSubPage.main,
              keyboardVisible: widget.keyboardVisible,
              onSelectControls: () =>
                  setState(() => _subPage = _ControlSubPage.main),
              onToggleKeyboard: () {
                _closeDrawer();
                widget.onToggleKeyboard();
              },
              onShowDesktop: _sendShowDesktop,
              onHide: _closeDrawer,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildDrawerBody(FfiModel ffiModel, CanvasModel canvasModel) {
    if (_subPage != _ControlSubPage.main) {
      return _buildSubPageScaffold(ffiModel);
    }
    return ListView(
      padding: const EdgeInsets.fromLTRB(14, 14, 14, 18),
      shrinkWrap: true,
      children: [
        MobileControlTopTiles(
          ffiModel: ffiModel,
          isLandscapeLocked: widget.isLandscapeLocked,
          onDisconnect: () {
            _closeDrawer();
            widget.onDisconnect();
          },
          onToggleOrientation: widget.onToggleOrientation,
          onToggleAudio: _toggleAudio,
          onToggleViewOnly: _toggleViewOnly,
          onOpenChat: () {
            _closeDrawer();
            widget.onOpenChat();
          },
          onResetCanvas: () {
            gFFI.cursorModel.reset();
            _closeDrawer();
          },
        ),
        MobileInlineDisplayStrip(
          peerId: widget.peerId,
          ffiModel: ffiModel,
          onSwitched: _closeDrawer,
        ),
        const SizedBox(height: 14),
        if (!ffiModel.isPeerAndroid &&
            !ffiModel.viewOnly &&
            ffiModel.keyboard &&
            bind.mainGetBuildinOption(
                    key: kOptionHideToolbarKeyboardSettings) !=
                'Y') ...[
          Padding(
            padding: const EdgeInsets.only(left: 2, bottom: 8),
            child: Text(
              _text('Interaction', '操作'),
              style: const TextStyle(
                color: MobileUUColors.remoteTextMuted,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          MobileInteractionCard(
            ffiModel: ffiModel,
            canvasModel: canvasModel,
            onOpenGestureGuide: () =>
                setState(() => _subPage = _ControlSubPage.gestures),
          ),
          const SizedBox(height: 12),
        ],
        if (bind.mainGetBuildinOption(key: kOptionHideToolbarDisplaySettings) !=
            'Y')
          _buildEntryCard(
            icon: Icons.monitor_rounded,
            title: _text('Display & quality', '显示与画质'),
            onTap: () => setState(() => _subPage = _ControlSubPage.display),
          ),
        const SizedBox(height: 8),
        _buildEntryCard(
          icon: Icons.grid_view_rounded,
          title: _text('More actions', '更多操作'),
          onTap: () => setState(() => _subPage = _ControlSubPage.actions),
        ),
      ],
    );
  }

  Widget _buildSubPageScaffold(FfiModel ffiModel) {
    final title = switch (_subPage) {
      _ControlSubPage.display => _text('Display & quality', '显示与画质'),
      _ControlSubPage.actions => _text('More actions', '更多操作'),
      _ControlSubPage.gestures => _text('Gesture guide', '手势说明'),
      _ControlSubPage.main => '',
    };

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(6, 10, 14, 6),
          child: Row(
            children: [
              IconButton(
                visualDensity: VisualDensity.compact,
                onPressed: () =>
                    setState(() => _subPage = _ControlSubPage.main),
                icon: const Icon(
                  Icons.arrow_back_ios_new_rounded,
                  size: 16,
                  color: Colors.white,
                ),
              ),
              Text(
                title,
                style: const TextStyle(
                  color: Colors.white,
                  fontSize: 15,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
        ),
        Flexible(
          child: SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(14, 4, 14, 18),
            child: switch (_subPage) {
              _ControlSubPage.display => MobileDisplaySubPanel(
                  peerId: widget.peerId,
                  onCloseDrawer: _closeDrawer,
                ),
              _ControlSubPage.actions => MobileActionsSubPanel(
                  peerId: widget.peerId,
                  mobilePeerActions: widget.mobilePeerActions,
                  onCloseDrawer: _closeDrawer,
                ),
              _ControlSubPage.gestures => MobileGestureGuideSubPanel(
                  touchMode: ffiModel.touchMode,
                ),
              _ControlSubPage.main => const SizedBox.shrink(),
            },
          ),
        ),
      ],
    );
  }

  Widget _buildEntryCard({
    required IconData icon,
    required String title,
    required VoidCallback onTap,
  }) {
    return Material(
      color: MobileUUColors.remoteCardBg,
      borderRadius: BorderRadius.circular(12),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 13),
          child: Row(
            children: [
              Icon(icon, size: 19, color: Colors.white),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  title,
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 14,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
              const Icon(
                Icons.chevron_right_rounded,
                size: 19,
                color: MobileUUColors.remoteTextMuted,
              ),
            ],
          ),
        ),
      ),
    );
  }
}
