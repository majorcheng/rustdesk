import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/input_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_keyboard_visibility/flutter_keyboard_visibility.dart';

import 'mobile_uu_theme.dart';

enum MobileKeyBarTab { ime, shortcuts, fn }

/// Pure visibility predicate for [MobileKeyBar], testable without FFI.
bool shouldShowMobileKeyBar({
  required bool pinned,
  required bool hasTouchModifier,
  required bool keyboardVisible,
  required bool forceOpen,
}) {
  return pinned || hasTouchModifier || keyboardVisible || forceOpen;
}

/// UU Remote-inspired 3-tab dark keyboard & shortcut bar (`输入法` / `快捷键` / `功能键`).
class MobileKeyBar extends StatefulWidget {
  final bool keyboardIsVisible;
  final bool forceOpen;
  final VoidCallback onToggleSoftKeyboard;
  final VoidCallback onHideKeyboard;

  const MobileKeyBar({
    super.key,
    required this.keyboardIsVisible,
    required this.forceOpen,
    required this.onToggleSoftKeyboard,
    required this.onHideKeyboard,
  });

  @override
  State<MobileKeyBar> createState() => _MobileKeyBarState();
}

class _MobileKeyBarState extends State<MobileKeyBar> {
  MobileKeyBarTab _tab = MobileKeyBarTab.ime;
  bool _pinned = false;
  final _key = GlobalKey();
  final _keyboardVisibilityController = KeyboardVisibilityController();

  InputModel get _inputModel => gFFI.inputModel;

  String _text(String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  void _updateRect() {
    final renderObject = _key.currentContext?.findRenderObject();
    if (renderObject is RenderBox && renderObject.hasSize) {
      final pos = renderObject.localToGlobal(Offset.zero);
      gFFI.cursorModel.keyHelpToolsVisibilityChanged(
        Rect.fromLTWH(
          pos.dx,
          pos.dy,
          renderObject.size.width,
          renderObject.size.height,
        ),
        widget.keyboardIsVisible,
      );
    }
  }

  void _sendCombo(bool isMac, String key, {bool shift = false}) {
    final prevCmd = _inputModel.command;
    final prevCtrl = _inputModel.ctrl;
    final prevShift = _inputModel.shift;
    if (isMac) {
      _inputModel.command = true;
    } else {
      _inputModel.ctrl = true;
    }
    if (shift) _inputModel.shift = true;
    _inputModel.inputKey(key);
    _inputModel.command = prevCmd;
    _inputModel.ctrl = prevCtrl;
    _inputModel.shift = prevShift;
  }

  void _sendSystemShortcut(String modifier, String key) {
    final prevCtrl = _inputModel.ctrl;
    final prevAlt = _inputModel.alt;
    final prevCmd = _inputModel.command;
    if (modifier == 'alt') _inputModel.alt = true;
    if (modifier == 'cmd') _inputModel.command = true;
    if (modifier == 'ctrl') _inputModel.ctrl = true;
    _inputModel.inputKey(key);
    _inputModel.ctrl = prevCtrl;
    _inputModel.alt = prevAlt;
    _inputModel.command = prevCmd;
  }

  @override
  Widget build(BuildContext context) {
    final keyboard = HardwareKeyboard.instance;
    final hasTouchModifier = (_inputModel.ctrl && !keyboard.isControlPressed) ||
        (_inputModel.alt && !keyboard.isAltPressed) ||
        (_inputModel.shift && !keyboard.isShiftPressed) ||
        (_inputModel.command && !keyboard.isMetaPressed);

    final visible = shouldShowMobileKeyBar(
      pinned: _pinned,
      hasTouchModifier: hasTouchModifier,
      keyboardVisible: widget.keyboardIsVisible,
      forceOpen: widget.forceOpen,
    );

    if (!visible) {
      gFFI.cursorModel
          .keyHelpToolsVisibilityChanged(null, widget.keyboardIsVisible);
      return const Offstage();
    }

    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _updateRect();
    });

    final pi = gFFI.ffiModel.pi;
    final isMac = pi.platform == kPeerPlatformMacOS;
    final isWinOrLinux = pi.platform == kPeerPlatformWindows ||
        pi.platform == kPeerPlatformLinux;
    final topPad = _keyboardVisibilityController.isVisible ? 4.0 : 4.0;

    return Align(
      alignment: Alignment.topCenter,
      child: Container(
        key: _key,
        width: double.infinity,
        decoration: const BoxDecoration(
          color: MobileUUColors.remoteKeyBarBg,
          border: Border(
            bottom: BorderSide(color: MobileUUColors.remoteBorder, width: 0.7),
          ),
        ),
        padding: EdgeInsets.fromLTRB(8, topPad, 8, 8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _buildTabHeader(),
            const SizedBox(height: 6),
            if (_tab == MobileKeyBarTab.ime) _buildImeRow(isMac),
            if (_tab == MobileKeyBarTab.shortcuts) _buildShortcutsRow(isMac),
            if (_tab == MobileKeyBarTab.fn) _buildFunctionRow(isWinOrLinux),
          ],
        ),
      ),
    );
  }

  Widget _buildTabHeader() {
    return Row(
      children: [
        _tabChip(MobileKeyBarTab.ime, _text('IME', '输入法')),
        const SizedBox(width: 14),
        _tabChip(MobileKeyBarTab.shortcuts, _text('Shortcuts', '快捷键')),
        const SizedBox(width: 14),
        _tabChip(MobileKeyBarTab.fn, _text('Fn Keys', '功能键')),
        const Spacer(),
        _headerIconBtn(
          icon: Icons.keyboard_alt_outlined,
          active: widget.keyboardIsVisible,
          onTap: widget.onToggleSoftKeyboard,
        ),
        const SizedBox(width: 4),
        _headerIconBtn(
          icon: Icons.push_pin_rounded,
          active: _pinned,
          onTap: () => setState(() => _pinned = !_pinned),
        ),
        const SizedBox(width: 4),
        _headerIconBtn(
          icon: Icons.keyboard_hide_rounded,
          active: false,
          onTap: () {
            setState(() => _pinned = false);
            widget.onHideKeyboard();
          },
        ),
      ],
    );
  }

  Widget _tabChip(MobileKeyBarTab tab, String label) {
    final active = _tab == tab;
    return GestureDetector(
      onTap: () => setState(() => _tab = tab),
      behavior: HitTestBehavior.opaque,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              label,
              style: TextStyle(
                fontSize: 12.5,
                fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                color: active
                    ? MobileUUColors.accentRemote
                    : MobileUUColors.remoteTextMuted,
              ),
            ),
            const SizedBox(height: 3),
            AnimatedContainer(
              duration: const Duration(milliseconds: 140),
              width: active ? 18 : 0,
              height: 2,
              decoration: BoxDecoration(
                color: MobileUUColors.accentRemote,
                borderRadius: BorderRadius.circular(1),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _headerIconBtn({
    required IconData icon,
    required bool active,
    required VoidCallback onTap,
  }) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(8),
      child: Container(
        width: 30,
        height: 26,
        decoration: BoxDecoration(
          color: active ? MobileUUColors.accentRemote : const Color(0x22FFFFFF),
          borderRadius: BorderRadius.circular(8),
        ),
        child: Icon(
          icon,
          size: 15,
          color: Colors.white,
        ),
      ),
    );
  }

  Widget _buildImeRow(bool isMac) {
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          _keyCap('Ctrl', active: _inputModel.ctrl, onTap: () {
            setState(() => _inputModel.ctrl = !_inputModel.ctrl);
          }),
          _keyCap('Alt', active: _inputModel.alt, onTap: () {
            setState(() => _inputModel.alt = !_inputModel.alt);
          }),
          _keyCap('Shift', active: _inputModel.shift, onTap: () {
            setState(() => _inputModel.shift = !_inputModel.shift);
          }),
          _keyCap(isMac ? 'Cmd' : 'Win', active: _inputModel.command,
              onTap: () {
            setState(() => _inputModel.command = !_inputModel.command);
          }),
          _divider(),
          _keyCap('Esc', onTap: () => _inputModel.inputKey('VK_ESCAPE')),
          _keyCap('Tab', onTap: () => _inputModel.inputKey('VK_TAB')),
          _keyCap('Enter', onTap: () => _inputModel.inputKey('VK_ENTER')),
          _keyCap('Del', onTap: () => _inputModel.inputKey('VK_DELETE')),
          _divider(),
          _keyIcon(Icons.keyboard_arrow_left_rounded,
              () => _inputModel.inputKey('VK_LEFT')),
          _keyIcon(Icons.keyboard_arrow_up_rounded,
              () => _inputModel.inputKey('VK_UP')),
          _keyIcon(Icons.keyboard_arrow_down_rounded,
              () => _inputModel.inputKey('VK_DOWN')),
          _keyIcon(Icons.keyboard_arrow_right_rounded,
              () => _inputModel.inputKey('VK_RIGHT')),
        ],
      ),
    );
  }

  Widget _buildShortcutsRow(bool isMac) {
    final prefix = isMac ? 'Cmd' : 'Ctrl';
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          _keyCap('$prefix+C', onTap: () => _sendCombo(isMac, 'VK_C')),
          _keyCap('$prefix+V', onTap: () => _sendCombo(isMac, 'VK_V')),
          _keyCap('$prefix+X', onTap: () => _sendCombo(isMac, 'VK_X')),
          _keyCap('$prefix+Z', onTap: () => _sendCombo(isMac, 'VK_Z')),
          _keyCap('$prefix+A', onTap: () => _sendCombo(isMac, 'VK_A')),
          _keyCap('$prefix+S', onTap: () => _sendCombo(isMac, 'VK_S')),
          _divider(),
          _keyCap(
            _text('Desktop', '显示桌面'),
            onTap: () => _sendSystemShortcut('cmd', isMac ? 'VK_F3' : 'VK_D'),
          ),
          _keyCap(
            _text('Switch', '切换窗口'),
            onTap: () => _sendSystemShortcut(isMac ? 'cmd' : 'alt', 'VK_TAB'),
          ),
          if (!isMac)
            _keyCap(
              _text('Tasks', '任务视图'),
              onTap: () => _sendSystemShortcut('cmd', 'VK_TAB'),
            ),
        ],
      ),
    );
  }

  Widget _buildFunctionRow(bool isWinOrLinux) {
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          for (var i = 1; i <= 12; i++)
            _keyCap('F$i', onTap: () => _inputModel.inputKey('VK_F$i')),
          _divider(),
          _keyCap('Home', onTap: () => _inputModel.inputKey('VK_HOME')),
          _keyCap('End', onTap: () => _inputModel.inputKey('VK_END')),
          _keyCap('PgUp', onTap: () => _inputModel.inputKey('VK_PRIOR')),
          _keyCap('PgDn', onTap: () => _inputModel.inputKey('VK_NEXT')),
          _keyCap('Ins', onTap: () => _inputModel.inputKey('VK_INSERT')),
          if (isWinOrLinux)
            _keyCap('PrtScr', onTap: () => _inputModel.inputKey('VK_SNAPSHOT')),
        ],
      ),
    );
  }

  Widget _divider() {
    return Container(
      width: 1,
      height: 18,
      margin: const EdgeInsets.symmetric(horizontal: 5),
      color: MobileUUColors.remoteBorder,
    );
  }

  Widget _keyCap(
    String label, {
    bool active = false,
    required VoidCallback onTap,
  }) {
    return Padding(
      padding: const EdgeInsets.only(right: 5),
      child: Material(
        color:
            active ? MobileUUColors.accentRemote : MobileUUColors.remoteKeyBg,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
            child: Text(
              label,
              style: const TextStyle(
                color: Colors.white,
                fontSize: 12,
                fontWeight: FontWeight.w500,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _keyIcon(IconData icon, VoidCallback onTap) {
    return Padding(
      padding: const EdgeInsets.only(right: 5),
      child: Material(
        color: MobileUUColors.remoteKeyBg,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 5),
            child: Icon(icon, size: 17, color: Colors.white),
          ),
        ),
      ),
    );
  }
}
