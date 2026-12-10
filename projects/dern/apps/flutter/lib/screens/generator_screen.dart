import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../state/generator_settings.dart';

/// Unified CSPRNG generator (`Random.secure()`) supporting Password, EFF
/// Diceware Passphrase, PIN, API Token, SSH Ed25519, and PQC SSH
/// ML-DSA-44 + Ed25519, plus live strength scoring and 30-day history.
class GeneratorScreen extends StatefulWidget {
  const GeneratorScreen({
    super.key,
    required this.controller,
    this.settingsController,
  });

  final DernController controller;
  final GeneratorSettingsController? settingsController;

  @override
  State<GeneratorScreen> createState() => _GeneratorScreenState();
}

class _GeneratorScreenState extends State<GeneratorScreen> {
  GeneratorSettingsController? _ownedSettingsCtrl;
  GeneratorSettingsController get _settingsCtrl =>
      widget.settingsController ??
      (_ownedSettingsCtrl ??= GeneratorSettingsController());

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
  final TextEditingController _sshCommentCtrl =
      TextEditingController(text: 'alice@dern');
  final TextEditingController _strengthProbeCtrl = TextEditingController();

  GeneratedSecretInfo? _latest;
  GeneratorStrengthInfo? _probeStrength;
  bool _userEdited = false;

  @override
  void initState() {
    super.initState();
    _applySettings(_settingsCtrl.settings);
    _settingsCtrl.addListener(_onSettingsChanged);
    WidgetsBinding.instance.addPostFrameCallback((_) => _regenerate());
  }

  @override
  void didUpdateWidget(covariant GeneratorScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.settingsController != widget.settingsController) {
      (oldWidget.settingsController ?? _ownedSettingsCtrl)
          ?.removeListener(_onSettingsChanged);
      _settingsCtrl.addListener(_onSettingsChanged);
      if (!_userEdited) {
        _applySettings(_settingsCtrl.settings);
      }
    }
  }

  void _onSettingsChanged() {
    if (!_userEdited && mounted) {
      setState(() => _applySettings(_settingsCtrl.settings));
      unawaited(_regenerate());
    }
  }

  void _applySettings(GeneratorSettings s) {
    _kind = s.defaultKind;
    _pwLen = s.passwordLength;
    _pwUpper = s.uppercase;
    _pwLower = s.lowercase;
    _pwDigits = s.digits;
    _pwSymbols = s.symbols;
    _pwExcludeAmbiguous = s.excludeAmbiguous;
    _words = s.passphraseWords;
    _separator = s.passphraseSeparator;
    _wordCase = s.passphraseCase;
    _phraseNumber = s.passphraseNumber;
    _phraseSymbol = s.passphraseSymbol;
    _pinLen = s.pinLength;
    _avoidTrivial = s.pinAvoidTrivial;
    _tokenFmt = s.tokenFormat;
    _tokenBytes = s.tokenByteLen;
    _prefixCtrl.text = s.tokenPrefix;
    if (s.sshComment.isNotEmpty) {
      _sshCommentCtrl.text = s.sshComment;
    }
  }

  GeneratorSettings _snapshotSettings() => _settingsCtrl.settings.copyWith(
        defaultKind: _kind,
        passwordLength: _pwLen,
        uppercase: _pwUpper,
        lowercase: _pwLower,
        digits: _pwDigits,
        symbols: _pwSymbols,
        excludeAmbiguous: _pwExcludeAmbiguous,
        passphraseWords: _words,
        passphraseSeparator: _separator,
        passphraseCase: _wordCase,
        passphraseNumber: _phraseNumber,
        passphraseSymbol: _phraseSymbol,
        pinLength: _pinLen,
        pinAvoidTrivial: _avoidTrivial,
        tokenFormat: _tokenFmt,
        tokenByteLen: _tokenBytes,
        tokenPrefix: _prefixCtrl.text.trim(),
        sshAlgorithm: (_kind == GeneratorKind.sshEd25519 ||
                _kind == GeneratorKind.sshMldsa44Ed25519)
            ? _kind
            : _settingsCtrl.settings.sshAlgorithm,
        sshComment: _sshCommentCtrl.text.trim(),
      );

  Future<void> _saveAsDefault() async {
    await _settingsCtrl.saveDefaults(_snapshotSettings());
    widget.controller.setNotice('Saved default generator settings.');
  }

  Future<void> _resetDefaults() async {
    _userEdited = false;
    await _settingsCtrl.resetDefaults();
    if (mounted) {
      setState(() => _applySettings(_settingsCtrl.settings));
    }
    await _regenerate();
    widget.controller.setNotice('Reset generator settings to factory defaults.');
  }

  @override
  void dispose() {
    (widget.settingsController ?? _ownedSettingsCtrl)
        ?.removeListener(_onSettingsChanged);
    _ownedSettingsCtrl?.dispose();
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
          prefix:
              _prefixCtrl.text.trim().isEmpty ? null : _prefixCtrl.text.trim(),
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

    return DernPage(
      maxWidth: 720,
      children: <Widget>[
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(
            children: <Widget>[
              for (var i = 0; i < GeneratorKind.values.length; i++) ...<Widget>[
                ChoiceChip(
                  key: Key('gen_kind_${GeneratorKind.values[i].wireName}'),
                  selected: _kind == GeneratorKind.values[i],
                  onSelected: (_) {
                    setState(() {
                      _userEdited = true;
                      _kind = GeneratorKind.values[i];
                    });
                    _regenerate();
                  },
                  label: Text(GeneratorKind.values[i].label),
                ),
                if (i < GeneratorKind.values.length - 1)
                  const SizedBox(width: DernSpacing.xs),
              ],
            ],
          ),
        ),
        const SizedBox(height: DernInsets.groupGap),
        if (latest != null)
          DernSurfaceGroup(
            backgroundColor: scheme.surfaceContainerHigh,
            padding: DernInsets.card,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                SelectableText(
                  latest.value,
                  key: const Key('generator_output_value'),
                  maxLines: latest.kind == GeneratorKind.sshEd25519 ||
                          latest.kind == GeneratorKind.sshMldsa44Ed25519
                      ? 8
                      : 3,
                  style: DernTypography.monoStyle(
                    context,
                    fontSize: 16,
                    weight: FontWeight.w600,
                  ),
                ),
                if (latest.publicValue != null) ...<Widget>[
                  const Divider(height: DernSpacing.lg),
                  Text(
                    'Public key',
                    style: Theme.of(context).textTheme.labelMedium?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: DernSpacing.xxs),
                  SelectableText(
                    latest.publicValue!,
                    style: DernTypography.monoStyle(context, fontSize: 12),
                  ),
                  const SizedBox(height: DernSpacing.xxs),
                  Text(
                    'Fingerprint: ${latest.fingerprint ?? ''}',
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                ],
                const SizedBox(height: DernSpacing.md),
                _StrengthMeter(strength: latest.strength),
                const SizedBox(height: DernSpacing.md),
                Wrap(
                  spacing: DernSpacing.xs,
                  runSpacing: DernSpacing.xs,
                  children: <Widget>[
                    FilledButton.icon(
                      key: const Key('generator_regenerate_btn'),
                      onPressed: () => _regenerate(record: true),
                      icon: const Icon(Icons.casino_outlined),
                      label: const Text('Regenerate & record'),
                    ),
                    FilledButton.tonalIcon(
                      key: const Key('generator_copy_btn'),
                      onPressed: () => ctrl.security.copyToClipboard(
                        latest.value,
                        sensitive: true,
                      ),
                      icon: const Icon(Icons.copy_outlined),
                      label: const Text('Copy (clears in 60s)'),
                    ),
                    OutlinedButton.icon(
                      key: const Key('generator_save_defaults_btn'),
                      onPressed: _saveAsDefault,
                      icon: const Icon(Icons.bookmark_add_outlined, size: 18),
                      label: const Text('Save as default'),
                    ),
                    TextButton.icon(
                      key: const Key('generator_reset_defaults_btn'),
                      onPressed: _resetDefaults,
                      icon: const Icon(Icons.restart_alt, size: 18),
                      label: const Text('Reset defaults'),
                    ),
                  ],
                ),
              ],
            ),
          ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Options',
          children: _buildOptionsChildren(context),
        ),
        const SizedBox(height: DernInsets.groupGap),
        DernExpandableGroup(
          title: 'Entropy & strength checker',
          contentPadding: DernInsets.card,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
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
              if (_probeStrength != null &&
                  _strengthProbeCtrl.text.isNotEmpty) ...<Widget>[
                const SizedBox(height: DernSpacing.sm),
                _StrengthMeter(strength: _probeStrength!),
              ],
            ],
          ),
        ),
        const SizedBox(height: DernInsets.groupGap),
        DernExpandableGroup(
          title: 'Recent history',
          subtitle: '30-day local retention',
          count: ctrl.generatorHistory.length,
          children: <Widget>[
            if (ctrl.generatorHistory.isEmpty)
              const DernListRow(
                showChevron: false,
                title: Text('No recorded secrets yet'),
                subtitle: Text('Use "Regenerate & record" to store recent entries.'),
              )
            else ...<Widget>[
              for (final entry in ctrl.generatorHistory.take(10))
                DernListRow(
                  showChevron: false,
                  title: Text(entry.kind.label),
                  subtitle: Text('•••••••• (${entry.value.length} chars)'),
                  trailing: IconButton(
                    tooltip: 'Copy',
                    onPressed: () => ctrl.security.copyToClipboard(
                      entry.value,
                      sensitive: true,
                    ),
                    icon: const Icon(Icons.copy_outlined, size: 19),
                  ),
                ),
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: DernSpacing.md,
                  vertical: DernSpacing.xs,
                ),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton(
                    onPressed: ctrl.clearGeneratorHistory,
                    child: const Text('Clear all history'),
                  ),
                ),
              ),
            ],
          ],
        ),
      ],
    );
  }

  List<Widget> _buildOptionsChildren(BuildContext context) {
    return switch (_kind) {
      GeneratorKind.password => <Widget>[
          _SliderOptionRow(
            label: 'Length',
            valueLabel: '$_pwLen chars',
            value: _pwLen.toDouble(),
            min: 8,
            max: 64,
            divisions: 56,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pwLen = v.round();
              });
              _regenerate();
            },
          ),
          SwitchListTile.adaptive(
            value: _pwUpper,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pwUpper = v;
              });
              _regenerate();
            },
            title: const Text('Uppercase (A–Z)'),
          ),
          SwitchListTile.adaptive(
            value: _pwLower,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pwLower = v;
              });
              _regenerate();
            },
            title: const Text('Lowercase (a–z)'),
          ),
          SwitchListTile.adaptive(
            value: _pwDigits,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pwDigits = v;
              });
              _regenerate();
            },
            title: const Text('Digits (0–9)'),
          ),
          SwitchListTile.adaptive(
            value: _pwSymbols,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pwSymbols = v;
              });
              _regenerate();
            },
            title: const Text('Symbols'),
          ),
          SwitchListTile.adaptive(
            value: _pwExcludeAmbiguous,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pwExcludeAmbiguous = v;
              });
              _regenerate();
            },
            title: const Text('Exclude ambiguous (0, O, 1, l, I)'),
          ),
        ],
      GeneratorKind.passphrase => <Widget>[
          _SliderOptionRow(
            label: 'Words (EFF 4,096 Diceware)',
            valueLabel: '$_words words',
            value: _words.toDouble(),
            min: 3,
            max: 12,
            divisions: 9,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _words = v.round();
              });
              _regenerate();
            },
          ),
          Padding(
            padding: DernInsets.card,
            child: Column(
              children: <Widget>[
                DropdownButtonFormField<PassphraseWordCase>(
                  initialValue: _wordCase,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Word casing'),
                  items: PassphraseWordCase.values
                      .map(
                        (c) => DropdownMenuItem<PassphraseWordCase>(
                          value: c,
                          child: Text(
                            c.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: (v) {
                    setState(() {
                      _userEdited = true;
                      _wordCase = v ?? PassphraseWordCase.lower;
                    });
                    _regenerate();
                  },
                ),
                const SizedBox(height: DernInsets.fieldGap),
                DropdownButtonFormField<String>(
                  initialValue: _separator,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Separator'),
                  items: const <String>['-', '.', '_', ' ']
                      .map(
                        (s) => DropdownMenuItem<String>(
                          value: s,
                          child: Text(
                            s == ' ' ? 'Space' : s,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: (v) {
                    setState(() {
                      _userEdited = true;
                      _separator = v ?? '-';
                    });
                    _regenerate();
                  },
                ),
              ],
            ),
          ),
          SwitchListTile.adaptive(
            value: _phraseNumber,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _phraseNumber = v;
              });
              _regenerate();
            },
            title: const Text('Include a random digit'),
          ),
          SwitchListTile.adaptive(
            value: _phraseSymbol,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _phraseSymbol = v;
              });
              _regenerate();
            },
            title: const Text('Include a random symbol'),
          ),
        ],
      GeneratorKind.pin => <Widget>[
          _SliderOptionRow(
            label: 'PIN length',
            valueLabel: '$_pinLen digits',
            value: _pinLen.toDouble(),
            min: 4,
            max: 16,
            divisions: 12,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _pinLen = v.round();
              });
              _regenerate();
            },
          ),
          SwitchListTile.adaptive(
            value: _avoidTrivial,
            onChanged: (v) {
              setState(() {
                _userEdited = true;
                _avoidTrivial = v;
              });
              _regenerate();
            },
            title: const Text('Avoid repeated or sequential PINs'),
            subtitle: const Text('Prevents patterns such as 0000 or 1234.'),
          ),
        ],
      GeneratorKind.apiToken => <Widget>[
          Padding(
            padding: DernInsets.card,
            child: Column(
              children: <Widget>[
                DropdownButtonFormField<ApiTokenFormat>(
                  initialValue: _tokenFmt,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Token format'),
                  items: ApiTokenFormat.values
                      .map(
                        (f) => DropdownMenuItem<ApiTokenFormat>(
                          value: f,
                          child: Text(
                            f.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: (v) {
                    setState(() {
                      _userEdited = true;
                      _tokenFmt = v ?? ApiTokenFormat.base64Url;
                    });
                    _regenerate();
                  },
                ),
                const SizedBox(height: DernInsets.fieldGap),
                TextField(
                  controller: _prefixCtrl,
                  decoration: const InputDecoration(
                    labelText: 'Optional prefix (e.g. dern_)',
                  ),
                  onChanged: (_) {
                    _userEdited = true;
                    _regenerate();
                  },
                ),
              ],
            ),
          ),
          if (_tokenFmt != ApiTokenFormat.uuidV4)
            _SliderOptionRow(
              label: 'Random bytes',
              valueLabel: '$_tokenBytes bytes',
              value: _tokenBytes.toDouble(),
              min: 16,
              max: 64,
              divisions: 48,
              onChanged: (v) {
                setState(() {
                  _userEdited = true;
                  _tokenBytes = v.round();
                });
                _regenerate();
              },
            ),
        ],
      GeneratorKind.sshEd25519 || GeneratorKind.sshMldsa44Ed25519 => <Widget>[
          Padding(
            padding: DernInsets.card,
            child: TextField(
              controller: _sshCommentCtrl,
              decoration: const InputDecoration(labelText: 'SSH key comment'),
              onChanged: (_) {
                _userEdited = true;
                _regenerate();
              },
            ),
          ),
        ],
    };
  }
}

class _SliderOptionRow extends StatelessWidget {
  const _SliderOptionRow({
    required this.label,
    required this.valueLabel,
    required this.value,
    required this.min,
    required this.max,
    required this.divisions,
    required this.onChanged,
  });

  final String label;
  final String valueLabel;
  final double value;
  final double min;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        DernSpacing.md,
        DernSpacing.sm,
        DernSpacing.md,
        DernSpacing.xs,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Text(
                  label,
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                        fontWeight: FontWeight.w500,
                      ),
                ),
              ),
              DernBadge(label: valueLabel, tone: DernBadgeTone.primary),
            ],
          ),
          Slider.adaptive(
            min: min,
            max: max,
            divisions: divisions,
            value: value,
            onChanged: onChanged,
          ),
        ],
      ),
    );
  }
}

class _StrengthMeter extends StatelessWidget {
  const _StrengthMeter({required this.strength});
  final GeneratorStrengthInfo strength;

  @override
  Widget build(BuildContext context) {
    final colors = context.dernColors;
    final ratio = (strength.effectiveBits / 128.0).clamp(0.05, 1.0);
    final (Color barColor, DernBadgeTone tone) = switch (strength.level) {
      StrengthLevel.weak => (colors.danger, DernBadgeTone.danger),
      StrengthLevel.fair => (colors.warning, DernBadgeTone.warning),
      StrengthLevel.good => (colors.info, DernBadgeTone.info),
      StrengthLevel.strong => (colors.success, DernBadgeTone.success),
    };

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        LinearProgressIndicator(
          value: ratio,
          color: barColor,
          minHeight: 6,
          borderRadius: BorderRadius.circular(DernRadius.xs),
        ),
        const SizedBox(height: DernSpacing.xs),
        Row(
          children: <Widget>[
            DernBadge(label: strength.level.label, tone: tone),
            const SizedBox(width: DernSpacing.xs),
            Expanded(
              child: Text(
                '${strength.effectiveBits.toStringAsFixed(0)} effective bits '
                '(Shannon ${strength.shannonBits.toStringAsFixed(0)}b, pool ${strength.poolSize})',
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                      color: Theme.of(context).colorScheme.onSurfaceVariant,
                    ),
              ),
            ),
          ],
        ),
      ],
    );
  }
}
