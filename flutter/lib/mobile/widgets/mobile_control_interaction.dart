import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';

import 'mobile_uu_theme.dart';

/// UU Remote's signature unified Interaction Mode card:
/// Top 2-segment Touch / Mouse switcher with contextual nested switches and
/// plain-language hints underneath.
class MobileInteractionCard extends StatefulWidget {
  final FfiModel ffiModel;
  final CanvasModel canvasModel;
  final VoidCallback onOpenGestureGuide;

  const MobileInteractionCard({
    super.key,
    required this.ffiModel,
    required this.canvasModel,
    required this.onOpenGestureGuide,
  });

  @override
  State<MobileInteractionCard> createState() => _MobileInteractionCardState();
}

class _MobileInteractionCardState extends State<MobileInteractionCard> {
  String _text(String en, String zh) {
    return mobileLocaleText(
      context,
      en: en,
      zh: zh,
      localeOverride: localeName,
    );
  }

  @override
  Widget build(BuildContext context) {
    final ffiModel = widget.ffiModel;
    final canvasModel = widget.canvasModel;
    final touchMode = ffiModel.touchMode;
    final vm = ffiModel.virtualMouseMode;

    return Container(
      decoration: BoxDecoration(
        color: MobileUUColors.remoteCardBg,
        borderRadius: BorderRadius.circular(14),
      ),
      padding: const EdgeInsets.all(10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _buildModeSwitcher(ffiModel, touchMode),
          const SizedBox(height: 10),
          _modeSwitchRow(
            title: translate('Show virtual mouse'),
            subtitle: touchMode
                ? _text(
                    'Show floating pointer helper for fine clicks',
                    '显示悬浮鼠标辅助，精准点选小图标与右键菜单',
                  )
                : _text(
                    'Show on-screen mouse buttons and scroll wheel',
                    '显示屏幕鼠标按键与滚轮，单手拖动更顺手',
                  ),
            value: vm.showVirtualMouse,
            onChanged: (_) async {
              await vm.toggleVirtualMouse();
              if (!vm.showVirtualMouse) {
                gFFI.inputModel.setRelativeMouseMode(false);
              }
              if (mounted) setState(() {});
            },
          ),
          if (touchMode && vm.showVirtualMouse) _buildSizeSlider(vm),
          if (!touchMode && vm.showVirtualMouse)
            _modeSwitchRow(
              title: translate('Show virtual joystick'),
              value: vm.showVirtualJoystick,
              onChanged: (_) async {
                await vm.toggleVirtualJoystick();
                if (!vm.showVirtualJoystick) {
                  gFFI.inputModel.setRelativeMouseMode(false);
                }
                if (mounted) setState(() {});
              },
            ),
          if (!touchMode && vm.showVirtualMouse && vm.showVirtualJoystick)
            Obx(
              () => _modeSwitchRow(
                title: translate('Relative mouse mode'),
                value: gFFI.inputModel.relativeMouseMode.value,
                onChanged: (v) => gFFI.inputModel.setRelativeMouseMode(v),
              ),
            ),
          _modeSwitchRow(
            title: translate('Lock canvas'),
            subtitle: _text(
              'Prevent accidental zoom or pan while working',
              '锁定画面缩放与平移，避免操作时误触偏移',
            ),
            value: canvasModel.locked,
            onChanged: (v) {
              canvasModel.setLocked(v);
              setState(() {});
            },
          ),
          const Divider(height: 14, color: MobileUUColors.remoteBorder),
          InkWell(
            onTap: widget.onOpenGestureGuide,
            borderRadius: BorderRadius.circular(8),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
              child: Row(
                children: [
                  const Icon(
                    Icons.touch_app_outlined,
                    size: 16,
                    color: MobileUUColors.remoteTextMuted,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      _text('Gesture guide', '手势说明'),
                      style: const TextStyle(
                        color: Colors.white,
                        fontSize: 13,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                  ),
                  const Icon(
                    Icons.chevron_right_rounded,
                    size: 18,
                    color: MobileUUColors.remoteTextMuted,
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildModeSwitcher(FfiModel ffiModel, bool touchMode) {
    return Container(
      padding: const EdgeInsets.all(3),
      decoration: BoxDecoration(
        color: MobileUUColors.remoteSegmentTrack,
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        children: [
          _modeSegment(
            label: translate('Touch mode'),
            active: touchMode,
            onTap: () {
              if (!touchMode) {
                ffiModel.toggleTouchMode();
                bind.mainSetLocalOption(key: kOptionTouchMode, value: 'Y');
                gFFI.inputModel.setRelativeMouseMode(false);
                setState(() {});
              }
            },
          ),
          _modeSegment(
            label: translate('Mouse mode'),
            active: !touchMode,
            onTap: () {
              if (touchMode) {
                ffiModel.toggleTouchMode();
                bind.mainSetLocalOption(key: kOptionTouchMode, value: 'N');
                setState(() {});
              }
            },
          ),
        ],
      ),
    );
  }

  Widget _modeSegment({
    required String label,
    required bool active,
    required VoidCallback onTap,
  }) {
    return Expanded(
      child: GestureDetector(
        onTap: onTap,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 160),
          padding: const EdgeInsets.symmetric(vertical: 8),
          decoration: BoxDecoration(
            color: active ? MobileUUColors.accentRemote : Colors.transparent,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: active ? Colors.white : MobileUUColors.remoteTextMuted,
                  fontSize: 13,
                  fontWeight: active ? FontWeight.w600 : FontWeight.w500,
                ),
              ),
              const SizedBox(height: 3),
              Container(
                width: active ? 18 : 0,
                height: 2,
                decoration: BoxDecoration(
                  color: Colors.white,
                  borderRadius: BorderRadius.circular(1),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildSizeSlider(VirtualMouseMode vm) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(4, 2, 4, 6),
      child: Row(
        children: [
          Text(
            translate('Small'),
            style: const TextStyle(
              color: MobileUUColors.remoteTextMuted,
              fontSize: 11,
            ),
          ),
          Expanded(
            child: Slider(
              value: vm.virtualMouseScale,
              min: 0.8,
              max: 1.8,
              divisions: 10,
              activeColor: MobileUUColors.accentRemote,
              inactiveColor: MobileUUColors.remoteSegmentTrack,
              onChanged: (v) {
                vm.setVirtualMouseScale(v);
                setState(() {});
              },
            ),
          ),
          Text(
            translate('Large'),
            style: const TextStyle(
              color: MobileUUColors.remoteTextMuted,
              fontSize: 11,
            ),
          ),
        ],
      ),
    );
  }

  Widget _modeSwitchRow({
    required String title,
    String? subtitle,
    required bool value,
    required ValueChanged<bool> onChanged,
  }) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 13.5,
                    fontWeight: FontWeight.w500,
                  ),
                ),
                if (subtitle != null && subtitle.isNotEmpty) ...[
                  const SizedBox(height: 2),
                  Text(
                    subtitle,
                    style: const TextStyle(
                      color: MobileUUColors.remoteTextMuted,
                      fontSize: 11,
                      height: 1.3,
                    ),
                  ),
                ],
              ],
            ),
          ),
          const SizedBox(width: 8),
          Switch.adaptive(
            value: value,
            activeTrackColor: MobileUUColors.accentRemote,
            thumbColor: WidgetStateProperty.all(Colors.white),
            onChanged: onChanged,
          ),
        ],
      ),
    );
  }
}
