import DernKit
import SwiftUI

private struct EditableFieldModel: Identifiable {
    let id = UUID()
    var key: String
    var value: String
    let spec: FieldSpec?
}

private struct EditableUrlModel: Identifiable {
    let id = UUID()
    var url: String = ""
    var mode: String = "domain"
    var label: String = ""
}

private struct EditableCustomFieldModel: Identifiable {
    let id = UUID()
    var label: String = ""
    var value: String = ""
    var kind: String = "text"
}

private struct EditableSectionModel: Identifiable {
    let id = UUID()
    var title: String = ""
    var fields: [EditableCustomFieldModel] = []
}

private let urlMatchModes = ["domain", "host", "exact", "startsWith", "never"]
private let customFieldKinds = ["text", "concealed", "totp", "url", "email", "date", "monthYear", "phone", "address", "reference"]

struct ItemEditorView: View {
    @Bindable var model: DernAppModel
    let vault: VaultSummary
    let existing: ItemDetail?
    @Environment(\.dismiss) private var dismiss

    @State private var itemName = ""
    @State private var selectedKind = "#Login"
    @State private var fields: [EditableFieldModel] = []
    @State private var notes = ""
    @State private var favorite = false
    @State private var tags: [String] = []
    @State private var newTag = ""
    @State private var urls: [EditableUrlModel] = []
    @State private var sections: [EditableSectionModel] = []
    @State private var revealedFields: Set<UUID> = []

    @State private var generatorTargetId: UUID?
    @State private var generatorTargetCustomIds: (UUID, UUID)?
    @State private var totpScanTargetId: UUID?
    @State private var totpScanCustomIds: (UUID, UUID)?
    @State private var scanError: String?

    private var activeType: ItemTypeInfo? {
        model.itemTypes.first { $0.kind == selectedKind }
    }

    var body: some View {
        Form {
            Section("Item") {
                TextField("Name", text: $itemName)
                if !model.itemTypes.isEmpty {
                    Picker("Type", selection: $selectedKind) {
                        ForEach(model.itemTypes, id: \.kind) { info in
                            Text(DernBridge.kindLabel(info.kind)).tag(info.kind)
                        }
                    }
                }
                if let desc = activeType?.description, !desc.isEmpty {
                    Text(desc)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            if let scanError {
                Section {
                    Text(scanError)
                        .font(.caption)
                        .foregroundStyle(.red)
                }
            }

            Section("Fields") {
                ForEach($fields) { $field in
                    // Default-deny: open fields and every #Env value are masked.
                    let isSecret = FieldSecrecy.isSecret(
                        key: field.key,
                        specSecret: field.spec?.secret,
                        kind: selectedKind
                    )
                    let isTotp = field.key.lowercased() == "totp"
                    VStack(alignment: .leading, spacing: 6) {
                        if field.spec == nil {
                            HStack {
                                TextField("Field key", text: $field.key)
                                    .font(.caption.weight(.semibold))
                                    .textInputAutocapitalization(.never)
                                    .autocorrectionDisabled()
                                Button(role: .destructive) {
                                    fields.removeAll { $0.id == field.id }
                                } label: {
                                    Image(systemName: "minus.circle.fill")
                                }
                                .buttonStyle(.borderless)
                            }
                        } else {
                            Text(field.key + (field.spec?.required == true ? " *" : ""))
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                        }

                        HStack {
                            if isSecret && !revealedFields.contains(field.id) {
                                SecureField(field.spec?.hint ?? field.key, text: $field.value)
                                    .textInputAutocapitalization(.never)
                                    .autocorrectionDisabled()
                            } else {
                                TextField(field.spec?.hint ?? field.key, text: $field.value, axis: (field.spec?.multiline == true) ? .vertical : .horizontal)
                                    .textInputAutocapitalization(.never)
                                    .autocorrectionDisabled()
                            }
                            if isSecret {
                                Button {
                                    if revealedFields.contains(field.id) {
                                        revealedFields.remove(field.id)
                                    } else {
                                        revealedFields.insert(field.id)
                                    }
                                } label: {
                                    Image(systemName: revealedFields.contains(field.id) ? "eye.slash" : "eye")
                                }
                                .buttonStyle(.borderless)

                                Button {
                                    generatorTargetId = field.id
                                } label: {
                                    Image(systemName: "die.face.5")
                                }
                                .buttonStyle(.borderless)
                            }
                            if isTotp {
                                Button {
                                    totpScanTargetId = field.id
                                } label: {
                                    Image(systemName: "qrcode.viewfinder")
                                }
                                .buttonStyle(.borderless)
                            }
                        }
                    }
                    .padding(.vertical, 2)
                }

                if activeType == nil || activeType?.open == true {
                    Button {
                        fields.append(EditableFieldModel(key: "", value: "", spec: nil))
                    } label: {
                        Label("Add Custom Field", systemImage: "plus")
                    }
                }
            }

            Section("Tags & Flags") {
                Toggle("Favourite", isOn: $favorite)
                if !tags.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            ForEach(tags, id: \.self) { tag in
                                Button {
                                    tags.removeAll { $0 == tag }
                                } label: {
                                    Label(tag, systemImage: "xmark.circle.fill")
                                        .font(.caption)
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 5)
                                        .background(.tint.opacity(0.14), in: Capsule())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }
                HStack {
                    TextField("Add tag", text: $newTag)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    Button("Add") {
                        let clean = newTag.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !clean.isEmpty && !tags.contains(clean) {
                            tags.append(clean)
                        }
                        newTag = ""
                    }
                    .disabled(newTag.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }

            Section("Additional URLs & Match Modes") {
                ForEach($urls) { $entry in
                    VStack(alignment: .leading, spacing: 6) {
                        TextField("https://example.com or androidapp://...", text: $entry.url)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                        HStack {
                            Picker("Match", selection: $entry.mode) {
                                ForEach(urlMatchModes, id: \.self) { m in
                                    Text(m).tag(m)
                                }
                            }
                            TextField("Label (optional)", text: $entry.label)
                        }
                    }
                }
                .onDelete { offsets in
                    urls.remove(atOffsets: offsets)
                }
                Button {
                    urls.append(EditableUrlModel())
                } label: {
                    Label("Add URL Binding", systemImage: "plus")
                }
            }

            Section("Custom Sections") {
                ForEach($sections) { $sec in
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            TextField("Section title", text: $sec.title)
                                .font(.headline)
                            Button(role: .destructive) {
                                sections.removeAll { $0.id == sec.id }
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                        }
                        ForEach($sec.fields) { $cf in
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    TextField("Label", text: $cf.label)
                                    Picker("Kind", selection: $cf.kind) {
                                        ForEach(customFieldKinds, id: \.self) { k in
                                            Text(k).tag(k)
                                        }
                                    }
                                }
                                let customSecret = FieldSecrecy.isSecret(
                                    key: cf.label,
                                    specSecret: nil,
                                    kind: selectedKind,
                                    customKind: cf.kind
                                )
                                HStack {
                                    if customSecret && !revealedFields.contains(cf.id) {
                                        SecureField("Value", text: $cf.value)
                                            .textInputAutocapitalization(.never)
                                            .autocorrectionDisabled()
                                    } else {
                                        TextField("Value", text: $cf.value)
                                            .textInputAutocapitalization(.never)
                                            .autocorrectionDisabled()
                                    }
                                    if customSecret {
                                        Button {
                                            if revealedFields.contains(cf.id) {
                                                revealedFields.remove(cf.id)
                                            } else {
                                                revealedFields.insert(cf.id)
                                            }
                                        } label: {
                                            Image(systemName: revealedFields.contains(cf.id) ? "eye.slash" : "eye")
                                        }
                                        .buttonStyle(.borderless)
                                    }
                                    if cf.kind == "concealed" || cf.kind == "totp" {
                                        Button {
                                            generatorTargetCustomIds = (sec.id, cf.id)
                                        } label: {
                                            Image(systemName: "die.face.5")
                                        }
                                        .buttonStyle(.borderless)
                                    }
                                    if cf.kind == "totp" {
                                        Button {
                                            totpScanCustomIds = (sec.id, cf.id)
                                        } label: {
                                            Image(systemName: "qrcode.viewfinder")
                                        }
                                        .buttonStyle(.borderless)
                                    }
                                }
                            }
                            .padding(.vertical, 4)
                        }
                        Button {
                            sec.fields.append(EditableCustomFieldModel())
                        } label: {
                            Label("Add Field", systemImage: "plus")
                        }
                    }
                }
                Button {
                    sections.append(EditableSectionModel(title: "Extra", fields: [EditableCustomFieldModel()]))
                } label: {
                    Label("Add Custom Section", systemImage: "plus")
                }
            }

            Section("Notes") {
                TextField("Notes", text: $notes, axis: .vertical)
                    .lineLimit(3...8)
            }
        }
        .navigationTitle(existing?.name ?? "New Item")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Save") {
                    Task {
                        let ok = await save()
                        if ok { dismiss() }
                    }
                }
                .disabled(itemName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || model.busy)
            }
        }
        .onAppear {
            loadInitialState()
        }
        .onChange(of: selectedKind) { _, _ in
            rebuildFieldsForSelectedType()
        }
        .sheet(isPresented: Binding(
            get: { generatorTargetId != nil || generatorTargetCustomIds != nil },
            set: {
                if !$0 {
                    generatorTargetId = nil
                    generatorTargetCustomIds = nil
                }
            }
        )) {
            GeneratorSheet(model: model, domainHint: currentDomainHint()) { secret in
                if let fid = generatorTargetId,
                   let idx = fields.firstIndex(where: { $0.id == fid }) {
                    fields[idx].value = secret.value
                } else if let (sid, cid) = generatorTargetCustomIds,
                          let sIdx = sections.firstIndex(where: { $0.id == sid }),
                          let cIdx = sections[sIdx].fields.firstIndex(where: { $0.id == cid }) {
                    sections[sIdx].fields[cIdx].value = secret.value
                }
                generatorTargetId = nil
                generatorTargetCustomIds = nil
            }
        }
        .sheet(isPresented: Binding(
            get: { totpScanTargetId != nil || totpScanCustomIds != nil },
            set: {
                if !$0 {
                    totpScanTargetId = nil
                    totpScanCustomIds = nil
                }
            }
        )) {
            QRScannerSheet(
                title: "Scan TOTP QR",
                subtitle: "Scan an authenticator otpauth://totp/... QR code.",
                placeholder: "otpauth://totp/... or Base32 secret"
            ) { raw in
                do {
                    let validated = try validateTotpSecret(totp: raw)
                    return .success(validated)
                } catch let err {
                    return .failure(QRScanValidationError(DernBridge.message(of: err)))
                }
            } onScanned: { validated in
                if let fid = totpScanTargetId,
                   let idx = fields.firstIndex(where: { $0.id == fid }) {
                    fields[idx].value = validated
                    revealedFields.insert(fid)
                } else if let (sid, cid) = totpScanCustomIds,
                          let sIdx = sections.firstIndex(where: { $0.id == sid }),
                          let cIdx = sections[sIdx].fields.firstIndex(where: { $0.id == cid }) {
                    sections[sIdx].fields[cIdx].value = validated
                }
                totpScanTargetId = nil
                totpScanCustomIds = nil
            }
        }
    }

    private func loadInitialState() {
        if let existing {
            itemName = existing.name
            selectedKind = existing.kind
            notes = existing.notes ?? ""
            favorite = existing.favorite
            tags = existing.tags
            urls = existing.urls.map { EditableUrlModel(url: $0.url, mode: $0.mode, label: $0.label ?? "") }
            sections = existing.sections.map { sec in
                EditableSectionModel(
                    title: sec.title,
                    fields: sec.fields.map { EditableCustomFieldModel(label: $0.label, value: $0.value, kind: $0.kind) }
                )
            }
        } else if let firstKind = model.itemTypes.first?.kind {
            selectedKind = firstKind
        }
        rebuildFieldsForSelectedType(initialExisting: existing)
    }

    private func rebuildFieldsForSelectedType(initialExisting: ItemDetail? = nil) {
        // Keys can repeat or be blank while they are being typed, so keep
        // the list rather than a dictionary.
        var typed = fields.map { (key: $0.key, value: $0.value) }
        if typed.isEmpty, let initialExisting {
            typed = initialExisting.fields.filter { !$0.derived }.map { (key: $0.key, value: $0.value) }
        }
        let specs = activeType?.fields ?? []
        var next: [EditableFieldModel] = specs.map { spec in
            let index = typed.firstIndex { $0.key == spec.key }
            let val = index.map { typed.remove(at: $0).value } ?? ""
            return EditableFieldModel(key: spec.key, value: val, spec: spec)
        }
        for field in typed.sorted(by: { $0.key < $1.key }) where !field.key.isEmpty || !field.value.isEmpty {
            next.append(EditableFieldModel(key: field.key, value: field.value, spec: nil))
        }
        fields = next
    }

    private func currentDomainHint() -> String? {
        fields.first(where: { ["url", "website"].contains($0.key.lowercased()) && !$0.value.isEmpty })?.value
    }

    private func save() async -> Bool {
        let input = RichItemInput(
            name: itemName.trimmingCharacters(in: .whitespacesAndNewlines),
            kind: selectedKind,
            fields: fields.compactMap { f in
                let k = f.key.trimmingCharacters(in: .whitespacesAndNewlines)
                // A value without a name, label or title goes to Rust, which
                // refuses it: dropping it here would lose it without a word.
                guard !f.value.isEmpty else { return nil }
                return ItemField(key: k, value: f.value, derived: false)
            },
            notes: notes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : notes,
            tags: tags,
            favorite: favorite,
            archived: existing?.archived ?? false,
            urls: urls.compactMap { u in
                let trimmed = u.url.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty else { return nil }
                let label = u.label.trimmingCharacters(in: .whitespacesAndNewlines)
                return UrlBindingEntry(url: trimmed, mode: u.mode, label: label.isEmpty ? nil : label)
            },
            sections: sections.compactMap { sec in
                let title = sec.title.trimmingCharacters(in: .whitespacesAndNewlines)
                let cf = sec.fields.compactMap { field -> CustomFieldEntry? in
                    let label = field.label.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !field.value.isEmpty else { return nil }
                    return CustomFieldEntry(label: label, value: field.value, kind: field.kind)
                }
                guard !title.isEmpty || !cf.isEmpty else { return nil }
                return CustomSectionEntry(title: title, fields: cf)
            }
        )
        return await model.saveRichItem(vault: vault, edited: existing, input: input)
    }
}
