import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/dialog.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

import 'mobile_uu_theme.dart';

/// Opens the UU-styled "More" bottom action sheet for [MobilePeerDetailPage].
Future<void> showMobilePeerMoreSheet({
  required BuildContext context,
  required Peer peer,
  required PeerTabIndex tab,
  required bool forceAlwaysRelay,
  required Future<void> Function(bool) onToggleForceRelay,
  required VoidCallback onRequestApproval,
  required VoidCallback onForgetPassword,
  required VoidCallback onConfirmDelete,
}) {
  final colors = MobileUUColors.of(context);
  final canAddToAb =
      gFFI.userModel.isLogin && gFFI.abModel.addressBooksCanWrite().isNotEmpty;
  final canDelete = tab != PeerTabIndex.group &&
      (tab != PeerTabIndex.ab || gFFI.abModel.current.canWrite());

  var relayValue = forceAlwaysRelay;

  return showModalBottomSheet<void>(
    context: context,
    backgroundColor: Colors.transparent,
    builder: (sheetCtx) => StatefulBuilder(
      builder: (sheetCtx, setSheetState) {
        return Container(
          decoration: BoxDecoration(
            color: colors.scaffoldBg,
            borderRadius: const BorderRadius.vertical(top: Radius.circular(22)),
          ),
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 18),
          child: SafeArea(
            top: false,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Container(
                  width: 36,
                  height: 4,
                  decoration: BoxDecoration(
                    color: colors.divider,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
                const SizedBox(height: 14),
                Container(
                  decoration: BoxDecoration(
                    color: colors.cardBg,
                    borderRadius: BorderRadius.circular(16),
                  ),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (!isWeb)
                        SwitchListTile(
                          value: relayValue,
                          activeTrackColor: MobileUUColors.accent,
                          thumbColor: WidgetStateProperty.all(Colors.white),
                          secondary: Icon(
                            Icons.hub_outlined,
                            color: colors.textSecondary,
                          ),
                          title: Text(
                            translate('Always connect via relay'),
                            style: TextStyle(
                              fontSize: 14.5,
                              color: colors.textPrimary,
                            ),
                          ),
                          onChanged: (v) async {
                            relayValue = v;
                            await onToggleForceRelay(v);
                            setSheetState(() {});
                          },
                        ),
                      _sheetTile(
                        colors: colors,
                        icon: Icons.verified_user_outlined,
                        title: translate('Request approval'),
                        onTap: () {
                          Navigator.of(sheetCtx).pop();
                          onRequestApproval();
                        },
                      ),
                      if (canAddToAb)
                        _sheetTile(
                          colors: colors,
                          icon: Icons.bookmark_add_outlined,
                          title: translate('Add to address book'),
                          onTap: () {
                            Navigator.of(sheetCtx).pop();
                            addPeersToAbDialog([Peer.copy(peer)]);
                          },
                        ),
                      if (tab == PeerTabIndex.ab &&
                          gFFI.abModel.currentAbTags.isNotEmpty)
                        _sheetTile(
                          colors: colors,
                          icon: Icons.label_outline_rounded,
                          title: translate('Edit Tag'),
                          onTap: () {
                            Navigator.of(sheetCtx).pop();
                            editAbTagDialog(peer.tags, (selectedTags) async {
                              await gFFI.abModel.changeTagForPeers(
                                [peer.id],
                                selectedTags,
                              );
                              showToast(translate('Successful'));
                            });
                          },
                        ),
                      _sheetTile(
                        colors: colors,
                        icon: Icons.lock_reset_rounded,
                        title: translate('Forget Password'),
                        onTap: () {
                          Navigator.of(sheetCtx).pop();
                          onForgetPassword();
                        },
                      ),
                      if (canDelete)
                        _sheetTile(
                          colors: colors,
                          icon: Icons.delete_outline_rounded,
                          title: translate('Delete'),
                          isDanger: true,
                          onTap: () {
                            Navigator.of(sheetCtx).pop();
                            onConfirmDelete();
                          },
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        );
      },
    ),
  );
}

Widget _sheetTile({
  required MobileUUColors colors,
  required IconData icon,
  required String title,
  required VoidCallback onTap,
  bool isDanger = false,
}) {
  final fg = isDanger ? MobileUUColors.danger : colors.textPrimary;
  return ListTile(
    dense: true,
    leading: Icon(icon, size: 21, color: isDanger ? fg : colors.textSecondary),
    title: Text(
      title,
      style: TextStyle(fontSize: 14.5, color: fg, fontWeight: FontWeight.w500),
    ),
    onTap: onTap,
  );
}

/// Clean white metadata card displayed beneath the quick actions grid.
class MobilePeerInfoCard extends StatelessWidget {
  final Peer peer;
  final String displayHost;

  const MobilePeerInfoCard({
    super.key,
    required this.peer,
    required this.displayHost,
  });

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    final formattedId = formatID(peer.id);

    return Container(
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(16),
      ),
      padding: const EdgeInsets.all(14),
      child: Column(
        children: [
          _infoRow(
            colors: colors,
            label: translate('ID'),
            value: formattedId,
            trailing: InkWell(
              onTap: () {
                Clipboard.setData(ClipboardData(text: peer.id));
                showToast(translate('Copy to clipboard'));
              },
              borderRadius: BorderRadius.circular(8),
              child: const Padding(
                padding: EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                child: Icon(
                  Icons.copy_rounded,
                  size: 16,
                  color: MobileUUColors.accent,
                ),
              ),
            ),
          ),
          if (displayHost.isNotEmpty) ...[
            Divider(height: 18, color: colors.divider),
            _infoRow(
              colors: colors,
              label: mobileLocaleText(
                context,
                en: 'Host',
                zh: '主机',
                localeOverride: localeName,
              ),
              value: displayHost,
            ),
          ],
          Divider(height: 18, color: colors.divider),
          _infoRow(
            colors: colors,
            label: mobileLocaleText(
              context,
              en: 'System',
              zh: '系统',
              localeOverride: localeName,
            ),
            value: mobilePeerOsShortLabel(peer.platform),
          ),
          if (peer.note.isNotEmpty) ...[
            Divider(height: 18, color: colors.divider),
            _infoRow(
              colors: colors,
              label: mobileLocaleText(
                context,
                en: 'Note',
                zh: '备注',
                localeOverride: localeName,
              ),
              value: peer.note,
            ),
          ],
          if (peer.tags.isNotEmpty) ...[
            Divider(height: 18, color: colors.divider),
            _buildTagsRow(colors),
          ],
        ],
      ),
    );
  }

  Widget _buildTagsRow(MobileUUColors colors) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          translate('Tags'),
          style: TextStyle(fontSize: 13, color: colors.textSecondary),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Wrap(
            alignment: WrapAlignment.end,
            spacing: 6,
            runSpacing: 6,
            children: peer.tags.map((t) {
              final color = gFFI.abModel.getCurrentAbTagColor(t.toString());
              return Container(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                decoration: BoxDecoration(
                  color: color.withAlpha(32),
                  borderRadius: BorderRadius.circular(8),
                  border: Border.all(color: color.withAlpha(110)),
                ),
                child: Text(
                  t.toString(),
                  style: TextStyle(
                    fontSize: 11.5,
                    color: colors.textPrimary,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              );
            }).toList(growable: false),
          ),
        ),
      ],
    );
  }

  Widget _infoRow({
    required MobileUUColors colors,
    required String label,
    required String value,
    Widget? trailing,
  }) {
    return Row(
      children: [
        Text(
          label,
          style: TextStyle(fontSize: 13, color: colors.textSecondary),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Text(
            value,
            textAlign: TextAlign.end,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontSize: 13.5,
              fontWeight: FontWeight.w500,
              color: colors.textPrimary,
            ),
          ),
        ),
        if (trailing != null) ...[
          const SizedBox(width: 6),
          trailing,
        ],
      ],
    );
  }
}
