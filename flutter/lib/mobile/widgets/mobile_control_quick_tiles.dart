import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/shared_state.dart';
import 'package:flutter_hbb/common/widgets/toolbar.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

import 'mobile_uu_theme.dart';

/// Top horizontal row of rounded quick-action tiles inside [MobileControlCenterOverlay].
class MobileControlTopTiles extends StatelessWidget {
  final FfiModel ffiModel;
  final bool isLandscapeLocked;
  final VoidCallback onDisconnect;
  final VoidCallback onToggleOrientation;
  final VoidCallback onToggleAudio;
  final VoidCallback onToggleViewOnly;
  final VoidCallback onOpenChat;
  final VoidCallback onResetCanvas;

  const MobileControlTopTiles({
    super.key,
    required this.ffiModel,
    required this.isLandscapeLocked,
    required this.onDisconnect,
    required this.onToggleOrientation,
    required this.onToggleAudio,
    required this.onToggleViewOnly,
    required this.onOpenChat,
    required this.onResetCanvas,
  });

  String _text(BuildContext context, String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  @override
  Widget build(BuildContext context) {
    final audioPerm = ffiModel.permissions['audio'] != false;
    final muted = bind.sessionGetToggleOptionSync(
      sessionId: gFFI.sessionId,
      arg: 'disable-audio',
    );
    final canViewOnly =
        bind.mainGetBuildinOption(key: kOptionHideToolbarKeyboardSettings) !=
                'Y' &&
            versionCmp(ffiModel.pi.version, '1.2.0') >= 0;

    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          _quickTile(
            icon: Icons.power_settings_new_rounded,
            label: _text(context, 'Exit', '退出远控'),
            active: false,
            danger: true,
            onTap: onDisconnect,
          ),
          _quickTile(
            icon: Icons.screen_rotation_rounded,
            label: _text(context, 'Rotate', '旋转屏幕'),
            active: isLandscapeLocked,
            onTap: onToggleOrientation,
          ),
          if (audioPerm)
            _quickTile(
              icon: muted ? Icons.volume_off_rounded : Icons.volume_up_rounded,
              label: _text(context, 'Sound', '声音'),
              active: !muted,
              onTap: onToggleAudio,
            ),
          if (canViewOnly)
            _quickTile(
              icon: Icons.visibility_rounded,
              label: _text(context, 'Watch', '仅观看'),
              active: ffiModel.viewOnly,
              onTap: onToggleViewOnly,
            ),
          if (!isWeb)
            _quickTile(
              icon: Icons.chat_bubble_outline_rounded,
              label: translate('Chat'),
              active: false,
              onTap: onOpenChat,
            ),
          _quickTile(
            icon: Icons.fit_screen_rounded,
            label: _text(context, 'Reset', '重设画布'),
            active: false,
            onTap: onResetCanvas,
          ),
        ],
      ),
    );
  }

  Widget _quickTile({
    required IconData icon,
    required String label,
    required bool active,
    bool danger = false,
    required VoidCallback onTap,
  }) {
    final bg =
        active ? MobileUUColors.accentRemote : MobileUUColors.remoteTileBg;
    return Padding(
      padding: const EdgeInsets.only(right: 8),
      child: Material(
        color: bg,
        borderRadius: BorderRadius.circular(12),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: SizedBox(
            width: 68,
            height: 62,
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Icon(
                  icon,
                  size: 22,
                  color: danger ? const Color(0xFFFF7A7A) : Colors.white,
                ),
                const SizedBox(height: 5),
                Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 11,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// First-level multi-monitor switcher strip inside [MobileControlCenterOverlay].
class MobileInlineDisplayStrip extends StatelessWidget {
  final String peerId;
  final FfiModel ffiModel;
  final VoidCallback onSwitched;

  const MobileInlineDisplayStrip({
    super.key,
    required this.peerId,
    required this.ffiModel,
    required this.onSwitched,
  });

  @override
  Widget build(BuildContext context) {
    final pi = ffiModel.pi;
    final privacyState = PrivacyModeState.find(peerId);
    if (pi.displays.length <= 1 || pi.currentDisplay == kAllDisplayValue) {
      return const SizedBox.shrink();
    }
    if (privacyState.value.isNotEmpty &&
        !allowDisplaySwitchInPrivacyMode(pi, privacyState.value)) {
      return const SizedBox.shrink();
    }
    return Padding(
      padding: const EdgeInsets.only(top: 12),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
        decoration: BoxDecoration(
          color: MobileUUColors.remoteCardBg,
          borderRadius: BorderRadius.circular(12),
        ),
        child: Row(
          children: [
            Text(
              mobileLocaleText(
                context,
                en: 'Display',
                zh: '屏幕',
                localeOverride: localeName,
              ),
              style: const TextStyle(
                color: MobileUUColors.remoteTextMuted,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: List.generate(pi.displays.length, (i) {
                    final active = i == pi.currentDisplay;
                    return Padding(
                      padding: const EdgeInsets.only(right: 6),
                      child: InkWell(
                        onTap: () {
                          if (active) return;
                          openMonitorInTheSameTab(i, gFFI, pi);
                          onSwitched();
                        },
                        borderRadius: BorderRadius.circular(8),
                        child: Container(
                          width: 34,
                          height: 26,
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color: active
                                ? MobileUUColors.accentRemote
                                : MobileUUColors.remoteSegmentTrack,
                            borderRadius: BorderRadius.circular(8),
                          ),
                          child: Text(
                            '${i + 1}',
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 12.5,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ),
                    );
                  }),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Pure-black 4-action quick dock placed along the right edge (landscape)
/// or bottom edge (portrait) of [MobileControlCenterOverlay].
class MobileControlQuickDock extends StatelessWidget {
  final bool isVertical;
  final FfiModel ffiModel;
  final bool isOnMainPanel;
  final bool keyboardVisible;
  final VoidCallback onSelectControls;
  final VoidCallback onToggleKeyboard;
  final VoidCallback onShowDesktop;
  final VoidCallback onHide;

  const MobileControlQuickDock({
    super.key,
    required this.isVertical,
    required this.ffiModel,
    required this.isOnMainPanel,
    required this.keyboardVisible,
    required this.onSelectControls,
    required this.onToggleKeyboard,
    required this.onShowDesktop,
    required this.onHide,
  });

  String _text(BuildContext context, String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  @override
  Widget build(BuildContext context) {
    final canInput = !ffiModel.viewOnly && ffiModel.keyboard;
    final items = <Widget>[
      _dockButton(
        icon: Icons.tune_rounded,
        label: _text(context, 'Controls', '操作'),
        active: isOnMainPanel,
        onTap: onSelectControls,
      ),
      if (canInput)
        _dockButton(
          icon: Icons.keyboard_rounded,
          label: translate('Keyboard'),
          active: keyboardVisible,
          onTap: onToggleKeyboard,
        ),
      if (canInput && ffiModel.isPeerAndroid)
        _dockButton(
          icon: Icons.build_rounded,
          label: _text(context, 'Mobile', '按键'),
          active: false,
          onTap: () {
            onHide();
            gFFI.dialogManager.toggleMobileActionsOverlay(ffi: gFFI);
          },
        )
      else if (canInput)
        _dockButton(
          icon: Icons.desktop_windows_outlined,
          label: _text(context, 'Desktop', '桌面'),
          active: false,
          onTap: onShowDesktop,
        ),
      _dockButton(
        icon: isVertical
            ? Icons.chevron_right_rounded
            : Icons.keyboard_arrow_down_rounded,
        label: _text(context, 'Hide', '收起'),
        active: false,
        onTap: onHide,
      ),
    ];

    return isVertical
        ? Column(
            mainAxisAlignment: MainAxisAlignment.spaceEvenly,
            children: items,
          )
        : Row(
            mainAxisAlignment: MainAxisAlignment.spaceEvenly,
            children: items,
          );
  }

  Widget _dockButton({
    required IconData icon,
    required String label,
    required bool active,
    required VoidCallback onTap,
  }) {
    final color = active ? MobileUUColors.accentRemote : Colors.white;
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(10),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 20, color: color),
            const SizedBox(height: 3),
            Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: color,
                fontSize: 10.5,
                fontWeight: active ? FontWeight.w600 : FontWeight.w500,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
