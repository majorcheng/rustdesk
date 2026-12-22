import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/animated_rotation_widget.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/desktop/pages/desktop_setting_page.dart';
import 'package:flutter_hbb/desktop/pages/desktop_tab_page.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_peers_subfilters.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_uu_theme.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/server_model.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import 'desktop_uu_theme.dart';

/// Expandable "我的设备" sidebar tree mirroring UU Remote Desktop.
class DesktopSidebarDevicesTree extends StatefulWidget {
  final String? selectedPeerId;
  final ValueChanged<(Peer peer, PeerTabIndex tab)?> onSelectDevice;

  const DesktopSidebarDevicesTree({
    super.key,
    required this.selectedPeerId,
    required this.onSelectDevice,
  });

  @override
  State<DesktopSidebarDevicesTree> createState() =>
      _DesktopSidebarDevicesTreeState();
}

class _DesktopSidebarDevicesTreeState extends State<DesktopSidebarDevicesTree> {
  bool _expanded = true;
  late final Listenable _peersListenable;

  @override
  void initState() {
    super.initState();
    _peersListenable = allPeerModelsListenable();
    _peersListenable.addListener(_onChanged);
  }

  @override
  void dispose() {
    _peersListenable.removeListener(_onChanged);
    super.dispose();
  }

  void _onChanged() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    final devices = collectAllTabPeerItems(gFFI.peerTabModel).toList()
      ..sort((a, b) => a.online == b.online ? 0 : (a.online ? -1 : 1));
    final quick = devices.take(8);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        InkWell(
          onTap: () => setState(() => _expanded = !_expanded),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 10, 14, 6),
            child: Row(
              children: [
                Icon(Icons.devices_rounded,
                    size: 16, color: colors.textSecondary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    mobileLocaleText(
                      context,
                      en: 'My Devices',
                      zh: '我的设备',
                      localeOverride: localeName,
                    ),
                    style: TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w600,
                      color: colors.textPrimary,
                    ),
                  ),
                ),
                AnimatedRotation(
                  turns: _expanded ? 0.0 : 0.5,
                  duration: const Duration(milliseconds: 150),
                  child: Icon(
                    Icons.keyboard_arrow_up_rounded,
                    size: 17,
                    color: colors.textTertiary,
                  ),
                ),
              ],
            ),
          ),
        ),
        if (_expanded) ...[
          DesktopSidebarItem(
            selected: widget.selectedPeerId == null,
            leading: const Padding(
              padding: EdgeInsets.only(left: 11),
              child: Icon(
                Icons.grid_view_rounded,
                size: 16,
                color: DesktopUUColors.accent,
              ),
            ),
            label: mobileLocaleText(
              context,
              en: 'All Devices',
              zh: '全部设备',
              localeOverride: localeName,
            ),
            onTap: () => widget.onSelectDevice(null),
          ),
          ...quick.map((item) {
            final (peer, tab) = item.payload;
            final online = item.online;
            return DesktopSidebarItem(
              selected: widget.selectedPeerId == peer.id,
              muted: !online,
              leading: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  SizedBox(
                    width: 11,
                    child: online
                        ? Container(
                            width: 6,
                            height: 6,
                            decoration: const BoxDecoration(
                              color: DesktopUUColors.onlineGreen,
                              shape: BoxShape.circle,
                            ),
                          )
                        : const SizedBox.shrink(),
                  ),
                  Container(
                    width: 18,
                    height: 18,
                    decoration: BoxDecoration(
                      color: online
                          ? DesktopUUColors.accent
                          : DesktopUUColors.offlineBadge,
                      borderRadius: BorderRadius.circular(5),
                    ),
                    alignment: Alignment.center,
                    child: Icon(
                      mobilePeerOsIcon(peer.platform),
                      size: 12,
                      color: Colors.white,
                    ),
                  ),
                ],
              ),
              label: item.displayTitle,
              onTap: () => widget.onSelectDevice((peer, tab)),
              onDoubleTap: () => connectInPeerTab(context, peer, tab),
            );
          }),
        ],
      ],
    );
  }
}

/// Local computer ID and one-time password card inside the left sidebar.
class DesktopLocalDesktopCard extends StatelessWidget {
  const DesktopLocalDesktopCard({super.key});

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    return Consumer<ServerModel>(
      builder: (context, model, _) {
        final showOneTime = model.approveMode != 'click' &&
            model.verificationMethod != kUsePermanentPassword;
        void copy(String text) {
          Clipboard.setData(ClipboardData(text: text));
          showToast(translate('Copied'));
        }

        return Container(
          margin: const EdgeInsets.fromLTRB(12, 8, 12, 6),
          padding: const EdgeInsets.fromLTRB(12, 11, 10, 11),
          decoration: BoxDecoration(
            color: colors.cardBg,
            borderRadius: BorderRadius.circular(12),
            border: Border.all(color: colors.cardBorder),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Text(
                    translate('Your Desktop'),
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w600,
                      color: colors.textSecondary,
                    ),
                  ),
                  const Spacer(),
                  Tooltip(
                    message: translate('Copy to clipboard'),
                    child: InkWell(
                      borderRadius: BorderRadius.circular(6),
                      onTap: () => copy(model.serverId.text),
                      child: const Padding(
                        padding: EdgeInsets.all(3),
                        child: Icon(Icons.copy_rounded,
                            size: 14, color: DesktopUUColors.accent),
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 4),
              GestureDetector(
                onDoubleTap: () => copy(model.serverId.text),
                child: TextFormField(
                  controller: model.serverId,
                  readOnly: true,
                  decoration: const InputDecoration(
                    isDense: true,
                    filled: false,
                    border: InputBorder.none,
                    contentPadding: EdgeInsets.symmetric(vertical: 2),
                  ),
                  style: TextStyle(
                    fontSize: 20,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 0.4,
                    color: colors.textPrimary,
                  ),
                ).workaroundFreezeLinuxMint(),
              ),
              Divider(height: 16, color: colors.divider),
              Text(
                translate('One-time Password'),
                style: TextStyle(fontSize: 11.5, color: colors.textSecondary),
              ),
              const SizedBox(height: 2),
              Row(
                children: [
                  Expanded(
                    child: GestureDetector(
                      onDoubleTap: () {
                        if (showOneTime) copy(model.serverPasswd.text);
                      },
                      child: TextFormField(
                        controller: model.serverPasswd,
                        readOnly: true,
                        decoration: const InputDecoration(
                          isDense: true,
                          filled: false,
                          border: InputBorder.none,
                          contentPadding: EdgeInsets.symmetric(vertical: 2),
                        ),
                        style: TextStyle(
                          fontSize: 14.5,
                          fontWeight: FontWeight.w600,
                          color: colors.textPrimary,
                        ),
                      ).workaroundFreezeLinuxMint(),
                    ),
                  ),
                  if (showOneTime)
                    AnimatedRotationWidget(
                      onPressed: () => bind.mainUpdateTemporaryPassword(),
                      child: Tooltip(
                        message: translate('Refresh Password'),
                        child: Padding(
                          padding: const EdgeInsets.all(3),
                          child: Icon(Icons.refresh_rounded,
                              size: 17, color: colors.textSecondary),
                        ),
                      ),
                    ),
                  if (!bind.isDisableSettings())
                    Tooltip(
                      message: translate('Change Password'),
                      child: InkWell(
                        borderRadius: BorderRadius.circular(6),
                        onTap: () => DesktopSettingPage.switch2page(
                            SettingsTabKey.safety),
                        child: Padding(
                          padding: const EdgeInsets.all(3),
                          child: Icon(Icons.edit_outlined,
                              size: 16, color: colors.textSecondary),
                        ),
                      ),
                    ),
                ],
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Refined sidebar notice card for permissions, updates, and daemon install.
class DesktopSidebarNoticeCard extends StatelessWidget {
  final String title;
  final String content;
  final String btnText;
  final VoidCallback onPressed;
  final String? help;
  final String? link;
  final VoidCallback? onClose;

  const DesktopSidebarNoticeCard({
    super.key,
    required this.title,
    required this.content,
    required this.btnText,
    required this.onPressed,
    this.help,
    this.link,
    this.onClose,
  });

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    final isWarning = title == 'Permissions' || title == 'Warning';
    final bg = isWarning
        ? (colors.isDark
            ? DesktopUUColors.warningBgDark
            : DesktopUUColors.warningBgLight)
        : colors.cardBg;
    final accent =
        isWarning ? DesktopUUColors.warningAccent : DesktopUUColors.accent;

    return Container(
      margin: const EdgeInsets.fromLTRB(12, 8, 12, 6),
      padding: const EdgeInsets.fromLTRB(12, 11, 12, 12),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: accent.withAlpha(64)),
      ),
      child: Stack(
        children: [
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (title.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(bottom: 4, right: 20),
                  child: Row(
                    children: [
                      Icon(
                        isWarning
                            ? Icons.shield_outlined
                            : Icons.info_outline_rounded,
                        size: 15,
                        color: accent,
                      ),
                      const SizedBox(width: 5),
                      Expanded(
                        child: Text(
                          translate(title),
                          style: TextStyle(
                            color: accent,
                            fontWeight: FontWeight.w700,
                            fontSize: 12.5,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              if (content.isNotEmpty)
                Padding(
                  padding: EdgeInsets.only(
                    bottom: btnText.isNotEmpty ? 10 : 0,
                    right: title.isEmpty && onClose != null ? 20 : 0,
                  ),
                  child: Text(
                    translate(content),
                    style: TextStyle(
                      height: 1.4,
                      color: colors.textSecondary,
                      fontSize: 12,
                    ),
                  ),
                ),
              if (btnText.isNotEmpty)
                SizedBox(
                  width: double.infinity,
                  height: 32,
                  child: ElevatedButton(
                    onPressed: onPressed,
                    style: ElevatedButton.styleFrom(
                      backgroundColor: accent,
                      foregroundColor: Colors.white,
                      elevation: 0,
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(8),
                      ),
                    ),
                    child: Text(
                      translate(btnText),
                      style: const TextStyle(
                        fontSize: 12.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
              if (help != null && link != null)
                Align(
                  alignment: Alignment.center,
                  child: Padding(
                    padding: const EdgeInsets.only(top: 6),
                    child: InkWell(
                      onTap: () => launchUrl(Uri.parse(link!)),
                      child: Text(
                        translate(help!),
                        style: TextStyle(
                          decoration: TextDecoration.underline,
                          color: accent,
                          fontSize: 11.5,
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
          if (onClose != null)
            Positioned(
              top: -6,
              right: -6,
              child: IconButton(
                padding: EdgeInsets.zero,
                constraints: const BoxConstraints(minWidth: 24, minHeight: 24),
                icon: Icon(Icons.close_rounded,
                    size: 16, color: colors.textTertiary),
                onPressed: onClose,
              ),
            ),
        ],
      ),
    );
  }
}

/// Pinned bottom footer for desktop settings entry.
class DesktopSidebarFooter extends StatelessWidget {
  const DesktopSidebarFooter({super.key});

  @override
  Widget build(BuildContext context) {
    final colors = DesktopUUColors.of(context);
    if (bind.isDisableSettings()) return const SizedBox.shrink();
    return Container(
      decoration: BoxDecoration(
        border: Border(top: BorderSide(color: colors.divider)),
      ),
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: DesktopSidebarItem(
        selected: false,
        leading: Icon(Icons.settings_outlined,
            size: 18, color: colors.textSecondary),
        label: translate('Settings'),
        onTap: DesktopTabPage.onAddSetting,
      ),
    );
  }
}
