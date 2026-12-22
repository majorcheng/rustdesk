import 'dart:io';
import 'dart:ui';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

const JSONMethodCodec _textInputCodec = JSONMethodCodec();

// Flutter 3.32+ (flutter/flutter#163847) makes Windows TextInputPlugin reject
// TextInput.setClient when `viewId` is null, breaking xterm.dart's
// CustomTextEdit. Fill in the active FlutterView's viewId when omitted.
ByteData? patchWindowsTextInputViewId(
  String channel,
  ByteData? message,
  int Function() resolveViewId,
) {
  if (channel != SystemChannels.textInput.name || message == null) {
    return message;
  }

  final MethodCall call;
  try {
    call = _textInputCodec.decodeMethodCall(message);
  } catch (_) {
    return message;
  }

  if (call.method == 'TextInput.setClient') {
    final args = call.arguments;
    if (args is List && args.length >= 2 && args[1] is Map) {
      final config = args[1] as Map;
      if (config['viewId'] == null) {
        final updatedConfig = Map<dynamic, dynamic>.from(config)
          ..['viewId'] = resolveViewId();
        final updatedArgs = List<dynamic>.from(args)..[1] = updatedConfig;
        return _textInputCodec.encodeMethodCall(
          MethodCall(call.method, updatedArgs),
        );
      }
    }
  } else if (call.method == 'TextInput.updateConfig') {
    final args = call.arguments;
    if (args is Map && args['viewId'] == null) {
      final updatedConfig = Map<dynamic, dynamic>.from(args)
        ..['viewId'] = resolveViewId();
      return _textInputCodec.encodeMethodCall(
        MethodCall(call.method, updatedConfig),
      );
    }
  }

  return message;
}

int _resolveWindowsViewId() {
  final dispatcher = PlatformDispatcher.instance;
  final implicitView = dispatcher.implicitView;
  if (implicitView != null) {
    return implicitView.viewId;
  }
  for (final view in dispatcher.views) {
    return view.viewId;
  }
  return 0;
}

class _WindowsTextInputBinaryMessenger extends BinaryMessenger {
  _WindowsTextInputBinaryMessenger(this._inner, this._resolveViewId);

  final BinaryMessenger _inner;
  final int Function() _resolveViewId;

  @override
  // ignore: deprecated_member_use
  Future<void> handlePlatformMessage(
    String channel,
    ByteData? data,
    PlatformMessageResponseCallback? callback,
  ) {
    // ignore: deprecated_member_use
    return _inner.handlePlatformMessage(channel, data, callback);
  }

  @override
  Future<ByteData?>? send(String channel, ByteData? message) {
    return _inner.send(
      channel,
      patchWindowsTextInputViewId(channel, message, _resolveViewId),
    );
  }

  @override
  void setMessageHandler(String channel, MessageHandler? handler) {
    _inner.setMessageHandler(channel, handler);
  }
}

class _WindowsTextInputWidgetsFlutterBinding extends WidgetsFlutterBinding {
  @override
  BinaryMessenger createBinaryMessenger() {
    return _WindowsTextInputBinaryMessenger(
      super.createBinaryMessenger(),
      _resolveWindowsViewId,
    );
  }

  static WidgetsBinding ensureInitialized() {
    try {
      return WidgetsBinding.instance;
    } catch (_) {
      _WindowsTextInputWidgetsFlutterBinding();
      return WidgetsBinding.instance;
    }
  }
}

WidgetsBinding ensureRustDeskWidgetsBindingInitialized() {
  if (!kIsWeb && Platform.isWindows) {
    return _WindowsTextInputWidgetsFlutterBinding.ensureInitialized();
  }
  return WidgetsFlutterBinding.ensureInitialized();
}
