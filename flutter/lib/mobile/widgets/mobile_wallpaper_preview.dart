import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'mobile_uu_theme.dart';

/// Stylized OS desktop wallpaper preview. Deterministically varies wave
/// geometry per [seedId] so different machines remain visually recognizable.
class MobileDeviceWallpaperPreview extends StatelessWidget {
  final String seedId;
  final String platform;
  final bool online;
  final bool isHero;
  final String? onlineLabel;
  final String? heroCtaLabel;
  final String? heroSubtitle;

  const MobileDeviceWallpaperPreview({
    super.key,
    required this.seedId,
    required this.platform,
    required this.online,
    this.isHero = false,
    this.onlineLabel,
    this.heroCtaLabel,
    this.heroSubtitle,
  });

  List<Color> _paletteForOs(MobilePeerOs os, int variant) {
    switch (os) {
      case MobilePeerOs.windows:
        const palettes = [
          [Color(0xFF0A2463), Color(0xFF1F6FEB), Color(0xFF69C0FF)],
          [Color(0xFF0F2D59), Color(0xFF2874F0), Color(0xFF7AD7F0)],
          [Color(0xFF152C6B), Color(0xFF3587FE), Color(0xFF9CD4FF)],
        ];
        return palettes[variant % palettes.length];
      case MobilePeerOs.macos:
        const palettes = [
          [Color(0xFF1D2B64), Color(0xFF4B6CB7), Color(0xFFF39C82)],
          [Color(0xFF1A2A4F), Color(0xFF3B82C4), Color(0xFF8EC5FC)],
          [Color(0xFF2C2A5A), Color(0xFF5C6BC0), Color(0xFFE09F7D)],
        ];
        return palettes[variant % palettes.length];
      case MobilePeerOs.linux:
        const palettes = [
          [Color(0xFF102A3A), Color(0xFF1B6B7A), Color(0xFF4ECDC4)],
          [Color(0xFF16273B), Color(0xFF265C7E), Color(0xFF56B4D3)],
        ];
        return palettes[variant % palettes.length];
      case MobilePeerOs.android:
        const palettes = [
          [Color(0xFF14353C), Color(0xFF1F7A6E), Color(0xFF64DFAC)],
          [Color(0xFF19324A), Color(0xFF2A7B9B), Color(0xFF6DD5FA)],
        ];
        return palettes[variant % palettes.length];
      case MobilePeerOs.unknown:
        return const [Color(0xFF1B2B4B), Color(0xFF2E6CE6), Color(0xFF7CB8FF)];
    }
  }

  int _seedHash(String value) {
    var h = 17;
    for (var i = 0; i < value.length; i++) {
      h = (h * 31 + value.codeUnitAt(i)) & 0x7fffffff;
    }
    return h;
  }

  @override
  Widget build(BuildContext context) {
    final colors = MobileUUColors.of(context);
    final os = mobileDetectPeerOs(platform);
    final hash = _seedHash(seedId);
    final palette = _paletteForOs(os, hash);

    return Stack(
      fit: StackFit.expand,
      children: [
        CustomPaint(
          painter: _DesktopWallpaperPainter(
            colors: palette,
            phase: (hash % 100) / 100.0,
            isHero: isHero,
          ),
        ),
        if (isHero) _buildHeroOverlay(),
        if (!isHero && online && onlineLabel != null)
          Positioned(
            top: 7,
            left: 7,
            child: MobileOnlinePill(label: onlineLabel!),
          ),
        if (!online)
          Positioned.fill(
            child: ColoredBox(color: colors.offlineVeil),
          ),
      ],
    );
  }

  Widget _buildHeroOverlay() {
    return Stack(
      fit: StackFit.expand,
      children: [
        Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Container(
                width: 48,
                height: 48,
                decoration: BoxDecoration(
                  color: const Color(0x33FFFFFF),
                  borderRadius: BorderRadius.circular(14),
                  border: Border.all(color: const Color(0x4DFFFFFF)),
                ),
                child: Icon(
                  mobilePeerOsIcon(platform),
                  color: Colors.white,
                  size: 26,
                ),
              ),
              if (heroSubtitle != null && heroSubtitle!.isNotEmpty) ...[
                const SizedBox(height: 8),
                Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 10, vertical: 3),
                  decoration: BoxDecoration(
                    color: const Color(0x38000000),
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: Text(
                    heroSubtitle!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      color: Color(0xE6FFFFFF),
                      fontSize: 12,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ],
            ],
          ),
        ),
        Positioned(
          left: 0,
          right: 0,
          bottom: 0,
          height: 64,
          child: DecoratedBox(
            decoration: const BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                colors: [Color(0x00000000), Color(0x7A081224)],
              ),
            ),
            child: Align(
              alignment: Alignment.bottomCenter,
              child: Padding(
                padding: const EdgeInsets.only(bottom: 14),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      heroCtaLabel ?? 'Connect',
                      style: const TextStyle(
                        color: Colors.white,
                        fontSize: 16,
                        fontWeight: FontWeight.w600,
                        letterSpacing: 0.2,
                      ),
                    ),
                    const SizedBox(width: 2),
                    const Icon(
                      Icons.chevron_right_rounded,
                      color: Colors.white,
                      size: 20,
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _DesktopWallpaperPainter extends CustomPainter {
  final List<Color> colors;
  final double phase;
  final bool isHero;

  const _DesktopWallpaperPainter({
    required this.colors,
    required this.phase,
    required this.isHero,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final rect = Offset.zero & size;
    final bgPaint = Paint()
      ..shader = LinearGradient(
        begin: Alignment.topLeft,
        end: Alignment.bottomRight,
        colors: [colors[0], colors[1]],
      ).createShader(rect);
    canvas.drawRect(rect, bgPaint);

    final shift = (phase - 0.5) * size.width * 0.22;
    final glowCenter = Offset(size.width * 0.65 + shift, size.height * 0.36);
    final glowRadius = math.max(size.width, size.height) * 0.72;
    final glowPaint = Paint()
      ..shader = RadialGradient(
        colors: [
          colors[2].withAlpha(210),
          colors[1].withAlpha(90),
          colors[0].withAlpha(0),
        ],
        stops: const [0.0, 0.52, 1.0],
      ).createShader(Rect.fromCircle(center: glowCenter, radius: glowRadius));
    canvas.drawRect(rect, glowPaint);

    final ribbon1 = Path()
      ..moveTo(-size.width * 0.1, size.height * (0.78 + phase * 0.08))
      ..quadraticBezierTo(
        size.width * 0.38,
        size.height * (0.18 + phase * 0.12),
        size.width * 1.08,
        size.height * (0.56 - phase * 0.08),
      )
      ..lineTo(size.width * 1.1, size.height * 1.15)
      ..lineTo(-size.width * 0.1, size.height * 1.15)
      ..close();
    canvas.drawPath(
      ribbon1,
      Paint()..color = colors[2].withAlpha(isHero ? 74 : 88),
    );

    final ribbon2 = Path()
      ..moveTo(size.width * 0.08, size.height * 1.05)
      ..quadraticBezierTo(
        size.width * (0.55 - phase * 0.1),
        size.height * (0.42 + phase * 0.06),
        size.width * 1.05,
        size.height * 0.24,
      )
      ..lineTo(size.width * 1.1, size.height * 1.1)
      ..close();
    canvas.drawPath(
      ribbon2,
      Paint()..color = Colors.white.withAlpha(isHero ? 36 : 44),
    );

    if (!isHero) {
      final barHeight = math.max(4.0, size.height * 0.08);
      canvas.drawRect(
        Rect.fromLTWH(0, size.height - barHeight, size.width, barHeight),
        Paint()..color = const Color(0x38000000),
      );
    }
  }

  @override
  bool shouldRepaint(covariant _DesktopWallpaperPainter oldDelegate) {
    return oldDelegate.phase != phase ||
        oldDelegate.isHero != isHero ||
        oldDelegate.colors != colors;
  }
}
