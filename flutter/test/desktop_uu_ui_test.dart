import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/desktop/widgets/desktop_peer_card.dart';
import 'package:flutter_hbb/desktop/widgets/desktop_uu_theme.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrap(Widget child, {ThemeMode mode = ThemeMode.light}) {
  return MaterialApp(
    themeMode: mode,
    theme: ThemeData.light(),
    darkTheme: ThemeData.dark(),
    home: Scaffold(body: Center(child: child)),
  );
}

void main() {
  group('DesktopUUColors and DesktopSidebarItem', () {
    testWidgets('resolves distinct light and dark surface palettes',
        (tester) async {
      DesktopUUColors? lightColors;
      DesktopUUColors? darkColors;

      await tester.pumpWidget(_wrap(Builder(builder: (context) {
        lightColors = DesktopUUColors.of(context);
        return const SizedBox.shrink();
      })));
      expect(lightColors?.shellBg, const Color(0xFFEEF2F5));
      expect(lightColors?.sheetBg, const Color(0xFFF9FBFC));
      expect(lightColors?.isDark, isFalse);

      await tester.pumpWidget(_wrap(
        Builder(builder: (context) {
          darkColors = DesktopUUColors.of(context);
          return const SizedBox.shrink();
        }),
        mode: ThemeMode.dark,
      ));
      await tester.pumpAndSettle();
      expect(darkColors?.shellBg, const Color(0xFF14171E));
      expect(darkColors?.sheetBg, const Color(0xFF1A1D25));
      expect(darkColors?.isDark, isTrue);
    });

    testWidgets('DesktopSidebarItem triggers tap and double-tap callbacks',
        (tester) async {
      var taps = 0;
      var doubleTaps = 0;
      await tester.pumpWidget(_wrap(SizedBox(
        width: 220,
        child: DesktopSidebarItem(
          leading: const Icon(Icons.devices_rounded, size: 16),
          label: 'Studio Mac',
          selected: true,
          onTap: () => taps += 1,
          onDoubleTap: () => doubleTaps += 1,
        ),
      )));

      expect(find.text('Studio Mac'), findsOneWidget);
      await tester.tap(find.text('Studio Mac'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(taps, 1);

      await tester.tap(find.text('Studio Mac'));
      await tester.pump(const Duration(milliseconds: 50));
      await tester.tap(find.text('Studio Mac'));
      await tester.pumpAndSettle();
      expect(doubleTaps, 1);
    });
  });

  group('DesktopUUPeerGridCard and DesktopUUPeerListRow', () {
    testWidgets('grid card renders status, hover connect pill, and actions',
        (tester) async {
      var tapped = 0;
      var doubleTapped = 0;
      Offset? menuPos;

      await tester.pumpWidget(_wrap(SizedBox(
        width: 248,
        height: 158,
        child: DesktopUUPeerGridCard(
          seedId: '987654321',
          title: 'Office Workstation',
          subtitle: 'major@workstation',
          platform: 'Windows',
          online: true,
          onlineLabel: '在线',
          connectLabel: '连接',
          sourceBadge: '收藏',
          onTap: () => tapped += 1,
          onDoubleTap: () => doubleTapped += 1,
          onOpenMenu: (pos) => menuPos = pos,
        ),
      )));

      expect(find.text('Office Workstation'), findsOneWidget);
      expect(find.text('在线'), findsOneWidget);
      expect(find.text('收藏'), findsOneWidget);

      await tester.tap(find.text('Office Workstation'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(tapped, 1);

      final gesture = await tester.createGesture(kind: PointerDeviceKind.mouse);
      await gesture.addPointer(location: Offset.zero);
      addTearDown(gesture.removePointer);
      await gesture
          .moveTo(tester.getCenter(find.byType(DesktopUUPeerGridCard)));
      await tester.pumpAndSettle();

      expect(find.text('连接'), findsOneWidget);
      await tester.tap(find.text('连接'));
      await tester.pump();
      expect(doubleTapped, 1);

      await tester.tap(find.byIcon(Icons.more_horiz_rounded));
      await tester.pump();
      expect(menuPos, isNotNull);
    });

    testWidgets('list row supports multi-select mode and metadata display',
        (tester) async {
      var tapped = 0;
      await tester.pumpWidget(_wrap(SizedBox(
        width: 720,
        child: DesktopUUPeerListRow(
          seedId: '123456789',
          title: 'MacBook Pro',
          subtitle: 'major@mbp',
          note: 'Dev machine',
          platform: 'Mac OS',
          online: false,
          connectLabel: '连接',
          sourceBadge: '最近',
          multiSelectMode: true,
          selected: true,
          onTap: () => tapped += 1,
          onDoubleTap: () {},
          onOpenMenu: (_) {},
        ),
      )));

      expect(find.text('MacBook Pro'), findsOneWidget);
      expect(find.text('major@mbp'), findsOneWidget);
      expect(find.text('Dev machine'), findsOneWidget);
      expect(find.text('最近'), findsOneWidget);
      expect(find.byIcon(Icons.check_circle_rounded), findsOneWidget);

      await tester.tap(find.text('MacBook Pro'));
      await tester.pump();
      expect(tapped, 1);
    });
  });
}
