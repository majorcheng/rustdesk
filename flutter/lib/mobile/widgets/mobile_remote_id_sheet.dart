import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/widgets/autocomplete.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

import 'mobile_uu_theme.dart';

/// Opens a UU-styled modal bottom sheet for entering a Remote ID directly,
/// keeping RustDesk's shared [IDTextEditingController] & autocomplete flow.
Future<void> showMobileRemoteIdSheet({
  required BuildContext context,
  required IDTextEditingController idController,
  required AllPeersLoader allPeersLoader,
  required void Function(String id, {bool isFileTransfer, bool isTerminal})
      onConnect,
  VoidCallback? onScanQr,
}) {
  if (allPeersLoader.needLoad) {
    allPeersLoader.getAllPeers();
  }
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    backgroundColor: Colors.transparent,
    builder: (sheetCtx) => _MobileRemoteIdSheetBody(
      idController: idController,
      allPeersLoader: allPeersLoader,
      onConnect: (id, {isFileTransfer = false, isTerminal = false}) {
        Navigator.of(sheetCtx).pop();
        onConnect(id, isFileTransfer: isFileTransfer, isTerminal: isTerminal);
      },
      onScanQr: onScanQr == null
          ? null
          : () {
              Navigator.of(sheetCtx).pop();
              onScanQr();
            },
    ),
  );
}

class _MobileRemoteIdSheetBody extends StatefulWidget {
  final IDTextEditingController idController;
  final AllPeersLoader allPeersLoader;
  final void Function(String id, {bool isFileTransfer, bool isTerminal})
      onConnect;
  final VoidCallback? onScanQr;

  const _MobileRemoteIdSheetBody({
    required this.idController,
    required this.allPeersLoader,
    required this.onConnect,
    this.onScanQr,
  });

  @override
  State<_MobileRemoteIdSheetBody> createState() =>
      _MobileRemoteIdSheetBodyState();
}

class _MobileRemoteIdSheetBodyState extends State<_MobileRemoteIdSheetBody> {
  final FocusNode _focusNode = FocusNode();
  late final TextEditingController _inputController;

  @override
  void initState() {
    super.initState();
    _inputController = TextEditingController(text: widget.idController.text);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _focusNode.requestFocus();
      _inputController.selection = TextSelection(
        baseOffset: 0,
        extentOffset: _inputController.text.length,
      );
    });
  }

  @override
  void dispose() {
    _focusNode.dispose();
    _inputController.dispose();
    super.dispose();
  }

  String get _cleanId => _inputController.text.replaceAll(' ', '').trim();

  List<Peer> _matchingPeers() {
    final raw = _inputController.text.trim();
    if (raw.isEmpty) {
      return widget.allPeersLoader.peers.take(4).toList(growable: false);
    }
    final compact = raw.replaceAll(' ', '').toLowerCase();
    final lower = raw.toLowerCase();
    final hits = widget.allPeersLoader.peers
        .where((p) {
          return p.id.toLowerCase().contains(compact) ||
              p.alias.toLowerCase().contains(lower) ||
              p.hostname.toLowerCase().contains(lower) ||
              p.username.toLowerCase().contains(lower);
        })
        .take(4)
        .toList(growable: false);
    widget.allPeersLoader.queryOnlines(hits);
    return hits;
  }

  Future<void> _pasteFromClipboard() async {
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final text = data?.text?.trim() ?? '';
    if (text.isEmpty || !mounted) return;
    setState(() {
      widget.idController.id = text;
      _inputController.text = widget.idController.text;
    });
  }

  void _triggerConnect({bool isFileTransfer = false, bool isTerminal = false}) {
    final id = _cleanId;
    if (id.isEmpty) return;
    widget.idController.id = id;
    widget.onConnect(
      id,
      isFileTransfer: isFileTransfer,
      isTerminal: isTerminal,
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    final bottomInset = MediaQuery.of(context).viewInsets.bottom;
    final suggestions = _matchingPeers();

    return Container(
      decoration: BoxDecoration(
        color: colors.scaffoldBg,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(22)),
      ),
      padding: EdgeInsets.fromLTRB(18, 12, 18, 18 + bottomInset),
      child: SafeArea(
        top: false,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Center(
              child: Container(
                width: 36,
                height: 4,
                decoration: BoxDecoration(
                  color: colors.divider,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            ),
            const SizedBox(height: 14),
            _buildHeader(colors),
            const SizedBox(height: 14),
            _buildInputCard(colors),
            const SizedBox(height: 12),
            _buildActionRow(colors),
            if (suggestions.isNotEmpty) ...[
              const SizedBox(height: 16),
              Text(
                translate('Recent sessions'),
                style: TextStyle(
                  fontSize: 12.5,
                  fontWeight: FontWeight.w600,
                  color: colors.textSecondary,
                ),
              ),
              const SizedBox(height: 8),
              ...suggestions.map((peer) => _buildSuggestionTile(colors, peer)),
            ],
          ],
        ),
      ),
    );
  }

  Widget _buildHeader(MobileUUColors colors) {
    return Row(
      children: [
        Expanded(
          child: Text(
            translate('Remote ID'),
            style: TextStyle(
              fontSize: 19,
              fontWeight: FontWeight.w700,
              color: colors.textPrimary,
            ),
          ),
        ),
        if (widget.onScanQr != null && !isWeb)
          InkWell(
            onTap: widget.onScanQr,
            borderRadius: BorderRadius.circular(18),
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 6),
              decoration: BoxDecoration(
                color: colors.pillMuted,
                borderRadius: BorderRadius.circular(18),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(
                    Icons.qr_code_scanner_rounded,
                    size: 16,
                    color: colors.textPrimary,
                  ),
                  const SizedBox(width: 4),
                  Text(
                    mobileLocaleText(
                      context,
                      en: 'Scan QR',
                      zh: '扫码',
                      localeOverride: localeName,
                    ),
                    style: TextStyle(
                      fontSize: 12.5,
                      fontWeight: FontWeight.w500,
                      color: colors.textPrimary,
                    ),
                  ),
                ],
              ),
            ),
          ),
      ],
    );
  }

  Widget _buildInputCard(MobileUUColors colors) {
    return Container(
      decoration: BoxDecoration(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: _focusNode.hasFocus ? MobileUUColors.accent : colors.divider,
          width: 1.2,
        ),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: _inputController,
              focusNode: _focusNode,
              autocorrect: false,
              enableSuggestions: false,
              keyboardType: TextInputType.visiblePassword,
              textInputAction: TextInputAction.go,
              inputFormatters: [IDTextInputFormatter()],
              onChanged: (v) {
                widget.idController.id = v;
                setState(() {});
              },
              onSubmitted: (_) => _triggerConnect(),
              style: TextStyle(
                fontSize: 22,
                fontWeight: FontWeight.w700,
                letterSpacing: 0.6,
                color: colors.textPrimary,
              ),
              decoration: InputDecoration(
                border: InputBorder.none,
                hintText: translate('Enter Remote ID'),
                hintStyle: TextStyle(
                  fontSize: 16,
                  fontWeight: FontWeight.w500,
                  color: colors.textTertiary,
                ),
              ),
            ),
          ),
          if (_inputController.text.isNotEmpty)
            IconButton(
              onPressed: () {
                setState(() {
                  _inputController.clear();
                  widget.idController.clear();
                });
              },
              icon: Icon(
                Icons.cancel_rounded,
                size: 20,
                color: colors.textTertiary,
              ),
            )
          else
            TextButton(
              onPressed: _pasteFromClipboard,
              style: TextButton.styleFrom(
                foregroundColor: MobileUUColors.accent,
                padding: const EdgeInsets.symmetric(horizontal: 8),
                minimumSize: const Size(0, 32),
              ),
              child: Text(
                translate('Paste'),
                style: const TextStyle(fontSize: 13.5),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildActionRow(MobileUUColors colors) {
    final enabled = _cleanId.isNotEmpty;
    return Row(
      children: [
        Expanded(
          flex: 5,
          child: SizedBox(
            height: 46,
            child: ElevatedButton.icon(
              onPressed: enabled ? () => _triggerConnect() : null,
              icon: const Icon(Icons.desktop_windows_rounded, size: 18),
              label: Text(
                translate('Connect'),
                style: const TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w600,
                ),
              ),
              style: ElevatedButton.styleFrom(
                backgroundColor: MobileUUColors.accent,
                foregroundColor: Colors.white,
                disabledBackgroundColor: colors.pillMuted,
                disabledForegroundColor: colors.textTertiary,
                elevation: 0,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(13),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 8),
        _buildSecondaryIconButton(
          colors: colors,
          icon: Icons.folder_copy_outlined,
          tooltip: translate('Transfer file'),
          enabled: enabled,
          onTap: () => _triggerConnect(isFileTransfer: true),
        ),
        if (!isTerminalMenuHidden()) ...[
          const SizedBox(width: 8),
          _buildSecondaryIconButton(
            colors: colors,
            icon: Icons.terminal_rounded,
            tooltip: translate('Terminal'),
            enabled: enabled,
            onTap: () => _triggerConnect(isTerminal: true),
          ),
        ],
      ],
    );
  }

  Widget _buildSecondaryIconButton({
    required MobileUUColors colors,
    required IconData icon,
    required String tooltip,
    required bool enabled,
    required VoidCallback onTap,
  }) {
    return Tooltip(
      message: tooltip,
      child: Material(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(13),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: enabled ? onTap : null,
          child: SizedBox(
            width: 46,
            height: 46,
            child: Icon(
              icon,
              size: 20,
              color: enabled ? colors.textPrimary : colors.textTertiary,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildSuggestionTile(MobileUUColors colors, Peer peer) {
    final title = peer.alias.isNotEmpty
        ? peer.alias
        : (peer.hostname.isNotEmpty ? peer.hostname : formatID(peer.id));
    final subtitle = peer.alias.isNotEmpty ? formatID(peer.id) : peer.username;
    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Material(
        color: colors.cardBg,
        borderRadius: BorderRadius.circular(12),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () {
            setState(() {
              widget.idController.id = peer.id;
              _inputController.text = widget.idController.text;
            });
          },
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
            child: Row(
              children: [
                MobilePlatformBadge(
                  platform: peer.platform,
                  muted: !peer.online,
                  size: 24,
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 14,
                          fontWeight: FontWeight.w600,
                          color: colors.textPrimary,
                        ),
                      ),
                      if (subtitle.isNotEmpty)
                        Text(
                          subtitle,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 11.5,
                            color: colors.textSecondary,
                          ),
                        ),
                    ],
                  ),
                ),
                Container(
                  width: 7,
                  height: 7,
                  decoration: BoxDecoration(
                    color: peer.online
                        ? MobileUUColors.onlineGreen
                        : colors.textTertiary.withAlpha(110),
                    shape: BoxShape.circle,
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
