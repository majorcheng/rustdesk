import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:uuid/uuid.dart';

final _sessionId = UuidValue('00000000-0000-0000-0000-000000000000');

class _FakeFFI implements FFI {
  @override
  UuidValue get sessionId => _sessionId;

  @override
  late final FfiModel ffiModel = FfiModel(WeakReference(this));

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  test('the quality monitor names the relay transport', () {
    final ffi = _FakeFFI();
    final model = QualityMonitorModel(WeakReference(ffi));
    expect(model.transport, isNull);
    ffi.ffiModel.cachedPeerData.streamType = 'Relay';
    expect(model.transport, 'Relay TCP');
    ffi.ffiModel.cachedPeerData.streamType = 'QUIC';
    expect(model.transport, 'Relay QUIC');
  });
}
