import DernKit
import SwiftUI
import UniformTypeIdentifiers

struct ItemDetailView: View {
    @Bindable var model: DernAppModel
    let vault: VaultSummary
    let detail: ItemDetail

    @State private var revealedFields: Set<String> = []
    @State private var showingEditor = false
    @State private var showingShare = false
    @State private var confirmTrash = false
    @State private var attachmentToDelete: AttachmentSummary?
    @State private var showingAttachmentPicker = false
    @State private var previewedAttachment: (AttachmentSummary, Data)?
    @State private var exportAttachmentData: (String, Data)?
    /// The item types of the item's own vault, not the selected vault's.
    /// `nil` until loaded, so every field is masked by default meanwhile.
    @State private var itemVaultTypes: [ItemTypeInfo]?

    private var canWrite: Bool {
        (vault.role == "owner" || vault.role == "writer") && !detail.trashed
    }

    private var totpSecret: String? {
        if let f = detail.fields.first(where: { $0.key == "totp" && !$0.value.isEmpty }) {
            return f.value
        }
        for section in detail.sections {
            if let f = section.fields.first(where: { $0.kind == "totp" && !$0.value.isEmpty }) {
                return f.value
            }
        }
        return nil
    }

    var body: some View {
        List {
            if detail.needsRotation {
                Section {
                    Label(
                        "Rotate this secret: a member or device that previously had read access was removed.",
                        systemImage: "exclamationmark.triangle.fill"
                    )
                    .font(.subheadline)
                    .foregroundStyle(.red)
                }
            }

            if detail.trashed {
                Section {
                    HStack {
                        Text("This item is in Trash.")
                            .font(.subheadline)
                        Spacer()
                        if vault.role != "reader" {
                            Button("Restore") {
                                Task {
                                    await model.restoreTrashedItem(
                                        vaultRef: vault.reference,
                                        itemId: detail.itemId.isEmpty ? detail.name : detail.itemId
                                    )
                                }
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
                }
            }

            Section {
                HStack(spacing: 12) {
                    Image(systemName: detail.kind == "#Passkey" ? "person.badge.key.fill" : "key.fill")
                        .font(.title2)
                        .foregroundStyle(.tint)
                        .frame(width: 44, height: 44)
                        .background(.tint.opacity(0.14), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(detail.name)
                            .font(.title3.bold())
                        Text("\(DernBridge.kindLabel(detail.kind)) · v\(detail.version) · \(DernBridge.formatUnixSeconds(detail.updatedAt))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }

            if let totpSecret {
                Section("One-Time Code") {
                    LiveTotpRow(secret: totpSecret) { code in
                        AppClipboard.manager.copy(code, sensitive: true)
                        model.noticeMessage = "Copied code (clears in 60s)"
                    }
                }
            }

            Section("Fields") {
                ForEach(detail.fields.filter { $0.key != "totp" }, id: \.key) { field in
                    let unrevealable = FieldSecrecy.isUnrevealable(key: field.key, kind: detail.kind)
                    let secret = unrevealable || isSecretField(field)
                    DetailFieldRow(
                        label: field.key,
                        value: field.value,
                        isSecret: secret,
                        isUnrevealable: unrevealable,
                        isRevealed: !unrevealable && revealedFields.contains(field.key),
                        badge: field.derived ? "derived" : nil,
                        onToggleReveal: {
                            if revealedFields.contains(field.key) {
                                revealedFields.remove(field.key)
                            } else {
                                revealedFields.insert(field.key)
                            }
                        },
                        onCopy: {
                            guard !unrevealable else { return }
                            AppClipboard.manager.copy(field.value, sensitive: secret)
                            model.noticeMessage = secret
                                ? "Copied \(field.key) (clears in 60s)"
                                : "Copied \(field.key)"
                        }
                    )
                }
            }

            if !detail.urls.isEmpty {
                Section("URLs & Match Rules") {
                    ForEach(Array(detail.urls.enumerated()), id: \.offset) { _, binding in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(binding.url)
                                    .font(.system(.subheadline, design: .monospaced))
                                    .lineLimit(1)
                                Text("Mode: \(binding.mode)" + (binding.label.map { " · \($0)" } ?? ""))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button {
                                AppClipboard.manager.copy(binding.url, sensitive: false)
                                model.noticeMessage = "Copied URL"
                            } label: {
                                Image(systemName: "doc.on.doc")
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
            }

            if !detail.tags.isEmpty {
                Section("Tags") {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            ForEach(detail.tags, id: \.self) { tag in
                                Text(tag)
                                    .font(.caption.weight(.medium))
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 5)
                                    .background(.tint.opacity(0.14), in: Capsule())
                            }
                        }
                    }
                }
            }

            ForEach(Array(detail.sections.enumerated()), id: \.offset) { secIdx, section in
                Section(section.title.isEmpty ? "Extra" : section.title) {
                    ForEach(Array(section.fields.enumerated()), id: \.offset) { idx, cf in
                        let revealKey = "sec:\(secIdx):\(idx):\(cf.label)"
                        let unrevealable = FieldSecrecy.isUnrevealable(
                            key: cf.label,
                            kind: detail.kind,
                            sectionTitle: section.title
                        )
                        let secret = unrevealable || FieldSecrecy.isSecret(
                            key: cf.label,
                            specSecret: nil,
                            kind: detail.kind,
                            customKind: cf.kind
                        )
                        DetailFieldRow(
                            label: cf.label,
                            value: cf.value,
                            isSecret: secret,
                            isUnrevealable: unrevealable,
                            isRevealed: !unrevealable && revealedFields.contains(revealKey),
                            badge: cf.kind,
                            onToggleReveal: {
                                if revealedFields.contains(revealKey) {
                                    revealedFields.remove(revealKey)
                                } else {
                                    revealedFields.insert(revealKey)
                                }
                            },
                            onCopy: {
                                guard !unrevealable else { return }
                                AppClipboard.manager.copy(cf.value, sensitive: secret)
                                model.noticeMessage = secret
                                    ? "Copied \(cf.label) (clears in 60s)"
                                    : "Copied \(cf.label)"
                            }
                        )
                    }
                }
            }

            if let notes = detail.notes, !notes.isEmpty {
                // Notes are not selectable: a system Copy would bypass
                // ClipboardManager (no localOnly, no expiry, no wipe on lock).
                Section("Notes") {
                    HStack(alignment: .top, spacing: 8) {
                        Text(notes)
                            .font(.body)
                        Spacer()
                        Button {
                            AppClipboard.manager.copy(notes, sensitive: true)
                            model.noticeMessage = "Copied notes (clears in 60s)"
                        } label: {
                            Image(systemName: "doc.on.doc")
                        }
                        .buttonStyle(.borderless)
                        .accessibilityLabel("Copy notes")
                    }
                }
            }

            Section("Encrypted Attachments (\(detail.attachments.count))") {
                ForEach(detail.attachments, id: \.blobId) { att in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(att.filename)
                                .font(.subheadline.weight(.medium))
                            Text("\(att.mimeType) · \(ByteCountFormatter.string(fromByteCount: Int64(att.sizeBytes), countStyle: .file))")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("Open") {
                            Task {
                                if let bytes = await model.downloadAttachment(
                                    vaultRef: vault.reference,
                                    nameOrId: detail.itemId.isEmpty ? detail.name : detail.itemId,
                                    blobId: att.blobId
                                ) {
                                    previewedAttachment = (att, bytes)
                                }
                            }
                        }
                        .buttonStyle(.bordered)
                    }
                    .swipeActions(edge: .trailing) {
                        if canWrite {
                            Button {
                                attachmentToDelete = att
                            } label: {
                                Label("Delete", systemImage: "trash")
                            }
                            .tint(.red)
                        }
                    }
                }
                if canWrite {
                    Button {
                        showingAttachmentPicker = true
                    } label: {
                        Label("Attach Encrypted File", systemImage: "paperclip")
                    }
                }
            }

            Section {
                NavigationLink {
                    ItemHistoryView(model: model, vault: vault, itemName: detail.name, nameOrId: model.itemId(of: detail, in: vault))
                } label: {
                    Label("Version History", systemImage: "clock.arrow.circlepath")
                }
                if canWrite {
                    Button {
                        Task { await model.toggleFavorite(vault: vault, detail: detail) }
                    } label: {
                        Label(detail.favorite ? "Remove Favourite" : "Mark as Favourite", systemImage: detail.favorite ? "star.slash" : "star")
                    }
                    Button {
                        Task { await model.toggleArchived(vault: vault, detail: detail) }
                    } label: {
                        Label(detail.archived ? "Unarchive Item" : "Archive Item", systemImage: "archivebox")
                    }
                    if vault.role == "owner" {
                        Button {
                            showingShare = true
                        } label: {
                            Label("Share Item", systemImage: "person.badge.plus")
                        }
                    }
                    Button(role: .destructive) {
                        confirmTrash = true
                    } label: {
                        Label(detail.vault != vault.reference ? "Remove Shared Link" : "Move to Trash", systemImage: "trash")
                    }
                }
            }
        }
        .navigationTitle(detail.name)
        .navigationBarTitleDisplayMode(.inline)
        .task(id: detail.vault) {
            itemVaultTypes = nil
            itemVaultTypes = await model.itemTypes(inVault: detail.vault)
        }
        .toolbar {
            if canWrite {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Edit") { showingEditor = true }
                }
            }
        }
        .sheet(isPresented: $showingEditor) {
            NavigationStack {
                ItemEditorView(model: model, vault: vault, existing: detail)
            }
        }
        .sheet(isPresented: $showingShare) {
            ShareTargetSheet(
                title: "Share \(detail.name)",
                roles: ["reader", "writer"],
                unlockMethod: model.unlockMethod
            ) { account, role, expiresIn, passphrase in
                Task {
                    await model.startShareItem(
                        vault: vault,
                        nameOrId: model.itemId(of: detail, in: vault),
                        accountHandleOrDid: account,
                        role: role,
                        expiresIn: expiresIn,
                        reauthPassphrase: passphrase
                    )
                }
            }
        }
        .confirmationDialog(
            detail.vault != vault.reference ? "Remove shared link?" : "Move \"\(detail.name)\" to Trash?",
            isPresented: $confirmTrash,
            titleVisibility: .visible
        ) {
            Button(detail.vault != vault.reference ? "Remove Link" : "Move to Trash", role: .destructive) {
                Task { await model.trashOrUnlinkItem(vault: vault, detail: detail) }
            }
        }
        .confirmationDialog(
            "Delete attachment?",
            isPresented: Binding(
                get: { attachmentToDelete != nil },
                set: { if !$0 { attachmentToDelete = nil } }
            ),
            titleVisibility: .visible,
            presenting: attachmentToDelete
        ) { att in
            Button("Delete", role: .destructive) {
                Task {
                    await model.deleteAttachment(
                        vaultRef: vault.reference,
                        nameOrId: detail.itemId.isEmpty ? detail.name : detail.itemId,
                        blobId: att.blobId
                    )
                }
            }
        } message: { att in
            Text("“\(att.filename)” will be removed from this item.")
        }
        .fileImporter(
            isPresented: $showingAttachmentPicker,
            allowedContentTypes: [.item]
        ) { result in
            guard case .success(let url) = result else { return }
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            guard let bytes = try? Data(contentsOf: url) else { return }
            let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
            Task {
                await model.uploadAttachment(
                    vaultRef: vault.reference,
                    nameOrId: detail.itemId.isEmpty ? detail.name : detail.itemId,
                    filename: url.lastPathComponent,
                    mimeType: mime,
                    data: bytes
                )
            }
        }
        .sheet(isPresented: Binding(
            get: { previewedAttachment != nil },
            set: { if !$0 { previewedAttachment = nil } }
        )) {
            if let (att, bytes) = previewedAttachment {
                AttachmentPreviewSheet(
                    attachment: att,
                    data: bytes,
                    onExport: {
                        previewedAttachment = nil
                        exportAttachmentData = (att.filename, bytes)
                    }
                )
            }
        }
        .fileExporter(
            isPresented: Binding(
                get: { exportAttachmentData != nil },
                set: { if !$0 { exportAttachmentData = nil } }
            ),
            document: BinaryFileDocument(data: exportAttachmentData?.1 ?? Data()),
            contentType: .data,
            defaultFilename: exportAttachmentData?.0 ?? "attachment"
        ) { _ in
            exportAttachmentData = nil
        }
    }

    /// Default-deny: the item type's spec decides when it has one; derived
    /// fields and every field without a spec are secret unless their key is on
    /// the `dern-mobile` allowlist (`FieldSecrecy`). The spec comes from the
    /// item's own vault (`detail.vault`): an item opened from search or
    /// through a shared link must never pick up a same-named type in the
    /// selected vault that marks one of its keys public.
    private func isSecretField(_ field: ItemField) -> Bool {
        let spec = itemVaultTypes?
            .first { $0.kind == detail.kind }?
            .fields
            .first { $0.key == field.key }
        return FieldSecrecy.isSecret(
            key: field.key,
            specSecret: spec?.secret,
            derived: field.derived,
            kind: detail.kind
        )
    }
}

struct DetailFieldRow: View {
    /// What a masked secret shows instead of its value.
    static let mask = "••••••••••••"

    let label: String
    let value: String
    let isSecret: Bool
    /// Passkey private-key material: never shown, revealed or copied.
    let isUnrevealable: Bool
    let isRevealed: Bool
    let badge: String?
    let onToggleReveal: () -> Void
    let onCopy: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(label)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    if let badge {
                        Text(badge)
                            .font(.caption2)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1)
                            .background(.secondary.opacity(0.15), in: Capsule())
                    }
                }
                // Never selectable: copying goes through the Copy button and
                // ClipboardManager only.
                if isUnrevealable {
                    Text("Kept on this device, never shown")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .accessibilityIdentifier("dern.field.\(label)")
                } else {
                    Text(isSecret && !isRevealed ? Self.mask : value)
                        .font(.system(.body, design: isSecret ? .monospaced : .default))
                        .accessibilityIdentifier("dern.field.\(label)")
                }
            }
            Spacer()
            if !isUnrevealable {
                if isSecret {
                    Button(action: onToggleReveal) {
                        Image(systemName: isRevealed ? "eye.slash" : "eye")
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(isRevealed ? "Hide \(label)" : "Reveal \(label)")
                }
                Button(action: onCopy) {
                    Image(systemName: "doc.on.doc")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Copy \(label)")
            }
        }
        .padding(.vertical, 2)
    }
}

struct LiveTotpRow: View {
    let secret: String
    let onCopy: (String) -> Void

    @State private var code: TotpCode?
    @State private var error: String?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            VStack(alignment: .leading, spacing: 8) {
                if let error {
                    Text(error)
                        .font(.caption)
                        .foregroundStyle(.red)
                } else if let code {
                    HStack {
                        Text(formatCode(code.code))
                            .font(.system(.title2, design: .monospaced).weight(.semibold))
                        Spacer()
                        Text("\(code.remaining)s")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                        Button {
                            onCopy(code.code)
                        } label: {
                            Image(systemName: "doc.on.doc")
                        }
                        .buttonStyle(.borderless)
                    }
                    ProgressView(
                        value: Double(code.remaining),
                        total: Double(max(1, code.period))
                    )
                }
            }
            .task(id: Int(Date().timeIntervalSince1970)) {
                do {
                    code = try totpNow(totp: secret)
                    error = nil
                } catch let err {
                    error = DernBridge.message(of: err)
                }
            }
        }
    }

    private func formatCode(_ raw: String) -> String {
        guard raw.count == 6 else { return raw }
        let mid = raw.index(raw.startIndex, offsetBy: 3)
        return "\(raw[..<mid]) \(raw[mid...])"
    }
}

private struct AttachmentPreviewSheet: View {
    let attachment: AttachmentSummary
    let data: Data
    let onExport: () -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    #if canImport(UIKit)
                    if attachment.mimeType.lowercased().hasPrefix("image/"),
                       let uiImage = UIImage(data: data) {
                        Image(uiImage: uiImage)
                            .resizable()
                            .scaledToFit()
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                    } else if data.count <= 512 * 1024,
                              let text = String(data: data, encoding: .utf8),
                              attachment.mimeType.lowercased().contains("text") ||
                              attachment.mimeType.lowercased().contains("json") ||
                              attachment.mimeType.lowercased().contains("xml") {
                        Text(text)
                            .font(.system(.caption, design: .monospaced))
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        ContentUnavailableView(
                            attachment.filename,
                            systemImage: "doc.fill",
                            description: Text("Tap Save As to export this decrypted file.")
                        )
                    }
                    #endif
                }
                .padding()
            }
            .navigationTitle(attachment.filename)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save As") { onExport() }
                }
            }
        }
    }
}
