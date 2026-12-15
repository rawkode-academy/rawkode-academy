import 'dart:async';

import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';

class _CountingBridge extends PreviewBridge {
  int vaultReads = 0;

  @override
  Future<List<VaultSummary>> vaults() {
    vaultReads++;
    return super.vaults();
  }
}

class _SlowAndroidBridge extends PreviewBridge {
  @override
  BackendMode get mode => BackendMode.nativeMethodChannel;

  final remote = Completer<List<VaultSummary>>();

  @override
  Future<List<VaultSummary>> vaults() => remote.future;
}

void main() {
  testWidgets('Android unlock and save complete while sync is still pending', (
    tester,
  ) async {
    final bridge = _SlowAndroidBridge();
    final controller = DernController(bridge: bridge);
    addTearDown(controller.dispose);
    await controller.unlock(
      const KeyringProtection.passphrase('preview-passphrase'),
    );
    final vault = controller.selectedVault!;
    expect(controller.items, isNotEmpty);
    final saved = await controller.saveItem(
      vault.reference,
      const RichItemInput(
        name: 'Local draft',
        kind: '#Login',
        fields: [ItemField(key: 'password', value: 'test')],
      ),
    );
    expect(saved?.name, 'Local draft');
    expect(bridge.remote.isCompleted, isFalse);
    await controller.lock();
    bridge.remote.complete([vault]);
    await tester.pump();
    expect(controller.vaults, isEmpty);
    expect(controller.items, isEmpty);
  });

  testWidgets('saving refreshes items and search without listing all vaults', (
    tester,
  ) async {
    final bridge = _CountingBridge();
    final controller = DernController(bridge: bridge);
    addTearDown(controller.dispose);
    await controller.unlock(
      const KeyringProtection.passphrase('preview-passphrase'),
    );
    final vault = controller.selectedVault!;
    final count = controller.items.length;
    final reads = bridge.vaultReads;
    const login = RichItemInput(
      name: 'New test login',
      kind: '#Login',
      fields: [
        ItemField(key: 'username', value: 'me'),
        ItemField(key: 'password', value: 'example'),
      ],
    );
    final saved = await controller.saveItem(vault.reference, login);
    expect(saved?.name, login.name);
    expect(controller.items.length, count + 1);
    expect(controller.selectedVault?.itemCount, count + 1);
    expect(
      controller.allActiveItems.any((item) => item.name == login.name),
      isTrue,
    );
    expect(bridge.vaultReads, reads);
  });
}
