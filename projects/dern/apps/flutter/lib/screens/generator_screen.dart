import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';

/// Unified CSPRNG generator (`Random.secure()`) supporting Password, EFF
/// Diceware Passphrase, PIN, API Token, SSH Ed25519, and PQC SSH
/// ML-DSA-44 + Ed25519, plus live strength scoring and 30-day history.
class GeneratorScreen extends StatefulWidget {
  const GeneratorScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<GeneratorScreen> createState() => _GeneratorScreenState();
}

class _GeneratorScreenState extends State<GeneratorScreen> {
  GeneratorKind _kind = GeneratorKind.password;
  int _pwLen = 20;
  bool _pwUpper = true;
  bool _pwLower = true;
  bool _pwDigits = true;
  bool _pwSymbols = true;
  bool _pwExcludeAmbiguous = true;

  int _words = 6;
  String _separator = '-';
  PassphraseWordCase _wordCase = PassphraseWordCase.lower;
  bool _phraseNumber = false;
  bool _phraseSymbol = false;

  int _pinLen = 6;
  bool _avoidTrivial = true;

  ApiTokenFormat _tokenFmt = ApiTokenFormat.base64Url;
  int _tokenBytes = 32;
  final TextEditingController _prefixCtrl = TextEditingController();
  final TextEditingController _sshCommentCtrl = TextEditingController(text: 'alice@dern');
  final TextEditingController _strengthProbeCtrl = TextEditingController();

  GeneratedSecretInfo? _latest;
  GeneratorStrengthInfo? _probeStrength;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _regenerate());
  }

  @override
  void dispose() {
    _prefixCtrl.dispose();
    _sshCommentCtrl.dispose();
    _strengthProbeCtrl.dispose();
    super.dispose();
  }

  GeneratorParams _buildParams() {
    return switch (_kind) {
      GeneratorKind.password => GeneratorParams.password(
          length: _pwLen,
          uppercase: _pwUpper,
          lowercase: _pwLower,
          digits: _pwDigits,
          symbols: _pwSymbols,
          excludeAmbiguous: _pwExcludeAmbiguous,
        ),
      GeneratorKind.passphrase => GeneratorParams.passphrase(
          words: _words,
          separator: _separator,
          caseStyle: _wordCase,
          includeNumber: _phraseNumber,
          includeSymbol: _phraseSymbol,
        ),
      GeneratorKind.pin => GeneratorParams.pin(
          length: _pinLen,
          avoidTrivial: _avoidTrivial,
        ),
      GeneratorKind.apiToken => GeneratorParams.apiToken(
          tokenFormat: _tokenFmt,
          byteLen: _tokenBytes,
          prefix: _prefixCtrl.text.trim().isEmpty ? null : _prefixCtrl.text.trim(),
        ),
      GeneratorKind.sshEd25519 =>
        GeneratorParams.sshEd25519(comment: _sshCommentCtrl.text.trim()),
      GeneratorKind.sshMldsa44Ed25519 =>
        GeneratorParams.sshMldsa44Ed25519(comment: _sshCommentCtrl.text.trim()),
    };
  }

  Future<void> _regenerate({bool record = false}) async {
    final generated = await widget.controller.generateSecret(
      _buildParams(),
      recordInHistory: record,
    );
    if (mounted) setState(() => _latest = generated);
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final scheme = Theme.of(context).colorScheme;
    final latest = _latest;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: GeneratorKind.values
              .map(
                (k) => ChoiceChip(
                  key: Key('gen_kind_${k.wireName}'),
                  selected: _kind == k,
                  onSelected: (_) {
                    setState(() => _kind = k);
                    _regenerate();
                  },
                  label: Text(k.label),
                ),
              )
              .toList(),
        ),
        const SizedBox(height: 14),
        if (latest != null)
          Card(
            color: scheme.surfaceContainerHigh,
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  SelectableText(
                    latest.value,
                    key: const Key('generator_output_value'),
                    maxLines: latest.kind == GeneratorKind.sshEd25519 ||
                            latest.kind == GeneratorKind.sshMldsa44Ed25519
                        ? 8
                        : 3,
                    style: monoTextStyle(context, fontSize: 15, weight: FontWeight.w600),
                  ),
                  if (latest.publicValue != null) ...<Widget>[
                    const Divider(height: 20),
                    Text('Public key', style: Theme.of(context).textTheme.labelMedium),
                    SelectableText(latest.publicValue!, style: monoTextStyle(context, fontSize: 12)),
                    const SizedBox(height: 4),
                    Text('Fingerprint: ${latest.fingerprint ?? ''}'),
                  ],
                  const SizedBox(height: 12),
                  _StrengthMeter(strength: latest.strength),
                  const SizedBox(height: 12),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: <Widget>[
                      FilledButton.icon(
                        key: const Key('generator_regenerate_btn'),
                        onPressed: () => _regenerate(record: true),
                        icon: const Icon(Icons.casino_outlined),
                        label: const Text('Regenerate & record'),
                      ),
                      FilledButton.tonalIcon(
                        key: const Key('generator_copy_btn'),
                        onPressed: () => ctrl.security.copyToClipboard(latest.value, sensitive: true),
                        icon: const Icon(Icons.copy),
                        label: const Text('Copy (clears in 60s)'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: _buildOptions(context),
          ),
        ),
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text('Entropy & strength checker', style: Theme.of(context).textTheme.titleMedium),
                const SizedBox(height: 8),
                TextField(
                  controller: _strengthProbeCtrl,
                  decoration: const InputDecoration(
                    labelText: 'Test any password or passphrase',
                  ),
                  onChanged: (val) async {
                    final s = await ctrl.bridge.measureSecretStrength(val);
                    if (mounted) setState(() => _probeStrength = s);
                  },
                ),
                if (_probeStrength != null && _strengthProbeCtrl.text.isNotEmpty) ...<Widget>[
                  const SizedBox(height: 10),
                  _StrengthMeter(strength: _probeStrength!),
                ],
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        'Generator history (30-day retention, ${ctrl.generatorHistory.length})',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                    ),
                    if (ctrl.generatorHistory.isNotEmpty)
                      TextButton(
                        onPressed: ctrl.clearGeneratorHistory,
                        child: const Text('Clear all'),
                      ),
                  ],
                ),
                if (ctrl.generatorHistory.isEmpty)
                  const Text('Generated secrets recorded in this session appear here.')
                else
                  for (final entry in ctrl.generatorHistory.take(10))
                    ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      title: Text(entry.kind.label),
                      subtitle: Text('•••••••• (${entry.value.length} chars)'),
                      trailing: IconButton(
                        onPressed: () => ctrl.security.copyToClipboard(entry.value, sensitive: true),
                        icon: const Icon(Icons.copy, size: 18),
                      ),
                    ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildOptions(BuildContext context) {
    return switch (_kind) {
      GeneratorKind.password => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text('Length: $_pwLen characters'),
            Slider(
              min: 8,
              max: 64,
              divisions: 56,
              value: _pwLen.toDouble(),
              onChanged: (v) {
                setState(() => _pwLen = v.round());
                _regenerate();
              },
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _pwUpper,
              onChanged: (v) {
                setState(() => _pwUpper = v);
                _regenerate();
              },
              title: const Text('Uppercase (A-Z)'),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _pwLower,
              onChanged: (v) {
                setState(() => _pwLower = v);
                _regenerate();
              },
              title: const Text('Lowercase (a-z)'),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _pwDigits,
              onChanged: (v) {
                setState(() => _pwDigits = v);
                _regenerate();
              },
              title: const Text('Digits (0-9)'),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _pwSymbols,
              onChanged: (v) {
                setState(() => _pwSymbols = v);
                _regenerate();
              },
              title: const Text('Symbols'),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _pwExcludeAmbiguous,
              onChanged: (v) {
                setState(() => _pwExcludeAmbiguous = v);
                _regenerate();
              },
              title: const Text('Exclude ambiguous (0, O, 1, l, I)'),
            ),
          ],
        ),
      GeneratorKind.passphrase => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text('Words (EFF 4,096 Diceware): $_words'),
            Slider(
              min: 3,
              max: 12,
              divisions: 9,
              value: _words.toDouble(),
              onChanged: (v) {
                setState(() => _words = v.round());
                _regenerate();
              },
            ),
            DropdownButtonFormField<PassphraseWordCase>(
              initialValue: _wordCase,
              decoration: const InputDecoration(labelText: 'Word casing'),
              items: PassphraseWordCase.values
                  .map((c) => DropdownMenuItem<PassphraseWordCase>(value: c, child: Text(c.label)))
                  .toList(),
              onChanged: (v) {
                setState(() => _wordCase = v ?? PassphraseWordCase.lower);
                _regenerate();
              },
            ),
            const SizedBox(height: 10),
            DropdownButtonFormField<String>(
              initialValue: _separator,
              decoration: const InputDecoration(labelText: 'Separator'),
              items: const <String>['-', '.', '_', ' ']
                  .map((s) => DropdownMenuItem<String>(value: s, child: Text(s == ' ' ? 'Space' : s)))
                  .toList(),
              onChanged: (v) {
                setState(() => _separator = v ?? '-');
                _regenerate();
              },
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _phraseNumber,
              onChanged: (v) {
                setState(() => _phraseNumber = v);
                _regenerate();
              },
              title: const Text('Include a random digit'),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _phraseSymbol,
              onChanged: (v) {
                setState(() => _phraseSymbol = v);
                _regenerate();
              },
              title: const Text('Include a random symbol'),
            ),
          ],
        ),
      GeneratorKind.pin => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text('PIN length: $_pinLen digits'),
            Slider(
              min: 4,
              max: 16,
              divisions: 12,
              value: _pinLen.toDouble(),
              onChanged: (v) {
                setState(() => _pinLen = v.round());
                _regenerate();
              },
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _avoidTrivial,
              onChanged: (v) {
                setState(() => _avoidTrivial = v);
                _regenerate();
              },
              title: const Text('Avoid repeated or sequential PINs (e.g. 0000, 1234)'),
            ),
          ],
        ),
      GeneratorKind.apiToken => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            DropdownButtonFormField<ApiTokenFormat>(
              initialValue: _tokenFmt,
              decoration: const InputDecoration(labelText: 'Token format'),
              items: ApiTokenFormat.values
                  .map((f) => DropdownMenuItem<ApiTokenFormat>(value: f, child: Text(f.label)))
                  .toList(),
              onChanged: (v) {
                setState(() => _tokenFmt = v ?? ApiTokenFormat.base64Url);
                _regenerate();
              },
            ),
            if (_tokenFmt != ApiTokenFormat.uuidV4) ...<Widget>[
              const SizedBox(height: 10),
              Text('Random bytes: $_tokenBytes'),
              Slider(
                min: 16,
                max: 64,
                divisions: 48,
                value: _tokenBytes.toDouble(),
                onChanged: (v) {
                  setState(() => _tokenBytes = v.round());
                  _regenerate();
                },
              ),
            ],
            TextField(
              controller: _prefixCtrl,
              decoration: const InputDecoration(labelText: 'Optional prefix (e.g. dern_)'),
              onChanged: (_) => _regenerate(),
            ),
          ],
        ),
      GeneratorKind.sshEd25519 || GeneratorKind.sshMldsa44Ed25519 => TextField(
          controller: _sshCommentCtrl,
          decoration: const InputDecoration(labelText: 'SSH key comment'),
          onChanged: (_) => _regenerate(),
        ),
    };
  }
}

class _StrengthMeter extends StatelessWidget {
  const _StrengthMeter({required this.strength});
  final GeneratorStrengthInfo strength;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final ratio = (strength.effectiveBits / 128.0).clamp(0.05, 1.0);
    final color = switch (strength.level) {
      StrengthLevel.weak => scheme.error,
      StrengthLevel.fair => DernTheme.warningAmber,
      StrengthLevel.good => scheme.tertiary,
      StrengthLevel.strong => scheme.primary,
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        LinearProgressIndicator(
          value: ratio,
          color: color,
          minHeight: 6,
          borderRadius: BorderRadius.circular(4),
        ),
        const SizedBox(height: 6),
        Text(
          'Strength: ${strength.level.label} · '
          '${strength.effectiveBits.toStringAsFixed(0)} effective bits '
          '(Shannon ${strength.shannonBits.toStringAsFixed(0)}b, pool ${strength.poolSize})',
          style: Theme.of(context).textTheme.bodySmall,
        ),
      ],
    );
  }
}
