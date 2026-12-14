import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/item_templates.dart';
import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../state/generator_settings.dart';
import 'item_detail_screen.dart';

/// Rich item creator and editor supporting vault CUE schemas (including all
/// 20 core types and custom `@dern` tiers), open `#Env` keys, live derived
/// preview, URL match modes, custom sections, and CSPRNG inline generation.
class ItemEditorScreen extends StatefulWidget {
  const ItemEditorScreen({
    super.key,
    required this.controller,
    required this.vault,
    this.existing,
    this.generatorSettingsController,
    this.initialKind,
    this.initialName,
    this.initialFields,
    this.initialTags,
    this.initialFavorite,
  });

  final DernController controller;
  final VaultSummary vault;
  final ItemDetail? existing;
  final GeneratorSettingsController? generatorSettingsController;
  final String? initialKind;
  final String? initialName;
  final Map<String, String>? initialFields;
  final List<String>? initialTags;
  final bool? initialFavorite;

  @override
  State<ItemEditorScreen> createState() => _ItemEditorScreenState();
}

class _ItemEditorScreenState extends State<ItemEditorScreen> {
  late final TextEditingController _nameCtrl;
  late final TextEditingController _notesCtrl;
  late final TextEditingController _tagsCtrl;
  late final TextEditingController _sshCommentCtrl;
  late String _kind;
  late bool _favorite;
  late bool _archived;
  late GeneratorKind _sshAlgo;
  String? _sshFingerprint;

  bool _secondaryExpanded = false;
  bool _tertiaryExpanded = false;

  final Map<String, TextEditingController> _fieldCtrls = <String, TextEditingController>{};
  final Set<String> _revealedKeys = <String>{};
  final List<UrlBindingEntry> _urls = <UrlBindingEntry>[];
  final List<_EditableSection> _sections = <_EditableSection>[];
  final List<MapEntry<TextEditingController, TextEditingController>> _openFields =
      <MapEntry<TextEditingController, TextEditingController>>[];
  final Set<TextEditingController> _revealedOpenValues = <TextEditingController>{};

  GeneratorSettings get _genSettings =>
      widget.generatorSettingsController?.settings ?? const GeneratorSettings();

  @override
  void initState() {
    super.initState();
    final ex = widget.existing;
    _nameCtrl = TextEditingController(text: ex?.name ?? widget.initialName ?? '');
    _notesCtrl = TextEditingController(text: ex?.notes ?? '');
    _tagsCtrl = TextEditingController(
      text: ex?.tags.join(', ') ?? (widget.initialTags?.join(', ') ?? ''),
    );
    _kind = ex?.kind ?? widget.initialKind ?? '#Login';
    _favorite = ex?.favorite ?? widget.initialFavorite ?? false;
    _archived = ex?.archived ?? false;
    _sshAlgo = _genSettings.sshAlgorithm;
    _sshCommentCtrl = TextEditingController(
      text: _genSettings.sshComment.isNotEmpty ? _genSettings.sshComment : 'user@dern',
    );
    if (ex != null) {
      _urls.addAll(ex.urls);
      for (final s in ex.sections) {
        _sections.add(
          _EditableSection(
            title: TextEditingController(text: s.title),
            fields: s.fields
                .map(
                  (f) => _EditableCustomField(
                    label: TextEditingController(text: f.label),
                    value: TextEditingController(text: f.value),
                    kind: f.kind,
                  ),
                )
                .toList(),
          ),
        );
      }
    }
    _syncTemplateControllers();
  }

  ItemTypeInfo? get _resolvedType =>
      resolveItemType(_kind, widget.controller.itemTypes);

  void _syncTemplateControllers() {
    final tpl = _resolvedType;
    final ex = widget.existing;
    final existingMap = ex != null
        ? <String, String>{
            for (final f in ex.fields)
              if (!f.derived) f.key: f.value,
          }
        : (_kind == (widget.initialKind ?? '#Login') && widget.initialFields != null
            ? widget.initialFields!
            : const <String, String>{});

    if (tpl != null && !tpl.open) {
      for (final spec in tpl.fields) {
        _fieldCtrls.putIfAbsent(
          spec.key,
          () => TextEditingController(text: existingMap[spec.key] ?? ''),
        );
      }
      for (final entry in existingMap.entries) {
        _fieldCtrls.putIfAbsent(
          entry.key,
          () => TextEditingController(text: entry.value),
        );
      }
    } else if (_openFields.isEmpty) {
      for (final entry in existingMap.entries) {
        _openFields.add(
          MapEntry(
            TextEditingController(text: entry.key),
            TextEditingController(text: entry.value),
          ),
        );
      }
      if (_openFields.isEmpty) {
        _openFields.add(MapEntry(TextEditingController(), TextEditingController()));
      }
    }
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    _notesCtrl.dispose();
    _tagsCtrl.dispose();
    _sshCommentCtrl.dispose();
    for (final c in _fieldCtrls.values) {
      c.dispose();
    }
    for (final e in _openFields) {
      e.key.dispose();
      e.value.dispose();
    }
    for (final s in _sections) {
      s.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final templates = widget.controller.itemTypes.isNotEmpty
        ? widget.controller.itemTypes
        : coreItemTemplates;
    final currentTpl = _resolvedType ?? templates.first;
    final derivedPreview = evaluateDerivedFields(_kind, _collectFields());

    final primarySpecs = <FieldSpec>[];
    final secondarySpecs = <FieldSpec>[];
    final tertiarySpecs = <FieldSpec>[];

    if (!currentTpl.open) {
      for (final spec in currentTpl.fields) {
        final hasExistingText = widget.existing != null &&
            (_fieldCtrls[spec.key]?.text.isNotEmpty ?? false);
        if (spec.tier == FieldTier.primary || spec.required || hasExistingText) {
          primarySpecs.add(spec);
        } else if (spec.tier == FieldTier.secondary) {
          secondarySpecs.add(spec);
        } else {
          tertiarySpecs.add(spec);
        }
      }
    }

    return Scaffold(
      appBar: AppBar(
        title: Text(
          widget.existing == null
              ? 'New item · ${widget.vault.name}'
              : 'Edit ${widget.existing!.name}',
          overflow: TextOverflow.ellipsis,
        ),
        actions: <Widget>[
          Padding(
            padding: const EdgeInsets.only(right: DernSpacing.sm),
            child: FilledButton(
              key: const Key('item_editor_save_btn'),
              onPressed: _nameCtrl.text.trim().isEmpty ? null : () => _save(context),
              child: const Text('Save'),
            ),
          ),
        ],
      ),
      body: DernPage(
        maxWidth: 640,
        children: <Widget>[
          DernSection(
            title: 'Type & Name',
            groupPadding: DernInsets.card,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                DropdownButtonFormField<String>(
                  key: const Key('item_editor_kind_dropdown'),
                  initialValue: currentTpl.kind,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Item type'),
                  items: templates
                      .map(
                        (t) => DropdownMenuItem<String>(
                          value: t.kind,
                          child: Row(
                            children: <Widget>[
                              Icon(iconForItemKind(t.kind), size: 18),
                              const SizedBox(width: DernSpacing.xs),
                              Expanded(
                                child: Text(
                                  '${formatKindLabel(t.kind)} · ${t.description}',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                            ],
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: widget.existing == null
                      ? (val) {
                          if (val == null) return;
                          setState(() {
                            _kind = val;
                            _secondaryExpanded = false;
                            _tertiaryExpanded = false;
                            _syncTemplateControllers();
                          });
                        }
                      : null,
                ),
                const SizedBox(height: DernInsets.fieldGap),
                TextField(
                  key: const Key('item_editor_name_field'),
                  controller: _nameCtrl,
                  decoration: const InputDecoration(labelText: 'Item name *'),
                  onChanged: (_) => setState(() {}),
                ),
              ],
            ),
          ),
          const SizedBox(height: DernInsets.sectionGap),
          if (_kind == '#SshKey') ...<Widget>[
            DernSection(
              key: const Key('item_editor_ssh_generator_card'),
              title: 'SSH keypair generator',
              footer:
                  'Generate a matching OpenSSH private key and public key in one step.',
              groupPadding: DernInsets.card,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  DernSegmentedControl<GeneratorKind>(
                    selected: _sshAlgo,
                    onChanged: (val) => setState(() => _sshAlgo = val),
                    segments: const <DernSegment<GeneratorKind>>[
                      DernSegment<GeneratorKind>(
                        value: GeneratorKind.sshEd25519,
                        label: 'Ed25519',
                      ),
                      DernSegment<GeneratorKind>(
                        value: GeneratorKind.sshMldsa44Ed25519,
                        label: 'ML-DSA-44 + Ed25519',
                      ),
                    ],
                  ),
                  const SizedBox(height: DernInsets.fieldGap),
                  TextField(
                    controller: _sshCommentCtrl,
                    decoration: const InputDecoration(
                      labelText: 'Key comment (optional)',
                      hintText: 'alice@workstation',
                    ),
                  ),
                  const SizedBox(height: DernSpacing.sm),
                  Wrap(
                    spacing: DernSpacing.xs,
                    runSpacing: DernSpacing.xs,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: <Widget>[
                      FilledButton.tonalIcon(
                        key: const Key('item_editor_generate_ssh_btn'),
                        onPressed: _generateSshKeypair,
                        icon: const Icon(Icons.vpn_key_outlined, size: 18),
                        label: const Text('Generate SSH keypair'),
                      ),
                      if (_sshFingerprint != null)
                        DernBadge(
                          label: _sshFingerprint!,
                          tone: DernBadgeTone.success,
                          icon: Icons.verified_outlined,
                        ),
                    ],
                  ),
                ],
              ),
            ),
            const SizedBox(height: DernInsets.sectionGap),
          ],
          if (currentTpl.open)
            DernSection(
              title: 'Environment variables',
              groupPadding: DernInsets.card,
              child: _buildOpenFields(),
            )
          else ...<Widget>[
            if (primarySpecs.isNotEmpty)
              DernSection(
                title: 'Details',
                groupPadding: DernInsets.card,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    for (var i = 0; i < primarySpecs.length; i++) ...<Widget>[
                      _buildSpecField(primarySpecs[i]),
                      if (i < primarySpecs.length - 1)
                        const SizedBox(height: DernInsets.fieldGap),
                    ],
                  ],
                ),
              ),
            if (secondarySpecs.isNotEmpty) ...<Widget>[
              const SizedBox(height: DernInsets.groupGap),
              DernExpandableGroup(
                headerKey: const Key('item_editor_expand_secondary'),
                title: 'More fields',
                count: secondarySpecs.length,
                initiallyExpanded: _secondaryExpanded,
                onExpansionChanged: (expanded) => setState(() {
                  _secondaryExpanded = expanded;
                  if (!expanded) {
                    _tertiaryExpanded = false;
                  }
                }),
                contentPadding: DernInsets.card,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    for (var i = 0; i < secondarySpecs.length; i++) ...<Widget>[
                      _buildSpecField(secondarySpecs[i]),
                      if (i < secondarySpecs.length - 1)
                        const SizedBox(height: DernInsets.fieldGap),
                    ],
                  ],
                ),
              ),
            ],
            if (tertiarySpecs.isNotEmpty &&
                (_secondaryExpanded || secondarySpecs.isEmpty)) ...<Widget>[
              const SizedBox(height: DernInsets.groupGap),
              DernExpandableGroup(
                headerKey: const Key('item_editor_expand_tertiary'),
                title: 'Additional fields',
                count: tertiarySpecs.length,
                initiallyExpanded: _tertiaryExpanded,
                onExpansionChanged: (expanded) =>
                    setState(() => _tertiaryExpanded = expanded),
                contentPadding: DernInsets.card,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    for (var i = 0; i < tertiarySpecs.length; i++) ...<Widget>[
                      _buildSpecField(tertiarySpecs[i]),
                      if (i < tertiarySpecs.length - 1)
                        const SizedBox(height: DernInsets.fieldGap),
                    ],
                  ],
                ),
              ),
            ],
          ],
          if (derivedPreview.any((f) => f.derived)) ...<Widget>[
            const SizedBox(height: DernInsets.groupGap),
            for (final df in derivedPreview.where((f) => f.derived))
              Padding(
                padding: const EdgeInsets.only(bottom: DernSpacing.xs),
                child: DernCallout.info(
                  icon: Icons.auto_fix_high_outlined,
                  title: 'Derived ${formatFieldLabel(df.key)}',
                  message: df.value,
                ),
              ),
          ],
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'Organise',
            children: <Widget>[
              Padding(
                padding: DernInsets.card,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    TextField(
                      controller: _tagsCtrl,
                      decoration: const InputDecoration(
                        labelText: 'Tags (comma-separated)',
                        hintText: 'prod, infra, 2fa',
                      ),
                    ),
                    const SizedBox(height: DernInsets.fieldGap),
                    TextField(
                      controller: _notesCtrl,
                      maxLines: 3,
                      decoration: const InputDecoration(labelText: 'Notes'),
                    ),
                  ],
                ),
              ),
              SwitchListTile.adaptive(
                value: _favorite,
                onChanged: (v) => setState(() => _favorite = v),
                title: const Text('Pin as favourite'),
              ),
              SwitchListTile.adaptive(
                value: _archived,
                onChanged: (v) => setState(() => _archived = v),
                title: const Text('Archive item'),
              ),
            ],
          ),
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'URL bindings',
            trailing: TextButton.icon(
              onPressed: _addUrlDialog,
              icon: const Icon(Icons.add_link, size: 18),
              label: const Text('Add URL'),
            ),
            children: <Widget>[
              if (_urls.isEmpty)
                const DernListRow(
                  showChevron: false,
                  icon: Icons.link_off_outlined,
                  title: Text('No URL bindings yet'),
                  subtitle: Text('Add websites or androidapp:// URIs for autofill matching.'),
                )
              else
                for (var i = 0; i < _urls.length; i++)
                  DernListRow(
                    showChevron: false,
                    icon: Icons.link_rounded,
                    title: Text(_urls[i].url),
                    subtitle: Text('Match mode: ${_urls[i].mode}'),
                    trailing: IconButton(
                      tooltip: 'Remove URL',
                      onPressed: () => setState(() => _urls.removeAt(i)),
                      icon: const Icon(Icons.close, size: 20),
                    ),
                  ),
            ],
          ),
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'Custom sections',
            trailing: TextButton.icon(
              onPressed: () => setState(
                () => _sections.add(
                  _EditableSection(
                    title: TextEditingController(text: 'Custom'),
                    fields: <_EditableCustomField>[
                      _EditableCustomField(
                        label: TextEditingController(),
                        value: TextEditingController(),
                      ),
                    ],
                  ),
                ),
              ),
              icon: const Icon(Icons.add, size: 18),
              label: const Text('Add section'),
            ),
            children: <Widget>[
              if (_sections.isEmpty)
                const DernListRow(
                  showChevron: false,
                  icon: Icons.view_list_outlined,
                  title: Text('No custom sections'),
                  subtitle: Text('Group extra recovery codes or metadata into sections.'),
                )
              else
                for (var sIdx = 0; sIdx < _sections.length; sIdx++)
                  Padding(
                    padding: DernInsets.card,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: TextField(
                                controller: _sections[sIdx].title,
                                decoration: const InputDecoration(
                                  labelText: 'Section title',
                                ),
                              ),
                            ),
                            const SizedBox(width: DernSpacing.xs),
                            IconButton(
                              tooltip: 'Remove section',
                              onPressed: () {
                                setState(() {
                                  final removed = _sections.removeAt(sIdx);
                                  removed.dispose();
                                });
                              },
                              icon: const Icon(Icons.delete_outline, size: 20),
                            ),
                          ],
                        ),
                        const SizedBox(height: DernSpacing.sm),
                        for (var fIdx = 0;
                            fIdx < _sections[sIdx].fields.length;
                            fIdx++)
                          Padding(
                            padding: const EdgeInsets.only(bottom: DernSpacing.xs),
                            child: Row(
                              children: <Widget>[
                                Expanded(
                                  child: TextField(
                                    controller: _sections[sIdx].fields[fIdx].label,
                                    decoration: const InputDecoration(
                                      labelText: 'Label',
                                    ),
                                  ),
                                ),
                                const SizedBox(width: DernSpacing.xs),
                                Expanded(
                                  child: TextField(
                                    controller: _sections[sIdx].fields[fIdx].value,
                                    obscureText:
                                        _sections[sIdx].fields[fIdx].kind == 'concealed',
                                    enableIMEPersonalizedLearning:
                                        _sections[sIdx].fields[fIdx].kind != 'concealed',
                                    decoration: const InputDecoration(
                                      labelText: 'Value',
                                    ),
                                  ),
                                ),
                                if (_sections[sIdx].fields.length > 1)
                                  IconButton(
                                    tooltip: 'Remove field',
                                    onPressed: () {
                                      setState(() {
                                        final cf =
                                            _sections[sIdx].fields.removeAt(fIdx);
                                        cf.dispose();
                                      });
                                    },
                                    icon: const Icon(Icons.close, size: 18),
                                  ),
                              ],
                            ),
                          ),
                        Align(
                          alignment: Alignment.centerLeft,
                          child: TextButton.icon(
                            onPressed: () => setState(
                              () => _sections[sIdx].fields.add(
                                _EditableCustomField(
                                  label: TextEditingController(),
                                  value: TextEditingController(),
                                ),
                              ),
                            ),
                            icon: const Icon(Icons.add, size: 16),
                            label: const Text('Add field'),
                          ),
                        ),
                      ],
                    ),
                  ),
            ],
          ),
        ],
      ),
    );
  }

  static const Set<String> _nonGeneratableKeys = <String>{
    'number',
    'cvc',
    'totp',
    'accountNumber',
    'iban',
    'seedPhrase',
  };

  static const Set<String> _explicitGeneratableKeys = <String>{
    'password',
    'adminPassword',
    'passphrase',
    'value',
    'key',
    'secret',
    'pin',
    'privateKey',
    'sshKey',
    'licenseKey',
  };

  bool _isGeneratableField(FieldSpec spec) {
    if (_nonGeneratableKeys.contains(spec.key)) return false;
    return spec.secret || _explicitGeneratableKeys.contains(spec.key);
  }

  GeneratorParams _defaultParamsForField(String key) {
    final s = _genSettings;
    return switch (key) {
      'pin' => s.paramsFor(GeneratorKind.pin),
      'key' || 'secret' when _kind == '#ApiKey' =>
        s.paramsFor(GeneratorKind.apiToken),
      'sshKey' => s.paramsFor(s.sshAlgorithm),
      'privateKey' when _kind == '#SshKey' => s.paramsFor(s.sshAlgorithm),
      'privateKey' => s.paramsFor(GeneratorKind.apiToken),
      'value' when _kind == '#Secret' =>
        (s.defaultKind == GeneratorKind.sshEd25519 ||
                s.defaultKind == GeneratorKind.sshMldsa44Ed25519)
            ? s.paramsFor(GeneratorKind.password)
            : s.defaultParams,
      _ => s.defaultPasswordOrPassphraseParams,
    };
  }

  Future<void> _generateSshKeypair() async {
    final comment = _sshCommentCtrl.text.trim();
    final params = _sshAlgo == GeneratorKind.sshMldsa44Ed25519
        ? GeneratorParams.sshMldsa44Ed25519(comment: comment)
        : GeneratorParams.sshEd25519(comment: comment);
    final gen = await widget.controller.generateSecret(params);
    if (gen == null || !mounted) return;
    final privCtrl = _fieldCtrls.putIfAbsent(
      'privateKey',
      () => TextEditingController(),
    );
    final pubCtrl = _fieldCtrls.putIfAbsent(
      'publicKey',
      () => TextEditingController(),
    );
    setState(() {
      privCtrl.text = gen.value;
      if (gen.publicValue != null && gen.publicValue!.isNotEmpty) {
        pubCtrl.text = gen.publicValue!;
      }
      _sshFingerprint = gen.fingerprint;
      _revealedKeys.add('privateKey');
    });
  }

  Future<void> _generateIntoField(
    TextEditingController ctrl,
    String key, {
    GeneratorKind? kindOverride,
  }) async {
    final params = kindOverride != null
        ? _genSettings.paramsFor(kindOverride)
        : _defaultParamsForField(key);
    final gen = await widget.controller.generateSecret(
      params,
      domain: _urls.isNotEmpty ? _urls.first.url : null,
    );
    if (gen == null || !mounted) return;
    setState(() {
      ctrl.text = gen.value;
      _revealedKeys.add(key);
      if (key.startsWith('env_')) _revealedOpenValues.add(ctrl);
      if (key == 'privateKey' && _kind == '#SshKey') {
        final pubCtrl = _fieldCtrls.putIfAbsent(
          'publicKey',
          () => TextEditingController(),
        );
        if (gen.publicValue != null && gen.publicValue!.isNotEmpty) {
          pubCtrl.text = gen.publicValue!;
        }
        _sshFingerprint = gen.fingerprint;
      }
    });
  }

  Future<void> _showFieldGeneratorSheet(
    TextEditingController ctrl,
    String fieldKey,
  ) async {
    final chosen = await showModalBottomSheet<GeneratorKind>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(
                DernSpacing.lg,
                DernSpacing.md,
                DernSpacing.lg,
                DernSpacing.xs,
              ),
              child: Text(
                'Generate ${formatFieldLabel(fieldKey)}',
                style: Theme.of(ctx).textTheme.titleMedium,
              ),
            ),
            for (final kind in GeneratorKind.values)
              ListTile(
                key: Key('item_gen_sheet_${fieldKey}_${kind.wireName}'),
                leading: Icon(
                  switch (kind) {
                    GeneratorKind.password => Icons.password,
                    GeneratorKind.passphrase => Icons.short_text,
                    GeneratorKind.pin => Icons.pin_outlined,
                    GeneratorKind.apiToken => Icons.key_outlined,
                    GeneratorKind.sshEd25519 ||
                    GeneratorKind.sshMldsa44Ed25519 =>
                      Icons.terminal,
                  },
                ),
                title: Text(kind.label),
                subtitle: Text(_describeSavedKind(kind)),
                onTap: () => Navigator.of(ctx).pop(kind),
              ),
            const SizedBox(height: DernSpacing.sm),
          ],
        ),
      ),
    );
    if (chosen != null && mounted) {
      await _generateIntoField(ctrl, fieldKey, kindOverride: chosen);
    }
  }

  String _describeSavedKind(GeneratorKind kind) => switch (kind) {
        GeneratorKind.password =>
          '${_genSettings.passwordLength} chars · saved default',
        GeneratorKind.passphrase =>
          '${_genSettings.passphraseWords} Diceware words (${_genSettings.passphraseSeparator})',
        GeneratorKind.pin => '${_genSettings.pinLength} digits',
        GeneratorKind.apiToken =>
          '${_genSettings.tokenFormat.label} (${_genSettings.tokenByteLen} bytes)',
        GeneratorKind.sshEd25519 => 'OpenSSH Ed25519 keypair',
        GeneratorKind.sshMldsa44Ed25519 => 'Post-quantum ML-DSA-44 + Ed25519 keypair',
      };

  Widget _buildOpenFields() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        for (var i = 0; i < _openFields.length; i++)
          Padding(
            padding: const EdgeInsets.only(bottom: DernSpacing.sm),
            child: Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    key: Key('item_env_key_$i'),
                    controller: _openFields[i].key,
                    textCapitalization: TextCapitalization.none,
                    autocorrect: false,
                    enableSuggestions: false,
                    enableIMEPersonalizedLearning: false,
                    smartDashesType: SmartDashesType.disabled,
                    smartQuotesType: SmartQuotesType.disabled,
                    spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
                    decoration: const InputDecoration(labelText: 'Variable / Key'),
                  ),
                ),
                const SizedBox(width: DernSpacing.xs),
                Expanded(
                  child: _buildOpenSecretValueField(i),
                ),
                const SizedBox(width: DernSpacing.xxs),
                IconButton.filledTonal(
                  key: Key('item_env_generate_$i'),
                  tooltip: 'Generate secret value',
                  onPressed: () => unawaited(
                    _generateIntoField(_openFields[i].value, 'env_$i'),
                  ),
                  icon: const Icon(Icons.casino_outlined, size: 19),
                ),
                if (_openFields.length > 1)
                  IconButton(
                    tooltip: 'Remove variable',
                    onPressed: () {
                      setState(() {
                        final pair = _openFields.removeAt(i);
                        _revealedOpenValues.remove(pair.value);
                        pair.key.dispose();
                        pair.value.dispose();
                      });
                    },
                    icon: const Icon(Icons.close, size: 18),
                  ),
              ],
            ),
          ),
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton.icon(
            onPressed: () => setState(
              () => _openFields.add(
                MapEntry(TextEditingController(), TextEditingController()),
              ),
            ),
            icon: const Icon(Icons.add, size: 18),
            label: const Text('Add variable'),
          ),
        ),
      ],
    );
  }

  /// The value of an open (#Env) variable is a secret: it is obscured until
  /// revealed, and keyboard suggestions and learning are off so the IME does
  /// not keep it outside the vault.
  Widget _buildOpenSecretValueField(int index) {
    final valueCtrl = _openFields[index].value;
    final isRevealed = _revealedOpenValues.contains(valueCtrl);
    return TextField(
      key: Key('item_env_value_$index'),
      controller: valueCtrl,
      obscureText: !isRevealed,
      keyboardType: TextInputType.visiblePassword,
      textCapitalization: TextCapitalization.none,
      autocorrect: false,
      enableSuggestions: false,
      enableIMEPersonalizedLearning: false,
      smartDashesType: SmartDashesType.disabled,
      smartQuotesType: SmartQuotesType.disabled,
      spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
      decoration: InputDecoration(
        labelText: 'Secret value',
        suffixIcon: IconButton(
          key: Key('item_env_reveal_$index'),
          tooltip: isRevealed ? 'Hide' : 'Reveal',
          onPressed: () => setState(() {
            if (!_revealedOpenValues.remove(valueCtrl)) {
              _revealedOpenValues.add(valueCtrl);
            }
          }),
          icon: Icon(
            isRevealed ? Icons.visibility_off_outlined : Icons.visibility_outlined,
          ),
        ),
      ),
    );
  }

  Widget _buildSpecField(FieldSpec spec) {
    final ctrl = _fieldCtrls.putIfAbsent(spec.key, () => TextEditingController());
    final label = formatFieldLabel(spec.key);
    final isRevealed = _revealedKeys.contains(spec.key);
    final obscure = spec.secret && !spec.multiline && !isRevealed;
    final canGenerate = _isGeneratableField(spec);

    const urlFieldKeys = <String>{
      'url',
      'website',
      'adminUrl',
      'host',
      'rpId',
      'userHandle',
      'totp',
      'did',
    };
    const technicalFieldKeys = <String>{
      'username',
      'user',
      'userName',
      'publicKey',
      'address',
      'derivationPath',
      'macAddress',
      'credentialId',
    };
    final isUrlField = urlFieldKeys.contains(spec.key);
    final isEmailField = spec.key == 'email';
    final disableTextAssist = spec.secret ||
        isUrlField ||
        isEmailField ||
        technicalFieldKeys.contains(spec.key);
    final keyboardType = spec.multiline
        ? TextInputType.multiline
        : (isUrlField
            ? TextInputType.url
            : (isEmailField ? TextInputType.emailAddress : null));

    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Expanded(
          child: TextField(
            key: Key('item_field_${spec.key}'),
            controller: ctrl,
            obscureText: obscure,
            maxLines: spec.multiline ? 4 : 1,
            keyboardType: keyboardType,
            textCapitalization: TextCapitalization.none,
            autocorrect: !disableTextAssist,
            enableSuggestions: !disableTextAssist,
            enableIMEPersonalizedLearning: !disableTextAssist,
            smartDashesType:
                disableTextAssist ? SmartDashesType.disabled : null,
            smartQuotesType:
                disableTextAssist ? SmartQuotesType.disabled : null,
            spellCheckConfiguration: disableTextAssist
                ? const SpellCheckConfiguration.disabled()
                : null,
            decoration: InputDecoration(
              labelText: spec.required ? '$label *' : label,
              hintText: spec.hint,
              suffixIcon: spec.secret && !spec.multiline
                  ? IconButton(
                      tooltip: isRevealed ? 'Hide' : 'Reveal',
                      onPressed: () => setState(() {
                        if (!_revealedKeys.remove(spec.key)) {
                          _revealedKeys.add(spec.key);
                        }
                      }),
                      icon: Icon(
                        isRevealed
                            ? Icons.visibility_off_outlined
                            : Icons.visibility_outlined,
                        size: 20,
                      ),
                    )
                  : null,
            ),
            onChanged: (_) {
              if (_kind == '#Database') setState(() {});
            },
          ),
        ),
        if (canGenerate) ...<Widget>[
          Padding(
            padding: const EdgeInsets.only(left: DernSpacing.xs, top: 6),
            child: IconButton.filledTonal(
              key: Key('item_field_generate_${spec.key}'),
              tooltip: 'Generate ${label.toLowerCase()}',
              constraints: const BoxConstraints(minWidth: 38, minHeight: 38),
              onPressed: () => unawaited(_generateIntoField(ctrl, spec.key)),
              icon: const Icon(Icons.casino_outlined, size: 19),
            ),
          ),
          Padding(
            padding: const EdgeInsets.only(left: 2, top: 6),
            child: IconButton(
              key: Key('item_field_gen_options_${spec.key}'),
              tooltip: 'Generator type options',
              constraints: const BoxConstraints(minWidth: 34, minHeight: 38),
              onPressed: () => unawaited(_showFieldGeneratorSheet(ctrl, spec.key)),
              icon: const Icon(Icons.tune, size: 18),
            ),
          ),
        ],
      ],
    );
  }

  List<ItemField> _collectFields() {
    final tpl = _resolvedType;
    if (tpl != null && tpl.open) {
      return <ItemField>[
        for (final pair in _openFields)
          if (pair.key.text.trim().isNotEmpty && pair.value.text.isNotEmpty)
            ItemField(key: pair.key.text.trim(), value: pair.value.text),
      ];
    }

    final allowedKeys = <String>{
      if (tpl != null) ...tpl.fields.map((f) => f.key),
      if (widget.existing?.kind == _kind)
        for (final f in widget.existing!.fields)
          if (!f.derived) f.key,
    };

    return <ItemField>[
      for (final e in _fieldCtrls.entries)
        if ((allowedKeys.isEmpty || allowedKeys.contains(e.key)) &&
            e.value.text.isNotEmpty)
          ItemField(key: e.key, value: e.value.text),
    ];
  }

  Future<void> _addUrlDialog() async {
    final urlCtrl = TextEditingController();
    var mode = 'domain';
    try {
      await showDialog<void>(
        context: context,
        builder: (ctx) => StatefulBuilder(
          builder: (ctx, setDialog) => AlertDialog(
            title: const Text('Add URL binding'),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TextField(
                  key: const Key('item_editor_add_url_field'),
                  controller: urlCtrl,
                  keyboardType: TextInputType.url,
                  textCapitalization: TextCapitalization.none,
                  autocorrect: false,
                  enableSuggestions: false,
                  smartDashesType: SmartDashesType.disabled,
                  smartQuotesType: SmartQuotesType.disabled,
                  spellCheckConfiguration:
                      const SpellCheckConfiguration.disabled(),
                  decoration: const InputDecoration(
                    labelText: 'URL or androidapp:// URI',
                  ),
                ),
                const SizedBox(height: DernInsets.fieldGap),
                DropdownButtonFormField<String>(
                  initialValue: mode,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Match mode'),
                  items: const <String>['domain', 'host', 'exact', 'startsWith', 'never']
                      .map(
                        (m) => DropdownMenuItem<String>(
                          value: m,
                          child: Text(
                            m,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: (v) => setDialog(() => mode = v ?? 'domain'),
                ),
              ],
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(ctx).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () {
                  if (urlCtrl.text.trim().isNotEmpty) {
                    setState(
                      () => _urls.add(
                        UrlBindingEntry(url: urlCtrl.text.trim(), mode: mode),
                      ),
                    );
                  }
                  Navigator.of(ctx).pop();
                },
                child: const Text('Add'),
              ),
            ],
          ),
        ),
      );
    } finally {
      urlCtrl.dispose();
    }
  }

  Future<void> _save(BuildContext context) async {
    final tags = _tagsCtrl.text
        .split(',')
        .map((t) => t.trim())
        .where((t) => t.isNotEmpty)
        .toList();
    final sections = <CustomSectionEntry>[
      for (final s in _sections)
        if (s.title.text.trim().isNotEmpty)
          CustomSectionEntry(
            title: s.title.text.trim(),
            fields: <CustomFieldEntry>[
              for (final f in s.fields)
                if (f.label.text.trim().isNotEmpty && f.value.text.isNotEmpty)
                  CustomFieldEntry(
                    label: f.label.text.trim(),
                    value: f.value.text,
                    kind: f.kind,
                  ),
            ],
          ),
    ];

    final saved = await widget.controller.saveItem(
      widget.vault.reference,
      RichItemInput(
        name: _nameCtrl.text.trim(),
        kind: _kind,
        fields: _collectFields(),
        notes: _notesCtrl.text.trim().isEmpty ? null : _notesCtrl.text.trim(),
        tags: tags,
        favorite: _favorite,
        archived: _archived,
        urls: _urls,
        sections: sections,
      ),
    );
    if (saved != null && context.mounted) {
      Navigator.of(context).pop();
    }
  }
}

class _EditableSection {
  _EditableSection({required this.title, required this.fields});
  final TextEditingController title;
  final List<_EditableCustomField> fields;

  void dispose() {
    title.dispose();
    for (final f in fields) {
      f.dispose();
    }
  }
}

class _EditableCustomField {
  _EditableCustomField({
    required this.label,
    required this.value,
    this.kind = 'text',
  });
  final TextEditingController label;
  final TextEditingController value;
  final String kind;

  void dispose() {
    label.dispose();
    value.dispose();
  }
}
