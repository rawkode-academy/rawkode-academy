import 'package:material_ui/material_ui.dart';

import '../bridge/item_templates.dart';
import '../bridge/models.dart';
import '../security/generator.dart';
import '../state/dern_controller.dart';

/// Rich item creator and editor supporting all 20 CUE item templates, open `#Env`
/// keys, live derived preview, URL match modes, custom sections, and CSPRNG
/// inline secret generation.
class ItemEditorScreen extends StatefulWidget {
  const ItemEditorScreen({
    super.key,
    required this.controller,
    required this.vault,
    this.existing,
  });

  final DernController controller;
  final VaultSummary vault;
  final ItemDetail? existing;

  @override
  State<ItemEditorScreen> createState() => _ItemEditorScreenState();
}

class _ItemEditorScreenState extends State<ItemEditorScreen> {
  late final TextEditingController _nameCtrl;
  late final TextEditingController _notesCtrl;
  late final TextEditingController _tagsCtrl;
  late String _kind;
  late bool _favorite;
  late bool _archived;

  final Map<String, TextEditingController> _fieldCtrls = <String, TextEditingController>{};
  final List<UrlBindingEntry> _urls = <UrlBindingEntry>[];
  final List<_EditableSection> _sections = <_EditableSection>[];
  final List<MapEntry<TextEditingController, TextEditingController>> _openFields =
      <MapEntry<TextEditingController, TextEditingController>>[];

  @override
  void initState() {
    super.initState();
    final ex = widget.existing;
    _nameCtrl = TextEditingController(text: ex?.name ?? '');
    _notesCtrl = TextEditingController(text: ex?.notes ?? '');
    _tagsCtrl = TextEditingController(text: ex?.tags.join(', ') ?? '');
    _kind = ex?.kind ?? '#Login';
    _favorite = ex?.favorite ?? false;
    _archived = ex?.archived ?? false;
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

  void _syncTemplateControllers() {
    final tpl = findTemplateByKind(_kind);
    final existingMap = <String, String>{
      for (final f in widget.existing?.fields ?? const <ItemField>[])
        if (!f.derived) f.key: f.value,
    };

    if (tpl != null && !tpl.open) {
      for (final spec in tpl.fields) {
        _fieldCtrls.putIfAbsent(
          spec.key,
          () => TextEditingController(text: existingMap[spec.key] ?? ''),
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
    for (final c in _fieldCtrls.values) {
      c.dispose();
    }
    for (final e in _openFields) {
      e.key.dispose();
      e.value.dispose();
    }
    for (final s in _sections) {
      s.title.dispose();
      for (final f in s.fields) {
        f.label.dispose();
        f.value.dispose();
      }
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final templates = widget.controller.itemTypes.isNotEmpty
        ? widget.controller.itemTypes
        : coreItemTemplates;
    final currentTpl = findTemplateByKind(_kind) ?? templates.first;
    final derivedPreview = evaluateDerivedFields(_kind, _collectFields());

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.existing == null ? 'New item · ${widget.vault.name}' : 'Edit ${widget.existing!.name}'),
        actions: <Widget>[
          FilledButton(
            key: const Key('item_editor_save_btn'),
            onPressed: _nameCtrl.text.trim().isEmpty ? null : () => _save(context),
            child: const Text('Save'),
          ),
          const SizedBox(width: 12),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 740),
          child: ListView(
            padding: const EdgeInsets.all(20),
            children: <Widget>[
              DropdownButtonFormField<String>(
                key: const Key('item_editor_kind_dropdown'),
                initialValue: currentTpl.kind,
                decoration: const InputDecoration(labelText: 'Item type (CUE template)'),
                items: templates
                    .map(
                      (t) => DropdownMenuItem<String>(
                        value: t.kind,
                        child: Text('${t.kind} — ${t.description}', overflow: TextOverflow.ellipsis),
                      ),
                    )
                    .toList(),
                onChanged: widget.existing == null
                    ? (val) {
                        if (val == null) return;
                        setState(() {
                          _kind = val;
                          _syncTemplateControllers();
                        });
                      }
                    : null,
              ),
              const SizedBox(height: 12),
              TextField(
                key: const Key('item_editor_name_field'),
                controller: _nameCtrl,
                decoration: const InputDecoration(labelText: 'Item name'),
                onChanged: (_) => setState(() {}),
              ),
              const SizedBox(height: 14),
              if (currentTpl.open)
                _buildOpenFields()
              else
                for (final spec in currentTpl.fields) _buildSpecField(spec),
              if (derivedPreview.any((f) => f.derived)) ...<Widget>[
                const SizedBox(height: 8),
                for (final df in derivedPreview.where((f) => f.derived))
                  Card(
                    child: ListTile(
                      dense: true,
                      leading: const Icon(Icons.auto_fix_high),
                      title: Text('Derived ${df.key}'),
                      subtitle: SelectableText(df.value),
                    ),
                  ),
              ],
              const SizedBox(height: 12),
              TextField(
                controller: _tagsCtrl,
                decoration: const InputDecoration(
                  labelText: 'Tags (comma-separated)',
                  hintText: 'prod, infra, 2fa',
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _notesCtrl,
                maxLines: 3,
                decoration: const InputDecoration(labelText: 'Notes'),
              ),
              const SizedBox(height: 12),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                value: _favorite,
                onChanged: (v) => setState(() => _favorite = v),
                title: const Text('Pin as favourite'),
              ),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                value: _archived,
                onChanged: (v) => setState(() => _archived = v),
                title: const Text('Archive item'),
              ),
              const Divider(height: 24),
              Row(
                children: <Widget>[
                  Expanded(
                    child: Text('URL bindings', style: Theme.of(context).textTheme.titleMedium),
                  ),
                  TextButton.icon(
                    onPressed: _addUrlDialog,
                    icon: const Icon(Icons.add_link),
                    label: const Text('Add URL'),
                  ),
                ],
              ),
              for (var i = 0; i < _urls.length; i++)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: Text(_urls[i].url),
                  subtitle: Text('Mode: ${_urls[i].mode}'),
                  trailing: IconButton(
                    onPressed: () => setState(() => _urls.removeAt(i)),
                    icon: const Icon(Icons.close),
                  ),
                ),
              const Divider(height: 24),
              Row(
                children: <Widget>[
                  Expanded(
                    child: Text('Custom sections', style: Theme.of(context).textTheme.titleMedium),
                  ),
                  TextButton.icon(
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
                    icon: const Icon(Icons.add),
                    label: const Text('Add section'),
                  ),
                ],
              ),
              for (final sec in _sections)
                Card(
                  child: Padding(
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      children: <Widget>[
                        TextField(
                          controller: sec.title,
                          decoration: const InputDecoration(labelText: 'Section title'),
                        ),
                        const SizedBox(height: 8),
                        for (final cf in sec.fields)
                          Padding(
                            padding: const EdgeInsets.only(bottom: 8),
                            child: Row(
                              children: <Widget>[
                                Expanded(
                                  child: TextField(
                                    controller: cf.label,
                                    decoration: const InputDecoration(labelText: 'Label'),
                                  ),
                                ),
                                const SizedBox(width: 8),
                                Expanded(
                                  child: TextField(
                                    controller: cf.value,
                                    obscureText: cf.kind == 'concealed',
                                    decoration: const InputDecoration(labelText: 'Value'),
                                  ),
                                ),
                              ],
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildOpenFields() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        for (var i = 0; i < _openFields.length; i++)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    controller: _openFields[i].key,
                    decoration: const InputDecoration(labelText: 'Variable / Key'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: TextField(
                    controller: _openFields[i].value,
                    decoration: const InputDecoration(labelText: 'Secret value'),
                  ),
                ),
              ],
            ),
          ),
        OutlinedButton.icon(
          onPressed: () => setState(
            () => _openFields.add(MapEntry(TextEditingController(), TextEditingController())),
          ),
          icon: const Icon(Icons.add),
          label: const Text('Add key/value variable'),
        ),
      ],
    );
  }

  Widget _buildSpecField(FieldSpec spec) {
    final ctrl = _fieldCtrls.putIfAbsent(spec.key, () => TextEditingController());
    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Expanded(
            child: TextField(
              key: Key('item_field_${spec.key}'),
              controller: ctrl,
              obscureText: spec.secret && !spec.multiline,
              maxLines: spec.multiline ? 4 : 1,
              decoration: InputDecoration(
                labelText: spec.required ? '${spec.key} *' : spec.key,
                hintText: spec.hint,
              ),
              onChanged: (_) {
                if (_kind == '#Database') setState(() {});
              },
            ),
          ),
          if (spec.key == 'password')
            Padding(
              padding: const EdgeInsets.only(left: 8, top: 6),
              child: IconButton.filledTonal(
                tooltip: 'Generate strong password',
                onPressed: () {
                  final gen = SecretGenerator.generate(const GeneratorParams.password(length: 20));
                  setState(() => ctrl.text = gen.value);
                },
                icon: const Icon(Icons.casino_outlined),
              ),
            ),
        ],
      ),
    );
  }

  List<ItemField> _collectFields() {
    final tpl = findTemplateByKind(_kind);
    if (tpl != null && tpl.open) {
      return <ItemField>[
        for (final pair in _openFields)
          if (pair.key.text.trim().isNotEmpty && pair.value.text.isNotEmpty)
            ItemField(key: pair.key.text.trim(), value: pair.value.text),
      ];
    }
    return <ItemField>[
      for (final e in _fieldCtrls.entries)
        if (e.value.text.isNotEmpty) ItemField(key: e.key, value: e.value.text),
    ];
  }

  Future<void> _addUrlDialog() async {
    final urlCtrl = TextEditingController();
    var mode = 'domain';
    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialog) => AlertDialog(
          title: const Text('Add URL binding'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              TextField(
                controller: urlCtrl,
                decoration: const InputDecoration(labelText: 'URL or androidapp:// URI'),
              ),
              const SizedBox(height: 10),
              DropdownButtonFormField<String>(
                initialValue: mode,
                decoration: const InputDecoration(labelText: 'Match mode'),
                items: const <String>['domain', 'host', 'exact', 'startsWith', 'never']
                    .map((m) => DropdownMenuItem<String>(value: m, child: Text(m)))
                    .toList(),
                onChanged: (v) => setDialog(() => mode = v ?? 'domain'),
              ),
            ],
          ),
          actions: <Widget>[
            TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
            FilledButton(
              onPressed: () {
                if (urlCtrl.text.trim().isNotEmpty) {
                  setState(() => _urls.add(UrlBindingEntry(url: urlCtrl.text.trim(), mode: mode)));
                }
                Navigator.of(ctx).pop();
              },
              child: const Text('Add'),
            ),
          ],
        ),
      ),
    );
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
}
