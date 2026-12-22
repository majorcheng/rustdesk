import 'package:flutter/material.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_peer_card.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_peer_search.dart';
import 'package:flutter_hbb/mobile/widgets/mobile_uu_theme.dart';
import 'package:flutter_test/flutter_test.dart';

MobilePeerSearchItem<String> _item({
  required String id,
  String alias = '',
  String hostname = '',
  String username = '',
  String platform = 'Windows',
  String note = '',
  List<String> tags = const [],
  bool online = false,
  String? sourceLabel,
}) {
  return MobilePeerSearchItem<String>(
    payload: id,
    id: id,
    formattedId: id,
    alias: alias,
    hostname: hostname,
    username: username,
    platform: platform,
    note: note,
    tags: tags,
    online: online,
    sourceLabel: sourceLabel,
  );
}

void main() {
  group('mobile peer search and grouping', () {
    test('matches across ID (ignoring spaces), alias, hostname, note, and tags',
        () {
      final items = [
        _item(
          id: '123456789',
          alias: '家里电脑',
          hostname: 'HOME-PC',
          username: 'major',
          note: '4090 workstation',
          tags: const ['gpu', 'office'],
          online: true,
        ),
        _item(
          id: '987654321',
          alias: '公司电脑',
          hostname: 'OFFICE-MAC',
          username: 'dev',
          platform: 'Mac OS',
          tags: const ['mac'],
          online: false,
        ),
      ];

      expect(filterMobilePeerItems(items, '123 456').single.id, '123456789');
      expect(filterMobilePeerItems(items, '家里').single.id, '123456789');
      expect(filterMobilePeerItems(items, 'office-mac').single.id, '987654321');
      expect(filterMobilePeerItems(items, '4090').single.id, '123456789');
      expect(filterMobilePeerItems(items, 'gpu').single.id, '123456789');
      expect(filterMobilePeerItems(items, 'nonexistent'), isEmpty);
    });

    test('ranks online and exact matches ahead of offline partial matches', () {
      final items = [
        _item(id: '100200300', alias: 'Dev Box', online: false),
        _item(id: '999100200', alias: 'Dev Secondary', online: true),
        _item(id: '100200', alias: 'Dev Primary', online: true),
      ];

      final hits = filterMobilePeerItems(items, '100200');
      expect(hits.map((e) => e.id).toList(), [
        '100200',
        '999100200',
        '100200300',
      ]);
    });

    test('deduplicates peers across tabs and preserves online flag & metadata',
        () {
      final merged = mergeUniqueMobilePeerItems([
        _item(
          id: '111222333',
          alias: '',
          platform: '',
          online: false,
          sourceLabel: '最近',
        ),
        _item(
          id: '111222333',
          alias: '主卧电脑',
          hostname: 'BEDROOM-PC',
          platform: 'Windows',
          online: true,
          sourceLabel: '地址簿',
        ),
      ]);

      expect(merged.length, 1);
      expect(merged.single.alias, '主卧电脑');
      expect(merged.single.platform, 'Windows');
      expect(merged.single.online, isTrue);
      expect(merged.single.sourceLabel, '最近');
    });

    test('detects connectable remote IDs vs natural language search queries',
        () {
      expect(looksLikeMobileRemoteId('123 456 789'), isTrue);
      expect(looksLikeMobileRemoteId('192.168.1.99:21118'), isTrue);
      expect(looksLikeMobileRemoteId('1234'), isFalse);
      expect(looksLikeMobileRemoteId('家里电脑'), isFalse);
      expect(normalizeMobileRemoteId(' 123 456 789 '), '123456789');
    });

    test('partitions peers into online and offline groups', () {
      final items = [
        _item(id: '1', online: true),
        _item(id: '2', online: false),
        _item(id: '3', online: true),
      ];
      final split = splitPeersByOnline(items, (e) => e.online);
      expect(split.online.map((e) => e.id).toList(), ['1', '3']);
      expect(split.offline.map((e) => e.id).toList(), ['2']);
    });
  });

  group('UU-style mobile widgets', () {
    testWidgets('search bar triggers change, clear, and quick-connect banner',
        (tester) async {
      final controller = TextEditingController();
      final focusNode = FocusNode();
      String latestQuery = '';
      var cleared = false;
      var connected = false;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            backgroundColor: MobileUUColors.light.scaffoldBg,
            body: StatefulBuilder(
              builder: (context, setState) {
                return Column(
                  children: [
                    MobileUUSearchBar(
                      controller: controller,
                      focusNode: focusNode,
                      hintText: '搜索设备或输入远程 ID',
                      hasText: latestQuery.isNotEmpty,
                      onChanged: (v) => setState(() => latestQuery = v),
                      onClear: () => setState(() {
                        controller.clear();
                        latestQuery = '';
                        cleared = true;
                      }),
                    ),
                    if (looksLikeMobileRemoteId(latestQuery))
                      MobileQuickConnectBanner(
                        displayId: normalizeMobileRemoteId(latestQuery),
                        titleLabel: '直接发起远程连接',
                        connectLabel: '连接',
                        onConnect: () => connected = true,
                      ),
                  ],
                );
              },
            ),
          ),
        ),
      );

      await tester.enterText(find.byType(TextField), '123 456 789');
      await tester.pumpAndSettle();

      expect(find.text('123456789'), findsOneWidget);
      await tester.tap(find.text('连接'));
      expect(connected, isTrue);

      await tester.tap(find.byIcon(Icons.cancel_rounded));
      await tester.pumpAndSettle();
      expect(cleared, isTrue);
      expect(find.text('直接发起远程连接'), findsNothing);

      controller.dispose();
      focusNode.dispose();
    });

    testWidgets('peer card renders online pill, offline dim state, and taps',
        (tester) async {
      var tappedOnline = false;
      var expanded = true;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) => Column(
                children: [
                  MobilePeerSectionHeader(
                    title: '在线设备',
                    count: 1,
                    expanded: expanded,
                    isOnlineSection: true,
                    onToggle: () => setState(() => expanded = !expanded),
                  ),
                  if (expanded)
                    MobileUUPeerCard(
                      seedId: '123456789',
                      title: '家里电脑',
                      subtitle: 'major@HOME-PC',
                      platform: 'Windows',
                      online: true,
                      onlineLabel: '在线',
                      sourceBadge: '收藏',
                      onTap: () => tappedOnline = true,
                    ),
                  MobileUUPeerCard(
                    seedId: '987654321',
                    title: '公司电脑',
                    subtitle: '987 654 321',
                    platform: 'Mac OS',
                    online: false,
                    onlineLabel: '在线',
                    onTap: () {},
                  ),
                ],
              ),
            ),
          ),
        ),
      );

      expect(find.text('在线设备 1'), findsOneWidget);
      expect(find.text('家里电脑'), findsOneWidget);
      expect(find.text('在线'), findsOneWidget); // only online card shows pill
      expect(find.text('收藏'), findsOneWidget);

      await tester.tap(find.text('家里电脑'));
      expect(tappedOnline, isTrue);

      await tester.tap(find.text('在线设备 1'));
      await tester.pumpAndSettle();
      expect(find.text('家里电脑'), findsNothing);
    });

    testWidgets('hero wallpaper preview renders CTA and adapts dark theme',
        (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: const Scaffold(
            body: SizedBox(
              width: 320,
              height: 200,
              child: MobileDeviceWallpaperPreview(
                seedId: '888999000',
                platform: 'Mac OS',
                online: true,
                isHero: true,
                heroCtaLabel: '进入桌面',
                heroSubtitle: 'major@mbp',
              ),
            ),
          ),
        ),
      );

      expect(find.text('进入桌面'), findsOneWidget);
      expect(find.text('major@mbp'), findsOneWidget);
      expect(
        mobileLocaleText(
          tester.element(find.text('进入桌面')),
          en: 'Devices',
          zh: '可控设备',
          localeOverride: 'zh_CN',
        ),
        '可控设备',
      );
      expect(
        mobileLocaleText(
          tester.element(find.text('进入桌面')),
          en: 'Devices',
          zh: '可控设备',
          localeOverride: 'en_US',
        ),
        'Devices',
      );
    });
  });
}
