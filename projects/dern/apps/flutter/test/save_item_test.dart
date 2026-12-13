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

void main() {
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
