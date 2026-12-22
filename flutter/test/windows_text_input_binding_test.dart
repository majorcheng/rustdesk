import 'package:flutter/services.dart';
import 'package:flutter_hbb/utils/windows_text_input_binding.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  const codec = JSONMethodCodec();

  test('injects viewId into TextInput.setClient when null or missing', () {
    final original = codec.encodeMethodCall(
      const MethodCall('TextInput.setClient', <Object>[
        7,
        <String, Object?>{
          'viewId': null,
          'inputAction': 'TextInputAction.newline',
          'autocorrect': false,
        },
      ]),
    );

    final patched = patchWindowsTextInputViewId(
      SystemChannels.textInput.name,
      original,
      () => 0,
    );

    expect(patched, isNotNull);
    final decoded = codec.decodeMethodCall(patched);
    expect(decoded.method, 'TextInput.setClient');
    final args = decoded.arguments as List<dynamic>;
    expect(args[0], 7);
    final config = args[1] as Map<dynamic, dynamic>;
    expect(config['viewId'], 0);
    expect(config['inputAction'], 'TextInputAction.newline');
    expect(config['autocorrect'], false);
  });

  test('preserves explicit viewId on TextInput.setClient', () {
    final original = codec.encodeMethodCall(
      const MethodCall('TextInput.setClient', <Object>[
        3,
        <String, Object?>{'viewId': 42},
      ]),
    );
    var resolved = false;

    final result = patchWindowsTextInputViewId(
      SystemChannels.textInput.name,
      original,
      () {
        resolved = true;
        return 0;
      },
    );

    expect(identical(result, original), isTrue);
    expect(resolved, isFalse);
  });

  test('injects viewId into TextInput.updateConfig and skips other channels',
      () {
    final updateMsg = codec.encodeMethodCall(
      const MethodCall('TextInput.updateConfig', <String, Object?>{
        'viewId': null,
        'readOnly': false,
      }),
    );

    final patched = patchWindowsTextInputViewId(
      SystemChannels.textInput.name,
      updateMsg,
      () => 5,
    );
    final decoded = codec.decodeMethodCall(patched);
    expect((decoded.arguments as Map<dynamic, dynamic>)['viewId'], 5);

    var resolved = false;
    final other = codec.encodeMethodCall(const MethodCall('ping'));
    final untouched = patchWindowsTextInputViewId(
      'flutter/platform',
      other,
      () {
        resolved = true;
        return 0;
      },
    );
    expect(identical(untouched, other), isTrue);
    expect(resolved, isFalse);
  });
}
