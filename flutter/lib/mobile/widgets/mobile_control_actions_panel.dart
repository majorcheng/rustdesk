import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/toolbar.dart';
import 'package:flutter_hbb/mobile/widgets/gesture_help.dart';

import 'mobile_uu_theme.dart';

/// Dark frosted System & Session Actions sub-panel inside [MobileControlCenterOverlay].
class MobileActionsSubPanel extends StatelessWidget {
  final String peerId;
  final List<TTextMenu> mobilePeerActions;
  final VoidCallback onCloseDrawer;

  const MobileActionsSubPanel({
    super.key,
    required this.peerId,
    required this.mobilePeerActions,
    required this.onCloseDrawer,
  });

  @override
  Widget build(BuildContext context) {
    final menus = toolbarControls(context, peerId, gFFI);
    return Theme(
      data: ThemeData.dark(useMaterial3: false),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (mobilePeerActions.isNotEmpty) ...[
            _buildMenuCard(mobilePeerActions),
            const SizedBox(height: 12),
          ],
          _buildMenuCard(menus),
        ],
      ),
    );
  }

  Widget _buildMenuCard(List<TTextMenu> menus) {
    return Container(
      decoration: BoxDecoration(
        color: MobileUUColors.remoteCardBg,
        borderRadius: BorderRadius.circular(12),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: menus.map((item) {
          return InkWell(
            onTap: () {
              onCloseDrawer();
              item.onPressed?.call();
            },
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
              child: Row(
                children: [
                  Expanded(
                    child: DefaultTextStyle(
                      style: const TextStyle(
                        color: Colors.white,
                        fontSize: 13.5,
                      ),
                      child: item.child,
                    ),
                  ),
                  if (item.trailingIcon != null) item.trailingIcon!,
                ],
              ),
            ),
          );
        }).toList(growable: false),
      ),
    );
  }
}

/// Dark frosted gesture reference grid embedded inside [MobileControlCenterOverlay].
class MobileGestureGuideSubPanel extends StatelessWidget {
  final bool touchMode;

  const MobileGestureGuideSubPanel({super.key, required this.touchMode});

  @override
  Widget build(BuildContext context) {
    final entries = touchMode
        ? [
            (GestureIcons.iconMobileTouch, 'One-Finger Tap', 'Left Mouse'),
            (GestureIcons.iconGesturePressHold, 'One-Long Tap', 'Right Mouse'),
            (
              GestureIcons.iconGestureFSwipeRight,
              'One-Finger Move',
              'Mouse Drag'
            ),
            (
              GestureIcons.iconGestureFThreeFingers,
              'Three-Finger vertically',
              'Mouse Wheel'
            ),
            (GestureIcons.iconGestureFDrag, 'Two-Finger Move', 'Canvas Move'),
            (GestureIcons.iconGesturePinch, 'Pinch to Zoom', 'Canvas Zoom'),
          ]
        : [
            (GestureIcons.iconMobileTouch, 'One-Finger Tap', 'Left Mouse'),
            (GestureIcons.iconGesturePressHold, 'One-Long Tap', 'Right Mouse'),
            (
              GestureIcons.iconGestureFSwipeRight,
              'Double Tap & Move',
              'Mouse Drag'
            ),
            (
              GestureIcons.iconGestureFThreeFingers,
              'Three-Finger vertically',
              'Mouse Wheel'
            ),
            (GestureIcons.iconGestureFDrag, 'Two-Finger Move', 'Canvas Move'),
            (GestureIcons.iconGesturePinch, 'Pinch to Zoom', 'Canvas Zoom'),
          ];

    return GridView.builder(
      shrinkWrap: true,
      physics: const NeverScrollableScrollPhysics(),
      itemCount: entries.length,
      gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
        crossAxisCount: 2,
        mainAxisSpacing: 8,
        crossAxisSpacing: 8,
        childAspectRatio: 1.32,
      ),
      itemBuilder: (context, index) {
        final (icon, gestureKey, actionKey) = entries[index];
        return Container(
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(
            color: MobileUUColors.remoteCardBg,
            borderRadius: BorderRadius.circular(12),
          ),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 26, color: MobileUUColors.accentRemote),
              const SizedBox(height: 6),
              Text(
                translate(actionKey),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                textAlign: TextAlign.center,
                style: const TextStyle(
                  color: Colors.white,
                  fontSize: 12.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 2),
              Text(
                translate(gestureKey),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                textAlign: TextAlign.center,
                style: const TextStyle(
                  color: MobileUUColors.remoteTextMuted,
                  fontSize: 10.5,
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}
