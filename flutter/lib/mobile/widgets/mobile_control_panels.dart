import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/shared_state.dart';
import 'package:flutter_hbb/common/widgets/toolbar.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/pages/remote_page.dart';
import 'package:flutter_hbb/mobile/widgets/custom_scale_widget.dart';
import 'package:flutter_hbb/mobile/widgets/dialog.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';

import 'mobile_uu_theme.dart';

export 'mobile_control_actions_panel.dart';

/// Dark frosted Display & Quality sub-panel inside [MobileControlCenterOverlay].
class MobileDisplaySubPanel extends StatefulWidget {
  final String peerId;
  final VoidCallback onCloseDrawer;

  const MobileDisplaySubPanel({
    super.key,
    required this.peerId,
    required this.onCloseDrawer,
  });

  @override
  State<MobileDisplaySubPanel> createState() => _MobileDisplaySubPanelState();
}

class _MobileDisplaySubPanelState extends State<MobileDisplaySubPanel> {
  List<TRadioMenu<String>> _viewStyleRadios = [];
  List<TRadioMenu<String>> _qualityRadios = [];
  List<TRadioMenu<String>> _codecRadios = [];
  List<TToggleMenu> _cursorToggles = [];
  List<TToggleMenu> _displayToggles = [];
  List<TToggleMenu> _privacyMenus = [];
  String _viewStyle = '';
  String _quality = '';
  String _codec = '';
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _loadOptions();
  }

  Future<void> _loadOptions() async {
    final id = widget.peerId;
    final viewStyleRadios = await toolbarViewStyle(context, id, gFFI);
    final qualityRadios = await toolbarImageQuality(context, id, gFFI);
    final codecRadios = await toolbarCodec(context, id, gFFI);
    final cursorToggles = await toolbarCursor(context, id, gFFI);
    final displayToggles = await toolbarDisplayToggle(context, id, gFFI);

    final privacyState = PrivacyModeState.find(id);
    List<TToggleMenu> privacyMenus = [];
    if ((gFFI.ffiModel.pi.features.privacyMode && gFFI.ffiModel.keyboard) ||
        privacyState.isNotEmpty) {
      privacyMenus = toolbarPrivacyMode(privacyState, context, id, gFFI);
    }

    if (!mounted) return;
    setState(() {
      _viewStyleRadios = viewStyleRadios;
      _qualityRadios = qualityRadios;
      _codecRadios = codecRadios;
      _cursorToggles = cursorToggles;
      _displayToggles = displayToggles;
      _privacyMenus = privacyMenus;
      _viewStyle =
          viewStyleRadios.isNotEmpty ? viewStyleRadios[0].groupValue : '';
      _quality = qualityRadios.isNotEmpty ? qualityRadios[0].groupValue : '';
      _codec = codecRadios.isNotEmpty ? codecRadios[0].groupValue : '';
      _loading = false;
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

  @override
  Widget build(BuildContext context) {
    if (_loading) {
      return const Padding(
        padding: EdgeInsets.symmetric(vertical: 36),
        child: Center(
          child: SizedBox(
            width: 22,
            height: 22,
            child: CircularProgressIndicator(
              strokeWidth: 2,
              color: MobileUUColors.accentRemote,
            ),
          ),
        ),
      );
    }

    final pi = gFFI.ffiModel.pi;
    final privacyState = PrivacyModeState.find(widget.peerId);
    final connInfo = gFFI.ffiModel.getConnectionImageText();
    final resolutionMenu = getResolutionMenu(gFFI, widget.peerId);
    final virtualDisplayMenu = getVirtualDisplayMenu(gFFI, widget.peerId);

    return Theme(
      data: ThemeData.dark(useMaterial3: false),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (connInfo != null) _buildConnInfo(connInfo),
          if (pi.displays.length > 1 &&
              pi.currentDisplay != kAllDisplayValue &&
              (privacyState.isEmpty ||
                  allowDisplaySwitchInPrivacyMode(pi, privacyState.value))) ...[
            _sectionTitle(_text('Monitor', '屏幕切换')),
            _buildDisplaySelector(pi),
            const SizedBox(height: 12),
          ],
          if (_qualityRadios.isNotEmpty) ...[
            _sectionTitle(translate('Image Quality')),
            _buildRadioGroup(
              _qualityRadios,
              _quality,
              (v) => setState(() => _quality = v),
            ),
            const SizedBox(height: 12),
          ],
          if (_viewStyleRadios.isNotEmpty) ...[
            _sectionTitle(_text('View style', '画面比例')),
            _buildRadioGroup(
              _viewStyleRadios,
              _viewStyle,
              (v) => setState(() => _viewStyle = v),
            ),
            if (_viewStyle == kRemoteViewStyleCustom)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Container(
                  padding: const EdgeInsets.all(10),
                  decoration: BoxDecoration(
                    color: MobileUUColors.remoteCardBg,
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: MobileCustomScaleControls(ffi: gFFI),
                ),
              ),
            const SizedBox(height: 12),
          ],
          if (resolutionMenu != null || virtualDisplayMenu != null) ...[
            _sectionTitle(_text('Screen', '分辨率与扩展屏')),
            _darkCard([
              if (resolutionMenu != null)
                _actionRow(resolutionMenu.child, () {
                  widget.onCloseDrawer();
                  resolutionMenu.onPressed?.call();
                }),
              if (virtualDisplayMenu != null)
                _actionRow(virtualDisplayMenu.child, () {
                  widget.onCloseDrawer();
                  virtualDisplayMenu.onPressed?.call();
                }),
            ]),
            const SizedBox(height: 12),
          ],
          if (_codecRadios.isNotEmpty) ...[
            _sectionTitle(_text('Codec', '视频编码')),
            _buildRadioGroup(
              _codecRadios,
              _codec,
              (v) => setState(() => _codec = v),
            ),
            const SizedBox(height: 12),
          ],
          if (_privacyMenus.isNotEmpty) ...[
            _sectionTitle(translate('Privacy mode')),
            _darkCard([
              if (_privacyMenus.length == 1)
                _toggleRow(_privacyMenus[0])
              else
                _actionRow(
                  Text(translate('Privacy mode')),
                  () {
                    widget.onCloseDrawer();
                    setPrivacyModeDialog(
                      gFFI.dialogManager,
                      _privacyMenus,
                      privacyState,
                    );
                  },
                ),
            ]),
            const SizedBox(height: 12),
          ],
          if (_cursorToggles.isNotEmpty) ...[
            _sectionTitle(_text('Cursor', '光标')),
            _darkCard(_cursorToggles.map(_toggleRow).toList()),
            const SizedBox(height: 12),
          ],
          if (_displayToggles.isNotEmpty) ...[
            _sectionTitle(_text('Preferences', '显示与偏好')),
            _darkCard(_displayToggles.map(_toggleRow).toList()),
          ],
        ],
      ),
    );
  }

  Widget _buildConnInfo(Widget connInfo) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Container(
        width: double.infinity,
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: MobileUUColors.remoteCardBg,
          borderRadius: BorderRadius.circular(12),
        ),
        child: DefaultTextStyle(
          style: const TextStyle(color: Colors.white, fontSize: 12.5),
          child: connInfo,
        ),
      ),
    );
  }

  Widget _buildDisplaySelector(PeerInfo pi) {
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: List.generate(pi.displays.length, (i) {
        final selected = i == pi.currentDisplay;
        return InkWell(
          onTap: () {
            if (selected) return;
            openMonitorInTheSameTab(i, gFFI, pi);
            widget.onCloseDrawer();
          },
          borderRadius: BorderRadius.circular(10),
          child: Container(
            width: 44,
            height: 36,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: selected
                  ? MobileUUColors.accentRemote
                  : MobileUUColors.remoteCardBg,
              borderRadius: BorderRadius.circular(10),
            ),
            child: Text(
              '${i + 1}',
              style: const TextStyle(
                color: Colors.white,
                fontSize: 14,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
        );
      }),
    );
  }

  Widget _buildRadioGroup(
    List<TRadioMenu<String>> items,
    String current,
    ValueChanged<String> onSelected,
  ) {
    return _darkCard(
      items.map((e) {
        final active = e.value == current;
        return InkWell(
          onTap: e.onChanged == null
              ? null
              : () {
                  e.onChanged?.call(e.value);
                  onSelected(e.value);
                },
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            child: Row(
              children: [
                Expanded(
                  child: DefaultTextStyle(
                    style: TextStyle(
                      color: active ? Colors.white : const Color(0xFFD5D9E2),
                      fontSize: 13.5,
                      fontWeight: active ? FontWeight.w600 : FontWeight.w400,
                    ),
                    child: e.child,
                  ),
                ),
                Icon(
                  active
                      ? Icons.check_circle_rounded
                      : Icons.radio_button_unchecked_rounded,
                  size: 18,
                  color: active
                      ? MobileUUColors.accentRemote
                      : MobileUUColors.remoteTextMuted,
                ),
              ],
            ),
          ),
        );
      }).toList(growable: false),
    );
  }

  Widget _toggleRow(TToggleMenu menu) {
    final rxVal = menu.value.obs;
    return Obx(
      () => Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
        child: Row(
          children: [
            Expanded(
              child: DefaultTextStyle(
                style: const TextStyle(color: Colors.white, fontSize: 13.5),
                child: menu.child,
              ),
            ),
            Switch.adaptive(
              value: rxVal.value,
              activeTrackColor: MobileUUColors.accentRemote,
              thumbColor: WidgetStateProperty.all(Colors.white),
              onChanged: menu.onChanged == null
                  ? null
                  : (v) {
                      rxVal.value = v;
                      menu.onChanged?.call(v);
                    },
            ),
          ],
        ),
      ),
    );
  }

  Widget _actionRow(Widget child, VoidCallback onTap) {
    return InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
        child: Row(
          children: [
            Expanded(
              child: DefaultTextStyle(
                style: const TextStyle(color: Colors.white, fontSize: 13.5),
                child: child,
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
    );
  }

  Widget _sectionTitle(String text) {
    return Padding(
      padding: const EdgeInsets.only(left: 2, bottom: 6),
      child: Text(
        text,
        style: const TextStyle(
          color: MobileUUColors.remoteTextMuted,
          fontSize: 12,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }

  Widget _darkCard(List<Widget> children) {
    return Container(
      decoration: BoxDecoration(
        color: MobileUUColors.remoteCardBg,
        borderRadius: BorderRadius.circular(12),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(mainAxisSize: MainAxisSize.min, children: children),
    );
  }
}
